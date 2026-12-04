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
    let state = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":method,"params":params,"expectedDatabaseEpoch":state["databaseEpoch"],"ifRevision":state["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|v|v["result"].clone())
}
fn goal() -> Value {
    json!({"monthlySpending":"12000000","baselineDate":"2024-02-29","horizonYears":20,"inflation":"0.045","withdrawalRate":"0.04","expectedReturn":"0","monthlyContribution":"1000000","eligibleAccountIds":null})
}

#[test]
fn fi_baseline_and_fixed_leap_day_target() {
    let s = service();
    let saved = m(&s, "finance.goals.save", goal()).unwrap();
    assert_eq!(saved["goal"]["targetDate"], "2044-02-29");
    let v = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(v["fi"]["todayTarget"], "3600000000");
    assert_eq!(v["fi"]["futureTarget"], "8682170489");
    let later = q(&s, "finance.overview", json!({"asOf":"2025-02-28"}));
    assert_eq!(later["fi"]["targetDate"], "2044-02-29");
    assert_eq!(later["fi"]["todayTarget"], "3762000000");
    assert_eq!(later["fi"]["futureTarget"], "8682170489");
    let mut leap = goal();
    leap["horizonYears"] = json!(1);
    let preview = q(
        &s,
        "finance.goals.preview",
        json!({"goal":leap,"asOf":"2024-02-29"}),
    );
    assert_eq!(preview["fi"]["targetDate"], "2025-02-28");
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2045-01-01"}))["fi"]["overdue"],
        true
    );
}

#[test]
fn fi_zero_invalid_rates_negative_and_overfunded_assets() {
    let s = service();
    let mut g = goal();
    for bad in ["0", "-0.01", "1.01"] {
        g["withdrawalRate"] = json!(bad);
        assert_eq!(
            m(&s, "finance.goals.save", g.clone()).unwrap_err().code,
            "invalid_params"
        );
    }
    g = goal();
    g["monthlySpending"] = json!("0");
    m(&s, "finance.goals.save", g.clone()).unwrap();
    let v = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(v["fi"]["todayTarget"], "0");
    assert!(v["fi"]["progress"].is_null());
    g = goal();
    m(&s, "finance.goals.save", g.clone()).unwrap();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"-360000000","date":"2024-02-29"}),
    )
    .unwrap();
    let v = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(v["fi"]["progress"], "-0.1");
    assert_eq!(v["fi"]["displayProgress"], "0");
    let p = q(
        &s,
        "finance.goals.preview",
        json!({"goal":g,"asOf":"2024-02-29","eligibleNetAssets":"7200000000"}),
    );
    assert_eq!(p["fi"]["progress"], "2");
    assert_eq!(p["fi"]["displayProgress"], "1");
    g = goal();
    g["monthlySpending"] = json!("9223372036854775807");
    assert!(m(&s, "finance.goals.save", g).is_err());
}

