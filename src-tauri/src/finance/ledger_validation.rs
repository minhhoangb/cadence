use super::{cashflow::Entry, money::parse_money, FinanceError};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::collections::BTreeMap;

type Leg = (String, Option<String>, Option<String>, i64);
fn invalid() -> FinanceError {
    FinanceError::invalid("Archived journal metadata, split lines and postings are inconsistent.")
}
#[derive(Clone)]
struct Event {
    id: String,
    date: String,
    kind: String,
    account: String,
    target: Option<String>,
    amount: i64,
    payload: Value,
    reversal: Option<String>,
    replacement: Option<String>,
    refund: Option<String>,
    reason: Option<String>,
    sequence: i64,
}
fn legs(c: &Connection, id: &str) -> Result<Vec<Leg>, FinanceError> {
    let mut s = c.prepare(
        "SELECT ledger_account,cash_account_id,category_id,amount FROM postings WHERE event_id=?1",
    )?;
    let mut v = s
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    v.sort();
    Ok(v)
}
fn cash(id: &str, n: i64) -> Leg {
    (format!("cash:{id}"), Some(id.into()), None, n)
}
fn other(key: String, cat: Option<String>, n: i64) -> Leg {
    (key, None, cat, n)
}
fn neg(n: i64) -> Result<i64, FinanceError> {
    n.checked_neg().ok_or_else(invalid)
}
fn positive(s: &str) -> Result<i64, FinanceError> {
    let n = parse_money(s)?;
    if n <= 0 {
        Err(invalid())
    } else {
        Ok(n)
    }
}
fn is_generic(kind: &str) -> bool {
    [
        "income",
        "expense",
        "transfer",
        "opening",
        "adjustment",
        "refund",
    ]
    .contains(&kind)
}

