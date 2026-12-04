use super::*;
use serde_json::{json, Value};
use std::path::Path;

#[test]
fn archives_preserve_incomplete_onboarding_drafts_without_treating_them_as_money() {
    let s = service();
    w(
        &s,
        "finance.onboarding.save",
        json!({"step":1,"status":"in_progress","draft":{"monthlySpending":"","horizonYears":"still deciding"}}),
        "draft",
    );
    let raw = q(&s, "finance.export", json!({"format":"json"}));
    let p = q(
        &service(),
        "finance.import.preview",
        json!({"format":"json","content":raw["content"]}),
    );
    assert_eq!(p["canCommit"], true, "{p}");
    let backup = w(&s, "finance.backup.create", json!({}), "backup");
    let bytes = q(
        &s,
        "finance.backup.read",
        json!({"backupId":backup["backupId"]}),
    );
    assert_eq!(
        q(
            &s,
            "finance.backup.preview",
            json!({"dataHex":bytes["dataHex"]})
        )["valid"],
        true
    );
}

#[test]
fn complete_csv_archive_round_trip_preserves_all_domain_history() {
    let s = service();
    w(
        &s,
        "finance.cashflow.create",
        json!({"kind":"income","accountId":"account-default","date":"2020-01-01","amount":"9007199254740993","note":"Salary, UTF-8\nCadence – kiểm thử"}),
        "source",
    );
    let first = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"archive","limit":5}),
    );
    let mut content = first["content"].as_str().unwrap().to_owned();
    let mut offset = first["nextOffset"].clone();
    while let Some(n) = offset.as_u64() {
        let p = q(
            &s,
            "finance.export",
            json!({"format":"csv","table":"archive","limit":5,"offset":n,"snapshotKey":first["snapshotKey"]}),
        );
        content.push_str(p["content"].as_str().unwrap());
        offset = p["nextOffset"].clone();
    }
    let target = service();
    let mut input = json!({"format":"csvArchive","content":content});
    let preview = q(&target, "finance.import.preview", input.clone());
    assert_eq!(preview["canCommit"], true, "{preview}");
    input["previewToken"] = preview["previewToken"].clone();
    w(&target, "finance.import.commit", input, "csv-archive");
    assert_eq!(
        q(&target, "finance.cashflow.workspace", json!({}))["summary"]["totalCash"],
        "9007199254740993"
    );
    assert!(
        q(&target, "finance.cashflow.list", json!({}))["items"][0]["note"]
            .as_str()
            .unwrap()
            .contains("Cadence – kiểm thử")
    );
}

#[test]
fn csv_export_and_ledger_pagination_reach_100000_events_without_history_cap() {
    let s = service();
    {
        let db = s.database.lock().unwrap();
        db.connection.execute_batch("BEGIN; WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<100000) INSERT INTO events(id,business_date,kind,account_id,amount,payload,search_text) SELECT 'volume-'||n,'2020-01-01','income','account-default',1,'{\"kind\":\"income\",\"date\":\"2020-01-01\",\"amount\":\"1\",\"accountId\":\"account-default\"}','' FROM numbers; INSERT INTO postings(event_id,ledger_account,cash_account_id,amount) SELECT id,'cash:account-default','account-default',1 FROM events; INSERT INTO postings(event_id,ledger_account,amount) SELECT id,'income:active',-1 FROM events; COMMIT;").unwrap();
    }
    let page = q(
        &s,
        "finance.cashflow.list",
        json!({"offset":99980,"limit":20}),
    );
    assert_eq!(page["total"], 100000);
    assert_eq!(page["items"].as_array().unwrap().len(), 20);
    assert!(page["nextOffset"].is_null());
    let first = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"events","limit":10000}),
    );
    let tail = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"events","offset":90000,"limit":10000,"snapshotKey":first["snapshotKey"]}),
    );
    assert_eq!(tail["total"], 100000);
    assert!(tail["nextOffset"].is_null());
    assert_eq!(
        exchange::parse_csv(tail["content"].as_str().unwrap(), ',')
            .unwrap()
            .len(),
        10000
    );
    assert!(tail["content"].as_str().unwrap().contains("volume-100000"));
}

