use super::*;
fn category_check_rule(tx: &Transaction, r: &Rule) -> Result<()> {
    ingest::category(tx, &r.category_id)?;
    if r.pattern.is_empty()
        || r.id.is_empty()
        || !["exact", "contains"].contains(&r.scope.as_str())
        || !r.conditions.is_object()
    {
        return Err("invalid_rules".into());
    }
    Ok(())
}
pub fn enroll(tx: &Transaction, p: &Value) -> Result<Value> {
    let id = s(p, "deviceId")?;
    if id.is_empty() || id.len() > 100 {
        return Err("invalid_device".into());
    }
    let active: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM devices WHERE id=?1 AND revoked=0)",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if active {
        return Err("device_identity_in_use".into());
    }
    let secret = random()?;
    tx.execute("INSERT INTO devices(id,credential_hash,recovery_epoch,revoked) SELECT ?1,?2,recovery_epoch,0 FROM relay_meta WHERE id=1 ON CONFLICT(id) DO UPDATE SET credential_hash=excluded.credential_hash,recovery_epoch=excluded.recovery_epoch,revoked=0,checkpoint=NULL",params![id,hash(&secret)]).map_err(err)?;
    tx.execute(
        "UPDATE relay_meta SET writer_id=?1 WHERE id=1 AND writer_id IS NULL",
        [id],
    )
    .map_err(err)?;
    Ok(json!({"credential":secret,"deviceId":id}))
}
pub fn summary(tx: &Transaction) -> Result<Value> {
    let (raw, share): (Option<String>, bool) = tx
        .query_row(
            "SELECT summary,share_summary FROM relay_meta WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    let stored: Value = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let snapshot = if share { stored.clone() } else { Value::Null };
    let current_epoch: Option<String> = tx
        .query_row("SELECT database_epoch FROM relay_meta", [], |r| r.get(0))
        .map_err(err)?;
    let coverage = &stored["coverage"];
    let mut q = tx
        .prepare("SELECT id,status,receipt,sequence FROM commands ORDER BY sequence")
        .map_err(err)?;
    let rows = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    let not = rows
        .iter()
        .filter(|(_, s, _, _)| !["applied", "cancelled", "rejected"].contains(&s.as_str()))
        .count();
    let uncovered = rows
        .iter()
        .filter(|(id, status, _receipt, seq)| {
            status == "applied"
                && (!finance_input::coverage::covered(coverage, id, *seq)
                    || current_epoch.as_deref() != stored["snapshotKey"]["databaseEpoch"].as_str())
        })
        .count();
    Ok(
        json!({"snapshot":snapshot,"notApplied":not,"appliedButNotInSnapshot":uncovered,"summarySharing":share}),
    )
}
fn receipt(tx: &Transaction, key: &str, p: &Value) -> Result<Value> {
    let id = s(p, "commandId")?;
    let row: Option<(String, String, String, Option<String>, String)> = tx
        .query_row(
            "SELECT digest,permit_id,proof_hash,receipt,status FROM commands WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(err)?;
    let (d, permit, proof, old, status) = row.ok_or("unknown_permit")?;
    let recovery_matches:bool=tx.query_row("SELECT recovery_epoch=(SELECT recovery_epoch FROM relay_meta) FROM commands WHERE id=?1",[id],|r|r.get(0)).map_err(err)?;
    let permit_writer: Option<String> = tx
        .query_row("SELECT writer_id FROM commands WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let permitted_device = device(tx, key)
        .ok()
        .is_some_and(|d| Some(d.as_str()) == permit_writer.as_deref());
    if !permitted_device && (hash(key) != proof || !recovery_matches) {
        return Err("unauthorized".into());
    }
    if p["permitId"] != permit || p["payloadDigest"] != d {
        return Err("permit_mismatch".into());
    }
    if let Some(old) = old {
        if serde_json::from_str::<Value>(&old).map_err(err)? != *p {
            return Err("receipt_conflict".into());
        }
        return Ok(json!({"received":true}));
    }
    if status != "applying" {
        return Err("not_applying".into());
    }
    if !["applied", "needs_review", "rejected", "not_committed"].contains(&s(p, "status")?) {
        return Err("invalid_receipt".into());
    }
    let next = s(p, "status")?;
    if next == "not_committed" && p["quiesced"] != true {
        return Err("quiescence_required".into());
    }
    if next == "applied" {
        let epoch = s(p, "databaseEpoch")?;
        tx.execute(
            "UPDATE relay_meta SET database_epoch=COALESCE(database_epoch,?1) WHERE id=1",
            [epoch],
        )
        .map_err(err)?;
    }
    let cancelled: bool = tx
        .query_row(
            "SELECT cancel_requested FROM commands WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    let state = if next == "not_committed" {
        if cancelled {
            "cancelled"
        } else {
            "suspended"
        }
    } else {
        next
    };
    tx.execute(
        "UPDATE commands SET status=?1,receipt=?2 WHERE id=?3",
        params![state, p.to_string(), id],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT INTO receipts(command_id,digest,payload) VALUES(?1,?2,?3)",
        params![id, d, p.to_string()],
    )
    .map_err(err)?;
    let chat: Option<i64> = tx
        .query_row("SELECT chat_id FROM relay_meta WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    if let Some(chat) = chat {
        out(
            tx,
            chat,
            &format!(
                "CMD {id}: {}",
                if next == "applied" {
                    "Đã vào sổ Cadence; số dư cần snapshot mới phủ khoản này."
                } else {
                    "Cần xem lại trên Cadence."
                }
            ),
            None,
        )?;
        if next == "applied" && cancelled {
            let item: String = tx
                .query_row("SELECT item_id FROM commands WHERE id=?1", [id], |r| {
                    r.get(0)
                })
                .map_err(err)?;
            super::actions::preview_undo(tx, chat, &item, id, chrono::Utc::now().timestamp())?;
        }
    }
    Ok(json!({"received":true}))
}
pub fn dispatch(tx: &Transaction, action: &str, key: &str, p: Value, now: i64) -> Result<Value> {
    // A permit proof only permits receipt delivery after revocation, never another apply.
    if action == "receipts" {
        return receipt(tx, key, &p);
    }
    let dev = device(tx, key)?;
    if action == "lookups" || action == "lookups.result" {
        writer(tx, key)?;
        return super::lookups::dispatch(tx, action, &p);
    }
    if action == "sharing" {
        let active: bool = tx
            .query_row(
                "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                [&dev],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !active {
            return Err("active_writer_required".into());
        }
        let enabled = p["enabled"].as_bool().ok_or("invalid_parameters")?;
        tx.execute(
            "UPDATE relay_meta SET share_summary=?1,summary=NULL WHERE id=1",
            [enabled],
        )
        .map_err(err)?;
        return Ok(json!({"summarySharing":enabled,"snapshotCleared":true}));
    }
    if action == "reconcile-upload" {
        let owner: bool = tx
            .query_row(
                "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                [&dev],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !owner {
            return Err("active_writer_required".into());
        }
        return super::recovery::upload(tx, &p, now);
    }
    if action == "prepare-handoff" {
        let digest = s(&p, "ledgerDigest")?;
        if digest.len() != 64 {
            return Err("invalid_checkpoint".into());
        }
        tx.execute(
            "UPDATE devices SET checkpoint=?1 WHERE id=?2",
            params![p.to_string(), dev],
        )
        .map_err(err)?;
        return Ok(json!({"prepared":true,"ledgerDigest":digest}));
    }
    if action == "reconcile-recover" {
        let active: bool = tx
            .query_row(
                "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                [&dev],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !active {
            return Err("active_writer_required".into());
        }
        let paused: bool = tx
            .query_row("SELECT paused FROM relay_meta", [], |r| r.get(0))
            .map_err(err)?;
        if !paused {
            return Err("pause_before_recovery".into());
        }
        let epoch = s(&p, "databaseEpoch")?;
        let ids = p["commands"].as_array().ok_or("invalid_commands")?;
        let mut seen = std::collections::BTreeSet::new();
        let mut rows = vec![];
        for requested in ids {
            let id = s(requested, "commandId")?;
            if !seen.insert(id) {
                continue;
            }
            let (raw, old, digest): (String, String, String) = tx
                .query_row(
                    "SELECT payload,COALESCE(receipt,'{}'),digest FROM commands WHERE id=?1 AND (status='applied' OR (status IN ('applying','queued','leased','suspended') AND ?2) OR (status='needs_review' AND EXISTS(SELECT 1 FROM receipts r WHERE r.command_id=commands.id AND json_extract(r.payload,'$.status')='applied')))",
                    params![id,p["acknowledgeOldWriterStopped"]==true],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(err)?;
            if requested["payloadDigest"] != digest
                || serde_json::from_str::<Value>(&old).map_err(err)?["databaseEpoch"] == epoch
            {
                return Err("recovery_conflict".into());
            }
            let permit = random()?;
            let proof = random()?;
            tx.execute("UPDATE commands SET status='applying',permit_id=?1,proof_hash=?2,receipt=NULL,writer_id=?3,writer_epoch=(SELECT writer_epoch FROM relay_meta),recovery_epoch=(SELECT recovery_epoch FROM relay_meta) WHERE id=?4",params![permit,hash(&proof),dev,id]).map_err(err)?;
            tx.execute(
                "INSERT INTO command_attempts(command_id,action,created_at) VALUES(?1,?2,?3)",
                params![id, format!("explicit_restore_recovery:{epoch}"), now],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT OR REPLACE INTO permit_scopes VALUES(?1,?2,?3)",
                params![id, permit, epoch],
            )
            .map_err(err)?;
            rows.push(json!({"command":serde_json::from_str::<Value>(&raw).map_err(err)?,"permit":{"commandId":id,"payloadDigest":digest,"permitId":permit,"receiptCredential":proof}}));
        }
        return Ok(json!({"commands":rows}));
    }
    if action == "recover" {
        let active: bool = tx
            .query_row(
                "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                [&dev],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !active {
            return Err("active_writer_required".into());
        }
        let mut q=tx.prepare("SELECT payload,permit_id,digest FROM commands WHERE status='applying' AND (writer_id=?1 OR (SELECT maintenance FROM relay_meta)) ORDER BY sequence").map_err(err)?;
        let rows=q.query_map([&dev],|r|{let cmd:Value=serde_json::from_str(&r.get::<_,String>(0)?).unwrap_or(Value::Null);Ok(json!({"permit":{"commandId":cmd["commandId"],"permitId":r.get::<_,String>(1)?,"payloadDigest":r.get::<_,String>(2)?,"sameWriter":true},"command":cmd}))}).map_err(err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(err)?;
        let mut rows = rows;
        for row in &mut rows {
            let epoch: Option<String> = tx
                .query_row(
                    "SELECT database_epoch FROM permit_scopes WHERE command_id=?1",
                    [s(&row["command"], "commandId")?],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            row["permit"]["databaseEpoch"] = json!(epoch);
            row["permit"]["writerMatches"] = json!(tx
                .query_row(
                    "SELECT writer_id=?1 FROM commands WHERE id=?2",
                    params![dev, s(&row["command"], "commandId")?],
                    |r| r.get::<_, bool>(0)
                )
                .map_err(err)?);
        }
        return Ok(json!({"commands":rows}));
    }
    if action == "reconcile-finish" || action == "resume" {
        let required: Option<String> = tx
            .query_row(
                "SELECT ledger_digest FROM handoff_requirements WHERE id=1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if required
            .as_deref()
            .is_some_and(|d| p["ledgerDigest"].as_str() != Some(d))
        {
            return Err("target_ledger_checkpoint_required".into());
        }
        let owner: bool = tx
            .query_row(
                "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                [&dev],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !owner {
            return Err("active_writer_required".into());
        }
        let pending: i64 = tx
            .query_row(
                "SELECT count(*) FROM commands WHERE status='applying'",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        if pending != 0 {
            return Err("reconciliation_incomplete".into());
        }
        let coverage = &p["coverage"];
        if !finance_input::coverage::valid(coverage) {
            return Err("coverage_required".into());
        }
        let mut q = tx
            .prepare(
                "SELECT r.command_id,c.sequence FROM receipts r JOIN commands c ON c.id=r.command_id WHERE json_extract(r.payload,'$.status')='applied'",
            )
            .map_err(err)?;
        for row in q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(err)?
        {
            let (id, seq) = row.map_err(err)?;
            if !finance_input::coverage::covered(coverage, &id, seq) {
                return Err("reconciliation_incomplete".into());
            }
        }
        tx.execute(
            "UPDATE relay_meta SET database_epoch=?1,paused=0,maintenance=0,summary=NULL WHERE id=1",
            [s(&p, "databaseEpoch")?],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE commands SET status='queued' WHERE status='suspended'",
            [],
        )
        .map_err(err)?;
        tx.execute("DELETE FROM handoff_requirements", [])
            .map_err(err)?;
        return Ok(json!({"reconciled":true}));
    }
    match action {
        "pairings" => {
            let count: i64 = tx
                .query_row(
                    "SELECT count(*) FROM pairing_challenges WHERE expires>=?1",
                    [now],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if count >= 5 {
                return Err("pairing_rate_limited".into());
            }
            let ch = random()?;
            tx.execute(
                "INSERT INTO pairing_challenges VALUES(?1,?2,0)",
                params![hash(&ch), now + 600],
            )
            .map_err(err)?;
            Ok(json!({"challenge":ch,"expiresAt":now+600}))
        }
        "approve" => {
            let n=tx.execute("UPDATE relay_meta SET user_id=candidate_user,chat_id=candidate_chat,binding_generation=binding_generation+1,candidate_user=NULL,candidate_chat=NULL WHERE id=1 AND candidate_user=?1 AND candidate_chat=?2",params![p["userId"].as_i64(),p["chatId"].as_i64()]).map_err(err)?;
            if n != 1 {
                return Err("candidate_mismatch".into());
            }
            Ok(json!({"approved":true}))
        }
        "catalog" => {
            writer(tx, key)?;
            tx.execute(
                "UPDATE relay_meta SET catalog=?1 WHERE id=1",
                [p.to_string()],
            )
            .map_err(err)?;
            Ok(json!({"saved":true}))
        }
        "status" => {
            let mut v = summary(tx)?;
            for (field, sql) in [
                (
                    "queued",
                    "SELECT count(*) FROM commands WHERE status='queued'",
                ),
                (
                    "applying",
                    "SELECT count(*) FROM commands WHERE status='applying'",
                ),
                (
                    "needsReview",
                    "SELECT count(*) FROM commands WHERE status='needs_review'",
                ),
                ("learningJobs", "SELECT count(*) FROM learning_jobs"),
            ] {
                v[field] = json!(tx.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(err)?);
            }
            let x:Value=tx.query_row("SELECT candidate_user,candidate_chat,paused,database_epoch,writer_epoch,recovery_epoch,user_id,writer_id FROM relay_meta WHERE id=1",[],|r|Ok(json!({"candidateUserId":r.get::<_,Option<i64>>(0)?,"candidateChatId":r.get::<_,Option<i64>>(1)?,"paused":r.get::<_,bool>(2)?,"databaseEpoch":r.get::<_,Option<String>>(3)?,"writerEpoch":r.get::<_,i64>(4)?,"recoveryEpoch":r.get::<_,String>(5)?,"pairedUserId":r.get::<_,Option<i64>>(6)?,"writerId":r.get::<_,Option<String>>(7)?}))).map_err(err)?;
            v.as_object_mut()
                .unwrap()
                .extend(x.as_object().unwrap().clone());
            Ok(v)
        }
        "items" => {
            let mut q=tx.prepare("SELECT id,payload,issue,command_id,version FROM message_items ORDER BY rowid DESC LIMIT 100 OFFSET ?1").map_err(err)?;
            let items=q.query_map([p["offset"].as_i64().unwrap_or(0).max(0)],|r|Ok(json!({"id":r.get::<_,String>(0)?,"item":serde_json::from_str::<Value>(&r.get::<_,String>(1)?).unwrap_or(Value::Null),"issue":r.get::<_,Option<String>>(2)?,"commandId":r.get::<_,Option<String>>(3)?,"version":r.get::<_,i64>(4)?}))).map_err(err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(err)?;
            Ok(json!({"items":items}))
        }
        "commands" => {
            let mut q=tx.prepare("SELECT id,status,digest,cancel_requested FROM commands ORDER BY sequence LIMIT 100 OFFSET ?1").map_err(err)?;
            let rows=q.query_map([p["offset"].as_i64().unwrap_or(0).max(0)],|r|Ok(json!({"commandId":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,"payloadDigest":r.get::<_,String>(2)?,"cancelRequested":r.get::<_,bool>(3)?}))).map_err(err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(err)?;
            Ok(json!({"commands":rows}))
        }
        "answer" => ingest::answer(tx, &p),
        "rules.get" => {
            Ok(json!({"ruleRevision":ingest::rule_revision(tx)?,"rules":ingest::read_rules(tx)?}))
        }
        "rules.put" => {
            writer(tx, key)?;
            ingest::save_rule(tx, &p)
        }
        "rules.reconcile" => {
            let active: bool = tx
                .query_row(
                    "SELECT COALESCE(writer_id=?1,0) AND paused FROM relay_meta",
                    [&dev],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !active {
                return Err("paused_writer_required".into());
            }
            let revision = ingest::rule_revision(tx)?;
            if p["ifRuleRevision"] != revision {
                return Err("stale_rule_revision".into());
            }
            let previous = json!({"ruleRevision":revision,"rules":ingest::read_rules(tx)?});
            let restored = &p["mirror"];
            let rows: Vec<Rule> =
                serde_json::from_value(restored["rules"].clone()).map_err(|_| "invalid_rules")?;
            let next = revision.max(restored["ruleRevision"].as_i64().ok_or("invalid_rules")?) + 1;
            tx.execute("DELETE FROM personal_rules", []).map_err(err)?;
            for mut rule in rows {
                category_check_rule(tx, &rule)?;
                rule.revision = next;
                let raw = serde_json::to_string(&rule).map_err(err)?;
                tx.execute(
                    "INSERT INTO personal_rules VALUES(?1,?2,?3)",
                    params![rule.id, rule.pattern, raw],
                )
                .map_err(err)?;
                tx.execute(
                    "INSERT INTO rule_versions(rule_id,revision,payload) VALUES(?1,?2,?3)",
                    params![rule.id, next, raw],
                )
                .map_err(err)?;
            }
            tx.execute("UPDATE relay_meta SET rule_revision=?1", [next])
                .map_err(err)?;
            tx.execute(
                "INSERT INTO rule_reconciliations(previous,restored,created_at) VALUES(?1,?2,?3)",
                params![previous.to_string(), restored.to_string(), now],
            )
            .map_err(err)?;
            Ok(json!({"ruleRevision":next,"rules":ingest::read_rules(tx)?}))
        }
        "claim" => {
            writer(tx, key)?;
            tx.execute("UPDATE commands SET status='queued',lease_id=NULL WHERE status='leased' AND lease_until<?1",[now]).map_err(err)?;
            let mut q=tx.prepare("SELECT c.id,c.payload FROM commands c WHERE status='queued' AND (depends_on IS NULL OR EXISTS(SELECT 1 FROM commands d WHERE d.id=c.depends_on AND d.status='applied')) ORDER BY sequence LIMIT 20").map_err(err)?;
            let rows = q
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            let mut commands = vec![];
            for (id, raw) in rows {
                let lease = random()?;
                tx.execute("UPDATE commands SET status='leased',lease_id=?1,lease_until=?2,writer_id=?3,writer_epoch=(SELECT writer_epoch FROM relay_meta),recovery_epoch=(SELECT recovery_epoch FROM relay_meta) WHERE id=?4",params![lease,now+60,dev,id]).map_err(err)?;
                let (we, re): (i64, String) = tx
                    .query_row(
                        "SELECT writer_epoch,recovery_epoch FROM relay_meta",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(err)?;
                commands.push(json!({"command":serde_json::from_str::<Value>(&raw).map_err(err)?,"leaseId":lease,"writerEpoch":we,"recoveryEpoch":re}));
            }
            Ok(json!({"commands":commands}))
        }
        "begin-apply" => {
            writer(tx, key)?;
            let c: Command = serde_json::from_value(p["command"].clone()).map_err(err)?;
            c.validate().map_err(str::to_owned)?;
            let permit = random()?;
            let proof = random()?;
            let n=tx.execute("UPDATE commands SET status='applying',permit_id=?1,proof_hash=?2,receipt=NULL WHERE id=?3 AND digest=?4 AND status='leased' AND lease_id=?5 AND lease_until>=?6 AND writer_id=?7 AND writer_epoch=?8 AND recovery_epoch=?9 AND writer_epoch=(SELECT writer_epoch FROM relay_meta) AND recovery_epoch=(SELECT recovery_epoch FROM relay_meta)",params![permit,hash(&proof),c.command_id,c.payload_digest,s(&p,"leaseId")?,now,dev,p["writerEpoch"].as_i64(),s(&p,"recoveryEpoch")?]).map_err(err)?;
            if n != 1 {
                return Err("begin_apply_cas_lost".into());
            }
            tx.execute(
                "INSERT OR REPLACE INTO permit_scopes VALUES(?1,?2,?3)",
                params![
                    c.command_id,
                    permit,
                    p["databaseEpoch"].as_str().unwrap_or("")
                ],
            )
            .map_err(err)?;
            Ok(
                json!({"commandId":c.command_id,"payloadDigest":c.payload_digest,"permitId":permit,"receiptCredential":proof}),
            )
        }
        "cancel" => {
            let id = s(&p, "commandId")?;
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
            Ok(
                json!({"status":if status=="applying"{"cancel_requested"}else if status=="applied"{"undo_requires_preview"}else{&status}}),
            )
        }
        "amend" => {
            let id = s(&p, "itemId")?;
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
                json!({"sourceItemId":id,"amount":amount(s(&p,"amount")?).map_err(str::to_owned)?,"reason":"Telegram item amendment"}),
                &i.business_date,
                Some(original),
            )?;
            Ok(json!({"commandId":cid}))
        }
        "summary" => {
            writer(tx, key)?;
            let epoch = s(&p["snapshotKey"], "databaseEpoch")?;
            let old: Option<String> = tx
                .query_row("SELECT database_epoch FROM relay_meta", [], |r| r.get(0))
                .map_err(err)?;
            if old.as_deref().is_some_and(|e| e != epoch) {
                return Err("epoch_reconcile_required".into());
            }
            if !finance_input::coverage::valid(&p["coverage"]) {
                return Err("coverage_required".into());
            }
            tx.execute(
                "UPDATE relay_meta SET summary=?1,database_epoch=?2,share_summary=?3 WHERE id=1",
                params![
                    p.to_string(),
                    epoch,
                    p["shareSummary"].as_bool().unwrap_or(false)
                ],
            )
            .map_err(err)?;
            Ok(json!({"saved":true}))
        }
        "summary.get" => summary(tx),
        "pause" | "disconnect" | "quiesce" => {
            let owner: bool = tx
                .query_row(
                    "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                    [&dev],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !owner {
                return Err("active_writer_required".into());
            }
            tx.execute(
                "UPDATE relay_meta SET paused=1,checkpoint=NULL WHERE id=1",
                [],
            )
            .map_err(err)?;
            tx.execute(
                "UPDATE commands SET status='suspended' WHERE status IN ('queued','leased')",
                [],
            )
            .map_err(err)?;
            let applying: i64 = tx
                .query_row(
                    "SELECT count(*) FROM commands WHERE status='applying'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if action == "quiesce" && applying == 0 {
                tx.execute(
                    "UPDATE relay_meta SET checkpoint=?1 WHERE id=1",
                    [p.to_string()],
                )
                .map_err(err)?;
            }
            if action == "disconnect" {
                tx.execute("UPDATE devices SET revoked=1 WHERE id=?1", [&dev])
                    .map_err(err)?;
                tx.execute("UPDATE relay_meta SET binding_generation=binding_generation+1,user_id=NULL,chat_id=NULL WHERE id=1",[]).map_err(err)?;
                tx.execute("UPDATE pairing_challenges SET used=1", [])
                    .map_err(err)?;
            }
            Ok(json!({"paused":true,"applying":applying,"quiesced":applying==0}))
        }
        "reconcile" => {
            let after = p["afterWatermark"].as_i64().unwrap_or(0).max(0);
            let mut q=tx.prepare("SELECT watermark,payload FROM receipts WHERE watermark>?1 ORDER BY watermark LIMIT 100").map_err(err)?;
            let rows = q
                .query_map([after], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            Ok(
                json!({"receipts":rows.iter().map(|(w,r)|json!({"watermark":w,"receipt":serde_json::from_str::<Value>(r).unwrap_or(Value::Null)})).collect::<Vec<_>>(),"nextWatermark":rows.last().map(|x|x.0).unwrap_or(after)}),
            )
        }
        "handoff" => {
            let owner: bool = tx
                .query_row(
                    "SELECT COALESCE(writer_id=?1,0) FROM relay_meta",
                    [&dev],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !owner {
                return Err("active_writer_required".into());
            }
            let(check,applying):(Option<String>,i64)=tx.query_row("SELECT checkpoint,(SELECT count(*) FROM commands WHERE status='applying') FROM relay_meta WHERE id=1",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
            if check.is_none()
                || applying != 0
                || p["ledgerCheckpoint"]
                    != serde_json::from_str::<Value>(&check.unwrap()).map_err(err)?
            {
                return Err("quiesce_and_ledger_checkpoint_required".into());
            }
            let target = s(&p, "deviceId")?;
            let prepared: Option<String> = tx
                .query_row(
                    "SELECT checkpoint FROM devices WHERE id=?1",
                    [target],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
                .flatten();
            if prepared
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| v["ledgerDigest"].as_str().map(str::to_owned))
                != p["ledgerCheckpoint"]["ledgerDigest"]
                    .as_str()
                    .map(str::to_owned)
                || p["ledgerCheckpoint"]["ledgerDigest"].as_str().is_none()
            {
                return Err("target_ledger_checkpoint_required".into());
            }
            let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM devices WHERE id=?1 AND revoked=0 AND recovery_epoch=(SELECT recovery_epoch FROM relay_meta))",[target],|r|r.get(0)).map_err(err)?;
            if !valid {
                return Err("enroll_target_first".into());
            }
            tx.execute("INSERT INTO handoff_requirements VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET ledger_digest=excluded.ledger_digest",[p["ledgerCheckpoint"]["ledgerDigest"].as_str().ok_or("invalid_checkpoint")?]).map_err(err)?;
            tx.execute("UPDATE relay_meta SET writer_id=?1,writer_epoch=writer_epoch+1,checkpoint=NULL,paused=1 WHERE id=1",[target]).map_err(err)?;
            Ok(json!({"handedOff":true,"requiresReconcile":true}))
        }
        _ => Err("unsupported_method".into()),
    }
}
