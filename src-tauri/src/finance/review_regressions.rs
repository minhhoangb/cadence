use super::*;
use serde_json::{json, Value};
fn s() -> FinanceService {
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
fn w(s: &FinanceService, m: &str, p: Value) -> Value {
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":m,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).unwrap()["result"].clone()
}
#[test]
fn existing_empty_database_is_never_initialized_or_changed() {
    for empty_schema in [false, true] {
        let path = std::env::temp_dir().join(format!(
            "cadence-empty-{}.sqlite3",
            &storage::new_epoch().unwrap()[..16]
        ));
        if empty_schema {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch("VACUUM").unwrap();
        } else {
            std::fs::write(&path, []).unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let error = FinanceService::open(&path)
            .err()
            .expect("Existing empty file must fail");
        assert_eq!(error.code, "data_corrupt");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(path).unwrap();
    }
}
#[test]
fn linked_cost_and_review_follow_sibling_restore_with_explicit_lineage() {
    let s = s();
    w(
        &s,
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":"2024-01","salary":"40000000","hoursPerWeek":"40"}),
    );
    let a = w(
        &s,
        "finance.cashflow.create",
        json!({"kind":"expense","accountId":"account-default","date":"2024-01-01","amount":"100"}),
    );
    let b = w(
        &s,
        "finance.cashflow.update",
        json!({"id":a["id"],"entry":{"kind":"expense","accountId":"account-default","date":"2024-01-01","amount":"200","splits":[{"id":a["splits"][0]["id"],"amount":"200","categoryId":"category-unknown"}]},"reason":"Correction"}),
    );
    w(
        &s,
        "finance.realIncome.saveCost",
        json!({"month":"2024-01","name":"Work","mode":"linked","splitLineId":b["splits"][0]["id"]}),
    );
    w(
        &s,
        "finance.realIncome.saveReview",
        json!({"mode":"linked","splitLineId":b["splits"][0]["id"]}),
    );
    w(
        &s,
        "finance.cashflow.void",
        json!({"id":b["id"],"reason":"Void"}),
    );
    let c = w(
        &s,
        "finance.cashflow.restore",
        json!({"id":a["id"],"reason":"Restore original"}),
    );
    let r = q(&s, "finance.realIncome.get", json!({"month":"2024-01"}));
    assert_eq!(r["wage"]["status"], "available");
    assert_eq!(r["wage"]["workRelatedCashCosts"], "100");
    assert_eq!(r["reviews"]["items"][0]["source"]["eventId"], c["id"]);
}
#[test]
fn complete_csv_archive_rejects_truncated_unreferenced_history_rows() {
    let s = s();
    let a = w(
        &s,
        "finance.assets.create",
        json!({"name":"Asset","kind":"stocks","unit":"share"}),
    );
    w(
        &s,
        "finance.trades.create",
        json!({"assetId":a["id"],"kind":"opening","date":"2024-01-01","quantity":"1","price":"100"}),
    );
    w(
        &s,
        "finance.assets.value",
        json!({"assetId":a["id"],"date":"2024-01-01","price":"110","source":"Manual"}),
    );
    let csv = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"archive"}),
    );
    let mut rows = exchange::parse_csv(csv["content"].as_str().unwrap(), ',').unwrap();
    assert_eq!(rows.last().unwrap()[0], "valuation_snapshots");
    rows.pop();
    let shortened = rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|v| exchange::csv_cell(v))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    let p = q(
        &self::s(),
        "finance.import.preview",
        json!({"format":"csvArchive","content":shortened}),
    );
    assert_eq!(p["canCommit"], false);
}
fn duplicate_event(archive: &mut Value, id: &str) {
    let cols = archive["tables"]["events"]["columns"]
        .as_array()
        .unwrap()
        .clone();
    let idx = |name: &str| cols.iter().position(|v| v == name).unwrap();
    let rows = archive["tables"]["events"]["rows"].as_array_mut().unwrap();
    let original = rows.iter().find(|r| r[idx("id")] == id).unwrap().clone();
    let mut duplicate = original;
    duplicate[idx("id")] = json!("duplicated-event");
    duplicate[idx("sequence")] = json!("1000000");
    rows.push(duplicate);
    let cols = archive["tables"]["postings"]["columns"]
        .as_array()
        .unwrap()
        .clone();
    let id_col = cols.iter().position(|v| v == "id").unwrap();
    let event_col = cols.iter().position(|v| v == "event_id").unwrap();
    let rows = archive["tables"]["postings"]["rows"]
        .as_array_mut()
        .unwrap();
    let original = rows
        .iter()
        .filter(|r| r[event_col] == id)
        .cloned()
        .collect::<Vec<_>>();
    for (i, mut row) in original.into_iter().enumerate() {
        row[event_col] = json!("duplicated-event");
        row[id_col] = json!((1000000 + i).to_string());
        rows.push(row);
    }
}
#[test]
fn archive_rejects_duplicate_effective_openings() {
    let s = s();
    let e = w(
        &s,
        "finance.accounts.opening",
        json!({"accountId":"account-default","date":"2024-01-01","amount":"100"}),
    );
    let raw = q(&s, "finance.export", json!({"format":"json"}));
    let mut a: Value = serde_json::from_str(raw["content"].as_str().unwrap()).unwrap();
    duplicate_event(&mut a, e["id"].as_str().unwrap());
    assert_eq!(
        q(
            &self::s(),
            "finance.import.preview",
            json!({"format":"json","content":a.to_string()})
        )["canCommit"],
        false
    );
}
#[test]
fn archive_rejects_multiple_effective_replacement_children() {
    let s = s();
    let a = w(
        &s,
        "finance.cashflow.create",
        json!({"kind":"income","accountId":"account-default","date":"2024-01-01","amount":"100"}),
    );
    w(
        &s,
        "finance.cashflow.void",
        json!({"id":a["id"],"reason":"Void"}),
    );
    let b = w(
        &s,
        "finance.cashflow.restore",
        json!({"id":a["id"],"reason":"Restore"}),
    );
    let raw = q(&s, "finance.export", json!({"format":"json"}));
    let mut a: Value = serde_json::from_str(raw["content"].as_str().unwrap()).unwrap();
    duplicate_event(&mut a, b["id"].as_str().unwrap());
    assert_eq!(
        q(
            &self::s(),
            "finance.import.preview",
            json!({"format":"json","content":a.to_string()})
        )["canCommit"],
        false
    );
}
