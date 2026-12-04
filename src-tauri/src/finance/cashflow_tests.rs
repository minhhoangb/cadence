use super::*;
use serde_json::{json, Value};
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn q(s: &FinanceService, method: &str, params: Value) -> Value {
    s.query(QueryRequest {
        method: method.into(),
        params,
    })
    .unwrap()["result"]
        .clone()
}
fn m(s: &FinanceService, method: &str, params: Value) -> Result<Value, FinanceError> {
    let status = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":method,"params":params,"expectedDatabaseEpoch":status["databaseEpoch"],"ifRevision":status["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|v|v["result"].clone())
}
fn entry(kind: &str, account: &str, amount: &str, date: &str) -> Value {
    json!({"kind":kind,"accountId":account,"amount":amount,"date":date,"note":"fixture"})
}
fn account(s: &FinanceService, name: &str) -> String {
    m(
        s,
        "finance.accounts.create",
        json!({"name":name,"kind":"bank"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn all(s: &FinanceService) -> Value {
    q(
        s,
        "finance.cashflow.workspace",
        json!({"from":"2026-01-01","to":"2026-12-31","asOf":"2026-11-30"}),
    )
}

#[test]
fn cashflow_transfer_and_refund() {
    let s = service();
    let a = "account-default";
    let b = account(&s, "B");
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":a,"amount":"10000000","date":"2026-01-01"}),
    )
    .unwrap();
    let mut income = entry("income", a, "5000000", "2026-01-02");
    income["incomeGroup"] = json!("active");
    income["source"] = json!("Salary");
    m(&s, "finance.cashflow.create", income).unwrap();
    m(
        &s,
        "finance.transfers.create",
        json!({"accountId":a,"toAccountId":b,"amount":"2000000","fee":"10000","date":"2026-01-03"}),
    )
    .unwrap();
    let expense = m(
        &s,
        "finance.cashflow.create",
        entry("expense", &b, "300000", "2026-01-04"),
    )
    .unwrap();
    m(&s,"finance.cashflow.refund",json!({"lineId":expense["splits"][0]["id"],"accountId":b,"amount":"100000","date":"2026-01-05"})).unwrap();
    let state = all(&s);
    assert_eq!(state["summary"]["income"], "5000000");
    assert_eq!(state["summary"]["expense"], "210000");
    assert_eq!(state["summary"]["totalCash"], "14790000");
    let accounts = state["accounts"]["items"].as_array().unwrap();
    assert_eq!(
        accounts.iter().find(|v| v["id"] == a).unwrap()["balance"],
        "12990000"
    );
    assert_eq!(
        accounts.iter().find(|v| v["id"] == b).unwrap()["balance"],
        "1800000"
    );
    assert_eq!(
        q(
            &s,
            "finance.overview",
            json!({"from":"2026-01-01","to":"2026-12-31","asOf":"2026-11-30"})
        )["summary"],
        state["summary"]
    );
}

#[test]
fn split_correction_void_and_refund_dates() {
    let s = service();
    let category =
        m(&s, "finance.categories.create", json!({"name":"Food"})).unwrap()["id"].clone();
    let mut e = entry("expense", "account-default", "100", "2026-01-31");
    e["splits"] = json!([{"categoryId":category,"amount":"60"},{"categoryId":"category-unknown","amount":"30"}]);
    assert_eq!(
        m(&s, "finance.cashflow.create", e.clone())
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(all(&s)["transactions"]["total"], 0);
    e["splits"][1]["amount"] = json!("40");
    let original = m(&s, "finance.cashflow.create", e.clone()).unwrap();
    let refund=m(&s,"finance.cashflow.refund",json!({"lineId":original["splits"][0]["id"],"accountId":"account-default","amount":"20","date":"2026-02-01"})).unwrap();
    assert_eq!(
        q(
            &s,
            "finance.cashflow.workspace",
            json!({"from":"2026-01-01","to":"2026-01-31"})
        )["summary"]["expense"],
        "100"
    );
    assert_eq!(
        q(
            &s,
            "finance.cashflow.workspace",
            json!({"from":"2026-02-01","to":"2026-02-28"})
        )["summary"]["expense"],
        "-20"
    );
    assert_eq!(
        m(
            &s,
            "finance.cashflow.void",
            json!({"id":original["id"],"reason":"Correction"})
        )
        .unwrap_err()
        .code,
        "has_dependents"
    );
    assert_eq!(m(&s,"finance.cashflow.refund",json!({"lineId":original["splits"][0]["id"],"accountId":"account-default","amount":"41","date":"2026-02-02"})).unwrap_err().code,"invalid_params");
    m(
        &s,
        "finance.cashflow.void",
        json!({"id":refund["id"],"reason":"Wrong refund"}),
    )
    .unwrap();
    e["amount"] = json!("200");
    e["splits"] = json!([{"categoryId":category,"amount":"200"}]);
    let replacement = m(
        &s,
        "finance.cashflow.update",
        json!({"id":original["id"],"entry":e,"reason":"Correct amount"}),
    )
    .unwrap();
    assert_eq!(all(&s)["summary"]["expense"], "200");
    assert_eq!(all(&s)["transactions"]["total"], 1);
    m(
        &s,
        "finance.cashflow.void",
        json!({"id":replacement["id"],"reason":"Undo"}),
    )
    .unwrap();
    assert_eq!(all(&s)["summary"]["expense"], "0");
    assert_eq!(
        q(
            &s,
            "finance.cashflow.list",
            json!({"history":true,"limit":100})
        )["total"],
        6
    );
}

#[test]
fn tracked_balance_opening_reconcile_archive_and_future_rejection() {
    let s = service();
    m(
        &s,
        "finance.cashflow.create",
        entry(
            "expense",
            "account-default",
            "9007199254740993",
            "2026-01-01",
        ),
    )
    .unwrap();
    assert_eq!(
        all(&s)["accounts"]["items"][0]["balance"],
        "-9007199254740993"
    );
    assert_eq!(all(&s)["accounts"]["items"][0]["balanceStatus"], "tracked");
    assert!(m(
        &s,
        "finance.accounts.reconcile",
        json!({"accountId":"account-default","amount":"1000","date":"2026-01-02","reason":""})
    )
    .is_err());
    m(&s,"finance.accounts.reconcile",json!({"accountId":"account-default","amount":"1000","date":"2026-01-02","reason":"Statement"})).unwrap();
    assert_eq!(all(&s)["accounts"]["items"][0]["balance"], "1000");
    assert_eq!(all(&s)["summary"]["income"], "0");
    assert!(m(
        &s,
        "finance.cashflow.create",
        entry("income", "account-default", "10", "9999-01-01")
    )
    .is_err());
    assert!(m(
        &s,
        "finance.cashflow.create",
        entry("expense", "account-default", "10", "2026-02-30")
    )
    .is_err());
    let b = account(&s, "Archived");
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":b,"amount":"200","date":"2026-01-01"}),
    )
    .unwrap();
    assert!(m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":b,"amount":"200","date":"2026-01-01"})
    )
    .is_err());
    m(
        &s,
        "finance.accounts.archive",
        json!({"id":b,"archived":true}),
    )
    .unwrap();
    assert!(m(
        &s,
        "finance.cashflow.create",
        entry("expense", &b, "20", "2026-01-02")
    )
    .is_err());
    assert_eq!(all(&s)["summary"]["totalCash"], "1200");
}

#[test]
fn recurring_month_end_is_draft_and_confirmation_is_unique() {
    let s = service();
    let rule=m(&s,"finance.recurring.create",json!({"name":"Payday","startDate":"2026-01-31","frequency":"monthly","interval":1,"entry":entry("income","account-default","500","2026-01-31")})).unwrap();
    let due = q(
        &s,
        "finance.recurring.due",
        json!({"asOf":"2026-03-31","limit":100}),
    );
    let dates: Vec<_> = due["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["date"].as_str().unwrap())
        .collect();
    assert_eq!(dates, vec!["2026-01-31", "2026-02-28", "2026-03-31"]);
    assert_eq!(all(&s)["summary"]["income"], "0");
    let first = m(
        &s,
        "finance.recurring.confirm",
        json!({"ruleId":rule["id"],"date":"2026-02-28"}),
    )
    .unwrap();
    let second = m(
        &s,
        "finance.recurring.confirm",
        json!({"ruleId":rule["id"],"date":"2026-02-28"}),
    )
    .unwrap();
    assert_eq!(first["id"], second["id"]);
    assert_eq!(all(&s)["summary"]["income"], "500");
    assert!(m(
        &s,
        "finance.recurring.confirm",
        json!({"ruleId":rule["id"],"date":"2026-03-28"})
    )
    .is_err());
    assert_eq!(
        q(&s, "finance.recurring.due", json!({"asOf":"2026-03-31"}))["total"],
        2
    );
}

#[test]
fn list_filters_pagination_and_balanced_immutable_journal() {
    let s = service();
    for amount in ["10", "20", "30"] {
        m(
            &s,
            "finance.cashflow.create",
            entry("expense", "account-default", amount, "2026-01-01"),
        )
        .unwrap();
    }
    let page = q(
        &s,
        "finance.cashflow.list",
        json!({"from":"2026-01-01","to":"2026-01-31","limit":2,"fields":["id","amount"]}),
    );
    assert_eq!(page["total"], 3);
    assert_eq!(page["nextOffset"], 2);
    assert_eq!(page["items"][0]["amount"], "30");
    assert!(page["items"][0].get("note").is_none());
    assert_eq!(
        q(
            &s,
            "finance.cashflow.list",
            json!({"keyword":"fixture","offset":2,"limit":2})
        )["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let db = s.database.lock().unwrap();
    assert_eq!(db.connection.query_row("SELECT count(*) FROM (SELECT event_id FROM postings GROUP BY event_id HAVING sum(amount) != 0)",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert!(db
        .connection
        .execute("UPDATE postings SET amount=0", [])
        .is_err());
    assert!(db.connection.execute("DELETE FROM events", []).is_err());
}

#[test]
fn restore_is_audited_and_cannot_duplicate_a_replacement_chain() {
    let s = service();
    let e = entry("income", "account-default", "100", "2026-01-01");
    let original = m(&s, "finance.cashflow.create", e.clone()).unwrap();
    m(
        &s,
        "finance.cashflow.void",
        json!({"id":original["id"],"reason":"Void"}),
    )
    .unwrap();
    let restored = m(
        &s,
        "finance.cashflow.restore",
        json!({"id":original["id"],"reason":"Undo void"}),
    )
    .unwrap();
    let mut new = e;
    new["amount"] = json!("200");
    m(
        &s,
        "finance.cashflow.update",
        json!({"id":restored["id"],"entry":new,"reason":"Edit restored"}),
    )
    .unwrap();
    assert!(m(
        &s,
        "finance.cashflow.restore",
        json!({"id":original["id"],"reason":"Would duplicate"})
    )
    .is_err());
    assert_eq!(all(&s)["summary"]["income"], "200");
}

#[test]
fn migration_v1_has_a_consistent_backup_and_preserves_epoch_and_settings() {
    let path = std::env::temp_dir().join(format!(
        "cadence-f2-migrate-{}.sqlite3",
        storage::new_epoch().unwrap()
    ));
    let epoch = storage::new_epoch().unwrap();
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(include_str!("migrations/001_initial.sql"))
            .unwrap();
        c.execute("INSERT INTO finance_meta VALUES(1,?1,7,0)", [&epoch])
            .unwrap();
        c.execute("UPDATE finance_settings SET display_name='Keep me'", [])
            .unwrap();
    }
    {
        let s = FinanceService::open(&path).unwrap();
        let status = s
            .query(QueryRequest {
                method: "finance.status".into(),
                params: json!({}),
            })
            .unwrap();
        assert_eq!(status["databaseEpoch"], epoch);
        assert_eq!(status["financeRevision"], 7);
        assert_eq!(status["result"]["schemaVersion"], 8);
        assert_eq!(
            q(&s, "finance.settings.get", json!({}))["displayName"],
            "Keep me"
        );
        assert_eq!(all(&s)["accounts"]["total"], 1);
    }
    let backups: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&format!("finance-v1-{}-", &epoch[..8]))
        })
        .collect();
    assert_eq!(backups.len(), 1);
    {
        let c = rusqlite::Connection::open(&backups[0]).unwrap();
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            c.query_row("SELECT display_name FROM finance_settings", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Keep me"
        );
    }
    std::fs::remove_file(&path).unwrap();
    for backup in backups {
        std::fs::remove_file(backup).unwrap();
    }
}

#[test]
fn invalid_recurring_templates_do_not_save_and_overflow_rolls_back() {
    let s = service();
    let mut bad = entry("expense", "account-default", "100", "2026-01-01");
    bad["splits"] = json!([{"categoryId":"category-unknown","amount":"99"}]);
    assert!(m(&s,"finance.recurring.create",json!({"name":"Invalid","startDate":"2026-01-01","frequency":"monthly","interval":1,"entry":bad})).is_err());
    assert_eq!(q(&s, "finance.recurring.list", json!({}))["total"], 0);
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"9223372036854775807","date":"2026-01-01"}),
    )
    .unwrap();
    assert!(m(
        &s,
        "finance.cashflow.create",
        entry("income", "account-default", "1", "2026-01-02")
    )
    .is_err());
    assert_eq!(all(&s)["summary"]["totalCash"], "9223372036854775807");
}

