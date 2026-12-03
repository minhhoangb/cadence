use super::{
    cashflow,
    money::{parse_decimal, parse_money},
    params, storage, FinanceError,
};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
fn zero() -> String {
    "0".into()
}
fn limit() -> u32 {
    20
}
fn none_answer() -> String {
    "unanswered".into()
}
fn other() -> String {
    "other".into()
}
fn essentials() -> String {
    "essentials".into()
}
fn missing() -> FinanceError {
    FinanceError::new("not_found", "This Real income item no longer exists.")
}
fn arithmetic() -> FinanceError {
    FinanceError::invalid("This calculation exceeds supported decimal precision.")
}
fn add(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_add(b).ok_or_else(arithmetic)
}
fn mul(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_mul(b).ok_or_else(arithmetic)
}
fn div(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_div(b).ok_or_else(arithmetic)
}
fn dec(s: &str, max: i64) -> Result<Decimal, FinanceError> {
    let n = parse_decimal(s)?;
    if n < Decimal::ZERO || n > Decimal::from(max) {
        return Err(FinanceError::invalid(
            "Assumption is outside the supported range.",
        ));
    }
    Ok(n)
}
fn nonnegative(s: &str) -> Result<i64, FinanceError> {
    let n = parse_money(s)?;
    if n < 0 {
        return Err(FinanceError::invalid("Use nonnegative whole VND."));
    }
    Ok(n)
}
fn text(s: &str, required: bool) -> Result<String, FinanceError> {
    let s = s.trim();
    if (required && s.is_empty()) || s.chars().count() > 200 || s.chars().any(char::is_control) {
        return Err(FinanceError::invalid("Use text of at most 200 characters."));
    }
    Ok(s.into())
}
fn month(s: &str) -> Result<(), FinanceError> {
    if s.len() != 7 {
        return Err(FinanceError::invalid("Choose a YYYY-MM month."));
    }
    cashflow::date(&format!("{s}-01"))?;
    Ok(())
}
fn parse_row<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, FinanceError> {
    serde_json::from_str(s)
        .map_err(|_| FinanceError::new("data_corrupt", "A Real income record is invalid."))
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    effective_month: String,
    salary: String,
    hours_per_week: String,
    #[serde(default = "zero")]
    extra_hours_month: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    age: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    birth_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_age: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    free_time_ratio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fixed_hours_daily: Option<String>,
}
fn validate_profile(p: &Profile) -> Result<(), FinanceError> {
    month(&p.effective_month)?;
    nonnegative(&p.salary)?;
    dec(&p.hours_per_week, 168)?;
    dec(&p.extra_hours_month, 10000)?;
    if p.age.is_some() && p.birth_date.is_some() {
        return Err(FinanceError::invalid("Choose either age or birth date."));
    }
    if let Some(s) = &p.age {
        dec(s, 150)?;
    }
    if let Some(s) = &p.birth_date {
        cashflow::date(s)?;
        if s > &cashflow::today() {
            return Err(FinanceError::invalid("Birth date cannot be in the future."));
        }
    }
    for (s, max) in [
        (&p.expected_age, 150),
        (&p.free_time_ratio, 1),
        (&p.fixed_hours_daily, 24),
    ] {
        if let Some(s) = s {
            dec(s, max)?;
        }
    }
    Ok(())
}
fn profile_at(c: &Connection, m: &str) -> Result<Option<(String, Profile)>, FinanceError> {
    let raw:Option<(String,String)>=c.query_row("SELECT id,payload FROM real_income_profiles WHERE effective_month<=?1 ORDER BY effective_month DESC,sequence DESC LIMIT 1",[m],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    raw.map(|(id, s)| Ok((id, parse_row(&s)?))).transpose()
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    month: String,
    #[serde(default)]
    item_key: String,
    name: String,
    #[serde(default = "other")]
    group: String,
    mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    split_line_id: Option<String>,
    #[serde(default = "zero")]
    extra_hours: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Review {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    split_line_id: Option<String>,
    #[serde(default = "essentials")]
    value_group: String,
    #[serde(default = "none_answer")]
    satisfaction: String,
    #[serde(default = "none_answer")]
    alignment: String,
    #[serde(default = "none_answer")]
    after_fi: String,
}
fn line_exists(c: &Connection, id: &str) -> Result<(), FinanceError> {
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM expense_lines WHERE id=?1)",
        [id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(FinanceError::invalid("Choose an existing expense split."));
    }
    Ok(())
}
fn validate_cost(c: &Connection, p: &Cost) -> Result<(), FinanceError> {
    month(&p.month)?;
    text(&p.name, true)?;
    text(&p.item_key, true)?;
    text(&p.group, true)?;
    dec(&p.extra_hours, 10000)?;
    match p.mode.as_str() {
        "manual" if p.split_line_id.is_none() => {
            nonnegative(
                p.amount
                    .as_deref()
                    .ok_or_else(|| FinanceError::invalid("Manual simulation needs an amount."))?,
            )?;
        }
        "linked" if p.amount.is_none() => line_exists(
            c,
            p.split_line_id
                .as_deref()
                .ok_or_else(|| FinanceError::invalid("Choose an expense split."))?,
        )?,
        _ => {
            return Err(FinanceError::invalid(
                "Choose one source: linked expense or manual simulation.",
            ))
        }
    }
    Ok(())
}
fn validate_review(c: &Connection, p: &Review) -> Result<(), FinanceError> {
    if ![
        "essentials",
        "quality_of_life",
        "self_investment",
        "impulse_habit",
    ]
    .contains(&p.value_group.as_str())
        || [&p.satisfaction, &p.alignment, &p.after_fi]
            .iter()
            .any(|s| !["yes", "neutral", "no", "unanswered"].contains(&s.as_str()))
    {
        return Err(FinanceError::invalid(
            "Choose a supported value group and review answers.",
        ));
    }
    match p.mode.as_str(){"simulation" if p.split_line_id.is_none()=>{nonnegative(p.amount.as_deref().ok_or_else(||FinanceError::invalid("Simulation needs an amount."))?)?;text(p.name.as_deref().unwrap_or(""),true)?;cashflow::date(p.date.as_deref().ok_or_else(||FinanceError::invalid("Simulation needs a date."))?)?;},"linked" if p.amount.is_none()&&p.name.is_none()&&p.date.is_none()=>line_exists(c,p.split_line_id.as_deref().ok_or_else(||FinanceError::invalid("Choose an expense split."))?)?,_=>return Err(FinanceError::invalid("Actual amount, name and date come from Cash flow. Use simulation for independent inputs."))}
    Ok(())
}
// Explicit immutable split successors preserve identity through reorder/correction/restore.
pub(super) fn predecessors(
    c: &Connection,
    replacement: Option<&str>,
    splits: &[cashflow::Split],
) -> Result<Vec<Option<String>>, FinanceError> {
    let mut previous = Vec::<String>::new();
    if let Some(id) = replacement {
        let mut q = c.prepare("SELECT id FROM expense_lines WHERE event_id=?1 ORDER BY rowid")?;
        previous = q.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    }
    let mut used = BTreeSet::new();
    let mut result = vec![];
    for s in splits {
        let id = match &s.id {
            Some(id) => {
                if !previous.contains(id) || !used.insert(id.clone()) {
                    return Err(FinanceError::invalid(
                        "Split predecessor must belong to the corrected event and be unique.",
                    ));
                }
                Some(id.clone())
            }
            None if splits.len() == 1 && previous.len() == 1 => Some(previous[0].clone()),
            None => None,
        };
        result.push(id);
    }
    Ok(result)
}
pub(super) fn link_successors(
    tx: &Transaction<'_>,
    old: &[Option<String>],
    new: &[cashflow::Split],
) -> Result<(), FinanceError> {
    for (a, b) in old.iter().zip(new) {
        if let (Some(a), Some(b)) = (a, &b.id) {
            tx.execute(
                "INSERT INTO real_income_line_successors(old_line_id,new_line_id) VALUES(?1,?2)",
                sql![a, b],
            )?;
        }
    }
    Ok(())
}
fn same_line(c: &Connection, a: &str, b: &str) -> Result<bool, FinanceError> {
    Ok(c.query_row("WITH RECURSIVE family(id) AS (SELECT ?1 UNION SELECT l.new_line_id FROM real_income_line_successors l JOIN family f ON l.old_line_id=f.id UNION SELECT l.old_line_id FROM real_income_line_successors l JOIN family f ON l.new_line_id=f.id) SELECT EXISTS(SELECT 1 FROM family WHERE id=?2)",sql![a,b],|r|r.get(0))?)
}
fn source(c: &Connection, id: &str, at: &str) -> Result<Option<Value>, FinanceError> {
    let mut stmt=c.prepare("WITH RECURSIVE links(id) AS (SELECT ?1 UNION SELECT l.new_line_id FROM real_income_line_successors l JOIN links ON links.id=l.old_line_id UNION SELECT l.old_line_id FROM real_income_line_successors l JOIN links ON links.id=l.new_line_id) SELECT l.id,l.amount,e.id,e.business_date,e.payload,c.name FROM expense_lines l JOIN links ON links.id=l.id JOIN events e ON e.id=l.event_id JOIN categories c ON c.id=l.category_id WHERE NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id) AND e.business_date<=?2 ORDER BY e.sequence DESC LIMIT 2")?;
    let mut candidates: Vec<(String, i64, String, String, String, String)> = stmt
        .query_map(sql![id, at], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    if candidates.len() > 1 {
        return Err(FinanceError::new(
            "data_corrupt",
            "Expense split family has multiple active sources.",
        ));
    }
    let raw = candidates.pop();
    raw.map(|(line,amount,event,date,payload,category)|{let v:Value=parse_row(&payload)?;let name=v["payee"].as_str().filter(|s|!s.is_empty()).or_else(||v["note"].as_str().filter(|s|!s.is_empty())).unwrap_or(&category).to_owned();Ok(json!({"splitLineId":line,"eventId":event,"amount":amount.to_string(),"date":date,"name":name,"category":category}))}).transpose()
}
fn read_costs(c: &Connection, m: &str) -> Result<Vec<Cost>, FinanceError> {
    let mut stmt =
        c.prepare("SELECT id,payload FROM real_income_costs WHERE month=?1 ORDER BY item_key,id")?;
    let mut out = vec![];
    for r in stmt.query_map([m], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (id, s) = r?;
        let mut p: Cost = parse_row(&s)?;
        p.id = Some(id);
        out.push(p);
    }
    Ok(out)
}
fn costs(
    c: &Connection,
    m: &str,
    at: &str,
) -> Result<(Vec<Value>, i64, Decimal, bool), FinanceError> {
    let mut rows = vec![];
    let mut amount = 0i128;
    let mut hours = Decimal::ZERO;
    let mut complete = true;
    for p in read_costs(c, m)? {
        let mut v = serde_json::to_value(&p).map_err(|_| arithmetic())?;
        let n = if p.mode == "manual" {
            nonnegative(p.amount.as_deref().unwrap_or("0"))?
        } else {
            let s = source(c, p.split_line_id.as_deref().unwrap_or(""), at)?;
            if let Some(s) = s.filter(|s| s["date"].as_str().is_some_and(|d| d.starts_with(m))) {
                let n = parse_money(s["amount"].as_str().unwrap_or("0"))?;
                v["source"] = s;
                n
            } else {
                v["sourceUnavailable"] = json!(true);
                complete = false;
                0
            }
        };
        v["resolvedAmount"] = json!(n.to_string());
        amount += i128::from(n);
        hours = add(hours, dec(&p.extra_hours, 10000)?)?;
        rows.push(v);
    }
    let amount = i64::try_from(amount)
        .map_err(|_| FinanceError::invalid("Monthly work costs exceed int64 VND."))?;
    Ok((rows, amount, hours, complete))
}
fn wage(c: &Connection, m: &str, at: &str) -> Result<Value, FinanceError> {
    let Some((id, p)) = profile_at(c, m)? else {
        return Ok(json!({"status":"missing_profile","realHourlyWage":null,"netAfterCosts":null}));
    };
    let (_, cost, extra, complete) = costs(c, m, at)?;
    let regular = div(
        mul(dec(&p.hours_per_week, 168)?, Decimal::from(52))?,
        Decimal::from(12),
    )?;
    let hours = add(add(regular, dec(&p.extra_hours_month, 10000)?)?, extra)?;
    let net = Decimal::from(nonnegative(&p.salary)?) - Decimal::from(cost);
    let positive = net > Decimal::ZERO && hours > Decimal::ZERO && complete;
    let real = if positive {
        Some(div(net, hours)?.normalize().to_string())
    } else {
        None
    };
    Ok(
        json!({"status":if !complete{"unavailable_source"}else if positive{"available"}else{"nonpositive_wage"},"profileId":id,"effectiveMonth":p.effective_month,"workHoursMonth":regular.normalize().to_string(),"totalHoursMonth":hours.normalize().to_string(),"workRelatedCashCosts":cost.to_string(),"netAfterCosts":net.normalize().to_string(),"realHourlyWage":real,"costsComplete":complete}),
    )
}
fn energy(p: Option<&Profile>, w: &Value, purchase: &str, at: &str) -> Result<Value, FinanceError> {
    let amount = nonnegative(purchase)?;
    let purchase_hours = if let Some(w) = w["realHourlyWage"].as_str() {
        Some(div(Decimal::from(amount), parse_decimal(w)?)?)
    } else {
        None
    };
    let mut result = json!({"purchase":purchase,"purchaseHours":purchase_hours.map(|n|n.normalize().to_string()),"remainingHours":null,"freeHours":null,"purchaseFreeTimeRatio":null,"assumptions":p});
    if let Some(p) = p {
        let age = if let Some(s) = &p.age {
            Some(dec(s, 150)?)
        } else if let Some(d) = &p.birth_date {
            let days = (cashflow::date(at)? - cashflow::date(d)?).num_days();
            if days < 0 {
                None
            } else {
                Some(div(
                    Decimal::from(days),
                    Decimal::from_str_exact("365.2425").unwrap(),
                )?)
            }
        } else {
            None
        };
        if let (Some(age), Some(expected)) = (age, &p.expected_age) {
            let remaining = mul(
                mul(
                    (dec(expected, 150)? - age).max(Decimal::ZERO),
                    Decimal::from_str_exact("365.2425").unwrap(),
                )?,
                Decimal::from(24),
            )?;
            result["remainingHours"] = json!(remaining.normalize().to_string());
            let ratio = if let Some(s) = &p.free_time_ratio {
                Some(dec(s, 1)?)
            } else if let Some(s) = &p.fixed_hours_daily {
                Some(div(Decimal::from(24) - dec(s, 24)?, Decimal::from(24))?)
            } else {
                None
            };
            if let Some(ratio) = ratio {
                let free = mul(remaining, ratio)?;
                result["freeHours"] = json!(free.normalize().to_string());
                if let Some(h) = purchase_hours.filter(|_| free > Decimal::ZERO) {
                    result["purchaseFreeTimeRatio"] = json!(div(h, free)?.normalize().to_string());
                }
            }
        }
        result["actualAge"] = json!(age.map(|n| n.normalize().to_string()));
    }
    Ok(result)
}
fn page(items: Vec<Value>, offset: u32, limit: u32) -> Value {
    let total = items.len();
    let selected: Vec<Value> = items
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    json!({"items":selected,"total":total,"nextOffset":if u64::from(offset)+u64::from(limit)<total as u64{Some(u64::from(offset)+u64::from(limit))}else{None}})
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Get {
    #[serde(default)]
    month: Option<String>,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default = "zero")]
    purchase: String,
    #[serde(default)]
    offset: u32,
    #[serde(default = "limit")]
    limit: u32,
    #[serde(default)]
    cost_offset: u32,
    #[serde(default = "limit")]
    cost_limit: u32,
    #[serde(default)]
    source_offset: u32,
    #[serde(default = "limit")]
    source_limit: u32,
    #[serde(default)]
    needs_review: bool,
}
pub fn query(c: &Connection, method: &str, input: Value) -> Result<Value, FinanceError> {
    if method != "finance.realIncome.get" {
        return Err(FinanceError::new(
            "unsupported",
            "Unknown Real income query.",
        ));
    }
    let scope = super::exchange::token(c, &input)?;
    let p: Get = params(input)?;
    for l in [p.limit, p.cost_limit, p.source_limit] {
        if !(1..=100).contains(&l) {
            return Err(FinanceError::invalid("Page size must be 1–100."));
        }
    }
    let at = p.as_of.unwrap_or_else(cashflow::today);
    cashflow::date(&at)?;
    let m = p.month.unwrap_or_else(|| at[..7].into());
    month(&m)?;
    let prof = profile_at(c, &m)?;
    let w = wage(c, &m, &at)?;
    let en = energy(prof.as_ref().map(|(_, p)| p), &w, &p.purchase, &at)?;
    let (cost_rows, _, _, _) = costs(c, &m, &at)?;
    let mut reviews = vec![];
    let mut stmt = c.prepare("SELECT id,payload FROM real_income_reviews ORDER BY rowid DESC")?;
    for r in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (id, raw) = r?;
        let review: Review = parse_row(&raw)?;
        let mut v = serde_json::to_value(&review).map_err(|_| arithmetic())?;
        v["id"] = json!(id);
        let source = if review.mode == "linked" {
            source(c, review.split_line_id.as_deref().unwrap_or(""), &at)?
        } else {
            None
        };
        let date = source
            .as_ref()
            .and_then(|s| s["date"].as_str())
            .or(review.date.as_deref());
        let original_date = if date.is_none() {
            c.query_row("SELECT e.business_date FROM expense_lines l JOIN events e ON e.id=l.event_id WHERE l.id=?1",[review.split_line_id.as_deref().unwrap_or("")],|r|r.get::<_,String>(0)).optional()?
        } else {
            None
        };
        let date = date.or(original_date.as_deref()).unwrap_or("");
        if !date.starts_with(&m) {
            continue;
        }
        let needs = [&review.satisfaction, &review.alignment, &review.after_fi]
            .iter()
            .any(|a| a.as_str() == "no" || a.as_str() == "unanswered");
        if p.needs_review && !needs {
            continue;
        }
        v["needsReview"] = json!(needs);
        v["date"] = json!(date);
        let price = source
            .as_ref()
            .and_then(|s| s["amount"].as_str())
            .or(review.amount.as_deref());
        let review_wage = wage(c, &date[..7], &at)?;
        v["wageEffectiveMonth"] = review_wage["effectiveMonth"].clone();
        v["purchaseHours"] =
            if let (Some(price), Some(w)) = (price, review_wage["realHourlyWage"].as_str()) {
                json!(div(Decimal::from(parse_money(price)?), parse_decimal(w)?)?
                    .normalize()
                    .to_string())
            } else {
                Value::Null
            };
        if let Some(s) = source {
            v["amount"] = s["amount"].clone();
            v["name"] = s["name"].clone();
            v["source"] = s;
        } else if review.mode == "linked" {
            v["sourceUnavailable"] = json!(true);
            v["amount"] = Value::Null;
            v["name"] = json!("Unavailable source · relink or remove review");
        }
        reviews.push(v);
    }
    let mut sources = vec![];
    let mut stmt=c.prepare("SELECT l.id FROM expense_lines l JOIN events e ON e.id=l.event_id WHERE substr(e.business_date,1,7)=?1 AND e.business_date<=?2 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id) ORDER BY e.business_date DESC,e.sequence DESC,l.rowid")?;
    let mut source_total = 0u64;
    let mut links = c.prepare("SELECT old_line_id FROM real_income_line_successors UNION SELECT new_line_id FROM real_income_line_successors")?;
    let linked = links
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    for id in stmt.query_map(sql![m, at], |r| r.get::<_, String>(0))? {
        let id = id?;
        // Only families with corrections can have ambiguous active successors.
        let has_links = linked.contains(&id);
        let selected =
            source_total >= u64::from(p.source_offset) && sources.len() < p.source_limit as usize;
        let resolved = if has_links || selected {
            source(c, &id, &at)?
        } else {
            None
        };
        if has_links && resolved.is_none() {
            continue;
        }
        source_total += 1;
        if selected {
            if let Some(s) = resolved {
                sources.push(s);
            }
        }
    }
    let source_next = u64::from(p.source_offset) + sources.len() as u64;
    let source_page = json!({"items":sources,"total":source_total,"nextOffset":if source_next < source_total {Some(source_next)} else {None}});
    let mut profiles = vec![];
    let mut stmt=c.prepare("SELECT id,payload,created_at FROM real_income_profiles ORDER BY effective_month DESC,sequence DESC")?;
    for r in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, raw, created) = r?;
        let mut v: Value = parse_row(&raw)?;
        v["id"] = json!(id);
        v["createdAt"] = json!(created);
        profiles.push(v);
    }
    let mut income = [0i128; 3];
    let mut stmt=c.prepare("SELECT p.ledger_account,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE substr(e.business_date,1,7)=?1 AND e.business_date<=?2 AND p.ledger_account LIKE 'income:%'")?;
    for row in stmt.query_map(sql![m, at], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (group, n) = row?;
        if let Some(index) = ["income:active", "income:scalable", "income:passive"]
            .iter()
            .position(|v| *v == group)
        {
            income[index] -= i128::from(n);
        }
    }
    let reference = json!({"active":cashflow::money_string(income[0])?,"scalable":cashflow::money_string(income[1])?,"passive":cashflow::money_string(income[2])?,"total":cashflow::money_string(income.iter().sum())?,"month":m,"asOf":at});
    let meta = storage::metadata(c)?;
    Ok(
        json!({"month":m,"asOf":at,"profile":prof.map(|(_,p)|p),"profiles":profiles,"wage":w,"energy":en,"incomeReference":reference,"costs":page(cost_rows,p.cost_offset,p.cost_limit),"reviews":page(reviews,p.offset,p.limit),"sourceLines":source_page,"snapshotKey":{"databaseEpoch":meta.database_epoch,"financeRevision":meta.finance_revision,"marketRevision":meta.market_revision,"formulaVersion":7,"businessCutoff":at,"valuationAsOf":at,"timezone":"Asia/Ho_Chi_Minh","scopeHash":scope}}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Id {
    id: String,
}
pub fn mutate(tx: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    match method {
        "finance.realIncome.saveProfile" => {
            let p: Profile = params(input)?;
            validate_profile(&p)?;
            let id = storage::new_epoch()?;
            tx.execute(
                "INSERT INTO real_income_profiles(id,effective_month,payload) VALUES(?1,?2,?3)",
                sql![
                    id,
                    p.effective_month,
                    serde_json::to_string(&p).map_err(|_| arithmetic())?
                ],
            )?;
            Ok(json!({"id":id,"effectiveMonth":p.effective_month}))
        }
        "finance.realIncome.saveCost" => {
            let mut p: Cost = params(input)?;
            p.name = text(&p.name, true)?;
            p.group = text(&p.group, true)?;
            p.item_key = text(
                if p.item_key.is_empty() {
                    &p.name
                } else {
                    &p.item_key
                },
                true,
            )?
            .to_lowercase();
            validate_cost(tx, &p)?;
            let id = p.id.clone().unwrap_or(storage::new_epoch()?);
            if p.id.is_some() {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM real_income_costs WHERE id=?1)",
                    [&id],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Err(missing());
                }
            }
            if let Some(line) = &p.split_line_id {
                let s = source(tx, line, "9999-12-31")?.ok_or_else(|| {
                    FinanceError::invalid(
                        "This split is unavailable. Choose a current expense line.",
                    )
                })?;
                if !s["date"].as_str().is_some_and(|d| d.starts_with(&p.month)) {
                    return Err(FinanceError::invalid(
                        "Linked expense must be in the selected month.",
                    ));
                }
            }
            for old in read_costs(tx, &p.month)? {
                if old.id.as_deref() == Some(&id) {
                    continue;
                }
                if old.item_key == p.item_key
                    || matches!((&old.split_line_id,&p.split_line_id),(Some(a),Some(b)) if same_line(tx,a,b)?)
                {
                    return Err(FinanceError::invalid("This item/month or linked split already has a work cost. Edit that item instead."));
                }
            }
            p.id = Some(id.clone());
            tx.execute("INSERT INTO real_income_costs(id,month,item_key,payload) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET month=excluded.month,item_key=excluded.item_key,payload=excluded.payload",sql![id,p.month,p.item_key,serde_json::to_string(&p).map_err(|_|arithmetic())?])?;
            costs(tx, &p.month, "9999-12-31")?;
            Ok(json!({"id":id}))
        }
        "finance.realIncome.saveReview" => {
            let mut p: Review = params(input)?;
            validate_review(tx, &p)?;
            let id = p.id.clone().unwrap_or(storage::new_epoch()?);
            if p.id.is_some() {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM real_income_reviews WHERE id=?1)",
                    [&id],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Err(missing());
                }
            }
            if let Some(line) = &p.split_line_id {
                source(tx, line, "9999-12-31")?
                    .ok_or_else(|| FinanceError::invalid("Choose a current expense split."))?;
                let mut stmt =
                    tx.prepare("SELECT id,payload FROM real_income_reviews WHERE id!=?1")?;
                for r in stmt.query_map([&id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })? {
                    let (_, raw) = r?;
                    let old: Review = parse_row(&raw)?;
                    if let Some(old) = &old.split_line_id {
                        if same_line(tx, line, old)? {
                            return Err(FinanceError::invalid(
                                "This expense split already has a value review. Edit that review.",
                            ));
                        }
                    }
                }
            }
            p.id = Some(id.clone());
            tx.execute("INSERT INTO real_income_reviews(id,payload) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",sql![id,serde_json::to_string(&p).map_err(|_|arithmetic())?])?;
            Ok(json!({"id":id}))
        }
        "finance.realIncome.removeCost" | "finance.realIncome.removeReview" => {
            let p: Id = params(input)?;
            let table = if method.ends_with("removeCost") {
                "real_income_costs"
            } else {
                "real_income_reviews"
            };
            if tx.execute(&format!("DELETE FROM {table} WHERE id=?1"), [&p.id])? == 0 {
                return Err(missing());
            }
            Ok(json!({"id":p.id,"removed":true}))
        }
        _ => Err(FinanceError::new(
            "unsupported",
            "Unknown Real income mutation.",
        )),
    }
}
pub(super) fn validate_archive(c: &Connection) -> Result<(), FinanceError> {
    let invalid_lineage:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM real_income_line_successors s JOIN expense_lines old ON old.id=s.old_line_id JOIN expense_lines new ON new.id=s.new_line_id JOIN events a ON a.id=old.event_id JOIN events b ON b.id=new.event_id WHERE b.replacement_of IS NOT a.id OR b.sequence<=a.sequence OR a.kind!=b.kind)",[],|r|r.get(0))?;
    if invalid_lineage {
        return Err(FinanceError::invalid(
            "Expense split lineage is inconsistent.",
        ));
    }
    let mut stmt = c.prepare("SELECT effective_month,payload FROM real_income_profiles")?;
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (m, s) = row?;
        let p: Profile = parse_row(&s)?;
        validate_profile(&p)?;
        if p.effective_month != m {
            return Err(FinanceError::invalid(
                "Wage profile month does not match its payload.",
            ));
        }
    }
    let mut stmt = c.prepare("SELECT id,month,item_key,payload FROM real_income_costs")?;
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })? {
        let (id, m, key, s) = row?;
        let p: Cost = parse_row(&s)?;
        validate_cost(c, &p)?;
        if p.id.as_deref() != Some(&id) || p.month != m || p.item_key != key {
            return Err(FinanceError::invalid(
                "Work cost identity does not match its payload.",
            ));
        }
        for other in read_costs(c, &m)? {
            if other.id.as_deref() != Some(&id)
                && matches!((&other.split_line_id,&p.split_line_id),(Some(a),Some(b)) if same_line(c,a,b)?)
            {
                return Err(FinanceError::invalid(
                    "A monthly expense split has duplicate work costs.",
                ));
            }
        }
        costs(c, &m, "9999-12-31")?;
    }
    let mut stmt = c.prepare("SELECT id,payload FROM real_income_reviews")?;
    let mut reviewed = Vec::<String>::new();
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (id, s) = row?;
        let p: Review = parse_row(&s)?;
        validate_review(c, &p)?;
        if p.id.as_deref() != Some(&id) {
            return Err(FinanceError::invalid(
                "Review identity does not match its payload.",
            ));
        }
        if let Some(line) = p.split_line_id {
            for previous in &reviewed {
                if same_line(c, previous, &line)? {
                    return Err(FinanceError::invalid(
                        "An expense split has duplicate value reviews.",
                    ));
                }
            }
            reviewed.push(line);
        }
    }
    Ok(())
}

