use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
static CANCELLED: AtomicBool = AtomicBool::new(false);
pub fn cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}
use std::{
    sync::Condvar,
    thread::{self, JoinHandle},
    time::Duration,
};
#[derive(Default)]
pub struct Workers {
    stop: Arc<(Mutex<bool>, Condvar)>,
    join: Mutex<Option<JoinHandle<()>>>,
}
impl Workers {
    pub fn start(&self, app: tauri::AppHandle) {
        CANCELLED.store(false, Ordering::SeqCst);
        let stop = self.stop.clone();
        let mut handle = self.join.lock().unwrap();
        if handle.is_some() {
            return;
        }
        *handle = Some(thread::spawn(move || {
            let mut failures = 0u32;
            loop {
                if *stop.0.lock().unwrap() {
                    break;
                }
                let exists = super::database_path(&app).is_ok_and(|p| p.exists());
                if exists {
                    let result = with_service(&app, |s| {
                        let (auto, telegram) = {
                            let db = s
                                .database
                                .lock()
                                .map_err(|_| relay_client::failure("storage_error"))?;
                            (
                                market::query(&db.connection)?["autoPrices"] == true,
                                telegram_sync::status(&db.connection)?,
                            )
                        };
                        let mut changed = false;
                        if auto {
                            let result = market::refresh_auto(s)?;
                            changed = result["result"]["updated"].as_u64().unwrap_or(0) > 0;
                        }
                        if telegram["enabled"] == true {
                            if let Err(e) = telegram_sync::cycle(s) {
                                let db = s
                                    .database
                                    .lock()
                                    .map_err(|_| relay_client::failure("storage_error"))?;
                                db.connection.execute(
                                    "UPDATE relay_state SET error_code=?1 WHERE id=1",
                                    [&e.code],
                                )?;
                                return Err(e);
                            }
                            changed = true;
                        }
                        if changed {
                            let db = s
                                .database
                                .lock()
                                .map_err(|_| relay_client::failure("storage_error"))?;
                            let m = storage::metadata(&db.connection)?;
                            let _=app.emit("finance-changed",json!({"databaseEpoch":m.database_epoch,"financeRevision":m.finance_revision,"marketRevision":m.market_revision,"affectedScopes":["portfolio","overview","reports","settings"]}));
                        }
                        Ok(json!({}))
                    });
                    failures = if result.is_err() {
                        (failures + 1).min(6)
                    } else {
                        0
                    };
                }
                let wait = if failures == 0 {
                    5
                } else {
                    (1u64 << failures).min(60)
                };
                let guard = stop.0.lock().unwrap();
                if *guard {
                    break;
                }
                let _ = stop.1.wait_timeout(guard, Duration::from_secs(wait));
            }
        }));
    }
    pub fn stop(&self) {
        CANCELLED.store(true, Ordering::SeqCst);
        *self.stop.0.lock().unwrap() = true;
        self.stop.1.notify_all();
        if let Some(thread) = self.join.lock().unwrap().take() {
            let _ = thread.join();
        }
    }
}
pub fn pause_restore(c: &rusqlite::Connection) -> Result<(), FinanceError> {
    c.execute(
        "UPDATE relay_state SET paused=1,reconcile_required=1 WHERE id=1",
        [],
    )?;
    let pending: i64 = c.query_row(
        "SELECT count(*) FROM remote_command_permits WHERE status='permitted'",
        [],
        |r| r.get(0),
    )?;
    if pending > 0 {
        return Err(FinanceError::new(
            "remote_apply_in_flight",
            "Reconcile in-flight remote permits before restoring. Sync is paused.",
        ));
    }
    Ok(())
}
pub fn stage_restore(
    from: &rusqlite::Connection,
    to: &rusqlite::Transaction,
    epoch: &str,
) -> Result<(), FinanceError> {
    let fenced: bool = from.query_row("SELECT writer_fenced FROM relay_state", [], |r| r.get(0))?;
    to.execute(
        "UPDATE relay_state SET writer_fenced=?1 WHERE id=1",
        [fenced],
    )?;
    let (endpoint, device, enabled, share): (String, String, bool, bool) = from.query_row(
        "SELECT endpoint,device_id,enabled,share_summary FROM relay_state WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    to.execute("UPDATE relay_state SET endpoint=?1,device_id=?2,enabled=?3,share_summary=?4,paused=1,reconcile_required=1,database_epoch=?5,last_sync=NULL,error_code='epoch_reconcile_required',remote_status='{}' WHERE id=1",rusqlite::params![endpoint,device,enabled,share,epoch])?;
    to.execute("UPDATE market_config SET auto_prices=0 WHERE id=1", [])?;
    Ok(())
}
