mod budget;
mod cashflow;
mod debts;
mod exchange;
mod goals;
mod ledger;
mod ledger_validation;
mod money;
mod portfolio;
mod real_income;
mod reports;
mod storage;

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::Path, sync::Mutex};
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
}

pub struct FinanceService {
    database: Mutex<storage::Database>,
}
impl FinanceService {
    pub fn open(path: &Path) -> Result<Self, FinanceError> {
        Ok(Self {
            database: Mutex::new(storage::Database::open(path)?),
        })
    }

    pub fn query(&self, request: QueryRequest) -> Result<Value, FinanceError> {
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
                json!({"schemaVersion":7,"currency":"VND","storageReady":true,"businessDate":cashflow::today()})
            }
            "finance.settings.get" => {
                let _: EmptyParams = params(request.params)?;
                goals::settings(&tx)?
            }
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
                        json!({"found":true,"response":serde_json::from_str::<Value>(&raw).map_err(|_| FinanceError::new("data_corrupt", "A Finance receipt is damaged."))?})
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
        let mut db = self
            .database
            .lock()
            .map_err(|_| FinanceError::new("storage_error", "Finance service is unavailable."))?;
        if request.method.starts_with("finance.backup.") {
            return db.backup_mutate(&request);
        }
        db.mutate(&request, |tx| match request.method.as_str() {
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

#[derive(Default)]
pub struct FinanceState(Mutex<Option<FinanceService>>);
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
        let path = app
            .path()
            .app_data_dir()
            .map_err(|_| FinanceError::new("storage_error", "Could not locate Finance storage."))?
            .join("finance")
            .join("finance.sqlite3");
        *service = Some(FinanceService::open(&path)?);
    }
    run(service.as_ref().unwrap())
}
fn response(result: Result<Value, FinanceError>) -> Value {
    result.unwrap_or_else(|error| json!({"ok":false,"error":error}))
}

#[tauri::command]
pub async fn finance_query(app: tauri::AppHandle, request: QueryRequest) -> Value {
    match tauri::async_runtime::spawn_blocking(move || {
        response(with_service(&app, |service| service.query(request)))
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
            let _ = app.emit("finance-changed", json!({"databaseEpoch":saved["databaseEpoch"],"financeRevision":saved["financeRevision"],"marketRevision":saved["marketRevision"],"affectedScopes":saved["affectedScopes"]}));
        }
        response(result)
    }).await {
        Ok(value) => value,
        Err(_) => response(Err(FinanceError::new("outcome_unknown", "Finance save stopped; look up the request before retrying."))),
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
