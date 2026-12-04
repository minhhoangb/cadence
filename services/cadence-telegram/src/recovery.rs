use super::*;
pub fn upload(tx: &Transaction, p: &Value, now: i64) -> Result<Value> {
    let paused: bool = tx
        .query_row("SELECT paused FROM relay_meta", [], |r| r.get(0))
        .map_err(err)?;
    if !paused {
        return Err("pause_before_recovery".into());
    }
    let c: Command = serde_json::from_value(p["command"].clone()).map_err(err)?;
    c.validate().map_err(str::to_owned)?;
    let receipt = &p["receipt"];
    if receipt["commandId"] != c.command_id
        || receipt["payloadDigest"] != c.payload_digest
        || !["applied", "needs_review", "rejected"]
            .contains(&receipt["status"].as_str().unwrap_or(""))
        || receipt["databaseEpoch"] != p["databaseEpoch"]
    {
        return Err("invalid_recovery_receipt".into());
    }
    let existing: Option<String> = tx
        .query_row(
            "SELECT digest FROM commands WHERE id=?1",
            [&c.command_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if existing.as_deref().is_some_and(|d| d != c.payload_digest) {
        return Err("digest_conflict".into());
    }
    let conflict: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM commands WHERE sequence=?1 AND id!=?2)",
            params![c.authorized_sequence, c.command_id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if conflict {
        return Err("sequence_recovery_conflict".into());
    }
    let src = &c.source;
    tx.execute(
        "INSERT OR IGNORE INTO telegram_updates(id,payload,processed) VALUES(?1,?2,1)",
        params![
            src.telegram_update_id,
            json!({"recoveredFromDesktop":true,"source":src}).to_string()
        ],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT OR IGNORE INTO message_batches VALUES(?1,?2,?3,?4,?5)",
        params![
            src.message_batch_id,
            src.telegram_message_id,
            src.chat_id,
            src.original_sent_at,
            src.telegram_update_id
        ],
    )
    .map_err(err)?;
    let batch: String = tx
        .query_row(
            "SELECT id FROM message_batches WHERE chat_id=?1 AND message_id=?2",
            params![src.chat_id, src.telegram_message_id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if batch != src.message_batch_id {
        return Err("batch_recovery_conflict".into());
    }
    let item = Item {
        description: "Recovered authorized item".into(),
        product: c.payload["note"]
            .as_str()
            .unwrap_or("Recovered item")
            .into(),
        amount: c.payload["amount"].as_str().map(str::to_owned),
        business_date: c.business_date.clone(),
        category_id: c.payload["categoryId"]
            .as_str()
            .unwrap_or("category-unknown")
            .into(),
        issue: None,
        method: c.method.clone(),
        extra: json!({"recoveredFromDesktop":true}),
    };
    tx.execute("INSERT OR IGNORE INTO message_items(id,batch_id,payload,version,command_id,resolved) VALUES(?1,?2,?3,?4,?5,1)",params![c.source_item_id,batch,serde_json::to_string(&item).map_err(err)?,src.item_version,c.command_id]).map_err(err)?;
    tx.execute("INSERT OR IGNORE INTO commands(sequence,id,item_id,payload,digest,depends_on,status) VALUES(?1,?2,?3,?4,?5,?6,'applied')",params![c.authorized_sequence,c.command_id,c.source_item_id,serde_json::to_string(&c).map_err(err)?,c.payload_digest,c.depends_on]).map_err(err)?;
    tx.execute(
        "UPDATE commands SET status=json_extract(?1,'$.status'),receipt=?1 WHERE id=?2",
        params![receipt.to_string(), c.command_id],
    )
    .map_err(err)?;
    let previous:Option<String>=tx.query_row("SELECT payload FROM receipts WHERE command_id=?1 AND json_extract(payload,'$.databaseEpoch')=?2 AND json_extract(payload,'$.permitId')=?3",params![c.command_id,s(p,"databaseEpoch")?,receipt["permitId"].as_str()],|r|r.get(0)).optional().map_err(err)?;
    if let Some(old) = previous {
        if serde_json::from_str::<Value>(&old).map_err(err)? != *receipt {
            return Err("receipt_conflict".into());
        }
    } else {
        tx.execute(
            "INSERT INTO receipts(command_id,digest,payload) VALUES(?1,?2,?3)",
            params![c.command_id, c.payload_digest, receipt.to_string()],
        )
        .map_err(err)?;
    }
    tx.execute("INSERT INTO command_attempts(command_id,action,created_at) VALUES(?1,'explicit_authoritative_desktop_recovery',?2)",params![c.command_id,now]).map_err(err)?;
    Ok(json!({"recovered":true,"commandId":c.command_id}))
}
