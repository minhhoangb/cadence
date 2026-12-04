use super::*;
use serde_json::{json, Value};
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn query(s: &FinanceService, method: &str, p: Value) -> Result<Value, FinanceError> {
    s.query(QueryRequest {
        method: method.into(),
        params: p,
    })
    .map(|v| v["result"].clone())
}
fn q(s: &FinanceService, month: &str) -> Value {
    query(
        s,
        "finance.budget.get",
        json!({"month":month,"asOf":"2026-11-30"}),
    )
    .unwrap()
}
fn m(s: &FinanceService, method: &str, p: Value) -> Result<Value, FinanceError> {
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":method,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|v|v["result"].clone())
}
fn assign(s: &FinanceService, month: &str, cat: &str, n: &str) {
    m(
        s,
        "finance.budget.assign",
        json!({"month":month,"categoryId":cat,"amount":n}),
    )
    .unwrap();
}
fn cat(s: &FinanceService, name: &str) -> String {
    m(s, "finance.categories.create", json!({"name":name})).unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn row(v: &Value, cat: &str) -> Value {
    v["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == cat)
        .unwrap()
        .clone()
}
fn opening(s: &FinanceService, account: &str, n: &str) {
    m(
        s,
        "finance.accounts.opening",
        json!({"accountId":account,"amount":n,"date":"2026-01-01"}),
    )
    .unwrap();
}
fn expense(s: &FinanceService, cat: &str, n: &str, d: &str) -> Value {
    m(s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","amount":n,"date":d,"categoryId":cat})).unwrap()
}

#[test]
fn budget_rollover_refund_negative_and_versioned_targets() {
    let s = service();
    let food = cat(&s, "Food");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &food, "2000000");
    let e = expense(&s, &food, "1500000", "2026-01-03");
    m(&s,"finance.cashflow.refund",json!({"lineId":e["splits"][0]["id"],"accountId":"account-default","amount":"100000","date":"2026-01-04"})).unwrap();
    assert_eq!(row(&q(&s, "2026-01"), &food)["available"], "600000");
    assign(&s, "2026-02", &food, "1000000");
    expense(&s, &food, "1800000", "2026-02-03");
    let feb = row(&q(&s, "2026-02"), &food);
    assert_eq!(feb["rollover"], "600000");
    assert_eq!(feb["available"], "-200000");
    m(
        &s,
        "finance.budget.setTarget",
        json!({"categoryId":food,"effectiveMonth":"2026-03","type":"monthly","amount":"3000000"}),
    )
    .unwrap();
    assert!(row(&q(&s, "2026-02"), &food)["target"].is_null());
    assert_eq!(row(&q(&s, "2026-03"), &food)["target"]["amount"], "3000000");
    m(
        &s,
        "finance.budget.setRollover",
        json!({"categoryId":food,"effectiveMonth":"2026-04","policy":"positive"}),
    )
    .unwrap();
    assert_eq!(row(&q(&s, "2026-03"), &food)["rollover"], "-200000");
    assert_eq!(row(&q(&s, "2026-04"), &food)["rollover"], "0");
}
#[test]
fn budget_future_reservations_and_backdated_expense_preserve_identity() {
    let s = service();
    let a = cat(&s, "Current");
    let b = cat(&s, "Later");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &a, "6000000");
    assign(&s, "2026-02", &b, "3000000");
    for month in ["2026-01", "2026-02"] {
        assert_eq!(q(&s, month)["summary"]["readyToAssign"], "1000000");
    }
    expense(&s, &a, "500000", "2026-01-05");
    let v = q(&s, "2026-01");
    assert_eq!(v["summary"]["onBudgetCash"], "9500000");
    assert_eq!(v["summary"]["currentAvailable"], "5500000");
    assert_eq!(v["summary"]["futureReserved"], "3000000");
    assert_eq!(v["summary"]["readyToAssign"], "1000000");
    assert_eq!(row(&q(&s, "2026-02"), &b)["available"], "3000000");
}
#[test]
fn budget_transfers_percent_rounding_hidden_and_split_do_not_move_cash() {
    let s = service();
    let a = cat(&s, "Food");
    let b = cat(&s, "Bills");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &a, "2000000");
    m(
        &s,
        "finance.budget.transfer",
        json!({"month":"2026-01","fromId":a,"toId":b,"amount":"200000"}),
    )
    .unwrap();
    let v = q(&s, "2026-01");
    assert_eq!(row(&v, &a)["assigned"], "1800000");
    assert_eq!(row(&v, &b)["assigned"], "200000");
    assert_eq!(v["summary"]["onBudgetCash"], "10000000");
    let p = json!({"month":"2026-01","amount":"101","weights":[{"categoryId":a,"percent":"50"},{"categoryId":b,"percent":"50"}]});
    let preview = query(&s, "finance.budget.previewAllocation", p.clone()).unwrap();
    assert_eq!(preview["items"][0]["amount"], "51");
    assert_eq!(preview["items"][1]["amount"], "50");
    m(
        &s,
        "finance.budget.applyAllocation",
        json!({"plan":p,"previewToken":preview["previewToken"]}),
    )
    .unwrap();
    assert!(
        query(
            &s,
            "finance.budget.previewAllocation",
            json!({"month":"2026-01","amount":"100","weights":[{"categoryId":a,"percent":"99"}]})
        )
        .unwrap()["canApply"]
            == false
    );
    expense(&s, &a, "100", "2026-01-05");
    m(
        &s,
        "finance.categories.archive",
        json!({"id":a,"archived":true}),
    )
    .unwrap();
    assert_eq!(row(&q(&s, "2026-01"), &a)["activity"], "-100");
    let split=m(&s,"finance.budget.splitCategory",json!({"month":"2026-01","categoryId":b,"name":"Electricity","amount":"100000","groupId":"budget-essentials"})).unwrap();
    assert_eq!(
        row(&q(&s, "2026-01"), split["categoryId"].as_str().unwrap())["assigned"],
        "100000"
    );
    assert_eq!(q(&s, "2026-01")["summary"]["onBudgetCash"], "9999900");
}
#[test]
fn budget_cash_scope_investing_and_scope_transfer_preview() {
    let s = service();
    let invest = cat(&s, "Investing");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &invest, "8000000");
    let broker = m(
        &s,
        "finance.accounts.create",
        json!({"name":"Broker","kind":"broker"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(m(&s,"finance.transfers.create",json!({"accountId":"account-default","toAccountId":broker,"amount":"1000000","date":"2026-01-03"})).is_err());
    m(&s,"finance.transfers.create",json!({"accountId":"account-default","toAccountId":broker,"amount":"1000000","date":"2026-01-03","categoryId":invest})).unwrap();
    let v = q(&s, "2026-01");
    assert_eq!(v["summary"]["readyToAssign"], "2000000");
    assert_eq!(v["summary"]["onBudgetCash"], "9000000");
    assert_eq!(row(&v, &invest)["activity"], "-1000000");
    assert_eq!(v["summary"]["expense"], "0");
    m(&s,"finance.transfers.create",json!({"accountId":broker,"toAccountId":"account-default","amount":"500000","date":"2026-01-04"})).unwrap();
    assert_eq!(q(&s, "2026-01")["summary"]["readyToAssign"], "2500000");
    assert!(m(
        &s,
        "finance.accounts.update",
        json!({"id":"account-default","name":"Tài Khoản","onBudget":false})
    )
    .is_err());
    let p = json!({"accountId":"account-default","date":"2026-01-31","onBudget":false,"categoryId":invest,"reason":"Move budget scope"});
    let preview = query(&s, "finance.budget.previewScopeTransfer", p.clone()).unwrap();
    m(
        &s,
        "finance.budget.scopeTransfer",
        json!({"change":p,"previewToken":preview["previewToken"]}),
    )
    .unwrap();
    let v = q(&s, "2026-01");
    assert_eq!(v["summary"]["onBudgetCash"], "0");
    assert_eq!(v["summary"]["readyToAssign"], "2500000");
}
#[test]
fn budget_unknown_and_refund_correction_share_journal_source() {
    let s = service();
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", "category-unknown", "8000000");
    let e = expense(&s, "category-unknown", "1000000", "2026-01-05");
    assert_eq!(q(&s, "2026-01")["summary"]["readyToAssign"], "2000000");
    assert_eq!(
        row(&q(&s, "2026-01"), "category-unknown")["activity"],
        "-1000000"
    );
    m(
        &s,
        "finance.cashflow.void",
        json!({"id":e["id"],"reason":"Correction"}),
    )
    .unwrap();
    assert_eq!(row(&q(&s, "2026-01"), "category-unknown")["activity"], "0");
    assert_eq!(
        query(&s, "finance.overview", json!({"asOf":"2026-01-31"})).unwrap()["metrics"]
            ["moneyAvailable"],
        "2000000"
    );
}

#[test]
fn sparse_rollover_does_not_skip_empty_month_policy_reset() {
    let s = service();
    let a = cat(&s, "Reset");
    m(
        &s,
        "finance.budget.setRollover",
        json!({"categoryId":a,"effectiveMonth":"2026-01","policy":"none"}),
    )
    .unwrap();
    assign(&s, "2026-01", &a, "100");
    m(
        &s,
        "finance.budget.setRollover",
        json!({"categoryId":a,"effectiveMonth":"2026-03","policy":"all"}),
    )
    .unwrap();
    assert_eq!(row(&q(&s, "2026-03"), &a)["rollover"], "0");
}
#[test]
fn historical_budget_overflow_rolls_back_assignments_and_cash_mutations() {
    let s = service();
    let a = cat(&s, "Overflow");
    m(
        &s,
        "finance.budget.setRollover",
        json!({"categoryId":a,"effectiveMonth":"2026-03","policy":"none"}),
    )
    .unwrap();
    assign(&s, "2026-01", &a, "9223372036854775807");
    assert!(m(
        &s,
        "finance.budget.assign",
        json!({"month":"2026-02","categoryId":a,"amount":"1"})
    )
    .is_err());
    assert_eq!(row(&q(&s, "2026-02"), &a)["assigned"], "0");
    // A backdated refund from off-budget spending can add activity to an already full envelope.
    let outside = m(
        &s,
        "finance.accounts.create",
        json!({"name":"Outside","kind":"broker"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let e=m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":outside,"categoryId":a,"amount":"1","date":"2026-01-01"})).unwrap();
    assert!(m(&s,"finance.cashflow.refund",json!({"accountId":"account-default","lineId":e["splits"][0]["id"],"amount":"1","date":"2026-01-02"})).is_err());
    assert_eq!(q(&s, "2026-01")["summary"]["onBudgetCash"], "0");
}

#[test]
fn borrowing_sale_and_principal_funding_preserve_ready_without_income() {
    let s = service();
    let a = cat(&s, "Funding");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &a, "8000000");
    expense(&s, &a, "1000000", "2026-01-02");
    {
        let mut db = s.database.lock().unwrap();
        let tx = db.connection.transaction().unwrap();
        for (id, key, n, tag) in [
            ("loan", "liability:loan", -5000000, false),
            ("sale", "asset:stock", -2000000, false),
            ("principal", "liability:loan", 1000000, true),
            ("buy", "asset:stock", 2000000, true),
        ] {
            ledger::post_event(
                &tx,
                ledger::Event {
                    id,
                    date: "2026-01-03",
                    kind: id,
                    account_id: "account-default",
                    to_account_id: None,
                    amount: n,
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
                        amount: -n,
                    },
                    ledger::Posting {
                        ledger_account: key.into(),
                        cash_account_id: None,
                        category_id: if tag { Some(a.clone()) } else { None },
                        amount: n,
                    },
                ],
            )
            .unwrap();
        }
        budget::validate(&tx).unwrap();
        tx.commit().unwrap();
    }
    let v = q(&s, "2026-01");
    assert_eq!(v["summary"]["onBudgetCash"], "13000000");
    assert_eq!(v["summary"]["readyToAssign"], "9000000");
    assert_eq!(v["summary"]["expense"], "1000000");
    assert_eq!(v["summary"]["fundingOutflow"], "3000000");
    assert_eq!(row(&v, &a)["available"], "4000000");
    assert_eq!(
        query(&s, "finance.overview", json!({"asOf":"2026-01-31"})).unwrap()["summary"]["income"],
        "0"
    );
}
#[test]
fn budget_receipt_stale_preview_and_history_are_atomic() {
    let s = service();
    let a = cat(&s, "A");
    opening(&s, "account-default", "10000000");
    let state = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    let req:MutationRequest=serde_json::from_value(json!({"method":"finance.budget.assign","params":{"month":"2026-01","categoryId":a,"amount":"100"},"expectedDatabaseEpoch":state["databaseEpoch"],"ifRevision":state["financeRevision"],"requestId":"budget-once"})).unwrap();
    let result = s.mutate(req.clone()).unwrap();
    assert_eq!(result, s.mutate(req).unwrap());
    assert_eq!(
        query(
            &s,
            "finance.budget.categoryHistory",
            json!({"categoryId":a})
        )
        .unwrap()["total"],
        1
    );
    let plan =
        json!({"month":"2026-01","amount":"101","weights":[{"categoryId":a,"percent":"100"}]});
    let preview = query(&s, "finance.budget.previewAllocation", plan.clone()).unwrap();
    m(
        &s,
        "finance.categories.update",
        json!({"id":a,"name":"Renamed"}),
    )
    .unwrap();
    assert_eq!(
        m(
            &s,
            "finance.budget.applyAllocation",
            json!({"plan":plan,"previewToken":preview["previewToken"]})
        )
        .unwrap_err()
        .code,
        "stale_snapshot"
    );
    assert_eq!(row(&q(&s, "2026-01"), &a)["assigned"], "100");
    m(&s,"finance.budget.setTarget",json!({"categoryId":a,"effectiveMonth":"2026-03","type":"by_date","amount":"900","dueDate":"2026-05-31"})).unwrap();
    let t = row(&q(&s, "2026-03"), &a)["target"].clone();
    assert_eq!(t["neededThisMonth"], "267");
    assert_eq!(
        query(
            &s,
            "finance.budget.categoryHistory",
            json!({"categoryId":a,"limit":1})
        )
        .unwrap()["total"],
        2
    );
}
#[test]
fn export_f4_ui_fixture_when_requested() {
    let Ok(path) = std::env::var("CADENCE_F4_FIXTURE_FILE") else {
        return;
    };
    let s = service();
    let today = cashflow::today();
    let month = &today[..7];
    let future = date_next_month(month);
    let food = cat(&s, "Food & groceries");
    let business = cat(&s, "Business tools");
    let protect = cat(&s, "Emergency fund");
    opening(&s, "account-default", "10000000");
    assign(&s, month, &food, "2000000");
    assign(&s, month, &business, "1000000");
    assign(&s, &future, &protect, "3000000");
    let e = expense(&s, &food, "1500000", &today);
    m(&s,"finance.cashflow.refund",json!({"lineId":e["splits"][0]["id"],"accountId":"account-default","amount":"100000","date":today})).unwrap();
    expense(&s, "category-unknown", "50000", &today);
    m(
        &s,
        "finance.budget.category.update",
        json!({"categoryId":business,"groupId":"budget-business","position":0}),
    )
    .unwrap();
    m(
        &s,
        "finance.budget.category.update",
        json!({"categoryId":protect,"groupId":"budget-protection","position":0}),
    )
    .unwrap();
    m(
        &s,
        "finance.budget.setTarget",
        json!({"categoryId":food,"effectiveMonth":month,"type":"monthly","amount":"3000000"}),
    )
    .unwrap();
    let budget = query(&s, "finance.budget.get", json!({"month":month})).unwrap();
    let plan = json!({"month":month,"amount":"101","weights":[{"categoryId":food,"percent":"50"},{"categoryId":business,"percent":"50"}]});
    let preview = query(&s, "finance.budget.previewAllocation", plan).unwrap();
    let scope=query(&s,"finance.budget.previewScopeTransfer",json!({"accountId":"account-default","date":today,"onBudget":false,"categoryId":food,"reason":"QA scope"})).unwrap();
    std::fs::write(path,serde_json::to_string_pretty(&json!({"budget":budget,"preview":preview,"scope":scope,"ids":{"food":food,"business":business,"protection":protect}})).unwrap()).unwrap();
}
fn date_next_month(m: &str) -> String {
    use chrono::Months;
    cashflow::date(&format!("{m}-01"))
        .unwrap()
        .checked_add_months(Months::new(1))
        .unwrap()
        .format("%Y-%m")
        .to_string()
}

#[test]
fn intramonth_and_target_overflow_never_commit() {
    let s = service();
    let a = cat(&s, "Daily cutoff");
    assign(&s, "2026-01", &a, "9223372036854775807");
    let outside = m(
        &s,
        "finance.accounts.create",
        json!({"name":"Outside","kind":"broker"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let original=m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":outside,"categoryId":a,"amount":"1","date":"2026-01-01"})).unwrap();
    expense(&s, &a, "1", "2026-01-03");
    assert!(m(&s,"finance.cashflow.refund",json!({"accountId":"account-default","lineId":original["splits"][0]["id"],"amount":"1","date":"2026-01-02"})).is_err());
    let before = query(
        &s,
        "finance.budget.get",
        json!({"month":"2026-01","asOf":"2026-01-02"}),
    )
    .unwrap();
    assert_eq!(row(&before, &a)["available"], "9223372036854775807");
    let t = service();
    let b = cat(&t, "Target overflow");
    assign(&t, "2026-01", &b, "-1");
    assert!(m(&t,"finance.budget.setTarget",json!({"categoryId":b,"effectiveMonth":"2026-01","type":"monthly","amount":"9223372036854775807"})).is_err());
    assert!(row(&q(&t, "2026-01"), &b)["target"].is_null());
}

#[test]
fn future_releases_do_not_fund_an_earlier_snapshot() {
    let s = service();
    let a = cat(&s, "Reserve");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &a, "200");
    assign(&s, "2026-02", &a, "-100");
    assign(&s, "2026-03", &a, "100");
    let jan = q(&s, "2026-01");
    assert_eq!(jan["summary"]["futureReserved"], "100");
    assert_eq!(jan["summary"]["readyToAssign"], "9999700");
    assert_eq!(q(&s, "2026-02")["summary"]["readyToAssign"], "9999800");
    assert_eq!(q(&s, "2026-03")["summary"]["readyToAssign"], "9999800");
}

#[test]
fn migration_v3_backup_preserves_f3_data_and_existing_account_scope() {
    let path = std::env::temp_dir().join(format!(
        "cadence-f4-{}.sqlite3",
        storage::new_epoch().unwrap()
    ));
    let epoch = storage::new_epoch().unwrap();
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(include_str!("migrations/001_initial.sql"))
            .unwrap();
        c.execute("INSERT INTO finance_meta VALUES(1,?1,12,0)", [&epoch])
            .unwrap();
        c.execute_batch(include_str!("migrations/002_cashflow.sql"))
            .unwrap();
        c.execute_batch(include_str!("migrations/003_goals.sql"))
            .unwrap();
        c.execute("UPDATE finance_settings SET display_name='Keep F3',birth_year=1990,manual_usd_vnd='26000'",[]).unwrap();
        c.execute("UPDATE finance_onboarding SET status='skipped',step=2,draft='{\"monthlySpending\":\"123\"}'",[]).unwrap();
        c.execute("INSERT INTO accounts(id,name,kind) VALUES('old-broker','Existing broker','broker'),('empty-broker','Empty broker','broker')",[]).unwrap();
        c.execute("INSERT INTO events(id,business_date,kind,account_id,amount,payload,search_text) VALUES('v3-opening','2026-01-01','opening','old-broker',100,'{}','')",[]).unwrap();
        c.execute("INSERT INTO postings(event_id,ledger_account,cash_account_id,amount) VALUES('v3-opening','cash:old-broker','old-broker',100),('v3-opening','equity:opening',NULL,-100)",[]).unwrap();
        c.execute("INSERT INTO request_results(request_id,database_epoch,payload,response) VALUES('keep-receipt',?1,'{}','{\"ok\":true,\"result\":{\"kept\":true}}')",[&epoch]).unwrap();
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
        assert_eq!(status["financeRevision"], 12);
        assert_eq!(status["result"]["schemaVersion"], 8);
        let settings = query(&s, "finance.settings.get", json!({})).unwrap();
        assert_eq!(settings["displayName"], "Keep F3");
        assert_eq!(settings["onboarding"]["step"], 2);
        assert_eq!(settings["manualUsdVnd"], "26000");
        let accounts = query(
            &s,
            "finance.accounts.list",
            json!({"includeArchived":true,"limit":100}),
        )
        .unwrap();
        let items = accounts["items"].as_array().unwrap();
        assert_eq!(
            items.iter().find(|a| a["id"] == "old-broker").unwrap()["onBudget"],
            true
        );
        assert_eq!(
            items.iter().find(|a| a["id"] == "empty-broker").unwrap()["onBudget"],
            false
        );
        assert_eq!(q(&s, "2026-01")["summary"]["onBudgetCash"], "100");
        assert_eq!(
            query(
                &s,
                "finance.requests.get",
                json!({"requestId":"keep-receipt","expectedDatabaseEpoch":epoch})
            )
            .unwrap()["response"]["result"]["kept"],
            true
        );
    }
    {
        let s = FinanceService::open(&path).unwrap();
        assert_eq!(q(&s, "2026-01")["groups"].as_array().unwrap().len(), 5);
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
                .starts_with(&format!("finance-v3-{}-", &epoch[..8]))
        })
        .collect();
    assert_eq!(backups.len(), 1);
    {
        let c = rusqlite::Connection::open(&backups[0]).unwrap();
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(&backups[0]).unwrap();
}
#[test]
fn backdated_changes_recalculate_scope_boundary_balance_once() {
    let s = service();
    let a = cat(&s, "Scope");
    opening(&s, "account-default", "10000000");
    assign(&s, "2026-01", &a, "8000000");
    expense(&s, &a, "1000000", "2026-01-02");
    let change = json!({"accountId":"account-default","date":"2026-01-31","onBudget":false,"categoryId":a,"reason":"Move scope"});
    let p = query(&s, "finance.budget.previewScopeTransfer", change.clone()).unwrap();
    m(
        &s,
        "finance.budget.scopeTransfer",
        json!({"change":change,"previewToken":p["previewToken"]}),
    )
    .unwrap();
    m(&s,"finance.cashflow.create",json!({"kind":"income","accountId":"account-default","amount":"2000000","date":"2026-01-05"})).unwrap();
    let v = q(&s, "2026-01");
    assert_eq!(v["summary"]["onBudgetCash"], "0");
    assert_eq!(v["summary"]["readyToAssign"], "4000000");
    assert_eq!(row(&v, &a)["activity"], "-12000000");
}
