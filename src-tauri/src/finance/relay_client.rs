use super::*;
use std::{io::Read, time::Duration};
pub fn origin(raw: &str) -> Result<String, FinanceError> {
    let u = reqwest::Url::parse(raw).map_err(|_| failure("invalid_endpoint"))?;
    let mut valid_scheme = u.scheme() == "https";
    #[cfg(debug_assertions)]
    if super::qa::enabled() && u.scheme() == "http" && u.host_str() == Some("127.0.0.1") {
        valid_scheme = true;
    }
    if !valid_scheme
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.path() != "/"
    {
        return Err(failure("invalid_endpoint"));
    }
    Ok(u.origin().ascii_serialization())
}
pub fn failure(code: &str) -> FinanceError {
    FinanceError::new(code,"Relay request could not complete. Check integration status; credentials are never included in errors.")
}
pub struct RelayClient {
    endpoint: String,
    credential: String,
}
impl RelayClient {
    pub fn new(endpoint: &str, credential: String) -> Result<Self, FinanceError> {
        Ok(Self {
            endpoint: origin(endpoint)?,
            credential,
        })
    }
    pub fn call(&self, method: &str, path: &str, input: Value) -> Result<Value, FinanceError> {
        if workers::cancelled() {
            return Err(failure("worker_stopped"));
        }
        if ![
            "enroll",
            "pairings",
            "pairings/approve",
            "sync/claim",
            "sync/begin-apply",
            "sync/recover",
            "sync/receipts",
            "sync/reconcile",
            "sync/reconcile-finish",
            "sync/reconcile-recover",
            "sync/reconcile-upload",
            "writer/quiesce",
            "writer/handoff",
            "writer/prepare-handoff",
            "catalog",
            "summary",
            "status",
            "commands",
            "items",
            "rules",
            "rules/reconcile",
            "pause",
            "resume",
            "disconnect",
            "sharing",
            "lookups",
            "lookups/result",
            "items/answer",
            "items/amend",
            "commands/cancel",
        ]
        .contains(&path)
        {
            return Err(failure("unsupported"));
        }
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .connect_timeout(Duration::from_secs(4))
            .build()
            .map_err(|_| failure("relay_unavailable"))?;
        let verb =
            reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| failure("unsupported"))?;
        let mut request = client
            .request(verb, format!("{}/v1/{path}", self.endpoint))
            .bearer_auth(&self.credential);
        if method != "GET" {
            request = request
                .header("Content-Type", "application/json")
                .body(input.to_string());
        }
        let response = request.send().map_err(|_| failure("relay_unavailable"))?;
        let status = response.status().as_u16();
        if status == 429 {
            return Err(failure("relay_rate_limited"));
        }
        let mut bytes = vec![];
        response
            .take(1_048_577)
            .read_to_end(&mut bytes)
            .map_err(|_| failure("relay_unavailable"))?;
        if bytes.len() > 1_048_576 {
            return Err(failure("relay_response_too_large"));
        }
        let v: Value =
            serde_json::from_slice(&bytes).map_err(|_| failure("relay_invalid_response"))?;
        if status != 200 || v["ok"] != true {
            let code = v["error"]
                .as_str()
                .filter(|s| {
                    [
                        "unauthorized",
                        "writer_paused_or_fenced",
                        "epoch_reconcile_required",
                        "begin_apply_cas_lost",
                        "challenge_expired",
                        "candidate_mismatch",
                        "stale_rule_revision",
                        "category_unavailable",
                        "reconciliation_incomplete",
                        "active_writer_required",
                        "paused_writer_required",
                        "device_identity_in_use",
                        "target_ledger_checkpoint_required",
                        "quiesce_and_ledger_checkpoint_required",
                        "quiescence_required",
                        "receipt_conflict",
                        "recovery_conflict",
                        "digest_conflict",
                    ]
                    .contains(s)
                })
                .unwrap_or("relay_unavailable");
            return Err(failure(code));
        }
        Ok(v["result"].clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silent_relay_times_out_without_exposing_credentials_or_changing_ledger() {
        use std::{net::TcpListener, time::Instant};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut bytes = [0u8; 4096];
            let _ = socket.read(&mut bytes);
            std::thread::sleep(Duration::from_secs(9));
        });
        let s = FinanceService::open(std::path::Path::new(":memory:")).unwrap();
        let before = storage::metadata(&s.database.lock().unwrap().connection).unwrap();
        let started = Instant::now();
        let error = RelayClient {
            endpoint,
            credential: "qa-timeout-secret-never-print".into(),
        }
        .call("GET", "status", json!({}))
        .unwrap_err();
        assert_eq!(error.code, "relay_unavailable");
        assert!(!error.message.contains("qa-timeout-secret"));
        assert!(
            started.elapsed() >= Duration::from_secs(7)
                && started.elapsed() < Duration::from_secs(12)
        );
        let db = s.database.lock().unwrap();
        let after = storage::metadata(&db.connection).unwrap();
        assert_eq!(before.database_epoch, after.database_epoch);
        assert_eq!(before.finance_revision, after.finance_revision);
        assert_eq!(
            db.connection
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        drop(db);
        server.join().unwrap();
    }
    #[test]
    fn credentials_and_redirect_paths_are_never_urls() {
        for url in [
            "http://relay.example",
            "https://secret@relay.example/",
            "https://relay.example/?token=secret",
            "https://relay.example/path",
            "https://relay.example/#secret",
        ] {
            assert!(origin(url).is_err());
        }
        assert_eq!(
            origin("https://relay.example/").unwrap(),
            "https://relay.example"
        );
        assert!(!failure("network").message.contains("https://"));
    }
}
