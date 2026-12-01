use super::{
    cashflow,
    money::{parse_decimal, parse_money},
    params, storage, FinanceError,
};
use rusqlite::{
    params_from_iter,
    types::{Value as SqlValue, ValueRef},
    Connection, Transaction,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{Hash, Hasher},
};

fn invalid(s: &str) -> FinanceError {
    FinanceError::invalid(s)
}
pub fn token(c: &Connection, input: &Value) -> Result<String, FinanceError> {
    let m = storage::metadata(c)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    json!([
        m.database_epoch,
        m.finance_revision,
        m.market_revision,
        input
    ])
    .to_string()
    .hash(&mut h);
    Ok(format!("{:016x}", h.finish()))
}
pub fn key(c: &Connection, scope: &Value) -> Result<Value, FinanceError> {
    let m = storage::metadata(c)?;
    Ok(
        json!({"databaseEpoch":m.database_epoch,"financeRevision":m.finance_revision,"marketRevision":m.market_revision,"formulaVersion":7,"valuationAsOf":cashflow::today(),"businessCutoff":cashflow::today(),"timezone":"Asia/Ho_Chi_Minh","scopeHash":token(c,scope)?}),
    )
}
fn check_key(c: &Connection, input: &Value, k: &Option<Value>) -> Result<(), FinanceError> {
    if let Some(k) = k {
        if *k != key(c, input)? {
            return Err(FinanceError::new(
                "stale_snapshot",
                "Finance changed during export. Start a new export.",
            ));
        }
    }
    Ok(())
}

