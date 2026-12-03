pub mod agent_api;
#[cfg(test)]
mod agent_api_tests;
mod budget;
mod cashflow;
mod connection_validation;
mod debts;
mod exchange;
mod goals;
mod ledger;
mod ledger_validation;
mod market;
#[cfg(test)]
mod market_tests;
mod money;
mod portfolio;
#[cfg(debug_assertions)]
pub mod qa;
#[cfg(debug_assertions)]
mod qa_f10;
#[cfg(any(test, debug_assertions))]
mod qa_fixtures;
mod real_income;
mod relay_client;
mod reports;
mod secrets;
mod storage;
pub mod telegram_sync;
#[cfg(test)]
mod telegram_tests;
pub mod workers;
fn database_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, FinanceError> {
    #[cfg(debug_assertions)]
    if qa::enabled() {
        return qa::database_path();
    }
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|_| FinanceError::new("storage_error", "Could not locate Finance storage."))?
        .join("finance/finance.sqlite3"))
}

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager};

#[derive(Debug, Serialize)]
pub struct FinanceError {
    pub code: String,
    pub message: String,
}
impl FinanceError {
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn invalid(message: &str) -> Self {
        Self::new("invalid_params", message)
    }
}
impl From<rusqlite::Error> for FinanceError {
    fn from(error: rusqlite::Error) -> Self {
        if let rusqlite::Error::SqliteFailure(ref reason, _) = error {
            if matches!(
                reason.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            ) {
                return Self::new(
                    "data_corrupt",
                    "Finance storage is damaged. No data was reset.",
                );
            }
        }
        Self::new(
            "storage_error",
            "Finance could not read or save data. Keep your draft and try again.",
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryRequest {
    pub method: String,
    #[serde(default = "empty_params")]
    pub params: Value,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MutationRequest {
    pub method: String,
    pub params: Value,
    pub expected_database_epoch: String,
    pub if_revision: i64,
    pub request_id: String,
}
fn empty_params() -> Value {
    json!({})
}
fn validate_request_id(id: &str) -> Result<(), FinanceError> {
    if id.is_empty() || id.len() > 128 || !id.bytes().all(|c| (0x20..=0x7e).contains(&c)) {
        return Err(FinanceError::invalid(
            "Request ID must contain 1–128 printable ASCII characters.",
        ));
    }
    Ok(())
}
fn params<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, FinanceError> {
    serde_json::from_value(value)
        .map_err(|_| FinanceError::invalid("Invalid or unknown method parameters."))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyParams {}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReceiptQuery {
    request_id: String,
    expected_database_epoch: String,
    #[serde(default)]
    summary: bool,
}

pub struct FinanceService {
    database: Mutex<storage::Database>,
    sync_gate: Mutex<()>,
    secrets: secrets::SecretStore,
}
impl FinanceService {
    pub fn open(path: &Path) -> Result<Self, FinanceError> {
        Ok(Self {
            database: Mutex::new(storage::Database::open(path)?),
            sync_gate: Mutex::new(()),
            secrets: secrets::SecretStore::new(if path == Path::new(":memory:") {
                std::env::temp_dir().join(format!(
                    "cadence-qa-secrets-{}",
                    &storage::new_epoch()?[..16]
                ))
            } else {
                path.parent().unwrap_or(Path::new(".")).join("credentials")
            }),
        })
    }

    pub fn query(&self, request: QueryRequest) -> Result<Value, FinanceError> {
        if request.method == "finance.quotes.refresh" {
            let _: EmptyParams = params(request.params)?;
            return market::refresh(self);
        }
        let db = self
            .database
            .lock()
            .map_err(|_| FinanceError::new("storage_error", "Finance service is unavailable."))?;
        if request.method.starts_with("finance.backup.") {
            return db.backup_query(&request.method, request.params);
        }
        let tx = db.connection.unchecked_transaction()?;
        let meta = storage::metadata(&tx)?;
        let result = match request.method.as_str() {
            "finance.status" => {
                let _: EmptyParams = params(request.params)?;
                json!({"schemaVersion":8,"currency":"VND","storageReady":true,"businessDate":cashflow::today()})
            }
            "finance.settings.get" => {
                let _: EmptyParams = params(request.params)?;
                goals::settings(&tx)?
            }
            "finance.market.get" => {
                let _: EmptyParams = params(request.params)?;
                market::query(&tx)?
            }
            "finance.telegram.status" => {
                let _: EmptyParams = params(request.params)?;
                telegram_sync::status(&tx)?
            }
            "finance.sources.lookupItem" => telegram_sync::lookup(&tx, request.params)?,
            "finance.overview" | "finance.goals.preview" | "finance.goals.history" => {
                goals::query(&tx, &request.method, request.params)?
            }
            "finance.requests.get" => {
                let input: ReceiptQuery = params(request.params)?;
                if input.expected_database_epoch != meta.database_epoch {
                    return Err(FinanceError::new(
                        "stale_database_epoch",
                        "Refresh Finance before looking up a request in this database.",
                    ));
                }
                validate_request_id(&input.request_id)?;
                let receipt: Option<String> = tx.query_row(
                    "SELECT response FROM request_results WHERE request_id = ?1 AND database_epoch = ?2",
                    rusqlite::params![input.request_id, meta.database_epoch], |row| row.get(0),
                ).optional()?;
                match receipt {
                    Some(raw) => {
                        let mut receipt = serde_json::from_str::<Value>(&raw).map_err(|_| {
                            FinanceError::new("data_corrupt", "A Finance receipt is damaged.")
                        })?;
                        if input.summary {
                            let source = &receipt["result"];
                            let mut result = serde_json::Map::new();
                            for key in ["id", "entityId", "version", "parentId", "voided"] {
                                if let Some(value) = source.get(key) {
                                    result.insert(key.into(), value.clone());
                                }
                            }
                            receipt["result"] = Value::Object(result);
                            json!({"found":true,"summary":true,"requestId":input.request_id,"originalResponseBytes":raw.len(),"response":receipt})
                        } else {
                            json!({"found":true,"response":receipt})
                        }
                    }
                    None => json!({"found":false}),
                }
            }
            method if method.starts_with("finance.budget.") => {
                budget::query(&tx, method, request.params)?
            }
            method if portfolio::handles(method) => portfolio::query(&tx, method, request.params)?,
            method if method.starts_with("finance.debts.") => {
                debts::query(&tx, method, request.params)?
            }
            method if method.starts_with("finance.realIncome.") => {
                real_income::query(&tx, method, request.params)?
            }
            method if method.starts_with("finance.reports.") => {
                reports::query(&tx, method, request.params)?
            }
            "finance.export" => exchange::export(&tx, request.params)?,
            "finance.import.preview" => exchange::preview(&tx, request.params)?,
            _ => cashflow::query(&tx, &request.method, request.params)?,
        };
        tx.commit()?;
        let key = result.get("snapshotKey").cloned();
        let mut response = storage::envelope(&meta, result);
        if let Some(key) = key {
            response["snapshotKey"] = key;
        }
        Ok(response)
    }

    pub fn mutate(&self, request: MutationRequest) -> Result<Value, FinanceError> {
        let _restore_gate = if request.method == "finance.backup.restore" {
            Some(
                self.sync_gate
                    .lock()
                    .map_err(|_| relay_client::failure("storage_error"))?,
            )
        } else {
            None
        };
        let mut db = self
            .database
            .lock()
            .map_err(|_| FinanceError::new("storage_error", "Finance service is unavailable."))?;
        if request.method.starts_with("finance.backup.") {
            return db.backup_mutate(&request);
        }
        let fenced: bool = db.connection.query_row(
            "SELECT writer_fenced FROM relay_state WHERE id=1",
            [],
            |r| r.get(0),
        )?;
        if fenced {
            return Err(FinanceError::new("writer_handed_off","This desktop writer was handed off. Reconcile an authorized writer handoff before changing Finance."));
        }
        db.mutate(&request, |tx| match request.method.as_str() {
            method if method.starts_with("finance.market.") => {
                market::mutate(tx, method, request.params.clone())
            }
            "finance.settings.update" | "finance.goals.save" | "finance.onboarding.save" => {
                goals::mutate(tx, &request.method, request.params.clone())
            }
            method if method.starts_with("finance.budget.") => {
                budget::mutate(tx, method, request.params.clone())
            }
            method if portfolio::handles(method) => {
                portfolio::mutate(tx, method, request.params.clone())
            }
            method if method.starts_with("finance.debts.") => {
                debts::mutate(tx, method, request.params.clone())
            }
            method if method.starts_with("finance.realIncome.") => {
                real_income::mutate(tx, method, request.params.clone())
            }
            method if method.starts_with("finance.reports.") => {
                reports::mutate(tx, method, request.params.clone())
            }
            "finance.import.commit" => exchange::commit(tx, request.params.clone()),
            _ => cashflow::mutate(tx, &request.method, request.params.clone()),
        })
    }
}

#[tauri::command]
pub async fn finance_connect(
    app: tauri::AppHandle,
    action: String,
    params: Value,
    expected_database_epoch: String,
) -> Value {
    match tauri::async_runtime::spawn_blocking(move || {
        response(with_service(&app, |s| {
            let _gate = s
                .sync_gate
                .lock()
                .map_err(|_| relay_client::failure("storage_error"))?;
            {
                let db = s
                    .database
                    .lock()
                    .map_err(|_| relay_client::failure("storage_error"))?;
                if storage::metadata(&db.connection)?.database_epoch != expected_database_epoch {
                    return Err(relay_client::failure("stale_database_epoch"));
                }
            }
            let result = telegram_sync::action(s, &action, params)?;
            let db = s
                .database
                .lock()
                .map_err(|_| relay_client::failure("storage_error"))?;
            Ok(storage::envelope(
                &storage::metadata(&db.connection)?,
                result,
            ))
        }))
    })
    .await
    {
        Ok(v) => v,
        Err(_) => response(Err(relay_client::failure("outcome_unknown"))),
    }
}

#[derive(Default)]
pub struct FinanceState(Mutex<Option<Arc<FinanceService>>>);
fn with_service(
    app: &tauri::AppHandle,
    run: impl FnOnce(&FinanceService) -> Result<Value, FinanceError>,
) -> Result<Value, FinanceError> {
    let state = app.state::<FinanceState>();
    let mut service = state
        .0
        .lock()
        .map_err(|_| FinanceError::new("storage_error", "Finance service is unavailable."))?;
    if service.is_none() {
        let path = database_path(app)?;
        *service = Some(Arc::new(FinanceService::open(&path)?));
    }
    let owned = service.as_ref().unwrap().clone();
    drop(service);
    run(&owned)
}
fn response(result: Result<Value, FinanceError>) -> Value {
    result.unwrap_or_else(|error| json!({"ok":false,"error":error}))
}
fn emit_change(app: &tauri::AppHandle, saved: &Value) {
    let _ = app.emit("finance-changed", json!({"databaseEpoch":saved["databaseEpoch"],"financeRevision":saved["financeRevision"],"marketRevision":saved["marketRevision"],"affectedScopes":saved["affectedScopes"]}));
}

#[tauri::command]
pub async fn finance_query(app: tauri::AppHandle, request: QueryRequest) -> Value {
    match tauri::async_runtime::spawn_blocking(move || {
        let refresh=request.method=="finance.quotes.refresh";
        let result=with_service(&app, |service| service.query(request));
        if refresh{if let Ok(ref r)=result{let _=app.emit("finance-changed",json!({"databaseEpoch":r["databaseEpoch"],"financeRevision":r["financeRevision"],"marketRevision":r["marketRevision"],"affectedScopes":["portfolio","overview","reports","settings"]}));}}
        response(result)
    })
    .await
    {
        Ok(value) => value,
        Err(_) => response(Err(FinanceError::new(
            "storage_error",
            "Finance query failed.",
        ))),
    }
}
#[tauri::command]
pub async fn finance_mutate(app: tauri::AppHandle, request: MutationRequest) -> Value {
    match tauri::async_runtime::spawn_blocking(move || {
        let result = with_service(&app, |service| service.mutate(request));
        if let Ok(ref saved) = result {
            emit_change(&app, saved);
        }
        response(result)
    })
    .await
    {
        Ok(value) => value,
        Err(_) => response(Err(FinanceError::new(
            "outcome_unknown",
            "Finance save stopped; look up the request before retrying.",
        ))),
    }
}

#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod cashflow_tests;
#[cfg(test)]
mod debts_tests;
#[cfg(test)]
mod exchange_tests;
#[cfg(test)]
mod f10_tests;
#[cfg(test)]
mod goals_tests;
#[cfg(test)]
mod ledger_validation_tests;
#[cfg(test)]
mod portfolio_tests;
#[cfg(test)]
mod real_income_tests;
#[cfg(test)]
mod reports_tests;
#[cfg(test)]
mod review_regressions;
#[cfg(test)]
mod tests;
