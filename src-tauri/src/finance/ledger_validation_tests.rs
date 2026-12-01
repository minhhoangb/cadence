use super::*;
use serde_json::{json, Value};
fn fixture() -> FinanceService {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":"finance.cashflow.create","params":{"kind":"expense","accountId":"account-default","date":"2024-01-01","amount":"1000"},"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":"fixture"})).unwrap()).unwrap();
    s
}
fn archive(s: &FinanceService) -> Value {
    let a = s
        .query(QueryRequest {
            method: "finance.export".into(),
            params: json!({"format":"json"}),
        })
        .unwrap();
    serde_json::from_str(a["result"]["content"].as_str().unwrap()).unwrap()
}
fn rejected(a: Value) {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    let p = s
        .query(QueryRequest {
            method: "finance.import.preview".into(),
            params: json!({"format":"json","content":a.to_string()}),
        })
        .unwrap();
    assert_eq!(p["result"]["canCommit"], false, "{p}");
}
fn column(a: &Value, t: &str, name: &str) -> usize {
    a["tables"][t]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|v| v == name)
        .unwrap()
}
#[test]
fn archive_journal_rejects_amount_metadata_divergence() {
    let mut a = archive(&fixture());
    let i = column(&a, "events", "amount");
    a["tables"]["events"]["rows"][0][i] = json!("1");
    let p = column(&a, "events", "payload");
    let mut v: Value =
        serde_json::from_str(a["tables"]["events"]["rows"][0][p].as_str().unwrap()).unwrap();
    v["amount"] = json!("1");
    a["tables"]["events"]["rows"][0][p] = json!(v.to_string());
    rejected(a);
}
#[test]
fn archive_journal_rejects_unknown_kind_and_balanced_unknown_accounts() {
    for kind in [true, false] {
        let mut a = archive(&fixture());
        if kind {
            let i = column(&a, "events", "kind");
            a["tables"]["events"]["rows"][0][i] = json!("invented_kind");
        } else {
            let i = column(&a, "postings", "ledger_account");
            a["tables"]["postings"]["rows"][0][i] = json!("invented_account");
        }
        rejected(a);
    }
}
#[test]
fn archive_journal_rejects_expense_line_metadata_divergence() {
    let mut a = archive(&fixture());
    let i = column(&a, "expense_lines", "amount");
    a["tables"]["expense_lines"]["rows"][0][i] = json!("1");
    rejected(a);
}

#[test]
fn archive_journal_accepts_generic_history_and_reversals() {
    let s = fixture();
    let write = |method: &str, p: Value| {
        let meta = s
            .query(QueryRequest {
                method: "finance.status".into(),
                params: json!({}),
            })
            .unwrap();
        s.mutate(serde_json::from_value(json!({"method":method,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).unwrap()["result"].clone()
    };
    write(
        "finance.cashflow.create",
        json!({"kind":"income","accountId":"account-default","date":"2024-01-01","amount":"5000","incomeGroup":"active"}),
    );
    let b = write("finance.accounts.create", json!({"name":"Bank"}))["id"].clone();
    write(
        "finance.transfers.create",
        json!({"accountId":"account-default","toAccountId":b,"date":"2024-01-02","amount":"2000","fee":"10"}),
    );
    let expense = write(
        "finance.cashflow.create",
        json!({"kind":"expense","accountId":"account-default","date":"2024-01-02","amount":"500"}),
    );
    let refund = write(
        "finance.cashflow.refund",
        json!({"lineId":expense["splits"][0]["id"],"accountId":"account-default","date":"2024-01-03","amount":"50"}),
    );
    write(
        "finance.cashflow.void",
        json!({"id":refund["id"],"reason":"wrong refund"}),
    );
    write(
        "finance.cashflow.update",
        json!({"id":expense["id"],"entry":{"kind":"expense","accountId":"account-default","date":"2024-01-02","amount":"550"},"reason":"correct receipt"}),
    );
    let a = archive(&s);
    let target = FinanceService::open(Path::new(":memory:")).unwrap();
    let p = target
        .query(QueryRequest {
            method: "finance.import.preview".into(),
            params: json!({"format":"json","content":a.to_string()}),
        })
        .unwrap();
    assert_eq!(p["result"]["canCommit"], true, "{p}");
}

#[test]
fn archive_journal_rejects_reversal_metadata_and_cash_account_divergence() {
    let s = fixture();
    let id = s
        .query(QueryRequest {
            method: "finance.cashflow.list".into(),
            params: json!({}),
        })
        .unwrap()["result"]["items"][0]["id"]
        .clone();
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":"finance.cashflow.void","params":{"id":id,"reason":"test reversal"},"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":"void"})).unwrap()).unwrap();
    let mut a = archive(&s);
    let i = column(&a, "events", "amount");
    a["tables"]["events"]["rows"][1][i] = json!("0");
    rejected(a);
    let mut a = archive(&fixture());
    let i = column(&a, "postings", "cash_account_id");
    a["tables"]["postings"]["rows"][0][i] = Value::Null;
    rejected(a);
}
