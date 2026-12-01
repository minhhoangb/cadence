use super::{
    cashflow,
    ledger::{self, Event, Posting},
    money::{parse_decimal, parse_money, round_money},
    params, storage, FinanceError,
};
use chrono::{Datelike, Months};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use rust_decimal::{Decimal, MathematicalOps};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    hash::{Hash, Hasher},
};
fn invalid(s: &str) -> FinanceError {
    FinanceError::invalid(s)
}
fn zero() -> String {
    "0".into()
}
fn account() -> String {
    "account-default".into()
}
fn limit() -> u32 {
    20
}
fn text(s: &str, max: usize, required: bool) -> Result<String, FinanceError> {
    let s = s.trim();
    if (required && s.is_empty())
        || s.chars().count() > max
        || s.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(invalid("Invalid debt name, note or reason."));
    }
    Ok(s.into())
}
fn actual(s: &str) -> Result<(), FinanceError> {
    cashflow::date(s)?;
    if s > cashflow::today().as_str() {
        return Err(invalid("Actual debt dates cannot be in the future."));
    }
    Ok(())
}
fn nn(s: &str) -> Result<i64, FinanceError> {
    let n = parse_money(s)?;
    if n < 0 {
        return Err(invalid("Debt amounts cannot be negative."));
    }
    Ok(n)
}
fn checked(n: Option<Decimal>) -> Result<Decimal, FinanceError> {
    n.ok_or_else(|| invalid("Debt calculation exceeds supported precision."))
}
fn money(n: i128) -> Result<String, FinanceError> {
    cashflow::money_string(n)
}
fn amount(n: i128) -> Result<i64, FinanceError> {
    parse_money(&money(n)?)
}
fn active(c: &Connection, table: &str, id: &str) -> Result<(), FinanceError> {
    let sql = match table {
        "accounts" => "SELECT archived FROM accounts WHERE id=?1",
        _ => "SELECT archived FROM categories WHERE id=?1",
    };
    let a: Option<bool> = c.query_row(sql, [id], |r| r.get(0)).optional()?;
    if a != Some(false) {
        return Err(invalid("Choose an active account/category."));
    }
    Ok(())
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Terms {
    annual_rate: String,
    months: u32,
    method: String,
    first_due_date: String,
    #[serde(default = "zero")]
    custom_payment: String,
    #[serde(default = "zero")]
    fee_per_period: String,
}
fn validate_terms(t: &Terms, eff: &str) -> Result<(), FinanceError> {
    cashflow::date(eff)?;
    let first = cashflow::date(&t.first_due_date)?;
    let rate = parse_decimal(&t.annual_rate)?;
    if !(1..=1200).contains(&t.months)
        || rate < Decimal::ZERO
        || rate > Decimal::from(10)
        || t.first_due_date.as_str() <= eff
        || !matches!(
            t.method.as_str(),
            "pmt" | "equal_principal" | "interest_only" | "custom"
        )
    {
        return Err(invalid("Use 1–1200 months, annual rate 0–10, a supported method and a first due date after the effective date."));
    }
    if first
        .checked_add_months(Months::new(t.months - 1))
        .is_none_or(|d| d.year() > 9999)
    {
        return Err(invalid("Debt schedule exceeds the supported calendar."));
    }
    nn(&t.fee_per_period)?;
    let custom = nn(&t.custom_payment)?;
    if (t.method == "custom" && custom == 0) || (t.method != "custom" && custom != 0) {
        return Err(invalid(
            "Custom payment is required only for the custom method.",
        ));
    }
    Ok(())
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Debt {
    name: String,
    kind: String,
    #[serde(default)]
    creditor: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    asset_ids: Vec<String>,
}
fn validate_debt(c: &Connection, d: &mut Debt) -> Result<(), FinanceError> {
    d.name = text(&d.name, 200, true)?;
    d.kind = text(&d.kind, 100, true)?;
    d.creditor = text(&d.creditor, 200, false)?;
    d.note = text(&d.note, 4000, false)?;
    let mut ids = BTreeSet::new();
    for id in &d.asset_ids {
        let exists: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM assets WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if !exists || !ids.insert(id) {
            return Err(invalid("Asset links must be existing unique IDs."));
        }
    }
    Ok(())
}
fn load(c: &Connection, id: &str) -> Result<(Debt, String, Value), FinanceError> {
    let row:Option<(String,String,String)>=c.query_row("SELECT d.payload,e.business_date,e.payload FROM debts d JOIN events e ON e.id=d.opening_event_id WHERE d.id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let (d, date, opening) =
        row.ok_or_else(|| FinanceError::new("not_found", "Debt was not found."))?;
    Ok((
        params(serde_json::from_str(&d).map_err(|_| invalid("Invalid debt metadata."))?)?,
        date,
        serde_json::from_str(&opening).map_err(|_| invalid("Invalid opening debt."))?,
    ))
}
pub fn total(c: &Connection, at: &str) -> Result<i64, FinanceError> {
    let mut q=c.prepare("SELECT p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE p.ledger_account LIKE 'liability:debt:%' AND e.business_date<=?1")?;
    let mut n = 0i128;
    for r in q.query_map([at], |r| r.get::<_, i64>(0))? {
        n -= i128::from(r?);
    }
    amount(n)
}
fn outstanding(c: &Connection, id: &str, at: &str) -> Result<i64, FinanceError> {
    let mut q=c.prepare("SELECT p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE p.ledger_account=?1 AND e.business_date<=?2")?;
    let mut n = 0i128;
    for r in q.query_map(sql![format!("liability:debt:{id}"), at], |r| {
        r.get::<_, i64>(0)
    })? {
        n -= i128::from(r?);
    }
    amount(n)
}
fn post(key: String, cash: Option<String>, cat: Option<String>, n: i64) -> Posting {
    Posting {
        ledger_account: key,
        cash_account_id: cash,
        category_id: cat,
        amount: n,
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Payment {
    debt_id: String,
    date: String,
    #[serde(default = "account")]
    account_id: String,
    #[serde(default = "zero")]
    principal: String,
    #[serde(default = "zero")]
    interest: String,
    #[serde(default = "zero")]
    fee: String,
    #[serde(default)]
    category_id: Option<String>,
    #[serde(default)]
    note: String,
}
fn payment_legs(p: &Payment) -> Result<(Vec<Posting>, i64), FinanceError> {
    let (pr, interest, fee) = (nn(&p.principal)?, nn(&p.interest)?, nn(&p.fee)?);
    let sum = amount(i128::from(pr) + i128::from(interest) + i128::from(fee))?;
    if sum == 0 {
        return Err(invalid("Enter a positive payment component."));
    }
    let mut legs = vec![
        post(
            format!("cash:{}", p.account_id),
            Some(p.account_id.clone()),
            None,
            -sum,
        ),
        post(
            format!("liability:debt:{}", p.debt_id),
            None,
            p.category_id.clone(),
            pr,
        ),
    ];
    if interest > 0 {
        legs.push(post(
            "expense:debt_interest".into(),
            None,
            p.category_id.clone(),
            interest,
        ));
    }
    if fee > 0 {
        legs.push(post(
            "expense:debt_fee".into(),
            None,
            p.category_id.clone(),
            fee,
        ));
    }
    Ok((legs, sum))
}
fn payment(
    tx: &Transaction<'_>,
    p: &Payment,
    replacement: Option<&str>,
    reason: Option<&str>,
) -> Result<Value, FinanceError> {
    let (d, start, _) = load(tx, &p.debt_id)?;
    actual(&p.date)?;
    if p.date < start {
        return Err(invalid("Payment cannot precede the opening debt date."));
    }
    text(&p.note, 4000, false)?;
    active(tx, "accounts", &p.account_id)?;
    let (legs, sum) = payment_legs(p)?;
    if super::budget::on_budget_at(tx, &p.account_id, &p.date, false)? && p.category_id.is_none() {
        return Err(invalid("Choose a budget category funding this payment."));
    }
    if let Some(cat) = &p.category_id {
        active(tx, "categories", cat)?;
    }
    let id = storage::new_epoch()?;
    let mut payload = serde_json::to_value(p).unwrap();
    payload["kind"] = json!("debt_payment");
    payload["amount"] = json!((-sum).to_string());
    payload["source"] = json!(d.name);
    ledger::post_event(
        tx,
        Event {
            id: &id,
            date: &p.date,
            kind: "debt_payment",
            account_id: &p.account_id,
            to_account_id: None,
            amount: -sum,
            payload: &payload,
            reversal_of: None,
            replacement_of: replacement,
            refund_line_id: None,
            audit_reason: reason,
        },
        &legs,
    )?;
    tx.execute(
        "INSERT INTO debt_payments VALUES(?1,?2,?3)",
        sql![id, p.debt_id, serde_json::to_string(p).unwrap()],
    )?;
    Ok(json!({"id":id,"entry":p}))
}
fn term_history(c: &Connection, id: &str) -> Result<Vec<Value>, FinanceError> {
    let mut q=c.prepare("SELECT sequence,effective_date,payload,reason,created_at FROM debt_terms WHERE debt_id=?1 ORDER BY effective_date,sequence")?;
    let mut out = vec![];
    for r in q.query_map([id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (seq, d, p, reason, time) = r?;
        out.push(json!({"version":seq,"effectiveDate":d,"terms":serde_json::from_str::<Value>(&p).map_err(|_|invalid("Invalid debt terms."))?,"reason":reason,"createdAt":time}));
    }
    Ok(out)
}
pub(super) fn validate_postings(c: &Connection) -> Result<(), FinanceError> {
    let mut q=c.prepare("SELECT p.event_id,p.payload,e.kind,e.business_date,e.account_id,e.amount,e.payload FROM debt_payments p JOIN events e ON e.id=p.event_id")?;
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, String>(6)?,
        ))
    })? {
        let (id, raw, kind, date, account, n, raw_event) = row?;
        let p: Payment =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid debt payment archive."))?;
        let (legs, sum) = payment_legs(&p)?;
        let mut v: Value = serde_json::from_str(&raw_event)
            .map_err(|_| invalid("Invalid debt journal payload."))?;
        if v["kind"] != "debt_payment" || v["amount"] != (-sum).to_string() {
            return Err(invalid(
                "Debt payment classification/amount is inconsistent.",
            ));
        }
        let obj = v
            .as_object_mut()
            .ok_or_else(|| invalid("Invalid debt journal payload."))?;
        obj.remove("kind");
        obj.remove("amount");
        obj.remove("source");
        if v != serde_json::to_value(&p).unwrap()
            || kind != "debt_payment"
            || date != p.date
            || account != p.account_id
            || n != -sum
        {
            return Err(invalid("Debt journal metadata disagrees with the payment."));
        }
        ledger::validate_postings(c, &id, &legs)?;
    }
    let mut q=c.prepare("SELECT id,kind,account_id,amount,payload FROM events WHERE kind IN ('debt_opening','debt_borrow')")?;
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (id, kind, account, n, raw) = row?;
        let v: Value =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid debt opening archive."))?;
        let debt = v["debtId"]
            .as_str()
            .ok_or_else(|| invalid("Debt opening identity is missing."))?;
        let pr = nn(v["principal"]
            .as_str()
            .ok_or_else(|| invalid("Debt opening principal is missing."))?)?;
        let exists: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM debts WHERE id=?1)",
            [debt],
            |r| r.get(0),
        )?;
        let borrow = v["mode"] == "borrow";
        if !exists
            || (!borrow && v["mode"] != "opening")
            || v["kind"] != kind
            || kind
                != if borrow {
                    "debt_borrow"
                } else {
                    "debt_opening"
                }
            || n != if borrow { pr } else { 0 }
            || v["amount"] != n.to_string()
        {
            return Err(invalid("Debt opening metadata disagrees with its journal."));
        }
        let legs = vec![
            post(format!("liability:debt:{debt}"), None, None, -pr),
            if borrow {
                post(format!("cash:{account}"), Some(account), None, pr)
            } else {
                post("equity:opening_debt".into(), None, None, pr)
            },
        ];
        ledger::validate_postings(c, &id, &legs)?;
    }
    Ok(())
}
fn payments(c: &Connection, id: &str, at: &str, history: bool) -> Result<Vec<Value>, FinanceError> {
    let mut q=c.prepare("SELECT e.id,e.business_date,e.payload,e.kind,e.created_at,e.audit_reason,EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id),e.reversal_of,e.replacement_of FROM events e WHERE (e.id IN(SELECT event_id FROM debt_payments WHERE debt_id=?1) OR e.reversal_of IN(SELECT event_id FROM debt_payments WHERE debt_id=?1)) AND e.business_date<=?2 ORDER BY e.business_date,e.sequence")?;
    let mut out = vec![];
    let mut rows = q.query(sql![id, at])?;
    while let Some(r) = rows.next()? {
        let reversed: bool = r.get(6)?;
        let kind: String = r.get(3)?;
        if !history && (reversed || kind == "reversal") {
            continue;
        }
        let raw: String = r.get(2)?;
        out.push(json!({"id":r.get::<_,String>(0)?,"date":r.get::<_,String>(1)?,"entry":serde_json::from_str::<Value>(&raw).map_err(|_|invalid("Invalid debt payment."))?,"kind":kind,"createdAt":r.get::<_,String>(4)?,"reason":r.get::<_,Option<String>>(5)?,"status":if reversed{"reversed"}else{"active"},"reversalOf":r.get::<_,Option<String>>(7)?,"replacementOf":r.get::<_,Option<String>>(8)?}));
    }
    Ok(out)
}
#[derive(Clone)]
struct Row {
    date: String,
    principal: i64,
    interest: i64,
    fee: i64,
    balance: i64,
    paid: [i64; 3],
}
fn fixed_payment(t: &Terms, balance: i64, n: u32) -> Result<i64, FinanceError> {
    let p = Decimal::from(balance);
    let rate = checked(parse_decimal(&t.annual_rate)?.checked_div(Decimal::from(12)))?;
    let value = match t.method.as_str() {
        "equal_principal" => checked(p.checked_div(Decimal::from(n)))?,
        "custom" => Decimal::from(nn(&t.custom_payment)?),
        "interest_only" => Decimal::ZERO,
        _ => {
            if rate == Decimal::ZERO {
                checked(p.checked_div(Decimal::from(n)))?
            } else {
                let base = checked(Decimal::ONE.checked_add(rate))?;
                let power = checked(base.checked_powi(i64::from(n)))?;
                checked(checked(p.checked_mul(rate))?.checked_div(checked(
                    Decimal::ONE.checked_sub(checked(Decimal::ONE.checked_div(power))?),
                )?))?
            }
        }
    };
    round_money(value)
}
fn due_date(t: &Terms, index: u32) -> Result<String, FinanceError> {
    cashflow::date(&t.first_due_date)?
        .checked_add_months(Months::new(index))
        .filter(|d| d.year() <= 9999)
        .map(|d| d.to_string())
        .ok_or_else(|| invalid("Schedule exceeds supported calendar."))
}
// Projection assumes scheduled dues are paid on time; arrears remain separately visible.
pub fn build_schedule(c: &Connection, id: &str, at: &str) -> Result<Vec<Value>, FinanceError> {
    let (_, start, opening) = load(c, id)?;
    if start.as_str() > at {
        return Ok(vec![]);
    }
    let history = term_history(c, id)?;
    let mut versions: Vec<Value> = vec![];
    for version in history {
        if versions
            .last()
            .is_some_and(|old| old["effectiveDate"] == version["effectiveDate"])
        {
            versions.pop();
        }
        versions.push(version);
    }
    let pays = payments(c, id, at, false)?;
    let mut rows: Vec<Row> = vec![];
    let mut pi = 0;
    let mut credits = [0i128; 2];
    let mut actual_balance = nn(opening["principal"].as_str().unwrap())?;
    let mut projected = actual_balance;
    for (vi, version) in versions.iter().enumerate() {
        let next = versions
            .get(vi + 1)
            .and_then(|v| v["effectiveDate"].as_str());
        let t: Terms = params(version["terms"].clone())?;
        let arrears: i128 = rows
            .iter()
            .map(|r| i128::from(r.principal - r.paid[0]))
            .sum();
        projected = amount(i128::from(actual_balance) - arrears)?.max(0);
        let mut fixed = fixed_payment(&t, projected, t.months)?;
        for index in 0..t.months {
            let due = due_date(&t, index)?;
            if next.is_some_and(|n| due.as_str() > n) {
                break;
            }
            while pi < pays.len()
                && pays[pi]["date"].as_str().unwrap() < due.as_str()
                && next.is_none_or(|n| pays[pi]["date"].as_str().unwrap() <= n)
            {
                let p = &pays[pi]["entry"];
                let prepaid = apply_payment(
                    &mut rows,
                    &mut credits,
                    &mut actual_balance,
                    &mut projected,
                    p,
                )?;
                if prepaid > 0 {
                    fixed = fixed_payment(&t, projected, t.months - index)?;
                }
                pi += 1;
            }
            if projected > 0 {
                let rate = checked(parse_decimal(&t.annual_rate)?.checked_div(Decimal::from(12)))?;
                let interest = round_money(checked(Decimal::from(projected).checked_mul(rate))?)?;
                let principal = if index == t.months - 1 {
                    projected
                } else {
                    match t.method.as_str() {
                        "equal_principal" => fixed.min(projected),
                        "interest_only" => 0,
                        _ => fixed.saturating_sub(interest).max(0).min(projected),
                    }
                };
                projected -= principal;
                let fee = nn(&t.fee_per_period)?;
                let mut row = Row {
                    date: due.clone(),
                    principal,
                    interest,
                    fee,
                    balance: projected,
                    paid: [0; 3],
                };
                for (j, n) in [interest, fee].iter().enumerate() {
                    let used = credits[j].min(i128::from(*n));
                    row.paid[j + 1] = used as i64;
                    credits[j] -= used;
                }
                rows.push(row);
            }
            while pi < pays.len() && pays[pi]["date"].as_str().unwrap() == due.as_str() {
                let prepaid = apply_payment(
                    &mut rows,
                    &mut credits,
                    &mut actual_balance,
                    &mut projected,
                    &pays[pi]["entry"],
                )?;
                if prepaid > 0 && index + 1 < t.months {
                    fixed = fixed_payment(&t, projected, t.months - index - 1)?;
                }
                pi += 1;
            }
        }
        // Include payments between the last due and a later effective term change.
        if let Some(n) = next {
            while pi < pays.len() && pays[pi]["date"].as_str().unwrap() <= n {
                apply_payment(
                    &mut rows,
                    &mut credits,
                    &mut actual_balance,
                    &mut projected,
                    &pays[pi]["entry"],
                )?;
                pi += 1;
            }
        }
    }
    while pi < pays.len() {
        apply_payment(
            &mut rows,
            &mut credits,
            &mut actual_balance,
            &mut projected,
            &pays[pi]["entry"],
        )?;
        pi += 1;
    }
    rows.into_iter().map(|r|{let total=money(i128::from(r.principal)+i128::from(r.interest)+i128::from(r.fee))?;let remaining=money(i128::from(r.principal-r.paid[0])+i128::from(r.interest-r.paid[1])+i128::from(r.fee-r.paid[2]))?;let status=if remaining=="0"{"paid"}else if r.date.as_str()<at{"overdue"}else if r.date.as_str()==at{"due"}else{"upcoming"};Ok(json!({"date":r.date,"principal":r.principal.to_string(),"interest":r.interest.to_string(),"fee":r.fee.to_string(),"total":total,"balance":r.balance.to_string(),"paidPrincipal":r.paid[0].to_string(),"paidInterest":r.paid[1].to_string(),"paidFee":r.paid[2].to_string(),"remaining":remaining,"status":status}))}).collect()
}
fn apply_payment(
    rows: &mut [Row],
    credits: &mut [i128; 2],
    actual: &mut i64,
    projected: &mut i64,
    p: &Value,
) -> Result<i64, FinanceError> {
    let pr = nn(p["principal"].as_str().unwrap())?;
    *actual = actual.checked_sub(pr).filter(|v| *v >= 0).ok_or_else(|| {
        invalid("Principal payment exceeds outstanding debt at a historical cutoff.")
    })?;
    let date = p["date"].as_str().unwrap();
    let mut remaining = pr;
    for row in rows.iter_mut().filter(|r| r.date.as_str() <= date) {
        let n = remaining.min(row.principal - row.paid[0]);
        row.paid[0] += n;
        remaining -= n;
    }
    *projected = projected
        .checked_sub(remaining)
        .filter(|v| *v >= 0)
        .ok_or_else(|| invalid("Payment exceeds projected principal."))?;
    for (j, key) in ["interest", "fee"].iter().enumerate() {
        let mut n = i128::from(nn(p[*key].as_str().unwrap())?) + credits[j];
        for row in rows.iter_mut().filter(|r| r.date.as_str() <= date) {
            let due = if j == 0 { row.interest } else { row.fee };
            let used = n.min(i128::from(due - row.paid[j + 1]));
            row.paid[j + 1] += used as i64;
            n -= used;
        }
        credits[j] = n;
    }
    Ok(remaining)
}
pub fn validate(c: &Connection) -> Result<(), FinanceError> {
    let mut q = c.prepare("SELECT id FROM debts")?;
    for id in q.query_map([], |r| r.get::<_, String>(0))? {
        let id = id?;
        let mut q=c.prepare("SELECT e.business_date,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE p.ledger_account=?1 ORDER BY e.business_date,e.sequence,p.id")?;
        let mut n = 0i128;
        for r in q.query_map([format!("liability:debt:{id}")], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })? {
            let (_, a) = r?;
            n -= i128::from(a);
            if n < 0 {
                return Err(invalid("Payment exceeds outstanding principal."));
            }
            money(n)?;
        }
        build_schedule(c, &id, &cashflow::today())?;
    }
    let mut q = c.prepare("SELECT DISTINCT business_date FROM events ORDER BY 1")?;
    for d in q.query_map([], |r| r.get::<_, String>(0))? {
        total(c, &d?)?;
    }
    Ok(())
}
pub(super) fn validate_archive(c: &Connection) -> Result<(), FinanceError> {
    let mut q = c.prepare("SELECT id FROM debts")?;
    for id in q.query_map([], |r| r.get::<_, String>(0))? {
        let (mut d, start, opening) = load(c, &id?)?;
        validate_debt(c, &mut d)?;
        actual(&start)?;
        nn(opening["principal"]
            .as_str()
            .ok_or_else(|| invalid("Debt opening principal is missing."))?)?;
    }
    let mut q = c.prepare("SELECT effective_date,payload FROM debt_terms")?;
    for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (date, raw) = row?;
        let t: Terms =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid archived debt terms."))?;
        validate_terms(&t, &date)?;
    }
    let mut q=c.prepare("SELECT p.debt_id,e.business_date,p.payload FROM debt_payments p JOIN events e ON e.id=p.event_id")?;
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, date, raw) = row?;
        let p: Payment =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid archived debt payment."))?;
        if p.debt_id != id || p.date != date {
            return Err(invalid("Debt payment identity is inconsistent."));
        }
        actual(&date)?;
        if i128::from(nn(&p.principal)?) + i128::from(nn(&p.interest)?) + i128::from(nn(&p.fee)?)
            == 0
        {
            return Err(invalid("Invalid zero debt payment."));
        }
    }
    Ok(())
}
fn token(c: &Connection, p: &Value) -> Result<String, FinanceError> {
    let m = storage::metadata(c)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    json!([m.database_epoch, m.finance_revision, m.market_revision, p])
        .to_string()
        .hash(&mut h);
    Ok(format!("{:016x}", h.finish()))
}
fn reverse(tx: &Transaction<'_>, id: &str, reason: &str) -> Result<Payment, FinanceError> {
    text(reason, 4000, true)?;
    let raw:Option<String>=tx.query_row("SELECT p.payload FROM debt_payments p WHERE p.event_id=?1 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=p.event_id)",[id],|r|r.get(0)).optional()?;
    let p: Payment = params(
        serde_json::from_str(&raw.ok_or_else(|| invalid("Choose an active debt payment."))?)
            .map_err(|_| invalid("Invalid payment."))?,
    )?;
    let mut q = tx.prepare(
        "SELECT ledger_account,cash_account_id,category_id,amount FROM postings WHERE event_id=?1",
    )?;
    let legs = q
        .query_map([id], |r| {
            Ok(post(
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)?.checked_neg().unwrap(),
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut payload = serde_json::to_value(&p).unwrap();
    payload["kind"] = json!("debt_payment");
    let rid = storage::new_epoch()?;
    let n = amount(
        i128::from(nn(&p.principal)?) + i128::from(nn(&p.interest)?) + i128::from(nn(&p.fee)?),
    )?;
    ledger::post_event(
        tx,
        Event {
            id: &rid,
            date: &p.date,
            kind: "reversal",
            account_id: &p.account_id,
            to_account_id: None,
            amount: n,
            payload: &payload,
            reversal_of: Some(id),
            replacement_of: None,
            refund_line_id: None,
            audit_reason: Some(reason),
        },
        &legs,
    )?;
    Ok(p)
}
pub fn mutate(tx: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    let before: i64 = tx.query_row("SELECT COALESCE(max(sequence),0) FROM events", [], |r| {
        r.get(0)
    })?;
    let result = write(tx, method, input, false)?;
    validate(tx)?;
    ledger::validate_changed_balances(tx, before)?;
    super::budget::validate(tx)?;
    Ok(result)
}
fn write(
    tx: &Transaction<'_>,
    method: &str,
    input: Value,
    preview: bool,
) -> Result<Value, FinanceError> {
    match method {
        "finance.debts.correctOpening" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                id: String,
                principal: String,
                reason: String,
                #[serde(default)]
                preview_token: Option<String>,
            }
            let p: P = params(input.clone())?;
            let mut signed = input;
            signed.as_object_mut().unwrap().remove("previewToken");
            if !preview
                && p.preview_token.as_deref() != Some(token(tx, &json!([method, signed]))?.as_str())
            {
                return Err(FinanceError::new(
                    "stale_snapshot",
                    "Preview this opening correction again.",
                ));
            }
            text(&p.reason, 4000, true)?;
            load(tx, &p.id)?;
            let principal = nn(&p.principal)?;
            let (old,date,kind,account,old_amount,raw):(String,String,String,String,i64,String)=tx.query_row("SELECT e.id,e.business_date,e.kind,e.account_id,e.amount,e.payload FROM debts d JOIN events e ON e.id=d.opening_event_id WHERE d.id=?1",[&p.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
            let mut payload: Value =
                serde_json::from_str(&raw).map_err(|_| invalid("Invalid debt opening."))?;
            let borrow = payload["mode"] == "borrow";
            let mut q=tx.prepare("SELECT ledger_account,cash_account_id,category_id,amount FROM postings WHERE event_id=?1")?;
            let mut reversed = vec![];
            for leg in q.query_map([&old], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })? {
                let (key, cash, cat, n) = leg?;
                reversed.push(post(
                    key,
                    cash,
                    cat,
                    n.checked_neg()
                        .ok_or_else(|| invalid("Cannot reverse opening amount."))?,
                ));
            }
            let reversal = storage::new_epoch()?;
            ledger::post_event(
                tx,
                Event {
                    id: &reversal,
                    date: &date,
                    kind: "reversal",
                    account_id: &account,
                    to_account_id: None,
                    amount: -old_amount,
                    payload: &payload,
                    reversal_of: Some(&old),
                    replacement_of: None,
                    refund_line_id: None,
                    audit_reason: Some(&p.reason),
                },
                &reversed,
            )?;
            payload["principal"] = json!(p.principal);
            payload["amount"] = json!(if borrow {
                principal.to_string()
            } else {
                "0".into()
            });
            let legs = vec![
                post(format!("liability:debt:{}", p.id), None, None, -principal),
                if borrow {
                    post(
                        format!("cash:{account}"),
                        Some(account.clone()),
                        None,
                        principal,
                    )
                } else {
                    post("equity:opening_debt".into(), None, None, principal)
                },
            ];
            let replacement = storage::new_epoch()?;
            ledger::post_event(
                tx,
                Event {
                    id: &replacement,
                    date: &date,
                    kind: &kind,
                    account_id: &account,
                    to_account_id: None,
                    amount: if borrow { principal } else { 0 },
                    payload: &payload,
                    reversal_of: None,
                    replacement_of: Some(&old),
                    refund_line_id: None,
                    audit_reason: Some(&p.reason),
                },
                &legs,
            )?;
            tx.execute(
                "UPDATE debts SET opening_event_id=?2 WHERE id=?1",
                sql![p.id, replacement],
            )?;
            Ok(json!({"id":p.id,"eventId":replacement}))
        }
        "finance.debts.create" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                #[serde(flatten)]
                debt: Debt,
                mode: String,
                principal: String,
                date: String,
                #[serde(default = "account")]
                account_id: String,
                terms: Terms,
            }
            let mut p: P = params(input)?;
            validate_debt(tx, &mut p.debt)?;
            actual(&p.date)?;
            validate_terms(&p.terms, &p.date)?;
            let n = nn(&p.principal)?;
            if n == 0 || !matches!(p.mode.as_str(), "opening" | "borrow") {
                return Err(invalid(
                    "Choose opening/borrow and positive outstanding principal.",
                ));
            }
            active(tx, "accounts", &p.account_id)?;
            let id = storage::new_epoch()?;
            let eid = storage::new_epoch()?;
            let payload = json!({"debtId":id,"kind":format!("debt_{}",p.mode),"principal":p.principal,"amount":if p.mode=="borrow"{p.principal.clone()}else{"0".into()},"source":p.debt.name,"mode":p.mode,"historyIncomplete":p.mode=="opening"});
            let legs = vec![
                post(format!("liability:debt:{id}"), None, None, -n),
                if p.mode == "borrow" {
                    post(
                        format!("cash:{}", p.account_id),
                        Some(p.account_id.clone()),
                        None,
                        n,
                    )
                } else {
                    post("equity:opening_debt".into(), None, None, n)
                },
            ];
            ledger::post_event(
                tx,
                Event {
                    id: &eid,
                    date: &p.date,
                    kind: if p.mode == "borrow" {
                        "debt_borrow"
                    } else {
                        "debt_opening"
                    },
                    account_id: &p.account_id,
                    to_account_id: None,
                    amount: if p.mode == "borrow" { n } else { 0 },
                    payload: &payload,
                    reversal_of: None,
                    replacement_of: None,
                    refund_line_id: None,
                    audit_reason: None,
                },
                &legs,
            )?;
            tx.execute(
                "INSERT INTO debts VALUES(?1,?2,?3)",
                sql![id, serde_json::to_string(&p.debt).unwrap(), eid],
            )?;
            tx.execute("INSERT INTO debt_terms(debt_id,effective_date,payload,reason) VALUES(?1,?2,?3,'Initial terms')",sql![id,p.date,serde_json::to_string(&p.terms).unwrap()])?;
            Ok(json!({"id":id,"eventId":eid}))
        }
        "finance.debts.update" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct P {
                id: String,
                debt: Debt,
            }
            let mut p: P = params(input)?;
            load(tx, &p.id)?;
            validate_debt(tx, &mut p.debt)?;
            tx.execute(
                "UPDATE debts SET payload=?2 WHERE id=?1",
                sql![p.id, serde_json::to_string(&p.debt).unwrap()],
            )?;
            Ok(json!({"id":p.id}))
        }
        "finance.debts.changeTerms" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                id: String,
                effective_date: String,
                terms: Terms,
                reason: String,
            }
            let p: P = params(input)?;
            load(tx, &p.id)?;
            validate_terms(&p.terms, &p.effective_date)?;
            text(&p.reason, 4000, true)?;
            let last: String = tx.query_row(
                "SELECT max(effective_date) FROM debt_terms WHERE debt_id=?1",
                [&p.id],
                |r| r.get(0),
            )?;
            if p.effective_date < last {
                return Err(invalid("Use the latest effective date to correct its terms, or a later date for new terms."));
            }
            tx.execute(
                "INSERT INTO debt_terms(debt_id,effective_date,payload,reason) VALUES(?1,?2,?3,?4)",
                sql![
                    p.id,
                    p.effective_date,
                    serde_json::to_string(&p.terms).unwrap(),
                    p.reason
                ],
            )?;
            Ok(json!({"id":p.id}))
        }
        "finance.debts.pay" => {
            let p: Payment = params(input)?;
            payment(tx, &p, None, None)
        }
        "finance.debts.updatePayment" | "finance.debts.voidPayment" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                id: String,
                reason: String,
                #[serde(default)]
                entry: Option<Payment>,
                #[serde(default)]
                preview_token: Option<String>,
            }
            let p: P = params(input.clone())?;
            let mut signed = input;
            signed.as_object_mut().unwrap().remove("previewToken");
            if !preview
                && p.preview_token.as_deref() != Some(token(tx, &json!([method, signed]))?.as_str())
            {
                return Err(FinanceError::new(
                    "stale_snapshot",
                    "Preview this debt correction again.",
                ));
            }
            let old = reverse(tx, &p.id, &p.reason)?;
            if method.ends_with("updatePayment") {
                let e = p
                    .entry
                    .ok_or_else(|| invalid("Replacement payment is required."))?;
                if e.debt_id != old.debt_id {
                    return Err(invalid("Debt ID cannot change in a payment correction."));
                }
                payment(tx, &e, Some(&p.id), Some(&p.reason))
            } else {
                if p.entry.is_some() {
                    return Err(invalid("Void does not accept an entry."));
                }
                Ok(json!({"id":p.id}))
            }
        }
        _ => Err(FinanceError::new("unsupported", "Unknown debt mutation.")),
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Filter {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    from_date: Option<String>,
    #[serde(default)]
    offset: u32,
    #[serde(default = "limit")]
    limit: u32,
    #[serde(default)]
    fields: Vec<String>,
    #[serde(default)]
    history: bool,
}
fn page(mut rows: Vec<Value>, f: &Filter) -> Result<Value, FinanceError> {
    if !(1..=100).contains(&f.limit) {
        return Err(invalid("Page size must be 1–100."));
    }
    let total = rows.len();
    rows = rows
        .into_iter()
        .skip(f.offset as usize)
        .take(f.limit as usize)
        .collect();
    if !f.fields.is_empty() {
        for r in &mut rows {
            let mut p = json!({});
            for k in &f.fields {
                p[k] = r
                    .get(k)
                    .ok_or_else(|| invalid("Unknown projected field."))?
                    .clone();
            }
            *r = p;
        }
    }
    let end = u64::from(f.offset) + rows.len() as u64;
    Ok(json!({"items":rows,"total":total,"nextOffset":if end<total as u64{Some(end)}else{None}}))
}
pub fn summary(c: &Connection, at: &str) -> Result<Value, FinanceError> {
    let mut q = c.prepare("SELECT id FROM debts")?;
    let mut active = 0;
    let mut overdue = 0i128;
    let mut monthly = 0i128;
    let mut due = vec![];
    for id in q.query_map([], |r| r.get::<_, String>(0))? {
        let id = id?;
        if outstanding(c, &id, &at)? > 0 {
            active += 1;
        }
        for r in build_schedule(c, &id, at)? {
            let n = nn(r["remaining"].as_str().unwrap())?;
            if r["date"].as_str().unwrap() < at {
                overdue += i128::from(n);
            }
            if r["date"].as_str().unwrap().starts_with(&at[..7]) {
                monthly += i128::from(n);
            }
            if n > 0 {
                let mut r = r;
                r["debtId"] = json!(id);
                due.push(r);
            }
        }
    }
    due.sort_by(|a, b| a["date"].as_str().cmp(&b["date"].as_str()));
    Ok(
        json!({"totalDebt":total(c,at)?.to_string(),"activeDebts":active,"overdue":money(overdue)?,"monthRemaining":money(monthly)?,"nextDue":due.first(),"asOf":at}),
    )
}
pub fn query(c: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    if method == "finance.debts.preview" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            method: String,
            params: Value,
        }
        let p: P = params(input)?;
        if !matches!(
            p.method.as_str(),
            "finance.debts.updatePayment"
                | "finance.debts.voidPayment"
                | "finance.debts.correctOpening"
        ) {
            return Err(invalid("Choose a debt payment correction."));
        }
        c.execute_batch("SAVEPOINT debt_preview")?;
        let result = (|| {
            let before: i64 =
                c.query_row("SELECT COALESCE(max(sequence),0) FROM events", [], |r| {
                    r.get(0)
                })?;
            write(c, &p.method, p.params.clone(), true)?;
            validate(c)?;
            ledger::validate_changed_balances(c, before)?;
            super::budget::validate(c)?;
            super::portfolio::validate_all(c, "0001-01-01")?;
            summary(c, &cashflow::today())
        })();
        c.execute_batch("ROLLBACK TO debt_preview; RELEASE debt_preview")?;
        return Ok(json!({"after":result?,"previewToken":token(c,&json!([p.method,p.params]))?}));
    }
    let f: Filter = params(input.clone())?;
    let at = f.as_of.clone().unwrap_or_else(cashflow::today);
    actual(&at)?;
    if let Some(d) = &f.from_date {
        cashflow::date(d)?;
    }
    let mut result = match method {
        "finance.debts.schedule" => {
            let id =
                f.id.as_deref()
                    .ok_or_else(|| invalid("Debt ID is required."))?;
            let rows = build_schedule(c, id, &at)?
                .into_iter()
                .filter(|r| {
                    f.from_date
                        .as_ref()
                        .is_none_or(|d| r["date"].as_str().unwrap() >= d.as_str())
                })
                .collect();
            let mut v = page(rows, &f)?;
            v["terms"] = json!(term_history(c, id)?);
            v["outstanding"] = json!(outstanding(c, id, &at)?.to_string());
            v
        }
        "finance.debts.payments" => {
            let id =
                f.id.as_deref()
                    .ok_or_else(|| invalid("Debt ID is required."))?;
            load(c, id)?;
            let mut rows = payments(c, id, &at, f.history)?;
            rows.reverse();
            page(rows, &f)?
        }
        "finance.debts.list" | "finance.debts.workspace" => {
            let mut q = c.prepare("SELECT id FROM debts ORDER BY id")?;
            let mut rows = vec![];
            for id in q.query_map([], |r| r.get::<_, String>(0))? {
                let id = id?;
                let (d, start, opening) = load(c, &id)?;
                if start > at {
                    continue;
                }
                if f.id.as_ref().is_some_and(|v| v != &id) {
                    continue;
                }
                let mut v = serde_json::to_value(d).unwrap();
                v["id"] = json!(id);
                v["date"] = json!(start);
                v["principal"] = opening["principal"].clone();
                v["mode"] = opening["mode"].clone();
                v["historyIncomplete"] = opening["historyIncomplete"].clone();
                v["outstanding"] = json!(outstanding(c, &id, &at)?.to_string());
                v["terms"] = json!(term_history(c, &id)?);
                rows.push(v);
            }
            let mut v = page(rows, &f)?;
            v["summary"] = summary(c, &at)?;
            if method.ends_with("workspace") {
                v["accounts"] = cashflow::query(
                    c,
                    "finance.accounts.list",
                    json!({"includeArchived":true,"asOf":at,"limit":100}),
                )?;
                v["categories"] = cashflow::query(
                    c,
                    "finance.categories.list",
                    json!({"includeArchived":true,"limit":100}),
                )?;
                v["assets"] = super::portfolio::query(
                    c,
                    "finance.assets.list",
                    json!({"includeArchived":true,"limit":100}),
                )?;
            }
            v
        }
        _ => return Err(FinanceError::new("unsupported", "Unknown debt query.")),
    };
    let m = storage::metadata(c)?;
    result["asOf"] = json!(at);
    result["snapshotKey"] = json!({"databaseEpoch":m.database_epoch,"financeRevision":m.finance_revision,"marketRevision":m.market_revision,"formulaVersion":5,"valuationAsOf":at,"businessCutoff":at,"timezone":"Asia/Bangkok","scopeHash":token(c,&input)?});
    Ok(result)
}
