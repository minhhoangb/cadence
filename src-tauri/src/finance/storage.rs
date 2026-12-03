use super::{FinanceError, MutationRequest};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_REVISION: i64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub database_epoch: String,
    pub finance_revision: i64,
    pub market_revision: i64,
}

pub struct Database {
    pub(super) connection: Connection,
    backup_dir: PathBuf,
}

pub fn new_epoch() -> Result<String, FinanceError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| FinanceError::new("storage_error", "Could not create a database identity."))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn metadata(connection: &Connection) -> Result<Metadata, FinanceError> {
    Ok(connection.query_row(
        "SELECT database_epoch, finance_revision, market_revision FROM finance_meta WHERE id = 1",
        [],
        |row| {
            Ok(Metadata {
                database_epoch: row.get(0)?,
                finance_revision: row.get(1)?,
                market_revision: row.get(2)?,
            })
        },
    )?)
}

pub fn envelope(meta: &Metadata, result: Value) -> Value {
    let mut response = json!({"ok":true,"databaseEpoch":meta.database_epoch,"financeRevision":meta.finance_revision,
        "marketRevision":meta.market_revision});
    response["result"] = result;
    response
}

impl Database {
    fn reserve_backup(&self, prefix: &str) -> Result<(String, PathBuf), FinanceError> {
        std::fs::create_dir_all(&self.backup_dir).map_err(|_| {
            FinanceError::new(
                "storage_error",
                "Could not create the Finance backup directory.",
            )
        })?;
        let id = new_epoch()?;
        let path = self.backup_dir.join(format!("{prefix}-{id}.sqlite3"));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| {
                FinanceError::new("storage_error", "Could not reserve a Finance backup file.")
            })?;
        Ok((id, path))
    }
    fn backup_path(&self, id: &str, kind: &str) -> Result<PathBuf, FinanceError> {
        if !matches!(kind, "backup" | "safety")
            || id.len() != 64
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(FinanceError::invalid("Invalid backup identifier."));
        }
        Ok(self.backup_dir.join(format!("{kind}-{id}.sqlite3")))
    }
    fn create_backup(&self, prefix: &str) -> Result<(String, PathBuf), FinanceError> {
        let (id, path) = self.reserve_backup(prefix)?;
        if let Err(e) =
            self.connection
                .backup("main", &path, None::<fn(rusqlite::backup::Progress)>)
        {
            let _ = std::fs::remove_file(&path);
            return Err(e.into());
        }
        Ok((id, path))
    }
    fn with_backup_input<T>(
        &self,
        input: &Value,
        run: impl FnOnce(&Database) -> Result<T, FinanceError>,
    ) -> Result<T, FinanceError> {
        let raw = input
            .get("dataHex")
            .and_then(Value::as_str)
            .ok_or_else(|| FinanceError::invalid("Choose a SQLite Finance backup file."))?;
        let bytes = super::exchange::unhex(raw)?;
        if !bytes.starts_with(b"SQLite format 3\0") {
            return Err(FinanceError::new(
                "data_corrupt",
                "This is not a SQLite Finance backup. Current data was kept.",
            ));
        }
        let (_, path) = self.reserve_backup("stage")?;
        let result = (|| {
            std::fs::write(&path, bytes).map_err(|_| {
                FinanceError::new("storage_error", "Could not stage the Finance backup.")
            })?;
            let c = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            c.pragma_update(None, "trusted_schema", "OFF")?;
            let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
            validate_structure(&c, version)?;
            let check: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            if check != "ok" {
                return Err(FinanceError::new(
                    "data_corrupt",
                    "The backup failed its integrity check.",
                ));
            }
            drop(c);
            let db = Database::open(&path)?;
            super::exchange::validate_data(&db.connection)?;
            run(&db)
        })();
        // Only these exact, privately reserved staging files are disposable.
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
        result
    }
    pub fn backup_query(&self, method: &str, input: Value) -> Result<Value, FinanceError> {
        let result = match method {
            "finance.backup.read" => {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "camelCase", deny_unknown_fields)]
                struct Read {
                    backup_id: String,
                    #[serde(default)]
                    kind: Option<String>,
                }
                let p: Read = super::params(input)?;
                let path = self.backup_path(&p.backup_id, p.kind.as_deref().unwrap_or("backup"))?;
                let bytes = std::fs::read(path).map_err(|_| {
                    FinanceError::new("not_found", "This Finance backup file is unavailable.")
                })?;
                json!({"dataHex":super::exchange::hex(&bytes),"filename":format!("cadence-finance-{}.sqlite3",&p.backup_id[..16])})
            }
            "finance.backup.preview" => {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "camelCase", deny_unknown_fields)]
                struct Preview {
                    data_hex: String,
                }
                let p: Preview = super::params(input.clone())?;
                let _ = p.data_hex;
                let mut result=self.with_backup_input(&input,|db|Ok(json!({"valid":true,"schemaVersion":8,"source":metadata(&db.connection)?,"integrity":"ok"})))?;
                result["previewToken"] = json!(super::exchange::token(&self.connection, &input)?);
                result
            }
            _ => {
                return Err(FinanceError::new(
                    "unsupported",
                    "This backup query is unavailable.",
                ))
            }
        };
        Ok(envelope(&metadata(&self.connection)?, result))
    }
    pub fn backup_mutate(&mut self, request: &MutationRequest) -> Result<Value, FinanceError> {
        match request.method.as_str() {
            "finance.backup.create" => {
                let _: super::EmptyParams = super::params(request.params.clone())?;
                // Read-only backup before the receipt transaction: no bytes are retained in receipts.
                let (id, path) = self.create_backup("backup")?;
                let key = super::exchange::key(&self.connection, &json!({"kind":"backup"}))?;
                let result=self.mutate(request,|_|Ok(json!({"backupId":id,"filename":format!("cadence-finance-{}.sqlite3",&id[..16]),"snapshotKey":key})));
                if result.as_ref().is_err()
                    || result
                        .as_ref()
                        .ok()
                        .and_then(|v| v["result"]["backupId"].as_str())
                        != Some(id.as_str())
                {
                    let _ = std::fs::remove_file(path);
                }
                result
            }
            "finance.backup.restore" => {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "camelCase", deny_unknown_fields)]
                struct Restore {
                    data_hex: String,
                    preview_token: String,
                }
                let p: Restore = super::params(request.params.clone())?;
                let m = metadata(&self.connection)?;
                if request.expected_database_epoch != m.database_epoch {
                    return Err(FinanceError::new(
                        "stale_database_epoch",
                        "Finance was restored. This request cannot be replayed.",
                    ));
                }
                super::validate_request_id(&request.request_id)?;
                let used:bool=self.connection.query_row("SELECT EXISTS(SELECT 1 FROM request_results WHERE database_epoch=?1 AND request_id=?2)",params![m.database_epoch,request.request_id],|r|r.get(0))?;
                if used {
                    return Err(FinanceError::new(
                        "duplicate_request",
                        "This request ID was already committed in the current database.",
                    ));
                }
                if request.if_revision != m.finance_revision {
                    return Err(FinanceError::new(
                        "stale_revision",
                        "Finance changed. Preview restore again.",
                    ));
                }
                let input = json!({"dataHex":p.data_hex});
                if p.preview_token != super::exchange::token(&self.connection, &input)? {
                    return Err(FinanceError::new(
                        "stale_snapshot",
                        "Preview this backup again before restoring.",
                    ));
                }
                // The service mutex pauses all writers. Validate and rotate identity in a separate
                // database, then SQLite backup atomically replaces the live DB including its WAL.
                let (safety_id, safety) = self.create_backup("safety")?;
                super::workers::pause_restore(&self.connection)?;
                let safety_name = safety.file_name().unwrap().to_string_lossy().into_owned();
                let staged=self.with_backup_input(&input,|db|{
                    let tx=db.connection.unchecked_transaction()?;let mut restored=metadata(&tx)?;restored.database_epoch=new_epoch()?;
                    restored.finance_revision=restored.finance_revision.checked_add(1).filter(|v|*v<=MAX_REVISION).ok_or_else(||FinanceError::invalid("Restored revision cannot advance."))?;
                    tx.execute("UPDATE finance_meta SET database_epoch=?1,finance_revision=?2 WHERE id=1",params![restored.database_epoch,restored.finance_revision])?; super::workers::stage_restore(&self.connection,&tx,&restored.database_epoch)?;
                    let mut response=envelope(&restored,json!({"restored":true,"safetyBackup":safety_name,"safetyBackupId":safety_id,"remoteSync":"paused_reconcile_required"}));response["affectedScopes"]=json!(["all","database_epoch"]);
                    tx.execute("INSERT INTO request_results(request_id,database_epoch,payload,response) VALUES(?1,?2,?3,?4)",params![request.request_id,restored.database_epoch,json!({"method":request.method,"params":{"restoredFrom":super::exchange::token(&tx,&input)?}}).to_string(),response.to_string()])?;
                    tx.commit()?;
                    // Return a private consistent stage copy; no target writes until all validation passed.
                    let(_,path)=self.reserve_backup("ready")?;db.connection.backup("main",&path,None::<fn(rusqlite::backup::Progress)>)?;Ok((path,response))
                })?;
                let (path, response) = staged;
                let copied = (|| {
                    self.connection.restore(
                        "main",
                        &path,
                        None::<fn(rusqlite::backup::Progress)>,
                    )?;
                    Ok::<_, FinanceError>(response)
                })();
                let _ = std::fs::remove_file(path);
                copied
            }
            _ => Err(FinanceError::new(
                "unsupported",
                "This backup change is unavailable.",
            )),
        }
    }
    pub fn open(path: &Path) -> Result<Self, FinanceError> {
        let existed = path != Path::new(":memory:") && path.exists();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|_| {
                FinanceError::new("storage_error", "Could not open Finance storage.")
            })?;
        }
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(3))?;
        // Bounded page cache avoids random-read churn in large journal snapshots.
        connection.pragma_update(None, "cache_size", -65536)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let check: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if check != "ok" {
            return Err(FinanceError::new(
                "data_corrupt",
                "Finance storage failed its integrity check. No data was reset.",
            ));
        }
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            if existed {
                return Err(FinanceError::new(
                    "data_corrupt",
                    "An existing Finance file is uninitialized or unrecognized. No data was reset.",
                ));
            }
            let table_count: i64 = connection.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )?;
            if table_count != 0 {
                return Err(FinanceError::new(
                    "data_corrupt",
                    "This is not a recognized Finance database. No data was reset.",
                ));
            }
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(include_str!("migrations/001_initial.sql"))?;
            tx.execute(
                "INSERT INTO finance_meta VALUES (1, ?1, 0, 0)",
                [new_epoch()?],
            )?;
            tx.commit()?;
        } else if !(1..=8).contains(&version) {
            return Err(FinanceError::new(
                "unsupported",
                "Finance storage was created by a newer version of Cadence.",
            ));
        }
        // Validate required rows before enabling writes; never repair by resetting.
        let meta = metadata(&connection).map_err(|_| {
            FinanceError::new("data_corrupt", "Finance metadata is missing or invalid.")
        })?;
        if meta.database_epoch.len() != 64
            || !meta.database_epoch.bytes().all(|c| c.is_ascii_hexdigit())
            || !(0..=MAX_REVISION).contains(&meta.finance_revision)
            || !(0..=MAX_REVISION).contains(&meta.market_revision)
        {
            return Err(FinanceError::new(
                "data_corrupt",
                "Finance metadata is invalid.",
            ));
        }
        connection
            .query_row(
                "SELECT display_name FROM finance_settings WHERE id = 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .map_err(|_| {
                FinanceError::new("data_corrupt", "Finance settings are missing or invalid.")
            })?;
        if version < 8 {
            if version > 0 && path != Path::new(":memory:") {
                // Keep the sibling filename short enough for Windows temp/profile paths.
                let backup = path.with_file_name(format!(
                    "finance-v{version}-{}-{}.sqlite3",
                    &meta.database_epoch[..8],
                    &new_epoch()?[..16]
                ));
                if backup.exists() {
                    return Err(FinanceError::new(
                        "storage_error",
                        "Could not reserve a migration backup file.",
                    ));
                }
                connection.backup("main", backup, None::<fn(rusqlite::backup::Progress)>)?;
            }
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if version < 2 {
                tx.execute_batch(include_str!("migrations/002_cashflow.sql"))?;
            }
            if version < 3 {
                tx.execute_batch(include_str!("migrations/003_goals.sql"))?;
            }
            if version < 4 {
                tx.execute_batch(include_str!("migrations/004_budget.sql"))?;
            }
            if version < 5 {
                tx.execute_batch(include_str!("migrations/005_portfolio.sql"))?;
            }
            if version < 6 {
                tx.execute_batch(include_str!("migrations/006_debts.sql"))?;
            }
            if version < 7 {
                tx.execute_batch(include_str!("migrations/007_real_income.sql"))?;
                tx.execute_batch(include_str!("migrations/007_reports.sql"))?;
                tx.execute_batch(include_str!("migrations/007_exchange.sql"))?;
            }
            tx.execute_batch(include_str!("migrations/008_connections.sql"))?;
            tx.commit()?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        let backup_dir = if path == Path::new(":memory:") {
            std::env::temp_dir().join(format!("cadence-finance-backups-{}", &new_epoch()?[..16]))
        } else {
            path.parent().unwrap_or(Path::new(".")).join("backups")
        };
        Ok(Self {
            connection,
            backup_dir,
        })
    }

    pub fn mutate(
        &mut self,
        request: &MutationRequest,
        apply: impl FnOnce(&Transaction<'_>) -> Result<Value, FinanceError>,
    ) -> Result<Value, FinanceError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut meta = metadata(&tx)?;
        if request.expected_database_epoch != meta.database_epoch {
            return Err(FinanceError::new(
                "stale_database_epoch",
                "Finance was restored or replaced. Refresh before making changes.",
            ));
        }
        super::validate_request_id(&request.request_id)?;
        if !(0..=MAX_REVISION).contains(&request.if_revision) {
            return Err(FinanceError::invalid(
                "Revision must be a nonnegative safe integer.",
            ));
        }
        let payload =
            serde_json::to_string(&json!({"method":request.method,"params":request.params}))
                .map_err(|_| FinanceError::invalid("Invalid mutation payload."))?;
        let previous: Option<(String, String)> = tx.query_row(
            "SELECT payload, response FROM request_results WHERE request_id = ?1 AND database_epoch = ?2",
            params![request.request_id, meta.database_epoch], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        if let Some((original, response)) = previous {
            if original != payload {
                return Err(FinanceError::new(
                    "duplicate_request",
                    "This request ID was already used for a different change.",
                ));
            }
            return serde_json::from_str(&response).map_err(|_| {
                FinanceError::new("data_corrupt", "A saved Finance receipt is invalid.")
            });
        }
        if request.if_revision != meta.finance_revision {
            return Err(FinanceError::new(
                "stale_revision",
                "Finance has changed. Refresh before saving this draft.",
            ));
        }
        if meta.finance_revision == MAX_REVISION {
            return Err(FinanceError::new(
                "storage_error",
                "Finance revision limit reached.",
            ));
        }
        let before: i64 =
            tx.query_row("SELECT COALESCE(max(sequence),0) FROM events", [], |r| {
                r.get(0)
            })?;
        let result = apply(&tx)?;
        let mut changed = super::portfolio::changed_from(&tx, before)?;
        let market_only = request.method == "finance.assets.value";
        if request.method.starts_with("finance.assets.") && !market_only {
            changed = Some(
                request
                    .params
                    .get("date")
                    .and_then(Value::as_str)
                    .unwrap_or("0001-01-01")
                    .to_string(),
            );
        }
        if let Some(from) = changed {
            super::portfolio::validate_all(&tx, &from)?;
            super::portfolio::capture_snapshots(&tx, &from)?;
        }
        if market_only {
            super::portfolio::capture_snapshots_at_revision(
                &tx,
                request.params["date"].as_str().unwrap_or("0001-01-01"),
                false,
            )?;
        }
        meta.market_revision = metadata(&tx)?.market_revision;
        if !market_only {
            meta.finance_revision += 1;
        }
        tx.execute(
            "UPDATE finance_meta SET finance_revision = ?1 WHERE id = 1",
            [meta.finance_revision],
        )?;
        let mut response = envelope(&meta, result);
        response["affectedScopes"] = if request.method == "finance.settings.update"
            || request.method.starts_with("finance.goals.")
            || request.method.starts_with("finance.onboarding.")
        {
            json!(["settings", "goals", "overview", "reports", "realIncome"])
        } else {
            json!([
                "cashflow",
                "accounts",
                "categories",
                "recurring",
                "overview",
                "budget",
                "debts",
                "portfolio",
                "realIncome",
                "reports",
                "settings"
            ])
        };
        tx.execute("INSERT INTO request_results (request_id,database_epoch,payload,response) VALUES (?1,?2,?3,?4)",
            params![request.request_id,meta.database_epoch,payload,response.to_string()])?;
        tx.commit()?;
        Ok(response)
    }
}

