use super::*;
use serde_json::{json, Value};
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn q(s: &FinanceService, m: &str, p: Value) -> Value {
    s.query(QueryRequest {
        method: m.into(),
        params: p,
    })
    .unwrap()["result"]
        .clone()
}
fn m(s: &FinanceService, method: &str, p: Value) -> Result<Value, FinanceError> {
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":method,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|r|r["result"].clone())
}
fn create(s: &FinanceService, mode: &str, amount: &str, rate: &str, method: &str) -> String {
    m(s,"finance.debts.create",json!({"name":"Home loan","kind":"loan","creditor":"Bank","mode":mode,"principal":amount,"date":"2024-01-31","terms":{"annualRate":rate,"months":12,"method":method,"firstDueDate":"2024-02-29"}})).unwrap()["id"].as_str().unwrap().into()
}
#[test]
fn debts_zero_pmt_and_declining_schedule() {
    for (method, rate, interest) in [("pmt", "0", "0"), ("equal_principal", "0.12", "120000")] {
        let s = service();
        let id = create(&s, "opening", "12000000", rate, method);
        let v = q(
            &s,
            "finance.debts.schedule",
            json!({"id":id,"asOf":"2024-01-31","limit":100}),
        );
        let rows = v["items"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        assert_eq!(rows[0]["principal"], "1000000");
        assert_eq!(rows[0]["interest"], interest);
        assert_eq!(rows[0]["date"], "2024-02-29");
        assert_eq!(rows[1]["date"], "2024-03-29");
        assert_eq!(rows[11]["balance"], "0");
        assert_eq!(
            q(&s, "finance.overview", json!({"asOf":"2024-01-31"}))["summary"]["totalCash"],
            "0"
        );
    }
}
#[test]
fn debts_borrow_payment_budget_and_expense() {
    let s = service();
    let id = create(&s, "borrow", "10000000", "0.12", "pmt");
    let o = q(&s, "finance.overview", json!({"asOf":"2024-01-31"}));
    assert_eq!(o["summary"]["income"], "0");
    assert_eq!(o["summary"]["totalCash"], "10000000");
    assert_eq!(o["metrics"]["totalDebt"], "10000000");
    assert_eq!(o["metrics"]["recordedNetWorth"], "0");
    m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-29","principal":"1000000","interest":"100000","fee":"5000","categoryId":"category-unknown"})).unwrap();
    let o = q(
        &s,
        "finance.overview",
        json!({"asOf":"2024-02-29","from":"2024-01-01"}),
    );
    assert_eq!(o["summary"]["totalCash"], "8895000");
    assert_eq!(o["summary"]["expense"], "105000");
    assert_eq!(o["metrics"]["totalDebt"], "9000000");
    assert_eq!(o["metrics"]["recordedNetWorth"], "-105000");
    let b = q(&s, "finance.budget.get", json!({"month":"2024-02"}));
    assert_eq!(b["summary"]["fundingOutflow"], "1000000");
    assert_eq!(b["summary"]["expense"], "105000");
    assert_eq!(b["categories"][0]["id"].is_string(), true);
}
#[test]
fn debts_calendar_rounding_balloon_and_no_auto_payment() {
    let s = service();
    for method in ["pmt", "equal_principal", "interest_only", "custom"] {
        let id=m(&s,"finance.debts.create",json!({"name":"Rounding","kind":"loan","mode":"opening","principal":"1001","date":"2023-12-31","terms":{"annualRate":"0.12","months":3,"method":method,"customPayment":if method=="custom"{"20"}else{"0"},"firstDueDate":"2024-01-31"}})).unwrap()["id"].as_str().unwrap().to_owned();
        let r = q(
            &s,
            "finance.debts.schedule",
            json!({"id":id,"asOf":"2024-04-01","limit":100}),
        );
        let rows = r["items"].as_array().unwrap();
        assert_eq!(rows[1]["date"], "2024-02-29");
        assert_eq!(rows[2]["date"], "2024-03-31");
        assert_eq!(rows[2]["balance"], "0");
        assert_eq!(
            rows.iter()
                .map(|r| r["principal"].as_str().unwrap().parse::<i64>().unwrap())
                .sum::<i64>(),
            1001
        );
        assert_eq!(r["outstanding"], "1001");
        assert_eq!(rows[0]["status"], "overdue");
    }
}
#[test]
fn debts_prepay_rate_change_retains_past_and_actuals() {
    let s = service();
    let id = create(&s, "opening", "12000000", "0.12", "equal_principal");
    let p=m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-29","principal":"3000000","interest":"120000","fee":"10000","categoryId":"category-unknown"})).unwrap();
    let before = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-03-01","limit":100}),
    );
    assert_eq!(before["items"][0]["principal"], "1000000");
    assert_eq!(before["items"][0]["status"], "paid");
    assert_eq!(before["outstanding"], "9000000");
    m(&s,"finance.debts.changeTerms",json!({"id":id,"effectiveDate":"2024-03-01","reason":"New rate","terms":{"annualRate":"0.06","months":9,"method":"equal_principal","firstDueDate":"2024-03-31"}})).unwrap();
    let after = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-03-01","limit":100}),
    );
    assert_eq!(after["items"][0], before["items"][0]);
    assert_eq!(after["items"][1]["interest"], "45000");
    assert_eq!(after["items"][1]["principal"], "1000000");
    assert_eq!(after["terms"].as_array().unwrap().len(), 2);
    assert_eq!(
        q(
            &s,
            "finance.debts.payments",
            json!({"id":id,"asOf":"2024-03-01"})
        )["items"][0]["id"],
        p["id"]
    );
}
#[test]
fn debts_arrears_not_erased_by_terms_or_future_forecast() {
    let s = service();
    let id = create(&s, "opening", "12000000", "0", "pmt");
    m(&s,"finance.debts.changeTerms",json!({"id":id,"effectiveDate":"2024-03-01","reason":"Reprice","terms":{"annualRate":"0","months":10,"method":"pmt","firstDueDate":"2024-03-31"}})).unwrap();
    let r = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-03-01","limit":100}),
    );
    assert_eq!(r["items"][0]["remaining"], "1000000");
    assert_eq!(r["items"][0]["status"], "overdue");
    assert_eq!(r["outstanding"], "12000000");
    assert_eq!(
        r["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["principal"].as_str().unwrap().parse::<i64>().unwrap())
            .sum::<i64>(),
        12000000
    );
}
#[test]
fn debts_correction_void_and_cashflow_guard() {
    let s = service();
    let id = create(&s, "borrow", "10000000", "0", "pmt");
    let pay=m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-29","principal":"1000000","categoryId":"category-unknown"})).unwrap();
    assert!(m(
        &s,
        "finance.cashflow.void",
        json!({"id":pay["id"],"reason":"Wrong"})
    )
    .is_err());
    let entry = json!({"debtId":id,"date":"2024-02-29","principal":"2000000","categoryId":"category-unknown"});
    let p = json!({"id":pay["id"],"reason":"Correct principal","entry":entry});
    let preview = q(
        &s,
        "finance.debts.preview",
        json!({"method":"finance.debts.updatePayment","params":p}),
    );
    let mut commit = p;
    commit["previewToken"] = preview["previewToken"].clone();
    let new = m(&s, "finance.debts.updatePayment", commit).unwrap();
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2024-02-29"}))["metrics"]["totalDebt"],
        "8000000"
    );
    let p = json!({"id":new["id"],"reason":"Void wrong payment"});
    let token = q(
        &s,
        "finance.debts.preview",
        json!({"method":"finance.debts.voidPayment","params":p}),
    )["previewToken"]
        .clone();
    let mut p = p;
    p["previewToken"] = token;
    m(&s, "finance.debts.voidPayment", p).unwrap();
    let o = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(o["metrics"]["totalDebt"], "10000000");
    assert_eq!(o["summary"]["totalCash"], "10000000");
    assert_eq!(
        q(
            &s,
            "finance.debts.payments",
            json!({"id":id,"asOf":"2024-02-29","history":true})
        )["total"],
        4
    );
}
#[test]
fn debts_overpayment_rollback_and_historical_cutoff() {
    let s = service();
    let id = create(&s, "borrow", "10000000", "0", "pmt");
    let before = q(&s, "finance.status", json!({}));
    let bad = m(
        &s,
        "finance.debts.pay",
        json!({"debtId":id,"date":"2024-02-01","principal":"10000001","categoryId":"category-unknown"}),
    );
    assert!(bad.is_err());
    assert_eq!(q(&s, "finance.status", json!({})), before);
    assert_eq!(
        q(&s, "finance.debts.payments", json!({"id":id}))["total"],
        0
    );
    m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-03-01","principal":"9000000","categoryId":"category-unknown"})).unwrap();
    assert!(m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-01","principal":"2000000","categoryId":"category-unknown"})).is_err());
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2024-02-01"}))["metrics"]["totalDebt"],
        "10000000"
    );
}
#[test]
fn debts_g4_links_explain_without_double_deduction() {
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"100000000","date":"2024-01-01"}),
    )
    .unwrap();
    let mut ids = vec![];
    for name in ["A", "B"] {
        ids.push(
            m(
                &s,
                "finance.assets.create",
                json!({"name":name,"kind":"other","unit":"unit"}),
            )
            .unwrap()["id"]
                .clone(),
        );
    }
    let id = create(&s, "opening", "20000000", "0", "pmt");
    m(
        &s,
        "finance.debts.update",
        json!({"id":id,"debt":{"name":"Linked","kind":"loan","assetIds":ids}}),
    )
    .unwrap();
    m(&s,"finance.goals.save",json!({"monthlySpending":"12000000","baselineDate":"2024-01-01","horizonYears":20,"expectedReturn":"0"})).unwrap();
    let o = q(&s, "finance.overview", json!({"asOf":"2024-01-31"}));
    assert_eq!(o["metrics"]["recordedAssets"], "100000000");
    assert_eq!(o["metrics"]["recordedNetWorth"], "80000000");
    assert_eq!(o["fi"]["eligibleNetAssets"], "80000000");
    let p = q(&s, "finance.portfolio.get", json!({"asOf":"2024-01-31"}));
    assert_eq!(p["summary"]["recordedNetWorth"], "80000000");
    let preview = q(
        &s,
        "finance.goals.preview",
        json!({"asOf":"2024-01-31","goal":{"monthlySpending":"12000000","baselineDate":"2024-01-01","horizonYears":20,"expectedReturn":"0"}}),
    );
    assert_eq!(preview["fi"]["eligibleNetAssets"], "80000000");
}
#[test]
fn debts_g1_one_ledger_all_domains_and_fixture() {
    let s = service();
    let day = "2026-01-01";
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","date":day,"amount":"0"}),
    )
    .unwrap();
    m(&s,"finance.cashflow.create",json!({"kind":"income","accountId":"account-default","date":day,"amount":"10000000","source":"Salary"})).unwrap();
    for amount in ["40000", "15000", "15000", "30000"] {
        m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":day,"amount":amount,"categoryId":"category-unknown"})).unwrap();
    }
    let a = m(
        &s,
        "finance.assets.create",
        json!({"name":"Golden stocks","kind":"stocks","unit":"share"}),
    )
    .unwrap()["id"]
        .clone();
    m(&s,"finance.trades.create",json!({"assetId":a,"kind":"buy","date":day,"quantity":"10","price":"100000","fee":"10000","categoryId":"category-unknown"})).unwrap();
    m(
        &s,
        "finance.trades.create",
        json!({"assetId":a,"kind":"dividend","date":day,"amount":"20000"}),
    )
    .unwrap();
    m(
        &s,
        "finance.assets.value",
        json!({"assetId":a,"date":day,"price":"110000","source":"Manual"}),
    )
    .unwrap();
    let id=m(&s,"finance.debts.create",json!({"name":"Golden loan","kind":"loan","mode":"borrow","principal":"500000","date":day,"terms":{"annualRate":"0.12","months":12,"method":"pmt","firstDueDate":"2026-01-31"}})).unwrap()["id"].as_str().unwrap().to_owned();
    m(&s,"finance.debts.pay",json!({"debtId":id,"date":day,"principal":"100000","interest":"10000","categoryId":"category-unknown"})).unwrap();
    m(&s,"finance.goals.save",json!({"monthlySpending":"12000000","baselineDate":day,"horizonYears":20,"expectedReturn":"0"})).unwrap();
    let o = q(&s, "finance.overview", json!({"asOf":day,"from":day}));
    assert_eq!(o["summary"]["totalCash"], "9300000");
    assert_eq!(o["summary"]["income"], "10020000");
    assert_eq!(o["summary"]["expense"], "110000");
    assert_eq!(o["metrics"]["savingsSurplus"], "9910000");
    assert_eq!(o["metrics"]["recordedAssets"], "10400000");
    assert_eq!(o["metrics"]["totalDebt"], "400000");
    assert_eq!(o["metrics"]["recordedNetWorth"], "10000000");
    assert_eq!(o["fi"]["eligibleNetAssets"], "10000000");
    let b = q(&s, "finance.budget.get", json!({"month":"2026-01"}));
    assert_eq!(b["summary"]["fundingOutflow"], "1110000");
    assert_eq!(b["summary"]["expense"], "110000");
    assert_eq!(b["summary"]["activity"], "-1220000");
    let cash = q(
        &s,
        "finance.cashflow.list",
        json!({"from":day,"to":day,"limit":100}),
    );
    assert_eq!(cash["total"], 10);
    let p = q(&s, "finance.portfolio.get", json!({"asOf":day}));
    assert_eq!(p["summary"]["recordedNetWorth"], "10000000");
    if let Ok(path) = std::env::var("CADENCE_F6_FIXTURE_FILE") {
        std::fs::write(path,serde_json::to_string_pretty(&json!({"workspace":q(&s,"finance.debts.workspace",json!({})),"schedule":q(&s,"finance.debts.schedule",json!({"id":id,"limit":100})),"payments":q(&s,"finance.debts.payments",json!({"id":id})),"overview":q(&s,"finance.overview",json!({})),"portfolio":p})).unwrap()).unwrap();
    }
}
#[test]
fn debts_epoch_idempotency_receipt_failure_and_strict_dto() {
    let s = service();
    let id = create(&s, "borrow", "10000000", "0", "pmt");
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    let r:MutationRequest=serde_json::from_value(json!({"method":"finance.debts.pay","params":{"debtId":id,"date":"2024-02-01","principal":"1000000","categoryId":"category-unknown"},"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":"debt-once"})).unwrap();
    let saved = s.mutate(r.clone()).unwrap();
    assert_eq!(s.mutate(r.clone()).unwrap(), saved);
    let mut bad = r.clone();
    bad.params["principal"] = json!("2000000");
    assert_eq!(s.mutate(bad).unwrap_err().code, "duplicate_request");
    let mut stale = r.clone();
    stale.request_id = "new-id".into();
    assert_eq!(s.mutate(stale.clone()).unwrap_err().code, "stale_revision");
    stale.expected_database_epoch = "old".into();
    assert_eq!(s.mutate(stale).unwrap_err().code, "stale_database_epoch");
    let rev = saved["financeRevision"].clone();
    {
        let db = s.database.lock().unwrap();
        db.connection.execute_batch("CREATE TEMP TRIGGER fail_debt_receipt BEFORE INSERT ON request_results BEGIN SELECT RAISE(ABORT,'test receipt failure'); END;").unwrap();
    }
    assert!(m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-02","principal":"1000000","categoryId":"category-unknown"})).is_err());
    {
        let db = s.database.lock().unwrap();
        assert_eq!(
            storage::metadata(&db.connection).unwrap().finance_revision,
            rev.as_i64().unwrap()
        );
        assert!(db
            .connection
            .execute("DELETE FROM debt_payments", [])
            .is_err());
        assert!(db
            .connection
            .execute("UPDATE debt_terms SET reason='bad'", [])
            .is_err());
        db.connection
            .execute_batch("DROP TRIGGER fail_debt_receipt")
            .unwrap();
    }
    assert_eq!(
        q(&s, "finance.debts.payments", json!({"id":id}))["total"],
        1
    );
    assert!(m(
        &s,
        "finance.debts.pay",
        json!({"debtId":id,"date":"2024-02-01","principal":"1","unexpected":true})
    )
    .is_err());
}
#[test]
fn debts_v5_migration_backup_and_reopen() {
    let dir = std::env::temp_dir().join(format!(
        "cadence-f6-{}",
        &storage::new_epoch().unwrap()[..16]
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("finance.sqlite3");
    let epoch = storage::new_epoch().unwrap();
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("migrations/001_initial.sql"),
            include_str!("migrations/002_cashflow.sql"),
            include_str!("migrations/003_goals.sql"),
            include_str!("migrations/004_budget.sql"),
            include_str!("migrations/005_portfolio.sql"),
        ] {
            c.execute_batch(sql).unwrap();
        }
        c.execute("INSERT INTO finance_meta VALUES(1,?1,42,3)", [&epoch])
            .unwrap();
        c.execute("INSERT INTO request_results VALUES('old',?1,'{}','{\"ok\":true}',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",[&epoch]).unwrap();
    }
    let id;
    {
        let s = FinanceService::open(&path).unwrap();
        let meta = s
            .query(QueryRequest {
                method: "finance.status".into(),
                params: json!({}),
            })
            .unwrap();
        assert_eq!(meta["databaseEpoch"], epoch);
        assert_eq!(meta["financeRevision"], 42);
        assert_eq!(meta["marketRevision"], 3);
        assert_eq!(meta["result"]["schemaVersion"], 8);
        id = create(&s, "opening", "1000000", "0", "pmt");
    }
    {
        let s = FinanceService::open(&path).unwrap();
        assert_eq!(
            q(&s, "finance.debts.schedule", json!({"id":id}))["outstanding"],
            "1000000"
        );
    }
    let backup = std::fs::read_dir(&dir)
        .unwrap()
        .map(|p| p.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("finance-v5-")
        })
        .unwrap();
    let c = rusqlite::Connection::open(backup).unwrap();
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
    assert_eq!(
        c.query_row("SELECT finance_revision FROM finance_meta", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        42
    );
    drop(c);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn debts_opening_typo_correction_is_audited_without_fake_payment() {
    for mode in ["opening", "borrow"] {
        let s = service();
        let id = create(&s, mode, "12000000", "0", "pmt");
        let p = json!({"id":id,"principal":"1200000","reason":"Correct one extra zero"});
        let t = q(
            &s,
            "finance.debts.preview",
            json!({"method":"finance.debts.correctOpening","params":p}),
        );
        let mut p = p;
        p["previewToken"] = t["previewToken"].clone();
        m(&s, "finance.debts.correctOpening", p).unwrap();
        let o = q(&s, "finance.overview", json!({"asOf":"2024-01-31"}));
        assert_eq!(o["metrics"]["totalDebt"], "1200000");
        assert_eq!(
            o["summary"]["totalCash"],
            if mode == "borrow" { "1200000" } else { "0" }
        );
        assert_eq!(o["summary"]["income"], "0");
        assert_eq!(o["summary"]["expense"], "0");
        assert_eq!(
            q(&s, "finance.debts.payments", json!({"id":id}))["total"],
            0
        );
        m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-29","principal":"1000000","categoryId":"category-unknown"})).unwrap();
        assert!(s.query(QueryRequest{method:"finance.debts.preview".into(),params:json!({"method":"finance.debts.correctOpening","params":{"id":id,"principal":"900000","reason":"Would overpay"}})}).is_err());
        let db = s.database.lock().unwrap();
        let events: i64 = db
            .connection
            .query_row(
                "SELECT count(*) FROM events WHERE kind='reversal'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(events, 1);
    }
}
#[test]
fn debts_term_typo_can_be_superseded_at_same_effective_date() {
    let s = service();
    let id = create(&s, "opening", "12000000", "0.12", "equal_principal");
    m(&s,"finance.debts.changeTerms",json!({"id":id,"effectiveDate":"2024-01-31","reason":"Correct initial rate","terms":{"annualRate":"0.06","months":12,"method":"equal_principal","firstDueDate":"2024-02-29"}})).unwrap();
    let r = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-01-31"}),
    );
    assert_eq!(r["items"][0]["interest"], "60000");
    assert_eq!(r["terms"].as_array().unwrap().len(), 2);
    assert_eq!(r["total"], 12);
}
#[test]
fn debts_late_payment_and_future_terms_preserve_actual_debt() {
    let s = service();
    let id = create(&s, "opening", "12000000", "0", "pmt");
    m(&s,"finance.debts.changeTerms",json!({"id":id,"effectiveDate":"2024-04-01","reason":"Future rate","terms":{"annualRate":"0.12","months":10,"method":"pmt","firstDueDate":"2024-04-30"}})).unwrap();
    m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-03-15","principal":"1500000","interest":"0","categoryId":"category-unknown"})).unwrap();
    let r = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-03-15","limit":100}),
    );
    assert_eq!(r["items"][0]["status"], "paid");
    assert_eq!(r["items"][1]["principal"], "954545");
    assert_eq!(r["outstanding"], "10500000");
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2024-03-01"}))["metrics"]["totalDebt"],
        "12000000"
    );
}