// The allowlist comes from our compiled schema, never the archive's SQL or names.
pub fn tables(c: &Connection) -> Result<Vec<String>, FinanceError> {
    let mut s=c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('schema_migrations','finance_meta','request_results','relay_state','remote_command_permits','sync_outbox','market_status','relay_reconciliation_log') ORDER BY name")?;
    let r = s
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(r)
}
fn columns(c: &Connection, t: &str) -> Result<Vec<(String, String, bool)>, FinanceError> {
    let mut s = c.prepare(&format!("PRAGMA table_info(\"{t}\")"))?;
    let r = s
        .query_map([], |r| Ok((r.get(1)?, r.get(2)?, r.get::<_, i64>(5)? > 0)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(r)
}
fn row_values(row: &rusqlite::Row<'_>, n: usize) -> Result<Vec<Value>, rusqlite::Error> {
    (0..n)
        .map(|i| {
            Ok(match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n.to_string()),
                ValueRef::Text(s) => {
                    json!(std::str::from_utf8(s).map_err(|_| rusqlite::Error::InvalidQuery)?)
                }
                _ => return Err(rusqlite::Error::InvalidQuery),
            })
        })
        .collect()
}
fn archive(c: &Connection) -> Result<Value, FinanceError> {
    let mut out = serde_json::Map::new();
    for t in tables(c)? {
        let cols = columns(c, &t)?;
        let mut s = c.prepare(&format!("SELECT * FROM \"{t}\" ORDER BY rowid"))?;
        let rows = s
            .query_map([], |r| row_values(r, cols.len()))?
            .collect::<Result<Vec<_>, _>>()?;
        out.insert(
            t,
            json!({"columns":cols.iter().map(|x|&x.0).collect::<Vec<_>>(),"rows":rows}),
        );
    }
    Ok(
        json!({"format":"nhip-finance","archiveVersion":1,"schemaVersion":8,"currency":"VND","source":storage::metadata(c)?,"tables":out}),
    )
}
pub fn csv_cell(s: &str) -> String {
    let dangerous = s
        .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .starts_with(['=', '+', '-', '@']);
    let v = if dangerous { format!("'{s}") } else { s.into() };
    format!("\"{}\"", v.replace('"', "\"\""))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Export {
    format: String,
    #[serde(default)]
    table: Option<String>,
    #[serde(default)]
    offset: u64,
    #[serde(default = "chunk")]
    limit: u32,
    #[serde(default)]
    snapshot_key: Option<Value>,
}
fn chunk() -> u32 {
    1000
}
pub fn export(c: &Connection, input: Value) -> Result<Value, FinanceError> {
    let p: Export = params(input)?;
    let scope = json!({"format":p.format,"table":p.table});
    check_key(c, &scope, &p.snapshot_key)?;
    let k = key(c, &scope)?;
    if p.format == "json" {
        if p.table.is_some() || p.offset != 0 {
            return Err(invalid(
                "JSON archive always contains the complete history.",
            ));
        }
        return Ok(json!({"content":archive(c)?.to_string(),"snapshotKey":k}));
    }
    if p.format != "csv" || p.limit == 0 || p.limit > 10000 || p.offset > i64::MAX as u64 {
        return Err(invalid("Use JSON or CSV with chunks of 1–10000 rows."));
    }
    let table = p.table.unwrap_or_else(|| "events".into());
    if table == "archive" {
        return archive_csv(c, p.offset, p.limit, k);
    }
    if !tables(c)?.contains(&table) {
        return Err(invalid("Choose a Finance export table."));
    }
    let cols = columns(c, &table)?;
    let total: i64 = c.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
        r.get(0)
    })?;
    let mut s = c.prepare(&format!(
        "SELECT * FROM \"{table}\" ORDER BY rowid LIMIT ?1 OFFSET ?2"
    ))?;
    let rows = s
        .query_map(rusqlite::params![p.limit, p.offset as i64], |r| {
            row_values(r, cols.len())
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let header = cols
        .iter()
        .map(|x| csv_cell(&x.0))
        .collect::<Vec<_>>()
        .join(",")
        + "\r\n";
    let mut content = if p.offset == 0 {
        format!("\u{feff}{header}")
    } else {
        String::new()
    };
    for row in &rows {
        content.push_str(
            &row.iter()
                .map(|v| csv_cell(v.as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(","),
        );
        content.push_str("\r\n");
    }
    let next = p.offset + rows.len() as u64;
    Ok(
        json!({"content":content,"header":header,"total":total,"nextOffset":if next<(total as u64){Some(next)}else{None},"snapshotKey":k}),
    )
}

pub fn parse_csv(content: &str, delimiter: char) -> Result<Vec<Vec<String>>, FinanceError> {
    if ![',', ';', '\t'].contains(&delimiter) {
        return Err(invalid("Use comma, semicolon or tab as delimiter."));
    }
    let mut rows = vec![];
    let mut row = vec![];
    let mut field = String::new();
    let mut chars = content.trim_start_matches('\u{feff}').chars().peekable();
    let mut quoted = false;
    let mut closed = false;
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        if closed && ch != delimiter && ch != '\r' && ch != '\n' {
            return Err(invalid("Unexpected characters after a quoted CSV field."));
        }
        if ch == '"' {
            if !field.is_empty() || closed {
                return Err(invalid("Quote must begin a CSV field."));
            }
            quoted = true;
        } else if ch == delimiter {
            row.push(std::mem::take(&mut field));
            closed = false;
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            if row.iter().any(|s| !s.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
            closed = false;
        } else {
            field.push(ch);
        }
    }
    if quoted {
        return Err(invalid("Unclosed CSV quoted field."));
    }
    if !field.is_empty() || !row.is_empty() || closed {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

fn archive_csv(c: &Connection, offset: u64, limit: u32, k: Value) -> Result<Value, FinanceError> {
    let mut meta = serde_json::Map::new();
    let mut counts = vec![];
    let mut total = 1u64;
    for t in tables(c)? {
        let cols = columns(c, &t)?.into_iter().map(|x| x.0).collect::<Vec<_>>();
        let n: i64 = c.query_row(&format!("SELECT count(*) FROM \"{t}\""), [], |r| r.get(0))?;
        total += n as u64;
        meta.insert(
            t.clone(),
            json!({"columns":cols,"rows":[],"rowCount":n.to_string()}),
        );
        counts.push((t, cols, n as u64));
    }
    let manifest = json!({"format":"nhip-finance","archiveVersion":1,"schemaVersion":8,"currency":"VND","source":storage::metadata(c)?,"tables":meta});
    let header = "nhip_finance_table,columns,row\r\n";
    let mut content = if offset == 0 {
        format!("\u{feff}{header}")
    } else {
        String::new()
    };
    let mut skip = offset;
    let mut written = 0u64;
    if skip == 0 {
        content.push_str(
            &[
                csv_cell("__manifest__"),
                csv_cell(""),
                csv_cell(&manifest.to_string()),
            ]
            .join(","),
        );
        content.push_str("\r\n");
        written += 1;
    } else {
        skip -= 1;
    }
    for (t, cols, n) in counts {
        if written == u64::from(limit) {
            break;
        }
        if skip >= n {
            skip -= n;
            continue;
        }
        let mut q = c.prepare(&format!(
            "SELECT * FROM \"{t}\" ORDER BY rowid LIMIT ?1 OFFSET ?2"
        ))?;
        for row in q.query_map(
            rusqlite::params![(u64::from(limit) - written) as i64, skip as i64],
            |r| row_values(r, cols.len()),
        )? {
            content.push_str(
                &[
                    csv_cell(&t),
                    csv_cell(&serde_json::to_string(&cols).unwrap()),
                    csv_cell(&serde_json::to_string(&row?).unwrap()),
                ]
                .join(","),
            );
            content.push_str("\r\n");
            written += 1;
        }
        skip = 0;
    }
    let next = offset + written;
    Ok(
        json!({"content":content,"header":header,"total":total,"nextOffset":if next<total{Some(next)}else{None},"snapshotKey":k}),
    )
}

fn csv_archive_input(p: &Import) -> Result<Import, FinanceError> {
    let rows = parse_csv(&p.content, ',')?;
    if rows.first()
        != Some(&vec![
            "nhip_finance_table".to_owned(),
            "columns".to_owned(),
            "row".to_owned(),
        ])
        || rows
            .get(1)
            .is_none_or(|r| r.len() != 3 || r[0] != "__manifest__")
    {
        return Err(invalid("This is not a complete Cadence CSV archive."));
    }
    let mut manifest: Value = serde_json::from_str(&rows[1][2])
        .map_err(|_| invalid("CSV archive manifest is invalid."))?;
    let tables = manifest["tables"]
        .as_object_mut()
        .ok_or_else(|| invalid("CSV archive tables are missing."))?;
    for row in rows.iter().skip(2) {
        if row.len() != 3 {
            return Err(invalid("CSV archive row must have three fields."));
        }
        let t = tables
            .get_mut(&row[0])
            .ok_or_else(|| invalid("CSV archive contains an unknown table."))?;
        let cols: Value = serde_json::from_str(&row[1])
            .map_err(|_| invalid("CSV archive columns are invalid."))?;
        if t["columns"] != cols {
            return Err(invalid("CSV archive columns differ from the manifest."));
        }
        let value: Value =
            serde_json::from_str(&row[2]).map_err(|_| invalid("CSV archive row is invalid."))?;
        t["rows"]
            .as_array_mut()
            .ok_or_else(|| invalid("CSV archive rows are invalid."))?
            .push(value);
    }
    for (name, table) in tables.iter() {
        let expected = table["rowCount"]
            .as_str()
            .ok_or_else(|| invalid("CSV archive is missing completeness counts."))?;
        let count = parse_money(expected)?;
        if count < 0
            || table["rows"]
                .as_array()
                .is_none_or(|rows| rows.len() as u64 != count as u64)
        {
            return Err(invalid(&format!(
                "CSV archive is incomplete for {name}. No rows were committed."
            )));
        }
    }
    let mut input = p.clone();
    input.format = "json".into();
    input.content = manifest.to_string();
    Ok(input)
}
fn locale_money(s: &str, locale: &str) -> Result<String, FinanceError> {
    if locale == "canonical" {
        parse_money(s)?;
        return Ok(s.into());
    }
    let (group, decimal) = match locale {
        "en-US" => (',', '.'),
        "vi-VN" => ('.', ','),
        _ => return Err(invalid("Select canonical, en-US or vi-VN locale.")),
    };
    let (integer, fraction) = s
        .split_once(decimal)
        .map_or((s, None), |(a, b)| (a, Some(b)));
    if fraction.is_some_and(|f| f.is_empty() || !f.bytes().all(|b| b == b'0')) {
        return Err(invalid("VND must have no fractional amount."));
    }
    let unsigned = integer.strip_prefix('-').unwrap_or(integer);
    let parts = unsigned.split(group).collect::<Vec<_>>();
    if parts.len() > 1
        && (parts[0].is_empty() || parts[0].len() > 3 || parts.iter().skip(1).any(|p| p.len() != 3))
    {
        return Err(invalid(
            "Invalid thousands grouping for the selected locale.",
        ));
    }
    let result = integer.replace(group, "");
    parse_money(&result)?;
    Ok(result)
}
fn locale_date(s: &str, locale: &str) -> Result<String, FinanceError> {
    if cashflow::date(s).is_ok() {
        return Ok(s.into());
    }
    let format = match locale {
        "en-US" => "%m/%d/%Y",
        "vi-VN" => "%d/%m/%Y",
        _ => return Err(invalid("Canonical dates use YYYY-MM-DD.")),
    };
    let date = chrono::NaiveDate::parse_from_str(s, format)
        .map_err(|_| invalid("Invalid date for the selected locale."))?;
    let canonical = date.format("%Y-%m-%d").to_string();
    cashflow::date(&canonical)?;
    Ok(canonical)
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Import {
    format: String,
    content: String,
    #[serde(default)]
    source: String,
    #[serde(default = "canonical")]
    locale: String,
    #[serde(default = "comma")]
    delimiter: String,
    #[serde(default)]
    mapping: BTreeMap<String, String>,
    #[serde(default)]
    defaults: BTreeMap<String, String>,
    #[serde(default = "reject")]
    duplicate_policy: String,
    #[serde(default)]
    preview_token: Option<String>,
}
fn canonical() -> String {
    "canonical".into()
}
fn comma() -> String {
    ",".into()
}
fn reject() -> String {
    "reject".into()
}
fn unsigned_input(input: &Value) -> Value {
    let mut v = input.clone();
    v.as_object_mut().unwrap().remove("previewToken");
    v
}
fn csv_apply(tx: &Transaction<'_>, p: &Import) -> Result<Value, FinanceError> {
    if p.source.trim().is_empty() || p.source.len() > 200 {
        return Err(invalid(
            "CSV import needs a source identifier of 1–200 characters.",
        ));
    }
    if !["reject", "skip"].contains(&p.duplicate_policy.as_str()) {
        return Err(invalid("Choose reject or skip for duplicate external IDs."));
    }
    if p.delimiter.chars().count() != 1 {
        return Err(invalid("Select one CSV delimiter."));
    }
    let rows = parse_csv(&p.content, p.delimiter.chars().next().unwrap())?;
    let header = rows.first().ok_or_else(|| invalid("CSV is empty."))?;
    if header.iter().collect::<BTreeSet<_>>().len() != header.len() {
        return Err(invalid("CSV column names must be unique."));
    }
    let allowed = [
        "date",
        "kind",
        "amount",
        "accountId",
        "categoryId",
        "externalId",
        "note",
        "source",
        "incomeGroup",
        "payee",
    ];
    for (k, v) in &p.mapping {
        if !allowed.contains(&k.as_str()) || !header.contains(v) {
            return Err(invalid("Mapping contains an unknown field or column."));
        }
    }
    for k in p.defaults.keys() {
        if !allowed.contains(&k.as_str()) || ["amount", "date", "externalId"].contains(&k.as_str())
        {
            return Err(invalid("Invalid import default field."));
        }
    }
    let mut valid = 0u64;
    let mut duplicates = 0u64;
    let mut errors = vec![];
    let mut event_ids = vec![];
    let (mut income, mut expense) = (0i128, 0i128);
    let mut sample = vec![];
    for (index, row) in rows.iter().enumerate().skip(1) {
        tx.execute_batch("SAVEPOINT import_row")?;
        let result = (|| -> Result<Option<Value>, FinanceError> {
            if row.len() != header.len() {
                return Err(invalid("CSV row has a different number of columns."));
            }
            let value = |k: &str| -> String {
                p.mapping
                    .get(k)
                    .and_then(|col| header.iter().position(|h| h == col))
                    .map(|i| row[i].clone())
                    .filter(|v| !v.is_empty())
                    .or_else(|| p.defaults.get(k).cloned())
                    .unwrap_or_default()
            };
            let external = value("externalId");
            if !external.is_empty() {
                let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM import_external_ids WHERE source=?1 AND external_id=?2)",rusqlite::params![p.source,external],|r|r.get(0))?;
                if exists {
                    duplicates += 1;
                    if p.duplicate_policy == "skip" {
                        return Ok(None);
                    }
                    return Err(invalid("Duplicate source/external ID."));
                }
            }
            let kind = value("kind");
            if !["income", "expense"].contains(&kind.as_str()) {
                return Err(invalid(
                    "CSV supports income and expense; other domains use full JSON archives.",
                ));
            }
            let amount = locale_money(&value("amount"), &p.locale)?;
            let account = value("accountId");
            let mut entry = json!({"kind":kind,"amount":amount,"accountId":if account.is_empty(){"account-default"}else{&account},"date":locale_date(&value("date"),&p.locale)?,"note":value("note"),"payee":value("payee"),"source":value("source")});
            if kind == "income" {
                let group = value("incomeGroup");
                entry["incomeGroup"] = json!(if group.is_empty() { "active" } else { &group });
            } else {
                let category = value("categoryId");
                entry["categoryId"] = json!(if category.is_empty() {
                    "category-unknown"
                } else {
                    &category
                });
            }
            let e = cashflow::mutate(tx, "finance.cashflow.create", entry)?;
            if !external.is_empty() {
                tx.execute(
                    "INSERT INTO import_external_ids(source,external_id,event_id) VALUES(?1,?2,?3)",
                    rusqlite::params![p.source, external, e["id"].as_str().unwrap()],
                )?;
            }
            Ok(Some(
                json!({"id":e["id"],"date":e["date"],"kind":e["kind"],"amount":e["amount"],"accountId":e["accountId"],"categoryId":e["categoryId"]}),
            ))
        })();
        match result {
            Ok(Some(item)) => {
                valid += 1;
                event_ids.push(item["id"].clone());
                let n = i128::from(parse_money(item["amount"].as_str().unwrap())?);
                if item["kind"] == "income" {
                    income += n;
                } else {
                    expense += n;
                }
                if sample.len() < 20 {
                    sample.push(item);
                }
                tx.execute_batch("RELEASE import_row")?;
            }
            Ok(None) => tx.execute_batch("RELEASE import_row")?,
            Err(e) => {
                tx.execute_batch("ROLLBACK TO import_row; RELEASE import_row")?;
                errors.push(json!({"row":index+1,"message":e.message}));
            }
        }
    }
    Ok(
        json!({"validRows":valid,"duplicates":duplicates,"errors":errors,"canCommit":errors.is_empty(),"eventIds":event_ids,"summary":{"income":cashflow::money_string(income)?,"expense":cashflow::money_string(expense)?,"netCashflow":cashflow::money_string(income-expense)?,"sample":sample,"sampleLimit":20,"totalValidRows":valid,"allRowsValidated":true,"scope":"Only new rows; duplicate rows selected for skipping are excluded. Sample displays at most20 rows."}}),
    )
}

fn sql_value(v: &Value, kind: &str) -> Result<SqlValue, FinanceError> {
    if v.is_null() {
        return Ok(SqlValue::Null);
    }
    let s = v
        .as_str()
        .ok_or_else(|| invalid("Archive scalar values must be exact strings or null."))?;
    match kind {
        "INTEGER" => Ok(SqlValue::Integer(parse_money(s)?)),
        "TEXT" => Ok(SqlValue::Text(s.into())),
        _ => Err(invalid("Unsupported archive column type.")),
    }
}
fn json_apply(tx: &Transaction<'_>, p: &Import) -> Result<Value, FinanceError> {
    let mut a: Value =
        serde_json::from_str(&p.content).map_err(|_| invalid("Invalid JSON archive."))?;
    if a["schemaVersion"] == 7 {
        let baseline = storage::Database::open(std::path::Path::new(":memory:"))?;
        let template = archive(&baseline.connection)?;
        let new_tables = [
            "market_config",
            "market_mappings",
            "market_evidence",
            "fx_rates",
            "remote_command_receipts",
            "remote_source_links",
        ];
        let input = a["tables"]
            .as_object_mut()
            .ok_or_else(|| invalid("Archive tables are missing."))?;
        let expected = tables(tx)?
            .into_iter()
            .filter(|t| !new_tables.contains(&t.as_str()))
            .collect::<BTreeSet<_>>();
        if input.keys().cloned().collect::<BTreeSet<_>>() != expected {
            return Err(invalid("Legacy archive tables do not match schema7."));
        }
        for name in new_tables {
            input.insert(name.into(), template["tables"][name].clone());
        }
        a["schemaVersion"] = json!(8);
    }
    if a["format"] != "nhip-finance"
        || a["archiveVersion"] != 1
        || a["schemaVersion"] != 8
        || a["currency"] != "VND"
    {
        return Err(invalid("Unsupported Finance archive format/version."));
    }
    let input = a["tables"]
        .as_object()
        .ok_or_else(|| invalid("Archive tables are missing."))?;
    let allowed = tables(tx)?;
    if input.keys().collect::<BTreeSet<_>>() != allowed.iter().collect::<BTreeSet<_>>() {
        return Err(invalid(
            "Archive must contain exactly the supported Finance tables.",
        ));
    }
    tx.execute_batch("PRAGMA defer_foreign_keys=ON")?;
    let mut valid = 0u64;
    let mut duplicates = 0u64;
    let baseline = storage::Database::open(std::path::Path::new(":memory:"))?;
    let quotes_before: i64 = tx.query_row("SELECT count(*) FROM asset_values", [], |r| r.get(0))?;
    let pristine = archive(tx)?["tables"] == archive(&baseline.connection)?["tables"];
    if pristine {
        for t in &allowed {
            tx.execute(&format!("DELETE FROM \"{t}\""), [])?;
        }
    }
    for t in allowed {
        let cols = columns(tx, &t)?;
        let table = &input[&t];
        if table["columns"] != json!(cols.iter().map(|c| &c.0).collect::<Vec<_>>()) {
            return Err(invalid(
                "Archive columns do not match this Finance version.",
            ));
        }
        let rows = table["rows"]
            .as_array()
            .ok_or_else(|| invalid("Archive rows are missing."))?;
        let names = cols
            .iter()
            .map(|c| format!("\"{}\"", c.0))
            .collect::<Vec<_>>()
            .join(",");
        let marks = vec!["?"; cols.len()].join(",");
        for r in rows {
            let row = r
                .as_array()
                .ok_or_else(|| invalid("Archive row is invalid."))?;
            if row.len() != cols.len() {
                return Err(invalid("Archive row length is invalid."));
            }
            let values = row
                .iter()
                .zip(&cols)
                .map(|(v, c)| sql_value(v, &c.1))
                .collect::<Result<Vec<_>, _>>()?;
            let keys = cols
                .iter()
                .enumerate()
                .filter(|(_, c)| c.2)
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if keys.is_empty() {
                return Err(invalid("Archive table has no stable key."));
            }
            let conditions = keys
                .iter()
                .map(|i| format!("\"{}\" IS ?", cols[*i].0))
                .collect::<Vec<_>>()
                .join(" AND ");
            let identity = keys.iter().map(|i| values[*i].clone()).collect::<Vec<_>>();
            let mut s = tx.prepare(&format!("SELECT * FROM \"{t}\" WHERE {conditions}"))?;
            let existing = s
                .query_map(params_from_iter(identity), |r| row_values(r, cols.len()))?
                .next()
                .transpose()?;
            drop(s);
            if let Some(old) = existing {
                if old == *row {
                    duplicates += 1;
                    continue;
                }
                return Err(invalid(&format!(
                    "Archive conflicts with an existing {t} key. No data was overwritten."
                )));
            }
            tx.execute(
                &format!("INSERT INTO \"{t}\" ({names}) VALUES ({marks})"),
                params_from_iter(values),
            )?;
            valid += 1;
        }
    }
    let quotes_after: i64 = tx.query_row("SELECT count(*) FROM asset_values", [], |r| r.get(0))?;
    if quotes_after > quotes_before {
        let market = storage::metadata(tx)?.market_revision;
        if market == storage::MAX_REVISION {
            return Err(invalid("Market revision cannot advance."));
        }
        tx.execute(
            "UPDATE finance_meta SET market_revision=market_revision+1 WHERE id=1",
            [],
        )?;
    }
    tx.execute("UPDATE market_config SET auto_prices=0 WHERE id=1", [])?;
    validate_data(tx)?;
    let valuation = super::portfolio::value_portfolio(tx, &cashflow::today())?;
    let table_counts = input
        .iter()
        .map(|(name, t)| {
            (
                name.clone(),
                json!(t["rows"].as_array().map_or(0, Vec::len)),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    Ok(
        json!({"validRows":valid,"duplicates":duplicates,"errors":[],"canCommit":true,"source":a["source"],"tables":table_counts,"summary":{"tables":table_counts,"afterImportCash":valuation["summary"]["cash"],"recordedAssets":valuation["summary"]["recordedAssets"],"totalDebt":valuation["summary"]["totalDebt"],"recordedNetWorth":valuation["summary"]["recordedNetWorth"],"totalStatus":valuation["summary"]["totalStatus"]}}),
    )
}
fn apply(tx: &Transaction<'_>, p: &Import) -> Result<Value, FinanceError> {
    match p.format.as_str() {
        "csv" => csv_apply(tx, p),
        "json" => json_apply(tx, p),
        "csvArchive" => json_apply(tx, &csv_archive_input(p)?),
        _ => Err(invalid("Choose CSV or JSON import.")),
    }
}
pub fn preview(tx: &Transaction<'_>, input: Value) -> Result<Value, FinanceError> {
    let p: Import = params(input.clone())?;
    if p.preview_token.is_some() {
        return Err(invalid("Preview does not accept a previous preview token."));
    }
    tx.execute_batch("SAVEPOINT finance_import_preview")?;
    let result = apply(tx, &p);
    tx.execute_batch("ROLLBACK TO finance_import_preview; RELEASE finance_import_preview")?;
    let mut v = match result {
        Ok(v) => v,
        Err(e) => {
            json!({"validRows":0,"duplicates":0,"errors":[{"row":0,"message":e.message}],"canCommit":false})
        }
    };
    v.as_object_mut().unwrap().remove("eventIds");
    v["previewToken"] = json!(token(tx, &input)?);
    v["snapshotKey"] = key(tx, &json!({"kind":"import"}))?;
    Ok(v)
}
pub fn commit(tx: &Transaction<'_>, input: Value) -> Result<Value, FinanceError> {
    let p: Import = params(input.clone())?;
    if p.preview_token.as_deref() != Some(&token(tx, &unsigned_input(&input))?) {
        return Err(FinanceError::new(
            "stale_snapshot",
            "Preview this exact import again before committing.",
        ));
    }
    let result = apply(tx, &p)?;
    if result["canCommit"] != true {
        return Err(invalid(
            "Import contains row errors. No rows were committed.",
        ));
    }
    validate_data(tx)?;
    Ok(result)
}

fn validate_draft(v: &Value) -> Result<(), FinanceError> {
    let obj = v
        .as_object()
        .ok_or_else(|| invalid("Onboarding draft must be an object."))?;
    for (k, v) in obj {
        if ![
            "monthlySpending",
            "horizonYears",
            "inflation",
            "withdrawalRate",
            "baselineDate",
        ]
        .contains(&k.as_str())
            || v.as_str()
                .is_none_or(|s| s.chars().count() > 200 || s.chars().any(char::is_control))
        {
            return Err(invalid("Onboarding draft is invalid."));
        }
    }
    Ok(())
}
fn validate_payload(v: &Value) -> Result<(), FinanceError> {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                if k == "draft" {
                    validate_draft(v)?;
                    continue;
                }
                if !v.is_null() {
                    if [
                        "amount",
                        "salary",
                        "principal",
                        "interest",
                        "fee",
                        "tax",
                        "bookCost",
                        "customPayment",
                        "feePerPeriod",
                        "monthlySpending",
                        "monthlyContribution",
                        "income",
                        "expense",
                        "totalCash",
                        "recordedAssets",
                        "recordedNetWorth",
                        "totalDebt",
                        "marketValue",
                        "realizedNet",
                        "unrealized",
                        "distributions",
                        "feesAndTaxes",
                        "contributions",
                        "investedFromCash",
                        "netInvestmentFunding",
                        "savingsSurplus",
                        "readyToAssign",
                        "available",
                        "assigned",
                        "activity",
                        "rollover",
                    ]
                    .contains(&k.as_str())
                    {
                        parse_money(v.as_str().ok_or_else(|| {
                            invalid("Money in Finance archives must be exact strings.")
                        })?)?;
                    }
                    if [
                        "quantity",
                        "price",
                        "fx",
                        "annualRate",
                        "hoursPerWeek",
                        "extraHoursMonth",
                        "extraHours",
                        "expectedAge",
                        "freeTimeRatio",
                        "fixedHoursDaily",
                        "withdrawalRate",
                        "expectedReturn",
                        "inflation",
                    ]
                    .contains(&k.as_str())
                    {
                        parse_decimal(v.as_str().ok_or_else(|| {
                            invalid("Decimals in Finance archives must be exact strings.")
                        })?)?;
                    }
                }
                validate_payload(v)?;
            }
        }
        Value::Array(a) => {
            for v in a {
                validate_payload(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn validate_data(c: &Connection) -> Result<(), FinanceError> {
    let integrity: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(FinanceError::new(
            "data_corrupt",
            "Finance integrity check failed.",
        ));
    }
    if c.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(FinanceError::new(
            "data_corrupt",
            "Finance references are invalid.",
        ));
    }
    let mut events=c.prepare("SELECT e.id,e.business_date,e.amount,e.payload,count(p.id) FROM events e LEFT JOIN postings p ON p.event_id=e.id GROUP BY e.id ORDER BY e.sequence")?;
    let mut rows = events.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let date: String = r.get(1)?;
        cashflow::date(&date)?;
        if date > cashflow::today() {
            return Err(invalid("Finance archive contains future actual entries."));
        }
        if r.get::<_, i64>(4)? < 2 {
            return Err(invalid("A journal event has missing postings."));
        }
        let payload: Value = serde_json::from_str(&r.get::<_, String>(3)?)
            .map_err(|_| invalid("A journal payload is invalid."))?;
        validate_payload(&payload)?;
        let mut s = c.prepare("SELECT amount FROM postings WHERE event_id=?1")?;
        let sum = s
            .query_map([&id], |r| r.get::<_, i64>(0))?
            .try_fold(0i128, |a, n| Ok::<_, rusqlite::Error>(a + i128::from(n?)))?;
        if sum != 0 {
            return Err(invalid("A journal event is unbalanced."));
        }
    }
    for t in tables(c)? {
        for (col, kind, _) in columns(c, &t)? {
            if kind == "TEXT"
                && [
                    "month",
                    "effective_month",
                    "business_date",
                    "baseline_date",
                    "effective_date",
                    "due_date",
                    "start_date",
                ]
                .contains(&col.as_str())
            {
                let mut dates = c.prepare(&format!(
                    "SELECT \"{col}\" FROM \"{t}\" WHERE \"{col}\" IS NOT NULL"
                ))?;
                for d in dates.query_map([], |r| r.get::<_, String>(0))? {
                    let d = d?;
                    if matches!(col.as_str(), "month" | "effective_month") {
                        if d.len() != 7 {
                            return Err(invalid("Finance month is invalid."));
                        }
                        cashflow::date(&format!("{d}-01"))?;
                    } else {
                        cashflow::date(&d)?;
                    }
                }
            }
            if kind == "TEXT" && ["payload", "goal", "entry", "draft"].contains(&col.as_str()) {
                let mut s = c.prepare(&format!("SELECT \"{col}\" FROM \"{t}\""))?;
                for raw in s.query_map([], |r| r.get::<_, String>(0))? {
                    let v: Value = serde_json::from_str(&raw?)
                        .map_err(|_| invalid("Finance contains an invalid domain payload."))?;
                    if col == "draft" {
                        validate_draft(&v)?;
                    } else {
                        validate_payload(&v)?;
                    }
                }
            }
        }
    }
    super::portfolio::validate_archive(c)?;
    super::ledger_validation::validate(c)?;
    super::portfolio::validate_postings(c)?;
    super::debts::validate_postings(c)?;
    super::debts::validate_archive(c)?;
    super::goals::validate_archive(c)?;
    super::real_income::validate_archive(c)?;
    super::reports::validate_archive(c)?;
    super::connection_validation::validate(c)?;
    super::budget::validate(c)?;
    super::ledger::validate_changed_balances(c, 0)?;
    super::debts::validate(c)?;
    super::portfolio::validate_all(c, "0001-01-01")?;
    super::goals::query(c, "finance.overview", json!({}))?;
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(s: &str) -> Result<Vec<u8>, FinanceError> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("Backup bytes are invalid."));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| invalid("Backup bytes are invalid."))
        })
        .collect()
}
