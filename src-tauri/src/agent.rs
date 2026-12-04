//! Local semantic agent transport. No HTTP listener or arbitrary code execution.
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

const MAX_REQUEST: usize = 1024 * 1024;

#[derive(Default)]
pub struct BridgeState {
    pub ready: AtomicBool,
    sequence: AtomicU64,
    pending: Mutex<HashMap<String, mpsc::Sender<Value>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    token: String,
    method: String,
    #[serde(default = "empty_params")]
    params: Value,
}
fn empty_params() -> Value {
    json!({})
}
fn reply_timeout(method: &str) -> Duration {
    Duration::from_secs(
        if matches!(method, "finance.overview" | "finance.reports.get") {
            120
        } else {
            8
        },
    )
}
fn failure(code: &str, message: &str) -> Value {
    json!({"ok": false, "error": {"code": code, "message": message}})
}

fn decode(raw: &[u8], token: &str) -> Result<Request, Value> {
    if raw.len() > MAX_REQUEST || !raw.ends_with(b"\n") {
        return Err(failure(
            "invalid_request",
            "Expected one JSON line, at most 1 MiB.",
        ));
    }
    let request: Request = serde_json::from_slice(raw)
        .map_err(|_| failure("invalid_request", "Invalid request envelope."))?;
    if request.token != token {
        return Err(failure(
            "unauthorized",
            "Invalid agent token. Restart discovery.",
        ));
    }
    if request.method.is_empty() || request.method.len() > 100 || !request.params.is_object() {
        return Err(failure(
            "invalid_request",
            "Expected a method and an object of params.",
        ));
    }
    Ok(request)
}

fn serve(mut socket: TcpStream, token: &str, dispatch: impl FnOnce(Request) -> Value) {
    let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = socket.set_write_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::new();
    let result = BufReader::new(&socket)
        .take((MAX_REQUEST + 1) as u64)
        .read_until(b'\n', &mut raw);
    let response = if result.is_err() {
        failure(
            "invalid_request",
            "Could not read a complete request within 3 seconds.",
        )
    } else {
        match decode(&raw, token) {
            Ok(request) => dispatch(request),
            Err(error) => error,
        }
    };
    let mut response = serde_json::to_vec(&response).unwrap_or_default();
    if response.len() > 8 * MAX_REQUEST {
        response = serde_json::to_vec(&failure(
            "response_too_large",
            "Use a filtered list instead of a large detail response.",
        ))
        .unwrap();
    }
    response.push(b'\n');
    let _ = socket.write_all(&response);
}

