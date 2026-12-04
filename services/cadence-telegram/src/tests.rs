use super::*;
use serde_json::json;
#[path = "fault_cases.rs"]
mod fault_cases;
fn relay() -> Relay {
    Relay::open(":memory:", "recovery-qa").unwrap()
}
#[test]
fn n10_n11_n12_learning_reply_does_not_mutate_original_and_survives_backup() {
    let mut r = relay();
    let key = paired(&mut r);
    r.call(
        "catalog",
        &key,
        json!({"categories":[{"id":"drinks","name":"Đồ uống","archived":false}]}),
        100,
    )
    .unwrap();
    text(&mut r, 2, "abcxyz 30k");
    let id = r.call("items", &key, json!({}), 100).unwrap()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let original: String = r
        .connection
        .query_row(
            "SELECT payload FROM commands ORDER BY sequence LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    r.connection
        .execute(
            "INSERT INTO clarification_threads(telegram_message_id,item_id) VALUES(999,?1)",
            [&id],
        )
        .unwrap();
    let reply = json!({"update_id":3,"message":{"message_id":3,"date":1796144400,"chat":{"id":7,"type":"private"},"from":{"id":7},"reply_to_message":{"message_id":999},"text":"abcxyz là trà sữa, xếp Đồ uống"}});
    r.call("webhook", "webhook-qa", reply.clone(), 1796144400)
        .unwrap();
    r.call("webhook", "webhook-qa", reply, 1796144400).unwrap();
    assert_eq!(
        r.call("rules.get", &key, json!({}), 100).unwrap()["ruleRevision"],
        1
    );
    let cmds: i64 = r
        .connection
        .query_row("SELECT count(*) FROM commands", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cmds, 2);
    assert_eq!(
        r.connection
            .query_row(
                "SELECT payload FROM commands ORDER BY sequence LIMIT 1",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        original
    );
    text(&mut r, 4, "abcxyz");
    let items = r.call("items", &key, json!({}), 100).unwrap();
    assert_eq!(items["items"][0]["issue"], "awaiting_amount");
    let file = std::env::temp_dir().join(format!(
        "relay-rule-{}.sqlite3",
        finance_input::opaque().unwrap()
    ));
    r.backup(&file).unwrap();
    let mut restored = Relay::open(file.to_str().unwrap(), "new-recovery-epoch").unwrap();
    assert!(restored.call("claim", &key, json!({}), 100).is_err());
    assert_eq!(
        restored
            .connection
            .query_row("SELECT count(*) FROM personal_rules", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    drop(restored);
    let _ = std::fs::remove_file(file);
}
fn setup(r: &mut Relay) -> String {
    let e = r
        .call(
            "enroll",
            "bootstrap-qa",
            json!({"deviceId":"pc","bootstrap":"bootstrap-qa"}),
            100,
        )
        .unwrap();
    e["credential"].as_str().unwrap().into()
}
#[test]
fn durable_pairing_before_owner_approval() {
    let mut r = relay();
    let key = setup(&mut r);
    let p = r.call("pairings", &key, json!({}), 100).unwrap();
    let update = json!({"update_id":1,"message":{"message_id":1,"date":100,"chat":{"id":7,"type":"private"},"from":{"id":7},"text":format!("/start {}",p["challenge"].as_str().unwrap())}});
    r.call("webhook", "webhook-qa", update.clone(), 101)
        .unwrap();
    r.call("webhook", "webhook-qa", update, 101).unwrap();
    assert_eq!(
        r.call("status", &key, json!({}), 102).unwrap()["candidateUserId"],
        7
    );
    assert!(r.call("claim", &key, json!({}), 102).unwrap()["commands"]
        .as_array()
        .unwrap()
        .is_empty());
}
fn paired(r: &mut Relay) -> String {
    let key = setup(r);
    let p = r.call("pairings", &key, json!({}), 100).unwrap();
    r.call("webhook","webhook-qa",json!({"update_id":1,"message":{"message_id":1,"date":100,"chat":{"id":7,"type":"private"},"from":{"id":7},"text":format!("/start {}",p["challenge"].as_str().unwrap())}}),100).unwrap();
    r.call("approve", &key, json!({"userId":7,"chatId":7}), 101)
        .unwrap();
    key
}
fn text(r: &mut Relay, id: i64, s: &str) {
    r.call("webhook","webhook-qa",json!({"update_id":id,"message":{"message_id":id,"date":1796057940,"chat":{"id":7,"type":"private"},"from":{"id":7},"text":s}}),1796058000).unwrap();
}
#[test]
fn n2_n8_offline_durable_replay_and_cancel_cas() {
    let mut r = relay();
    let key = paired(&mut r);
    text(&mut r, 2, "mới ăn bún bò 40k mua bánh mì 15k");
    text(&mut r, 2, "mới ăn bún bò 40k mua bánh mì 15k");
    let c = r.call("claim", &key, json!({}), 1796662800).unwrap();
    assert_eq!(c["commands"].as_array().unwrap().len(), 2);
    let id = c["commands"][0]["command"]["commandId"].as_str().unwrap();
    r.call("cancel", &key, json!({"commandId":id}), 1796662801)
        .unwrap();
    assert!(r
        .call("begin-apply", &key, c["commands"][0].clone(), 1796662802)
        .is_err());
    let p = r
        .call("begin-apply", &key, c["commands"][1].clone(), 1796662802)
        .unwrap();
    assert_eq!(
        r.call(
            "cancel",
            &key,
            json!({"commandId":p["commandId"]}),
            1796662803
        )
        .unwrap()["status"],
        "cancel_requested"
    );
    assert!(r
        .call("handoff", &key, json!({"deviceId":"pc2"}), 1796662804)
        .is_err());
    assert!(
        r.call("claim", &key, json!({}), 1797662800).unwrap()["commands"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn n3_n5_missing_prices_and_learning_scheduler() {
    let mut r = relay();
    let key = paired(&mut r);
    text(&mut r, 2, "cà phê sữa");
    text(&mut r, 3, "bánh mì");
    text(&mut r, 4, "15k");
    assert_eq!(
        r.call("status", &key, json!({}), 1796058000).unwrap()["queued"],
        0
    );
    let items = r.call("items", &key, json!({}), 1796058000).unwrap();
    let id = items["items"][0]["id"].as_str().unwrap();
    r.call(
        "answer",
        &key,
        json!({"itemId":id,"amount":"15000"}),
        1796058000,
    )
    .unwrap();
    text(&mut r, 5, "abcxyz 30k");
    r.call("tick", "", json!({}), 1796140800).unwrap();
    r.call("tick", "", json!({}), 1796140800).unwrap();
    assert_eq!(
        r.call("status", &key, json!({}), 1796140800).unwrap()["learningJobs"],
        1
    );
}
#[test]
fn receipt_before_snapshot_is_not_current_balance_and_epoch_fences() {
    let mut r = relay();
    let key = paired(&mut r);
    text(&mut r, 2, "cf 15k");
    let c = r.call("claim", &key, json!({}), 1796058000).unwrap()["commands"][0].clone();
    let p = r.call("begin-apply", &key, c, 1796058001).unwrap();
    r.call("receipts",&key,json!({"commandId":p["commandId"],"permitId":p["permitId"],"payloadDigest":p["payloadDigest"],"status":"applied","databaseEpoch":"epochA","financeRevision":1,"entityId":"event"}),1796058002).unwrap();
    let q = r.call("summary.get", &key, json!({}), 1796058003).unwrap();
    assert_eq!(q["appliedButNotInSnapshot"], 1);
    assert_eq!(q["notApplied"], 0);
    assert!(r
        .call(
            "resume",
            &key,
            json!({"databaseEpoch":"epochB"}),
            1796058004
        )
        .is_err());
}
