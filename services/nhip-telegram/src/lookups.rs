use super::*;
pub fn request(tx: &Transaction, update: &Value, event: &str, answers: Value) -> Result<()> {
    if event.is_empty() || event.len() > 100 {
        return Err("invalid_transaction_id".into());
    }
    let id = random()?;
    let generation: i64 = tx
        .query_row("SELECT binding_generation FROM relay_meta", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    tx.execute(
        "INSERT INTO lookup_requests VALUES(?1,?2,NULL,?3)",
        params![
            id,
            json!({"requestId":id,"eventId":event,"answers":answers,"update":update}).to_string(),
            generation
        ],
    )
    .map_err(err)?;
    out(tx,update["message"]["chat"]["id"].as_i64().ok_or("private_chat_required")?,"Đã giữ yêu cầu tra giao dịch. Chờ PC online xác minh khoản chi và split gốc; chưa ghi đánh giá hoặc khoản chi mới.",None)
}
pub fn dispatch(tx: &Transaction, action: &str, p: &Value) -> Result<Value> {
    if action == "lookups" {
        let mut q=tx.prepare("SELECT payload FROM lookup_requests WHERE result IS NULL AND binding_generation=(SELECT binding_generation FROM relay_meta) ORDER BY rowid LIMIT 20").map_err(err)?;
        let rows = q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        let rows = rows
            .into_iter()
            .map(|r| serde_json::from_str::<Value>(&r).map_err(err))
            .collect::<Result<Vec<_>>>()?;
        return Ok(json!({"requests":rows}));
    }
    let id = s(p, "requestId")?;
    let (raw,old):(String,Option<String>)=tx.query_row("SELECT payload,result FROM lookup_requests WHERE id=?1 AND binding_generation=(SELECT binding_generation FROM relay_meta)",[id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
    if let Some(old) = old {
        return serde_json::from_str(&old).map_err(err);
    }
    let request: Value = serde_json::from_str(&raw).map_err(err)?;
    let m = &request["update"]["message"];
    let chat = m["chat"]["id"].as_i64().ok_or("invalid_request")?;
    if p["metadata"]["eventId"] != request["eventId"] || !p["snapshotKey"].is_object() {
        return Err("lookup_mismatch".into());
    }
    let meta = &p["metadata"];
    let a = &request["answers"];
    let group = a["group"].as_str().unwrap_or("");
    let valid = [
        "essentials",
        "quality_of_life",
        "self_investment",
        "impulse_habit",
    ]
    .contains(&group)
        && ["satisfaction", "alignment", "afterFi"].iter().all(|k| {
            ["yes", "neutral", "no", "unanswered"].contains(&a[*k].as_str().unwrap_or(""))
        });
    let lines = meta["lines"].as_array().cloned().unwrap_or_default();
    let line = if let Some(split) = a["split"].as_str() {
        lines.iter().find(|l| l["id"] == split)
    } else if lines.len() == 1 {
        lines.first()
    } else {
        None
    };
    let result = if meta["eligible"] != true {
        out(tx,chat,"Không tìm thấy khoản chi active phù hợp; kiểm tra ID trên PC. Không tạo giao dịch giả.",None)?;
        json!({"needsReview":true})
    } else if valid && line.is_some() {
        let batch = random()?;
        let item = random()?;
        let date = s(meta, "date")?;
        tx.execute(
            "INSERT OR IGNORE INTO message_batches VALUES(?1,?2,?3,?4,?5)",
            params![
                batch,
                m["message_id"].as_i64(),
                chat,
                m["date"].as_i64(),
                request["update"]["update_id"].as_i64()
            ],
        )
        .map_err(err)?;
        let batch: String = tx
            .query_row(
                "SELECT id FROM message_batches WHERE chat_id=?1 AND message_id=?2",
                params![chat, m["message_id"].as_i64()],
                |r| r.get(0),
            )
            .map_err(err)?;
        let parsed = Item {
            description: "Value review of existing expense".into(),
            product: "Value review".into(),
            amount: None,
            business_date: date.into(),
            category_id: "category-unknown".into(),
            issue: None,
            method: "finance.sources.reviewTransaction".into(),
            extra: json!({}),
        };
        tx.execute(
            "INSERT INTO message_items(id,batch_id,payload,resolved) VALUES(?1,?2,?3,1)",
            params![item, batch, serde_json::to_string(&parsed).map_err(err)?],
        )
        .map_err(err)?;
        let command = ingest::make_command(
            tx,
            &item,
            &parsed.method,
            json!({"eventId":request["eventId"],"splitLineId":line.unwrap()["id"],"valueGroup":group,"satisfaction":a["satisfaction"],"alignment":a["alignment"],"afterFi":a["afterFi"]}),
            date,
            None,
        )?;
        tx.execute(
            "UPDATE message_items SET command_id=?1 WHERE id=?2",
            params![command, item],
        )
        .map_err(err)?;
        out(
            tx,
            chat,
            &format!("Đã nhận đánh giá {command}; chờ desktop áp dụng, không ghi chi lần hai."),
            None,
        )?;
        json!({"commandId":command})
    } else {
        out(tx,chat,&format!("Khoản chi {}: {}. Snapshot {}. Nhắn /review {} split=<ID dòng> group=essentials|quality_of_life|self_investment|impulse_habit satisfaction=yes|neutral|no|unanswered alignment=... afterFi=...",request["eventId"],meta,p["snapshotKey"],request["eventId"]),None)?;
        json!({"needsAnswers":true,"metadata":meta})
    };
    tx.execute(
        "UPDATE lookup_requests SET result=?1 WHERE id=?2",
        params![result.to_string(), id],
    )
    .map_err(err)?;
    Ok(result)
}