#[test]
fn schema6_migrates_with_consistent_backup_and_preserves_receipts_and_identity() {
    let dir = std::env::temp_dir().join(format!(
        "cadence-f7-v6-{}",
        &storage::new_epoch().unwrap()[..16]
    ));
    std::fs::create_dir_all(&dir).unwrap();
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
            include_str!("migrations/006_debts.sql"),
        ] {
            c.execute_batch(sql).unwrap();
        }
        c.execute("INSERT INTO finance_meta VALUES(1,?1,3,2)", [&epoch])
            .unwrap();
        c.execute("UPDATE finance_settings SET display_name='Version six'", [])
            .unwrap();
        c.execute("INSERT INTO request_results(request_id,database_epoch,payload,response) VALUES('old',?1,'{}','{}')",[&epoch]).unwrap();
    }
    let s = FinanceService::open(&path).unwrap();
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    assert_eq!(meta["result"]["schemaVersion"], 8);
    assert_eq!(meta["databaseEpoch"], epoch);
    assert_eq!(meta["financeRevision"], 3);
    assert_eq!(meta["marketRevision"], 2);
    assert_eq!(
        q(
            &s,
            "finance.requests.get",
            json!({"requestId":"old","expectedDatabaseEpoch":epoch})
        )["found"],
        true
    );
    drop(s);
    let backups = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("finance-v6-"))
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1);
    let c = rusqlite::Connection::open(backups[0].path()).unwrap();
    assert_eq!(
        c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        6
    );
    drop(c);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn archive_rejects_damaged_report_source_key() {
    let s = service();
    let live = q(&s, "finance.reports.get", json!({}));
    w(
        &s,
        "finance.reports.generate",
        json!({"snapshotKey":live["snapshotKey"]}),
        "publish",
    );
    let export = q(&s, "finance.export", json!({"format":"json"}));
    let mut archive: Value = serde_json::from_str(export["content"].as_str().unwrap()).unwrap();
    let cols = archive["tables"]["report_snapshots"]["columns"]
        .as_array()
        .unwrap();
    let key = cols
        .iter()
        .position(|v| v == "source_snapshot_key")
        .unwrap();
    archive["tables"]["report_snapshots"]["rows"][0][key] = json!("not JSON");
    let p = q(
        &service(),
        "finance.import.preview",
        json!({"format":"json","content":archive.to_string()}),
    );
    assert_eq!(p["canCommit"], false);
}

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
fn req(s: &FinanceService, m: &str, p: Value, id: &str) -> MutationRequest {
    let r = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    serde_json::from_value(json!({"method":m,"params":p,"expectedDatabaseEpoch":r["databaseEpoch"],"ifRevision":r["financeRevision"],"requestId":id})).unwrap()
}
fn w(s: &FinanceService, m: &str, p: Value, id: &str) -> Value {
    s.mutate(req(s, m, p, id)).unwrap()["result"].clone()
}
fn csv(content: &str) -> Value {
    json!({"format":"csv","content":content,"source":"test-bank","locale":"canonical","mapping":{"date":"date","kind":"kind","amount":"amount","externalId":"id","note":"note"}})
}