pub(super) fn validate(c: &Connection) -> Result<(), FinanceError> {
    let mut s = c.prepare("SELECT id,business_date,kind,account_id,to_account_id,amount,payload,reversal_of,replacement_of,refund_line_id,audit_reason,sequence FROM events ORDER BY sequence")?;
    let mut events = BTreeMap::new();
    for row in s.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, Option<String>>(10)?,
            r.get::<_, i64>(11)?,
        ))
    })? {
        let (
            id,
            date,
            kind,
            account,
            target,
            amount,
            payload,
            reversal,
            replacement,
            refund,
            reason,
            sequence,
        ) = row?;
        let e = Event {
            id: id.clone(),
            date,
            kind,
            account,
            target,
            amount,
            payload: serde_json::from_str(&payload).map_err(|_| invalid())?,
            reversal,
            replacement,
            refund,
            reason,
            sequence,
        };
        events.insert(id, e);
    }
    let reversals: BTreeMap<_, _> = events
        .values()
        .filter_map(|e| e.reversal.as_ref().map(|id| (id.as_str(), e)))
        .collect();
    let mut active_openings = BTreeMap::<String, usize>::new();
    let mut active_families = BTreeMap::<String, usize>::new();
    for e in events
        .values()
        .filter(|e| e.kind != "reversal" && !reversals.contains_key(e.id.as_str()))
    {
        if e.kind == "opening" {
            let n = active_openings.entry(e.account.clone()).or_default();
            *n += 1;
            if *n > 1 {
                return Err(invalid());
            }
        }
        let mut root = e;
        let mut visited = std::collections::BTreeSet::new();
        while let Some(parent) = &root.replacement {
            if !visited.insert(root.id.as_str()) {
                return Err(invalid());
            }
            root = events.get(parent).ok_or_else(invalid)?;
        }
        let n = active_families.entry(root.id.clone()).or_default();
        *n += 1;
        if *n > 1 {
            return Err(invalid());
        }
    }
    let mut active_refunds: BTreeMap<String, i128> = BTreeMap::new();
    for e in events.values() {
        let actual = legs(c, &e.id)?;
        if e.kind == "reversal" {
            let original = events
                .get(e.reversal.as_deref().ok_or_else(invalid)?)
                .ok_or_else(invalid)?;
            if original.kind == "reversal"
                || original.sequence >= e.sequence
                || original.date != e.date
                || original.account != e.account
                || original.target != e.target
                || e.amount != neg(original.amount)?
                || e.replacement.is_some()
                || e.refund.is_some()
                || e.reason.as_ref().is_none_or(|r| r.trim().is_empty())
            {
                return Err(invalid());
            }
            let mut expected = legs(c, &original.id)?
                .into_iter()
                .map(|(key, cash, cat, n)| Ok((key, cash, cat, neg(n)?)))
                .collect::<Result<Vec<_>, FinanceError>>()?;
            expected.sort();
            if actual != expected {
                return Err(invalid());
            }
            if is_generic(&original.kind) {
                let mut payload = e.payload.clone();
                let object = payload.as_object_mut().ok_or_else(invalid)?;
                if object.remove("originalKind") != Some(Value::String(original.kind.clone()))
                    || object
                        .remove("reason")
                        .and_then(|v| v.as_str().map(String::from))
                        != e.reason
                {
                    return Err(invalid());
                }
                if payload != original.payload {
                    return Err(invalid());
                }
            }
            continue;
        }
        if e.reversal.is_some() {
            return Err(invalid());
        }
        if let Some(id) = &e.replacement {
            let original = events.get(id).ok_or_else(invalid)?;
            if original.kind == "reversal"
                || original.sequence >= e.sequence
                || !reversals
                    .get(id.as_str())
                    .is_some_and(|r| r.sequence < e.sequence)
                || e.reason.as_ref().is_none_or(|s| s.trim().is_empty())
            {
                return Err(invalid());
            }
            if is_generic(&e.kind) && (original.kind != e.kind || original.refund != e.refund) {
                return Err(invalid());
            }
        }
        if e.kind.starts_with("trade_") {
            let exists: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM asset_events WHERE event_id=?1)",
                [&e.id],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(invalid());
            }
            continue;
        }
        if ["debt_opening", "debt_borrow", "debt_payment"].contains(&e.kind.as_str()) {
            let id = e.payload["debtId"].as_str().ok_or_else(invalid)?;
            let exists: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM debts WHERE id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(invalid());
            }
            if e.kind == "debt_payment" {
                let exists: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM debt_payments WHERE event_id=?1 AND debt_id=?2)",
                    rusqlite::params![e.id, id],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Err(invalid());
                }
            }
            continue;
        }
        if !is_generic(&e.kind) {
            return Err(invalid());
        }
        let p: Entry = serde_json::from_value(e.payload.clone()).map_err(|_| invalid())?;
        let n = if ["opening", "adjustment"].contains(&p.kind.as_str()) {
            parse_money(&p.amount)?
        } else {
            positive(&p.amount)?
        };
        if p.kind != e.kind
            || p.account_id != e.account
            || p.date != e.date
            || p.to_account_id != e.target
            || n != e.amount
            || p.refund_line_id != e.refund
            || (p.kind != "transfer" && (p.to_account_id.is_some() || p.fee != "0"))
            || (p.kind != "refund" && p.refund_line_id.is_some())
            || (!["expense", "transfer"].contains(&p.kind.as_str()) && !p.splits.is_empty())
        {
            return Err(invalid());
        }
        if p.note.chars().count() > 4000
            || p.source.chars().count() > 200
            || p.payee.chars().count() > 200
        {
            return Err(invalid());
        }
        let mut expected = vec![cash(
            &p.account_id,
            if ["expense", "transfer"].contains(&p.kind.as_str()) {
                neg(n)?
            } else {
                n
            },
        )];
        let mut lines = vec![];
        match p.kind.as_str() {
            "income" => {
                if !["active", "scalable", "passive"].contains(&p.income_group.as_str())
                    || p.category_id.is_some()
                {
                    return Err(invalid());
                }
                expected.push(other(format!("income:{}", p.income_group), None, neg(n)?));
            }
            "expense" => {
                let mut sum = 0i128;
                for line in &p.splits {
                    let value = positive(&line.amount)?;
                    sum += i128::from(value);
                    let id = line.id.clone().ok_or_else(invalid)?;
                    lines.push((id, line.category_id.clone(), value));
                    expected.push(other(
                        format!("expense:{}", line.category_id),
                        Some(line.category_id.clone()),
                        value,
                    ));
                }
                if sum != i128::from(n) {
                    return Err(invalid());
                }
            }
            "transfer" => {
                let target = p.to_account_id.as_deref().ok_or_else(invalid)?;
                if target == p.account_id {
                    return Err(invalid());
                }
                let fee = parse_money(&p.fee)?;
                if fee < 0 {
                    return Err(invalid());
                }
                expected.push(cash(target, n));
                if fee > 0 {
                    expected.push(cash(&p.account_id, neg(fee)?));
                    expected.push(other(
                        "expense:category-fees".into(),
                        Some("category-fees".into()),
                        fee,
                    ));
                    if p.splits.len() != 1
                        || p.splits[0].category_id != "category-fees"
                        || parse_money(&p.splits[0].amount)? != fee
                    {
                        return Err(invalid());
                    }
                    lines.push((
                        p.splits[0].id.clone().ok_or_else(invalid)?,
                        "category-fees".into(),
                        fee,
                    ));
                } else if !p.splits.is_empty() {
                    return Err(invalid());
                }
            }
            "opening" => expected.push(other("equity:opening".into(), None, neg(n)?)),
            "adjustment" => {
                if p.note.trim().is_empty() {
                    return Err(invalid());
                }
                expected.push(other("equity:adjustment".into(), None, neg(n)?));
            }
            "refund" => {
                let id = p.refund_line_id.as_deref().ok_or_else(invalid)?;
                let original:Option<(String,String,i64,String)>=c.query_row("SELECT l.event_id,l.category_id,l.amount,e.business_date FROM expense_lines l JOIN events e ON e.id=l.event_id WHERE l.id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
                let (parent, cat, _, date) = original.ok_or_else(invalid)?;
                if p.category_id.as_deref() != Some(&cat) || p.date < date {
                    return Err(invalid());
                }
                expected.push(other(format!("expense:{cat}"), Some(cat), neg(n)?));
                if !reversals.contains_key(e.id.as_str()) {
                    if reversals.contains_key(parent.as_str()) {
                        return Err(invalid());
                    }
                    *active_refunds.entry(id.into()).or_default() += i128::from(n);
                }
            }
            _ => return Err(invalid()),
        }
        expected.sort();
        if expected != actual {
            return Err(invalid());
        }
        let mut statement =
            c.prepare("SELECT id,category_id,amount FROM expense_lines WHERE event_id=?1")?;
        let mut actual_lines = statement
            .query_map([&e.id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        actual_lines.sort();
        lines.sort();
        if actual_lines != lines {
            return Err(invalid());
        }
    }
    for (id, n) in active_refunds {
        let eligible: i64 =
            c.query_row("SELECT amount FROM expense_lines WHERE id=?1", [id], |r| {
                r.get(0)
            })?;
        if n > i128::from(eligible) {
            return Err(invalid());
        }
    }
    Ok(())
}
