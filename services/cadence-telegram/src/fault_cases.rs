use super::*;
#[test]
fn rule_mirror_recovery_is_paused_writer_cas_and_preserves_provenance() {
    let mut r = relay();
    let key = paired(&mut r);
    r.call("rules.put",&key,json!({"pattern":"tea","product":"Tea","categoryId":"category-unknown","enabled":true,"sourceAnswerId":"answer-original","ifRuleRevision":0}),100).unwrap();
    let mirror = r.call("rules.get", &key, json!({}), 101).unwrap();
    assert!(r
        .call(
            "rules.reconcile",
            &key,
            json!({"ifRuleRevision":1,"mirror":mirror}),
            102
        )
        .is_err());
    r.call("pause", &key, json!({}), 103).unwrap();
    assert!(r
        .call(
            "rules.reconcile",
            &key,
            json!({"ifRuleRevision":0,"mirror":mirror}),
            104
        )
        .is_err());
    let restored = r
        .call(
            "rules.reconcile",
            &key,
            json!({"ifRuleRevision":1,"mirror":mirror}),
            105,
        )
        .unwrap();
    assert_eq!(restored["ruleRevision"], 2);
    assert_eq!(restored["rules"][0]["sourceAnswerId"], "answer-original");
    assert_eq!(restored["rules"][0]["id"], mirror["rules"][0]["id"]);
    assert_eq!(
        r.connection
            .query_row("SELECT count(*) FROM rule_reconciliations", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn paused_unknown_permit_requires_current_writer_and_explicit_recovery() {
    let mut r = relay();
    let key = paired(&mut r);
    let other = r
        .call("enroll", "bootstrap-qa", json!({"deviceId":"other"}), 100)
        .unwrap()["credential"]
        .as_str()
        .unwrap()
        .to_owned();
    text(&mut r, 2, "cf 15k");
    let mut row = r.call("claim", &key, json!({}), 100).unwrap()["commands"][0].clone();
    row["databaseEpoch"] = json!("epoch-a");
    let p = r.call("begin-apply", &key, row, 101).unwrap();
    r.call("pause", &key, json!({}), 102).unwrap();
    let pending = r.call("recover", &key, json!({}), 103).unwrap();
    assert_eq!(pending["commands"][0]["permit"]["databaseEpoch"], "epoch-a");
    assert!(r.call("recover", &other, json!({}), 103).is_err());
    let body = json!({"databaseEpoch":"epoch-b","commands":[{"commandId":p["commandId"],"payloadDigest":p["payloadDigest"]}]});
    assert!(r
        .call("reconcile-recover", &other, body.clone(), 103)
        .is_err());
    assert!(r
        .call("reconcile-recover", &key, body.clone(), 103)
        .is_err());
    let mut body = body;
    body["acknowledgeOldWriterStopped"] = json!(true);
    let next =
        r.call("reconcile-recover", &key, body, 104).unwrap()["commands"][0]["permit"].clone();
    assert_ne!(p["permitId"], next["permitId"]);
    let receipt = json!({"commandId":next["commandId"],"permitId":next["permitId"],"payloadDigest":next["payloadDigest"],"databaseEpoch":"epoch-b","status":"not_committed","quiesced":true});
    assert!(r.call("receipts", &other, receipt.clone(), 105).is_err());
    r.call("receipts", &key, receipt, 105).unwrap();
    assert_eq!(
        r.call("status", &key, json!({}), 106).unwrap()["applying"],
        0
    );
    r.call("reconcile-finish",&key,json!({"databaseEpoch":"epoch-b","coverage":{"checkpointSequence":0,"excludedRanges":[],"inclusionIds":[]}}),107).unwrap();
    assert_eq!(
        r.call("claim", &key, json!({}), 108).unwrap()["commands"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn repeated_restore_history_and_duplicate_missing_ids_mint_one_permit() {
    let mut r = relay();
    let key = paired(&mut r);
    text(&mut r, 2, "cf 15k");
    let row = r.call("claim", &key, json!({}), 100).unwrap()["commands"][0].clone();
    let mut p = r.call("begin-apply", &key, row, 101).unwrap();
    for (n, epoch) in ["epoch-a", "epoch-b", "epoch-c"].iter().enumerate() {
        r.call("receipts",&key,json!({"commandId":p["commandId"],"permitId":p["permitId"],"payloadDigest":p["payloadDigest"],"databaseEpoch":epoch,"status":"applied","entityId":"qa-event"}),102+n as i64).unwrap();
        r.call("pause", &key, json!({}), 110).unwrap();
        let entry = json!({"commandId":p["commandId"],"payloadDigest":p["payloadDigest"]});
        let next = r
            .call(
                "reconcile-recover",
                &key,
                json!({"databaseEpoch":format!("next-{n}"),"commands":[entry.clone(),entry]}),
                111,
            )
            .unwrap();
        assert_eq!(next["commands"].as_array().unwrap().len(), 1);
        p = next["commands"][0]["permit"].clone();
    }
    assert_eq!(
        r.connection
            .query_row("SELECT count(*) FROM receipts", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
}
#[test]
fn paused_privacy_clear_and_requested_month_never_reuse_other_period() {
    let mut r = relay();
    let key = paired(&mut r);
    r.call("summary",&key,json!({"snapshotKey":{"databaseEpoch":"epoch-a"},"coverage":{"checkpointSequence":0,"excludedRanges":[],"inclusionIds":[]},"periodMonth":"2026-12","aggregates":{"month":{"expense":"432123"}},"shareSummary":true}),100).unwrap();
    let tx = r.connection.unchecked_transaction().unwrap();
    let text = super::super::presentation::summary(&tx, "/month 2026-11").unwrap();
    assert!(text.contains("Chưa có snapshot"));
    assert!(!text.contains("432123"));
    tx.rollback().unwrap();
    r.call("pause", &key, json!({}), 101).unwrap();
    r.call("sharing", &key, json!({"enabled":false}), 102)
        .unwrap();
    assert!(r.call("summary.get", &key, json!({}), 103).unwrap()["snapshot"].is_null());
}
#[test]
fn review_actual_transaction_waits_durably_for_desktop_and_retries_once() {
    let mut r = relay();
    let key = paired(&mut r);
    text(
        &mut r,
        2,
        "/review tx-actual group=essentials satisfaction=yes alignment=neutral afterFi=no",
    );
    let rows = r.call("lookups", &key, json!({}), 100).unwrap();
    assert_eq!(rows["requests"].as_array().unwrap().len(), 1);
    let id = &rows["requests"][0]["requestId"];
    let result = json!({"requestId":id,"metadata":{"eventId":"tx-actual","eligible":true,"date":"2026-11-30","lines":[{"id":"split-actual","amount":"15000"}]},"snapshotKey":{"databaseEpoch":"epoch-a"}});
    let first = r.call("lookups.result", &key, result.clone(), 101).unwrap();
    assert!(first["commandId"].is_string());
    assert_eq!(first, r.call("lookups.result", &key, result, 102).unwrap());
    assert_eq!(
        r.connection
            .query_row("SELECT count(*) FROM commands", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(r.call("lookups", &key, json!({}), 103).unwrap()["requests"]
        .as_array()
        .unwrap()
        .is_empty());
}
use std::sync::{Arc, Barrier, Mutex};
fn update(id: i64, text: &str) -> Value {
    json!({"update_id":id,"message":{"message_id":id,"date":1796057940,"chat":{"id":7,"type":"private"},"from":{"id":7},"text":text}})
}
fn tmp() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "relay-fault-{}.sqlite3",
        &finance_input::opaque().unwrap()[..16]
    ))
}
#[test]
fn active_device_identity_cannot_be_replaced_and_generation_secret_is_not_exported() {
    let mut r = relay();
    let _ = paired(&mut r);
    assert!(r
        .call("enroll", "bootstrap-qa", json!({"deviceId":"pc"}), 100)
        .is_err());
    let file = tmp();
    r.backup(&file).unwrap();
    assert!(!std::fs::read(&file)
        .unwrap()
        .windows(b"recovery-qa".len())
        .any(|b| b == b"recovery-qa"));
    let _ = std::fs::remove_file(file);
}
#[test]
fn negated_item_category_reply_never_authorizes_execution() {
    let mut r = relay();
    let key = paired(&mut r);
    r.call(
        "catalog",
        &key,
        json!({"categories":[{"id":"drinks","name":"Drinks","archived":false}]}),
        100,
    )
    .unwrap();
    text(&mut r, 2, "không mua cf 15k");
    let id = r.call("items", &key, json!({}), 100).unwrap()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(r
        .call(
            "answer",
            &key,
            json!({"itemId":id,"categoryId":"drinks"}),
            101
        )
        .is_err());
    assert_eq!(
        r.connection
            .query_row("SELECT count(*) FROM commands", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn owner_sticker_bad_amount_and_unknown_undo_are_durable_needs_input() {
    let mut r = relay();
    let _ = paired(&mut r);
    let mut sticker = update(2, "");
    sticker["message"].as_object_mut().unwrap().remove("text");
    sticker["message"]["sticker"] = json!({"file_id":"qa-sticker"});
    assert_eq!(
        r.call("webhook", "webhook-qa", sticker, 100).unwrap()["durable"],
        true
    );
    assert_eq!(
        r.call("webhook", "webhook-qa", update(3, "/undo missing"), 100)
            .unwrap()["durable"],
        true
    );
    assert_eq!(
        r.connection
            .query_row("SELECT count(*) FROM commands", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn bad_secret_group_and_unapproved_sender_never_authorize() {
    let mut r = relay();
    let key = paired(&mut r);
    assert!(r
        .call("webhook", "wrong", update(2, "cf 15k"), 100)
        .is_err());
    let mut group = update(2, "cf 15k");
    group["message"]["chat"] = json!({"id":-1,"type":"group"});
    assert!(r.call("webhook", "webhook-qa", group, 100).is_err());
    let mut unknown = update(2, "cf 15k");
    unknown["message"]["from"]["id"] = json!(8);
    unknown["message"]["chat"]["id"] = json!(8);
    assert!(r.call("webhook", "webhook-qa", unknown, 100).is_err());
    assert_eq!(r.call("status", &key, json!({}), 100).unwrap()["queued"], 0);
}
#[test]
fn failed_durable_insert_cannot_ack_or_create_commands() {
    let mut r = relay();
    let _ = paired(&mut r);
    r.connection.execute_batch("CREATE TRIGGER disk_fault BEFORE INSERT ON telegram_updates BEGIN SELECT RAISE(ABORT,'fixture full disk'); END;").unwrap();
    assert!(r
        .call("webhook", "webhook-qa", update(2, "cf 15k"), 100)
        .is_err());
    assert_eq!(
        r.connection
            .query_row("SELECT count(*) FROM commands", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    r.connection
        .execute_batch("DROP TRIGGER disk_fault;")
        .unwrap();
    assert_eq!(
        r.call("webhook", "webhook-qa", update(2, "cf 15k"), 100)
            .unwrap()["durable"],
        true
    );
}
#[test]
fn concurrent_cancel_begin_has_one_cas_winner_and_applying_never_expires() {
    for _ in 0..8 {
        let mut r = relay();
        let key = paired(&mut r);
        text(&mut r, 2, "cf 15k");
        let row = r.call("claim", &key, json!({}), 100).unwrap()["commands"][0].clone();
        let id = row["command"]["commandId"].as_str().unwrap().to_owned();
        let r = Arc::new(Mutex::new(r));
        let barrier = Arc::new(Barrier::new(3));
        let a = {
            let r = r.clone();
            let b = barrier.clone();
            let key = key.clone();
            std::thread::spawn(move || {
                b.wait();
                r.lock().unwrap().call("begin-apply", &key, row, 101)
            })
        };
        let c = {
            let r = r.clone();
            let b = barrier.clone();
            let key = key.clone();
            std::thread::spawn(move || {
                b.wait();
                r.lock()
                    .unwrap()
                    .call("cancel", &key, json!({"commandId":id}), 101)
                    .unwrap()
            })
        };
        barrier.wait();
        let begin = a.join().unwrap();
        let cancel = c.join().unwrap();
        if begin.is_ok() {
            assert_eq!(cancel["status"], "cancel_requested")
        } else {
            assert_eq!(cancel["status"], "cancelled")
        }
        assert!(r
            .lock()
            .unwrap()
            .call("claim", &key, json!({}), 99999999)
            .unwrap()["commands"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
#[test]
fn receipt_only_proof_survives_disconnect_but_not_recovery_epoch() {
    let mut r = relay();
    let key = paired(&mut r);
    text(&mut r, 2, "cf 15k");
    let row = r.call("claim", &key, json!({}), 100).unwrap()["commands"][0].clone();
    let p = r.call("begin-apply", &key, row, 101).unwrap();
    r.call("disconnect", &key, json!({}), 102).unwrap();
    assert!(r.call("claim", &key, json!({}), 103).is_err());
    let receipt = json!({"commandId":p["commandId"],"permitId":p["permitId"],"payloadDigest":p["payloadDigest"],"status":"applied","databaseEpoch":"epoch-a","financeRevision":1,"entityId":"event"});
    let proof = p["receiptCredential"].as_str().unwrap();
    assert!(r.call("receipts", proof, receipt.clone(), 104).is_ok());
    assert!(r.call("claim", proof, json!({}), 105).is_err());
    let file = tmp();
    r.backup(&file).unwrap();
    let mut restored = Relay::open(file.to_str().unwrap(), "different-recovery-epoch").unwrap();
    assert!(restored.call("receipts", proof, receipt, 106).is_err());
    drop(restored);
    let _ = std::fs::remove_file(file);
}
#[test]
fn coverage_with_holes_distinguishes_not_applied_from_uncovered_applied() {
    let mut r = relay();
    let key = paired(&mut r);
    text(&mut r, 2, "cf 15k mua bánh mì 20k mua bún bò 40k");
    let rows = r.call("claim", &key, json!({}), 100).unwrap()["commands"]
        .as_array()
        .unwrap()
        .clone();
    for index in [0, 2] {
        let p = r
            .call("begin-apply", &key, rows[index].clone(), 101)
            .unwrap();
        r.call("receipts",&key,json!({"commandId":p["commandId"],"permitId":p["permitId"],"payloadDigest":p["payloadDigest"],"status":"applied","databaseEpoch":"epoch-a","financeRevision":index+1,"entityId":format!("event-{index}")}),102).unwrap();
    }
    let old = r.call("summary.get", &key, json!({}), 103).unwrap();
    assert_eq!(old["notApplied"], 1);
    assert_eq!(old["appliedButNotInSnapshot"], 2);
    r.call("summary",&key,json!({"snapshotKey":{"databaseEpoch":"epoch-a","financeRevision":3,"marketRevision":0,"formulaVersion":7,"valuationAsOf":"2026-11-30","businessCutoff":"2026-11-30","timezone":"Asia/Bangkok","scopeHash":"qa"},"coverage":{"checkpointSequence":3,"excludedRanges":[[2,2]],"inclusionIds":[]},"accounts":{"balance":"1000000"},"shareSummary":true}),104).unwrap();
    let new = r.call("summary.get", &key, json!({}), 105).unwrap();
    assert_eq!(new["notApplied"], 1);
    assert_eq!(new["appliedButNotInSnapshot"], 0);
    assert_eq!(new["snapshot"]["accounts"]["balance"], "1000000");
}
#[test]
fn handoff_needs_old_writer_quiescence_and_matching_target_ledger() {
    let mut r = relay();
    let key = paired(&mut r);
    let next = r
        .call("enroll", "bootstrap-qa", json!({"deviceId":"pc2"}), 100)
        .unwrap()["credential"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(r.call("quiesce", &next, json!({}), 101).is_err());
    let checkpoint =
        json!({"ledgerDigest":"a".repeat(64),"databaseEpoch":"epoch-a","financeRevision":0});
    r.call("quiesce", &key, checkpoint.clone(), 101).unwrap();
    assert!(r
        .call(
            "handoff",
            &key,
            json!({"deviceId":"pc2","ledgerCheckpoint":checkpoint}),
            102
        )
        .is_err());
    r.call(
        "prepare-handoff",
        &next,
        json!({"ledgerDigest":"a".repeat(64)}),
        102,
    )
    .unwrap();
    r.call(
        "handoff",
        &key,
        json!({"deviceId":"pc2","ledgerCheckpoint":checkpoint}),
        103,
    )
    .unwrap();
    assert!(r.call("claim", &key, json!({}), 104).is_err());
    r.call("reconcile-finish",&next,json!({"databaseEpoch":"epoch-b","ledgerDigest":"a".repeat(64),"coverage":{"checkpointSequence":0,"excludedRanges":[],"inclusionIds":[]}}),105).unwrap();
    assert!(r.call("claim", &next, json!({}), 106).is_ok());
}
#[test]
fn relay_restore_imports_authoritative_receipt_without_reparsing_old_message() {
    let mut r = relay();
    let key = paired(&mut r);
    let file = tmp();
    r.backup(&file).unwrap();
    text(&mut r, 2, "abcxyz 30k");
    let row = r.call("claim", &key, json!({}), 100).unwrap()["commands"][0].clone();
    let p = r.call("begin-apply", &key, row.clone(), 101).unwrap();
    let receipt = json!({"commandId":p["commandId"],"permitId":p["permitId"],"payloadDigest":p["payloadDigest"],"status":"applied","databaseEpoch":"epoch-a","financeRevision":1,"entityId":"event"});
    r.call("receipts", &key, receipt.clone(), 102).unwrap();
    let mut restored = Relay::open(file.to_str().unwrap(), "new-recovery-epoch").unwrap();
    let fresh = setup(&mut restored);
    restored
        .call(
            "reconcile-upload",
            &fresh,
            json!({"command":row["command"],"receipt":receipt,"databaseEpoch":"epoch-a"}),
            103,
        )
        .unwrap();
    assert_eq!(
        restored
            .call("webhook", "webhook-qa", update(2, "abcxyz 30k"), 104)
            .unwrap()["duplicate"],
        true
    );
    assert_eq!(
        restored
            .connection
            .query_row("SELECT count(*) FROM commands", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(restored.next_outbound(105).unwrap().is_none());
    drop(restored);
    let _ = std::fs::remove_file(file);
}
#[test]
fn empty_existing_relay_file_is_not_reset() {
    let file = tmp();
    std::fs::write(&file, []).unwrap();
    assert!(Relay::open(file.to_str().unwrap(), "qa-recovery-epoch").is_err());
    assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
    let _ = std::fs::remove_file(file);
}
