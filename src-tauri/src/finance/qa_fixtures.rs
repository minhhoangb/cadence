use super::*;
// This fixture bypasses repeated write validation, but uses the actual balanced
// journal writer and canonical cashflow payloads; no production path is opened.
pub(super) fn seed(s: &FinanceService, count: usize) {
    let mut db = s.database.lock().unwrap();
    let tx = db.connection.transaction().unwrap();
    for i in 0..count {
        let id = format!("perf-{i:06}");
        let date = format!("2025-{:02}-{:02}", i % 12 + 1, (i / 12) % 28 + 1);
        let income = i % 10 == 0;
        let kind = if income { "income" } else { "expense" };
        let amount = if income { 10000 } else { 100 };
        let payload: cashflow::Entry = serde_json::from_value(json!({"kind":kind,"accountId":"account-default","amount":amount.to_string(),"date":date,"categoryId":if income {Value::Null} else {json!("category-unknown")},"note":if i%97==0 {"Cà phê fixture"} else {"Large history fixture"}})).unwrap();
        let payload = serde_json::to_value(payload).unwrap();
        ledger::post_event(
            &tx,
            ledger::Event {
                id: &id,
                date: &date,
                kind,
                account_id: "account-default",
                to_account_id: None,
                amount,
                payload: &payload,
                reversal_of: None,
                replacement_of: None,
                refund_line_id: None,
                audit_reason: None,
            },
            &[
                ledger::Posting {
                    ledger_account: "cash:account-default".into(),
                    cash_account_id: Some("account-default".into()),
                    category_id: None,
                    amount: if income { amount } else { -amount },
                },
                ledger::Posting {
                    ledger_account: if income {
                        "income:active"
                    } else {
                        "expense:category-unknown"
                    }
                    .into(),
                    cash_account_id: None,
                    category_id: if income {
                        None
                    } else {
                        Some("category-unknown".into())
                    },
                    amount: if income { -amount } else { amount },
                },
            ],
        )
        .unwrap();
        if !income {
            tx.execute("INSERT INTO expense_lines(id,event_id,category_id,amount) VALUES(?1,?2,'category-unknown',?3)", rusqlite::params![format!("line-{i:06}"), id, amount]).unwrap();
        }
    }
    tx.commit().unwrap();
}

#[cfg(windows)]
pub(super) fn memory() -> Value {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        faults: u32,
        peak: usize,
        working: usize,
        peak_pool: usize,
        pool: usize,
        peak_nonpaged: usize,
        nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut Counters,
            size: u32,
        ) -> i32;
    }
    let mut c = Counters::default();
    c.cb = std::mem::size_of::<Counters>() as u32;
    assert_ne!(
        unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut c,
                std::mem::size_of::<Counters>() as u32,
            )
        },
        0
    );
    json!({"workingSetBytes":c.working,"privateBytes":c.private,"peakWorkingSetBytes":c.peak})
}
#[cfg(not(windows))]
pub(super) fn memory() -> Value {
    json!({"unavailable":true})
}
