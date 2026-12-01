use finance_input::{amount, business_date, digest, normalize, opaque, parse, Command, Item, Rule};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
mod actions;
mod ingest;
mod learning;
mod lookups;
mod presentation;
mod recovery;
mod sync;
pub type Result<T> = std::result::Result<T, String>;
fn err(_: impl std::fmt::Display) -> String {
    "storage_unavailable".into()
}
fn random() -> Result<String> {
    opaque().map_err(str::to_owned)
}
fn hash(s: &str) -> String {
    digest(&json!(s))
}
fn s<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or_else(|| "invalid_parameters".into())
}
pub struct Relay {
    pub connection: Connection,
    bootstrap_hash: String,
    webhook_hash: String,
    bootstrap_expires: i64,
}
impl Relay {
    pub fn open(path: &str, recovery: &str) -> Result<Self> {
        if recovery.len() < 8 {
            return Err("recovery_epoch_required".into());
        }
        let recovery_fingerprint = hash(&format!("cadence-relay-recovery-v1:{recovery}"));
        let recovery = recovery_fingerprint.as_str();
        let existed = path != ":memory:" && std::path::Path::new(path).exists();
        if existed && std::fs::metadata(path).map_err(err)?.len() == 0 {
            return Err("unrecognized_storage".into());
        }
        let c = Connection::open(path).map_err(err)?;
        c.busy_timeout(std::time::Duration::from_secs(3))
            .map_err(err)?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")
            .map_err(err)?;
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(err)?;
        if v > 1 {
            return Err("unsupported_schema".into());
        }
        if v == 0 {
            if existed {
                return Err("unrecognized_storage".into());
            }
            c.execute_batch("BEGIN IMMEDIATE").map_err(err)?;
            c.execute_batch(include_str!("../migrations/001_initial.sql"))
                .map_err(err)?;
            c.execute_batch("COMMIT").map_err(err)?;
        } else {
            let trusted = Connection::open_in_memory().map_err(err)?;
            trusted
                .execute_batch(include_str!("../migrations/001_initial.sql"))
                .map_err(err)?;
            if schema(&c)? != schema(&trusted)? {
                return Err("unrecognized_schema".into());
            }
        }
        let check: String = c
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .map_err(err)?;
        if check != "ok" {
            return Err("storage_unhealthy".into());
        }
        c.execute(
            "INSERT OR IGNORE INTO relay_meta(id,recovery_epoch) VALUES(1,?1)",
            [recovery],
        )
        .map_err(err)?;
        let old: String = c
            .query_row(
                "SELECT recovery_epoch FROM relay_meta WHERE id=1",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        if old != recovery {
            c.execute_batch("BEGIN IMMEDIATE; UPDATE devices SET revoked=1; UPDATE pairing_challenges SET used=1; UPDATE commands SET status='suspended' WHERE status IN ('queued','leased'); UPDATE relay_meta SET paused=1,maintenance=1,writer_id=NULL,checkpoint=NULL,writer_epoch=writer_epoch+1,binding_generation=binding_generation+1,user_id=NULL,chat_id=NULL,candidate_user=NULL,candidate_chat=NULL WHERE id=1;").map_err(err)?;
            c.execute(
                "UPDATE relay_meta SET recovery_epoch=?1 WHERE id=1",
                [recovery],
            )
            .map_err(err)?;
            c.execute_batch("COMMIT").map_err(err)?;
        }
        #[allow(unused_mut)]
        let mut r = Self {
            connection: c,
            bootstrap_hash: String::new(),
            webhook_hash: String::new(),
            bootstrap_expires: 0,
        };
        #[cfg(test)]
        r.configure_secrets("bootstrap-qa", "webhook-qa", i64::MAX);
        Ok(r)
    }
    pub fn configure_secrets(&mut self, bootstrap: &str, webhook: &str, expires: i64) {
        self.bootstrap_hash = hash(bootstrap);
        self.webhook_hash = hash(webhook);
        self.bootstrap_expires = expires;
    }
    pub fn call(&mut self, action: &str, credential: &str, p: Value, now: i64) -> Result<Value> {
        if p.to_string().len() > 262144 {
            return Err("payload_too_large".into());
        }
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let result = if action == "tick" {
            let maintenance: bool = tx
                .query_row("SELECT maintenance FROM relay_meta", [], |r| r.get(0))
                .map_err(err)?;
            if !maintenance {
                let mut q=tx.prepare("SELECT payload FROM telegram_updates WHERE processed=0 AND json_extract(payload,'$.message.from.id')=(SELECT user_id FROM relay_meta) ORDER BY id LIMIT 20").map_err(err)?;
                let pending = q
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                drop(q);
                for raw in pending {
                    let v: Value = serde_json::from_str(&raw).map_err(err)?;
                    ingest::receive_durable(&tx, &v, now)?;
                }
            }
            ingest::tick(&tx, now)?
        } else if action == "webhook" {
            if self.webhook_hash.is_empty() || hash(credential) != self.webhook_hash {
                return Err("unauthorized".into());
            }
            ingest::receive_durable(&tx, &p, now)?
        } else if action == "enroll" {
            if self.bootstrap_hash.is_empty()
                || hash(credential) != self.bootstrap_hash
                || now > self.bootstrap_expires
            {
                return Err("unauthorized".into());
            }
            sync::enroll(&tx, &p)?
        } else {
            sync::dispatch(&tx, action, credential, p, now)?
        };
        tx.commit().map_err(err)?;
        Ok(result)
    }
    pub fn backup(&self, path: &std::path::Path) -> Result<()> {
        self.connection
            .backup("main", path, None::<fn(rusqlite::backup::Progress)>)
            .map_err(err)
    }
    pub fn next_outbound(&mut self, now: i64) -> Result<Option<Value>> {
        let tx = self.connection.transaction().map_err(err)?;
        tx.execute("UPDATE outbox SET status='obsolete' WHERE issue_item_id IS NOT NULL AND status='queued' AND NOT EXISTS(SELECT 1 FROM message_items i WHERE i.id=outbox.issue_item_id AND i.resolved=0 AND i.issue IS NOT NULL)",[]).map_err(err)?;
        let row:Option<(String,i64,String,i64)>=tx.query_row("SELECT id,chat_id,payload,attempt FROM outbox WHERE status='queued' AND next_at<=?1 AND (binding_generation=(SELECT binding_generation FROM relay_meta) AND chat_id=(SELECT chat_id FROM relay_meta) OR binding_generation=-1 AND chat_id=(SELECT candidate_chat FROM relay_meta)) AND (SELECT maintenance FROM relay_meta)=0 ORDER BY rowid LIMIT 1",[now],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(err)?;
        let out=row.map(|(id,chat,raw,attempt)|json!({"id":id,"chatId":chat,"attempt":attempt,"payload":serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null)}));
        tx.commit().map_err(err)?;
        Ok(out)
    }
    pub fn outbound_result(
        &mut self,
        id: &str,
        message_id: Option<i64>,
        retry_after: i64,
        permanent: bool,
        now: i64,
    ) -> Result<()> {
        let tx = self.connection.transaction().map_err(err)?;
        tx.execute("UPDATE outbox SET status=?1,attempt=attempt+1,next_at=?2,telegram_message_id=COALESCE(?3,telegram_message_id) WHERE id=?4",params![if message_id.is_some(){"sent"}else if permanent{"blocked"}else{"queued"},now+retry_after.max(1),message_id,id]).map_err(err)?;
        if let Some(mid) = message_id {
            tx.execute("INSERT OR IGNORE INTO clarification_threads(telegram_message_id,item_id) SELECT ?1,issue_item_id FROM outbox WHERE id=?2 AND issue_item_id IS NOT NULL",params![mid,id]).map_err(err)?;
        }
        tx.commit().map_err(err)
    }
}
fn schema(c: &Connection) -> Result<Vec<(String, String, String)>> {
    let mut q=c.prepare("SELECT type,name,sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name").map_err(err)?;
    let rows = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    Ok(rows)
}
fn device(tx: &Transaction, key: &str) -> Result<String> {
    if key.is_empty() {
        return Err("unauthorized".into());
    }
    tx.query_row("SELECT d.id FROM devices d,relay_meta m WHERE m.id=1 AND d.credential_hash=?1 AND d.revoked=0 AND d.recovery_epoch=m.recovery_epoch",[hash(key)],|r|r.get(0)).optional().map_err(err)?.ok_or("unauthorized".into())
}
fn writer(tx: &Transaction, key: &str) -> Result<String> {
    let id = device(tx, key)?;
    let ok: bool = tx
        .query_row(
            "SELECT COALESCE(writer_id=?1 AND paused=0,0) FROM relay_meta WHERE id=1",
            [&id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !ok {
        return Err("writer_paused_or_fenced".into());
    }
    Ok(id)
}
fn out(tx: &Transaction, chat: i64, text: &str, item: Option<&str>) -> Result<()> {
    let id = random()?;
    tx.execute(
        "INSERT INTO outbox(id,chat_id,payload,issue_item_id) VALUES(?1,?2,?3,?4)",
        params![id, chat, json!({"text":text}).to_string(), item],
    )
    .map_err(err)?;
    Ok(())
}
#[cfg(test)]
mod tests;
