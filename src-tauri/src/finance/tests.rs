use super::*;
use serde_json::{json, Value};

fn service() -> FinanceService {
    FinanceService::open(std::path::Path::new(":memory:")).unwrap()
}
fn query(service: &FinanceService, method: &str, params: Value) -> Value {
    service
        .query(QueryRequest {
            method: method.into(),
            params,
        })
        .unwrap()
}
fn request(service: &FinanceService, id: &str, name: &str) -> MutationRequest {
    let state = query(service, "finance.status", json!({}));
    serde_json::from_value(json!({
        "method":"finance.settings.update", "params":{"displayName":name},
        "expectedDatabaseEpoch":state["databaseEpoch"],
        "ifRevision":state["financeRevision"], "requestId":id
    }))
    .unwrap()
}

#[test]
fn exact_money_and_decimal_boundaries() {
    assert_eq!(
        money::parse_money("9007199254740993").unwrap(),
        9007199254740993
    );
    assert_eq!(
        money::parse_money("-9223372036854775808").unwrap(),
        i64::MIN
    );
    for invalid in [
        "9223372036854775808",
        "-9223372036854775809",
        "1.0",
        "1e3",
        "01",
        "+1",
        "-0",
        " 1",
    ] {
        assert!(money::parse_money(invalid).is_err(), "accepted {invalid}");
    }
    assert_eq!(
        money::parse_decimal("0.00000001").unwrap().to_string(),
        "0.00000001"
    );
    for invalid in [
        "1e3",
        "1,2",
        "+1",
        "01",
        "1.00",
        "-0",
        "0.00000000000000000000000000001",
    ] {
        assert!(money::parse_decimal(invalid).is_err(), "accepted {invalid}");
    }
    assert_eq!(
        money::round_money(money::parse_decimal("1.5").unwrap()).unwrap(),
        2
    );
    assert_eq!(
        money::round_money(money::parse_decimal("-1.5").unwrap()).unwrap(),
        -2
    );
    assert!(money::round_money(money::parse_decimal("9223372036854775807.5").unwrap()).is_err());
}

#[test]
fn migration_reopen_preserves_data() {
    let path = std::env::temp_dir().join(format!(
        "cadence-finance-{}.sqlite3",
        storage::new_epoch().unwrap()
    ));
    let original_epoch;
    {
        let service = FinanceService::open(&path).unwrap();
        original_epoch = query(&service, "finance.status", json!({}))["databaseEpoch"].clone();
        service
            .mutate(request(&service, "persist", "Tên của tôi"))
            .unwrap();
    }
    {
        let service = FinanceService::open(&path).unwrap();
        assert_eq!(
            query(&service, "finance.status", json!({}))["databaseEpoch"],
            original_epoch
        );
        assert_eq!(
            query(&service, "finance.status", json!({}))["financeRevision"],
            1
        );
        assert_eq!(
            query(&service, "finance.settings.get", json!({}))["result"]["displayName"],
            "Tên của tôi"
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn same_request_returns_original_result() {
    let service = service();
    let first = request(&service, "same", "First");
    let result = service.mutate(first.clone()).unwrap();
    service.mutate(request(&service, "new", "Second")).unwrap();
    assert_eq!(service.mutate(first).unwrap(), result);
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        2
    );
    let receipt = query(
        &service,
        "finance.requests.get",
        json!({"requestId":"same", "expectedDatabaseEpoch":result["databaseEpoch"]}),
    );
    assert_eq!(receipt["result"]["response"], result);
}

#[test]
fn same_key_different_payload_rejected() {
    let service = service();
    service.mutate(request(&service, "same", "First")).unwrap();
    assert_eq!(
        service
            .mutate(request(&service, "same", "Different"))
            .unwrap_err()
            .code,
        "duplicate_request"
    );
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        1
    );
}

#[test]
fn stale_revision_rejected() {
    let service = service();
    let stale = request(&service, "old", "Old");
    service.mutate(request(&service, "fresh", "Fresh")).unwrap();
    assert_eq!(service.mutate(stale).unwrap_err().code, "stale_revision");
    assert_eq!(
        query(&service, "finance.settings.get", json!({}))["result"]["displayName"],
        "Fresh"
    );
}

#[test]
fn old_epoch_is_rejected_even_when_revision_matches() {
    let service = service();
    let mut old = request(&service, "old-db", "Wrong database");
    old.expected_database_epoch = "previous-database-epoch".into();
    assert_eq!(
        service.mutate(old).unwrap_err().code,
        "stale_database_epoch"
    );
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        0
    );
    let state = query(&service, "finance.status", json!({}));
    assert_eq!(service.query(QueryRequest { method:"finance.requests.get".into(), params:json!({"requestId":"old-db", "expectedDatabaseEpoch":state["databaseEpoch"]}) }).unwrap()["result"]["found"], false);
}

