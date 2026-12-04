use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, Uri},
    routing::{get, post, put},
    Json, Router,
};
use cadence_telegram::Relay;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
type Shared = Arc<Mutex<Relay>>;
fn secret(name: &str) -> String {
    let path = std::env::var(format!("{name}_FILE"))
        .unwrap_or_else(|_| panic!("Missing secret file configuration: {name}_FILE"));
    let value = std::fs::read_to_string(path)
        .unwrap_or_else(|_| panic!("Could not read secret file: {name}"));
    let value = value.trim().to_owned();
    assert!(value.len() >= 32, "Secret is too short: {name}");
    value
}
async fn health(State(state): State<Shared>) -> (StatusCode, Json<Value>) {
    let ok = tokio::task::spawn_blocking(move || {
        state.lock().ok().is_some_and(|r| {
            r.connection
                .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
                .is_ok_and(|s| s == "ok")
        })
    })
    .await
    .unwrap_or(false);
    (
        if ok {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(json!({"healthy":ok})),
    )
}
async fn api(
    State(state): State<Shared>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let action = match uri.path() {
        "/telegram/webhook" => "webhook",
        "/v1/enroll" => "enroll",
        "/v1/pairings" => "pairings",
        "/v1/pairings/approve" => "approve",
        "/v1/sync/claim" => "claim",
        "/v1/sync/begin-apply" => "begin-apply",
        "/v1/sync/receipts" => "receipts",
        "/v1/sync/reconcile" => "reconcile",
        "/v1/sync/recover" => "recover",
        "/v1/sync/reconcile-finish" => "reconcile-finish",
        "/v1/sync/reconcile-recover" => "reconcile-recover",
        "/v1/sync/reconcile-upload" => "reconcile-upload",
        "/v1/writer/quiesce" => "quiesce",
        "/v1/writer/handoff" => "handoff",
        "/v1/writer/prepare-handoff" => "prepare-handoff",
        "/v1/catalog" => "catalog",
        "/v1/summary" => "summary",
        "/v1/lookups" => "lookups",
        "/v1/lookups/result" => "lookups.result",
        "/v1/status" => "status",
        "/v1/commands" => "commands",
        "/v1/items" => "items",
        "/v1/rules/reconcile" => "rules.reconcile",
        "/v1/rules" => {
            if body.is_empty() {
                "rules.get"
            } else {
                "rules.put"
            }
        }
        "/v1/pause" => "pause",
        "/v1/resume" => "resume",
        "/v1/disconnect" => "disconnect",
        "/v1/sharing" => "sharing",
        "/v1/items/answer" => "answer",
        "/v1/items/amend" => "amend",
        "/v1/commands/cancel" => "cancel",
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"ok":false,"error":"not_found"})),
            )
        }
    };
    let credential = if action == "webhook" {
        headers
            .get("x-telegram-bot-api-secret-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    } else {
        headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("")
    }
    .to_owned();
    let p = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"ok":false,"error":"invalid_json"})),
                )
            }
        }
    };
    let wait_seconds = if action == "claim" {
        p["waitSeconds"].as_u64().unwrap_or(0).min(25)
    } else {
        0
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(wait_seconds);
    let mut result;
    loop {
        let request_state = state.clone();
        let request_key = credential.clone();
        let request_params = p.clone();
        result = tokio::task::spawn_blocking(move || {
            request_state
                .lock()
                .map_err(|_| "storage_unavailable".to_string())?
                .call(
                    action,
                    &request_key,
                    request_params,
                    chrono::Utc::now().timestamp(),
                )
        })
        .await;
        if wait_seconds == 0
            || std::time::Instant::now() >= deadline
            || !matches!(&result,Ok(Ok(v)) if v["commands"].as_array().is_some_and(|v|v.is_empty()))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    match result {
        Ok(Ok(mut v)) => {
            if action == "status" {
                let name = std::env::var("TELEGRAM_BOT_USERNAME").unwrap_or_default();
                if name.len() >= 5
                    && name.len() <= 32
                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    v["botUsername"] = json!(name);
                }
            }
            (StatusCode::OK, Json(json!({"ok":true,"result":v})))
        }
        Ok(Err(code)) => {
            let status = if code == "storage_unavailable" {
                StatusCode::SERVICE_UNAVAILABLE
            } else if [
                "unauthorized",
                "owner_approval_required",
                "private_chat_required",
            ]
            .contains(&code.as_str())
            {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::CONFLICT
            };
            (status, Json(json!({"ok":false,"error":code})))
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"ok":false,"error":"storage_unavailable"})),
        ),
    }
}
#[tokio::main]
async fn main() {
    let recovery = secret("RELAY_RECOVERY_EPOCH");
    let bootstrap = secret("RELAY_BOOTSTRAP");
    let webhook = secret("TELEGRAM_WEBHOOK_SECRET");
    let bot = secret("TELEGRAM_BOT_TOKEN");
    let path = std::env::var("RELAY_DATABASE").unwrap_or("/data/relay.sqlite3".into());
    let mut relay =
        Relay::open(&path, &recovery).expect("Relay storage could not open; no data was reset");
    relay.configure_secrets(
        &bootstrap,
        &webhook,
        std::env::var("RELAY_BOOTSTRAP_EXPIRES")
            .ok()
            .and_then(|v| v.parse().ok())
            .expect("Set bootstrap expiry UTC epoch seconds"),
    );
    let state = Arc::new(Mutex::new(relay));
    let stopped = Arc::new(AtomicBool::new(false));
    let worker_state = state.clone();
    let worker_stop = stopped.clone();
    let qa_no_sender =
        cfg!(debug_assertions) && std::env::var("RELAY_QA_DISABLE_SENDER").as_deref() == Ok("1");
    let worker = tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("HTTP client");
        let mut ticks = tokio::time::interval(Duration::from_secs(1));
        while !worker_stop.load(Ordering::SeqCst) {
            ticks.tick().await;
            let now = chrono::Utc::now().timestamp();
            let r = worker_state.clone();
            let message = tokio::task::spawn_blocking(move || {
                let mut r = r.lock().map_err(|_| "storage_unavailable".to_string())?;
                r.call("tick", "", json!({}), now)?;
                if qa_no_sender {
                    Ok(None)
                } else {
                    r.next_outbound(now)
                }
            })
            .await;
            if let Ok(Ok(Some(message))) = message {
                let mut body =
                    json!({"chat_id":message["chatId"],"text":message["payload"]["text"]});
                if !message["payload"]["reply_markup"].is_null() {
                    body["reply_markup"] = message["payload"]["reply_markup"].clone();
                }
                // Telegram requires the token in the path. Never format/log reqwest errors or URLs.
                let response = client
                    .post(format!("https://api.telegram.org/bot{bot}/sendMessage"))
                    .json(&body)
                    .send()
                    .await;
                let mut sent = None;
                let mut permanent = false;
                let mut delay = (1i64 << message["attempt"].as_u64().unwrap_or(0).min(6)).min(60)
                    + now.rem_euclid(3);
                if let Ok(resp) = response {
                    let status = resp.status().as_u16();
                    permanent = status == 401 || status == 403;
                    if let Ok(v) = resp.json::<Value>().await {
                        sent = v["result"]["message_id"]
                            .as_i64()
                            .filter(|_| v["ok"] == true);
                        delay = v["parameters"]["retry_after"]
                            .as_i64()
                            .unwrap_or(delay)
                            .max(1);
                    }
                }
                if let Ok(mut r) = worker_state.lock() {
                    let _ = r.outbound_result(
                        message["id"].as_str().unwrap_or(""),
                        sent,
                        delay,
                        permanent,
                        now,
                    );
                }
            }
        }
    });
    let app = Router::new().route("/health", get(health));
    let paths = [
        "/telegram/webhook",
        "/v1/enroll",
        "/v1/pairings",
        "/v1/pairings/approve",
        "/v1/sync/claim",
        "/v1/sync/begin-apply",
        "/v1/sync/receipts",
        "/v1/sync/reconcile",
        "/v1/sync/recover",
        "/v1/sync/reconcile-finish",
        "/v1/sync/reconcile-recover",
        "/v1/sync/reconcile-upload",
        "/v1/writer/quiesce",
        "/v1/writer/handoff",
        "/v1/writer/prepare-handoff",
        "/v1/pause",
        "/v1/resume",
        "/v1/disconnect",
        "/v1/sharing",
        "/v1/lookups",
        "/v1/lookups/result",
        "/v1/items/answer",
        "/v1/items/amend",
        "/v1/commands/cancel",
    ];
    let mut app = app;
    for path in paths {
        app = app.route(path, post(api));
    }
    for path in ["/v1/catalog", "/v1/summary"] {
        app = app.route(path, put(api));
    }
    for path in ["/v1/status", "/v1/commands", "/v1/items"] {
        app = app.route(path, get(api).post(api));
    }
    app = app
        .route("/v1/rules", get(api).put(api))
        .route("/v1/rules/reconcile", post(api));
    let app = app.layer(DefaultBodyLimit::max(262144)).with_state(state);
    let address = std::env::var("RELAY_LISTEN").unwrap_or("127.0.0.1:8787".into());
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .expect("Relay listener unavailable");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("Relay listener stopped");
    stopped.store(true, Ordering::SeqCst);
    let _ = worker.await;
}
