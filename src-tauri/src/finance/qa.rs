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
    let root = std::env::var("NHIP_FINANCE_QA_DIR")
        .map_err(|_| relay_client::failure("qa_config_required"))?;
    let path = PathBuf::from(root);
    if !path.is_absolute() {
        return Err(relay_client::failure("qa_config_required"));
    }
    Ok(path.join("finance.sqlite3"))
}
pub fn enable(app: &tauri::AppHandle) -> Result<(), FinanceError> {
    if !std::env::args().any(|a| a == "--finance-qa-smoke") {
        return Ok(());
    }
    if app.config().identifier != "com.personal.oceanworkspace.financeqa" {
        return Err(relay_client::failure("qa_profile_required"));
    }
    database_path()?;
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
pub fn start(app: tauri::AppHandle) {
    if !enabled() {
        return;
    }
    std::thread::spawn(move || {
        let result = (|| -> Result<Value, FinanceError> {
            let origin = std::env::var("NHIP_FINANCE_QA_RELAY")
                .map_err(|_| relay_client::failure("qa_config_required"))?;
            let bootstrap = std::fs::read_to_string(
                std::env::var("NHIP_FINANCE_QA_BOOTSTRAP_FILE")
                    .map_err(|_| relay_client::failure("qa_config_required"))?,
            )
            .map_err(|_| relay_client::failure("qa_config_required"))?;
            let webhook = std::fs::read_to_string(
                std::env::var("NHIP_FINANCE_QA_WEBHOOK_FILE")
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
            crate::show_main(&app);
            wait(|| app.get_webview_window("main").is_some())?;
            let started = Instant::now();
            app.state::<workers::Workers>().stop();
            let stop_ms = started.elapsed().as_millis();
            if stop_ms > 15000 {
                return Err(relay_client::failure("qa_slow_shutdown"));
            }
            Ok(
                json!({"ok":true,"profile":"com.personal.oceanworkspace.financeqa","sourceCommands":3,"balance":balance,"closedWebviewKeptSync":true,"reopened":true,"workerStopped":true,"stopMs":stop_ms,"pausedPermitRecovered":true,"authoritativeReceiptRecovered":true,"pausedPrivacyCleared":true,"ruleMirrorRecovered":true}),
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