#[test]
fn projection_end_month_zero_effective_and_negative_return() {
    let s = service();
    let mut g = goal();
    g["horizonYears"] = json!(1);
    g["inflation"] = json!("0");
    let p = q(
        &s,
        "finance.goals.preview",
        json!({"goal":g,"asOf":"2024-02-29","eligibleNetAssets":"0"}),
    );
    assert_eq!(
        p["projection"]["points"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["portfolio"],
        "12000000"
    );
    assert_eq!(p["projection"]["months"], 12);
    assert_eq!(p["projection"]["requiredMonthlyContribution"], "300000000");
    g["expectedReturn"] = json!("0.12");
    g["monthlyContribution"] = json!("0");
    let p = q(
        &s,
        "finance.goals.preview",
        json!({"goal":g,"asOf":"2024-02-29","eligibleNetAssets":"100000000"}),
    );
    assert_eq!(
        p["projection"]["points"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["portfolio"],
        "112000000"
    );
    g["expectedReturn"] = json!("-0.5");
    let p = q(
        &s,
        "finance.goals.preview",
        json!({"goal":g,"asOf":"2024-02-29","eligibleNetAssets":"100000000"}),
    );
    assert_eq!(
        p["projection"]["points"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["portfolio"],
        "50000000"
    );
    assert!(!p["projection"]["points"][0]
        .as_object()
        .unwrap()
        .contains_key("actualPassiveIncome"));
    g["expectedReturn"] = json!("-1");
    assert!(s
        .query(QueryRequest {
            method: "finance.goals.preview".into(),
            params: json!({"goal":g})
        })
        .is_err());
}

#[test]
fn goal_versions_year_only_profile_and_skip_resume() {
    let s = service();
    m(
        &s,
        "finance.onboarding.save",
        json!({"step":0,"status":"skipped","draft":{}}),
    )
    .unwrap();
    assert_eq!(
        q(&s, "finance.settings.get", json!({}))["onboarding"]["draft"],
        json!({})
    );
    m(
        &s,
        "finance.onboarding.save",
        json!({"step":2,"status":"skipped","draft":{"monthlySpending":"123","horizonYears":"20"}}),
    )
    .unwrap();
    let state = q(&s, "finance.settings.get", json!({}));
    assert_eq!(state["onboarding"]["step"], 2);
    assert_eq!(state["onboarding"]["draft"]["monthlySpending"], "123");
    m(
        &s,
        "finance.settings.update",
        json!({"displayName":"Tên Việt","birthYear":1990,"manualUsdVnd":"26000"}),
    )
    .unwrap();
    let state = q(&s, "finance.settings.get", json!({}));
    assert_eq!(state["birthYear"], 1990);
    assert_eq!(state["manualUsdVnd"], "26000");
    let mut g = goal();
    g.as_object_mut().unwrap().remove("horizonYears");
    g["targetYear"] = json!(2040);
    m(&s, "finance.goals.save", g.clone()).unwrap();
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2024-02-29"}))["fi"]["targetDate"],
        "2040-12-31"
    );
    g["baselineDate"] = json!("2025-02-28");
    g["monthlySpending"] = json!("10000000");
    m(&s, "finance.goals.save", g).unwrap();
    let old = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(old["fi"]["todayTarget"], "3600000000");
    assert_eq!(
        q(&s, "finance.goals.history", json!({"limit":1}))["total"],
        2
    );
    assert_eq!(
        q(&s, "finance.goals.history", json!({"limit":1}))["nextOffset"],
        1
    );
}

#[test]
fn overview_ledger_savings_scope_no_fake_history_or_full_coverage() {
    let s = service();
    let empty = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(empty["history"], json!([]));
    assert!(empty["metrics"]["savingsRate"].is_null());
    assert_eq!(empty["coverage"]["complete"], false);
    m(&s,"finance.cashflow.create",json!({"kind":"income","accountId":"account-default","amount":"10000000","date":"2024-02-01","incomeGroup":"passive"})).unwrap();
    m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","amount":"5990000","date":"2024-02-02"})).unwrap();
    let bank = m(
        &s,
        "finance.accounts.create",
        json!({"name":"Bank","kind":"bank"}),
    )
    .unwrap();
    m(&s,"finance.transfers.create",json!({"accountId":"account-default","toAccountId":bank["id"],"amount":"1000","fee":"10000","date":"2024-02-02"})).unwrap();
    // Investment purchases, principal and borrowing have no income/consumption posting.
    {
        let mut db = s.database.lock().unwrap();
        let tx = db.connection.transaction().unwrap();
        for (id, key, amount) in [
            ("buy", "asset:stock", 2000000),
            ("principal", "liability:loan", 1000000),
            ("borrow", "liability:loan", -5000000),
            ("sale", "asset:stock", -1000000),
        ] {
            ledger::post_event(
                &tx,
                ledger::Event {
                    id,
                    date: "2024-02-03",
                    kind: id,
                    account_id: "account-default",
                    to_account_id: None,
                    amount,
                    payload: &json!({}),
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
                        amount: -amount,
                    },
                    ledger::Posting {
                        ledger_account: key.into(),
                        cash_account_id: None,
                        category_id: None,
                        amount,
                    },
                ],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let v = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(v["metrics"]["savingsRate"], "0.4");
    assert_eq!(v["metrics"]["incomeGroups"]["passive"], "10000000");
    assert_eq!(v["history"][0]["passiveIncome"], "10000000");
    assert_eq!(v["summary"]["totalCash"], "7000000");
    assert_eq!(v["history"].as_array().unwrap().len(), 1);
    assert_eq!(v["history"][0]["month"], "2024-02");
    assert_eq!(v["metrics"]["moneyAvailable"], "13000000");
}

#[test]
fn migration_v2_backup_reopen_and_goal_receipt_are_consistent() {
    let path = std::env::temp_dir().join(format!(
        "cadence-f3-{}.sqlite3",
        storage::new_epoch().unwrap()
    ));
    let epoch = storage::new_epoch().unwrap();
    {
        let mut c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(include_str!("migrations/001_initial.sql"))
            .unwrap();
        c.execute("INSERT INTO finance_meta VALUES(1,?1,7,0)", [&epoch])
            .unwrap();
        c.execute_batch(include_str!("migrations/002_cashflow.sql"))
            .unwrap();
        let tx = c.transaction().unwrap();
        // A v2 fixture is written with its historical journal schema, before Budget exists.
        let payload = json!({"kind":"opening","accountId":"account-default","amount":"10000000","date":"2024-02-29"});
        ledger::post_event(
            &tx,
            ledger::Event {
                id: "legacy-opening",
                date: "2024-02-29",
                kind: "opening",
                account_id: "account-default",
                to_account_id: None,
                amount: 10000000,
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
                    amount: 10000000,
                },
                ledger::Posting {
                    ledger_account: "equity:opening".into(),
                    cash_account_id: None,
                    category_id: None,
                    amount: -10000000,
                },
            ],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    {
        let s = FinanceService::open(&path).unwrap();
        let state = s
            .query(QueryRequest {
                method: "finance.status".into(),
                params: json!({}),
            })
            .unwrap();
        assert_eq!(state["databaseEpoch"], epoch);
        assert_eq!(state["financeRevision"], 7);
        let req:MutationRequest=serde_json::from_value(json!({"method":"finance.goals.save","params":goal(),"expectedDatabaseEpoch":epoch,"ifRevision":7,"requestId":"f3-once"})).unwrap();
        let first = s.mutate(req.clone()).unwrap();
        assert_eq!(first, s.mutate(req).unwrap());
        assert_eq!(q(&s, "finance.goals.history", json!({}))["total"], 1);
        m(&s,"finance.onboarding.save",json!({"step":2,"status":"skipped","draft":{"baselineDate":"2024-02-29","monthlySpending":"12000000"}})).unwrap();
    }
    {
        let s = FinanceService::open(&path).unwrap();
        let v = q(&s, "finance.overview", json!({"asOf":"2025-02-28"}));
        assert_eq!(v["fi"]["targetDate"], "2044-02-29");
        assert_eq!(v["summary"]["totalCash"], "10000000");
        assert_eq!(v["settings"]["onboarding"]["step"], 2);
        assert_eq!(
            v["settings"]["onboarding"]["draft"]["baselineDate"],
            "2024-02-29"
        );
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
                .starts_with(&format!("finance-v2-{}-", &epoch[..8]))
        })
        .collect();
    assert_eq!(backups.len(), 1);
    {
        let c = rusqlite::Connection::open(&backups[0]).unwrap();
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            ledger::balance(&c, "account-default", "2025-01-01").unwrap(),
            10000000
        );
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(&backups[0]).unwrap();
}

#[test]
fn export_f3_ui_fixture_when_requested() {
    let Ok(path) = std::env::var("CADENCE_F3_FIXTURE_FILE") else {
        return;
    };
    let s = service();
    let empty = q(&s, "finance.overview", json!({}));
    let mut g = goal();
    g["baselineDate"] = json!(cashflow::today());
    g["horizonYears"] = json!(20);
    g["expectedReturn"] = json!("0.1");
    g["monthlyContribution"] = json!("1000000");
    let preview = q(
        &s,
        "finance.goals.preview",
        json!({"goal":g.clone(),"eligibleNetAssets":"10000000"}),
    );
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"10000000","date":cashflow::today()}),
    )
    .unwrap();
    m(&s, "finance.goals.save", g).unwrap();
    m(
        &s,
        "finance.onboarding.save",
        json!({"step":4,"status":"completed","draft":{}}),
    )
    .unwrap();
    let recorded = q(&s, "finance.overview", json!({}));
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json!({"empty":empty,"recorded":recorded,"preview":preview}))
            .unwrap(),
    )
    .unwrap();
}

