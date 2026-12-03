use super::{
    ledger::{self, Event, Posting},
    money::parse_money,
    params, storage, FinanceError,
};
use chrono::{Datelike, Duration, NaiveDate, Utc};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    hash::{Hash, Hasher},
};

pub fn today() -> String {
    (Utc::now() + Duration::hours(7))
        .format("%Y-%m-%d")
        .to_string()
}
pub(super) fn date(value: &str) -> Result<NaiveDate, FinanceError> {
    let parsed = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| FinanceError::invalid("Use a valid YYYY-MM-DD date."))?;
    if value.len() != 10
        || parsed.year() < 1
        || parsed.year() > 9999
        || parsed.format("%Y-%m-%d").to_string() != value
    {
        return Err(FinanceError::invalid("Use a valid YYYY-MM-DD date."));
    }
    Ok(parsed)
}
fn actual_date(value: &str) -> Result<(), FinanceError> {
    date(value)?;
    if value > today().as_str() {
        return Err(FinanceError::invalid(
            "Future entries are drafts. Use a recurring rule until money is received or paid.",
        ));
    }
    Ok(())
}
pub fn money_string(value: i128) -> Result<String, FinanceError> {
    Ok(i64::try_from(value)
        .map_err(|_| FinanceError::invalid("The total exceeds int64 VND. Use a smaller range."))?
        .to_string())
}
fn positive(value: &str) -> Result<i64, FinanceError> {
    let n = parse_money(value)?;
    if n <= 0 {
        return Err(FinanceError::invalid("Amount must be positive whole VND."));
    }
    Ok(n)
}
fn text(value: &str, maximum: usize, required: bool) -> Result<String, FinanceError> {
    let s = value.trim();
    if (required && s.is_empty())
        || s.chars().count() > maximum
        || s.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(FinanceError::invalid(
            "Text is empty, too long or contains invalid characters.",
        ));
    }
    Ok(s.into())
}
fn missing() -> FinanceError {
    FinanceError::new("not_found", "This Finance item no longer exists.")
}
fn active_account(c: &Connection, id: &str) -> Result<(), FinanceError> {
    match c
        .query_row("SELECT archived FROM accounts WHERE id=?1", [id], |r| {
            r.get::<_, bool>(0)
        })
        .optional()?
    {
        Some(false) => Ok(()),
        Some(true) => Err(FinanceError::invalid("Choose an active account.")),
        None => Err(missing()),
    }
}
fn category(c: &Connection, id: &str, allow_archived: bool) -> Result<(), FinanceError> {
    match c
        .query_row("SELECT archived FROM categories WHERE id=?1", [id], |r| {
            r.get::<_, bool>(0)
        })
        .optional()?
    {
        Some(false) => Ok(()),
        Some(true) if allow_archived => Ok(()),
        Some(true) => Err(FinanceError::invalid("Choose an active category.")),
        None => Err(missing()),
    }
}
fn zero() -> String {
    "0".into()
}
fn active_group() -> String {
    "active".into()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Split {
    #[serde(default)]
    pub id: Option<String>,
    pub category_id: String,
    pub amount: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Entry {
    pub kind: String,
    pub account_id: String,
    pub amount: String,
    pub date: String,
    #[serde(default)]
    pub to_account_id: Option<String>,
    #[serde(default = "zero")]
    pub fee: String,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub splits: Vec<Split>,
    #[serde(default = "active_group")]
    pub income_group: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub payee: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub refund_line_id: Option<String>,
}
fn cash(id: &str, amount: i64) -> Posting {
    Posting {
        ledger_account: format!("cash:{id}"),
        cash_account_id: Some(id.into()),
        category_id: None,
        amount,
    }
}
fn other(key: &str, category_id: Option<&str>, amount: i64) -> Posting {
    Posting {
        ledger_account: key.into(),
        cash_account_id: None,
        category_id: category_id.map(str::to_owned),
        amount,
    }
}
fn active_event(c: &Connection, id: &str) -> Result<(Entry, String), FinanceError> {
    let raw:Option<(String,String,bool)>=c.query_row("SELECT payload,kind,EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id) FROM events e WHERE id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let (raw, kind, reversed) = raw.ok_or_else(missing)?;
    if reversed || kind == "reversal" {
        return Err(FinanceError::invalid(
            "This entry has already been reversed.",
        ));
    }
    Ok((
        serde_json::from_str(&raw)
            .map_err(|_| FinanceError::new("data_corrupt", "A journal entry is invalid."))?,
        kind,
    ))
}
fn ensure_no_refunds(tx: &Transaction<'_>, id: &str) -> Result<(), FinanceError> {
    let count:i64=tx.query_row("SELECT count(*) FROM events f JOIN expense_lines l ON l.id=f.refund_line_id WHERE l.event_id=?1 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=f.id)",[id],|r|r.get(0))?;
    if count > 0 {
        return Err(FinanceError::new(
            "has_dependents",
            "Reverse linked refunds before correcting this expense.",
        ));
    }
    Ok(())
}

fn record(
    tx: &Transaction<'_>,
    mut e: Entry,
    replacement: Option<&str>,
    audit_reason: Option<&str>,
) -> Result<Value, FinanceError> {
    actual_date(&e.date)?;
    active_account(tx, &e.account_id)?;
    if e.kind != "expense" && e.kind != "transfer" && !e.splits.is_empty() {
        return Err(FinanceError::invalid(
            "Only expenses and transfer fees have split lines.",
        ));
    }
    if e.kind != "refund" && e.refund_line_id.is_some() {
        return Err(FinanceError::invalid(
            "Only refunds link an original expense line.",
        ));
    }
    if e.kind != "transfer" && e.fee != "0" {
        return Err(FinanceError::invalid(
            "Only transfers accept a transfer fee.",
        ));
    }
    e.note = text(&e.note, 4000, false)?;
    e.source = text(&e.source, 200, false)?;
    e.payee = text(&e.payee, 200, false)?;
    let mut predecessors = Vec::new();
    let amount = if e.kind == "opening" || e.kind == "adjustment" {
        parse_money(&e.amount)?
    } else {
        positive(&e.amount)?
    };
    let opposite = amount
        .checked_neg()
        .ok_or_else(|| FinanceError::invalid("Amount cannot be balanced within int64 VND."))?;
    let mut postings = vec![cash(
        &e.account_id,
        match e.kind.as_str() {
            "expense" | "transfer" => opposite,
            _ => amount,
        },
    )];
    match e.kind.as_str() {
        "income" => {
            if !["active", "scalable", "passive"].contains(&e.income_group.as_str()) {
                return Err(FinanceError::invalid(
                    "Choose Active, Scalable or Passive income.",
                ));
            }
            if !e.splits.is_empty() || e.category_id.is_some() {
                return Err(FinanceError::invalid(
                    "Income uses a source and income group, not expense splits.",
                ));
            }
            postings.push(other(&format!("income:{}", e.income_group), None, opposite));
        }
        "expense" => {
            if e.splits.is_empty() {
                e.splits.push(Split {
                    id: None,
                    category_id: e
                        .category_id
                        .clone()
                        .unwrap_or_else(|| "category-unknown".into()),
                    amount: e.amount.clone(),
                });
            }
            predecessors = super::real_income::predecessors(tx, replacement, &e.splits)?;
            let mut sum = 0i128;
            for line in &mut e.splits {
                category(tx, &line.category_id, false)?;
                let n = positive(&line.amount)?;
                sum += i128::from(n);
                line.id = Some(storage::new_epoch()?);
                postings.push(other(
                    &format!("expense:{}", line.category_id),
                    Some(&line.category_id),
                    n,
                ));
            }
            if sum != i128::from(amount) {
                return Err(FinanceError::invalid(
                    "Split amounts must add up to the transaction amount.",
                ));
            }
        }
        "transfer" => {
            e.splits.clear();
            let target = e
                .to_account_id
                .as_deref()
                .ok_or_else(|| FinanceError::invalid("Choose a destination account."))?;
            active_account(tx, target)?;
            if target == e.account_id {
                return Err(FinanceError::invalid(
                    "Transfer accounts must be different.",
                ));
            }
            if super::budget::on_budget_at(tx, &e.account_id, &e.date, false)?
                && !super::budget::on_budget_at(tx, target, &e.date, false)?
            {
                let id = e.category_id.as_deref().ok_or_else(|| {
                    FinanceError::invalid("Choose a budget category for money leaving the budget.")
                })?;
                category(tx, id, false)?;
            }
            let fee = parse_money(&e.fee)?;
            if fee < 0 {
                return Err(FinanceError::invalid("Transfer fee cannot be negative."));
            }
            postings.push(cash(target, amount));
            if fee > 0 {
                predecessors = super::real_income::predecessors(
                    tx,
                    replacement,
                    &[Split {
                        id: None,
                        category_id: "category-fees".into(),
                        amount: e.fee.clone(),
                    }],
                )?;
                postings.push(cash(&e.account_id, -fee));
                postings.push(other("expense:category-fees", Some("category-fees"), fee));
                e.splits = vec![Split {
                    id: Some(storage::new_epoch()?),
                    category_id: "category-fees".into(),
                    amount: e.fee.clone(),
                }];
            }
        }
        "opening" => {
            let existing:i64=tx.query_row("SELECT count(*) FROM events e WHERE account_id=?1 AND kind='opening' AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id)",[&e.account_id],|r|r.get(0))?;
            if existing > 0 {
                return Err(FinanceError::invalid(
                    "An opening entry already exists. Reconcile or correct the existing entry.",
                ));
            }
            let earliest:Option<String>=tx.query_row("SELECT min(e.business_date) FROM events e JOIN postings p ON p.event_id=e.id WHERE p.cash_account_id=?1 AND kind!='reversal' AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id)",[&e.account_id],|r|r.get(0))?;
            if earliest.is_some_and(|d| e.date > d) {
                return Err(FinanceError::invalid("Opening date must be on or before the first recorded entry. Use reconciliation for a later balance."));
            }
            postings.push(other("equity:opening", None, opposite));
        }
        "adjustment" => {
            if e.note.is_empty() {
                return Err(FinanceError::invalid("Give a reason for reconciliation."));
            }
            postings.push(other("equity:adjustment", None, opposite));
        }
        "refund" => {
            let line = e
                .refund_line_id
                .as_deref()
                .ok_or_else(|| FinanceError::invalid("Choose an original expense line."))?;
            let (event_id,cat,eligible,date):(String,String,i64,String)=tx.query_row("SELECT l.event_id,l.category_id,l.amount,e.business_date FROM expense_lines l JOIN events e ON e.id=l.event_id WHERE l.id=?1",[line],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?.ok_or_else(missing)?;
            active_event(tx, &event_id)?;
            category(tx, &cat, true)?;
            if e.date < date {
                return Err(FinanceError::invalid(
                    "Refund date cannot precede the original expense.",
                ));
            }
            let mut stmt=tx.prepare("SELECT f.amount FROM events f WHERE refund_line_id=?1 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=f.id)")?;
            let mut refunded = 0i128;
            for n in stmt.query_map([line], |r| r.get::<_, i64>(0))? {
                refunded += i128::from(n?);
            }
            if refunded + i128::from(amount) > i128::from(eligible) {
                return Err(FinanceError::invalid(
                    "Refund exceeds the unreversed original expense line.",
                ));
            }
            e.category_id = Some(cat.clone());
            postings.push(other(&format!("expense:{cat}"), Some(&cat), opposite));
        }
        _ => return Err(FinanceError::invalid("Unsupported cash entry type.")),
    }
    if e.kind != "transfer" && e.to_account_id.is_some() {
        return Err(FinanceError::invalid(
            "Only transfers have a destination account.",
        ));
    }
    let id = storage::new_epoch()?;
    let payload = serde_json::to_value(&e).map_err(|_| FinanceError::invalid("Invalid entry."))?;
    ledger::post_event(
        tx,
        Event {
            id: &id,
            date: &e.date,
            kind: &e.kind,
            account_id: &e.account_id,
            to_account_id: e.to_account_id.as_deref(),
            amount,
            payload: &payload,
            reversal_of: None,
            replacement_of: replacement,
            refund_line_id: e.refund_line_id.as_deref(),
            audit_reason,
        },
        &postings,
    )?;
    for line in &e.splits {
        tx.execute(
            "INSERT INTO expense_lines(id,event_id,category_id,amount) VALUES(?1,?2,?3,?4)",
            sql![line.id, id, line.category_id, positive(&line.amount)?],
        )?;
    }
    super::real_income::link_successors(tx, &predecessors, &e.splits)?;
    // Validate the resulting cash total; negative tracked cash is allowed.
    ledger::balance(tx, &e.account_id, "9999-12-31")?;
    if let Some(ref to) = e.to_account_id {
        ledger::balance(tx, to, "9999-12-31")?;
    }
    get_event(tx, &id)
}
fn reverse(tx: &Transaction<'_>, id: &str, reason: &str) -> Result<Value, FinanceError> {
    let (e, kind) = active_event(tx, id)?;
    ensure_no_refunds(tx, id)?;
    let reason = text(reason, 4000, true)?;
    let mut stmt=tx.prepare("SELECT ledger_account,cash_account_id,category_id,amount FROM postings WHERE event_id=?1 ORDER BY id")?;
    let rows = stmt.query_map([id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut postings = vec![];
    for row in rows {
        let (key, cash, cat, n) = row?;
        postings.push(Posting {
            ledger_account: key,
            cash_account_id: cash,
            category_id: cat,
            amount: n
                .checked_neg()
                .ok_or_else(|| FinanceError::invalid("Cannot reverse this amount."))?,
        });
    }
    let new_id = storage::new_epoch()?;
    let mut payload = serde_json::to_value(&e).unwrap();
    payload["reason"] = json!(reason);
    payload["originalKind"] = json!(kind);
    ledger::post_event(
        tx,
        Event {
            id: &new_id,
            date: &e.date,
            kind: "reversal",
            account_id: &e.account_id,
            to_account_id: e.to_account_id.as_deref(),
            amount: parse_money(&e.amount)?
                .checked_neg()
                .ok_or_else(|| FinanceError::invalid("Cannot reverse this amount."))?,
            payload: &payload,
            reversal_of: Some(id),
            replacement_of: None,
            refund_line_id: None,
            audit_reason: Some(&reason),
        },
        &postings,
    )?;
    get_event(tx, &new_id)
}
fn get_event(c: &Connection, id: &str) -> Result<Value, FinanceError> {
    c.query_row("SELECT e.id,e.sequence,e.business_date,e.kind,e.amount,e.payload,e.created_at,e.reversal_of,e.replacement_of,EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id),e.audit_reason FROM events e WHERE e.id=?1",[id],event_row).optional()?.ok_or_else(missing)
}
fn event_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let raw: String = r.get(5)?;
    let mut v: Value = serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    v["id"] = json!(r.get::<_, String>(0)?);
    v["sequence"] = json!(r.get::<_, i64>(1)?);
    v["date"] = json!(r.get::<_, String>(2)?);
    v["kind"] = json!(r.get::<_, String>(3)?);
    v["amount"] = json!(r.get::<_, i64>(4)?.to_string());
    v["createdAt"] = json!(r.get::<_, String>(6)?);
    v["reversalOf"] = json!(r.get::<_, Option<String>>(7)?);
    v["replacementOf"] = json!(r.get::<_, Option<String>>(8)?);
    if let Some(reason) = r.get::<_, Option<String>>(10)? {
        v["reason"] = json!(reason);
    }
    v["status"] = json!(if r.get::<_, bool>(9)? {
        "reversed"
    } else {
        "active"
    });
    Ok(v)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Named {
    name: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    on_budget: Option<bool>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rename {
    id: String,
    name: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    on_budget: Option<bool>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Archive {
    id: String,
    archived: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BalanceInput {
    account_id: String,
    amount: String,
    date: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    preview_token: Option<String>,
}
fn reconcile_preview(c: &Connection, b: &BalanceInput) -> Result<Value, FinanceError> {
    actual_date(&b.date)?;
    active_account(c, &b.account_id)?;
    let balance = ledger::balance(c, &b.account_id, &b.date)?;
    let observed = parse_money(&b.amount)?;
    let difference = money_string(i128::from(observed) - i128::from(balance))?;
    let meta = storage::metadata(c)?;
    let signature = json!([
        meta.database_epoch,
        meta.finance_revision,
        b.account_id,
        b.date,
        observed.to_string(),
        balance.to_string()
    ]);
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    signature.to_string().hash(&mut hash);
    Ok(
        json!({"accountId":b.account_id,"date":b.date,"recordedBalance":balance.to_string(),"observedBalance":observed.to_string(),"difference":difference,"previewToken":format!("{:016x}",hash.finish())}),
    )
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Transfer {
    account_id: String,
    to_account_id: String,
    amount: String,
    date: String,
    #[serde(default = "zero")]
    fee: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    category_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Refund {
    line_id: String,
    account_id: String,
    amount: String,
    date: String,
    #[serde(default)]
    note: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Correction {
    id: String,
    reason: String,
    #[serde(default)]
    entry: Option<Entry>,
}
fn base(kind: &str, account: String, amount: String, date: String, note: String) -> Entry {
    Entry {
        kind: kind.into(),
        account_id: account,
        amount,
        date,
        to_account_id: None,
        fee: zero(),
        category_id: None,
        splits: vec![],
        income_group: active_group(),
        source: String::new(),
        payee: String::new(),
        note,
        refund_line_id: None,
    }
}
fn validate_template(c: &Connection, e: &Entry) -> Result<(), FinanceError> {
    date(&e.date)?;
    active_account(c, &e.account_id)?;
    let amount = positive(&e.amount)?;
    text(&e.note, 4000, false)?;
    text(&e.source, 200, false)?;
    text(&e.payee, 200, false)?;
    if e.to_account_id.is_some() || e.refund_line_id.is_some() || e.fee != "0" {
        return Err(FinanceError::invalid(
            "Recurring entries cannot contain transfer or refund fields.",
        ));
    }
    if e.kind == "income" {
        if !["active", "scalable", "passive"].contains(&e.income_group.as_str())
            || !e.splits.is_empty()
            || e.category_id.is_some()
        {
            return Err(FinanceError::invalid(
                "Invalid recurring income group or expense fields.",
            ));
        }
    } else if e.kind == "expense" {
        if e.splits.is_empty() {
            category(
                c,
                e.category_id.as_deref().unwrap_or("category-unknown"),
                false,
            )?;
        } else {
            let mut total = 0i128;
            for line in &e.splits {
                category(c, &line.category_id, false)?;
                total += i128::from(positive(&line.amount)?);
            }
            if total != i128::from(amount) {
                return Err(FinanceError::invalid(
                    "Split amounts must add up to the transaction amount.",
                ));
            }
        }
    } else {
        return Err(FinanceError::invalid(
            "Recurring rules support income or expense only.",
        ));
    }
    Ok(())
}

pub fn mutate(tx: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    let before: i64 = tx.query_row("SELECT COALESCE(max(sequence),0) FROM events", [], |r| {
        r.get(0)
    })?;
    let result = mutate_inner(tx, method, input)?;
    // Check all touched accounts after the complete reversal/replacement, at every date cutoff.
    ledger::validate_changed_balances(tx, before)?;
    super::budget::validate(tx)?;
    Ok(result)
}
fn mutate_inner(tx: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    if method == "finance.cashflow.reclassify" {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Reclass {
            id: String,
            category_id: String,
            #[serde(default)]
            split_line_id: Option<String>,
            reason: String,
        }
        let p: Reclass = params(input)?;
        let (mut e, kind) = active_event(tx, &p.id)?;
        if kind != "expense" {
            return Err(FinanceError::invalid(
                "Only an expense split can be reclassified.",
            ));
        }
        category(tx, &p.category_id, false)?;
        if e.splits.len() > 1 && p.split_line_id.is_none() {
            return Err(FinanceError::invalid("Choose an explicit split line."));
        }
        if let Some(line) = p.split_line_id {
            let split = e
                .splits
                .iter_mut()
                .find(|l| l.id.as_deref() == Some(&line))
                .ok_or_else(missing)?;
            split.category_id = p.category_id;
        } else {
            e.category_id = Some(p.category_id.clone());
            for split in &mut e.splits {
                split.category_id = p.category_id.clone();
            }
        }
        return mutate_inner(
            tx,
            "finance.cashflow.update",
            json!({"id":p.id,"entry":e,"reason":p.reason}),
        );
    }
    if matches!(
        method,
        "finance.cashflow.update" | "finance.cashflow.void" | "finance.cashflow.restore"
    ) {
        if let Some(id) = input.get("id").and_then(Value::as_str) {
            let debt: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM debt_payments WHERE event_id=?1) OR EXISTS(SELECT 1 FROM events WHERE id=?1 AND kind IN ('debt_opening','debt_borrow'))", [id], |r| r.get(0))?;
            if debt {
                return Err(FinanceError::invalid(
                    "Use Debts to preview and correct debt entries.",
                ));
            }
            let investment: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM asset_events WHERE event_id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if investment {
                return Err(FinanceError::invalid(
                    "Use Portfolio to preview and correct investment entries.",
                ));
            }
        }
    }
    match method {
        "finance.accounts.create" | "finance.categories.create" => {
            let n: Named = params(input)?;
            let name = text(&n.name, 200, true)?;
            let id = storage::new_epoch()?;
            if method == "finance.accounts.create" {
                let kind = n.kind.unwrap_or_else(|| "cash".into());
                if !["cash", "bank", "wallet", "broker"].contains(&kind.as_str()) {
                    return Err(FinanceError::invalid("Choose a supported account type."));
                }
                tx.execute(
                    "INSERT INTO accounts(id,name,kind,on_budget) VALUES(?1,?2,?3,?4)",
                    sql![id, name, kind, n.on_budget.unwrap_or(kind != "broker")],
                )?;
            } else {
                if n.kind.is_some() || n.on_budget.is_some() {
                    return Err(FinanceError::invalid(
                        "Categories do not have account types.",
                    ));
                }
                tx.execute(
                    "INSERT INTO categories(id,name) VALUES(?1,?2)",
                    sql![id, name],
                )?;
            }
            Ok(json!({"id":id,"name":name}))
        }
        "finance.accounts.update" | "finance.categories.update" => {
            let n: Rename = params(input)?;
            let name = text(&n.name, 200, true)?;
            let changed = if method == "finance.accounts.update" {
                if let Some(ref kind) = n.kind {
                    if !["cash", "bank", "wallet", "broker"].contains(&kind.as_str()) {
                        return Err(FinanceError::invalid("Invalid account type."));
                    }
                }
                if let Some(flag) = n.on_budget {
                    let old = super::budget::on_budget_at(tx, &n.id, &today(), true)?;
                    let history:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE account_id=?1 OR to_account_id=?1) OR EXISTS(SELECT 1 FROM budget_scope_events WHERE account_id=?1)",[&n.id],|r|r.get(0))?;
                    if flag != old && history {
                        return Err(FinanceError::invalid(
                            "Use a previewed budget scope transfer for an account with history.",
                        ));
                    }
                    if !history {
                        tx.execute(
                            "UPDATE accounts SET on_budget=?1 WHERE id=?2",
                            sql![flag, n.id],
                        )?;
                    }
                }
                tx.execute(
                    "UPDATE accounts SET name=?1,kind=COALESCE(?2,kind) WHERE id=?3",
                    sql![name, n.kind, n.id],
                )?
            } else {
                if n.kind.is_some() || n.on_budget.is_some() {
                    return Err(FinanceError::invalid("Invalid category parameters."));
                }
                tx.execute(
                    "UPDATE categories SET name=?1 WHERE id=?2",
                    sql![name, n.id],
                )?
            };
            if changed == 0 {
                return Err(missing());
            }
            Ok(json!({"id":n.id,"name":name}))
        }
        "finance.accounts.archive" | "finance.categories.archive" => {
            let a: Archive = params(input)?;
            let changed = if method == "finance.accounts.archive" {
                if a.id == "account-default" && a.archived {
                    return Err(FinanceError::invalid(
                        "The default Tài Khoản account must remain available.",
                    ));
                }
                tx.execute(
                    "UPDATE accounts SET archived=?1 WHERE id=?2",
                    sql![a.archived, a.id],
                )?
            } else {
                let system: bool = tx
                    .query_row("SELECT system FROM categories WHERE id=?1", [&a.id], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .ok_or_else(missing)?;
                if system && a.archived {
                    return Err(FinanceError::invalid(
                        "System categories must remain available.",
                    ));
                }
                tx.execute(
                    "UPDATE categories SET archived=?1 WHERE id=?2",
                    sql![a.archived, a.id],
                )?
            };
            if changed == 0 {
                return Err(missing());
            }
            Ok(json!({"id":a.id,"archived":a.archived}))
        }
        "finance.cashflow.create" => {
            let e: Entry = params(input)?;
            if !["income", "expense"].contains(&e.kind.as_str()) {
                return Err(FinanceError::invalid(
                    "Use the matching transfer, refund, opening or reconciliation action.",
                ));
            }
            if e.refund_line_id.is_some() {
                return Err(FinanceError::invalid("Only refunds link an expense line."));
            }
            record(tx, e, None, None)
        }
        "finance.transfers.create" => {
            let t: Transfer = params(input)?;
            let mut e = base("transfer", t.account_id, t.amount, t.date, t.note);
            e.to_account_id = Some(t.to_account_id);
            e.fee = t.fee;
            e.category_id = t.category_id;
            record(tx, e, None, None)
        }
        "finance.cashflow.refund" => {
            let f: Refund = params(input)?;
            let mut e = base("refund", f.account_id, f.amount, f.date, f.note);
            e.refund_line_id = Some(f.line_id);
            record(tx, e, None, None)
        }
        "finance.accounts.opening" | "finance.accounts.reconcile" => {
            let b: BalanceInput = params(input)?;
            actual_date(&b.date)?;
            active_account(tx, &b.account_id)?;
            let amount = if method == "finance.accounts.reconcile" {
                text(&b.reason, 4000, true)?;
                if let Some(ref token) = b.preview_token {
                    if reconcile_preview(tx, &b)?["previewToken"].as_str() != Some(token.as_str()) {
                        return Err(FinanceError::new(
                            "stale_snapshot",
                            "The reconciliation preview changed. Compare the balance again.",
                        ));
                    }
                }
                money_string(
                    i128::from(parse_money(&b.amount)?)
                        - i128::from(ledger::balance(tx, &b.account_id, &b.date)?),
                )?
            } else {
                b.amount
            };
            record(
                tx,
                base(
                    if method == "finance.accounts.opening" {
                        "opening"
                    } else {
                        "adjustment"
                    },
                    b.account_id,
                    amount,
                    b.date,
                    b.reason,
                ),
                None,
                None,
            )
        }
        "finance.cashflow.restore" => {
            let c: Correction = params(input)?;
            text(&c.reason, 4000, true)?;
            if c.entry.is_some() {
                return Err(FinanceError::invalid("Restore uses the original entry."));
            }
            let reversed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id) FROM events e WHERE e.id=?1 AND e.kind!='reversal'",[&c.id],|r|r.get(0)).optional()?.ok_or_else(missing)?;
            if !reversed {
                return Err(FinanceError::invalid(
                    "Only reversed entries can be restored.",
                ));
            }
            let active:i64=tx.query_row("WITH RECURSIVE descendants(id) AS (SELECT id FROM events WHERE replacement_of=?1 UNION ALL SELECT e.id FROM events e JOIN descendants d ON e.replacement_of=d.id) SELECT count(*) FROM descendants d WHERE NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=d.id)",[&c.id],|r|r.get(0))?;
            if active > 0 {
                return Err(FinanceError::new("has_dependents","This entry already has an active replacement. Correct that replacement instead."));
            }
            let raw: String =
                tx.query_row("SELECT payload FROM events WHERE id=?1", [&c.id], |r| {
                    r.get(0)
                })?;
            let e: Entry = serde_json::from_str(&raw)
                .map_err(|_| FinanceError::new("data_corrupt", "The original entry is invalid."))?;
            let reason = text(&c.reason, 4000, true)?;
            record(tx, e, Some(&c.id), Some(&reason))
        }
        "finance.cashflow.void" | "finance.cashflow.update" => {
            let c: Correction = params(input)?;
            let (old, kind) = active_event(tx, &c.id)?;
            if method == "finance.cashflow.void" {
                if c.entry.is_some() {
                    return Err(FinanceError::invalid("Void does not accept a replacement."));
                }
                return reverse(tx, &c.id, &c.reason);
            }
            let e = c
                .entry
                .ok_or_else(|| FinanceError::invalid("Provide the replacement entry."))?;
            if e.kind != kind || e.refund_line_id != old.refund_line_id {
                return Err(FinanceError::invalid(
                    "A correction must preserve entry type and original refund link.",
                ));
            }
            let reason = text(&c.reason, 4000, true)?;
            reverse(tx, &c.id, &reason)?;
            record(tx, e, Some(&c.id), Some(&reason))
        }
        "finance.recurring.create" | "finance.recurring.update" | "finance.recurring.confirm" => {
            recurring_mutate(tx, method, input)
        }
        _ => Err(FinanceError::new(
            "unsupported",
            "This Finance change is not available.",
        )),
    }
}

fn limit() -> u32 {
    20
}
#[derive(Default, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Filter {
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    category_id: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    keyword: String,
    #[serde(default)]
    offset: u32,
    #[serde(default = "limit")]
    limit: u32,
    #[serde(default)]
    fields: Vec<String>,
    #[serde(default)]
    history: bool,
}
fn normalize(f: &mut Filter) -> Result<(), FinanceError> {
    if f.limit == 0 || f.limit > 100 {
        return Err(FinanceError::invalid(
            "Page size must be between 1 and 100.",
        ));
    }
    for d in [&f.from, &f.to, &f.as_of].into_iter().flatten() {
        date(d)?;
    }
    if f.from.as_deref().unwrap_or("0001-01-01") > f.to.as_deref().unwrap_or("9999-12-31") {
        return Err(FinanceError::invalid(
            "Start date must be on or before end date.",
        ));
    }
    f.keyword = text(&f.keyword, 200, false)?.to_lowercase();
    Ok(())
}
fn project(v: Value, fields: &[String]) -> Result<Value, FinanceError> {
    if fields.is_empty() {
        return Ok(v);
    }
    let obj = v
        .as_object()
        .ok_or_else(|| FinanceError::invalid("Invalid fields."))?;
    let mut result = serde_json::Map::new();
    for key in fields {
        result.insert(
            key.clone(),
            obj.get(key)
                .cloned()
                .ok_or_else(|| FinanceError::invalid("Unknown summary field."))?,
        );
    }
    Ok(Value::Object(result))
}
fn page(items: Vec<Value>, total: i64, offset: u32, limit: u32) -> Value {
    json!({"items":items,"total":total,"nextOffset":if i64::from(offset)+i64::from(limit)<total{Some(u64::from(offset)+u64::from(limit))}else{None}})
}
fn transactions(c: &Connection, f: &Filter) -> Result<Value, FinanceError> {
    use rusqlite::{params_from_iter, types::Value as SqlValue};
    let mut conditions = String::from("e.business_date>=?1 AND e.business_date<=?2");
    let mut values = vec![
        SqlValue::Text(f.from.clone().unwrap_or_else(|| "0001-01-01".into())),
        SqlValue::Text(f.to.clone().unwrap_or_else(|| "9999-12-31".into())),
    ];
    for (value, condition) in [
        (
            f.account_id.as_ref(),
            " AND (e.account_id=?N OR e.to_account_id=?N)",
        ),
        (
            f.category_id.as_ref(),
            " AND EXISTS(SELECT 1 FROM postings cp WHERE cp.event_id=e.id AND cp.category_id=?N)",
        ),
        (f.kind.as_ref(), " AND e.kind=?N"),
        (
            (!f.keyword.is_empty()).then_some(&f.keyword),
            " AND instr(e.search_text,?N)>0",
        ),
    ] {
        if let Some(value) = value {
            values.push(SqlValue::Text(value.clone()));
            conditions.push_str(&condition.replace("?N", &format!("?{}", values.len())));
        }
    }
    if !f.history {
        conditions.push_str(" AND e.kind!='reversal' AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id)");
    }
    let total: i64 = c.query_row(
        &format!("SELECT count(*) FROM events e WHERE {conditions}"),
        params_from_iter(&values),
        |r| r.get(0),
    )?;
    if i64::from(f.offset) >= total {
        return Ok(page(vec![], total, f.offset, f.limit));
    }
    let mut stmt=c.prepare(&format!("SELECT e.id,e.sequence,e.business_date,e.kind,e.amount,e.payload,e.created_at,e.reversal_of,e.replacement_of,EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id),e.audit_reason FROM events e WHERE {conditions} ORDER BY e.business_date DESC,e.sequence DESC LIMIT ?{} OFFSET ?{}",values.len()+1,values.len()+2))?;
    values.push(SqlValue::Integer(i64::from(f.limit)));
    values.push(SqlValue::Integer(i64::from(f.offset)));
    let mut items = vec![];
    for row in stmt.query_map(params_from_iter(&values), event_row)? {
        items.push(project(row?, &f.fields)?);
    }
    Ok(page(items, total, f.offset, f.limit))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListOptions {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: u32,
    #[serde(default = "limit")]
    limit: u32,
    #[serde(default)]
    fields: Vec<String>,
    #[serde(default)]
    include_archived: bool,
    #[serde(default)]
    as_of: Option<String>,
}
fn named_list(c: &Connection, accounts: bool, o: ListOptions) -> Result<Value, FinanceError> {
    if o.limit == 0 || o.limit > 100 {
        return Err(FinanceError::invalid(
            "Page size must be between 1 and 100.",
        ));
    }
    let cutoff = o.as_of.unwrap_or_else(today);
    date(&cutoff)?;
    let table = if accounts { "accounts" } else { "categories" };
    let query = text(&o.query, 200, false)?.to_lowercase();
    let mut stmt=c.prepare(&format!("SELECT id,name,archived,{} FROM {table} WHERE (?1 OR archived=0) AND (?2 IS NULL OR id=?2) ORDER BY {}id",if accounts{"kind"}else{"system"},if accounts{"CASE WHEN id='account-default' THEN 0 ELSE 1 END,"}else{"system DESC,"}))?;
    let mut rows = stmt.query(sql![o.include_archived, o.id])?;
    let mut items = vec![];
    let mut total = 0;
    while let Some(r) = rows.next()? {
        if !r.get::<_, String>(1)?.to_lowercase().contains(&query) {
            continue;
        }
        total += 1;
        if total <= i64::from(o.offset) || items.len() >= o.limit as usize {
            continue;
        }
        let id: String = r.get(0)?;
        let mut v = json!({"id":id,"name":r.get::<_,String>(1)?,"archived":r.get::<_,bool>(2)?});
        if accounts {
            let last:Option<String>=c.query_row("SELECT max(business_date) FROM events e WHERE account_id=?1 AND kind IN ('opening','adjustment') AND business_date<=?2 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id)",sql![id,cutoff],|r|r.get(0))?;
            let n = ledger::balance(c, &id, &cutoff)?;
            v["kind"] = json!(r.get::<_, String>(3)?);
            v["balance"] = json!(n.to_string());
            v["balanceStatus"] = json!(if last.is_some() {
                "recorded"
            } else {
                "tracked"
            });
            v["lastReconciledAt"] = json!(last);
            v["negativeBalance"] = json!(n < 0);
            v["onBudget"] = json!(super::budget::on_budget_at(c, &id, &cutoff, true)?);
        } else {
            v["system"] = json!(r.get::<_, bool>(3)?);
        }
        items.push(project(v, &o.fields)?);
    }
    Ok(page(items, total, o.offset, o.limit))
}
fn summary(c: &Connection, f: &Filter) -> Result<Value, FinanceError> {
    let cutoff = f.as_of.clone().unwrap_or_else(today);
    let from = f.from.as_deref().unwrap_or("0001-01-01");
    let to = f.to.as_deref().unwrap_or("9999-12-31");
    let mut stmt=c.prepare("SELECT p.amount,p.ledger_account,p.cash_account_id,e.account_id,e.business_date,p.category_id FROM postings p JOIN events e ON e.id=p.event_id WHERE e.business_date<=?1")?;
    let mut income = 0i128;
    let mut expense = 0i128;
    let mut total = 0i128;
    let mut net = 0i128;
    let mut rows = stmt.query([&cutoff])?;
    while let Some(r) = rows.next()? {
        let n = i128::from(r.get::<_, i64>(0)?);
        let key: String = r.get(1)?;
        let cash: Option<String> = r.get(2)?;
        let account: String = r.get(3)?;
        let d: String = r.get(4)?;
        let cat: Option<String> = r.get(5)?;
        if cash.is_some() && (f.account_id.is_none() || cash == f.account_id) {
            total += n;
            if d.as_str() >= from && d.as_str() <= to {
                net += n;
            }
        }
        if d.as_str() < from
            || d.as_str() > to
            || f.account_id.as_ref().is_some_and(|a| a != &account)
            || f.category_id
                .as_ref()
                .is_some_and(|a| Some(a) != cat.as_ref())
        {
            continue;
        }
        if key.starts_with("income:") {
            income -= n;
        } else if key.starts_with("expense:") {
            expense += n;
        }
    }
    Ok(
        json!({"income":money_string(income)?,"expense":money_string(expense)?,"netCashflow":money_string(net)?,"totalCash":money_string(total)?,"asOf":cutoff,"balanceLabel":"Recorded cash only"}),
    )
}
pub fn query(c: &Connection, method: &str, input: Value) -> Result<Value, FinanceError> {
    match method {
        "finance.accounts.previewReconcile" => reconcile_preview(c, &params(input)?),
        "finance.accounts.list" => named_list(c, true, params(input)?),
        "finance.categories.list" => named_list(c, false, params(input)?),
        "finance.cashflow.get" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Id {
                id: String,
            }
            get_event(c, &params::<Id>(input)?.id)
        }
        "finance.cashflow.list" | "finance.cashflow.workspace" | "finance.overview" => {
            let mut f: Filter = params(input.clone())?;
            normalize(&mut f)?;
            if method == "finance.cashflow.list" {
                return transactions(c, &f);
            }
            let cutoff = f.as_of.clone().unwrap_or_else(today);
            let summary = summary(c, &f)?;
            let meta = storage::metadata(c)?;
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            input.to_string().hash(&mut hash);
            let key = json!({"databaseEpoch":meta.database_epoch,"financeRevision":meta.finance_revision,"marketRevision":meta.market_revision,"formulaVersion":1,"valuationAsOf":cutoff,"businessCutoff":cutoff,"timezone":"Asia/Ho_Chi_Minh","scopeHash":format!("{:016x}",hash.finish())});
            if method == "finance.overview" {
                return Ok(json!({"summary":summary,"snapshotKey":key,"scope":"cash-only"}));
            }
            let accounts = named_list(
                c,
                true,
                ListOptions {
                    id: None,
                    query: String::new(),
                    offset: 0,
                    limit: 100,
                    fields: vec![],
                    include_archived: true,
                    as_of: Some(cutoff.clone()),
                },
            )?;
            let categories = named_list(
                c,
                false,
                ListOptions {
                    id: None,
                    query: String::new(),
                    offset: 0,
                    limit: 100,
                    fields: vec![],
                    include_archived: true,
                    as_of: None,
                },
            )?;
            Ok(
                json!({"summary":summary,"accounts":accounts,"categories":categories,"transactions":transactions(c,&f)?,"snapshotKey":key,"recurring":due(c,params(json!({"asOf":cutoff,"limit":20}))?)?}),
            )
        }
        "finance.recurring.list" => rules(c, params(input)?),
        "finance.recurring.due" => due(c, params(input)?),
        _ => Err(FinanceError::new(
            "unsupported",
            "This Finance query is not available.",
        )),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RuleInput {
    #[serde(default)]
    id: Option<String>,
    name: String,
    start_date: String,
    frequency: String,
    interval: u32,
    entry: Entry,
    #[serde(default = "yes")]
    active: bool,
}
fn yes() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Confirm {
    rule_id: String,
    date: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DueOptions {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    offset: u32,
    #[serde(default = "limit")]
    limit: u32,
}
#[derive(Clone)]
struct Rule {
    id: String,
    name: String,
    start: String,
    frequency: String,
    interval: u32,
    entry: Entry,
    active: bool,
}
fn load_rules(c: &Connection) -> Result<Vec<Rule>, FinanceError> {
    let mut stmt=c.prepare("SELECT id,name,start_date,frequency,interval,entry,active FROM recurring_rules ORDER BY id")?;
    let mut rows = stmt.query([])?;
    let mut result = vec![];
    while let Some(r) = rows.next()? {
        let raw: String = r.get(5)?;
        result.push(Rule {
            id: r.get(0)?,
            name: r.get(1)?,
            start: r.get(2)?,
            frequency: r.get(3)?,
            interval: r.get(4)?,
            entry: serde_json::from_str(&raw)
                .map_err(|_| FinanceError::new("data_corrupt", "A recurring rule is invalid."))?,
            active: r.get(6)?,
        });
    }
    Ok(result)
}
fn occurrence(rule: &Rule, n: u32) -> Option<NaiveDate> {
    let start = date(&rule.start).ok()?;
    let count = i64::from(n) * i64::from(rule.interval);
    if rule.frequency == "monthly" {
        let months = i64::from(start.year()) * 12 + i64::from(start.month0()) + count;
        let year = i32::try_from(months / 12).ok()?;
        if year > 9999 {
            return None;
        }
        let month = (months % 12 + 1) as u32;
        let day = start.day();
        (1..=day)
            .rev()
            .find_map(|d| NaiveDate::from_ymd_opt(year, month, d))
    } else {
        start
            .checked_add_signed(Duration::days(
                count * if rule.frequency == "weekly" { 7 } else { 1 },
            ))
            .filter(|d| d.year() <= 9999)
    }
}
fn occurrence_index(rule: &Rule, d: NaiveDate) -> Option<u32> {
    let start = date(&rule.start).ok()?;
    if d < start {
        return None;
    }
    let diff = if rule.frequency == "monthly" {
        i64::from(d.year() - start.year()) * 12 + i64::from(d.month()) - i64::from(start.month())
    } else {
        (d - start).num_days() / if rule.frequency == "weekly" { 7 } else { 1 }
    };
    let index = u32::try_from(diff / i64::from(rule.interval)).ok()?;
    if occurrence(rule, index)? == d {
        Some(index)
    } else {
        None
    }
}
fn recurring_mutate(
    tx: &Transaction<'_>,
    method: &str,
    input: Value,
) -> Result<Value, FinanceError> {
    if method == "finance.recurring.confirm" {
        let f: Confirm = params(input)?;
        actual_date(&f.date)?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT event_id FROM recurring_occurrences WHERE rule_id=?1 AND business_date=?2",
                sql![f.rule_id, f.date],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            return get_event(tx, &id);
        }
        let rule = load_rules(tx)?
            .into_iter()
            .find(|r| r.id == f.rule_id && r.active)
            .ok_or_else(missing)?;
        if occurrence_index(&rule, date(&f.date)?).is_none() {
            return Err(FinanceError::invalid(
                "This date is not an occurrence of this rule.",
            ));
        }
        let mut e = rule.entry;
        e.date = f.date.clone();
        let saved = record(tx, e, None, None)?;
        tx.execute(
            "INSERT INTO recurring_occurrences(rule_id,business_date,event_id) VALUES(?1,?2,?3)",
            sql![f.rule_id, f.date, saved["id"].as_str().unwrap()],
        )?;
        return Ok(saved);
    }
    let r: RuleInput = params(input)?;
    date(&r.start_date)?;
    let name = text(&r.name, 200, true)?;
    if !["daily", "weekly", "monthly"].contains(&r.frequency.as_str())
        || r.interval == 0
        || r.interval > 120000
    {
        return Err(FinanceError::invalid(
            "Choose a valid recurrence and positive interval.",
        ));
    }
    if !["income", "expense"].contains(&r.entry.kind.as_str())
        || r.entry.refund_line_id.is_some()
        || r.entry.to_account_id.is_some()
    {
        return Err(FinanceError::invalid(
            "Recurring drafts support income and expenses only.",
        ));
    }
    validate_template(tx, &r.entry)?;
    let raw = serde_json::to_string(&r.entry).unwrap();
    let id = if method == "finance.recurring.update" {
        let id =
            r.id.ok_or_else(|| FinanceError::invalid("Choose a rule."))?;
        if tx.execute("UPDATE recurring_rules SET name=?1,start_date=?2,frequency=?3,interval=?4,entry=?5,active=?6 WHERE id=?7",sql![name,r.start_date,r.frequency,r.interval,raw,r.active,id])?==0{return Err(missing());}
        id
    } else {
        if r.id.is_some() {
            return Err(FinanceError::invalid("New rules do not accept an ID."));
        }
        let id = storage::new_epoch()?;
        tx.execute("INSERT INTO recurring_rules(id,name,start_date,frequency,interval,entry,active) VALUES(?1,?2,?3,?4,?5,?6,?7)",sql![id,name,r.start_date,r.frequency,r.interval,raw,r.active])?;
        id
    };
    Ok(json!({"id":id,"name":name}))
}
fn rules(c: &Connection, o: DueOptions) -> Result<Value, FinanceError> {
    if o.limit == 0 || o.limit > 100 {
        return Err(FinanceError::invalid(
            "Page size must be between 1 and 100.",
        ));
    }
    let all = load_rules(c)?
        .into_iter()
        .filter(|r| o.id.as_ref().is_none_or(|id| id == &r.id))
        .collect::<Vec<_>>();
    let total = all.len() as i64;
    let items=all.into_iter().skip(o.offset as usize).take(o.limit as usize).map(|r|json!({"id":r.id,"name":r.name,"startDate":r.start,"frequency":r.frequency,"interval":r.interval,"entry":r.entry,"active":r.active})).collect();
    Ok(page(items, total, o.offset, o.limit))
}
fn due(c: &Connection, o: DueOptions) -> Result<Value, FinanceError> {
    if o.limit == 0 || o.limit > 100 {
        return Err(FinanceError::invalid(
            "Page size must be between 1 and 100.",
        ));
    }
    let as_of = date(&o.as_of.unwrap_or_else(today))?;
    let mut total = 0i64;
    let mut items = vec![];
    for rule in load_rules(c)?.into_iter().filter(|r| r.active) {
        let mut stmt =
            c.prepare("SELECT business_date FROM recurring_occurrences WHERE rule_id=?1")?;
        let confirmed_dates: Vec<String> = stmt
            .query_map([&rule.id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let start = date(&rule.start)?;
        if start > as_of {
            continue;
        }
        let periods = if rule.frequency == "monthly" {
            i64::from(as_of.year() - start.year()) * 12 + i64::from(as_of.month())
                - i64::from(start.month())
        } else {
            (as_of - start).num_days() / if rule.frequency == "weekly" { 7 } else { 1 }
        };
        let mut last = (periods / i64::from(rule.interval)) as u32;
        if occurrence(&rule, last).is_none_or(|d| d > as_of) {
            if last == 0 {
                continue;
            }
            last -= 1;
        }
        let confirmed: BTreeSet<u32> = confirmed_dates
            .iter()
            .filter_map(|d| date(d).ok().and_then(|d| occurrence_index(&rule, d)))
            .filter(|n| *n <= last)
            .collect();
        let count = i64::from(last) + 1 - confirmed.len() as i64;
        let skip = (i64::from(o.offset) - total).max(0);
        total += count;
        if skip >= count || items.len() >= o.limit as usize {
            continue;
        }
        let mut index = skip as u32;
        // Jump over already-confirmed occurrences without walking the date range.
        for used in &confirmed {
            if *used <= index {
                index += 1;
            } else {
                break;
            }
        }
        while index <= last && items.len() < o.limit as usize {
            if !confirmed.contains(&index) {
                let d = occurrence(&rule, index).ok_or_else(|| {
                    FinanceError::invalid("Recurrence exceeds the supported calendar.")
                })?;
                items.push(json!({"ruleId":rule.id,"name":rule.name,"date":d.format("%Y-%m-%d").to_string(),"entry":rule.entry}));
            }
            index += 1;
        }
    }
    Ok(page(items, total, o.offset, o.limit))
}
