// Debug-only native lifecycle harness. It cannot select a production profile.
use super::*;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
static ENABLED: AtomicBool = AtomicBool::new(false);
pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}
pub fn database_path() -> Result<PathBuf, FinanceError> {
    let root = std::env::var("CADENCE_FINANCE_QA_DIR")
        .map_err(|_| relay_client::failure("qa_config_required"))?;
    let path = PathBuf::from(root);
    if !path.is_absolute() {
        return Err(relay_client::failure("qa_config_required"));
    }
    Ok(path.join("finance.sqlite3"))
}
pub fn endpoint_path() -> Result<PathBuf, FinanceError> {
    let file = PathBuf::from(
        std::env::var("CADENCE_FINANCE_QA_AGENT_FILE")
            .map_err(|_| relay_client::failure("qa_config_required"))?,
    );
    if file != database_path()?.with_file_name("agent.json") {
        return Err(relay_client::failure("qa_config_required"));
    }
    Ok(file)
}
fn validate_fixture(
    root: &std::path::Path,
    origin: &str,
    files: &[PathBuf],
) -> Result<(), FinanceError> {
    let bad = || relay_client::failure("qa_config_required");
    let restart = std::env::var("CADENCE_FINANCE_QA_RESTART").as_deref() == Ok("1");
    if !root.is_absolute() || !root.is_dir() || (root.join("finance.sqlite3").exists() && !restart)
    {
        return Err(bad());
    }
    let marker: Value =
        serde_json::from_slice(&std::fs::read(root.join("qa-fixture.json")).map_err(|_| bad())?)
            .map_err(|_| bad())?;
    if marker["purpose"] != "cadence-finance-native-qa" {
        return Err(bad());
    }
    if restart {
        let proof: Value = serde_json::from_slice(
            &std::fs::read(root.join("f10-restart.json")).map_err(|_| bad())?,
        )
        .map_err(|_| bad())?;
        let db = rusqlite::Connection::open_with_flags(
            root.join("finance.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|_| bad())?;
        if proof["databaseEpoch"] != storage::metadata(&db)?.database_epoch
            || proof["purpose"] != "cadence-f10-restart"
        {
            return Err(bad());
        }
    }
    let url = reqwest::Url::parse(origin).map_err(|_| bad())?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(bad());
    }
    let canonical = root.canonicalize().map_err(|_| bad())?;
    for f in files {
        if !f.is_absolute()
            || f.canonicalize().map_err(|_| bad())?.parent() != Some(canonical.as_path())
            || std::fs::read(f).map_err(|_| bad())?.is_empty()
        {
            return Err(bad());
        }
    }
    Ok(())
}
pub fn enable(app: &tauri::AppHandle) -> Result<(), FinanceError> {
    if !std::env::args().any(|a| a == "--finance-qa-smoke") {
        if app.config().identifier == "com.personal.oceanworkspace.financeqa" {
            return Err(relay_client::failure("qa_config_required"));
        }
        return Ok(());
    }
    if app.config().identifier != "com.personal.oceanworkspace.financeqa" {
        return Err(relay_client::failure("qa_profile_required"));
    }
    let root = database_path()?.parent().unwrap().to_path_buf();
    let origin = std::env::var("CADENCE_FINANCE_QA_RELAY")
        .map_err(|_| relay_client::failure("qa_config_required"))?;
    let files = [
        "CADENCE_FINANCE_QA_BOOTSTRAP_FILE",
        "CADENCE_FINANCE_QA_WEBHOOK_FILE",
    ]
    .map(|key| {
        std::env::var(key)
            .map(PathBuf::from)
            .map_err(|_| relay_client::failure("qa_config_required"))
    })
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?;
    validate_fixture(&root, &origin, &files)?;
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").map(PathBuf::from)
        != Some(root.join("webview"))
    {
        return Err(relay_client::failure("qa_config_required"));
    }
    endpoint_path()?;
    if std::env::var("CADENCE_FINANCE_QA_F9").as_deref() == Ok("1") {
        for key in ["CADENCE_FINANCE_QA_NODE", "CADENCE_FINANCE_QA_CLI"] {
            let p = PathBuf::from(
                std::env::var(key).map_err(|_| relay_client::failure("qa_config_required"))?,
            );
            if !p.is_absolute() || !p.is_file() {
                return Err(relay_client::failure("qa_config_required"));
            }
        }
    }
    ENABLED.store(true, Ordering::SeqCst);
    Ok(())
}
fn wait(mut condition: impl FnMut() -> bool) -> Result<(), FinanceError> {
    let until = Instant::now() + Duration::from_secs(40);
    while Instant::now() < until {
        if condition() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(relay_client::failure("qa_timeout"))
}
pub(super) fn cli_call(method: &str, input: Value) -> Result<Value, FinanceError> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut c = Command::new(
        std::env::var("CADENCE_FINANCE_QA_NODE")
            .map_err(|_| relay_client::failure("qa_config_required"))?,
    );
    c.arg(
        std::env::var("CADENCE_FINANCE_QA_CLI")
            .map_err(|_| relay_client::failure("qa_config_required"))?,
    )
    .args([method, "--input", "-"])
    .env("CADENCE_AGENT_FILE", endpoint_path()?)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    let mut child = c
        .spawn()
        .map_err(|_| relay_client::failure("qa_cli_launch"))?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(serde_json::to_string_pretty(&input).unwrap().as_bytes())
        .map_err(|_| relay_client::failure("qa_cli_input"))?;
    let output = child
        .wait_with_output()
        .map_err(|_| relay_client::failure("qa_cli_wait"))?;
    let response: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| relay_client::failure("qa_cli_response"))?;
    if !output.status.success() || response["ok"] != true {
        return Err(relay_client::failure(&format!(
            "qa_cli_{method}_{}",
            response["error"]["code"].as_str().unwrap_or("operation")
        )));
    }
    Ok(response)
}
pub(super) fn cli_write(method: &str, mut p: Value, id: &str) -> Result<Value, FinanceError> {
    let s = cli_call("finance.status", json!({}))?;
    p["expectedDatabaseEpoch"] = s["databaseEpoch"].clone();
    p["ifRevision"] = s["financeRevision"].clone();
    p["requestId"] = json!(id);
    cli_call(method, p)
}
fn cli_smoke(
    app: &tauri::AppHandle,
    send: &impl Fn(i64, &str) -> Result<(), FinanceError>,
) -> Result<Value, FinanceError> {
    let status = cli_call("status", json!({}))?;
    if status["result"]["identifier"] != "com.personal.oceanworkspace.financeqa"
        || status["result"]["ready"] != false
        || app.get_webview_window("main").is_some()
    {
        return Err(relay_client::failure("qa_cli_profile_or_closed_window"));
    }
    let view = cli_call("finance.overview", json!({}))?;
    if view["result"]["summary"]["totalCash"] != "-70000"
        || cli_call("status", json!({}))?["result"]["ready"] != true
    {
        return Err(relay_client::failure("qa_cli_reopen"));
    }
    let payload = json!({"kind":"expense","accountId":"account-default","amount":"17","date":cashflow::today(),"note":"Cà phê QA\nDòng hai"});
    let state = cli_call("finance.status", json!({}))?;
    let mut p = payload.clone();
    p["expectedDatabaseEpoch"] = state["databaseEpoch"].clone();
    p["ifRevision"] = state["financeRevision"].clone();
    p["requestId"] = json!("native-f9-stable");
    let created = cli_call("finance.cashflow.create", p.clone())?;
    if cli_call("finance.cashflow.create", p)? != created {
        return Err(relay_client::failure("qa_cli_idempotency"));
    }
    let receipt = cli_call(
        "finance.requests.get",
        json!({"expectedDatabaseEpoch":state["databaseEpoch"],"requestId":"native-f9-stable"}),
    )?;
    if receipt["result"]["response"] != created {
        return Err(relay_client::failure("qa_cli_receipt"));
    }
    let mut replacement = payload;
    replacement["amount"] = json!("19");
    let corrected = cli_write(
        "finance.cashflow.update",
        json!({"id":created["result"]["id"],"entry":replacement,"reason":"Native QA correction"}),
        "native-f9-edit",
    )?;
    cli_write(
        "finance.cashflow.void",
        json!({"id":corrected["result"]["id"],"reason":"Native QA void"}),
        "native-f9-void",
    )?;
    app.get_webview_window("main")
        .ok_or_else(|| relay_client::failure("qa_window_missing"))?
        .close()
        .map_err(|_| relay_client::failure("qa_window_close"))?;
    wait(|| app.get_webview_window("main").is_none())?;
    send(6, "cf 2k")?;
    wait(|| {
        with_service(app, |s| {
            Ok(json!(
                s.query(QueryRequest {
                    method: "finance.accounts.list".into(),
                    params: json!({})
                })?["result"]["items"][0]["balance"]
                    == "-72000"
            ))
        })
        .unwrap_or(json!(false))
            == true
    })?;
    if cli_call("finance.overview", json!({}))?["result"]["summary"]["totalCash"] != "-72000" {
        return Err(relay_client::failure("qa_cli_worker_snapshot"));
    }
    let dom = crate::agent::qa_overview(app)
        .map_err(|_| relay_client::failure("qa_overview_observation"))?;
    if dom["ok"] != true || dom["result"]["recordedAssets"] != "-72,000 ₫" {
        return Err(relay_client::failure("qa_overview_wrong_display"));
    }
    Ok(
        json!({"cliReopenedWebview":true,"cliCrud":true,"cliReceiptRetry":true,"closedWorkerSynced":true,"overviewRenderedCurrentCash":true,"finalCash":"-72000","sourceCommands":4}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qa_fixture_configuration_is_required_and_never_falls_back() {
        let root = std::env::temp_dir().join(format!(
            "cadence-f9-config-{}",
            storage::new_epoch().unwrap()
        ));
        std::fs::create_dir_all(&root).unwrap();
        assert!(validate_fixture(&root, "http://127.0.0.1:12345", &[]).is_err());
        std::fs::write(
            root.join("qa-fixture.json"),
            r#"{"purpose":"cadence-finance-native-qa"}"#,
        )
        .unwrap();
        let credential = root.join("key.fixture");
        std::fs::write(&credential, "fixture-only").unwrap();
        assert!(validate_fixture(&root, "http://127.0.0.1:12345", &[credential.clone()]).is_ok());
        for origin in [
            "https://example.com",
            "http://localhost:12345",
            "http://127.0.0.1",
            "http://127.0.0.1:12345/?token=x",
        ] {
            assert!(validate_fixture(&root, origin, &[credential.clone()]).is_err());
        }
        assert!(validate_fixture(
            &root,
            "http://127.0.0.1:12345",
            &[root.join("missing.fixture")]
        )
        .is_err());
        std::fs::write(root.join("finance.sqlite3"), "not-a-fresh-fixture").unwrap();
        assert!(validate_fixture(&root, "http://127.0.0.1:12345", &[credential]).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
pub fn start(app: tauri::AppHandle) {
    if !enabled() {
        return;
    }
    std::thread::spawn(move || {
        let result = (|| -> Result<Value, FinanceError> {
            if std::env::var("CADENCE_FINANCE_QA_RESTART").as_deref() == Ok("1") {
                return super::qa_f10::restart(&app);
            }
            let origin = std::env::var("CADENCE_FINANCE_QA_RELAY")
                .map_err(|_| relay_client::failure("qa_config_required"))?;
            let bootstrap = std::fs::read_to_string(
                std::env::var("CADENCE_FINANCE_QA_BOOTSTRAP_FILE")
                    .map_err(|_| relay_client::failure("qa_config_required"))?,
            )
            .map_err(|_| relay_client::failure("qa_config_required"))?;
            let webhook = std::fs::read_to_string(
                std::env::var("CADENCE_FINANCE_QA_WEBHOOK_FILE")
                    .map_err(|_| relay_client::failure("qa_config_required"))?,
            )
            .map_err(|_| relay_client::failure("qa_config_required"))?;
            with_service(&app, |s| {
                telegram_sync::action(
                    s,
                    "configure",
                    json!({"endpoint":origin,"deviceId":"native-qa","bootstrap":bootstrap.trim()}),
                )
            })?;
            let p = with_service(&app, |s| telegram_sync::action(s, "pair", json!({})))?;
            let send = |id: i64, text: &str| -> Result<(), FinanceError> {
                let r=reqwest::blocking::Client::new().post(format!("{origin}/telegram/webhook")).header("x-telegram-bot-api-secret-token",webhook.trim()).header("content-type","application/json").body(json!({"update_id":id,"message":{"message_id":id,"date":chrono::Utc::now().timestamp(),"chat":{"id":777,"type":"private"},"from":{"id":777},"text":text}}).to_string()).send().map_err(|_|relay_client::failure("qa_webhook_failed"))?;
                if r.status() != 200 {
                    return Err(relay_client::failure("qa_webhook_failed"));
                }
                Ok(())
            };
            send(1, &format!("/start {}", p["challenge"].as_str().unwrap()))?;
            with_service(&app, |s| {
                telegram_sync::action(s, "approve", json!({"userId":777,"chatId":777}))
            })?;
            let preview = with_service(&app, |s| {
                telegram_sync::action(s, "reconcilePreview", json!({}))
            })?;
            with_service(&app, |s| {
                telegram_sync::action(s, "resume", json!({"previewToken":preview["previewToken"]}))
            })?;
            let count = || {
                with_service(&app, |s| {
                    let db = s.database.lock().unwrap();
                    Ok(json!(db.connection.query_row(
                        "SELECT count(*) FROM remote_source_links",
                        [],
                        |r| r.get::<_, i64>(0)
                    )?))
                })
                .ok()
                .and_then(|v| v.as_i64())
                .unwrap_or(-1)
            };
            crate::show_main(&app);
            wait(|| app.get_webview_window("main").is_some())?;
            send(2, "cfs 15k")?;
            wait(|| count() == 1)?;
            if let Some(w) = app.get_webview_window("main") {
                w.close()
                    .map_err(|_| relay_client::failure("qa_window_close"))?;
            }
            wait(|| app.get_webview_window("main").is_none())?;
            send(3, "mới ăn bún bò 40k mua bánh mì 15k")?;
            wait(|| count() == 3)?;
            // Exercise paused/crashed protocol recovery against the real HTTP relay,
            // while the same gate prevents a concurrent background commit.
            with_service(&app, |s| {
                let _gate = s
                    .sync_gate
                    .lock()
                    .map_err(|_| relay_client::failure("storage_error"))?;
                let credential = s
                    .secrets
                    .get("relay-device")?
                    .ok_or_else(|| relay_client::failure("qa_credential_missing"))?;
                let c = relay_client::RelayClient::new(&origin, credential)?;
                telegram_sync::action(s, "share", json!({"enabled":true}))?;
                telegram_sync::action(s, "sync", json!({}))?;
                if c.call("GET", "status", json!({}))?["snapshot"].is_null() {
                    return Err(relay_client::failure("qa_summary_missing"));
                }
                telegram_sync::action(s, "pause", json!({}))?;
                telegram_sync::action(s, "share", json!({"enabled":false}))?;
                if !c.call("GET", "status", json!({}))?["snapshot"].is_null() {
                    return Err(relay_client::failure("qa_privacy_failed"));
                }
                let (command, epoch) = {
                    let db = s.database.lock().unwrap();
                    let raw: String = db.connection.query_row(
                        "SELECT command FROM remote_command_receipts ORDER BY rowid LIMIT 1",
                        [],
                        |r| r.get(0),
                    )?;
                    (
                        serde_json::from_str::<Value>(&raw)
                            .map_err(|_| relay_client::failure("data_corrupt"))?,
                        storage::metadata(&db.connection)?.database_epoch,
                    )
                };
                // A server-side replacement permit has an unknown outcome, while this
                // authoritative desktop already has the original committed receipt.
                c.call("POST","sync/reconcile-recover",json!({"databaseEpoch":"qa-other-epoch","commands":[{"commandId":command["commandId"],"payloadDigest":command["payloadDigest"]}]}))?;
                let preview = telegram_sync::action(s, "reconcilePreview", json!({}))?;
                if preview["canResume"] != true {
                    return Err(relay_client::failure("qa_receipt_recovery_failed"));
                }
                telegram_sync::action(
                    s,
                    "resume",
                    json!({"previewToken":preview["previewToken"]}),
                )?;
                {
                    let db = s.database.lock().unwrap();
                    db.connection
                        .execute("UPDATE relay_state SET paused=1", [])?;
                }
                send(5, "cf 1k")?;
                let row = c.call("POST", "sync/claim", json!({}))?["commands"][0].clone();
                let mut begin = row.clone();
                begin["databaseEpoch"] = json!(epoch);
                let permit = c.call("POST", "sync/begin-apply", begin)?;
                let command: finance_input::Command =
                    serde_json::from_value(row["command"].clone())
                        .map_err(|_| relay_client::failure("qa_command_missing"))?;
                telegram_sync::prepare(s, &command, &permit, &epoch)?;
                c.call(
                    "POST",
                    "commands/cancel",
                    json!({"commandId":command.command_id}),
                )?;
                let preview = telegram_sync::action(s, "reconcilePreview", json!({}))?;
                if preview["canResume"] != true {
                    return Err(relay_client::failure("qa_paused_permit_failed"));
                }
                let local_rules = json!({"ruleRevision":1,"rules":[{"id":"qa-mirror-rule","pattern":"tea","product":"Tea","categoryId":"category-unknown","revision":1,"enabled":true,"sourceAnswerId":"qa-original-answer","scope":"exact","conditions":{},"priority":0,"effectiveFrom":0}]});
                {
                    let db = s.database.lock().unwrap();
                    db.connection.execute(
                        "UPDATE relay_state SET rule_mirror=?1",
                        [local_rules.to_string()],
                    )?;
                }
                let preview = telegram_sync::action(s, "reconcilePreview", json!({}))?;
                if preview["ruleConflict"] != true || preview["canResume"] != false {
                    return Err(relay_client::failure("qa_rule_conflict_missing"));
                }
                telegram_sync::action(
                    s,
                    "reconcileRules",
                    json!({"choice":"local","ifRuleRevision":preview["cloudRules"]["ruleRevision"]}),
                )?;
                let preview = telegram_sync::action(s, "reconcilePreview", json!({}))?;
                telegram_sync::action(
                    s,
                    "resume",
                    json!({"previewToken":preview["previewToken"]}),
                )?;
                Ok(json!({}))
            })?;
            let balance = with_service(&app, |s| {
                let db = s.database.lock().unwrap();
                Ok(json!(db
                    .connection
                    .query_row(
                        "SELECT sum(amount) FROM postings WHERE cash_account_id='account-default'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )?
                    .to_string()))
            })?;
            if balance != "-70000" {
                return Err(relay_client::failure("qa_wrong_balance"));
            }
            let mut f9 = json!({});
            if std::env::var("CADENCE_FINANCE_QA_F9").as_deref() == Ok("1") {
                f9 = cli_smoke(&app, &send)?;
            }
            let f10 = if std::env::var("CADENCE_FINANCE_QA_F10").as_deref() == Ok("1") {
                super::qa_f10::scenario(&app)?
            } else {
                json!(null)
            };
            crate::show_main(&app);
            wait(|| app.get_webview_window("main").is_some())?;
            let started = Instant::now();
            app.state::<workers::Workers>().stop();
            let stop_ms = started.elapsed().as_millis();
            if stop_ms > 15000 {
                return Err(relay_client::failure("qa_slow_shutdown"));
            }
            Ok(
                json!({"ok":true,"profile":"com.personal.oceanworkspace.financeqa","sourceCommands":3,"balance":balance,"closedWebviewKeptSync":true,"reopened":true,"workerStopped":true,"stopMs":stop_ms,"pausedPermitRecovered":true,"authoritativeReceiptRecovered":true,"pausedPrivacyCleared":true,"ruleMirrorRecovered":true,"f9":f9,"f10":f10}),
            )
        })();
        let report = result.unwrap_or_else(|e| json!({"ok":false,"error":e.code}));
        if let Ok(path) = database_path() {
            let _ = std::fs::write(
                path.with_file_name("native-result.json"),
                report.to_string(),
            );
        }
        app.exit(if report["ok"] == true { 0 } else { 1 });
    });
}