#[test]
fn csv_preview_atomic_commit_duplicates_and_multiline() {
    let s = service();
    let input=csv("date,kind,amount,id,note\r\n2026-01-01,income,9007199254740993,a,\"Lương, tháng\nUTF-8\"\r\n2026-01-02,expense,123,b,=SUM(A1)\r\n");
    let p = q(&s, "finance.import.preview", input.clone());
    assert_eq!(p["validRows"], 2);
    assert_eq!(p["summary"]["income"], "9007199254740993");
    assert_eq!(p["summary"]["expense"], "123");
    assert_eq!(q(&s, "finance.cashflow.list", json!({}))["total"], 0);
    let mut commit = input.clone();
    commit["previewToken"] = p["previewToken"].clone();
    w(&s, "finance.import.commit", commit.clone(), "import");
    assert_eq!(q(&s, "finance.cashflow.list", json!({}))["total"], 2);
    let dup = q(&s, "finance.import.preview", input);
    assert_eq!(dup["duplicates"], 2);
    assert_eq!(dup["canCommit"], false);
    assert!(s
        .mutate(req(&s, "finance.import.commit", commit, "new-id"))
        .is_err());
    let exported = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"events","offset":0,"limit":1}),
    );
    assert_eq!(exported["total"], 2);
    assert_eq!(exported["nextOffset"], 1);
    assert!(exported["content"]
        .as_str()
        .unwrap()
        .contains("9007199254740993"));
    let tail = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"events","offset":1,"limit":1,"snapshotKey":exported["snapshotKey"]}),
    );
    assert!(tail["content"].as_str().unwrap().contains("=SUM(A1)"));
    w(
        &s,
        "finance.accounts.create",
        json!({"name":"=SUM(A1)"}),
        "formula-name",
    );
    let accounts = q(
        &s,
        "finance.export",
        json!({"format":"csv","table":"accounts"}),
    );
    assert!(accounts["content"].as_str().unwrap().contains("'=SUM(A1)"));
}

#[test]
fn invalid_csv_batch_writes_nothing_and_locale_is_explicit() {
    let s = service();
    let bad =
        csv("date,kind,amount,id,note\n2026-01-01,income,100,a,ok\n2026-01-02,expense,bad,b,no\n");
    let p = q(&s, "finance.import.preview", bad.clone());
    assert_eq!(p["canCommit"], false);
    assert_eq!(p["errors"].as_array().unwrap().len(), 1);
    let mut c = bad;
    c["previewToken"] = p["previewToken"].clone();
    assert!(s
        .mutate(req(&s, "finance.import.commit", c, "bad"))
        .is_err());
    assert_eq!(q(&s, "finance.cashflow.list", json!({}))["total"], 0);
    let mut vn = csv("date,kind,amount,id,note\n2026-01-01,income,\"1.234.567\",a,ok\n");
    vn["locale"] = json!("vi-VN");
    let p = q(&s, "finance.import.preview", vn.clone());
    assert_eq!(p["canCommit"], true);
    vn["previewToken"] = p["previewToken"].clone();
    w(&s, "finance.import.commit", vn, "vn");
    assert_eq!(
        q(&s, "finance.overview", json!({}))["summary"]["totalCash"],
        "1234567"
    );
}

#[test]
fn json_archive_round_trip_exact_and_malformed_archive_rejected() {
    let s = service();
    w(
        &s,
        "finance.cashflow.create",
        json!({"kind":"income","amount":"9007199254740993","accountId":"account-default","date":"2026-01-01","source":"Lương"}),
        "salary",
    );
    let a = q(&s, "finance.export", json!({"format":"json"}));
    let t = service();
    let input = json!({"format":"json","content":a["content"].as_str().unwrap()});
    let p = q(&t, "finance.import.preview", input.clone());
    assert_eq!(p["canCommit"], true, "{p}");
    let mut c = input;
    c["previewToken"] = p["previewToken"].clone();
    w(&t, "finance.import.commit", c, "roundtrip");
    assert_eq!(
        q(&t, "finance.overview", json!({}))["summary"]["totalCash"],
        "9007199254740993"
    );
    let mut archive: Value = serde_json::from_str(a["content"].as_str().unwrap()).unwrap();
    archive["tables"]["events"]["rows"][0][4] = json!("1.5");
    let p = q(
        &service(),
        "finance.import.preview",
        json!({"format":"json","content":archive.to_string()}),
    );
    assert_eq!(p["canCommit"], false);
}

