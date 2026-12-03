use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
static CANCELLED: AtomicBool = AtomicBool::new(false);
pub fn cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}
fn change_key(meta: &storage::Metadata, mut status: Value) -> Value {
    status.as_object_mut().map(|s| s.remove("lastSync"));
    json!([
        meta.database_epoch,
        meta.finance_revision,
        meta.market_revision,
        status
    ])
}
fn notification_key(c: &rusqlite::Connection) -> Result<Value, FinanceError> {
    let mut status = telegram_sync::status(c)?;
    let mut q = c.prepare("SELECT provider,status FROM market_status ORDER BY provider")?;
    let providers = q
        .query_map([], |r| {
            Ok(json!({"provider":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    status["marketProviders"] = json!(providers);
    Ok(change_key(&storage::metadata(c)?, status))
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
                        let (auto, telegram, before) = {
                            let db = s
                                .database
                                .lock()
                                .map_err(|_| relay_client::failure("storage_error"))?;
                            let telegram = telegram_sync::status(&db.connection)?;
                            let before = notification_key(&db.connection)?;
                            (
                                market::query(&db.connection)?["autoPrices"] == true,
                                telegram,
                                before,
                            )
                        };
                        let mut relay_error = None;
                        let result = (|| -> Result<Value, FinanceError> {
                            if auto {
                                market::refresh_auto(s)?;
                            }
                            if telegram["enabled"] == true {
                                if let Err(e) = telegram_sync::cycle(s) {
                                    relay_error = Some(e.code.clone());
                                    return Err(e);
                                }
                            }
                            Ok(json!({}))
                        })();
                        {
                            let db = s
                                .database
                                .lock()
                                .map_err(|_| relay_client::failure("storage_error"))?;
                            let m = storage::metadata(&db.connection)?;
                            if let Some(ref code) = relay_error {
                                db.connection.execute(
                                    "UPDATE relay_state SET error_code=?1 WHERE id=1",
                                    [code],
                                )?;
                            }
                            if before != notification_key(&db.connection)? {
                                let _=app.emit("finance-changed",json!({"databaseEpoch":m.database_epoch,"financeRevision":m.finance_revision,"marketRevision":m.market_revision,"affectedScopes":["portfolio","overview","reports","settings"]}));
                            }
                        }
                        result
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_op_sync_does_not_refresh_views_but_real_changes_do() {
        let m = storage::Metadata {
            database_epoch: "qa-A".into(),
            finance_revision: 10,
            market_revision: 2,
        };
        let before = change_key(
            &m,
            json!({"paused":true,"lastSync":1,"remote":{"pending":0},"rules":{"ruleRevision":1}}),
        );
        let status =
            json!({"paused":true,"lastSync":2,"remote":{"pending":0},"rules":{"ruleRevision":1}});
        assert_eq!(before, change_key(&m, status.clone()));
        for key in ["finance", "market", "epoch", "status"] {
            let mut m = m.clone();
            let mut s = status.clone();
            match key {
                "finance" => m.finance_revision += 1,
                "market" => m.market_revision += 1,
                "epoch" => m.database_epoch = "qa-B".into(),
                _ => s["remote"]["pending"] = json!(1),
            };
            assert_ne!(before, change_key(&m, s));
        }
    }
    #[test]
    fn provider_status_and_failed_cycle_state_remain_visible_without_new_quotes() {
        let s = FinanceService::open(std::path::Path::new(":memory:")).unwrap();
        let db = s.database.lock().unwrap();
        let c = &db.connection;
        c.execute("INSERT INTO market_status(provider,status,failures,next_at,last_success) VALUES('coingecko','ok',0,1,1)",[]).unwrap();
        let before = notification_key(c).unwrap();
        c.execute("UPDATE market_status SET next_at=2,last_success=2", [])
            .unwrap();
        assert_eq!(before, notification_key(c).unwrap());
        c.execute(
            "UPDATE market_status SET status='rate_limited',failures=1",
            [],
        )
        .unwrap();
        assert_ne!(before, notification_key(c).unwrap());
        let before = notification_key(c).unwrap();
        c.execute("UPDATE relay_state SET paused=1,reconcile_required=1,error_code='epoch_reconcile_required'",[]).unwrap();
        assert_ne!(before, notification_key(c).unwrap());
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