#[test]
fn rollback_does_not_advance_revision() {
    let mut database = storage::Database::open(std::path::Path::new(":memory:")).unwrap();
    let req = serde_json::from_value(json!({"method":"finance.settings.update", "params":{"displayName":"X"}, "expectedDatabaseEpoch":storage::metadata(&database.connection).unwrap().database_epoch, "ifRevision":0,"requestId":"failed"})).unwrap();
    let error = database
        .mutate(&req, |tx| {
            tx.execute(
                "UPDATE finance_settings SET display_name = 'partial' WHERE id = 1",
                [],
            )?;
            Err(FinanceError::new("storage_error", "Simulated disk failure"))
        })
        .unwrap_err();
    assert_eq!(error.code, "storage_error");
    assert_eq!(
        storage::metadata(&database.connection)
            .unwrap()
            .finance_revision,
        0
    );
    assert_eq!(
        database
            .connection
            .query_row("SELECT display_name FROM finance_settings", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        ""
    );
    assert_eq!(
        database
            .connection
            .query_row("SELECT count(*) FROM request_results", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn bad_params_and_unknown_methods_never_write() {
    let service = service();
    let mut req = request(&service, "invalid", "Name");
    req.params = json!({"displayName":8});
    assert_eq!(service.mutate(req).unwrap_err().code, "invalid_params");
    let mut req = request(&service, "unknown", "Name");
    req.method = "finance.sql".into();
    assert_eq!(service.mutate(req).unwrap_err().code, "unsupported");
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        0
    );
}

#[test]
fn receipt_write_failure_rolls_back_business_rows_and_revision() {
    let service = service();
    let req = request(&service, "receipt-failure", "Must roll back");
    service.database.lock().unwrap().connection.execute_batch("CREATE TRIGGER fail_receipt BEFORE INSERT ON request_results BEGIN SELECT RAISE(ABORT, 'QA write failure'); END;").unwrap();
    assert_eq!(
        service.mutate(req.clone()).unwrap_err().code,
        "storage_error"
    );
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        0
    );
    assert_eq!(
        query(&service, "finance.settings.get", json!({}))["result"]["displayName"],
        ""
    );
    service
        .database
        .lock()
        .unwrap()
        .connection
        .execute_batch("DROP TRIGGER fail_receipt;")
        .unwrap();
    assert_eq!(service.mutate(req).unwrap()["financeRevision"], 1);
}

#[test]
fn concurrent_retries_commit_once() {
    let service = std::sync::Arc::new(service());
    let req = request(&service, "parallel", "One change");
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let service = service.clone();
            let req = req.clone();
            std::thread::spawn(move || service.mutate(req).unwrap())
        })
        .collect();
    for thread in threads {
        assert_eq!(thread.join().unwrap()["financeRevision"], 1);
    }
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        1
    );
}

#[test]
fn corrupt_or_unknown_storage_is_never_reset() {
    let path = std::env::temp_dir().join(format!(
        "cadence-finance-corrupt-{}.sqlite3",
        storage::new_epoch().unwrap()
    ));
    let bytes = b"Damaged finance data -- preserve me";
    std::fs::write(&path, bytes).unwrap();
    let Err(error) = FinanceService::open(&path) else {
        panic!("Corrupt database was accepted");
    };
    assert_eq!(error.code, "data_corrupt");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    std::fs::remove_file(&path).unwrap();
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE unrelated (id INTEGER); INSERT INTO unrelated VALUES (17);")
            .unwrap();
    }
    assert!(FinanceService::open(&path).is_err());
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT id FROM unrelated", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            17
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'finance_meta'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn restored_epoch_rejects_old_receipts_even_at_the_same_revision() {
    let service = service();
    let old_request = request(&service, "epoch-receipt", "Before restore");
    let old_response = service.mutate(old_request.clone()).unwrap();
    let new_epoch = storage::new_epoch().unwrap();
    // Model the fresh epoch that the future restore workflow must assign.
    service
        .database
        .lock()
        .unwrap()
        .connection
        .execute("UPDATE finance_meta SET database_epoch = ?1", [&new_epoch])
        .unwrap();
    let mut stale = old_request.clone();
    stale.if_revision = 1;
    assert_eq!(
        service.mutate(stale).unwrap_err().code,
        "stale_database_epoch"
    );
    assert_eq!(service.query(QueryRequest { method: "finance.requests.get".into(), params: json!({"requestId":"epoch-receipt", "expectedDatabaseEpoch":old_response["databaseEpoch"]}) }).unwrap_err().code, "stale_database_epoch");
    assert_eq!(
        query(
            &service,
            "finance.requests.get",
            json!({"requestId":"epoch-receipt", "expectedDatabaseEpoch":new_epoch})
        )["result"]["found"],
        false
    );
    let saved = service
        .mutate(request(
            &service,
            "epoch-receipt",
            "After explicit reconciliation",
        ))
        .unwrap();
    assert_eq!(saved["databaseEpoch"], new_epoch);
    assert_eq!(saved["financeRevision"], 2);
}

#[test]
fn request_ids_use_the_same_printable_ascii_contract_for_save_and_lookup() {
    let service = service();
    let saved = service
        .mutate(request(&service, "action 1", "Printable ID"))
        .unwrap();
    assert_eq!(
        query(
            &service,
            "finance.requests.get",
            json!({"requestId":"action 1", "expectedDatabaseEpoch":saved["databaseEpoch"]})
        )["result"]["found"],
        true
    );
    for id in ["", "é", "line\nbreak", "tab\tid"] {
        assert_eq!(
            service
                .mutate(request(&service, id, "Invalid ID"))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            service
                .query(QueryRequest {
                    method: "finance.requests.get".into(),
                    params: json!({"requestId":id, "expectedDatabaseEpoch":saved["databaseEpoch"]})
                })
                .unwrap_err()
                .code,
            "invalid_params"
        );
    }
    assert_eq!(
        query(&service, "finance.status", json!({}))["financeRevision"],
        1
    );
}