#[tauri::command]
pub fn agent_ready(window: WebviewWindow, state: State<'_, BridgeState>) -> Result<(), String> {
    if window.label() != crate::MAIN {
        return Err("Wrong window".into());
    }
    state.ready.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn agent_reply(
    window: WebviewWindow,
    state: State<'_, BridgeState>,
    id: String,
    response: Value,
) -> Result<(), String> {
    if window.label() != crate::MAIN {
        return Err("Wrong window".into());
    }
    let sender = state
        .pending
        .lock()
        .map_err(|_| "Agent state unavailable")?
        .remove(&id);
    if let Some(sender) = sender {
        let _ = sender.send(response);
    }
    Ok(())
}

fn dispatch(app: &AppHandle, request: Request) -> Value {
    let state = app.state::<BridgeState>();
    if request.method == "status" {
        return json!({"ok": true, "result": {"app": "cadence", "protocol": 1, "identifier": app.config().identifier, "ready": state.ready.load(Ordering::SeqCst)}});
    }
    if app.get_webview_window(crate::MAIN).is_none() {
        state.ready.store(false, Ordering::SeqCst);
        crate::show_main(app);
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while !state.ready.load(Ordering::SeqCst) {
        if Instant::now() >= deadline {
            return failure(
                "unavailable",
                "Main window is not ready. Reopen the app and retry.",
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let id = state.sequence.fetch_add(1, Ordering::SeqCst).to_string();
    let (sender, receiver) = mpsc::channel();
    if let Ok(mut pending) = state.pending.lock() {
        pending.insert(id.clone(), sender);
    } else {
        return failure("unavailable", "Agent state unavailable.");
    }
    let timeout = reply_timeout(&request.method);
    let payload = json!({"id": id, "method": request.method, "params": request.params});
    let result = if app.emit_to(crate::MAIN, "agent-request", payload).is_err() {
        failure(
            "unavailable",
            "Could not deliver the request to the main window.",
        )
    } else {
        receiver.recv_timeout(timeout).unwrap_or_else(|_| {
            failure(
                "timeout",
                "No reply. A write may have completed; read current data before retrying.",
            )
        })
    };
    if let Ok(mut pending) = state.pending.lock() {
        pending.remove(&id);
    }
    result
}

pub fn start(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let dir = app.path().app_config_dir()?;
    #[cfg(debug_assertions)]
    let dir = if crate::finance::qa::enabled() {
        crate::finance::qa::endpoint_path()
            .map_err(|_| std::io::Error::other("QA endpoint configuration required"))?
            .parent()
            .unwrap()
            .to_path_buf()
    } else {
        dir
    };
    std::fs::create_dir_all(&dir)?;
    let endpoint = json!({"protocol": 1, "port": port, "token": token, "pid": std::process::id()});
    let temporary = dir.join("agent.json.tmp");
    std::fs::write(&temporary, serde_json::to_vec(&endpoint)?)?;
    std::fs::rename(temporary, dir.join("agent.json"))?;
    let app = app.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            match socket {
                Ok(socket) => serve(socket, &token, |request| dispatch(&app, request)),
                Err(error) => eprintln!("Agent connection failed: {error}"),
            }
        }
    });
    Ok(())
}

// Fixed debug QA observation, never an IPC command or an Agent method.
#[cfg(debug_assertions)]
pub fn qa_overview(app: &AppHandle) -> Result<Value, String> {
    if !crate::finance::qa::enabled() {
        return Err("QA is disabled".into());
    }
    let state = app.state::<BridgeState>();
    let id = format!(
        "qa-overview-{}",
        state.sequence.fetch_add(1, Ordering::SeqCst)
    );
    let (sender, receiver) = mpsc::channel();
    state
        .pending
        .lock()
        .map_err(|_| "QA state unavailable")?
        .insert(id.clone(), sender);
    let script = format!(
        r#"(async()=>{{
      document.querySelector('.nav-item[data-view="finance"]').click();
      document.querySelector('[data-finance-view="overview"]').click();
      for(let i=0;i<200;i++){{
        await new Promise(r=>setTimeout(r,50));
        const skip=[...document.querySelectorAll('#finance-content button')].find(b=>b.textContent==='Skip setup');
        if(skip){{skip.click();continue;}}
        const content=document.getElementById('finance-content'), status=document.getElementById('finance-status');
        if(content?.textContent.includes('Financial overview') && !status?.textContent.includes('Loading')) {{
          const assets=[...content.querySelectorAll('.finance-summary > div')].find(n=>n.querySelector('span')?.textContent==='Recorded assets');
          return {{recordedAssets:assets?.querySelector('strong')?.textContent,status:status.textContent}};
        }}
      }} throw Error('QA Overview did not render');
    }})().then(result=>window.__TAURI__.core.invoke('agent_reply',{{id:{id},response:{{ok:true,result}}}})).catch(()=>window.__TAURI__.core.invoke('agent_reply',{{id:{id},response:{{ok:false}}}}))"#,
        id = serde_json::to_string(&id).unwrap()
    );
    let outcome = app
        .get_webview_window(crate::MAIN)
        .ok_or("QA WebView missing")?
        .eval(script)
        .map_err(|_| "QA eval failed")
        .and_then(|_| {
            receiver
                .recv_timeout(Duration::from_secs(15))
                .map_err(|_| "QA observation timed out")
        });
    state
        .pending
        .lock()
        .map_err(|_| "QA state unavailable")?
        .remove(&id);
    outcome.map_err(String::from)
}

