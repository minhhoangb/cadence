//! Business-only Agent adapter. The catalog is also used by offline CLI help.
use super::*;
use std::sync::OnceLock;
fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../../src/finance-agent-catalog.json"))
            .expect("compiled Finance catalog")
    })
}
fn invalid() -> FinanceError {
    FinanceError::invalid("Invalid or unknown Finance parameters. Use help for this method.")
}
fn validate(method: &str, input: &Value) -> Result<bool, FinanceError> {
    let schema = catalog().get(method).ok_or_else(|| {
        FinanceError::new("method_not_found", "Unknown Finance method. Use help.")
    })?;
    let p = input.as_object().ok_or_else(invalid)?;
    for key in schema["required"].as_array().unwrap() {
        if !p.contains_key(key.as_str().unwrap()) {
            return Err(invalid());
        }
    }
    for (key, value) in p {
        let t = schema["params"]
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let valid = (t.ends_with('?') && value.is_null())
            || match t.trim_end_matches('?') {
                "string" => value.is_string(),
                "boolean" => value.is_boolean(),
                "object" => value.is_object(),
                "array" => value.is_array(),
                "integer" => value
                    .as_i64()
                    .is_some_and(|n| n.abs_diff(0) <= 9_007_199_254_740_991),
                _ => false,
            };
        if !valid {
            return Err(invalid());
        }
        if matches!(key.as_str(), "offset" | "costOffset" | "sourceOffset")
            && value.as_u64().is_none_or(|n| n > u32::MAX as u64)
        {
            return Err(invalid());
        }
        if matches!(key.as_str(), "limit" | "costLimit" | "sourceLimit")
            && value.as_u64().is_none_or(|n| !(1..=100).contains(&n))
        {
            return Err(invalid());
        }
        if key == "ifRevision" && value.as_u64().is_none() {
            return Err(invalid());
        }
    }
    if let Some(fields) = p.get("fields") {
        let allowed = schema["fields"].as_array().ok_or_else(invalid)?;
        if fields
            .as_array()
            .unwrap()
            .iter()
            .any(|f| !f.is_string() || !allowed.contains(f))
        {
            return Err(invalid());
        }
    }
    Ok(schema["kind"] == "mutation")
}
fn project(page: &mut Value, fields: &[Value]) {
    if fields.is_empty() {
        return;
    }
    if let Some(items) = page["items"].as_array_mut() {
        for item in items {
            *item = Value::Object(
                fields
                    .iter()
                    .map(|f| {
                        let k = f.as_str().unwrap();
                        (k.into(), item.get(k).cloned().unwrap_or(Value::Null))
                    })
                    .collect(),
            );
        }
    }
}
pub(super) fn execute(
    service: &FinanceService,
    method: &str,
    input: Value,
) -> Result<Value, FinanceError> {
    let mutation = validate(method, &input)?;
    let mut p = input.as_object().unwrap().clone();
    if mutation {
        let epoch = p.remove("expectedDatabaseEpoch").unwrap();
        let revision = p.remove("ifRevision").unwrap();
        let id = p.remove("requestId").unwrap();
        return service.mutate(params(json!({"method":method,"params":p,"expectedDatabaseEpoch":epoch,"ifRevision":revision,"requestId":id}))?);
    }
    // Projection stays native and does not alter domain filters, counts or snapshot metadata.
    let fields = p.remove("fields").unwrap_or_else(|| json!([]));
    let get_list = match method {
        "finance.accounts.get" => Some("finance.accounts.list"),
        "finance.categories.get" => Some("finance.categories.list"),
        "finance.assets.get" => Some("finance.assets.list"),
        "finance.debts.get" => Some("finance.debts.list"),
        _ => None,
    };
    let target = if let Some(list) = get_list {
        p.insert("limit".into(), json!(1));
        if !method.starts_with("finance.debts.") {
            p.insert("includeArchived".into(), json!(true));
        }
        list
    } else {
        method
    };
    let mut response = service.query(QueryRequest {
        method: target.into(),
        params: Value::Object(p),
    })?;
    if get_list.is_some() {
        response["result"] = response["result"]["items"]
            .as_array()
            .and_then(|rows| rows.first())
            .cloned()
            .ok_or_else(|| FinanceError::new("not_found", "Finance item was not found."))?;
    } else {
        let page = match method {
            "finance.cashflow.workspace" | "finance.portfolio.get" => {
                &mut response["result"]["transactions"]
            }
            _ => &mut response["result"],
        };
        project(page, fields.as_array().unwrap());
    }
    Ok(response)
}

#[tauri::command]
pub async fn finance_agent(app: tauri::AppHandle, method: String, params: Value) -> Value {
    match tauri::async_runtime::spawn_blocking(move || {
        let mutation = match validate(&method, &params) {
            Ok(v) => v,
            Err(e) => return response(Err(e)),
        };
        let result = with_service(&app, |s| execute(s, &method, params));
        if mutation {
            if let Ok(ref saved) = result {
                emit_change(&app, saved);
            }
        }
        response(result)
    })
    .await
    {
        Ok(v) => v,
        Err(_) => response(Err(FinanceError::new(
            "outcome_unknown",
            "Finance operation stopped. Look up the original request before retrying.",
        ))),
    }
}
