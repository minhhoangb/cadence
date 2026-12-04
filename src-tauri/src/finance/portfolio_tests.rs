use super::*;
use serde_json::{json, Value};
#[test]
fn portfolio_fi_capital_overflow_keeps_actual_assets_visible() {
    let s = service();
    m(
        &s,
        "finance.accounts.update",
        json!({"id":"account-default","name":"Cash","onBudget":false}),
    )
    .unwrap();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"9223372036854775807","date":"2026-01-01"}),
    )
    .unwrap();
    let b = m(
        &s,
        "finance.accounts.create",
        json!({"name":"Offset","kind":"broker"}),
    )
    .unwrap()["id"]
        .clone();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":b,"amount":"-1","date":"2026-01-01"}),
    )
    .unwrap();
    m(&s,"finance.goals.save",json!({"monthlySpending":"0","baselineDate":"2026-01-01","horizonYears":20,"expectedReturn":"0","eligibleAccountIds":["account-default"]})).unwrap();
    let a = asset(&s, "stocks");
    trade(&s, entry(&a, "opening", "1", "1", "2026-01-01")).unwrap();
    value(&s, &a, "1", "2026-01-01");
    let o = q(&s, "finance.overview", json!({"asOf":"2026-01-01"}));
    assert_eq!(o["metrics"]["recordedAssets"], "9223372036854775807");
    assert!(o["fi"].is_null());
    assert_eq!(o["fiError"]["code"], "invalid_params");
}
#[test]
fn portfolio_noncash_opening_does_not_date_cash_account_opening() {
    let s = service();
    let a = asset(&s, "stocks");
    trade(&s, entry(&a, "opening", "10", "100", "2026-01-01")).unwrap();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"5000","date":"2026-02-01"}),
    )
    .unwrap();
    assert_eq!(portfolio(&s, "2026-02-01")["summary"]["cash"], "5000");
}
#[test]
fn portfolio_empty_history_has_no_fabricated_points() {
    let s = service();
    assert_eq!(
        q(
            &s,
            "finance.portfolio.get",
            json!({"from":"2026-01-01","asOf":"2026-01-31"})
        )["history"],
        json!([])
    );
}
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn q(s: &FinanceService, method: &str, p: Value) -> Value {
    s.query(QueryRequest {
        method: method.into(),
        params: p,
    })
    .unwrap()["result"]
        .clone()
}
fn m(s: &FinanceService, method: &str, p: Value) -> Result<Value, FinanceError> {
    let meta = q_meta(s);
    s.mutate(serde_json::from_value(json!({"method":method,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|v|v["result"].clone())
}
fn q_meta(s: &FinanceService) -> Value {
    s.query(QueryRequest {
        method: "finance.status".into(),
        params: json!({}),
    })
    .unwrap()
}
fn asset(s: &FinanceService, kind: &str) -> String {
    m(
        s,
        "finance.assets.create",
        json!({"name":"Test asset","kind":kind,"unit":"share"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn trade(s: &FinanceService, e: Value) -> Result<Value, FinanceError> {
    m(s, "finance.trades.create", e)
}
fn entry(a: &str, kind: &str, qty: &str, price: &str, d: &str) -> Value {
    json!({"assetId":a,"kind":kind,"quantity":qty,"price":price,"date":d,"accountId":"account-default","categoryId":"category-unknown"})
}
fn value(s: &FinanceService, a: &str, price: &str, d: &str) {
    m(
        s,
        "finance.assets.value",
        json!({"assetId":a,"price":price,"date":d,"source":"Manual"}),
    )
    .unwrap();
}
fn portfolio(s: &FinanceService, d: &str) -> Value {
    q(s, "finance.portfolio.get", json!({"asOf":d}))
}
fn position(s: &FinanceService, d: &str) -> Value {
    portfolio(s, d)["positions"][0].clone()
}

#[test]
fn portfolio_weighted_average_cash_budget_and_unique_market_value() {
    let s = service();
    let a = asset(&s, "stocks");
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"10000000","date":"2026-01-01"}),
    )
    .unwrap();
    let mut e = entry(&a, "buy", "10", "100000", "2026-01-02");
    e["fee"] = json!("10000");
    trade(&s, e).unwrap();
    let mut e = entry(&a, "buy", "10", "120000", "2026-01-03");
    e["fee"] = json!("10000");
    trade(&s, e).unwrap();
    let p = position(&s, "2026-01-03");
    assert_eq!(p["quantity"], "20");
    assert_eq!(p["bookCost"], "2220000");
    assert_eq!(p["averageCost"], "111000");
    assert!(p["marketValue"].is_null());
    let mut e = entry(&a, "sell", "5", "130000", "2026-01-04");
    e["fee"] = json!("5000");
    e["tax"] = json!("1000");
    trade(&s, e).unwrap();
    value(&s, &a, "140000", "2026-01-04");
    let p = position(&s, "2026-01-04");
    assert_eq!(p["quantity"], "15");
    assert_eq!(p["bookCost"], "1665000");
    assert_eq!(p["realizedNet"], "89000");
    assert_eq!(p["unrealized"], "435000");
    assert_eq!(p["feesAndTaxes"], "26000");
    let o = q(&s, "finance.overview", json!({"asOf":"2026-01-04"}));
    assert_eq!(o["summary"]["totalCash"], "8424000");
    assert_eq!(o["metrics"]["recordedAssets"], "10524000");
    assert_eq!(o["summary"]["expense"], "0");
    assert_eq!(o["summary"]["income"], "0");
    let b = q(
        &s,
        "finance.budget.get",
        json!({"month":"2026-01","asOf":"2026-01-04"}),
    );
    assert_eq!(b["summary"]["fundingOutflow"], "2220000");
    assert_eq!(b["summary"]["expense"], "0");
}
#[test]
fn portfolio_dividend_reinvest_contribution_and_split() {
    let s = service();
    let a = asset(&s, "dividend_stocks");
    let mut e = entry(&a, "buy", "10", "100000", "2026-01-01");
    e["external"] = json!(true);
    e.as_object_mut().unwrap().remove("categoryId");
    trade(&s, e).unwrap();
    trade(&s,json!({"assetId":a,"kind":"dividend","amount":"100000","date":"2026-01-02","accountId":"account-default"})).unwrap();
    let mut e = entry(&a, "reinvest", "1", "100000", "2026-01-03");
    e["amount"] = json!("100000");
    trade(&s, e).unwrap();
    trade(
        &s,
        json!({"assetId":a,"kind":"split","quantity":"2","date":"2026-01-04"}),
    )
    .unwrap();
    let p = position(&s, "2026-01-04");
    assert_eq!(p["quantity"], "22");
    assert_eq!(p["bookCost"], "1100000");
    assert_eq!(p["distributions"], "200000");
    assert_eq!(p["contributions"], "1000000");
    let o = q(&s, "finance.overview", json!({"asOf":"2026-01-04"}));
    assert_eq!(o["summary"]["totalCash"], "100000");
    assert_eq!(o["summary"]["income"], "200000");
    assert!(m(
        &s,
        "finance.assets.create",
        json!({"name":"Duplicate cash","kind":"cash","unit":"VND"})
    )
    .is_err());
}
#[test]
fn portfolio_oversell_backdate_correction_rollback_and_audit() {
    let s = service();
    let a = asset(&s, "stocks");
    let buy = trade(&s, entry(&a, "buy", "10", "100", "2026-01-02")).unwrap();
    trade(&s, entry(&a, "sell", "8", "150", "2026-01-03")).unwrap();
    let rev = q_meta(&s)["financeRevision"].clone();
    assert!(trade(&s, entry(&a, "sell", "3", "100", "2026-01-01")).is_err());
    assert!(m(&s,"finance.trades.update",json!({"id":buy["id"],"entry":entry(&a,"buy","7","100","2026-01-02"),"reason":"Correct quantity"})).is_err());
    assert!(m(
        &s,
        "finance.trades.void",
        json!({"id":buy["id"],"reason":"Wrong buy"})
    )
    .is_err());
    assert_eq!(q_meta(&s)["financeRevision"], rev);
    assert_eq!(position(&s, "2026-01-03")["quantity"], "2");
    let change = json!({"id":buy["id"],"entry":entry(&a,"buy","12","100","2026-01-02"),"reason":"Correct quantity"});
    let preview = q(
        &s,
        "finance.trades.preview",
        json!({"method":"finance.trades.update","params":change}),
    );
    let mut change = change;
    change["previewToken"] = preview["previewToken"].clone();
    m(&s, "finance.trades.update", change).unwrap();
    assert_eq!(position(&s, "2026-01-03")["quantity"], "4");
    let h = q(&s, "finance.trades.list", json!({"history":true}));
    assert_eq!(h["total"], 4);
    assert!(h["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "reversal"));
}
#[test]
fn portfolio_crypto_fx_rounding_sell_all_and_partial_valuation() {
    let s = service();
    let a = asset(&s, "crypto");
    let mut e = entry(&a, "buy", "0.00000001", "100000", "2026-01-01");
    e["currency"] = json!("USD");
    assert!(trade(&s, e.clone()).is_err());
    e["fx"] = json!("25000");
    trade(&s, e).unwrap();
    assert_eq!(position(&s, "2026-01-01")["bookCost"], "25");
    assert_eq!(
        portfolio(&s, "2026-01-01")["summary"]["totalStatus"],
        "partial"
    );
    value(&s, &a, "3000000000", "2026-01-02");
    assert_eq!(
        position(&s, "2026-01-03")["valuationStatus"],
        "carry_forward"
    );
    assert!(position(&s, "2026-01-01")["marketValue"].is_null());
    trade(
        &s,
        entry(&a, "sell", "0.00000001", "3000000000", "2026-01-03"),
    )
    .unwrap();
    assert_eq!(position(&s, "2026-01-03")["bookCost"], "0");
    assert_eq!(position(&s, "2026-01-03")["quantity"], "0");
    let b = asset(&s, "other");
    trade(&s, entry(&b, "opening", "3", "1", "2026-01-01")).unwrap();
    trade(&s, entry(&b, "sell", "1", "2", "2026-01-02")).unwrap();
    trade(&s, entry(&b, "sell", "2", "2", "2026-01-03")).unwrap();
    assert_eq!(portfolio(&s, "2026-01-03")["positions"][1]["bookCost"], "0");
}

#[test]
fn portfolio_manual_zero_quote_and_immutable_versions() {
    let s = service();
    let a = asset(&s, "property");
    trade(&s, entry(&a, "opening", "1", "1000000", "2026-01-01")).unwrap();
    value(&s, &a, "1200000", "2026-01-02");
    let old = q(&s, "finance.portfolio.snapshots", json!({}))["items"][0].clone();
    let market = q_meta(&s)["marketRevision"].as_i64().unwrap();
    value(&s, &a, "0", "2026-01-02");
    assert_eq!(q_meta(&s)["marketRevision"], market + 1);
    assert_eq!(position(&s, "2026-01-02")["marketValue"], "0");
    let versions = q(&s, "finance.portfolio.snapshots", json!({"limit":100}));
    assert!(versions["items"].as_array().unwrap().contains(&old));
    assert_eq!(old["summary"]["marketValue"], "1200000");
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2026-01-02"}))["summary"]["income"],
        "0"
    );
}
#[test]
fn portfolio_preview_rolls_back_and_stale_preview_rejects() {
    let s = service();
    let a = asset(&s, "stocks");
    let e = trade(&s, entry(&a, "buy", "10", "100", "2026-01-02")).unwrap();
    let input =
        json!({"id":e["id"],"entry":entry(&a,"buy","20","100","2026-01-02"),"reason":"Correct"});
    let before = q_meta(&s);
    let p = q(
        &s,
        "finance.trades.preview",
        json!({"method":"finance.trades.update","params":input}),
    );
    assert_eq!(p["after"]["positions"][0]["quantity"], "20");
    assert_eq!(position(&s, "2026-01-02")["quantity"], "10");
    assert_eq!(q_meta(&s)["financeRevision"], before["financeRevision"]);
    value(&s, &a, "150", "2026-01-02");
    let mut input = input;
    input["previewToken"] = p["previewToken"].clone();
    assert_eq!(
        m(&s, "finance.trades.update", input).unwrap_err().code,
        "stale_snapshot"
    );
}
#[test]
fn portfolio_savings_estimate_and_adjustment_no_fake_income() {
    let s = service();
    let a=m(&s,"finance.assets.create",json!({"name":"Deposit","kind":"savings","unit":"deposit","layer":"Safety","annualRate":"0.1","startDate":"2026-01-01","maturityDate":"2026-01-31","interestDate":"2026-01-31"})).unwrap()["id"].as_str().unwrap().to_string();
    trade(&s, entry(&a, "opening", "1", "3650000", "2026-01-01")).unwrap();
    assert_eq!(position(&s, "2026-01-31")["estimatedInterest"], "30000");
    trade(
        &s,
        json!({"assetId":a,"kind":"stock_dividend","quantity":"0.5","date":"2026-02-01"}),
    )
    .unwrap();
    trade(&s,json!({"assetId":a,"kind":"adjustment","quantity":"-0.5","amount":"-10000","note":"Correct opening cost","date":"2026-02-02"})).unwrap();
    assert_eq!(position(&s, "2026-02-02")["bookCost"], "3640000");
    assert_eq!(
        q(&s, "finance.overview", json!({"asOf":"2026-02-02"}))["summary"]["income"],
        "0"
    );
}
#[test]
fn portfolio_fi_uses_market_assets_and_missing_eligible_blocks_progress() {
    let s = service();
    let a = asset(&s, "stocks");
    m(
        &s,
        "finance.goals.save",
        json!({"monthlySpending":"12000000","baselineDate":"2026-01-01","horizonYears":20}),
    )
    .unwrap();
    trade(&s, entry(&a, "opening", "10", "100000", "2026-01-01")).unwrap();
    assert!(q(&s, "finance.overview", json!({"asOf":"2026-01-02"}))["fi"].is_null());
    value(&s, &a, "150000", "2026-01-02");
    let o = q(&s, "finance.overview", json!({"asOf":"2026-01-02"}));
    assert_eq!(o["fi"]["eligibleNetAssets"], "1500000");
    let p = q(
        &s,
        "finance.goals.preview",
        json!({"goal":{"monthlySpending":"12000000","baselineDate":"2026-01-01","horizonYears":20},"asOf":"2026-01-02"}),
    );
    assert_eq!(p["fi"]["eligibleNetAssets"], "1500000");
}
#[test]
fn portfolio_same_date_edit_keeps_order_and_rejects_irreversible_overflow() {
    let s = service();
    let a = asset(&s, "stocks");
    let buy = trade(&s, entry(&a, "buy", "2", "1", "2026-01-01")).unwrap();
    trade(&s, entry(&a, "sell", "1", "2", "2026-01-01")).unwrap();
    let input = json!({"id":buy["id"],"entry":entry(&a,"buy","3","1","2026-01-01"),"reason":"Correct opening purchase"});
    let p = q(
        &s,
        "finance.trades.preview",
        json!({"method":"finance.trades.update","params":input}),
    );
    let mut input = input;
    input["previewToken"] = p["previewToken"].clone();
    m(&s, "finance.trades.update", input).unwrap();
    assert_eq!(position(&s, "2026-01-01")["quantity"], "2");
    let rev = q_meta(&s)["financeRevision"].clone();
    assert!(trade(
        &s,
        entry(&a, "buy", "9223372036854775807", "100", "2026-01-02")
    )
    .is_err());
    assert_eq!(q_meta(&s)["financeRevision"], rev);
}
#[test]
fn portfolio_export_native_ui_fixture() {
    let Some(path) = std::env::var_os("CADENCE_F5_FIXTURE_FILE") else {
        return;
    };
    let s = service();
    let a = asset(&s, "stocks");
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"10000000","date":"2026-01-01"}),
    )
    .unwrap();
    trade(&s, entry(&a, "buy", "10", "100000", "2026-01-02")).unwrap();
    value(&s, &a, "140000", "2026-01-03");
    let b = asset(&s, "crypto");
    trade(
        &s,
        entry(&b, "opening", "0.00000001", "1000000000", "2026-01-02"),
    )
    .unwrap();
    let p = s
        .query(QueryRequest {
            method: "finance.portfolio.get".into(),
            params: json!({"from":"2026-01-01"}),
        })
        .unwrap();
    std::fs::write(path,serde_json::to_string_pretty(&json!({"portfolio":p,"overview":q(&s,"finance.overview",json!({})),"accounts":q(&s,"finance.accounts.list",json!({"limit":100})),"categories":q(&s,"finance.categories.list",json!({"limit":100}))})).unwrap()).unwrap();
}
#[test]
fn portfolio_combined_historical_valuation_overflow_rolls_back() {
    let s = service();
    let a = asset(&s, "other");
    trade(&s, entry(&a, "opening", "1", "1", "2026-01-01")).unwrap();
    value(&s, &a, "9223372036854775806", "2026-01-02");
    let rev = q_meta(&s)["financeRevision"].clone();
    assert!(m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"2","date":"2026-01-01"})
    )
    .is_err());
    assert_eq!(q_meta(&s)["financeRevision"], rev);
}
#[test]
fn portfolio_quantity_precision_does_not_silently_drop_units() {
    let s = service();
    let a = asset(&s, "crypto");
    trade(
        &s,
        entry(
            &a,
            "opening",
            "1000000000000000000000",
            "0.00000001",
            "2026-01-01",
        ),
    )
    .unwrap();
    let rev = q_meta(&s)["financeRevision"].clone();
    assert!(trade(&s, entry(&a, "opening", "0.00000001", "1", "2026-01-02")).is_err());
    assert_eq!(q_meta(&s)["financeRevision"], rev);
}
#[test]
fn portfolio_v4_backup_reopen_idempotency_and_append_only() {
    let dir = std::env::temp_dir().join(format!(
        "cadence-f5-{}",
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
        ] {
            c.execute_batch(sql).unwrap();
        }
        c.execute("INSERT INTO finance_meta VALUES(1,?1,42,3)", [&epoch])
            .unwrap();
        c.execute("INSERT INTO request_results(request_id,database_epoch,payload,response) VALUES('old',?1,'{}','{\"ok\":true}')",[&epoch]).unwrap();
    }
    {
        let s = FinanceService::open(&path).unwrap();
        let meta = q_meta(&s);
        assert_eq!(meta["databaseEpoch"], epoch);
        assert_eq!(meta["financeRevision"], 42);
        assert_eq!(meta["marketRevision"], 3);
        assert_eq!(meta["result"]["schemaVersion"], 8);
        let a = asset(&s, "stocks");
        let meta = q_meta(&s);
        let r:MutationRequest=serde_json::from_value(json!({"method":"finance.trades.create","params":entry(&a,"buy","10","100","2026-01-01"),"requestId":"stable-trade","expectedDatabaseEpoch":epoch,"ifRevision":meta["financeRevision"]})).unwrap();
        let saved = s.mutate(r.clone()).unwrap();
        assert_eq!(s.mutate(r).unwrap(), saved);
        assert_eq!(position(&s, "2026-01-01")["quantity"], "10");
        let db = s.database.lock().unwrap();
        assert!(db
            .connection
            .execute("DELETE FROM asset_events", [])
            .is_err());
        assert!(db
            .connection
            .execute("DELETE FROM valuation_snapshots", [])
            .is_err());
    }
    {
        let s = FinanceService::open(&path).unwrap();
        assert_eq!(position(&s, "2026-01-01")["quantity"], "10");
        let files = std::fs::read_dir(&dir)
            .unwrap()
            .map(|r| r.unwrap().path())
            .collect::<Vec<_>>();
        let backup = files
            .iter()
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("finance-v4-")
            })
            .unwrap();
        let c = rusqlite::Connection::open(backup).unwrap();
        assert_eq!(
            c.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            4
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM request_results WHERE request_id='old'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }
    for file in std::fs::read_dir(&dir).unwrap() {
        std::fs::remove_file(file.unwrap().path()).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}
