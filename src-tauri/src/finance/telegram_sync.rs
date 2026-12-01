use super::relay_client::{failure, RelayClient};
use super::*;
use finance_input::Command;
use rusqlite::{params as sql, Connection, Transaction};

fn client(service: &FinanceService) -> Result<RelayClient, FinanceError> {
    let db = service
        .database
        .lock()
        .map_err(|_| failure("storage_error"))?;
    let endpoint: String =
        db.connection
            .query_row("SELECT endpoint FROM relay_state WHERE id=1", [], |r| {
                r.get(0)
            })?;
    drop(db);
    let key = service
        .secrets
        .get("relay-device")?
        .ok_or_else(|| failure("credential_required"))?;
    RelayClient::new(&endpoint, key)
}
pub fn action(service: &FinanceService, action: &str, p: Value) -> Result<Value, FinanceError> {
    if action == "saveMarketKey" {
        let key = p["key"].as_str().ok_or_else(|| failure("invalid_params"))?;
        if key.len() > 256 || key.contains(['\r', '\n']) {
            return Err(failure("invalid_params"));
        }
        if key.is_empty() {
            service.secrets.remove("coingecko")?
        } else {
            service.secrets.put("coingecko", key)?
        }
        return Ok(json!({"configured":!key.is_empty()}));
    }
    if action == "configure" {
        let endpoint = super::relay_client::origin(
            p["endpoint"]
                .as_str()
                .ok_or_else(|| failure("invalid_endpoint"))?,
        )?;
        let bootstrap = p["bootstrap"]
            .as_str()
            .ok_or_else(|| failure("credential_required"))?;
        let display_name = p["deviceId"]
            .as_str()
            .ok_or_else(|| failure("invalid_params"))?;
        let device = if let Some(id) = service.secrets.get("installation-id")? {
            id
        } else {
            let id = storage::new_epoch()?;
            service.secrets.put("installation-id", &id)?;
            id
        };
        {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            let old = status(&db.connection)?;
            if old["enabled"] == true && old["endpoint"] != endpoint {
                return Err(FinanceError::new(
                    "disconnect_required",
                    "Disconnect and drain the current relay before changing endpoints.",
                ));
            }
        }
        if let Some(existing) = service.secrets.get("relay-device")? {
            if RelayClient::new(&endpoint, existing)?
                .call("GET", "status", json!({}))
                .is_ok()
            {
                let db = service
                    .database
                    .lock()
                    .map_err(|_| failure("storage_error"))?;
                if status(&db.connection)?["endpoint"] == endpoint {
                    return status(&db.connection);
                }
            }
        }
        let remote = RelayClient::new(&endpoint, bootstrap.into())?.call(
            "POST",
            "enroll",
            json!({"deviceId":device,"displayName":display_name}),
        )?;
        service.secrets.put(
            "relay-device",
            remote["credential"]
                .as_str()
                .ok_or_else(|| failure("relay_invalid_response"))?,
        )?;
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        db.connection.execute("UPDATE relay_state SET endpoint=?1,device_id=?2,enabled=1,paused=1,reconcile_required=1,error_code=NULL WHERE id=1",sql![endpoint,device])?;
        return status(&db.connection);
    }
    let c = client(service)?;
    match action {
        "pair" => c.call("POST", "pairings", json!({})),
        "approve" => c.call("POST", "pairings/approve", p),
        "status" => {
            let remote = c.call("GET", "status", json!({}))?;
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            db.connection.execute(
                "UPDATE relay_state SET remote_status=?1 WHERE id=1",
                [remote.to_string()],
            )?;
            status(&db.connection)
        }
        "pause" | "disconnect" | "quiesce" => {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            db.connection.execute(
                "UPDATE relay_state SET paused=1,reconcile_required=1 WHERE id=1",
                [],
            )?;
            if action == "quiesce" {
                db.connection
                    .execute("UPDATE market_config SET auto_prices=0 WHERE id=1", [])?;
            }
            let checkpoint = json!({"databaseEpoch":storage::metadata(&db.connection)?.database_epoch,"financeRevision":storage::metadata(&db.connection)?.finance_revision,"coverage":coverage(&db.connection)?,"ledgerDigest":ledger_digest(&db.connection)?});
            drop(db);
            flush(service, &c)?;
            let mut result = c.call(
                "POST",
                if action == "quiesce" {
                    "writer/quiesce"
                } else {
                    action
                },
                checkpoint.clone(),
            )?;
            if action == "quiesce" {
                result["ledgerCheckpoint"] = checkpoint;
            }
            if action == "disconnect" {
                let db = service
                    .database
                    .lock()
                    .map_err(|_| failure("storage_error"))?;
                db.connection
                    .execute("UPDATE relay_state SET enabled=0 WHERE id=1", [])?;
            }
            Ok(result)
        }
        "share" => {
            let enabled = p["enabled"]
                .as_bool()
                .ok_or_else(|| failure("invalid_params"))?;
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            db.connection.execute(
                "UPDATE relay_state SET share_summary=?1,sharing_pending=1 WHERE id=1",
                [enabled],
            )?;
            drop(db);
            sync_sharing(service, &c)?;
            Ok(json!({"shareSummary":enabled}))
        }
        "reconcileRules" => {
            let remote = c.call("GET", "rules", json!({}))?;
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            let raw: String =
                db.connection
                    .query_row("SELECT rule_mirror FROM relay_state", [], |r| r.get(0))?;
            let mirror: Value = serde_json::from_str(&raw).map_err(|_| failure("data_corrupt"))?;
            drop(db);
            if p["ifRuleRevision"] != remote["ruleRevision"] {
                return Err(failure("stale_rule_revision"));
            }
            let selected = if p["choice"] == "local" {
                c.call(
                    "POST",
                    "rules/reconcile",
                    json!({"ifRuleRevision":remote["ruleRevision"],"mirror":mirror}),
                )?
            } else if p["choice"] == "cloud" {
                remote
            } else {
                return Err(failure("invalid_parameters"));
            };
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            let tx = db.connection.unchecked_transaction()?;
            tx.execute("INSERT INTO relay_reconciliation_log(operation,payload) VALUES('rule_mirror_reconcile',?1)",[json!({"previous":mirror,"selected":selected,"choice":p["choice"]}).to_string()])?;
            tx.execute(
                "UPDATE relay_state SET rule_mirror=?1",
                [selected.to_string()],
            )?;
            tx.commit()?;
            Ok(selected)
        }
        "rules" => c.call("GET", "rules", json!({})),
        "saveRule" => c.call("PUT", "rules", p),
        "answer" => c.call("POST", "items/answer", p),
        "amend" => c.call("POST", "items/amend", p),
        "cancel" => c.call("POST", "commands/cancel", p),
        "handoff" => {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            if p["ledgerCheckpoint"]["ledgerDigest"] != ledger_digest(&db.connection)? {
                return Err(failure("stale_snapshot"));
            }
            db.connection.execute(
                "UPDATE relay_state SET writer_fenced=1,paused=1,reconcile_required=1 WHERE id=1",
                [],
            )?;
            drop(db);
            c.call("POST", "writer/handoff", p)
        }
        "prepareHandoff" => {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            let digest = ledger_digest(&db.connection)?;
            drop(db);
            c.call(
                "POST",
                "writer/prepare-handoff",
                json!({"ledgerDigest":digest}),
            )
        }
        "sync" => {
            cycle_inner(service)?;
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            status(&db.connection)
        }
        "reconcilePreview" => reconcile(service, &c, false, p),
        "uploadRecoveryReceipts" => {
            let preview = reconcile(service, &c, false, json!({}))?;
            if preview["previewToken"] != p["previewToken"] {
                return Err(failure("stale_snapshot"));
            }
            let epoch = preview["databaseEpoch"]
                .as_str()
                .ok_or_else(|| failure("relay_invalid_response"))?;
            let mut uploaded = 0;
            for entry in preview["missingCloudCommands"]
                .as_array()
                .ok_or_else(|| failure("relay_invalid_response"))?
            {
                let id = entry["commandId"]
                    .as_str()
                    .ok_or_else(|| failure("relay_invalid_response"))?;
                let (raw, receipt) = {
                    let db = service
                        .database
                        .lock()
                        .map_err(|_| failure("storage_error"))?;
                    db.connection.query_row(
                        "SELECT command,payload FROM remote_command_receipts WHERE command_id=?1",
                        [id],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )?
                };
                let command: Value =
                    serde_json::from_str(&raw).map_err(|_| failure("data_corrupt"))?;
                let mut receipt: Value =
                    serde_json::from_str(&receipt).map_err(|_| failure("data_corrupt"))?;
                receipt["databaseEpoch"] = json!(epoch);
                c.call(
                    "POST",
                    "sync/reconcile-upload",
                    json!({"command":command,"receipt":receipt,"databaseEpoch":epoch}),
                )?;
                let db = service
                    .database
                    .lock()
                    .map_err(|_| failure("storage_error"))?;
                let tx = db.connection.unchecked_transaction()?;
                tx.execute("DELETE FROM sync_outbox WHERE command_id=?1", [id])?;
                tx.execute("INSERT INTO relay_reconciliation_log(operation,payload) VALUES('cloud_receipt_recovery',?1)",[json!({"commandId":id,"databaseEpoch":epoch}).to_string()])?;
                tx.commit()?;
                uploaded += 1;
            }
            Ok(json!({"uploaded":uploaded,"syncStillPaused":true}))
        }
        "resume" => reconcile(service, &c, true, p),
        "recoverMissing" | "recoverUnknown" => {
            let preview = reconcile(service, &c, false, json!({}))?;
            if preview["previewToken"] != p["previewToken"] {
                return Err(failure("stale_snapshot"));
            }
            if action == "recoverUnknown" && p["acknowledgeOldWriterStopped"] != true {
                return Err(failure("quiescence_required"));
            }
            let rows=c.call("POST","sync/reconcile-recover",json!({"databaseEpoch":preview["databaseEpoch"],"commands":if action=="recoverUnknown"{&preview["unknownPermits"]}else{&preview["missingAppliedCommands"]},"acknowledgeOldWriterStopped":p["acknowledgeOldWriterStopped"]==true}))?;
            let mut rows = rows["commands"]
                .as_array()
                .cloned()
                .ok_or_else(|| failure("relay_invalid_response"))?;
            rows.sort_by_key(|r| r["command"]["authorizedSequence"].as_i64().unwrap_or(0));
            let epoch = preview["databaseEpoch"]
                .as_str()
                .ok_or_else(|| failure("relay_invalid_response"))?;
            let mut results = vec![];
            for row in rows {
                let command: Command = params(row["command"].clone())?;
                prepare(service, &command, &row["permit"], epoch)?;
                results.push(apply_mode(service, &command, true)?);
            }
            flush(service, &c)?;
            Ok(json!({"recovered":results,"syncStillPaused":true}))
        }
        _ => Err(failure("unsupported")),
    }
}
fn rules_conflict(local: &Value, remote: &Value) -> bool {
    let l = local["ruleRevision"].as_i64().unwrap_or(0);
    let r = remote["ruleRevision"].as_i64().unwrap_or(0);
    l > r || (l == r && l > 0 && local["rules"] != remote["rules"])
}
fn covered_ids(c: &Connection) -> Result<Vec<String>, FinanceError> {
    let mut q = c.prepare(
        "SELECT command_id FROM remote_command_receipts WHERE json_extract(payload,'$.status')='applied' ORDER BY command_id",
    )?;
    let rows = q
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
fn ledger_digest(c: &Connection) -> Result<String, FinanceError> {
    let out = exchange::export(c, json!({"format":"json"}))?;
    let mut archive: Value = serde_json::from_str(
        out["content"]
            .as_str()
            .ok_or_else(|| failure("data_corrupt"))?,
    )
    .map_err(|_| failure("data_corrupt"))?;
    let tables = archive["tables"]
        .as_object_mut()
        .ok_or_else(|| failure("data_corrupt"))?;
    tables.remove("market_config");
    Ok(finance_input::digest(&json!(tables)))
}
fn coverage(c: &Connection) -> Result<Value, FinanceError> {
    let mut q=c.prepare("SELECT json_extract(payload,'$.authorizedSequence') FROM remote_command_receipts WHERE json_extract(payload,'$.status')='applied'")?;
    let seq = q
        .query_map([], |r| Ok(r.get::<_, Option<i64>>(0)?.unwrap_or(0)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!(finance_input::coverage::Coverage::from_sequences(
        seq
    )))
}
fn reconcile(
    service: &FinanceService,
    c: &RelayClient,
    finish: bool,
    p: Value,
) -> Result<Value, FinanceError> {
    c.call("POST", "pause", json!({}))?;
    let db = service
        .database
        .lock()
        .map_err(|_| failure("storage_error"))?;
    db.connection.execute(
        "UPDATE relay_state SET paused=1,reconcile_required=1 WHERE id=1",
        [],
    )?;
    let meta = storage::metadata(&db.connection)?;
    let known = covered_ids(&db.connection)?;
    drop(db);
    let _ = flush(service, c);
    let mut watermark = 0;
    let mut missing_by_id = std::collections::BTreeMap::new();
    let recovery = c.call("POST", "sync/recover", json!({}))?;
    let mut unknown = vec![];
    for row in recovery["commands"]
        .as_array()
        .ok_or_else(|| failure("relay_invalid_response"))?
    {
        let command: Command = params(row["command"].clone())?;
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        let receipt: Option<String> = db
            .connection
            .query_row(
                "SELECT payload FROM remote_command_receipts WHERE command_id=?1",
                [&command.command_id],
                |r| r.get(0),
            )
            .optional()?;
        drop(db);
        if let Some(raw) = receipt {
            let mut receipt: Value =
                serde_json::from_str(&raw).map_err(|_| failure("data_corrupt"))?;
            receipt["databaseEpoch"] = json!(meta.database_epoch);
            c.call(
                "POST",
                "sync/reconcile-upload",
                json!({"command":command,"receipt":receipt,"databaseEpoch":meta.database_epoch}),
            )?;
        } else if row["permit"]["databaseEpoch"] == meta.database_epoch
            && row["permit"]["writerMatches"] == true
        {
            c.call("POST","sync/receipts",json!({"commandId":command.command_id,"permitId":row["permit"]["permitId"],"payloadDigest":command.payload_digest,"databaseEpoch":meta.database_epoch,"status":"not_committed","quiesced":true}))?;
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            db.connection.execute(
                "DELETE FROM remote_command_permits WHERE command_id=?1 AND status='permitted'",
                [&command.command_id],
            )?;
        } else {
            unknown.push(json!({"commandId":command.command_id,"payloadDigest":command.payload_digest,"permitEpoch":row["permit"]["databaseEpoch"]}));
        }
    }
    let mut remote_receipts = std::collections::BTreeMap::new();
    loop {
        let page = c.call(
            "POST",
            "sync/reconcile",
            json!({"afterWatermark":watermark}),
        )?;
        let rows = page["receipts"]
            .as_array()
            .ok_or_else(|| failure("relay_invalid_response"))?;
        for row in rows {
            let r = &row["receipt"];
            if r["status"] == "not_committed" && r["databaseEpoch"] == meta.database_epoch {
                let db = service
                    .database
                    .lock()
                    .map_err(|_| failure("storage_error"))?;
                db.connection.execute("DELETE FROM remote_command_permits WHERE command_id=?1 AND permit_id=?2 AND status='permitted'",sql![r["commandId"].as_str(),r["permitId"].as_str()])?;
            }
            if let Some(id) = r["commandId"].as_str() {
                remote_receipts.insert(id.to_owned(), r.clone());
            }
            if r["status"] == "applied"
                && !known
                    .iter()
                    .any(|id| Some(id.as_str()) == r["commandId"].as_str())
            {
                let id = r["commandId"]
                    .as_str()
                    .ok_or_else(|| failure("relay_invalid_response"))?
                    .to_owned();
                if let Some(old) = missing_by_id.insert(id, r.clone()) {
                    if old["payloadDigest"] != r["payloadDigest"] {
                        return Err(failure("receipt_conflict"));
                    }
                }
            }
        }
        let next = page["nextWatermark"]
            .as_i64()
            .ok_or_else(|| failure("relay_invalid_response"))?;
        if next == watermark || rows.len() < 100 {
            break;
        }
        watermark = next;
    }
    let missing: Vec<Value> = missing_by_id.into_values().collect();
    let missing_cloud = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        let mut q=db.connection.prepare("SELECT command_id,digest,payload FROM remote_command_receipts ORDER BY json_extract(payload,'$.authorizedSequence')")?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().filter(|(id,digest,raw)|{let local:Value=serde_json::from_str(raw).unwrap_or(Value::Null);remote_receipts.get(id).is_none_or(|remote|remote["payloadDigest"]!=*digest||(local["status"]=="applied"&&(remote["status"]!="applied"||remote["entityId"]!=local["entityId"])))}).map(|(id,digest,raw)|json!({"commandId":id,"payloadDigest":digest,"status":serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null)["status"]})).collect::<Vec<_>>()
    };
    let remote_rules = c.call("GET", "rules", json!({}))?;
    let mirror = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        let raw: String =
            db.connection
                .query_row("SELECT rule_mirror FROM relay_state", [], |r| r.get(0))?;
        serde_json::from_str::<Value>(&raw).map_err(|_| failure("data_corrupt"))?
    };
    let rule_conflict = rules_conflict(&mirror, &remote_rules);
    let key = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        super::exchange::token(
            &db.connection,
            &json!({"coverage":known,"missing":missing,"missingCloud":missing_cloud,"unknown":unknown,"rules":remote_rules,"mirror":mirror}),
        )?
    };
    if finish {
        if p["previewToken"] != key
            || !missing.is_empty()
            || !missing_cloud.is_empty()
            || !unknown.is_empty()
            || rule_conflict
        {
            return Err(FinanceError::new("reconciliation_incomplete","Restored ledger is missing remote applied commands. Recover the authoritative backup or record explicit domain corrections before resuming; no commands were replayed."));
        }
        let ledger_digest = {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            ledger_digest(&db.connection)?
        };
        let current_coverage = {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            coverage(&db.connection)?
        };
        c.call(
            "POST",
            "sync/reconcile-finish",
            json!({"databaseEpoch":meta.database_epoch,"coverage":current_coverage,"ledgerDigest":ledger_digest}),
        )?;
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        if storage::metadata(&db.connection)?.database_epoch != meta.database_epoch {
            return Err(failure("stale_database_epoch"));
        }
        db.connection.execute("UPDATE relay_state SET paused=0,reconcile_required=0,writer_fenced=0,database_epoch=?1,error_code=NULL WHERE id=1",[&meta.database_epoch])?;
    }
    Ok(
        json!({"missingAppliedCommands":missing.iter().take(100).collect::<Vec<_>>(),"missingAppliedCount":missing.len(),"missingCloudCommands":missing_cloud.iter().take(100).collect::<Vec<_>>(),"missingCloudCount":missing_cloud.len(),"previewLimit":100,"previewToken":key,"ruleConflict":rule_conflict,"localRules":mirror,"cloudRules":remote_rules,"unknownPermits":unknown,"canResume":missing.is_empty()&&missing_cloud.is_empty()&&unknown.is_empty()&&!rule_conflict,"resumed":finish,"databaseEpoch":meta.database_epoch}),
    )
}
fn flush(service: &FinanceService, c: &RelayClient) -> Result<(), FinanceError> {
    let rows = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        let mut q = db
            .connection
            .prepare("SELECT command_id,payload FROM sync_outbox ORDER BY rowid")?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    for (id, raw) in rows {
        let receipt: Value = serde_json::from_str(&raw).map_err(|_| failure("data_corrupt"))?;
        let result = c.call("POST", "sync/receipts", receipt.clone());
        if result.is_err() {
            if let Some(proof) = service.secrets.get(&format!("permit-{id}"))? {
                let db = service
                    .database
                    .lock()
                    .map_err(|_| failure("storage_error"))?;
                let endpoint: String =
                    db.connection
                        .query_row("SELECT endpoint FROM relay_state", [], |r| r.get(0))?;
                drop(db);
                RelayClient::new(&endpoint, proof)?.call("POST", "sync/receipts", receipt)?;
            } else {
                result?;
            }
        }
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        db.connection
            .execute("DELETE FROM sync_outbox WHERE command_id=?1", [&id])?;
        service.secrets.remove(&format!("permit-{id}"))?;
    }
    Ok(())
}
fn upload(service: &FinanceService, c: &RelayClient) -> Result<(), FinanceError> {
    let (catalog, summary) = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        let tx = db.connection.unchecked_transaction()?;
        let mut cat = vec![];
        let mut q = tx.prepare("SELECT id,name,archived FROM categories ORDER BY id")?;
        for row in q.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"archived":r.get::<_,bool>(2)?})))?{cat.push(row?)}
        drop(q);
        let seed = |names: &[&str]| {
            cat.iter()
                .find(|v| {
                    v["archived"] != true
                        && v["name"].as_str().is_some_and(|name| {
                            names.contains(&finance_input::normalize(name).as_str())
                        })
                })
                .map(|v| v["id"].clone())
                .unwrap_or(json!("category-unknown"))
        };
        let mut account_q = tx.prepare("SELECT id,name,archived FROM accounts ORDER BY id")?;
        let accounts=account_q.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"archived":r.get::<_,bool>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
        drop(account_q);
        let mut asset_q = tx.prepare("SELECT id,payload,archived FROM assets ORDER BY id")?;
        let assets=asset_q.query_map([],|r|{let v:Value=serde_json::from_str(&r.get::<_,String>(1)?).unwrap_or(Value::Null);Ok(json!({"id":r.get::<_,String>(0)?,"name":v["name"],"symbol":v["symbol"],"unit":v["unit"],"exchange":v["exchange"],"archived":r.get::<_,bool>(2)?}))})?.collect::<Result<Vec<_>,_>>()?;
        drop(asset_q);
        let mut debt_q = tx.prepare("SELECT id,payload FROM debts ORDER BY id")?;
        let debts = debt_q
            .query_map([], |r| {
                let v: Value = serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or(Value::Null);
                Ok(json!({"id":r.get::<_,String>(0)?,"name":v["name"],"archived":false}))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(debt_q);
        let catalog = json!({"categories":cat,"accounts":accounts,"assets":assets,"debts":debts,"seedCategories":{"food":seed(&["food","an uong","thuc pham"]),"coffee":seed(&["drinks","coffee","do uong","ca phe"])}});
        let share: bool =
            tx.query_row("SELECT share_summary FROM relay_state", [], |r| r.get(0))?;
        let key = super::exchange::key(&tx, &json!({"relay":true}))?;
        let cash = if share {
            cashflow::query(&tx, "finance.accounts.list", json!({"limit":100}))?
        } else {
            Value::Null
        };
        let aggregates = if share {
            let overview = goals::query(&tx, "finance.overview", json!({}))?;
            let daily = cashflow::query(
                &tx,
                "finance.overview",
                json!({"from":cashflow::today(),"to":cashflow::today()}),
            )?;
            json!({"month":overview["summary"],"today":daily["summary"],"metrics":overview["metrics"],"fi":overview["fi"],"budget":overview["budget"],"coverage":overview["coverage"],"range":overview["range"]})
        } else {
            Value::Null
        };
        let summary = json!({"snapshotKey":key,"coverage":coverage(&tx)?,"accounts":cash,"aggregates":aggregates,"shareSummary":share,"periodDate":cashflow::today(),"periodMonth":&cashflow::today()[..7],"asOf":chrono::Utc::now().timestamp()});
        tx.commit()?;
        (catalog, summary)
    };
    c.call("PUT", "catalog", catalog)?;
    c.call("PUT", "summary", summary)?;
    Ok(())
}
pub fn cycle(service: &FinanceService) -> Result<(), FinanceError> {
    let _gate = service
        .sync_gate
        .lock()
        .map_err(|_| failure("storage_error"))?;
    cycle_inner(service)
}
fn cycle_inner(service: &FinanceService) -> Result<(), FinanceError> {
    let c = client(service)?;
    sync_sharing(service, &c)?;
    flush(service, &c)?;
    let (local, epoch) = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        (
            status(&db.connection)?,
            storage::metadata(&db.connection)?.database_epoch,
        )
    };
    if local["enabled"] != true || local["paused"] == true || local["reconcileRequired"] == true {
        return Ok(());
    }
    let remote = c.call("GET", "status", json!({}))?;
    if remote["databaseEpoch"].as_str().is_some_and(|e| e != epoch)
        || local["remote"]["recoveryEpoch"]
            .as_str()
            .zip(remote["recoveryEpoch"].as_str())
            .is_some_and(|(a, b)| a != b)
    {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        db.connection.execute("UPDATE relay_state SET paused=1,reconcile_required=1,error_code='epoch_reconcile_required' WHERE id=1",[])?;
        return Err(failure("epoch_reconcile_required"));
    }
    let recovery = c.call("POST", "sync/recover", json!({}))?;
    if let Some(rows) = recovery["commands"].as_array() {
        for row in rows {
            let command: Command = params(row["command"].clone())?;
            if row["permit"]["databaseEpoch"] != epoch {
                return Err(failure("epoch_reconcile_required"));
            }
            prepare(service, &command, &row["permit"], &epoch)?;
            apply(service, &command)?;
        }
    }
    flush(service, &c)?;
    upload(service, &c)?;
    fulfill_lookups(service, &c)?;
    let claimed = c.call("POST", "sync/claim", json!({"waitSeconds":5}))?;
    if let Some(rows) = claimed["commands"].as_array() {
        for row in rows {
            let command: Command = params(row["command"].clone())?;
            command.validate().map_err(|_| failure("invalid_command"))?;
            let mut begin = row.clone();
            begin["databaseEpoch"] = json!(epoch);
            let permit = c.call("POST", "sync/begin-apply", begin)?;
            prepare(service, &command, &permit, &epoch)?;
            apply(service, &command)?;
        }
    }
    flush(service, &c)?;
    upload(service, &c)?;
    let rules = c.call("GET", "rules", json!({}))?;
    let local_rules = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        let raw: String =
            db.connection
                .query_row("SELECT rule_mirror FROM relay_state", [], |r| r.get(0))?;
        serde_json::from_str::<Value>(&raw).map_err(|_| failure("data_corrupt"))?
    };
    if rules_conflict(&local_rules, &rules) {
        c.call("POST", "pause", json!({}))?;
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        db.connection.execute("UPDATE relay_state SET paused=1,reconcile_required=1,error_code='rule_mirror_conflict'",[])?;
        return Err(failure("rule_mirror_conflict"));
    }
    let db = service
        .database
        .lock()
        .map_err(|_| failure("storage_error"))?;
    db.connection.execute("UPDATE relay_state SET last_sync=?1,error_code=NULL,remote_status=?2,rule_mirror=?3 WHERE id=1",sql![chrono::Utc::now().timestamp(),remote.to_string(),rules.to_string()])?;
    Ok(())
}
fn fulfill_lookups(service: &FinanceService, c: &RelayClient) -> Result<(), FinanceError> {
    let requests = c.call("POST", "lookups", json!({}))?;
    for request in requests["requests"]
        .as_array()
        .ok_or_else(|| failure("relay_invalid_response"))?
    {
        let (metadata, key) = {
            let db = service
                .database
                .lock()
                .map_err(|_| failure("storage_error"))?;
            let tx = db.connection.unchecked_transaction()?;
            let id = request["eventId"]
                .as_str()
                .ok_or_else(|| failure("relay_invalid_response"))?;
            let raw:Option<(String,String)>=tx.query_row("SELECT business_date,payload FROM events e WHERE id=?1 AND kind='expense' AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id)",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let mut lines = vec![];
            let mut q = tx.prepare(
                "SELECT id,CAST(amount AS TEXT) FROM expense_lines WHERE event_id=?1 ORDER BY id",
            )?;
            for row in q.query_map([id], |r| {
                Ok(json!({"id":r.get::<_,String>(0)?,"amount":r.get::<_,String>(1)?}))
            })? {
                lines.push(row?)
            }
            drop(q);
            let metadata = json!({"eventId":id,"eligible":raw.is_some()&&!lines.is_empty(),"date":raw.map(|r|r.0),"lines":lines});
            let key = super::exchange::key(&tx, &json!({"lookupEvent":id}))?;
            tx.commit()?;
            (metadata, key)
        };
        c.call(
            "POST",
            "lookups/result",
            json!({"requestId":request["requestId"],"metadata":metadata,"snapshotKey":key}),
        )?;
    }
    Ok(())
}
fn sync_sharing(service: &FinanceService, c: &RelayClient) -> Result<(), FinanceError> {
    let (pending, enabled) = {
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        db.connection.query_row(
            "SELECT sharing_pending,share_summary FROM relay_state",
            [],
            |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
        )?
    };
    if pending {
        c.call("POST", "sharing", json!({"enabled":enabled}))?;
        let db = service
            .database
            .lock()
            .map_err(|_| failure("storage_error"))?;
        db.connection
            .execute("UPDATE relay_state SET sharing_pending=0 WHERE id=1", [])?;
    }
    Ok(())
}
pub fn status(c: &Connection) -> Result<Value, FinanceError> {
    Ok(c.query_row("SELECT endpoint,device_id,enabled,paused,reconcile_required,last_sync,error_code,remote_status,share_summary,rule_mirror,sharing_pending FROM relay_state WHERE id=1",[],|r|Ok(json!({"endpoint":r.get::<_,String>(0)?,"deviceId":r.get::<_,String>(1)?,"enabled":r.get::<_,bool>(2)?,"paused":r.get::<_,bool>(3)?,"reconcileRequired":r.get::<_,bool>(4)?,"lastSync":r.get::<_,Option<i64>>(5)?,"errorCode":r.get::<_,Option<String>>(6)?,"remote":serde_json::from_str::<Value>(&r.get::<_,String>(7)?).unwrap_or(Value::Null),"shareSummary":r.get::<_,bool>(8)?,"rules":serde_json::from_str::<Value>(&r.get::<_,String>(9)?).unwrap_or(Value::Null),"sharingPending":r.get::<_,bool>(10)?})))?)
}
pub fn lookup(c: &Connection, input: Value) -> Result<Value, FinanceError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        source_item_id: String,
    }
    let p: Input = params(input)?;
    let id:Option<String>=c.query_row("SELECT entity_id FROM remote_source_links WHERE source_item_id=?1 ORDER BY rowid DESC LIMIT 1",[p.source_item_id],|r|r.get(0)).optional()?;
    Ok(json!({"entityId":id}))
}
pub fn prepare(
    service: &FinanceService,
    command: &Command,
    permit: &Value,
    epoch: &str,
) -> Result<(), FinanceError> {
    command
        .validate()
        .map_err(|_| FinanceError::invalid("Invalid remote command digest."))?;
    if permit["commandId"] != command.command_id
        || permit["payloadDigest"] != command.payload_digest
    {
        return Err(FinanceError::invalid("Invalid processing permit."));
    }
    let db = service
        .database
        .lock()
        .map_err(|_| FinanceError::invalid("Finance unavailable."))?;
    if storage::metadata(&db.connection)?.database_epoch != epoch {
        return Err(FinanceError::new(
            "stale_database_epoch",
            "Restore requires remote reconciliation.",
        ));
    }
    let previous: Option<(String, String)> = db
        .connection
        .query_row(
            "SELECT permit_id,database_epoch FROM remote_command_permits WHERE command_id=?1",
            [&command.command_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if previous
        .as_ref()
        .is_some_and(|(id, e)| Some(id.as_str()) != permit["permitId"].as_str() || e != epoch)
    {
        let applied: bool = db.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM remote_source_links WHERE source_command_id=?1)",
            [&command.command_id],
            |r| r.get(0),
        )?;
        if applied {
            return Err(failure("receipt_conflict"));
        }
        let tx = db.connection.unchecked_transaction()?;
        tx.execute("INSERT INTO relay_reconciliation_log(operation,payload) SELECT 'superseded_nonapplied_receipt',payload FROM remote_command_receipts WHERE command_id=?1",[&command.command_id])?;
        tx.execute(
            "DELETE FROM sync_outbox WHERE command_id=?1",
            [&command.command_id],
        )?;
        tx.execute(
            "DELETE FROM remote_command_receipts WHERE command_id=?1",
            [&command.command_id],
        )?;
        tx.execute(
            "DELETE FROM remote_command_permits WHERE command_id=?1",
            [&command.command_id],
        )?;
        tx.commit()?;
    }
    // Recovery proof is protected separately, never in Finance SQL, backups or exports.
    if let Some(secret) = permit["receiptCredential"].as_str() {
        service
            .secrets
            .put(&format!("permit-{}", command.command_id), secret)?;
    }
    db.connection.execute("INSERT INTO remote_command_permits VALUES(?1,?2,?3,?4,?5,'permitted') ON CONFLICT(command_id) DO NOTHING",sql![command.command_id,command.payload_digest,permit["permitId"].as_str().ok_or_else(||FinanceError::invalid("Missing permit."))?,epoch,serde_json::to_string(command).unwrap()])?;
    Ok(())
}
pub fn apply(service: &FinanceService, command: &Command) -> Result<Value, FinanceError> {
    apply_mode(service, command, false)
}
fn apply_mode(
    service: &FinanceService,
    command: &Command,
    explicit_recovery: bool,
) -> Result<Value, FinanceError> {
    let mut db = service
        .database
        .lock()
        .map_err(|_| FinanceError::invalid("Finance unavailable."))?;
    let meta = storage::metadata(&db.connection)?;
    let previous: Option<String> = db
        .connection
        .query_row(
            "SELECT payload FROM remote_command_receipts WHERE command_id=?1 AND digest=?2",
            sql![command.command_id, command.payload_digest],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(r) = previous {
        return serde_json::from_str(&r)
            .map_err(|_| FinanceError::invalid("Invalid local receipt."));
    }
    let (epoch, permit, digest): (String, String, String) = db.connection.query_row(
        "SELECT database_epoch,permit_id,digest FROM remote_command_permits WHERE command_id=?1",
        [&command.command_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let paused: bool = db.connection.query_row(
        "SELECT paused OR reconcile_required FROM relay_state WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    if epoch != meta.database_epoch
        || digest != command.payload_digest
        || (paused && !explicit_recovery)
    {
        return Err(FinanceError::new(
            "reconcile_required",
            "Remote apply is paused until epoch reconciliation.",
        ));
    }
    let request = MutationRequest {
        method: command.method.clone(),
        params: command.payload.clone(),
        expected_database_epoch: epoch.clone(),
        if_revision: meta.finance_revision,
        request_id: format!("remote:{}", command.command_id),
    };
    let mut receipt = json!({"commandId":command.command_id,"permitId":permit,"payloadDigest":command.payload_digest,"databaseEpoch":epoch,"status":"applied","financeRevision":meta.finance_revision+1,"authorizedSequence":command.authorized_sequence});
    let result = db.mutate(&request, |tx| {
        let result = domain(tx, command)?;
        let entity = result["id"]
            .as_str()
            .ok_or_else(|| FinanceError::invalid("Remote mutation returned no entity ID."))?;
        receipt["entityId"] = json!(entity);
        if ![
            "finance.realIncome.saveReview",
            "finance.sources.review",
            "finance.sources.reviewTransaction",
        ]
        .contains(&command.method.as_str())
        {
            tx.execute(
                "INSERT INTO remote_source_links VALUES(?1,?2,?3,?4)",
                sql![
                    command.command_id,
                    command.source_item_id,
                    entity,
                    command.payload_digest
                ],
            )?;
        }
        save_receipt(tx, command, &receipt)?;
        Ok(result)
    });
    match result {
        Ok(_) => Ok(receipt),
        Err(e) => {
            if e.code == "storage_error" || e.code == "data_corrupt" {
                return Err(e);
            }
            receipt["status"] = json!("needs_review");
            receipt["financeRevision"] = Value::Null;
            receipt["errorCode"] = json!(e.code);
            let tx = db.connection.transaction()?;
            save_receipt(&tx, command, &receipt)?;
            tx.commit()?;
            Ok(receipt)
        }
    }
}
fn save_receipt(tx: &Transaction, c: &Command, receipt: &Value) -> Result<(), FinanceError> {
    tx.execute(
        "INSERT INTO remote_command_receipts VALUES(?1,?2,?3,?4,?5,?6,?7)",
        sql![
            c.command_id,
            c.payload_digest,
            c.source_item_id,
            receipt["entityId"].as_str(),
            receipt["databaseEpoch"].as_str(),
            receipt.to_string(),
            serde_json::to_string(c).unwrap()
        ],
    )?;
    tx.execute(
        "INSERT INTO sync_outbox VALUES(?1,?2)",
        sql![c.command_id, receipt.to_string()],
    )?;
    tx.execute(
        "UPDATE remote_command_permits SET status=?1 WHERE command_id=?2",
        sql![
            if receipt["status"] == "applied" {
                "committed"
            } else {
                "needs_review"
            },
            c.command_id
        ],
    )?;
    Ok(())
}
fn domain(tx: &Transaction, c: &Command) -> Result<Value, FinanceError> {
    match c.method.as_str() {
        "finance.sources.undo" => {
            let target = c.payload["targetCommandId"]
                .as_str()
                .ok_or_else(|| FinanceError::invalid("Choose the exact original command."))?;
            let id:String=tx.query_row("SELECT entity_id FROM remote_source_links WHERE source_command_id=?1 AND source_item_id=?2",sql![target,c.source_item_id],|r|r.get(0))?;
            let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM events e WHERE id=?1 AND kind!='reversal' AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id))",[&id],|r|r.get(0))?;
            if !active {
                return Err(failure("needs_review"));
            }
            let trade: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM asset_events WHERE event_id=?1)",
                [&id],
                |r| r.get(0),
            )?;
            let debt: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM debt_payments WHERE event_id=?1)",
                [&id],
                |r| r.get(0),
            )?;
            let mut p = json!({"id":id,"reason":"User confirmed Telegram undo"});
            if trade {
                let preview = portfolio::query(
                    tx,
                    "finance.trades.preview",
                    json!({"method":"finance.trades.void","params":p}),
                )?;
                p["previewToken"] = preview["previewToken"].clone();
                portfolio::mutate(tx, "finance.trades.void", p)?;
            } else if debt {
                let preview = debts::query(
                    tx,
                    "finance.debts.preview",
                    json!({"method":"finance.debts.voidPayment","params":p}),
                )?;
                p["previewToken"] = preview["previewToken"].clone();
                debts::mutate(tx, "finance.debts.voidPayment", p)?;
            } else {
                cashflow::mutate(tx, "finance.cashflow.void", p)?;
            }
            let reversal: String =
                tx.query_row("SELECT id FROM events WHERE reversal_of=?1", [id], |r| {
                    r.get(0)
                })?;
            Ok(json!({"id":reversal,"voided":true}))
        }
        "finance.sources.reviewTransaction" => {
            let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM expense_lines l JOIN events e ON e.id=l.event_id WHERE l.id=?1 AND e.id=?2 AND e.kind='expense' AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id))",sql![c.payload["splitLineId"].as_str(),c.payload["eventId"].as_str()],|r|r.get(0))?;
            if !valid {
                return Err(failure("needs_review"));
            }
            let mut p = c.payload.clone();
            p.as_object_mut().unwrap().remove("eventId");
            p["mode"] = json!("linked");
            real_income::mutate(tx, "finance.realIncome.saveReview", p)
        }
        "finance.sources.review" => {
            let id:String=tx.query_row("SELECT entity_id FROM remote_source_links WHERE source_item_id=?1 ORDER BY rowid DESC LIMIT 1",[&c.source_item_id],|r|r.get(0))?;
            let mut q = tx.prepare("SELECT id FROM expense_lines WHERE event_id=?1")?;
            let lines = q
                .query_map([id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if lines.len() != 1 {
                return Err(FinanceError::invalid(
                    "Value review requires an explicit active split line.",
                ));
            }
            real_income::mutate(
                tx,
                "finance.realIncome.saveReview",
                json!({"mode":"linked","splitLineId":lines[0],"valueGroup":c.payload["valueGroup"],"satisfaction":c.payload["satisfaction"],"alignment":c.payload["alignment"],"afterFi":c.payload["afterFi"]}),
            )
        }
        "finance.cashflow.create" | "finance.transfers.create" => {
            cashflow::mutate(tx, &c.method, c.payload.clone())
        }
        "finance.trades.create" => portfolio::mutate(tx, &c.method, c.payload.clone()),
        "finance.debts.pay" => debts::mutate(tx, &c.method, c.payload.clone()),
        "finance.realIncome.saveReview" => real_income::mutate(tx, &c.method, c.payload.clone()),
        "finance.cashflow.reclassify" | "finance.sources.amend" => {
            let id:Option<String>=tx.query_row("SELECT entity_id FROM remote_source_links WHERE source_item_id=?1 ORDER BY rowid DESC LIMIT 1",[&c.source_item_id],|r|r.get(0)).optional()?;
            let id = id.ok_or_else(|| {
                FinanceError::new("dependency_waiting", "Original command receipt is missing.")
            })?;
            let raw:String=tx.query_row("SELECT payload FROM events WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=events.id)",[&id],|r|r.get(0)).optional()?.ok_or_else(||FinanceError::new("needs_review","Original item was changed outside this command chain."))?;
            let mut entry: Value = serde_json::from_str(&raw)
                .map_err(|_| FinanceError::invalid("Invalid original event."))?;
            if c.method == "finance.sources.amend" {
                entry["amount"] = c.payload["amount"].clone();
                if entry["splits"].as_array().is_some_and(|a| a.len() > 1) {
                    return Err(FinanceError::invalid(
                        "A split expense requires explicit line amendment.",
                    ));
                }
                if let Some(first) = entry["splits"].as_array_mut().and_then(|a| a.first_mut()) {
                    first["amount"] = c.payload["amount"].clone();
                }
            } else {
                return cashflow::mutate(
                    tx,
                    "finance.cashflow.reclassify",
                    json!({"id":id,"categoryId":c.payload["categoryId"],"reason":c.payload["reason"]}),
                );
            }
            cashflow::mutate(
                tx,
                "finance.cashflow.update",
                json!({"id":id,"entry":entry,"reason":c.payload["reason"].as_str().unwrap_or("Telegram item correction")}),
            )
        }
        _ => Err(FinanceError::new(
            "unsupported",
            "Remote mutation is not allowlisted.",
        )),
    }
}
