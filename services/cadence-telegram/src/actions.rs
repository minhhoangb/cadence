use super::*;
pub fn cancel(tx: &Transaction, id: &str) -> Result<String> {
    tx.execute("UPDATE commands SET status='cancelled' WHERE id=?1 AND status IN ('queued','leased','suspended')",[id]).map_err(err)?;
    tx.execute(
        "UPDATE commands SET cancel_requested=1 WHERE id=?1 AND status='applying'",
        [id],
    )
    .map_err(err)?;
    let status: String = tx
        .query_row("SELECT status FROM commands WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .map_err(err)?;
    Ok(if status == "applying" {
        "cancel_requested".into()
    } else if status == "applied" {
        "undo_requires_preview".into()
    } else {
        status
    })
}
fn token(tx: &Transaction, action: &str, item: &str, command: &str, now: i64) -> Result<String> {
    let token = random()?;
    let (version, generation): (i64, i64) = tx
        .query_row(
            "SELECT i.version,m.binding_generation FROM message_items i,relay_meta m WHERE i.id=?1",
            [item],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    tx.execute(
        "INSERT INTO callbacks(hash,payload,binding_generation,expires) VALUES(?1,?2,?3,?4)",
        params![
            hash(&token),
            json!({"action":action,"itemId":item,"commandId":command,"ifVersion":version})
                .to_string(),
            generation,
            if action == "cancel" {
                i64::MAX
            } else {
                now + 1800
            }
        ],
    )
    .map_err(err)?;
    Ok(token)
}
pub fn status_message(
    tx: &Transaction,
    chat: i64,
    item: &str,
    cmd: &str,
    text: &str,
    now: i64,
) -> Result<()> {
    let edit = token(tx, "edit", item, cmd, now)?;
    let cancel = token(tx, "cancel", item, cmd, now)?;
    tx.execute("INSERT INTO outbox(id,chat_id,payload) VALUES(?1,?2,?3)",params![random()?,chat,json!({"text":text,"reply_markup":{"inline_keyboard":[[{"text":"Sửa","callback_data":edit},{"text":"Hoàn tác / Hủy","callback_data":cancel}]]}}).to_string()]).map_err(err)?;
    Ok(())
}
pub fn preview_undo(
    tx: &Transaction,
    chat: i64,
    item: &str,
    command: &str,
    now: i64,
) -> Result<()> {
    let latest:Option<(String,String)>=tx.query_row("SELECT id,payload FROM commands WHERE item_id=?1 AND status='applied' AND json_extract(payload,'$.method') NOT IN ('finance.sources.review','finance.sources.reviewTransaction','finance.realIncome.saveReview','finance.sources.undo') ORDER BY sequence DESC LIMIT 1",[item],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    let (latest, detail) = latest.unwrap_or((command.to_owned(), "{}".into()));
    let command = latest.as_str();
    let confirm = token(tx, "undo", item, command, now)?;
    tx.execute("INSERT INTO outbox(id,chat_id,payload) VALUES(?1,?2,?3)",params![random()?,chat,json!({"text":format!("Hoàn tác riêng món {item}, CMD {command}, nội dung {detail}? Đây là giao dịch đảo mới có audit. Desktop sẽ kiểm tra các phụ thuộc; nếu không an toàn sẽ cần xem lại."),"reply_markup":{"inline_keyboard":[[{"text":"Đồng ý yêu cầu hoàn tác","callback_data":confirm}]]}}).to_string()]).map_err(err)?;
    Ok(())
}
pub fn callback(tx: &Transaction, p: &Value, now: i64) -> Result<Value> {
    let q = &p["callback_query"];
    let chat = q["message"]["chat"]["id"]
        .as_i64()
        .ok_or("private_chat_required")?;
    let user = q["from"]["id"].as_i64().ok_or("private_chat_required")?;
    let allowed: bool = tx
        .query_row(
            "SELECT COALESCE(user_id=?1 AND chat_id=?2,0) FROM relay_meta",
            params![user, chat],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !allowed || q["message"]["chat"]["type"] != "private" {
        return Err("unauthorized".into());
    }
    let raw:Option<String>=tx.query_row("SELECT payload FROM callbacks WHERE hash=?1 AND used=0 AND expires>=?2 AND binding_generation=(SELECT binding_generation FROM relay_meta)",params![hash(s(q,"data")?),now],|r|r.get(0)).optional().map_err(err)?;
    let Some(raw) = raw else {
        out(
            tx,
            chat,
            "Thao tác cũ hoặc đã hết hạn. Hãy mở lại theo mã món hiện hành.",
            None,
        )?;
        return Ok(json!({"stale":true}));
    };
    let a: Value = serde_json::from_str(&raw).map_err(err)?;
    let id = s(&a, "itemId")?;
    let version: i64 = tx
        .query_row("SELECT version FROM message_items WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .map_err(err)?;
    if a["ifVersion"] != version {
        out(
            tx,
            chat,
            "Món đã thay đổi; hãy xem phiên bản mới trước khi thao tác.",
            None,
        )?;
        return Ok(json!({"stale":true}));
    }
    tx.execute(
        "UPDATE callbacks SET used=1 WHERE hash=?1",
        [hash(s(q, "data")?)],
    )
    .map_err(err)?;
    match s(&a, "action")? {
        "edit" => out(
            tx,
            chat,
            &format!(
                "Sửa riêng món {id}: trả lời /edit {id} amount=<giá mới>. Payload cũ không bị sửa."
            ),
            None,
        )?,
        "cancel" => {
            let status = cancel(tx, s(&a, "commandId")?)?;
            if status == "undo_requires_preview" {
                preview_undo(tx, chat, id, s(&a, "commandId")?, now)?;
            } else {
                out(tx, chat, &format!("CMD {}: {status}", a["commandId"]), None)?;
            }
        }
        "undo" => {
            let i = ingest::item(tx, id)?;
            let cmd = ingest::make_command(
                tx,
                id,
                "finance.sources.undo",
                json!({"sourceItemId":id,"targetCommandId":a["commandId"],"reason":"User confirmed Telegram undo"}),
                &i.business_date,
                Some(s(&a, "commandId")?.into()),
            )?;
            out(
                tx,
                chat,
                &format!("Đã nhận yêu cầu hoàn tác {cmd}; chờ receipt, chưa báo đã đảo sổ."),
                None,
            )?;
        }
        _ => return Err("invalid_action".into()),
    }
    Ok(json!({"handled":true}))
}
pub fn edit(tx: &Transaction, id: &str, amount_text: &str) -> Result<Value> {
    let i = ingest::item(tx, id)?;
    let original: String = tx
        .query_row(
            "SELECT command_id FROM message_items WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    let cid = ingest::make_command(
        tx,
        id,
        "finance.sources.amend",
        json!({"sourceItemId":id,"amount":amount(amount_text).map_err(str::to_owned)?,"reason":"User Telegram item amendment"}),
        &i.business_date,
        Some(original),
    )?;
    tx.execute(
        "UPDATE message_items SET version=version+1 WHERE id=?1",
        [id],
    )
    .map_err(err)?;
    Ok(json!({"commandId":cid}))
}
