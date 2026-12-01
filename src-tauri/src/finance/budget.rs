use super::{
    cashflow::{self, date, money_string},
    ledger,
    money::{parse_decimal, parse_money},
    params, storage, FinanceError,
};
use chrono::{Datelike, NaiveDate};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use rust_decimal::{prelude::ToPrimitive, Decimal};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{Hash, Hasher},
};

fn invalid(s: &str) -> FinanceError {
    FinanceError::invalid(s)
}
fn month(s: &str) -> Result<(), FinanceError> {
    if s.len() != 7 {
        return Err(invalid("Use a YYYY-MM month."));
    }
    date(&format!("{s}-01"))?;
    Ok(())
}
fn end_month(s: &str) -> Result<String, FinanceError> {
    month(s)?;
    let d = date(&format!("{s}-01"))?;
    let next = if d.month() == 12 {
        NaiveDate::from_ymd_opt(d.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1)
    }
    .ok_or_else(|| invalid("Invalid month."))?;
    Ok(next.pred_opt().unwrap().to_string())
}
fn name(s: &str) -> Result<String, FinanceError> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 200 || s.chars().any(|c| c.is_control()) {
        return Err(invalid("Use 1–200 characters without control characters."));
    }
    Ok(s.into())
}
fn nonnegative(s: &str) -> Result<i64, FinanceError> {
    let n = parse_money(s)?;
    if n < 0 {
        return Err(invalid("Amount cannot be negative."));
    }
    Ok(n)
}
fn category(c: &Connection, id: &str, active: bool) -> Result<(), FinanceError> {
    let a: Option<bool> = c
        .query_row("SELECT archived FROM categories WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .optional()?;
    match a {
        None => Err(FinanceError::new("not_found", "Category not found.")),
        Some(true) if active => Err(invalid("Choose an active category.")),
        _ => Ok(()),
    }
}
fn token(c: &Connection, value: &Value) -> Result<String, FinanceError> {
    let m = storage::metadata(c)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    json!([m.database_epoch, m.finance_revision, value])
        .to_string()
        .hash(&mut h);
    Ok(format!("{:016x}", h.finish()))
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scope {
    account_id: String,
    date: String,
    on_budget: bool,
    #[serde(default)]
    category_id: Option<String>,
    reason: String,
}
fn scopes(c: &Connection) -> Result<Vec<Scope>, FinanceError> {
    let mut q=c.prepare("SELECT account_id,business_date,on_budget,category_id,reason FROM budget_scope_events ORDER BY business_date,sequence")?;
    let rows = q
        .query_map([], |r| {
            Ok(Scope {
                account_id: r.get(0)?,
                date: r.get(1)?,
                on_budget: r.get(2)?,
                category_id: r.get(3)?,
                reason: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}
fn flag(
    initial: &BTreeMap<String, bool>,
    scopes: &[Scope],
    id: &str,
    d: &str,
    closing: bool,
) -> Result<bool, FinanceError> {
    let mut value = *initial
        .get(id)
        .ok_or_else(|| FinanceError::new("not_found", "Account not found."))?;
    for s in scopes {
        if s.account_id == id && (s.date.as_str() < d || (closing && s.date == d)) {
            value = s.on_budget;
        }
    }
    Ok(value)
}
fn account_flags(c: &Connection) -> Result<BTreeMap<String, bool>, FinanceError> {
    let mut q = c.prepare("SELECT id,on_budget FROM accounts")?;
    let rows = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}
pub(super) fn on_budget_at(
    c: &Connection,
    id: &str,
    d: &str,
    closing: bool,
) -> Result<bool, FinanceError> {
    flag(&account_flags(c)?, &scopes(c)?, id, d, closing)
}
#[derive(Default)]
struct Category {
    v: Value,
    assigned: BTreeMap<String, i128>,
    activity: BTreeMap<String, i128>,
    policies: BTreeMap<String, String>,
    targets: BTreeMap<String, Value>,
}
struct Data {
    cats: BTreeMap<String, Category>,
    groups: Vec<Value>,
    cash: i128,
    cash_changes: BTreeMap<String, i128>,
    details: Vec<Value>,
}
fn collect(c: &Connection, cutoff: &str, extra: Option<Scope>) -> Result<Data, FinanceError> {
    let initial = account_flags(c)?;
    let mut scope = scopes(c)?;
    if let Some(s) = extra {
        scope.push(s);
        scope.sort_by(|a, b| a.date.cmp(&b.date));
    }
    let mut data = Data {
        cats: BTreeMap::new(),
        groups: vec![],
        cash: 0,
        cash_changes: BTreeMap::new(),
        details: vec![],
    };
    let mut g =
        c.prepare("SELECT id,name,sort_order,hidden FROM budget_groups ORDER BY sort_order,id")?;
    for r in g.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"position":r.get::<_,i64>(2)?,"hidden":r.get::<_,bool>(3)?})))?{data.groups.push(r?);}
    let mut q=c.prepare("SELECT c.id,c.name,c.archived,c.system,COALESCE(b.group_id,'budget-essentials'),COALESCE(b.sort_order,0) FROM categories c LEFT JOIN budget_category_settings b ON b.category_id=c.id")?;
    for r in q.query_map([],|r|Ok((r.get::<_,String>(0)?,json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"hidden":r.get::<_,bool>(2)?,"system":r.get::<_,bool>(3)?,"groupId":r.get::<_,String>(4)?,"position":r.get::<_,i64>(5)?}))))?{let(id,v)=r?;data.cats.insert(id,Category{v,..Default::default()});}
    let mut q =
        c.prepare("SELECT month,category_id,delta FROM budget_assignments ORDER BY sequence")?;
    for r in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })? {
        let (m, id, n) = r?;
        *data
            .cats
            .get_mut(&id)
            .ok_or_else(|| invalid("Budget category is missing."))?
            .assigned
            .entry(m)
            .or_default() += i128::from(n);
    }
    let mut q = c.prepare(
        "SELECT category_id,effective_month,policy FROM budget_rollovers ORDER BY sequence",
    )?;
    for r in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, m, p) = r?;
        data.cats.get_mut(&id).unwrap().policies.insert(m, p);
    }
    let mut q=c.prepare("SELECT category_id,effective_month,type,amount,due_date FROM budget_targets ORDER BY sequence")?;
    for r in q.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,json!({"type":r.get::<_,String>(2)?,"amount":r.get::<_,i64>(3)?.to_string(),"dueDate":r.get::<_,Option<String>>(4)?}))))?{let(id,m,p)=r?;data.cats.get_mut(&id).unwrap().targets.insert(m,p);}
    for (id, _) in &initial {
        if flag(&initial, &scope, id, cutoff, true)? {
            data.cash += i128::from(ledger::balance(c, id, cutoff)?);
        }
    }
    let mut q=c.prepare("SELECT e.id,e.business_date,e.account_id,p.ledger_account,p.category_id,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE e.business_date<=?1 AND p.category_id IS NOT NULL ORDER BY e.sequence,p.id")?;
    for r in q.query_map([cutoff], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
        ))
    })? {
        let (id, d, account, key, cat, n) = r?;
        if !flag(&initial, &scope, &account, &d, false)? {
            continue;
        }
        if key.starts_with("expense:")
            || key.starts_with("budget:")
            || key.starts_with("asset:")
            || key.starts_with("liability:")
        {
            let activity = -i128::from(n);
            *data
                .cats
                .get_mut(&cat)
                .unwrap()
                .activity
                .entry(d[..7].into())
                .or_default() += activity;
            data.details.push(json!({"id":id,"date":d,"categoryId":cat,"amount":money_string(activity)?,"kind":if key.starts_with("expense:"){"cash_activity"}else{"funding"}}));
        }
    }
    let mut q=c.prepare("SELECT id,business_date,account_id,to_account_id,amount,payload FROM events WHERE business_date<=?1 AND to_account_id IS NOT NULL ORDER BY sequence")?;
    for r in q.query_map([cutoff], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, String>(5)?,
        ))
    })? {
        let (id, d, from, to, n, p) = r?;
        let p: Value = serde_json::from_str(&p)
            .map_err(|_| FinanceError::new("data_corrupt", "Transfer metadata is invalid."))?;
        if p["kind"] == "transfer"
            && flag(&initial, &scope, &from, &d, false)?
            && !flag(&initial, &scope, &to, &d, false)?
        {
            let cat = p["categoryId"].as_str().unwrap_or("category-unknown");
            *data
                .cats
                .get_mut(cat)
                .ok_or_else(|| invalid("Budget category is missing."))?
                .activity
                .entry(d[..7].into())
                .or_default() -= i128::from(n);
            data.details.push(json!({"id":id,"date":d,"categoryId":cat,"amount":money_string(-i128::from(n))?,"kind":"outbound_transfer"}));
        }
    }
    for s in &scope {
        if s.date.as_str() > cutoff {
            continue;
        }
        let amount = i128::from(ledger::balance(c, &s.account_id, &s.date)?);
        *data.cash_changes.entry(s.date.clone()).or_default() +=
            if s.on_budget { amount } else { -amount };
        if !s.on_budget {
            let cat = s.category_id.as_deref().unwrap_or("category-unknown");
            *data
                .cats
                .get_mut(cat)
                .unwrap()
                .activity
                .entry(s.date[..7].into())
                .or_default() -= amount;
            data.details.push(json!({"id":s.account_id,"date":s.date,"categoryId":cat,"amount":money_string(-amount)?,"kind":"scope_transfer"}));
        }
    }
    let mut q=c.prepare("SELECT e.business_date,p.cash_account_id,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE p.cash_account_id IS NOT NULL AND e.business_date<=?1")?;
    for row in q.query_map([cutoff], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })? {
        let (d, id, n) = row?;
        if flag(&initial, &scope, &id, &d, false)? {
            *data.cash_changes.entry(d.clone()).or_default() += i128::from(n);
        }
    }
    Ok(data)
}
type Balances = (i128, i128, i128, i128, String);
fn walk(cat: &Category, m: &str) -> Result<Vec<(String, Balances)>, FinanceError> {
    let mut months: BTreeSet<String> = cat
        .assigned
        .keys()
        .chain(cat.activity.keys())
        .chain(cat.policies.keys())
        .filter(|k| k.as_str() <= m)
        .cloned()
        .collect();
    // The first empty month can reset a balance before a later policy version takes effect.
    for key in months.clone() {
        let d = date(&format!("{key}-01"))?;
        if let Some(next) = d
            .checked_add_months(chrono::Months::new(1))
            .filter(|d| d.year() <= 9999)
        {
            let next = next.format("%Y-%m").to_string();
            if next.as_str() <= m {
                months.insert(next);
            }
        }
    }
    months.insert(m.into());
    let mut carry = 0i128;
    let mut result = vec![];
    for key in months {
        let policy = cat
            .policies
            .range(..=key.clone())
            .next_back()
            .map(|(_, s)| s.as_str())
            .unwrap_or("all");
        let rollover = match policy {
            "positive" => carry.max(0),
            "none" => 0,
            _ => carry,
        };
        let assigned = *cat.assigned.get(&key).unwrap_or(&0);
        let activity = *cat.activity.get(&key).unwrap_or(&0);
        carry = rollover + assigned + activity;
        result.push((key, (rollover, assigned, activity, carry, policy.into())));
    }
    Ok(result)
}
fn category_values(
    cat: &Category,
    m: &str,
) -> Result<(i128, i128, i128, i128, String), FinanceError> {
    Ok(walk(cat, m)?.pop().unwrap().1)
}
fn future_reserved(data: &Data, month: &str) -> i128 {
    let mut months: BTreeMap<&str, i128> = BTreeMap::new();
    for cat in data.cats.values() {
        for (m, n) in &cat.assigned {
            if m.as_str() > month {
                *months.entry(m.as_str()).or_default() += n;
            }
        }
    }
    months.values().map(|n| (*n).max(0)).sum()
}
pub(super) fn validate(c: &Connection) -> Result<(), FinanceError> {
    let data = collect(c, &cashflow::today(), None)?;
    let mut dates: BTreeSet<String> = data.cash_changes.keys().cloned().collect();
    let mut activity: BTreeMap<String, BTreeMap<String, i128>> = BTreeMap::new();
    let mut period_changes: BTreeMap<String, (i128, i128)> = BTreeMap::new();
    for d in &data.details {
        let day = d["date"].as_str().unwrap().to_owned();
        let id = d["categoryId"].as_str().unwrap().to_owned();
        let n = i128::from(parse_money(d["amount"].as_str().unwrap())?);
        *activity
            .entry(day.clone())
            .or_default()
            .entry(id)
            .or_default() += n;
        let period = period_changes.entry(day.clone()).or_default();
        match d["kind"].as_str().unwrap_or("") {
            "cash_activity" => period.0 -= n,
            "funding" | "outbound_transfer" => period.1 -= n,
            _ => {}
        }
        dates.insert(day);
    }
    let all_assigned = future_reserved(&data, "");
    for cat in data.cats.values() {
        for (m, _) in walk(cat, "9999-12")? {
            dates.insert(format!("{m}-01"));
        }
        for m in cat.targets.keys() {
            dates.insert(format!("{m}-01"));
        }
    }
    money_string(all_assigned)?;
    let mut month_now = String::new();
    let mut values: BTreeMap<String, (i128, i128, i128, i128)> = BTreeMap::new();
    let (
        mut cash,
        mut available,
        mut future,
        mut assigned_total,
        mut activity_total,
        mut expense,
        mut funding,
    ) = (0i128, 0i128, all_assigned, 0i128, 0i128, 0i128, 0i128);
    for day in dates {
        let m = &day[..7];
        if month_now != m {
            month_now = m.into();
            available = 0;
            future = future_reserved(&data, m);
            assigned_total = 0;
            activity_total = 0;
            expense = 0;
            funding = 0;
            values.clear();
            for (id, cat) in &data.cats {
                let (r, a, _, _, _) = category_values(cat, m)?;
                let v = r + a;
                for n in [r, a, v] {
                    money_string(n)?;
                }
                target(cat, m, a, v)?;
                values.insert(id.clone(), (r, a, 0, v));
                available += v;
                assigned_total += a;
            }
        }
        cash += data.cash_changes.get(&day).copied().unwrap_or_default();
        if let Some(changes) = activity.get(&day) {
            for (id, n) in changes {
                let v = values.get_mut(id).unwrap();
                v.2 += n;
                v.3 += n;
                available += n;
                activity_total += n;
                money_string(v.2)?;
                money_string(v.3)?;
                target(&data.cats[id], m, v.1, v.3)?;
            }
        }
        let (e, f) = period_changes.get(&day).copied().unwrap_or_default();
        expense += e;
        funding += f;
        for n in [
            cash,
            available,
            future,
            cash - available - future,
            assigned_total,
            activity_total,
            expense,
            funding,
        ] {
            money_string(n)?;
        }
    }
    Ok(())
}
fn target(cat: &Category, m: &str, assigned: i128, available: i128) -> Result<Value, FinanceError> {
    let Some((effective, t)) = cat.targets.range(..=m.to_string()).next_back() else {
        return Ok(Value::Null);
    };
    if t["type"] == "none" {
        return Ok(Value::Null);
    }
    let amount = i128::from(parse_money(t["amount"].as_str().unwrap())?);
    let mut v = t.clone();
    v["effectiveMonth"] = json!(effective);
    let remaining = if t["type"] == "monthly" {
        (amount - assigned).max(0)
    } else {
        (amount - available.max(0)).max(0)
    };
    let due = t["dueDate"].as_str();
    let periods = if let Some(d) = due {
        let a = date(&format!("{m}-01"))?;
        let b = date(d)?;
        ((b.year() - a.year()) * 12 + b.month() as i32 - a.month() as i32 + 1).max(1) as i128
    } else {
        1
    };
    v["underfunded"] = json!(money_string(remaining)?);
    v["neededThisMonth"] = json!(money_string((remaining + periods - 1) / periods)?);
    v["status"] = json!(if remaining == 0 {
        "met"
    } else if due.is_some_and(|d| &d[..7] < m) {
        "overdue"
    } else {
        "underfunded"
    });
    Ok(v)
}
pub(super) fn get(c: &Connection, m: &str, as_of: &str) -> Result<Value, FinanceError> {
    get_with(c, m, as_of, None)
}
fn get_with(
    c: &Connection,
    m: &str,
    as_of: &str,
    extra: Option<Scope>,
) -> Result<Value, FinanceError> {
    month(m)?;
    date(as_of)?;
    let cutoff = end_month(m)?.min(as_of.to_owned()).min(cashflow::today());
    let current = &cutoff[..7];
    let data = collect(c, &cutoff, extra)?;
    let mut cats = vec![];
    let (mut current_available, mut assigned_total, mut activity_total, mut available_total) =
        (0, 0, 0, 0);
    for cat in data.cats.values() {
        current_available += category_values(cat, current)?.3;

        let (r, a, n, v, p) = category_values(cat, m)?;
        assigned_total += a;
        activity_total += n;
        available_total += v;
        let mut row = cat.v.clone();
        row["rollover"] = json!(money_string(r)?);
        row["assigned"] = json!(money_string(a)?);
        row["activity"] = json!(money_string(n)?);
        row["available"] = json!(money_string(v)?);
        row["rolloverPolicy"] = json!(p);
        row["target"] = target(cat, m, a, v)?;
        cats.push(row);
    }
    let group_positions: BTreeMap<String, i64> = data
        .groups
        .iter()
        .map(|g| {
            (
                g["id"].as_str().unwrap().into(),
                g["position"].as_i64().unwrap(),
            )
        })
        .collect();
    cats.sort_by_key(|v| {
        (
            group_positions[v["groupId"].as_str().unwrap()],
            v["position"].as_i64().unwrap(),
            v["id"].as_str().unwrap().to_owned(),
        )
    });
    let period_total = |kinds: &[&str]| -> Result<String, FinanceError> {
        let mut total = 0i128;
        for d in &data.details {
            if d["date"].as_str().is_some_and(|d| d.starts_with(m))
                && kinds.contains(&d["kind"].as_str().unwrap_or(""))
            {
                total -= i128::from(parse_money(d["amount"].as_str().unwrap())?);
            }
        }
        money_string(total)
    };
    let future = future_reserved(&data, current);
    let ready = data.cash - current_available - future;
    let mut warnings = vec![];
    if ready < 0 {
        warnings.push("Overassigned: reduce assignments or review recorded cash.");
    }
    if cats
        .iter()
        .any(|v| v["available"].as_str().is_some_and(|n| n.starts_with('-')))
    {
        warnings.push("Overspent envelopes need covering, including hidden categories. Ready to assign is the budget identity, not a bank balance.");
    }
    let meta = storage::metadata(c)?;
    let key = json!({"databaseEpoch":meta.database_epoch,"financeRevision":meta.finance_revision,"marketRevision":meta.market_revision,"formulaVersion":3,"valuationAsOf":cutoff,"businessCutoff":cutoff,"timezone":"Asia/Ho_Chi_Minh","scopeHash":token(c,&json!(["budget",m,cutoff]))?});
    Ok(
        json!({"month":m,"asOf":cutoff,"groups":data.groups,"categories":cats,"summary":{"onBudgetCash":money_string(data.cash)?,"currentAvailable":money_string(current_available)?,"futureReserved":money_string(future)?,"readyToAssign":money_string(ready)?,"assigned":money_string(assigned_total)?,"activity":money_string(activity_total)?,"available":money_string(available_total)?,"expense":period_total(&["cash_activity"])?,"fundingOutflow":period_total(&["funding","outbound_transfer"])?},"warnings":warnings,"snapshotKey":key}),
    )
}
fn assigned(c: &Connection, m: &str, id: &str) -> Result<i128, FinanceError> {
    let mut q =
        c.prepare("SELECT delta FROM budget_assignments WHERE month=?1 AND category_id=?2")?;
    let mut n = 0;
    for r in q.query_map(sql![m, id], |r| r.get::<_, i64>(0))? {
        n += i128::from(r?);
    }
    Ok(n)
}
fn delta(
    tx: &Transaction<'_>,
    m: &str,
    id: &str,
    n: i128,
    kind: &str,
    op: &str,
) -> Result<(), FinanceError> {
    let n = parse_money(&money_string(n)?)?;
    tx.execute("INSERT INTO budget_assignments(operation_id,month,category_id,delta,kind) VALUES(?1,?2,?3,?4,?5)",sql![op,m,id,n,kind])?;
    Ok(())
}
fn transfer(
    tx: &Transaction<'_>,
    m: &str,
    from: &str,
    to: &str,
    n: i64,
) -> Result<(), FinanceError> {
    month(m)?;
    category(tx, from, false)?;
    category(tx, to, true)?;
    if from == to || n <= 0 {
        return Err(invalid("Choose distinct categories and a positive amount."));
    }
    let view = get(tx, m, &cashflow::today())?;
    let available = view["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == from)
        .unwrap()["available"]
        .as_str()
        .unwrap();
    if i128::from(parse_money(available)?) < i128::from(n)
        || (m > &cashflow::today()[..7] && assigned(tx, m, from)? < i128::from(n))
    {
        return Err(invalid(
            "The source category has insufficient available funds for this transfer.",
        ));
    }
    let op = storage::new_epoch()?;
    delta(tx, m, from, -i128::from(n), "transfer", &op)?;
    delta(tx, m, to, i128::from(n), "transfer", &op)
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Weight {
    category_id: String,
    percent: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    month: String,
    amount: String,
    weights: Vec<Weight>,
}
fn allocation(c: &Connection, p: &Plan) -> Result<Value, FinanceError> {
    month(&p.month)?;
    let n = nonnegative(&p.amount)?;
    if p.weights.is_empty() {
        return Err(invalid("Choose categories and percentages."));
    }
    let mut seen = BTreeSet::new();
    let mut total = Decimal::ZERO;
    let mut items = vec![];
    let mut used = 0i128;
    for (i, w) in p.weights.iter().enumerate() {
        category(c, &w.category_id, true)?;
        if !seen.insert(&w.category_id) {
            return Err(invalid("Each category can appear once."));
        }
        let pct = parse_decimal(&w.percent)?;
        if pct < Decimal::ZERO || pct > Decimal::from(100) {
            return Err(invalid("Percentages must be 0–100."));
        }
        total = total
            .checked_add(pct)
            .ok_or_else(|| invalid("Percentage overflow."))?;
        let exact = Decimal::from(n)
            .checked_mul(pct)
            .and_then(|v| v.checked_div(Decimal::from(100)))
            .ok_or_else(|| invalid("Allocation overflow."))?;
        let floor = exact
            .floor()
            .to_i64()
            .ok_or_else(|| invalid("Allocation overflow."))?;
        used += i128::from(floor);
        items.push((i, floor, exact.fract()));
    }
    if total == Decimal::from(100) {
        let mut order = items.clone();
        order.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        for i in 0..usize::try_from(i128::from(n) - used)
            .map_err(|_| invalid("Invalid rounding remainder."))?
        {
            items[order[i].0].1 += 1;
        }
        used = i128::from(n);
    }
    let view = get(c, &p.month, &cashflow::today())?;
    let ready = parse_money(view["summary"]["readyToAssign"].as_str().unwrap())?;
    let can = total == Decimal::from(100) && n <= ready && n > 0;
    let mut output = vec![];
    for (i, n, _) in items {
        let target = view["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == p.weights[i].category_id)
            .unwrap()["target"]
            .clone();
        output.push(
            json!({"categoryId":p.weights[i].category_id,"amount":n.to_string(),"target":target}),
        );
    }
    Ok(
        json!({"items":output,"totalPercent":total.normalize().to_string(),"remainder":money_string(i128::from(n)-used)?,"readyToAssign":ready.to_string(),"canApply":can,"reason":if total!=Decimal::from(100){"Percentages must total 100 before applying."}else if !can{"Choose a positive amount within Ready to assign."}else{"Preview only. Apply adds these amounts to this month’s assignments."},"previewToken":token(c,&serde_json::to_value(p).unwrap())?}),
    )
}
fn scope_preview(c: &Connection, p: &Scope) -> Result<Value, FinanceError> {
    date(&p.date)?;
    name(&p.reason)?;
    if p.date > cashflow::today() {
        return Err(invalid("Scope changes cannot be in the future."));
    }
    let old = on_budget_at(c, &p.account_id, &p.date, true)?;
    if old == p.on_budget {
        return Err(invalid("Choose a different budget scope."));
    }
    let latest: Option<String> = c.query_row(
        "SELECT max(business_date) FROM budget_scope_events WHERE account_id=?1",
        [&p.account_id],
        |r| r.get(0),
    )?;
    if latest.is_some_and(|d| d >= p.date) {
        return Err(invalid(
            "A scope change must follow the previous scope change date.",
        ));
    }
    if !p.on_budget {
        category(
            c,
            p.category_id
                .as_deref()
                .ok_or_else(|| invalid("Choose the category funding this scope transfer."))?,
            true,
        )?;
    }
    let before = get(c, &p.date[..7], &p.date)?;
    let after = get_with(c, &p.date[..7], &p.date, Some(p.clone()))?;
    let today = cashflow::today();
    let current_before = get(c, &today[..7], &today)?;
    let current_after = get_with(c, &today[..7], &today, Some(p.clone()))?;
    Ok(
        json!({"before":before["summary"],"after":after["summary"],"currentBefore":current_before["summary"],"currentAfter":current_after["summary"],"currentAsOf":today,"balance":ledger::balance(c,&p.account_id,&p.date)?.to_string(),"effective":"End of business date. Earlier cash entries keep their scope; boundary balance is recalculated for corrections.","previewToken":token(c,&serde_json::to_value(p).unwrap())?}),
    )
}
pub(super) fn query(c: &Connection, method: &str, input: Value) -> Result<Value, FinanceError> {
    match method {
        "finance.budget.get" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                month: String,
                #[serde(default)]
                as_of: Option<String>,
            }
            let p: P = params(input)?;
            get(c, &p.month, &p.as_of.unwrap_or_else(cashflow::today))
        }
        "finance.budget.previewAllocation" => allocation(c, &params(input)?),
        "finance.budget.previewScopeTransfer" => scope_preview(c, &params(input)?),
        "finance.budget.categoryHistory" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                category_id: String,
                #[serde(default)]
                offset: usize,
                #[serde(default = "page_limit")]
                limit: usize,
            }
            let p: P = params(input)?;
            category(c, &p.category_id, false)?;
            if p.limit == 0 || p.limit > 100 {
                return Err(invalid("Page size must be 1–100."));
            }
            let mut items = collect(c, &cashflow::today(), None)?
                .details
                .into_iter()
                .filter(|v| v["categoryId"] == p.category_id)
                .collect::<Vec<_>>();
            let mut q=c.prepare("SELECT sequence,month,delta,kind,created_at,operation_id FROM budget_assignments WHERE category_id=?1 ORDER BY sequence")?;
            for r in q.query_map([&p.category_id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"date":r.get::<_,String>(1)?,"amount":r.get::<_,i64>(2)?.to_string(),"kind":r.get::<_,String>(3)?,"createdAt":r.get::<_,String>(4)?,"operationId":r.get::<_,String>(5)?})))?{items.push(r?);}
            let mut versions=c.prepare("SELECT sequence,effective_month,amount,'target:'||type,created_at FROM budget_targets WHERE category_id=?1 UNION ALL SELECT sequence,effective_month,NULL,'rollover:'||policy,created_at FROM budget_rollovers WHERE category_id=?1")?;
            for r in versions.query_map([&p.category_id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"date":r.get::<_,String>(1)?,"amount":r.get::<_,Option<i64>>(2)?.map(|n|n.to_string()),"kind":r.get::<_,String>(3)?,"createdAt":r.get::<_,String>(4)?})))?{items.push(r?);}
            items.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
            let total = items.len();
            let next = p.offset.saturating_add(p.limit);
            Ok(
                json!({"items":items.into_iter().skip(p.offset).take(p.limit).collect::<Vec<_>>(),"total":total,"nextOffset":if next<total{Some(next)}else{None}}),
            )
        }
        _ => Err(FinanceError::new("unsupported", "Unknown budget query.")),
    }
}
fn page_limit() -> usize {
    20
}
pub(super) fn mutate(
    tx: &Transaction<'_>,
    method: &str,
    input: Value,
) -> Result<Value, FinanceError> {
    let result = match method {
        "finance.budget.assign" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                month: String,
                category_id: String,
                amount: String,
            }
            let p: P = params(input)?;
            month(&p.month)?;
            category(tx, &p.category_id, true)?;
            let n = parse_money(&p.amount)?;
            if p.month.as_str() > &cashflow::today()[..7] && n < 0 {
                return Err(invalid("Future assignments cannot be negative."));
            }
            let op = storage::new_epoch()?;
            delta(
                tx,
                &p.month,
                &p.category_id,
                i128::from(n) - assigned(tx, &p.month, &p.category_id)?,
                "assign",
                &op,
            )?;
            json!({"categoryId":p.category_id,"month":p.month,"assigned":p.amount})
        }
        "finance.budget.transfer" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                month: String,
                from_id: String,
                to_id: String,
                amount: String,
            }
            let p: P = params(input)?;
            transfer(tx, &p.month, &p.from_id, &p.to_id, nonnegative(&p.amount)?)?;
            json!({"month":p.month})
        }
        "finance.budget.applyAllocation" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                plan: Plan,
                preview_token: String,
            }
            let p: P = params(input)?;
            let preview = allocation(tx, &p.plan)?;
            if preview["previewToken"] != p.preview_token || preview["canApply"] != true {
                return Err(FinanceError::new(
                    "stale_snapshot",
                    "Review a valid allocation preview before applying.",
                ));
            }
            let op = storage::new_epoch()?;
            for row in preview["items"].as_array().unwrap() {
                delta(
                    tx,
                    &p.plan.month,
                    row["categoryId"].as_str().unwrap(),
                    i128::from(parse_money(row["amount"].as_str().unwrap())?),
                    "percentage",
                    &op,
                )?;
            }
            json!({"month":p.plan.month,"allocation":preview})
        }
        "finance.budget.setTarget" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                category_id: String,
                effective_month: String,
                r#type: String,
                amount: String,
                #[serde(default)]
                due_date: Option<String>,
            }
            let p: P = params(input)?;
            month(&p.effective_month)?;
            category(tx, &p.category_id, true)?;
            let n = nonnegative(&p.amount)?;
            if !["monthly", "by_date", "none"].contains(&p.r#type.as_str()) {
                return Err(invalid("Choose monthly, by_date or none."));
            }
            if p.r#type == "by_date" {
                let d = p
                    .due_date
                    .as_ref()
                    .ok_or_else(|| invalid("Choose a target due date."))?;
                date(d)?;
                if &d[..7] < p.effective_month.as_str() {
                    return Err(invalid("Target due date must follow its effective month."));
                }
            } else if p.due_date.is_some() {
                return Err(invalid("Only by-date targets have a due date."));
            }
            tx.execute("INSERT INTO budget_targets(category_id,effective_month,type,amount,due_date) VALUES(?1,?2,?3,?4,?5)",sql![p.category_id,p.effective_month,p.r#type,n,p.due_date])?;
            json!({"version":tx.last_insert_rowid()})
        }
        "finance.budget.setRollover" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                category_id: String,
                effective_month: String,
                policy: String,
            }
            let p: P = params(input)?;
            category(tx, &p.category_id, false)?;
            month(&p.effective_month)?;
            if !["all", "positive", "none"].contains(&p.policy.as_str()) {
                return Err(invalid("Choose all, positive or none rollover."));
            }
            tx.execute(
                "INSERT INTO budget_rollovers(category_id,effective_month,policy) VALUES(?1,?2,?3)",
                sql![p.category_id, p.effective_month, p.policy],
            )?;
            json!({"version":tx.last_insert_rowid()})
        }
        "finance.budget.group.save" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                #[serde(default)]
                id: Option<String>,
                name: String,
                position: i64,
                #[serde(default)]
                hidden: bool,
            }
            let p: P = params(input)?;
            if p.position.unsigned_abs() > 1_000_000 {
                return Err(invalid("Group position is out of range."));
            }
            let id = p.id.unwrap_or(storage::new_epoch()?);
            tx.execute("INSERT INTO budget_groups(id,name,sort_order,hidden) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET name=excluded.name,sort_order=excluded.sort_order,hidden=excluded.hidden",sql![id,name(&p.name)?,p.position,p.hidden])?;
            json!({"id":id})
        }
        "finance.budget.category.create" | "finance.budget.category.update" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                #[serde(default)]
                category_id: Option<String>,
                group_id: String,
                position: i64,
                #[serde(default)]
                name: Option<String>,
                #[serde(default)]
                hidden: Option<bool>,
            }
            let p: P = params(input)?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM budget_groups WHERE id=?1)",
                [&p.group_id],
                |r| r.get(0),
            )?;
            if !exists || p.position.unsigned_abs() > 1_000_000 {
                return Err(invalid("Choose a valid group and position."));
            }
            let id = if method.ends_with("create") {
                if p.category_id.is_some() {
                    return Err(invalid("A new category does not have an ID yet."));
                }
                let id = storage::new_epoch()?;
                tx.execute(
                    "INSERT INTO categories(id,name,archived) VALUES(?1,?2,?3)",
                    sql![
                        id,
                        name(
                            p.name
                                .as_deref()
                                .ok_or_else(|| invalid("Name is required."))?
                        )?,
                        p.hidden.unwrap_or(false)
                    ],
                )?;
                id
            } else {
                let id = p
                    .category_id
                    .ok_or_else(|| invalid("Category ID is required."))?;
                category(tx, &id, false)?;
                if p.hidden == Some(true)
                    && tx.query_row("SELECT system FROM categories WHERE id=?1", [&id], |r| {
                        r.get::<_, bool>(0)
                    })?
                {
                    return Err(invalid("System categories must remain visible."));
                }
                let new_name = p.name.map(|s| name(&s)).transpose()?;
                tx.execute("UPDATE categories SET name=COALESCE(?1,name),archived=COALESCE(?2,archived) WHERE id=?3",sql![new_name,p.hidden,id])?;
                id
            };
            tx.execute("INSERT INTO budget_category_settings VALUES(?1,?2,?3) ON CONFLICT(category_id) DO UPDATE SET group_id=excluded.group_id,sort_order=excluded.sort_order",sql![id,p.group_id,p.position])?;
            json!({"categoryId":id})
        }
        "finance.budget.splitCategory" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                month: String,
                category_id: String,
                name: String,
                amount: String,
                group_id: String,
            }
            let p: P = params(input)?;
            let id = storage::new_epoch()?;
            tx.execute(
                "INSERT INTO categories(id,name) VALUES(?1,?2)",
                sql![id, name(&p.name)?],
            )?;
            tx.execute(
                "INSERT INTO budget_category_settings(category_id,group_id) VALUES(?1,?2)",
                sql![id, p.group_id],
            )?;
            transfer(tx, &p.month, &p.category_id, &id, nonnegative(&p.amount)?)?;
            json!({"categoryId":id})
        }
        "finance.budget.scopeTransfer" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct P {
                change: Scope,
                preview_token: String,
            }
            let p: P = params(input)?;
            let preview = scope_preview(tx, &p.change)?;
            if preview["previewToken"] != p.preview_token {
                return Err(FinanceError::new(
                    "stale_snapshot",
                    "Preview this scope change again.",
                ));
            }
            tx.execute("INSERT INTO budget_scope_events(account_id,business_date,on_budget,category_id,reason) VALUES(?1,?2,?3,?4,?5)",sql![p.change.account_id,p.change.date,p.change.on_budget,p.change.category_id,p.change.reason])?;
            preview
        }
        _ => return Err(FinanceError::new("unsupported", "Unknown budget mutation.")),
    };
    validate(tx)?;
    Ok(result)
}