#[test]
fn portfolio_review_exact_half_basis_and_large_rational() {
    let s = service();
    let a = asset(&s, "stocks");
    trade(&s, entry(&a, "opening", "12", "0.5", "2026-01-01")).unwrap();
    trade(&s, entry(&a, "sell", "1", "2", "2026-01-02")).unwrap();
    let p = position(&s, "2026-01-02");
    assert_eq!(p["realizedNet"], "1");
    assert_eq!(p["bookCost"], "5");
}
#[test]
fn portfolio_review_savings_accrues_dated_principal_intervals() {
    let s = service();
    let a=m(&s,"finance.assets.create",json!({"name":"Deposit","kind":"savings","unit":"deposit","annualRate":"0.1","startDate":"2026-01-01","maturityDate":"2026-03-01"})).unwrap()["id"].as_str().unwrap().to_string();
    trade(&s, entry(&a, "opening", "1", "3650000", "2026-01-01")).unwrap();
    trade(&s, entry(&a, "buy", "1", "3650000", "2026-01-31")).unwrap();
    assert_eq!(position(&s, "2026-01-31")["estimatedInterest"], "30000");
    trade(&s, entry(&a, "sell", "2", "3650000", "2026-02-01")).unwrap();
    assert_eq!(position(&s, "2026-02-02")["estimatedInterest"], "32000");
}
#[test]
fn portfolio_review_history_versions_units_carry_forward_and_funding() {
    let s = service();
    let a = asset(&s, "gold");
    trade(&s, entry(&a, "opening", "1", "100", "2026-01-01")).unwrap();
    value(&s, &a, "200", "2026-01-02");
    let old = q(
        &s,
        "finance.portfolio.snapshots",
        json!({"from":"2026-01-02","to":"2026-01-02","limit":100}),
    );
    assert!(old["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["asOf"] == "2026-01-02"));
    assert!(m(
        &s,
        "finance.assets.update",
        json!({"id":a,"name":"Gold","kind":"gold","unit":"kg"})
    )
    .is_err());
    trade(&s,json!({"assetId":a,"kind":"adjustment","quantity":"0","amount":"50","note":"Correct basis","date":"2026-01-03"})).unwrap();
    let h = q(
        &s,
        "finance.portfolio.get",
        json!({"from":"2026-01-01","asOf":"2026-01-31"}),
    );
    assert_eq!(h["summary"]["valuationStatus"], "carry_forward");
    let last = h["history"].as_array().unwrap().last().unwrap();
    assert_eq!(last["netInvestmentFunding"], "100");
    assert_eq!(last["carryForwardCount"], 1);
    assert_eq!(last["oldestQuoteDate"], "2026-01-02");
    let new = q(
        &s,
        "finance.portfolio.snapshots",
        json!({"from":"2026-01-02","to":"2026-01-02","limit":100}),
    );
    assert!(old["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|o| new["items"].as_array().unwrap().contains(o)));
}
#[test]
fn portfolio_review_reinvest_has_two_cash_legs_and_export_is_complete() {
    let s = service();
    let a = asset(&s, "stocks");
    let e = trade(&s, {
        let mut e = entry(&a, "reinvest", "1", "100000", "2026-01-01");
        e["amount"] = json!("100000");
        e
    })
    .unwrap();
    {
        let db = s.database.lock().unwrap();
        let mut q=db.connection.prepare("SELECT amount FROM postings WHERE event_id=?1 AND cash_account_id='account-default' ORDER BY amount").unwrap();
        let ns = q
            .query_map([e["id"].as_str().unwrap()], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(ns, vec![-100000, 100000]);
    }
    let data = q(&s, "finance.trades.export", json!({}));
    assert_eq!(data["items"].as_array().unwrap().len(), 1);
    assert_eq!(data["items"][0]["entry"]["kind"], "reinvest");
    assert_eq!(
        data["snapshotKey"]["financeRevision"],
        q_meta(&s)["financeRevision"]
    );
    assert_eq!(
        q(&s, "finance.cashflow.get", json!({"id":e["id"]}))["amount"],
        "0"
    );
    assert_eq!(
        m(
            &s,
            "finance.cashflow.void",
            json!({"id":e["id"],"reason":"Use investment journal"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
}