#[cfg(debug_assertions)]
pub fn qa_workspace(app: &AppHandle, seed_notebook: bool) -> Result<Value, String> {
    if !crate::finance::qa::enabled() {
        return Err("QA disabled".into());
    }
    let state = app.state::<BridgeState>();
    let id = format!(
        "qa-workspace-{}",
        state.sequence.fetch_add(1, Ordering::SeqCst)
    );
    let (sender, receiver) = mpsc::channel();
    state
        .pending
        .lock()
        .map_err(|_| "QA state")?
        .insert(id.clone(), sender);
    // Fixed QA-only operation through the Notebook model, never an Agent method.
    let seed = if seed_notebook {
        "const store=Notebook.createStore(localStorage);let board=store.load();board.pages[0].title='F10 Notebook sentinel';if(!store.commit(board))throw Error('Notebook fixture save');"
    } else {
        ""
    };
    let script=format!("Promise.resolve().then(()=>{{{seed}return Object.fromEntries(['ocean_tasks','ocean_projects','ocean_notes','ocean_notebook'].map(k=>[k,localStorage.getItem(k)]));}}).then(result=>window.__TAURI__.core.invoke('agent_reply',{{id:{id},response:{{ok:true,result}}}})).catch(()=>window.__TAURI__.core.invoke('agent_reply',{{id:{id},response:{{ok:false}}}}))",id=serde_json::to_string(&id).unwrap());
    let result = app
        .get_webview_window(crate::MAIN)
        .ok_or("QA window")?
        .eval(script)
        .map_err(|_| "QA eval")
        .and_then(|_| {
            receiver
                .recv_timeout(Duration::from_secs(15))
                .map_err(|_| "QA timeout")
        });
    state.pending.lock().map_err(|_| "QA state")?.remove(&id);
    result.map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_large_finance_reads_extend_reply_deadline() {
        for method in ["finance.overview", "finance.reports.get"] {
            assert_eq!(reply_timeout(method), Duration::from_secs(120));
        }
        for method in [
            "tasks.list",
            "finance.cashflow.create",
            "finance.reports.generate",
            "finance.requests.get",
        ] {
            assert_eq!(reply_timeout(method), Duration::from_secs(8));
        }
    }
    #[test]
    fn authenticates_and_rejects_untyped_or_oversized_input() {
        assert!(decode(
            b"{\"token\":\"secret\",\"method\":\"tasks.list\"}\n",
            "secret"
        )
        .is_ok());
        assert_eq!(
            decode(
                b"{\"token\":\"wrong\",\"method\":\"tasks.list\"}\n",
                "secret"
            )
            .err()
            .unwrap()["error"]["code"],
            "unauthorized"
        );
        assert!(decode(
            b"{\"token\":\"secret\",\"method\":\"tasks.list\",\"params\":[]}\n",
            "secret"
        )
        .is_err());
        assert!(decode(
            b"{\"token\":\"secret\",\"method\":\"eval\",\"code\":\"x\"}\n",
            "secret"
        )
        .is_err());
        assert!(decode(&vec![b'x'; MAX_REQUEST + 1], "secret").is_err());
        assert!(decode(b"{}", "secret").is_err());
    }
    #[test]
    fn tcp_round_trip_is_single_line_and_preserves_unicode() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            serve(
                socket,
                "secret",
                |request| json!({"ok": true, "result": request.params}),
            );
        });
        let mut socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        socket.write_all("{\"token\":\"secret\",\"method\":\"notes.create\",\"params\":{\"title\":\"Ý tưởng\"}}\n".as_bytes()).unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        assert_eq!(response.lines().count(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap()["result"]["title"],
            "Ý tưởng"
        );
        worker.join().unwrap();
    }
    #[test]
    fn unauthorized_request_never_calls_dispatch() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            serve(socket, "secret", |_| {
                panic!("Unauthorized request reached dispatcher")
            });
        });
        let mut socket = TcpStream::connect(address).unwrap();
        socket
            .write_all(b"{\"token\":\"wrong\",\"method\":\"tasks.list\"}\n")
            .unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        assert!(response.contains("unauthorized"));
        worker.join().unwrap();
    }
}