#[test]
fn wal_backup_restore_rotates_epoch_and_preserves_current_on_corruption() {
    let dir = std::env::temp_dir().join(format!(
        "cadence-f7-{}",
        &storage::new_epoch().unwrap()[..16]
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("finance.sqlite3");
    let s = FinanceService::open(&path).unwrap();
    w(
        &s,
        "finance.settings.update",
        json!({"displayName":"Before"}),
        "before",
    );
    let old = req(
        &s,
        "finance.settings.update",
        json!({"displayName":"Old draft"}),
        "old-draft",
    );
    let saved = w(&s, "finance.backup.create", json!({}), "backup");
    let backup = q(
        &s,
        "finance.backup.read",
        json!({"backupId":saved["backupId"]}),
    );
    assert!(backup["dataHex"]
        .as_str()
        .unwrap()
        .starts_with("53514c69746520666f726d6174203300"));
    w(
        &s,
        "finance.settings.update",
        json!({"displayName":"After"}),
        "after",
    );
    let input = json!({"dataHex":backup["dataHex"]});
    let p = q(&s, "finance.backup.preview", input.clone());
    assert_eq!(p["valid"], true);
    let mut restore = input;
    restore["previewToken"] = p["previewToken"].clone();
    let r = s
        .mutate(req(&s, "finance.backup.restore", restore, "restore"))
        .unwrap();
    assert_ne!(r["databaseEpoch"], old.expected_database_epoch);
    assert!(r["result"]["safetyBackup"].is_string());
    assert_eq!(
        q(&s, "finance.settings.get", json!({}))["displayName"],
        "Before"
    );
    assert_eq!(s.mutate(old).unwrap_err().code, "stale_database_epoch");
    assert!(s
        .query(QueryRequest {
            method: "finance.backup.preview".into(),
            params: json!({"dataHex":"00010203"})
        })
        .is_err());
    assert_eq!(
        q(&s, "finance.settings.get", json!({}))["displayName"],
        "Before"
    );
    drop(s);
    let reopened = FinanceService::open(&path).unwrap();
    assert_eq!(
        q(&reopened, "finance.settings.get", json!({}))["displayName"],
        "Before"
    );
    drop(reopened);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_preview_is_bound_to_market_epoch_and_exact_content_and_receipt_failure_rolls_back() {
    let s = service();
    let input = csv("date,kind,amount,id,note\n2026-01-01,income,100,a,ok\n");
    let p = q(&s, "finance.import.preview", input.clone());
    let mut commit = input.clone();
    commit["previewToken"] = p["previewToken"].clone();
    {
        let db = s.database.lock().unwrap();
        db.connection
            .execute(
                "UPDATE finance_meta SET market_revision=market_revision+1",
                [],
            )
            .unwrap();
    }
    assert_eq!(
        s.mutate(req(&s, "finance.import.commit", commit, "stale-market"))
            .unwrap_err()
            .code,
        "stale_snapshot"
    );
    let p = q(&s, "finance.import.preview", input.clone());
    let mut c = input;
    c["previewToken"] = p["previewToken"].clone();
    {
        let db = s.database.lock().unwrap();
        db.connection.execute_batch("CREATE TRIGGER fail_import_receipt BEFORE INSERT ON request_results BEGIN SELECT RAISE(ABORT,'receipt failure'); END;").unwrap();
    }
    assert!(s
        .mutate(req(&s, "finance.import.commit", c, "write-failed"))
        .is_err());
    assert_eq!(q(&s, "finance.cashflow.list", json!({}))["total"], 0);
    let db = s.database.lock().unwrap();
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM import_external_ids", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn restore_rejects_future_schema_unbalanced_data_and_request_id_collision() {
    let s = service();
    w(
        &s,
        "finance.cashflow.create",
        json!({"kind":"income","amount":"100","accountId":"account-default","date":"2026-01-01"}),
        "salary",
    );
    let saved = w(&s, "finance.backup.create", json!({}), "backup");
    let backup = q(
        &s,
        "finance.backup.read",
        json!({"backupId":saved["backupId"]}),
    );
    let path = std::env::temp_dir().join(format!(
        "cadence-f7-mutant-{}.sqlite3",
        &storage::new_epoch().unwrap()[..16]
    ));
    std::fs::write(
        &path,
        exchange::unhex(backup["dataHex"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.pragma_update(None, "user_version", 99).unwrap();
    }
    let bytes = std::fs::read(&path).unwrap();
    assert!(s
        .query(QueryRequest {
            method: "finance.backup.preview".into(),
            params: json!({"dataHex":exchange::hex(&bytes)})
        })
        .is_err());
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.pragma_update(None, "user_version", 7).unwrap();
        c.execute_batch("DROP TRIGGER postings_no_update; UPDATE postings SET amount=1 WHERE id=(SELECT min(id) FROM postings); CREATE TRIGGER postings_no_update BEFORE UPDATE ON postings BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;").unwrap();
    }
    let bytes = std::fs::read(&path).unwrap();
    assert!(s
        .query(QueryRequest {
            method: "finance.backup.preview".into(),
            params: json!({"dataHex":exchange::hex(&bytes)})
        })
        .is_err());
    std::fs::remove_file(path).unwrap();
    let p = q(
        &s,
        "finance.backup.preview",
        json!({"dataHex":backup["dataHex"]}),
    );
    let restore = json!({"dataHex":backup["dataHex"],"previewToken":p["previewToken"]});
    assert_eq!(
        s.mutate(req(&s, "finance.backup.restore", restore, "salary"))
            .unwrap_err()
            .code,
        "duplicate_request"
    );
    assert_eq!(
        q(&s, "finance.overview", json!({}))["summary"]["totalCash"],
        "100"
    );
}

#[test]
fn csv_parser_rejects_ambiguous_quotes_and_duplicate_ids_inside_batch() {
    for bad in ["a,b\n\"x,y", "a,b\nx\"y,z", "a,b\n\"x\"oops,y"] {
        assert!(exchange::parse_csv(bad, ',').is_err());
    }
    let s = service();
    let i = csv(
        "date,kind,amount,id,note\n2026-01-01,income,100,a,ok\n2026-01-02,income,100,a,same ID\n",
    );
    let p = q(&s, "finance.import.preview", i.clone());
    assert_eq!(p["canCommit"], false);
    assert_eq!(p["duplicates"], 1);
    let mut i = i;
    i["duplicatePolicy"] = json!("skip");
    let p = q(&s, "finance.import.preview", i.clone());
    assert_eq!(p["canCommit"], true);
    assert_eq!(p["validRows"], 1);
    i["previewToken"] = p["previewToken"].clone();
    w(&s, "finance.import.commit", i, "skip");
    assert_eq!(q(&s, "finance.cashflow.list", json!({}))["total"], 1);
}

#[test]
fn restore_destination_busy_rolls_back_live_database_and_keeps_safety_backup() {
    let dir = std::env::temp_dir().join(format!(
        "cadence-f7-busy-{}",
        &storage::new_epoch().unwrap()[..16]
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("finance.sqlite3");
    let s = FinanceService::open(&path).unwrap();
    w(
        &s,
        "finance.settings.update",
        json!({"displayName":"Backup"}),
        "a",
    );
    let b = w(&s, "finance.backup.create", json!({}), "backup");
    let b = q(&s, "finance.backup.read", json!({"backupId":b["backupId"]}));
    w(
        &s,
        "finance.settings.update",
        json!({"displayName":"Keep this"}),
        "b",
    );
    let p = q(
        &s,
        "finance.backup.preview",
        json!({"dataHex":b["dataHex"]}),
    );
    let r = req(
        &s,
        "finance.backup.restore",
        json!({"dataHex":b["dataHex"],"previewToken":p["previewToken"]}),
        "busy-restore",
    );
    let lock = rusqlite::Connection::open(&path).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(s.mutate(r.clone()).is_err());
    lock.execute_batch("ROLLBACK").unwrap();
    drop(lock);
    assert_eq!(
        q(&s, "finance.settings.get", json!({}))["displayName"],
        "Keep this"
    );
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    assert_eq!(meta["databaseEpoch"], r.expected_database_epoch);
    assert_eq!(meta["financeRevision"], r.if_revision);
    assert!(std::fs::read_dir(dir.join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|p| p.file_name().to_string_lossy().starts_with("safety-")));
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn json_full_domain_archive_restores_renamed_defaults_quotes_and_report_versions() {
    let s = service();
    w(
        &s,
        "finance.accounts.update",
        json!({"id":"account-default","name":"Renamed primary"}),
        "rename",
    );
    w(
        &s,
        "finance.cashflow.create",
        json!({"kind":"income","date":"2026-01-01","accountId":"account-default","amount":"10000000"}),
        "income",
    );
    let a = w(
        &s,
        "finance.assets.create",
        json!({"name":"Exact crypto","kind":"crypto","unit":"coin"}),
        "asset",
    );
    w(
        &s,
        "finance.trades.create",
        json!({"assetId":a["id"],"kind":"opening","date":"2026-01-02","quantity":"0.00000001","price":"123456789"}),
        "opening",
    );
    w(
        &s,
        "finance.assets.value",
        json!({"assetId":a["id"],"date":"2026-01-02","price":"223456789","source":"Manual"}),
        "quote",
    );
    let range =
        json!({"period":"custom","from":"2026-01-01","to":"2026-01-31","asOf":"2026-01-31"});
    let report = q(&s, "finance.reports.get", range.clone());
    let mut publish = range;
    publish["snapshotKey"] = report["snapshotKey"].clone();
    let saved = w(&s, "finance.reports.generate", publish, "report");
    let exported = q(&s, "finance.export", json!({"format":"json"}));
    let target = service();
    let mut input = json!({"format":"json","content":exported["content"]});
    let preview = q(&target, "finance.import.preview", input.clone());
    assert_eq!(preview["canCommit"], true, "{preview}");
    input["previewToken"] = preview["previewToken"].clone();
    w(&target, "finance.import.commit", input, "import");
    assert_eq!(
        q(&target, "finance.accounts.list", json!({}))["items"][0]["name"],
        "Renamed primary"
    );
    let p = q(
        &target,
        "finance.portfolio.get",
        json!({"asOf":"2026-01-31"}),
    );
    assert_eq!(p["positions"][0]["quantity"], "0.00000001");
    assert_eq!(
        q(&target, "finance.reports.get", json!({"id":saved["id"]}))["report"],
        saved["report"]
    );
}

#[test]
fn csv_locale_dates_and_mapped_blank_defaults_are_explicit() {
    let s = service();
    let input = json!({"format":"csv","source":"locale-bank","locale":"vi-VN","content":"Date;Kind;Amount;ID\n30/01/2026;;1.234.567;a\n","delimiter":";","mapping":{"date":"Date","kind":"Kind","amount":"Amount","externalId":"ID"},"defaults":{"kind":"expense","accountId":"account-default","categoryId":"category-fees"}});
    let p = q(&s, "finance.import.preview", input.clone());
    assert_eq!(p["canCommit"], true, "{p}");
    let mut commit = input;
    commit["previewToken"] = p["previewToken"].clone();
    w(&s, "finance.import.commit", commit, "vn-date");
    let rows = q(&s, "finance.cashflow.list", json!({}));
    assert_eq!(rows["items"][0]["date"], "2026-01-30");
    assert_eq!(rows["items"][0]["amount"], "1234567");
    assert_eq!(rows["items"][0]["splits"][0]["categoryId"], "category-fees");
}