fn schema(c: &Connection) -> Result<Vec<(String, String, String)>, FinanceError> {
    let mut s = c.prepare(
        "SELECT type,name,sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name",
    )?;
    let r = s
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(r)
}
fn validate_structure(c: &Connection, version: i64) -> Result<(), FinanceError> {
    if !(1..=8).contains(&version) {
        return Err(FinanceError::new(
            "unsupported",
            "The backup schema version is unsupported. Current Finance was kept.",
        ));
    }
    let trusted = Connection::open_in_memory()?;
    let migrations = [
        include_str!("migrations/001_initial.sql"),
        include_str!("migrations/002_cashflow.sql"),
        include_str!("migrations/003_goals.sql"),
        include_str!("migrations/004_budget.sql"),
        include_str!("migrations/005_portfolio.sql"),
        include_str!("migrations/006_debts.sql"),
    ];
    for sql in migrations.iter().take(version.min(6) as usize) {
        trusted.execute_batch(sql)?;
    }
    if version >= 7 {
        trusted.execute_batch(include_str!("migrations/007_real_income.sql"))?;
        trusted.execute_batch(include_str!("migrations/007_reports.sql"))?;
        trusted.execute_batch(include_str!("migrations/007_exchange.sql"))?;
    }
    if version >= 8 {
        trusted.execute_batch(include_str!("migrations/008_connections.sql"))?;
    }
    if schema(c)? != schema(&trusted)? {
        return Err(FinanceError::new(
            "data_corrupt",
            "The backup's Finance schema is not recognized. No data was reset.",
        ));
    }
    Ok(())
}