#[test]
fn reconcile_preview_uses_selected_date_and_rejects_changed_inputs() {
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"1000","date":"2026-01-01"}),
    )
    .unwrap();
    m(
        &s,
        "finance.cashflow.create",
        entry("income", "account-default", "500", "2026-02-01"),
    )
    .unwrap();
    let preview = q(
        &s,
        "finance.accounts.previewReconcile",
        json!({"accountId":"account-default","amount":"1200","date":"2026-01-31"}),
    );
    assert_eq!(preview["recordedBalance"], "1000");
    assert_eq!(preview["difference"], "200");
    assert_eq!(m(&s,"finance.accounts.reconcile",json!({"accountId":"account-default","amount":"1300","date":"2026-01-31","reason":"Statement","previewToken":preview["previewToken"]})).unwrap_err().code,"stale_snapshot");
    m(&s,"finance.accounts.reconcile",json!({"accountId":"account-default","amount":"1200","date":"2026-01-31","reason":"Statement","previewToken":preview["previewToken"]})).unwrap();
    assert_eq!(all(&s)["summary"]["totalCash"], "1700");
}

#[test]
fn recurring_far_offset_does_not_drop_or_duplicate_due_dates() {
    let s = service();
    let r=m(&s,"finance.recurring.create",json!({"name":"Daily","startDate":"0001-01-01","frequency":"daily","interval":1,"entry":entry("income","account-default","1","2026-01-01")})).unwrap();
    let last = q(
        &s,
        "finance.recurring.due",
        json!({"asOf":"2026-01-01","offset":739616,"limit":1}),
    );
    assert_eq!(last["total"], 739617);
    assert_eq!(last["items"][0]["date"], "2026-01-01");
    assert_eq!(last["nextOffset"], Value::Null);
    m(
        &s,
        "finance.recurring.confirm",
        json!({"ruleId":r["id"],"date":"0001-01-01"}),
    )
    .unwrap();
    let last = q(
        &s,
        "finance.recurring.due",
        json!({"asOf":"2026-01-01","offset":739615,"limit":1}),
    );
    assert_eq!(last["total"], 739616);
    assert_eq!(last["items"][0]["date"], "2026-01-01");
}

