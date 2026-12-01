use super::learning::answer as learning_answer;
pub fn receive_durable(tx: &Transaction, p: &Value, now: i64) -> Result<Value> {
    tx.execute_batch("SAVEPOINT incoming_update").map_err(err)?;
    match receive(tx, p, now) {
        Ok(v) => {
            tx.execute_batch("RELEASE incoming_update").map_err(err)?;
            Ok(v)
        }
        Err(code) => {
            if [
                "storage_unavailable",
                "unauthorized",
                "private_chat_required",
                "owner_approval_required",
            ]
            .contains(&code.as_str())
            {
                return Err(code);
            }
            let uid = p["update_id"].as_i64().ok_or("invalid_update")?;
            let m = if p["message"].is_object() {
                &p["message"]
            } else {
                &p["callback_query"]["message"]
            };
            let chat = m["chat"]["id"].as_i64().ok_or("private_chat_required")?;
            tx.execute_batch("ROLLBACK TO incoming_update; RELEASE incoming_update")
                .map_err(err)?;
            tx.execute("INSERT INTO telegram_updates(id,payload,processed) VALUES(?1,?2,1) ON CONFLICT(id) DO UPDATE SET processed=1",params![uid,p.to_string()]).map_err(err)?;
            out(tx,chat,&format!("Chưa ghi khoản này. Cần bổ sung thông tin ({code}). Nhắn lại nội dung rõ hơn hoặc dùng /help."),None)?;
            Ok(json!({"durable":true,"needsInput":true}))
        }
    }
}
use super::*;
pub fn read_rules(tx: &Transaction) -> Result<Vec<Rule>> {
    let mut q = tx
        .prepare("SELECT payload FROM personal_rules ORDER BY id")
        .map_err(err)?;
    let rows = q
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    rows.into_iter()
        .map(|r| serde_json::from_str(&r).map_err(|_| "corrupt_rule".into()))
        .collect()
}
pub fn category(tx: &Transaction, requested: &str) -> Result<String> {
    let raw: String = tx
        .query_row("SELECT catalog FROM relay_meta WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let c: Value = serde_json::from_str(&raw).map_err(err)?;
    if let Some(seed) = requested.strip_prefix("seed:") {
        return Ok(c["seedCategories"][seed]
            .as_str()
            .unwrap_or("category-unknown")
            .into());
    }
    if requested == "category-unknown"
        || c["categories"].as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v["id"] == requested && v["archived"] != true)
        })
    {
        Ok(requested.into())
    } else {
        Err("category_unavailable".into())
    }
}
fn authorize(tx: &Transaction, id: &str, item: &Item) -> Result<String> {
    let previous: Option<String> = tx
        .query_row(
            "SELECT command_id FROM message_items WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if let Some(c) = previous {
        return Ok(c);
    }
    let cat = category(tx, &item.category_id)?;
    let income = item.extra["kind"] == "income";
    let account = resolve(tx, "accounts", item.extra["accountAlias"].as_str())?
        .unwrap_or("account-default".into());
    let payload = if item.extra["payload"].is_object() {
        let mut payload = item.extra["payload"].clone();
        if item.method == "finance.trades.create" {
            let asset = resolve(tx, "assets", item.extra["assetAlias"].as_str())?
                .ok_or("asset_unavailable")?;
            payload["assetId"] = json!(asset);
        }
        if item.method == "finance.debts.pay" {
            let debt = resolve(tx, "debts", item.extra["debtAlias"].as_str())?
                .ok_or("debt_unavailable")?;
            payload["debtId"] = json!(debt);
        }
        if let Some(to) = item.extra["toAccountAlias"].as_str() {
            payload["toAccountId"] =
                json!(resolve(tx, "accounts", Some(to))?.ok_or("account_unavailable")?);
        }
        payload["accountId"] = json!(account);
        payload
    } else {
        json!({"kind":if income{"income"}else{"expense"},"accountId":account,"date":item.business_date,"amount":item.amount,"categoryId":if income{Value::Null}else{json!(cat)},"note":item.product,"source":"Telegram"})
    };
    let cmd = make_command(tx, id, &item.method, payload, &item.business_date, None)?;
    tx.execute(
        "UPDATE message_items SET command_id=?1 WHERE id=?2",
        params![cmd, id],
    )
    .map_err(err)?;
    Ok(cmd)
}
fn resolve(tx: &Transaction, table: &str, alias: Option<&str>) -> Result<Option<String>> {
    let Some(alias) = alias else { return Ok(None) };
    let raw: String = tx
        .query_row("SELECT catalog FROM relay_meta", [], |r| r.get(0))
        .map_err(err)?;
    let catalog: Value = serde_json::from_str(&raw).map_err(err)?;
    let key = normalize(alias);
    let found = catalog[table]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|v| {
                    v["archived"] != true
                        && ["id", "name", "symbol"]
                            .iter()
                            .any(|field| v[*field].as_str().is_some_and(|a| normalize(a) == key))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if found.len() == 1 {
        Ok(found[0]["id"].as_str().map(str::to_owned))
    } else {
        Err("ambiguous_or_missing_catalog_id".into())
    }
}
pub fn make_command(
    tx: &Transaction,
    item: &str,
    method: &str,
    payload: Value,
    date: &str,
    depends: Option<String>,
) -> Result<String> {
    let seq: i64 = tx
        .query_row(
            "SELECT COALESCE(max(sequence),0)+1 FROM commands",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    let generation: i64 = tx
        .query_row(
            "SELECT binding_generation FROM relay_meta WHERE id=1",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    let source=tx.query_row("SELECT b.id,b.update_id,b.message_id,b.chat_id,b.original_date,i.version FROM message_batches b JOIN message_items i ON i.batch_id=b.id WHERE i.id=?1",[item],|r|Ok(finance_input::SourceRef{message_batch_id:r.get(0)?,telegram_update_id:r.get(1)?,telegram_message_id:r.get(2)?,chat_id:r.get(3)?,original_sent_at:r.get(4)?,item_version:r.get(5)?,authorization_source:if method=="finance.sources.undo"{"user_confirmed_undo".into()}else{"user_auto_entry_policy".into()},policy_version:1})).map_err(err)?;
    let mut c = Command {
        schema_version: 1,
        command_id: random()?,
        workspace_id: "personal".into(),
        origin_binding_generation: generation,
        authorized_sequence: seq,
        method: method.into(),
        payload,
        payload_digest: String::new(),
        business_date: date.into(),
        source_item_id: item.into(),
        catalog_version: 0,
        depends_on: depends,
        source,
    };
    c.payload_digest = c.financial_digest();
    tx.execute("INSERT INTO commands(sequence,id,item_id,payload,digest,depends_on) VALUES(?1,?2,?3,?4,?5,?6)",params![seq,c.command_id,item,serde_json::to_string(&c).map_err(err)?,c.payload_digest,c.depends_on]).map_err(err)?;
    Ok(c.command_id)
}
pub fn item(tx: &Transaction, id: &str) -> Result<Item> {
    let raw: String = tx
        .query_row("SELECT payload FROM message_items WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(err)?
        .ok_or("item_not_found")?;
    serde_json::from_str(&raw).map_err(err)
}
pub fn answer(tx: &Transaction, p: &Value) -> Result<Value> {
    let id = s(p, "itemId")?;
    let mut i = item(tx, id)?;
    if i.issue.as_deref() == Some("clarify_intent") {
        if i.method != "finance.cashflow.create"
            || p["confirmExecuted"] != true
            || p["amount"].as_str().is_none()
            || !["income", "expense"].contains(&p["kind"].as_str().unwrap_or(""))
            || i.extra["invalidExplicitDate"] == true && p["date"].as_str().is_none()
        {
            return Err("execution_clarification_required".into());
        }
        i.extra["kind"] = p["kind"].clone();
        if let Some(date) = p["date"].as_str() {
            if chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
                || date.len() != 10
                || date
                    > business_date(chrono::Utc::now().timestamp(), false)
                        .map_err(str::to_owned)?
                        .as_str()
            {
                return Err("invalid_date".into());
            }
            i.business_date = date.into();
        }
        i.issue = Some("awaiting_amount".into());
    }
    let (version, resolved): (i64, bool) = tx
        .query_row(
            "SELECT version,resolved FROM message_items WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    if p["ifVersion"].as_i64().is_some_and(|v| v != version) {
        return Err("stale_item_version".into());
    }
    if resolved && p["amount"].is_null() {
        return Ok(json!({"alreadyResolved":true,"itemId":id}));
    }
    let command: Option<String> = tx
        .query_row(
            "SELECT command_id FROM message_items WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if let Some(a) = p["amount"].as_str() {
        if command.is_some() {
            return Err("use_amendment".into());
        }
        i.amount = Some(amount(a).map_err(str::to_owned)?);
        i.issue = if i.category_id == "category-unknown" {
            Some("classification".into())
        } else {
            None
        };
    }
    if let Some(cat) = p["categoryId"].as_str() {
        i.category_id = category(tx, cat)?;
        if i.amount.is_some() {
            i.issue = None;
        }
        if let Some(original) = command {
            make_command(
                tx,
                id,
                "finance.cashflow.reclassify",
                json!({"sourceItemId":id,"categoryId":cat,"reason":"Telegram learning answer"}),
                &i.business_date,
                Some(original),
            )?;
        }
    }
    tx.execute(
        "UPDATE message_items SET payload=?1,issue=?2,resolved=?3,version=version+1 WHERE id=?4",
        params![
            serde_json::to_string(&i).map_err(err)?,
            i.issue,
            i.issue.is_none(),
            id
        ],
    )
    .map_err(err)?;
    if i.amount.is_some() && i.issue.as_deref() != Some("clarify_intent") {
        authorize(tx, id, &i)?;
    }
    Ok(json!({"answered":true,"itemId":id}))
}
pub fn receive(tx: &Transaction, p: &Value, now: i64) -> Result<Value> {
    let uid = p["update_id"].as_i64().ok_or("invalid_update")?;
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM telegram_updates WHERE id=?1 AND processed=1)",
            [uid],
            |r| r.get(0),
        )
        .map_err(err)?;
    if exists {
        return Ok(json!({"duplicate":true}));
    }
    tx.execute(
        "INSERT OR IGNORE INTO telegram_updates(id,payload) VALUES(?1,?2)",
        params![uid, p.to_string()],
    )
    .map_err(err)?;
    if !p["callback_query"].is_null() {
        tx.execute("UPDATE telegram_updates SET processed=1 WHERE id=?1", [uid])
            .map_err(err)?;
        return super::actions::callback(tx, p, now);
    }
    if !p["edited_message"].is_null() {
        let m = &p["edited_message"];
        let chat = m["chat"]["id"].as_i64().ok_or("private_chat_required")?;
        let user = m["from"]["id"].as_i64().ok_or("private_chat_required")?;
        let allowed: bool = tx
            .query_row(
                "SELECT COALESCE(user_id=?1 AND chat_id=?2,0) FROM relay_meta",
                params![user, chat],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !allowed || m["chat"]["type"] != "private" {
            return Err("unauthorized".into());
        }
        out(tx,chat,"Tin đã sửa cần ánh xạ rõ món. Dùng Sửa theo item ID; không đổi thứ tự hoặc ghi lại cả batch.",None)?;
        tx.execute("UPDATE telegram_updates SET processed=1 WHERE id=?1", [uid])
            .map_err(err)?;
        return Ok(json!({"clarificationRequired":true}));
    }
    let m = &p["message"];
    let chat = m["chat"]["id"].as_i64().ok_or("private_chat_required")?;
    let user = m["from"]["id"].as_i64().ok_or("private_chat_required")?;
    if m["chat"]["type"] != "private" || chat != user {
        return Err("private_chat_required".into());
    }
    let text = m["text"].as_str().ok_or("text_required")?;
    if let Some(challenge) = text.strip_prefix("/start ") {
        let used = tx
            .execute(
                "UPDATE pairing_challenges SET used=1 WHERE hash=?1 AND expires>=?2 AND used=0",
                params![hash(challenge), now],
            )
            .map_err(err)?;
        if used != 1 {
            return Err("challenge_expired".into());
        }
        tx.execute(
            "UPDATE relay_meta SET candidate_user=?1,candidate_chat=?2 WHERE id=1",
            params![user, chat],
        )
        .map_err(err)?;
        out(
            tx,
            chat,
            "Yêu cầu ghép đã nhận. Hãy Approve trong Cadence trên PC.",
            None,
        )?;
        tx.execute(
            "UPDATE outbox SET binding_generation=-1 WHERE rowid=last_insert_rowid()",
            [],
        )
        .map_err(err)?;
    } else {
        let allowed: bool = tx
            .query_row(
                "SELECT COALESCE(user_id=?1 AND chat_id=?2,0) FROM relay_meta WHERE id=1",
                params![user, chat],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !allowed {
            return Err("owner_approval_required".into());
        }
        let maintenance: bool = tx
            .query_row("SELECT maintenance FROM relay_meta", [], |r| r.get(0))
            .map_err(err)?;
        if maintenance {
            return Ok(json!({"durable":true,"deferredUntilReconcile":true}));
        }
        if ["/balance", "/today", "/month", "/budget"]
            .iter()
            .any(|q| text.starts_with(q))
        {
            out(tx, chat, &super::presentation::summary(tx, text)?, None)?;
        } else if ["/start", "/help", "/settings"].contains(&text) {
            out(tx,chat,"Nhắn tự nhiên như: mới ăn bún bò 40k mua bánh mì 15k; cfs 15k. Thiếu giá mình hỏi ngay. Đủ dữ liệu sẽ nhận để đồng bộ, có Sửa/Hoàn tác. /balance và /pending xem snapshot/hàng đợi. Học món chưa rõ lúc 23h UTC+7.",None)?;
        } else if text.starts_with("/pending") || text.starts_with("/status ") {
            let mut q = tx
                .prepare("SELECT id,status FROM commands ORDER BY sequence DESC LIMIT 20")
                .map_err(err)?;
            let rows = q
                .query_map([], |r| {
                    Ok(format!(
                        "{}: {}",
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?
                    ))
                })
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            out(
                tx,
                chat,
                &format!("20 lệnh gần nhất (ID ổn định):\n{}", rows.join("\n")),
                None,
            )?;
        } else if let Some(rest) = text.strip_prefix("/cancel ") {
            let status = super::actions::cancel(tx, rest.trim())?;
            out(tx, chat, &status, None)?;
        } else if let Some(rest) = text.strip_prefix("/edit ") {
            if let Some((id, value)) = rest.split_once(" amount=") {
                let result = super::actions::edit(tx, id, value)?;
                out(
                    tx,
                    chat,
                    &format!(
                        "Đã nhận sửa riêng món {id}: {}. Chờ đồng bộ.",
                        result["commandId"]
                    ),
                    None,
                )?;
            } else {
                out(tx, chat, "Sửa cần item ID và amount=<giá mới>.", None)?;
            }
        } else if let Some(id) = text.strip_prefix("/undo ") {
            let cmd: String = tx
                .query_row(
                    "SELECT command_id FROM message_items WHERE id=?1",
                    [id.trim()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
                .ok_or("item_not_found")?;
            super::actions::preview_undo(tx, chat, id.trim(), &cmd, now)?;
        } else if let Some(rest) = text.strip_prefix("/review ") {
            let mut words = rest.split_whitespace();
            let id = words.next().unwrap_or("");
            let values = words
                .filter_map(|w| w.split_once('='))
                .collect::<std::collections::BTreeMap<_, _>>();
            if let Ok(i) = item(tx, id) {
                let group = values.get("group").copied().unwrap_or("");
                let sat = values.get("satisfaction").copied().unwrap_or("");
                let align = values.get("alignment").copied().unwrap_or("");
                let after = values.get("afterFi").copied().unwrap_or("");
                if [
                    "essentials",
                    "quality_of_life",
                    "self_investment",
                    "impulse_habit",
                ]
                .contains(&group)
                    && [sat, align, after]
                        .iter()
                        .all(|v| ["yes", "neutral", "no", "unanswered"].contains(v))
                {
                    let original: String = tx
                        .query_row(
                            "SELECT command_id FROM message_items WHERE id=?1",
                            [id],
                            |r| r.get(0),
                        )
                        .map_err(err)?;
                    let cmd = make_command(
                        tx,
                        id,
                        "finance.sources.review",
                        json!({"valueGroup":group,"satisfaction":sat,"alignment":align,"afterFi":after}),
                        &i.business_date,
                        Some(original),
                    )?;
                    out(tx,chat,&format!("Đã nhận đánh giá {cmd}; chờ PC liên kết split gốc, không ghi chi lần hai."),None)?;
                } else {
                    out(tx,chat,"Chọn group=essentials|quality_of_life|self_investment|impulse_habit và satisfaction=, alignment=, afterFi= với yes|neutral|no|unanswered. Không đổi tiền.",None)?;
                }
            } else {
                super::lookups::request(tx, p, id, json!(values))?;
            }
        } else {
            let reply = m["reply_to_message"]["message_id"].as_i64();
            let reply_item = reply.and_then(|mid| {
                tx.query_row(
                    "SELECT item_id FROM clarification_threads WHERE telegram_message_id=?1",
                    [mid],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()
                .ok()
                .flatten()
                .flatten()
            });
            let money = amount(text).ok();
            let blocked_intent = reply_item
                .as_deref()
                .map(|id| item(tx, id))
                .transpose()?
                .is_some_and(|i| i.issue.as_deref() == Some("clarify_intent"));
            let learned = if money.is_none() && !blocked_intent {
                if let Some(id) = reply_item.as_deref() {
                    learning_answer(tx, id, text, uid)?
                } else {
                    false
                }
            } else {
                false
            };
            if blocked_intent {
                let id = reply_item.as_deref().unwrap();
                let n = normalize(text);
                if n.starts_with("da chi ") {
                    let a = n.split_whitespace().find_map(|v| amount(v).ok());
                    let date = n.split_once(" ngay ").map(|(_, d)| d.trim());
                    if let Some(a) = a {
                        answer(
                            tx,
                            &json!({"itemId":id,"confirmExecuted":true,"kind":"expense","amount":a,"date":date}),
                        )?;
                        out(
                            tx,
                            chat,
                            "Đã nhận thông tin khoản thực sự đã chi; chờ đồng bộ.",
                            None,
                        )?;
                    } else {
                        out(
                            tx,
                            chat,
                            "Cần xác nhận khoản đã thực sự chi và giá tổng. Chưa ghi tiền.",
                            Some(id),
                        )?;
                    }
                } else {
                    out(tx,chat,"Khoản này đang cần làm rõ đã thực sự chi hay chỉ là phủ định/dự định, và giá tổng. Danh mục không xác nhận việc chi. Chưa ghi tiền.",Some(id))?;
                }
            } else if learned {
                out(tx,chat,"Đã nhận phân loại và quy tắc cá nhân. Chờ receipt để xác nhận đã đổi trong Cadence.",None)?;
            } else if money.is_some() {
                let mut q=tx.prepare("SELECT id FROM message_items WHERE issue='awaiting_amount' AND command_id IS NULL ORDER BY rowid").map_err(err)?;
                let ids = q
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                if let Some(id) = reply_item.or_else(|| {
                    if ids.len() == 1 {
                        Some(ids[0].clone())
                    } else {
                        None
                    }
                }) {
                    answer(tx, &json!({"itemId":id,"amount":money}))?;
                    out(tx, chat, "Đã nhận giá; chờ đồng bộ vào Cadence.", None)?;
                } else {
                    out(
                        tx,
                        chat,
                        "Bạn đang trả lời giá cho món nào? Reply đúng câu hỏi hoặc ghi mã món.",
                        None,
                    )?;
                }
            } else if let Some((id, cat)) = text.split_once(" = ") {
                if item(tx, id).is_ok() {
                    answer(tx, &json!({"itemId":id,"categoryId":cat}))?;
                    let i = item(tx, id)?;
                    save_rule(
                        tx,
                        &json!({"ifRuleRevision":rule_revision(tx)?,"pattern":i.description,"product":i.product,"categoryId":cat,"sourceAnswerId":uid.to_string()}),
                    )?;
                    out(
                        tx,
                        chat,
                        "Đã học cách gọi và nhận yêu cầu phân loại; chờ receipt từ Cadence.",
                        None,
                    )?;
                } else {
                    out(tx, chat, "Không tìm thấy món cần phân loại.", None)?;
                }
            } else {
                let mid = m["message_id"].as_i64().ok_or("invalid_message")?;
                let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM message_batches WHERE chat_id=?1 AND message_id=?2)",params![chat,mid],|r|r.get(0)).map_err(err)?;
                if !exists {
                    let batch = random()?;
                    let sent = m["date"].as_i64().ok_or("invalid_date")?;
                    tx.execute(
                        "INSERT INTO message_batches VALUES(?1,?2,?3,?4,?5)",
                        params![batch, mid, chat, sent, uid],
                    )
                    .map_err(err)?;
                    let rules = read_rules(tx)?;
                    let (mut known_total, mut known_count, mut unresolved_count) =
                        (0i128, 0usize, 0usize);
                    for mut i in parse(text, sent, &rules) {
                        if i.amount.is_none() || i.issue.as_deref() == Some("clarify_intent") {
                            unresolved_count += 1;
                        }
                        i.extra["authorizationSource"] = json!("user_auto_entry_policy");
                        i.extra["policyVersion"] = json!(1);
                        if i.method == "finance.cashflow.create" {
                            i.category_id =
                                category(tx, &i.category_id).unwrap_or("category-unknown".into());
                            if i.category_id == "category-unknown"
                                && i.extra["kind"] != "income"
                                && i.amount.is_some()
                                && i.issue.is_none()
                            {
                                i.issue = Some("classification".into());
                            }
                        }
                        let id = random()?;
                        tx.execute("INSERT INTO message_items(id,batch_id,payload,issue,resolved) VALUES(?1,?2,?3,?4,?5)",params![id,batch,serde_json::to_string(&i).map_err(err)?,i.issue,i.issue.is_none()]).map_err(err)?;
                        if i.amount.is_some() && i.issue.as_deref() != Some("clarify_intent") {
                            let c = match authorize(tx, &id, &i) {
                                Ok(c) => c,
                                Err(code) => {
                                    tx.execute("UPDATE message_items SET issue='clarify_intent' WHERE id=?1",[&id]).map_err(err)?;
                                    out(
                                        tx,
                                        chat,
                                        &format!(
                                            "Cần làm rõ mã/tài khoản: {code}. Món {id}. Chưa ghi."
                                        ),
                                        Some(&id),
                                    )?;
                                    continue;
                                }
                            };
                            known_total += i
                                .amount
                                .as_deref()
                                .and_then(|v| v.parse::<i128>().ok())
                                .unwrap_or(0);
                            known_count += 1;
                            super::actions::status_message(
                                tx,
                                chat,
                                &id,
                                &c,
                                &format!(
                                    "Đã nhận {} {}đ; chờ đồng bộ vào Cadence. CMD {c}. Món {id}.",
                                    i.product,
                                    i.amount.as_deref().unwrap()
                                ),
                                now,
                            )?;
                        }
                        if i.issue.as_deref() == Some("awaiting_amount") {
                            out(
                                tx,
                                chat,
                                &format!("{} này bao nhiêu tiền? Món {id}", i.product),
                                Some(&id),
                            )?;
                        } else if i.issue.as_deref() == Some("clarify_intent") {
                            out(tx,chat,&format!("Cần làm rõ khoản đã chi và giá tổng/giá từng món. Chưa ghi. Món {id}"),Some(&id))?;
                        }
                    }
                    out(tx,chat,&format!("Batch {batch}: đã nhận {known_count} khoản đủ dữ liệu, tổng đã biết {known_total}đ; {unresolved_count} khoản cần làm rõ. Đây là trạng thái nhận tin, chưa phải số dư/chi thực tế trong sổ."),None)?;
                }
            }
        }
    }
    tx.execute("UPDATE telegram_updates SET processed=1 WHERE id=?1", [uid])
        .map_err(err)?;
    Ok(json!({"durable":true}))
}
pub fn rule_revision(tx: &Transaction) -> Result<i64> {
    tx.query_row("SELECT rule_revision FROM relay_meta WHERE id=1", [], |r| {
        r.get(0)
    })
    .map_err(err)
}
pub fn save_rule(tx: &Transaction, p: &Value) -> Result<Value> {
    let rev = rule_revision(tx)?;
    if p["ifRuleRevision"].as_i64() != Some(rev) {
        return Err("stale_rule_revision".into());
    }
    let cat = category(tx, s(p, "categoryId")?)?;
    let id = p["id"].as_str().map(str::to_owned).unwrap_or(random()?);
    let rule = Rule {
        id: id.clone(),
        pattern: normalize(s(p, "pattern")?),
        product: s(p, "product")?.into(),
        category_id: cat,
        revision: rev + 1,
        enabled: p["enabled"].as_bool().unwrap_or(true),
        source_answer_id: s(p, "sourceAnswerId")?.into(),
        scope: p["scope"].as_str().unwrap_or("exact").into(),
        conditions: p.get("conditions").cloned().unwrap_or(json!({})),
        priority: p["priority"]
            .as_i64()
            .and_then(|n| n.try_into().ok())
            .unwrap_or(0),
        effective_from: p["effectiveFrom"].as_i64().unwrap_or(0),
    };
    if rule.pattern.is_empty() {
        return Err("empty_pattern".into());
    }
    if !["exact", "contains"].contains(&rule.scope.as_str())
        || rule.effective_from < 0
        || !rule.conditions.is_object()
        || rule
            .conditions
            .as_object()
            .unwrap()
            .keys()
            .any(|k| !["minimum", "maximum"].contains(&k.as_str()))
    {
        return Err("invalid_rule_conditions".into());
    }
    for v in rule.conditions.as_object().unwrap().values() {
        if v.as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .is_none_or(|n| n < 0)
        {
            return Err("invalid_rule_conditions".into());
        }
    }
    let raw = serde_json::to_string(&rule).map_err(err)?;
    tx.execute("INSERT INTO personal_rules VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET pattern=excluded.pattern,payload=excluded.payload",params![id,rule.pattern,raw]).map_err(err)?;
    tx.execute(
        "INSERT INTO rule_versions(rule_id,revision,payload) VALUES(?1,?2,?3)",
        params![id, rev + 1, raw],
    )
    .map_err(err)?;
    tx.execute(
        "UPDATE relay_meta SET rule_revision=rule_revision+1 WHERE id=1",
        [],
    )
    .map_err(err)?;
    Ok(json!({"ruleRevision":rev+1,"rule":rule}))
}
pub fn tick(tx: &Transaction, now: i64) -> Result<Value> {
    let maintenance: bool = tx
        .query_row("SELECT maintenance FROM relay_meta", [], |r| r.get(0))
        .map_err(err)?;
    if maintenance {
        return Ok(json!({"maintenance":true}));
    }
    let local = chrono::DateTime::from_timestamp(now, 0).ok_or("invalid_date")?
        + chrono::Duration::hours(7);
    use chrono::Timelike;
    let date = business_date(now, local.hour() < 23).map_err(str::to_owned)?;
    let chat: Option<i64> = tx
        .query_row("SELECT chat_id FROM relay_meta WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let Some(chat) = chat else {
        return Ok(json!({"scheduled":false}));
    };
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM learning_jobs WHERE business_date=?1)",
            [&date],
            |r| r.get(0),
        )
        .map_err(err)?;
    if exists {
        return Ok(json!({"duplicate":true}));
    }
    let mut q=tx.prepare("SELECT id,payload FROM message_items WHERE issue IS NOT NULL AND resolved=0 AND json_extract(payload,'$.businessDate')<=?1 ORDER BY rowid").map_err(err)?;
    let items = q
        .query_map([&date], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    let sid = random()?;
    tx.execute(
        "INSERT INTO learning_sessions VALUES(?1,?2,?3,?4)",
        params![sid, date, json!(items).to_string(), now],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT INTO learning_jobs VALUES(?1,?2)",
        params![date, sid],
    )
    .map_err(err)?;
    for (id, _) in items {
        let i = item(tx, &id)?;
        let question = if i.issue.as_deref() == Some("clarify_intent") {
            format!("Review 23h · Món {id} vẫn cần làm rõ đã chi hay phủ định/dự định và giá tổng. Danh mục không xác nhận việc chi; chưa ghi tiền.")
        } else if i.issue.as_deref() == Some("awaiting_amount") {
            format!(
                "Review 23h · {} ngày {} vẫn chưa rõ giá. Món {id}; chưa ghi tiền.",
                i.product, i.business_date
            )
        } else {
            format!("Review 23h · {} · {} · {}đ. Đây là món gì, xếp mục nào? Reply tên món và danh mục. Mình sẽ nhớ; nếu chỉ lần này hãy nói rõ. Món {id}.",i.business_date,i.product,i.amount.as_deref().unwrap_or("chưa rõ"))
        };
        out(tx, chat, &question, Some(&id))?;
    }
    Ok(json!({"scheduled":true,"sessionId":sid}))
}