pub(super) fn report(
    c: &Connection,
    from: &str,
    to: &str,
    at: &str,
) -> Result<Value, FinanceError> {
    let mut months = BTreeSet::from([from[..7].to_owned(), to[..7].to_owned()]);
    for sql in ["SELECT DISTINCT substr(business_date,1,7) FROM events WHERE business_date>=?1 AND business_date<=?2","SELECT DISTINCT month FROM real_income_costs WHERE month>=substr(?1,1,7) AND month<=substr(?2,1,7)","SELECT DISTINCT effective_month FROM real_income_profiles WHERE effective_month>=substr(?1,1,7) AND effective_month<=substr(?2,1,7)"]{let mut q=c.prepare(sql)?;for month in q.query_map(sql![from,to],|r|r.get::<_,String>(0))?{months.insert(month?);}}
    let mut q = c.prepare("SELECT payload FROM real_income_reviews")?;
    for raw in q.query_map([], |r| r.get::<_, String>(0))? {
        let r: Review = parse_row(&raw?)?;
        if let Some(d) = r.date.filter(|d| d.as_str() >= from && d.as_str() <= to) {
            months.insert(d[..7].to_owned());
        }
    }
    let mut results = vec![];
    for month in months {
        let base = json!({"month":month,"asOf":at,"limit":100,"costLimit":100,"sourceLimit":1});
        let first = query(c, "finance.realIncome.get", base.clone())?;
        let mut cost_rows = first["costs"]["items"].as_array().unwrap().clone();
        let mut offset = first["costs"]["nextOffset"].clone();
        while let Some(n) = offset.as_u64() {
            let mut p = base.clone();
            p["costOffset"] = json!(n);
            let page = query(c, "finance.realIncome.get", p)?;
            cost_rows.extend(page["costs"]["items"].as_array().unwrap().iter().cloned());
            offset = page["costs"]["nextOffset"].clone();
        }
        let mut reviews = first["reviews"]["items"].as_array().unwrap().clone();
        let mut offset = first["reviews"]["nextOffset"].clone();
        while let Some(n) = offset.as_u64() {
            let mut p = base.clone();
            p["offset"] = json!(n);
            let page = query(c, "finance.realIncome.get", p)?;
            reviews.extend(page["reviews"]["items"].as_array().unwrap().iter().cloned());
            offset = page["reviews"]["nextOffset"].clone();
        }
        reviews.retain(|v| v["date"].as_str().is_some_and(|d| d >= from && d <= to));
        results.push(json!({"month":month,"profile":first["profile"],"wage":first["wage"],"costs":cost_rows,"reviews":reviews}));
    }
    Ok(
        json!({"months":results,"scope":"Monthly wage assumptions and work costs; value reviews in the requested date range. Simulations never enter actual income or consumption."}),
    )
}
