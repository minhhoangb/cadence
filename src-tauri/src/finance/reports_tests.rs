use super::*;
use serde_json::{json, Value};

#[test]
fn reports_freeze_effective_wages_and_all_value_reviews_without_new_expenses() {
    let s = service();
    m(
        &s,
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":"2024-01","salary":"40000000","hoursPerWeek":"40"}),
    )
    .unwrap();
    m(&s,"finance.realIncome.saveReview",json!({"mode":"simulation","name":"Book","date":"2024-01-12","amount":"2000000","valueGroup":"self_investment"})).unwrap();
    let p = json!({"period":"monthly","from":"2024-01-01","to":"2024-01-31","asOf":"2024-01-31"});
    let first = publish(&s, p.clone());
    assert_eq!(
        first["report"]["realIncome"]["months"][0]["profile"]["salary"],
        "40000000"
    );
    assert_eq!(
        first["report"]["realIncome"]["months"][0]["reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(first["report"]["summary"]["expense"], "0");
    m(
        &s,
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":"2024-01","salary":"50000000","hoursPerWeek":"40"}),
    )
    .unwrap();
    assert_eq!(q(&s, json!({"id":first["id"]}))["report"], first["report"]);
}
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn q(s: &FinanceService, p: Value) -> Value {
    s.query(QueryRequest {
        method: "finance.reports.get".into(),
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
    s.mutate(serde_json::from_value(json!({"method":method,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|v|v["result"].clone())
}
fn range() -> Value {
    json!({"period":"monthly","from":"2020-01-01","to":"2024-02-29","asOf":"2024-02-29"})
}
fn publish(s: &FinanceService, p: Value) -> Value {
    let live = q(s, p.clone());
    let mut input = p;
    input["snapshotKey"] = live["snapshotKey"].clone();
    m(s, "finance.reports.generate", input).unwrap()
}
#[test]
fn reports_full_history_and_shared_totals() {
    let s = service();
    for (date, amount) in [("2020-01-01", "100000"), ("2024-02-01", "200000")] {
        m(&s,"finance.cashflow.create",json!({"kind":"income","accountId":"account-default","date":date,"amount":amount,"incomeGroup":"active","source":"Salary"})).unwrap();
    }
    m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":"2024-02-02","amount":"10000"})).unwrap();
    let v = q(&s, range());
    assert_eq!(v["summary"]["income"], "300000");
    assert_eq!(v["metrics"]["savingsSurplus"], "290000");
    assert_eq!(v["history"][0]["from"], "2020-01-01");
    assert_eq!(v["sourceEvents"].as_array().unwrap().len(), 3);
    let o = s
        .query(QueryRequest {
            method: "finance.overview".into(),
            params: json!({"from":"2020-01-01","to":"2024-02-29","asOf":"2024-02-29"}),
        })
        .unwrap();
    assert_eq!(v["metrics"], o["result"]["metrics"]);
    for period in ["daily", "weekly", "yearly", "custom"] {
        let mut p = range();
        p["period"] = json!(period);
        assert!(q(&s, p)["history"].as_array().unwrap().len() > 0);
    }
}
#[test]
fn reports_market_epoch_and_scope_key_are_required() {
    let s = service();
    let p = range();
    let asset = m(
        &s,
        "finance.assets.create",
        json!({"name":"Stock","kind":"stocks","unit":"share"}),
    )
    .unwrap()["id"]
        .clone();
    m(&s,"finance.trades.create",json!({"assetId":asset,"kind":"opening","date":"2024-01-01","quantity":"10","price":"100","accountId":"account-default"})).unwrap();
    m(
        &s,
        "finance.assets.value",
        json!({"assetId":asset,"date":"2024-02-29","price":"110","source":"Manual fixture"}),
    )
    .unwrap();
    let published = publish(&s, p.clone());
    let old = q(&s, p.clone());
    let old_revision = old["snapshotKey"]["financeRevision"].as_i64().unwrap();
    assert_eq!(
        q(&s, json!({"id":published["id"]}))["newerDataAvailable"],
        false
    );
    m(
        &s,
        "finance.assets.value",
        json!({"assetId":asset,"date":"2024-02-29","price":"120","source":"Manual correction"}),
    )
    .unwrap();
    {
        let db = s.database.lock().unwrap();
        db.connection
            .execute(
                "UPDATE finance_meta SET finance_revision=?1,market_revision=market_revision+1",
                [old_revision],
            )
            .unwrap();
    }
    let fresh = q(&s, p.clone());
    assert_eq!(
        old["snapshotKey"]["financeRevision"],
        fresh["snapshotKey"]["financeRevision"]
    );
    assert_ne!(old["snapshotKey"], fresh["snapshotKey"]);
    assert_eq!(old["portfolio"]["summary"]["marketValue"], "1100");
    assert_eq!(fresh["portfolio"]["summary"]["marketValue"], "1200");
    assert_eq!(
        q(&s, json!({"id":published["id"]}))["report"],
        published["report"]
    );
    let mut input = p.clone();
    input["snapshotKey"] = old["snapshotKey"].clone();
    assert_eq!(
        m(&s, "finance.reports.generate", input.clone())
            .unwrap_err()
            .code,
        "stale_snapshot"
    );
    input["snapshotKey"] = fresh["snapshotKey"].clone();
    input["period"] = json!("daily");
    assert_eq!(
        m(&s, "finance.reports.generate", input).unwrap_err().code,
        "stale_snapshot"
    );
    {
        let db = s.database.lock().unwrap();
        db.connection
            .execute(
                "UPDATE finance_meta SET database_epoch=?1",
                [storage::new_epoch().unwrap()],
            )
            .unwrap();
    }
    let mut input = p;
    input["snapshotKey"] = fresh["snapshotKey"].clone();
    assert_eq!(
        m(&s, "finance.reports.generate", input).unwrap_err().code,
        "stale_snapshot"
    );
}
#[test]
fn reports_correction_keeps_publication_immutable_and_new_version() {
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","date":"2023-12-31","amount":"100000"}),
    )
    .unwrap();
    m(
        &s,
        "finance.budget.assign",
        json!({"month":"2024-01","categoryId":"category-unknown","amount":"100000"}),
    )
    .unwrap();
    let e=m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":"2024-01-01","amount":"40000"})).unwrap();
    let first = publish(&s, range());
    let id = first["id"].as_str().unwrap();
    let frozen = first["report"].clone();
    assert_eq!(q(&s, json!({"id":id}))["newerDataAvailable"], false);
    let feb_before = q(&s, range());
    m(&s,"finance.cashflow.update",json!({"id":e["id"],"entry":{"kind":"expense","accountId":"account-default","date":"2024-01-01","amount":"45000"},"reason":"Correct receipt"})).unwrap();
    let feb = q(&s, range());
    let rollover = |v: &Value| {
        v["budget"]["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "category-unknown")
            .unwrap()["rollover"]
            .clone()
    };
    assert_eq!(rollover(&feb_before), "60000");
    assert_eq!(rollover(&feb), "55000");
    let old = q(&s, json!({"id":id}));
    assert_eq!(old["report"], frozen);
    assert_eq!(old["newerDataAvailable"], true);
    assert_eq!(old["report"]["summary"]["expense"], "40000");
    let mut input = range();
    input["parentId"] = json!(id);
    input["snapshotKey"] = q(&s, range())["snapshotKey"].clone();
    let next = m(&s, "finance.reports.generate", input).unwrap();
    assert_eq!(next["version"], 2);
    assert_ne!(next["id"], first["id"]);
    assert_eq!(next["report"]["summary"]["expense"], "45000");
    let db = s.database.lock().unwrap();
    assert!(db
        .connection
        .execute("UPDATE report_snapshots SET payload='{}' WHERE id=?1", [id])
        .is_err());
}

#[test]
fn reports_native_ui_fixture() {
    let Some(path) = std::env::var_os("CADENCE_F7_REPORT_FIXTURE_FILE") else {
        return;
    };
    let s = service();
    m(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","date":"2020-01-01","amount":"10000000"}),
    )
    .unwrap();
    for (date, amount) in [("2020-01-02", "1000000"), ("2024-02-01", "2000000")] {
        m(&s,"finance.cashflow.create",json!({"kind":"income","accountId":"account-default","date":date,"amount":amount,"incomeGroup":"active","source":"Salary fixture"})).unwrap();
    }
    m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":"2024-02-02","amount":"100000","note":"Fixture <escaped>"})).unwrap();
    let published = publish(&s, range());
    let live = s
        .query(QueryRequest {
            method: "finance.reports.get".into(),
            params: range(),
        })
        .unwrap();
    let list = s
        .query(QueryRequest {
            method: "finance.reports.list".into(),
            params: json!({}),
        })
        .unwrap();
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    let mut envelope = meta;
    envelope["result"] = published;
    std::fs::write(
        path,
        serde_json::to_vec_pretty(&json!({"live":live,"published":envelope,"list":list})).unwrap(),
    )
    .unwrap();
}

#[test]
fn reports_archive_rejects_invalid_or_contradictory_provenance() {
    let source = service();
    publish(&source, range());
    let raw = source
        .query(QueryRequest {
            method: "finance.export".into(),
            params: json!({"format":"json"}),
        })
        .unwrap()["result"]["content"]
        .as_str()
        .unwrap()
        .to_string();
    for contradictory in [false, true] {
        let mut a: Value = serde_json::from_str(&raw).unwrap();
        let cols = a["tables"]["report_snapshots"]["columns"]
            .as_array()
            .unwrap();
        let key_col = cols
            .iter()
            .position(|v| v == "source_snapshot_key")
            .unwrap();
        let payload_col = cols.iter().position(|v| v == "payload").unwrap();
        if contradictory {
            let mut report: Value = serde_json::from_str(
                a["tables"]["report_snapshots"]["rows"][0][payload_col]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
            report["sourceSnapshotKey"]["marketRevision"] = json!(999);
            a["tables"]["report_snapshots"]["rows"][0][payload_col] = json!(report.to_string());
        } else {
            a["tables"]["report_snapshots"]["rows"][0][key_col] = json!("{}");
        }
        let result = service()
            .query(QueryRequest {
                method: "finance.import.preview".into(),
                params: json!({"format":"json","content":a.to_string()}),
            })
            .unwrap();
        assert_eq!(result["result"]["canCommit"], false, "{result}");
    }
}