#[test]
fn debts_nonzero_pmt_fixed_payment_and_final_rounding() {
    let s = service();
    let id = create(&s, "opening", "12000000", "0.12", "pmt");
    let before = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-01-31","limit":100}),
    );
    // Independently calculated with integer rational PMT: 12m * 101^12 / (100 * (101^12 - 100^12)).
    assert_eq!(before["items"][0]["total"], "1066185");
    assert_eq!(before["items"][0]["principal"], "946185");
    assert_eq!(before["items"][11]["total"], "1066191");
    m(&s,"finance.debts.pay",json!({"debtId":id,"date":"2024-02-29","principal":"946185","interest":"120000","categoryId":"category-unknown"})).unwrap();
    let after = q(
        &s,
        "finance.debts.schedule",
        json!({"id":id,"asOf":"2024-02-29","limit":100}),
    );
    assert_eq!(after["items"][0]["status"], "paid");
    for i in 0..12 {
        for field in ["principal", "interest", "total", "balance"] {
            assert_eq!(
                after["items"][i][field], before["items"][i][field],
                "normal payment must not reprice a PMT schedule"
            );
        }
    }
}

#[test]
fn debts_net_worth_history_includes_valuation_only_months() {
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"100000000","date":"2024-01-01"}),
    )
    .unwrap();
    create(&s, "opening", "20000000", "0", "pmt");
    let a = m(
        &s,
        "finance.assets.create",
        json!({"name":"Property","kind":"property","unit":"property"}),
    )
    .unwrap()["id"]
        .clone();
    m(
        &s,
        "finance.trades.create",
        json!({"assetId":a,"kind":"opening","date":"2024-01-01","quantity":"1","price":"1000000"}),
    )
    .unwrap();
    m(
        &s,
        "finance.assets.value",
        json!({"assetId":a,"date":"2024-01-01","price":"2000000","source":"Manual"}),
    )
    .unwrap();
    m(
        &s,
        "finance.assets.value",
        json!({"assetId":a,"date":"2024-02-01","price":"3000000","source":"Manual"}),
    )
    .unwrap();
    let o = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(o["history"][0]["recordedNetWorth"], "82000000");
    assert_eq!(o["history"][1]["recordedNetWorth"], "83000000");
    assert_eq!(o["history"][1]["totalDebt"], "20000000");
}
