use super::*;
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn call(s: &FinanceService, m: &str, p: Value) -> Value {
    super::agent_api::execute(s, m, p).unwrap()
}
fn guarded(s: &FinanceService, mut p: Value, id: &str) -> Value {
    let state = call(s, "finance.status", json!({}));
    p["expectedDatabaseEpoch"] = state["databaseEpoch"].clone();
    p["ifRevision"] = state["financeRevision"].clone();
    p["requestId"] = json!(id);
    p
}
fn write(s: &FinanceService, m: &str, p: Value) -> Value {
    call(s, m, guarded(s, p, &storage::new_epoch().unwrap()))
}
#[test]
fn agent_exact_crud_unicode_pagination_and_receipts() {
    let s = service();
    let p = guarded(
        &s,
        json!({"kind":"income","accountId":"account-default","amount":"9007199254740993","date":"2026-01-01","source":"Lương tiếng Việt","note":"Dòng một\nDòng hai"}),
        "qa-large",
    );
    let saved = call(&s, "finance.cashflow.create", p.clone());
    let id = saved["result"]["id"].clone();
    assert_eq!(call(&s, "finance.cashflow.create", p.clone()), saved);
    let mut different = p.clone();
    different["amount"] = json!("1");
    assert_eq!(
        super::agent_api::execute(&s, "finance.cashflow.create", different)
            .unwrap_err()
            .code,
        "duplicate_request"
    );
    let receipt = call(
        &s,
        "finance.requests.get",
        json!({"requestId":"qa-large","expectedDatabaseEpoch":saved["databaseEpoch"]}),
    );
    assert_eq!(receipt["result"]["response"], saved);
    assert_eq!(
        call(&s, "finance.accounts.get", json!({"id":"account-default"}))["result"]["balance"],
        "9007199254740993"
    );
    assert_eq!(
        call(&s, "finance.cashflow.get", json!({"id":id}))["result"]["note"],
        "Dòng một\nDòng hai"
    );
    let corrected = write(
        &s,
        "finance.cashflow.update",
        json!({"id":id,"reason":"Sửa fixture","entry":{"kind":"income","accountId":"account-default","amount":"9007199254740992","date":"2026-01-01","source":"Lương tiếng Việt"}}),
    );
    write(
        &s,
        "finance.cashflow.void",
        json!({"id":corrected["result"]["id"],"reason":"QA void"}),
    );
    for i in 0..3 {
        write(
            &s,
            "finance.cashflow.create",
            json!({"kind":"expense","accountId":"account-default","amount":"1","date":"2025-01-01","payee":format!("Cà phê {i}")}),
        );
    }
    let list = call(
        &s,
        "finance.cashflow.list",
        json!({"keyword":"CÀ PHÊ","limit":2,"fields":["id","amount"]}),
    );
    assert_eq!(list["result"]["total"], 3);
    assert_eq!(list["result"]["nextOffset"], 2);
    assert_eq!(list["result"]["items"][0].as_object().unwrap().len(), 2);
    let end = call(
        &s,
        "finance.cashflow.list",
        json!({"keyword":"CÀ PHÊ","offset":2,"limit":2,"fields":["amount"]}),
    );
    assert_eq!(end["result"]["items"].as_array().unwrap().len(), 1);
    assert!(end["result"]["nextOffset"].is_null());
    assert_eq!(
        call(&s, "finance.cashflow.list", json!({"to":"2024-12-31"}))["result"]["total"],
        0
    );
}
#[test]
fn agent_allowlist_schema_and_empty_projection_fail_closed() {
    let s = service();
    for m in [
        "finance.export",
        "finance.import.commit",
        "finance.backup.restore",
        "finance.settings.update",
        "finance.market.configure",
        "finance.telegram.status",
        "finance_connect",
        "finance.native.invoke",
    ] {
        assert_eq!(
            super::agent_api::execute(&s, m, json!({}))
                .unwrap_err()
                .code,
            "method_not_found",
            "{m}"
        );
    }
    for (m, p) in [
        (
            "finance.accounts.list",
            json!({"fields":["token"],"offset":10000}),
        ),
        ("finance.trades.list", json!({"fields":["token"]})),
        ("finance.reports.list", json!({"fields":["token"]})),
        ("finance.status", json!({"sql":"do-not-echo"})),
        ("finance.cashflow.list", json!({"limit":0})),
        ("finance.cashflow.list", json!({"offset":-1})),
    ] {
        let e = super::agent_api::execute(&s, m, p).unwrap_err();
        assert_eq!(e.code, "invalid_params");
        assert!(!e.message.contains("do-not-echo"));
    }
    let p = guarded(
        &s,
        json!({"kind":"expense","accountId":"account-default","amount":"1","date":"2026-01-01","splits":[{"categoryId":"category-unknown","amount":"1","token":"do-not-echo"}]}),
        "bad-nested",
    );
    assert_eq!(
        super::agent_api::execute(&s, "finance.cashflow.create", p)
            .unwrap_err()
            .code,
        "invalid_params"
    );
    let p = guarded(
        &s,
        json!({"kind":"expense","accountId":"account-default","amount":9007199254740993_i64,"date":"2026-01-01"}),
        "bad-number",
    );
    assert_eq!(
        super::agent_api::execute(&s, "finance.cashflow.create", p)
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(call(&s, "finance.status", json!({}))["financeRevision"], 0);
}
#[test]
fn agent_filters_count_before_page_and_get_archived_entities() {
    let s = service();
    let a =
        write(&s, "finance.accounts.create", json!({"name":"Ví dự phòng"}))["result"]["id"].clone();
    write(&s, "finance.accounts.create", json!({"name":"Ngân hàng"}));
    let l = call(
        &s,
        "finance.accounts.list",
        json!({"query":"VÍ DỰ","limit":1,"fields":["id","name"]}),
    );
    assert_eq!(l["result"]["total"], 1);
    assert_eq!(l["result"]["items"][0]["id"], a);
    write(
        &s,
        "finance.accounts.archive",
        json!({"id":a,"archived":true}),
    );
    assert_eq!(
        call(&s, "finance.accounts.get", json!({"id":a}))["result"]["archived"],
        true
    );
    for n in ["BTC", "ETH", "BTC reserve"] {
        write(
            &s,
            "finance.assets.create",
            json!({"name":n,"kind":"crypto","unit":"coin"}),
        );
    }
    let l = call(
        &s,
        "finance.assets.list",
        json!({"query":"btc","kind":"crypto","limit":1,"offset":1,"fields":["name"]}),
    );
    assert_eq!(l["result"]["total"], 2);
    assert!(l["result"]["nextOffset"].is_null());
}
#[test]
fn agent_all_business_families_reuse_native_preview_and_exact_decimals() {
    let s = service();
    let asset = write(
        &s,
        "finance.assets.create",
        json!({"name":"Tiny coin","kind":"crypto","unit":"coin"}),
    )["result"]["id"]
        .clone();
    let t = write(
        &s,
        "finance.trades.create",
        json!({"assetId":asset,"kind":"opening","date":"2026-01-01","quantity":"0.00000001","price":"100000000","currency":"USD","fx":"25000"}),
    );
    let detail = call(&s, "finance.trades.get", json!({"id":t["result"]["id"]}));
    assert_eq!(detail["result"]["kind"], "opening");
    assert_eq!(detail["result"]["entry"]["assetId"], asset);
    assert_eq!(detail["result"]["entry"]["quantity"], "0.00000001");
    assert_eq!(detail["result"]["entry"]["amount"], "0");
    let p = json!({"id":t["result"]["id"],"reason":"QA reversal"});
    let prev = call(
        &s,
        "finance.trades.preview",
        json!({"method":"finance.trades.void","params":p}),
    );
    let mut p = p;
    p["previewToken"] = prev["result"]["previewToken"].clone();
    write(&s, "finance.trades.void", p);
    write(
        &s,
        "finance.budget.assign",
        json!({"month":"2026-01","categoryId":"category-unknown","amount":"0"}),
    );
    assert!(
        call(
            &s,
            "finance.budget.categoryHistory",
            json!({"categoryId":"category-unknown","fields":["amount"]})
        )["result"]["total"]
            .as_i64()
            .unwrap()
            > 0
    );
    write(
        &s,
        "finance.goals.save",
        json!({"monthlySpending":"1000","baselineDate":"2026-01-01","targetYear":2040}),
    );
    assert_eq!(
        call(&s, "finance.goals.history", json!({"fields":["version"]}))["result"]["items"][0]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    write(
        &s,
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":"2026-01","salary":"40000000","hoursPerWeek":"40"}),
    );
    assert!(
        call(&s, "finance.realIncome.get", json!({"month":"2026-01"}))["result"]["wage"]
            ["realHourlyWage"]
            .is_string()
    );
    let debt=write(&s,"finance.debts.create",json!({"name":"QA loan","kind":"loan","mode":"opening","principal":"1000","date":"2026-01-01","terms":{"annualRate":"0","months":2,"method":"pmt","firstDueDate":"2026-02-01"}}))["result"]["id"].clone();
    assert_eq!(
        call(&s, "finance.debts.get", json!({"id":debt}))["result"]["outstanding"],
        "1000"
    );
    let r = call(
        &s,
        "finance.reports.get",
        json!({"period":"monthly","from":"2026-01-01","to":"2026-01-31","asOf":"2026-01-31"}),
    );
    write(
        &s,
        "finance.reports.generate",
        json!({"period":"monthly","from":"2026-01-01","to":"2026-01-31","asOf":"2026-01-31","snapshotKey":r["snapshotKey"]}),
    );
    assert_eq!(
        call(
            &s,
            "finance.reports.list",
            json!({"period":"monthly","from":"2026-01-01","to":"2026-01-31","fields":["id"]})
        )["result"]["total"],
        1
    );
    assert_eq!(
        call(
            &s,
            "finance.reports.list",
            json!({"from":"2025-01-01","to":"2025-01-31"})
        )["result"]["total"],
        0
    );
}

#[test]
fn agent_receipt_failure_rolls_back_and_lost_reply_retry_commits_once() {
    let s = service();
    let p = guarded(
        &s,
        json!({"kind":"expense","accountId":"account-default","amount":"17","date":"2026-01-01"}),
        "lost-reply",
    );
    s.database.lock().unwrap().connection.execute_batch("CREATE TRIGGER qa_fail_receipt BEFORE INSERT ON request_results BEGIN SELECT RAISE(ABORT,'QA receipt fault'); END").unwrap();
    assert_eq!(
        super::agent_api::execute(&s, "finance.cashflow.create", p.clone())
            .unwrap_err()
            .code,
        "storage_error"
    );
    assert_eq!(call(&s, "finance.status", json!({}))["financeRevision"], 0);
    assert_eq!(
        call(&s, "finance.cashflow.list", json!({"history":true}))["result"]["total"],
        0
    );
    assert_eq!(
        call(
            &s,
            "finance.requests.get",
            json!({"requestId":"lost-reply","expectedDatabaseEpoch":p["expectedDatabaseEpoch"]})
        )["result"]["found"],
        false
    );
    s.database
        .lock()
        .unwrap()
        .connection
        .execute_batch("DROP TRIGGER qa_fail_receipt")
        .unwrap();
    let discarded = call(&s, "finance.cashflow.create", p.clone());
    let receipt = call(
        &s,
        "finance.requests.get",
        json!({"requestId":"lost-reply","expectedDatabaseEpoch":p["expectedDatabaseEpoch"]}),
    );
    assert_eq!(receipt["result"]["response"], discarded);
    let s = Arc::new(s);
    let threads = (0..4)
        .map(|_| {
            let s = s.clone();
            let p = p.clone();
            std::thread::spawn(move || call(&s, "finance.cashflow.create", p))
        })
        .collect::<Vec<_>>();
    for t in threads {
        assert_eq!(t.join().unwrap(), discarded);
    }
    assert_eq!(
        call(&s, "finance.cashflow.list", json!({"history":true}))["result"]["total"],
        1
    );
}

#[test]
fn large_report_receipts_have_bounded_native_confirmation_and_honest_projection_fields() {
    let s = service();
    let state = call(&s, "finance.status", json!({}));
    let request:MutationRequest=params(json!({"method":"finance.reports.generate","params":{},"expectedDatabaseEpoch":state["databaseEpoch"],"ifRevision":0,"requestId":"qa-large-report"})).unwrap();
    // A committed large report receipt, without constructing a costly unrelated ledger.
    let committed=s.database.lock().unwrap().mutate(&request,|_|Ok(json!({"id":"qa-report","version":1,"report":{"sourceEvents":"x".repeat(8*1024*1024)}}))).unwrap();
    assert!(committed.to_string().len() > 8 * 1024 * 1024);
    let bounded = call(
        &s,
        "finance.requests.get",
        json!({"requestId":"qa-large-report","expectedDatabaseEpoch":state["databaseEpoch"],"summary":true}),
    );
    assert_eq!(bounded["result"]["found"], true);
    assert_eq!(bounded["result"]["summary"], true);
    assert_eq!(bounded["result"]["response"]["result"]["id"], "qa-report");
    assert_eq!(
        bounded["result"]["response"]["financeRevision"],
        committed["financeRevision"]
    );
    assert!(bounded.to_string().len() < 2048);
    let full = call(
        &s,
        "finance.requests.get",
        json!({"requestId":"qa-large-report","expectedDatabaseEpoch":state["databaseEpoch"]}),
    );
    assert_eq!(full["result"]["response"], committed);
    assert_eq!(
        super::agent_api::execute(&s, "finance.portfolio.snapshots", json!({"fields":["id"]}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    let d=write(&s,"finance.debts.create",json!({"name":"QA","kind":"loan","mode":"opening","principal":"1","date":"2026-01-01","terms":{"annualRate":"0","months":1,"method":"pmt","firstDueDate":"2026-02-01"}}))["result"]["id"].clone();
    call(
        &s,
        "finance.debts.payments",
        json!({"id":d,"fields":["kind"]}),
    );
}

#[test]
fn agent_restore_rejects_old_guard_and_receipt_even_when_revision_matches() {
    let dir = std::env::temp_dir().join(format!(
        "cadence-f9-epoch-{}",
        storage::new_epoch().unwrap()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    {
        let s = FinanceService::open(&dir.join("finance.sqlite3")).unwrap();
        let original = guarded(
            &s,
            json!({"kind":"expense","accountId":"account-default","amount":"11","date":"2026-01-01"}),
            "old-action",
        );
        let committed = call(&s, "finance.cashflow.create", original.clone());
        let native = |m: &str, p: Value| {
            let g = guarded(&s, p, "qa-native-only");
            let mut obj = g.as_object().unwrap().clone();
            let e = obj.remove("expectedDatabaseEpoch").unwrap();
            let r = obj.remove("ifRevision").unwrap();
            obj.remove("requestId");
            s.mutate(params(json!({"method":m,"params":obj,"expectedDatabaseEpoch":e,"ifRevision":r,"requestId":storage::new_epoch().unwrap()})).unwrap()).unwrap_or_else(|err|panic!("Native fixture {m}: {err:?}"))
        };
        let backup = native("finance.backup.create", json!({}));
        let bytes = s
            .query(QueryRequest {
                method: "finance.backup.read".into(),
                params: json!({"backupId":backup["result"]["backupId"]}),
            })
            .unwrap();
        let preview = s
            .query(QueryRequest {
                method: "finance.backup.preview".into(),
                params: json!({"dataHex":bytes["result"]["dataHex"]}),
            })
            .unwrap();
        let restored = native(
            "finance.backup.restore",
            json!({"dataHex":bytes["result"]["dataHex"],"previewToken":preview["result"]["previewToken"]}),
        );
        assert_ne!(restored["databaseEpoch"], committed["databaseEpoch"]);
        // Equal revisions must still be fenced by the replaced database identity.
        s.database
            .lock()
            .unwrap()
            .connection
            .execute(
                "UPDATE finance_meta SET finance_revision=?1",
                [original["ifRevision"].as_i64().unwrap()],
            )
            .unwrap();
        assert_eq!(
            super::agent_api::execute(&s, "finance.cashflow.create", original.clone())
                .unwrap_err()
                .code,
            "stale_database_epoch"
        );
        assert_eq!(super::agent_api::execute(&s,"finance.requests.get",json!({"requestId":"old-action","expectedDatabaseEpoch":original["expectedDatabaseEpoch"]})).unwrap_err().code,"stale_database_epoch");
        assert_eq!(
            call(
                &s,
                "finance.requests.get",
                json!({"requestId":"old-action","expectedDatabaseEpoch":restored["databaseEpoch"]})
            )["result"]["found"],
            false
        );
        assert_eq!(
            call(&s, "finance.cashflow.list", json!({}))["result"]["total"],
            1
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ui_cli_remote_worker_share_one_serialized_ledger_and_market_revision() {
    for _ in 0..8 {
        let s = Arc::new(service());
        let a = write(
            &s,
            "finance.assets.create",
            json!({"name":"QA value","kind":"stocks","unit":"share"}),
        )["result"]["id"]
            .clone();
        s.database
            .lock()
            .unwrap()
            .connection
            .execute(
                "UPDATE relay_state SET paused=0,reconcile_required=0 WHERE id=1",
                [],
            )
            .unwrap();
        let mut command = finance_input::Command {
            schema_version: 1,
            command_id: storage::new_epoch().unwrap(),
            workspace_id: "personal".into(),
            origin_binding_generation: 1,
            authorized_sequence: 1,
            method: "finance.cashflow.create".into(),
            payload: json!({"kind":"expense","accountId":"account-default","amount":"7","date":"2026-01-01"}),
            payload_digest: String::new(),
            business_date: "2026-01-01".into(),
            source_item_id: storage::new_epoch().unwrap(),
            catalog_version: 0,
            depends_on: None,
            source: finance_input::SourceRef {
                message_batch_id: storage::new_epoch().unwrap(),
                telegram_update_id: 1,
                telegram_message_id: 1,
                chat_id: 7,
                original_sent_at: 1796057940,
                item_version: 1,
                authorization_source: "user_auto_entry_policy".into(),
                policy_version: 1,
            },
        };
        command.payload_digest = command.financial_digest();
        let initial = call(&s, "finance.status", json!({}));
        telegram_sync::prepare(&s,&command,&json!({"commandId":command.command_id,"payloadDigest":command.payload_digest,"permitId":"qa-permit"}),initial["databaseEpoch"].as_str().unwrap()).unwrap();
        let payload = json!({"kind":"expense","accountId":"account-default","amount":"3","date":"2026-01-01"});
        let cli = guarded(&s, payload.clone(), "cli-race");
        let ui:MutationRequest=params(json!({"method":"finance.cashflow.create","params":payload,"expectedDatabaseEpoch":initial["databaseEpoch"],"ifRevision":initial["financeRevision"],"requestId":"ui-race"})).unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let st = s.clone();
        let b = barrier.clone();
        let cli_thread = std::thread::spawn(move || {
            b.wait();
            super::agent_api::execute(&st, "finance.cashflow.create", cli)
        });
        let st = s.clone();
        let b = barrier.clone();
        let ui_thread = std::thread::spawn(move || {
            b.wait();
            st.mutate(ui)
        });
        let st = s.clone();
        let b = barrier.clone();
        let worker = std::thread::spawn(move || {
            b.wait();
            telegram_sync::apply(&st, &command)
        });
        let cli = cli_thread.join().unwrap();
        let ui = ui_thread.join().unwrap();
        let remote = worker.join().unwrap().unwrap();
        assert_eq!(remote["status"], "applied");
        let count = u64::from(cli.is_ok()) + u64::from(ui.is_ok());
        assert!(count <= 1);
        for r in [cli, ui] {
            if let Err(e) = r {
                assert_eq!(e.code, "stale_revision");
            }
        }
        let current = call(&s, "finance.status", json!({}));
        assert_eq!(
            current["financeRevision"].as_u64().unwrap(),
            initial["financeRevision"].as_u64().unwrap() + 1 + count
        );
        let expected = -((7 + count * 3) as i64);
        assert_eq!(
            call(&s, "finance.accounts.get", json!({"id":"account-default"}))["result"]["balance"],
            expected.to_string()
        );
        let pending = guarded(
            &s,
            json!({"kind":"expense","accountId":"account-default","amount":"1","date":"2026-01-01"}),
            "cash-after-quote",
        );
        write(
            &s,
            "finance.assets.value",
            json!({"assetId":a,"date":"2026-01-01","price":"1","source":"QA manual"}),
        );
        let priced = call(&s, "finance.status", json!({}));
        assert_eq!(priced["financeRevision"], current["financeRevision"]);
        assert_eq!(priced["marketRevision"], 1);
        call(&s, "finance.cashflow.create", pending);
        let db = s.database.lock().unwrap();
        for table in [
            "remote_source_links",
            "remote_command_receipts",
            "sync_outbox",
        ] {
            assert_eq!(
                db.connection
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
    }
}