#[test]
fn keyword_search_handles_vietnamese_case_without_matching_json_field_names() {
    let s = service();
    let mut e = entry("expense", "account-default", "10", "2026-01-01");
    e["note"] = json!("BÚN BÒ và CÀ PHÊ");
    m(&s, "finance.cashflow.create", e).unwrap();
    assert_eq!(
        q(&s, "finance.cashflow.list", json!({"keyword":"bún bò"}))["total"],
        1
    );
    assert_eq!(
        q(&s, "finance.cashflow.list", json!({"keyword":"CÀ PHÊ"}))["total"],
        1
    );
    assert_eq!(
        q(&s, "finance.cashflow.list", json!({"keyword":"accountId"}))["total"],
        0
    );
}

#[test]
fn reversal_and_account_changing_corrections_cannot_overflow_cash() {
    let s = service();
    let max = "9223372036854775807";
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":max,"date":"2026-01-01"}),
    )
    .unwrap();
    m(
        &s,
        "finance.budget.assign",
        json!({"month":"2026-01","categoryId":"category-unknown","amount":max}),
    )
    .unwrap();
    let expense = m(
        &s,
        "finance.cashflow.create",
        entry("expense", "account-default", max, "2026-01-02"),
    )
    .unwrap();
    m(
        &s,
        "finance.cashflow.create",
        entry("income", "account-default", max, "2026-01-03"),
    )
    .unwrap();
    assert_eq!(
        m(
            &s,
            "finance.cashflow.void",
            json!({"id":expense["id"],"reason":"Would overflow"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    let b = account(&s, "Other account");
    assert_eq!(
        m(
            &s,
            "finance.cashflow.update",
            json!({"id":expense["id"],"entry":entry("expense",&b,max,"2026-01-02"),"reason":"Move"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(all(&s)["summary"]["totalCash"], max);
    assert_eq!(
        q(&s, "finance.cashflow.get", json!({"id":expense["id"]}))["status"],
        "active"
    );
    // Replacing in the same account is valid after the whole atomic correction.
    m(&s,"finance.cashflow.update",json!({"id":expense["id"],"entry":entry("expense","account-default",max,"2026-01-02"),"reason":"Note correction"})).unwrap();
    assert_eq!(all(&s)["summary"]["totalCash"], max);
}

#[test]
fn backdated_entry_cannot_make_a_historical_balance_overflow() {
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"9223372036854775807","date":"2026-01-01"}),
    )
    .unwrap();
    m(
        &s,
        "finance.cashflow.create",
        entry("expense", "account-default", "1", "2026-01-03"),
    )
    .unwrap();
    assert_eq!(
        m(
            &s,
            "finance.cashflow.create",
            entry("income", "account-default", "1", "2026-01-02")
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(
        q(&s, "finance.accounts.list", json!({"asOf":"2026-01-02"}))["items"][0]["balance"],
        "9223372036854775807"
    );
}

#[test]
fn restore_preserves_a_maximum_length_note_and_records_its_reason_separately() {
    let s = service();
    let mut e = entry("expense", "account-default", "10", "2026-01-01");
    let note = "n".repeat(4000);
    e["note"] = json!(note);
    let original = m(&s, "finance.cashflow.create", e).unwrap();
    m(
        &s,
        "finance.cashflow.void",
        json!({"id":original["id"],"reason":"Void"}),
    )
    .unwrap();
    let restored = m(
        &s,
        "finance.cashflow.restore",
        json!({"id":original["id"],"reason":"Undo void"}),
    )
    .unwrap();
    assert_eq!(restored["note"], note);
    assert_eq!(restored["reason"], "Undo void");
}