#[test]
fn projection_overflow_does_not_hide_actual_cash_or_goal_settings() {
    let s = service();
    let mut g = goal();
    g["baselineDate"] = json!(cashflow::today());
    g["horizonYears"] = json!(100);
    g["inflation"] = json!("0");
    g["expectedReturn"] = json!("0.1");
    g["monthlyContribution"] = json!("0");
    m(&s, "finance.goals.save", g).unwrap();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"1000000000000000","date":cashflow::today()}),
    )
    .unwrap();
    let v = q(&s, "finance.overview", json!({}));
    assert_eq!(v["summary"]["totalCash"], "1000000000000000");
    assert!(v["projection"].is_null());
    assert_eq!(v["projectionError"]["code"], "invalid_params");
    assert!(v["settings"]["goal"].is_object());
}

#[test]
fn fi_account_selection_changes_eligibility_without_changing_net_worth() {
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"10000000","date":"2024-02-29"}),
    )
    .unwrap();
    let bank = m(
        &s,
        "finance.accounts.create",
        json!({"name":"Bank","kind":"bank"}),
    )
    .unwrap();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":bank["id"],"amount":"20000000","date":"2024-02-29"}),
    )
    .unwrap();
    let mut g = goal();
    g["eligibleAccountIds"] = json!(["account-default"]);
    m(&s, "finance.goals.save", g.clone()).unwrap();
    let v = q(&s, "finance.overview", json!({"asOf":"2024-02-29"}));
    assert_eq!(v["fi"]["eligibleNetAssets"], "10000000");
    assert_eq!(v["metrics"]["recordedNetWorth"], "30000000");
    g["eligibleAccountIds"] = json!([]);
    m(&s, "finance.goals.save", g.clone()).unwrap();
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2024-02-29"}))["fi"]["eligibleNetAssets"],
        "0"
    );
    for ids in [
        json!(["missing"]),
        json!(["account-default", "account-default"]),
    ] {
        g["eligibleAccountIds"] = ids;
        assert!(m(&s, "finance.goals.save", g.clone()).is_err());
    }
    assert_eq!(q(&s, "finance.goals.history", json!({}))["total"], 2);
}
