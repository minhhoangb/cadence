use super::*;
use finance_input::Command;
fn local(s: &FinanceService, m: &str, p: Value) -> Value {
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":m,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).unwrap()["result"].clone()
}
fn remote(
    s: &FinanceService,
    method: &str,
    payload: Value,
    source: Option<&Command>,
) -> (Command, Value) {
    let (mut c, _, epoch) = command(s);
    c.method = method.into();
    c.payload = payload;
    if let Some(old) = source {
        c.source_item_id = old.source_item_id.clone();
        c.depends_on = Some(old.command_id.clone());
    }
    c.payload_digest = c.financial_digest();
    let permit = json!({"commandId":c.command_id,"payloadDigest":c.payload_digest,"permitId":storage::new_epoch().unwrap()});
    telegram_sync::prepare(s, &c, &permit, &epoch).unwrap();
    let receipt = telegram_sync::apply(s, &c).unwrap();
    (c, receipt)
}
#[test]
fn typed_transfer_trade_debt_and_undo_use_native_domains() {
    let s = service();
    let other = local(
        &s,
        "finance.accounts.create",
        json!({"name":"Bank","kind":"bank"}),
    )["id"]
        .clone();
    let parsed =
        finance_input::parse("/transfer 1tr from=cash to=bank fee=1k", 1796057940, &[]).remove(0);
    let mut payload = parsed.extra["payload"].clone();
    payload["accountId"] = json!("account-default");
    payload["toAccountId"] = other;
    let (_, receipt) = remote(&s, &parsed.method, payload, None);
    assert_eq!(receipt["status"], "applied", "{receipt}");
    let asset = local(
        &s,
        "finance.assets.create",
        json!({"name":"FPT","kind":"stocks","unit":"share"}),
    )["id"]
        .clone();
    let parsed = finance_input::parse("mua 10 cổ phiếu FPT giá 125000", 1796057940, &[]).remove(0);
    let mut payload = parsed.extra["payload"].clone();
    payload["assetId"] = asset;
    let (trade, receipt) = remote(&s, &parsed.method, payload, None);
    assert_eq!(receipt["status"], "applied", "{receipt}");
    let (_, undo) = remote(
        &s,
        "finance.sources.undo",
        json!({"targetCommandId":trade.command_id}),
        Some(&trade),
    );
    assert_eq!(undo["status"], "applied", "{undo}");
    assert_ne!(undo["entityId"], receipt["entityId"]);
    let debt=local(&s,"finance.debts.create",json!({"name":"Loan","kind":"loan","creditor":"Bank","mode":"opening","principal":"1000000","date":"2026-01-01","terms":{"annualRate":"0","months":12,"method":"pmt","firstDueDate":"2026-02-01"}}))["id"].clone();
    let parsed =
        finance_input::parse("/paydebt loan principal=100k interest=1k", 1796057940, &[]).remove(0);
    let mut payload = parsed.extra["payload"].clone();
    payload["debtId"] = debt;
    let (payment, receipt) = remote(&s, &parsed.method, payload, None);
    assert_eq!(receipt["status"], "applied", "{receipt}");
    let (_, undo) = remote(
        &s,
        "finance.sources.undo",
        json!({"targetCommandId":payment.command_id}),
        Some(&payment),
    );
    assert_eq!(undo["status"], "applied", "{undo}");
    assert_ne!(undo["entityId"], receipt["entityId"]);
}
#[test]
fn actual_transaction_review_links_split_without_second_expense() {
    let s = service();
    let expense = local(
        &s,
        "finance.cashflow.create",
        json!({"kind":"expense","accountId":"account-default","amount":"15000","date":"2026-11-30","categoryId":"category-unknown","note":"Tea"}),
    );
    let id = expense["id"].as_str().unwrap();
    let split: String = s
        .database
        .lock()
        .unwrap()
        .connection
        .query_row(
            "SELECT id FROM expense_lines WHERE event_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    let (_, r) = remote(
        &s,
        "finance.sources.reviewTransaction",
        json!({"eventId":id,"splitLineId":split,"valueGroup":"essentials","satisfaction":"yes","alignment":"neutral","afterFi":"no"}),
        None,
    );
    assert_eq!(r["status"], "applied", "{r}");
    let db = s.database.lock().unwrap();
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM real_income_reviews", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
fn service() -> FinanceService {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    s.database
        .lock()
        .unwrap()
        .connection
        .execute(
            "UPDATE relay_state SET paused=0,reconcile_required=0 WHERE id=1",
            [],
        )
        .unwrap();
    s
}
fn command(s: &FinanceService) -> (Command, Value, String) {
    let a = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    let mut c = Command {
        schema_version: 1,
        command_id: storage::new_epoch().unwrap(),
        workspace_id: "personal".into(),
        origin_binding_generation: 1,
        authorized_sequence: 1,
        method: "finance.cashflow.create".into(),
        payload: json!({"kind":"expense","accountId":"account-default","amount":"40000","date":"2026-11-30","categoryId":"category-unknown","source":"Telegram"}),
        payload_digest: String::new(),
        business_date: "2026-11-30".into(),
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
    c.payload_digest = c.financial_digest();
    let p = json!({"commandId":c.command_id,"payloadDigest":c.payload_digest,"permitId":"permit-fixture"});
    (c, p, a["databaseEpoch"].as_str().unwrap().into())
}
#[test]
fn crash_before_receipt_commit_rolls_back_and_retry_concurrent_is_one_event() {
    let s = Arc::new(service());
    let (c, p, e) = command(&s);
    telegram_sync::prepare(&s, &c, &p, &e).unwrap();
    s.database.lock().unwrap().connection.execute_batch("CREATE TRIGGER fail_receipt BEFORE INSERT ON request_results BEGIN SELECT RAISE(ABORT,'fixture fault'); END;").unwrap();
    assert!(telegram_sync::apply(&s, &c).is_err());
    {
        let db = s.database.lock().unwrap();
        assert_eq!(
            db.connection
                .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.connection
                .query_row("SELECT count(*) FROM sync_outbox", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        db.connection
            .execute_batch("DROP TRIGGER fail_receipt;")
            .unwrap();
    }
    let mut threads = vec![];
    for _ in 0..4 {
        let s = s.clone();
        let c = c.clone();
        threads.push(std::thread::spawn(move || {
            telegram_sync::apply(&s, &c).unwrap()
        }));
    }
    let receipts = threads
        .into_iter()
        .map(|t| t.join().unwrap())
        .collect::<Vec<_>>();
    assert!(receipts.iter().all(|r| *r == receipts[0]));
    let db = s.database.lock().unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT sum(amount) FROM postings WHERE cash_account_id='account-default'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        -40000
    );
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM remote_source_links", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM sync_outbox", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn old_epoch_permit_never_replays_after_restore() {
    let s = service();
    let (c, p, e) = command(&s);
    telegram_sync::prepare(&s, &c, &p, &e).unwrap();
    s.database
        .lock()
        .unwrap()
        .connection
        .execute(
            "UPDATE finance_meta SET database_epoch=?1 WHERE id=1",
            [storage::new_epoch().unwrap()],
        )
        .unwrap();
    assert_eq!(
        telegram_sync::apply(&s, &c).unwrap_err().code,
        "reconcile_required"
    );
}
#[test]
fn archived_category_becomes_needs_review_and_independent_command_continues() {
    let s = service();
    let (mut c, _p, e) = command(&s);
    c.payload["categoryId"] = json!("missing-category");
    c.payload_digest = c.financial_digest();
    let permit =
        json!({"commandId":c.command_id,"payloadDigest":c.payload_digest,"permitId":"bad-fixture"});
    telegram_sync::prepare(&s, &c, &permit, &e).unwrap();
    assert_eq!(
        telegram_sync::apply(&s, &c).unwrap()["status"],
        "needs_review"
    );
    let (c, p, e) = command(&s);
    telegram_sync::prepare(&s, &c, &p, &e).unwrap();
    assert_eq!(telegram_sync::apply(&s, &c).unwrap()["status"], "applied");
}
#[test]
fn n2_n6_n8_native_relay_roundtrip_lost_receipt_and_item_amendment() {
    let s = service();
    let mut r = cadence_telegram::Relay::open(":memory:", "qa-recovery-epoch").unwrap();
    r.configure_secrets("qa-bootstrap-credential", "qa-webhook-credential", i64::MAX);
    let key = r
        .call(
            "enroll",
            "qa-bootstrap-credential",
            json!({"deviceId":"pc"}),
            100,
        )
        .unwrap()["credential"]
        .as_str()
        .unwrap()
        .to_owned();
    let challenge = r.call("pairings", &key, json!({}), 100).unwrap()["challenge"]
        .as_str()
        .unwrap()
        .to_owned();
    let send = |r: &mut cadence_telegram::Relay, id: i64, text: &str| {
        r.call("webhook","qa-webhook-credential",json!({"update_id":id,"message":{"message_id":id,"date":1796057940,"chat":{"id":7,"type":"private"},"from":{"id":7},"text":text}}),100)
    };
    send(&mut r, 1, &format!("/start {challenge}")).unwrap();
    r.call("approve", &key, json!({"userId":7,"chatId":7}), 100)
        .unwrap();
    send(&mut r, 2, "mới ăn bún bò 40k mua bánh mì 15k").unwrap();
    send(&mut r, 2, "mới ăn bún bò 40k mua bánh mì 15k").unwrap();
    let items = r.call("items", &key, json!({}), 100).unwrap();
    let second = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["item"]["amount"] == "15000")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let apply_batch = |r: &mut cadence_telegram::Relay| {
        let batch = r.call("claim", &key, json!({}), 1796662800).unwrap();
        for row in batch["commands"].as_array().unwrap() {
            let c: Command = serde_json::from_value(row["command"].clone()).unwrap();
            let p = r
                .call("begin-apply", &key, row.clone(), 1796662801)
                .unwrap();
            let epoch = s
                .query(QueryRequest {
                    method: "finance.status".into(),
                    params: json!({}),
                })
                .unwrap()["databaseEpoch"]
                .as_str()
                .unwrap()
                .to_owned();
            telegram_sync::prepare(&s, &c, &p, &epoch).unwrap();
            let receipt = telegram_sync::apply(&s, &c).unwrap();
            assert_eq!(receipt["status"], "applied");
            assert_eq!(telegram_sync::apply(&s, &c).unwrap(), receipt);
            r.call("receipts", &key, receipt, 1796662802).unwrap();
        }
    };
    apply_batch(&mut r);
    {
        let db = s.database.lock().unwrap();
        assert_eq!(
            db.connection
                .query_row(
                    "SELECT sum(amount) FROM postings WHERE cash_account_id='account-default'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            -55000
        );
    }
    assert_eq!(
        r.call("summary.get", &key, json!({}), 100).unwrap()["appliedButNotInSnapshot"],
        2
    );
    r.call("amend", &key, json!({"itemId":second,"amount":"20k"}), 100)
        .unwrap();
    apply_batch(&mut r);
    let db = s.database.lock().unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT sum(amount) FROM postings WHERE cash_account_id='account-default'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        -60000
    );
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM remote_command_receipts", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        3
    );
}
