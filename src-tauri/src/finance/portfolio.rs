use super::{
    cashflow,
    ledger::{self, Event, Posting},
    money::{parse_decimal, parse_money, round_money},
    params, storage, FinanceError,
};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    hash::{Hash, Hasher},
};

pub fn handles(m: &str) -> bool {
    m.starts_with("finance.assets.")
        || m.starts_with("finance.trades.")
        || m.starts_with("finance.portfolio.")
}

pub(super) fn validate_archive(c: &Connection) -> Result<(), FinanceError> {
    let mut assets = c.prepare("SELECT id,payload FROM assets")?;
    for row in assets.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (id, raw) = row?;
        let a: Asset =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid archived asset metadata."))?;
        if a.id.as_deref() != Some(&id)
            || ![
                "savings",
                "gold",
                "property",
                "rental_property",
                "bonds",
                "dividend_stocks",
                "dividend_etfs",
                "stocks",
                "index_etfs",
                "crypto",
                "other",
            ]
            .contains(&a.kind.as_str())
            || !["Defense", "Safety", "Income", "Growth", "Speculation"].contains(&a.layer.as_str())
        {
            return Err(invalid("Invalid archived asset identity/type."));
        }
        text(&a.name, 200, true)?;
        text(&a.unit, 50, true)?;
        text(&a.symbol, 100, false)?;
        text(&a.exchange, 100, false)?;
        text(&a.price_source, 200, false)?;
        if let Some(rate) = &a.annual_rate {
            let rate = parse_decimal(rate)?;
            if a.kind != "savings" || rate < Decimal::ZERO || rate > Decimal::ONE {
                return Err(invalid("Invalid archived savings rate."));
            }
        }
        for d in [&a.start_date, &a.maturity_date, &a.interest_date]
            .into_iter()
            .flatten()
        {
            cashflow::date(d)?;
        }
        if a.start_date
            .as_ref()
            .zip(a.maturity_date.as_ref())
            .is_some_and(|(s, e)| e < s)
        {
            return Err(invalid("Invalid archived savings dates."));
        }
    }
    let mut quotes = c.prepare("SELECT asset_id,business_date,payload FROM asset_values")?;
    for row in quotes.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, date, raw) = row?;
        let q: Quote = serde_json::from_str(&raw)
            .map_err(|_| invalid("Invalid archived valuation evidence."))?;
        let a = load_asset(c, &id, false)?;
        if q.asset_id != id
            || q.date != date
            || q.unit.as_deref() != Some(&a.unit)
            || parse_decimal(&q.price)? < Decimal::ZERO
        {
            return Err(invalid(
                "Invalid archived valuation identity, unit or price.",
            ));
        }
        actual(&date)?;
        fx(&q.currency, q.fx.as_deref())?;
        text(&q.source, 200, true)?;
        text(&q.fx_source, 200, false)?;
    }
    let mut trades=c.prepare("SELECT a.asset_id,e.business_date,a.payload FROM asset_events a JOIN events e ON e.id=a.event_id")?;
    for row in trades.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, date, raw) = row?;
        let t: Trade = serde_json::from_str(&raw)
            .map_err(|_| invalid("Invalid archived investment event."))?;
        if t.asset_id != id
            || t.date != date
            || ![
                "buy",
                "opening",
                "reinvest",
                "sell",
                "dividend",
                "split",
                "stock_dividend",
                "adjustment",
            ]
            .contains(&t.kind.as_str())
        {
            return Err(invalid("Invalid archived investment identity/type."));
        }
        actual(&date)?;
        parse_decimal(&t.quantity)?;
        parse_decimal(&t.price)?;
        parse_money(&t.amount)?;
        if parse_money(&t.fee)? < 0 || parse_money(&t.tax)? < 0 {
            return Err(invalid("Invalid archived investment costs."));
        }
        fx(&t.currency, t.fx.as_deref())?;
    }
    Ok(())
}
fn invalid(s: &str) -> FinanceError {
    FinanceError::invalid(s)
}
fn missing() -> FinanceError {
    FinanceError::new("not_found", "Investment entry or asset was not found.")
}
fn checked(n: Option<Decimal>) -> Result<Decimal, FinanceError> {
    n.ok_or_else(|| invalid("Investment arithmetic exceeds supported precision."))
}
fn add(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    checked(a.checked_add(b))
}
fn mul(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    checked(a.checked_mul(b))
}
fn div(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    checked(a.checked_div(b))
}
fn quantity_add(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    let n = add(a, b)?;
    if checked(n.checked_sub(a))? != b {
        return Err(invalid("Quantity precision would lose units."));
    }
    Ok(n)
}
fn quantity_mul(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    let n = mul(a, b)?;
    if a != Decimal::ZERO && div(n, a)? != b {
        return Err(invalid("Split precision would lose units."));
    }
    Ok(n)
}
fn dec(n: Decimal) -> String {
    n.normalize().to_string()
}
fn money(n: Decimal) -> Result<String, FinanceError> {
    Ok(round_money(n)?.to_string())
}
fn positive(s: &str) -> Result<Decimal, FinanceError> {
    let n = parse_decimal(s)?;
    if n <= Decimal::ZERO {
        return Err(invalid("Quantity, price and FX must be positive."));
    }
    Ok(n)
}
fn text(s: &str, max: usize, required: bool) -> Result<String, FinanceError> {
    let s = s.trim();
    if (required && s.is_empty()) || s.chars().count() > max || s.chars().any(char::is_control) {
        return Err(invalid("Invalid investment text."));
    }
    Ok(s.into())
}
fn actual(d: &str) -> Result<(), FinanceError> {
    cashflow::date(d)?;
    if d > cashflow::today().as_str() {
        return Err(invalid("Actual investment dates cannot be in the future."));
    }
    Ok(())
}
fn zero() -> String {
    "0".into()
}
fn vnd() -> String {
    "VND".into()
}
fn yes() -> bool {
    true
}
fn account() -> String {
    "account-default".into()
}
fn limit() -> u32 {
    20
}
fn layer() -> String {
    "Growth".into()
}

// Exact integer comparison avoids rounding a repeating ratio before the VND boundary.
fn digit_product(digits: &str, factor: u64) -> Vec<u8> {
    let mut out = vec![];
    let mut carry = 0u128;
    for d in digits.bytes().rev() {
        let n = u128::from(d - b'0') * u128::from(factor) + carry;
        out.push((n % 10) as u8);
        carry = n / 10;
    }
    while carry > 0 {
        out.push((carry % 10) as u8);
        carry /= 10;
    }
    while out.len() > 1 && out.last() == Some(&0) {
        out.pop();
    }
    out.reverse();
    out
}
fn compare_products(a: &str, x: u64, b: &str, y: u64) -> std::cmp::Ordering {
    let a = digit_product(a, x);
    let b = digit_product(b, y);
    a.len().cmp(&b.len()).then_with(|| a.cmp(&b))
}
fn allocated_basis(cost: Decimal, q: Decimal, held: Decimal) -> Result<Decimal, FinanceError> {
    if q == held {
        return Ok(cost);
    }
    let cost = round_money(cost)? as u64;
    let scale = q.scale().max(held.scale());
    let digits = |n: Decimal| {
        format!(
            "{}{}",
            n.mantissa(),
            "0".repeat((scale - n.scale()) as usize)
        )
    };
    let a = digits(q);
    let b = digits(held);
    let (mut lo, mut hi) = (0, cost);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if compare_products(&a, cost, &b, mid).is_lt() {
            hi = mid - 1;
        } else {
            lo = mid;
        }
    }
    if compare_products(&a, cost * 2, &b, lo * 2 + 1).is_ge() {
        lo += 1;
    }
    Ok(Decimal::from(lo))
}
fn savings_interest(c: &Connection, a: &Value, at: &str) -> Result<Option<String>, FinanceError> {
    if a["kind"] != "savings" || !a["annualRate"].is_string() || !a["startDate"].is_string() {
        return Ok(None);
    }
    let start = cashflow::date(a["startDate"].as_str().unwrap())?;
    let end = cashflow::date(a["maturityDate"].as_str().unwrap_or(at))?.min(cashflow::date(at)?);
    if end <= start {
        return Ok(Some("0".into()));
    }
    let rate = parse_decimal(a["annualRate"].as_str().unwrap())?;
    let items = events(c, a["id"].as_str().unwrap(), &end.to_string())?;
    let mut prefix = vec![];
    let mut principal = Decimal::ZERO;
    let mut cursor = start;
    let mut accrued = Decimal::ZERO;
    for item in items {
        let day = cashflow::date(&item.trade.date)?.max(start).min(end);
        let days = (day - cursor).num_days().max(0);
        accrued = add(accrued, mul(principal, Decimal::from(days))?)?;
        cursor = day;
        prefix.push(item);
        principal = replay_position(&prefix)?.cost;
    }
    accrued = add(
        accrued,
        mul(principal, Decimal::from((end - cursor).num_days().max(0)))?,
    )?;
    Ok(Some(money(div(mul(accrued, rate)?, Decimal::from(365))?)?))
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Asset {
    #[serde(default)]
    id: Option<String>,
    name: String,
    kind: String,
    unit: String,
    #[serde(default)]
    symbol: String,
    #[serde(default)]
    exchange: String,
    #[serde(default)]
    price_source: String,
    #[serde(default = "layer")]
    layer: String,
    #[serde(default = "yes")]
    fi_eligible: bool,
    #[serde(default)]
    annual_rate: Option<String>,
    #[serde(default)]
    start_date: Option<String>,
    #[serde(default)]
    maturity_date: Option<String>,
    #[serde(default)]
    interest_date: Option<String>,
}
fn load_asset(c: &Connection, id: &str, active: bool) -> Result<Asset, FinanceError> {
    let (raw, archived): (String, bool) = c
        .query_row(
            "SELECT payload,archived FROM assets WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(missing)?;
    if active && archived {
        return Err(invalid("Unarchive this asset before adding entries."));
    }
    serde_json::from_str(&raw)
        .map_err(|_| FinanceError::new("data_corrupt", "Asset metadata is invalid."))
}
fn catalog(c: &Connection) -> Result<Vec<Value>, FinanceError> {
    let mut q = c.prepare("SELECT id,payload,archived FROM assets ORDER BY rowid")?;
    let mut out = vec![];
    for r in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, bool>(2)?,
        ))
    })? {
        let (id, raw, a) = r?;
        let mut v: Value =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid asset metadata."))?;
        v["id"] = json!(id);
        v["archived"] = json!(a);
        out.push(v);
    }
    Ok(out)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Trade {
    asset_id: String,
    kind: String,
    date: String,
    #[serde(default = "account")]
    account_id: String,
    #[serde(default)]
    category_id: Option<String>,
    #[serde(default = "zero")]
    quantity: String,
    #[serde(default = "zero")]
    price: String,
    #[serde(default = "zero")]
    amount: String,
    #[serde(default = "zero")]
    fee: String,
    #[serde(default = "zero")]
    tax: String,
    #[serde(default = "vnd")]
    currency: String,
    #[serde(default)]
    fx: Option<String>,
    #[serde(default)]
    fx_source: String,
    #[serde(default)]
    external: bool,
    #[serde(default)]
    note: String,
}
#[derive(Clone)]
struct Ordered {
    id: String,
    sequence: i64,
    trade: Trade,
}
fn events(c: &Connection, id: &str, at: &str) -> Result<Vec<Ordered>, FinanceError> {
    let mut q=c.prepare("SELECT a.event_id,a.order_sequence,a.payload FROM asset_events a JOIN events e ON e.id=a.event_id WHERE a.asset_id=?1 AND e.business_date<=?2 AND e.reversal_of IS NULL AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id) ORDER BY e.business_date,a.order_sequence,e.sequence")?;
    let mut out = vec![];
    for r in q.query_map(sql![id, at], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, sequence, raw) = r?;
        out.push(Ordered {
            id,
            sequence,
            trade: serde_json::from_str(&raw).map_err(|_| invalid("Invalid investment event."))?,
        });
    }
    Ok(out)
}
fn fx(currency: &str, rate: Option<&str>) -> Result<Decimal, FinanceError> {
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(invalid("Currency must be a three-letter uppercase code."));
    }
    if currency == "VND" {
        if rate.is_some_and(|r| r != "1") {
            return Err(invalid("VND execution FX must be 1."));
        }
        Ok(Decimal::ONE)
    } else {
        positive(
            rate.ok_or_else(|| invalid("Execution/valuation FX is required for foreign prices."))?,
        )
    }
}
fn gross(e: &Trade) -> Result<Decimal, FinanceError> {
    let rate = fx(&e.currency, e.fx.as_deref())?;
    Ok(Decimal::from(round_money(mul(
        mul(positive(&e.quantity)?, positive(&e.price)?)?,
        rate,
    )?)?))
}
fn costs(e: &Trade) -> Result<Decimal, FinanceError> {
    let fee = parse_money(&e.fee)?;
    let tax = parse_money(&e.tax)?;
    if fee < 0 || tax < 0 {
        return Err(invalid("Fees and taxes cannot be negative."));
    }
    add(Decimal::from(fee), Decimal::from(tax))
}
#[derive(Default)]
pub struct Position {
    quantity: Decimal,
    cost: Decimal,
    realized: Decimal,
    distributions: Decimal,
    fees: Decimal,
    contributions: Decimal,
    invested: Decimal,
    net_funding: Decimal,
}
fn replay_position(items: &[Ordered]) -> Result<Position, FinanceError> {
    let mut p = Position::default();
    for item in items {
        let e = &item.trade;
        let q = parse_decimal(&e.quantity)?;
        let f = costs(e)?;
        p.fees = add(p.fees, f)?;
        match e.kind.as_str() {
            "buy" | "opening" | "reinvest" => {
                let n = add(gross(e)?, f)?;
                p.quantity = quantity_add(p.quantity, q)?;
                p.cost = add(p.cost, n)?;
                p.net_funding = add(p.net_funding, n)?;
                if e.external || e.kind == "opening" {
                    p.contributions = add(p.contributions, n)?;
                } else {
                    p.invested = add(p.invested, n)?;
                }
                if e.kind == "reinvest" {
                    p.distributions = add(p.distributions, Decimal::from(parse_money(&e.amount)?))?;
                    p.net_funding = add(p.net_funding, -Decimal::from(parse_money(&e.amount)?))?;
                }
            }
            "sell" => {
                if q <= Decimal::ZERO || q > p.quantity {
                    return Err(invalid("Sale exceeds holdings at its business date or a later sale after correction."));
                }
                let allocated = if q == p.quantity {
                    p.cost
                } else {
                    allocated_basis(p.cost, q, p.quantity)?
                };
                p.cost = add(p.cost, -allocated)?;
                p.quantity = quantity_add(p.quantity, -q)?;
                p.realized = add(p.realized, add(add(gross(e)?, -f)?, -allocated)?)?;
                p.net_funding = add(p.net_funding, -add(gross(e)?, -f)?)?;
            }
            "dividend" => {
                p.distributions = add(p.distributions, Decimal::from(parse_money(&e.amount)?))?;
                p.net_funding = add(p.net_funding, -Decimal::from(parse_money(&e.amount)?))?;
            }
            "split" => {
                p.quantity = quantity_mul(p.quantity, positive(&e.quantity)?)?;
            }
            "stock_dividend" => {
                p.quantity = quantity_add(p.quantity, positive(&e.quantity)?)?;
            }
            "adjustment" => {
                p.quantity = quantity_add(p.quantity, q)?;
                p.cost = add(p.cost, Decimal::from(parse_money(&e.amount)?))?;
                if p.quantity < Decimal::ZERO
                    || p.cost < Decimal::ZERO
                    || (p.quantity == Decimal::ZERO && p.cost != Decimal::ZERO)
                {
                    return Err(invalid(
                        "Adjustment leaves an invalid quantity or book cost.",
                    ));
                }
            }
            _ => return Err(invalid("Unsupported investment event.")),
        }
        for n in [
            p.cost,
            p.realized,
            p.distributions,
            p.fees,
            p.contributions,
            p.invested,
            p.net_funding,
        ] {
            round_money(n)?;
        }
        if p.quantity.scale() > 28 {
            return Err(invalid("Quantity precision exceeded."));
        }
    }
    Ok(p)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Quote {
    asset_id: String,
    date: String,
    price: String,
    #[serde(default = "vnd")]
    currency: String,
    #[serde(default)]
    fx: Option<String>,
    source: String,
    #[serde(default)]
    fx_source: String,
    #[serde(default)]
    unit: Option<String>,
}
fn quote(c: &Connection, id: &str, at: &str) -> Result<Option<Value>, FinanceError> {
    let raw:Option<(String,String)>=c.query_row("SELECT payload,created_at FROM asset_values WHERE asset_id=?1 AND business_date<=?2 ORDER BY business_date DESC,sequence DESC LIMIT 1",sql![id,at],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    raw.map(|(s, t)| {
        let mut v: Value =
            serde_json::from_str(&s).map_err(|_| invalid("Invalid valuation evidence."))?;
        v["recordedAt"] = json!(t);
        Ok(v)
    })
    .transpose()
}

pub fn value_portfolio(c: &Connection, at: &str) -> Result<Value, FinanceError> {
    cashflow::date(at)?;
    let mut positions = vec![];
    let (
        mut market,
        mut eligible,
        mut cost,
        mut realized,
        mut distributions,
        mut fees,
        mut capital,
        mut funding,
        mut net_funding,
    ) = (
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
        Decimal::ZERO,
    );
    let (mut missing, mut eligible_missing, mut carried, mut stale, mut automatic) =
        (0, 0, 0, 0, 0);
    let mut oldest: Option<String> = None;
    for a in catalog(c)? {
        let id = a["id"].as_str().unwrap();
        let p = replay_position(&events(c, id, at)?)?;
        let quote = quote(c, id, at)?;
        let market_evidence = super::market::evidence(c, id, at)?;
        let mut status = "empty";
        let val = if p.quantity == Decimal::ZERO {
            Some(Decimal::ZERO)
        } else if let Some(v) = &quote {
            let q: Quote = params({
                let mut v = v.clone();
                v.as_object_mut().unwrap().remove("recordedAt");
                v
            })?;
            status = if q.date == at {
                "manual"
            } else {
                carried += 1;
                "carry_forward"
            };
            if let Some(e) = &market_evidence {
                status = if e["asOf"].as_i64().unwrap_or(0) < chrono::Utc::now().timestamp() - 900
                    || e["fxAsOf"].as_str().unwrap_or("") < at
                {
                    "stale"
                } else {
                    "automatic"
                };
                if status == "stale" {
                    stale += 1
                } else {
                    automatic += 1
                }
            }
            if oldest.as_ref().is_none_or(|d| q.date < *d) {
                oldest = Some(q.date.clone());
            }
            Some(Decimal::from(round_money(mul(
                mul(p.quantity, parse_decimal(&q.price)?)?,
                fx(&q.currency, q.fx.as_deref())?,
            )?)?))
        } else {
            status = "missing";
            missing += 1;
            if a["fiEligible"] == true {
                eligible_missing += 1;
            }
            None
        };
        if let Some(v) = val {
            market = add(market, v)?;
            if a["fiEligible"] == true {
                eligible = add(eligible, v)?;
            }
        }
        cost = add(cost, p.cost)?;
        realized = add(realized, p.realized)?;
        distributions = add(distributions, p.distributions)?;
        fees = add(fees, p.fees)?;
        capital = add(capital, p.contributions)?;
        funding = add(funding, p.invested)?;
        net_funding = add(net_funding, p.net_funding)?;
        let estimated_interest = savings_interest(c, &a, at)?;
        let mut row = a;
        row["quantity"] = json!(dec(p.quantity));
        row["bookCost"] = json!(money(p.cost)?);
        row["averageCost"] = if p.quantity == Decimal::ZERO {
            Value::Null
        } else {
            json!(dec(div(p.cost, p.quantity)?))
        };
        row["marketValue"] = val
            .map(money)
            .transpose()?
            .map(Value::String)
            .unwrap_or(Value::Null);
        row["unrealized"] = val
            .map(|v| add(v, -p.cost).and_then(money))
            .transpose()?
            .map(Value::String)
            .unwrap_or(Value::Null);
        row["realizedNet"] = json!(money(p.realized)?);
        row["distributions"] = json!(money(p.distributions)?);
        row["feesAndTaxes"] = json!(money(p.fees)?);
        row["contributions"] = json!(money(p.contributions)?);
        row["investedFromCash"] = json!(money(p.invested)?);
        row["valuationStatus"] = json!(status);
        row["quote"] = json!(quote);
        row["marketEvidence"] = json!(market_evidence);
        row["estimatedInterest"] = json!(estimated_interest);
        positions.push(row);
    }
    let mut cash = 0i128;
    let mut q = c.prepare("SELECT id FROM accounts")?;
    for id in q.query_map([], |r| r.get::<_, String>(0))? {
        cash += i128::from(ledger::balance(c, &id?, at)?);
    }
    let cash = cashflow::money_string(cash)?;
    let total = add(parse_decimal(&cash)?, market)?;
    let debt = super::debts::total(c, at)?;
    let mut result = json!({"asOf":at,"positions":positions,"summary":{"cash":cash,"marketValue":money(market)?,"recordedAssets":money(total)?,"eligibleMarketValue":money(eligible)?,"missingValuations":missing,"carryForwardCount":carried,"oldestQuoteDate":oldest,"staleCount":stale,"automaticCount":automatic,"valuationStatus":if missing>0{"partial"}else if stale>0{"stale"}else if automatic>0{"automatic"}else if carried>0{"carry_forward"}else{"manual"},"netInvestmentFunding":money(net_funding)?,"missingEligibleValuations":eligible_missing,"totalStatus":if missing>0{"partial"}else{"valued"},"bookCost":money(cost)?,"realizedNet":money(realized)?,"distributions":money(distributions)?,"feesAndTaxes":money(fees)?,"contributions":money(capital)?,"investedFromCash":money(funding)?,"unrealized":if missing>0{None}else{Some(money(add(market,-cost)?)?)},"totalInvestmentResult":if missing>0{None}else{Some(money(add(add(add(market,-cost)?,realized)?,distributions)?)?)}}});
    result["summary"]["totalDebt"] = json!(debt.to_string());
    result["summary"]["recordedNetWorth"] = json!(money(add(total, -Decimal::from(debt))?)?);
    Ok(result)
}

fn post(key: String, cash: Option<String>, cat: Option<String>, n: i64) -> Posting {
    Posting {
        ledger_account: key,
        cash_account_id: cash,
        category_id: cat,
        amount: n,
    }
}
fn journal_legs(
    c: &Connection,
    e: &Trade,
    reason: Option<&str>,
    allow_archived: bool,
) -> Result<(Vec<Posting>, i64), FinanceError> {
    let f = costs(e)?;
    let mut postings = vec![];
    let asset_key = format!("asset:funding:{}", e.asset_id); // Cash funding clearing; carrying basis/P&L come only from replay.
    let cash_key = format!("cash:{}", e.account_id);
    let mut cash_amount = Decimal::ZERO;
    if !matches!(e.kind.as_str(), "buy" | "opening" | "reinvest" | "sell")
        && (e.price != "0" || e.currency != "VND" || e.fx.is_some() || f != Decimal::ZERO)
    {
        return Err(invalid(
            "Price, FX and fees apply only to buys, sales and openings.",
        ));
    }
    if e.external && e.kind != "buy" {
        return Err(invalid("External contribution applies only to a buy."));
    }
    if !matches!(e.kind.as_str(), "dividend" | "reinvest" | "adjustment") && e.amount != "0" {
        return Err(invalid(
            "This event does not accept a distribution/cost adjustment amount.",
        ));
    }
    match e.kind.as_str() {
        "buy" | "opening" | "reinvest" => {
            let n = add(gross(e)?, f)?;
            let amount = round_money(n)?;
            let external = e.external || e.kind == "opening";
            let cat = if external {
                None
            } else {
                if !allow_archived && super::budget::on_budget_at(c, &e.account_id, &e.date, false)?
                {
                    let cat = e.category_id.as_deref().ok_or_else(|| {
                        invalid("Choose a budget category funding this investment.")
                    })?;
                    let ok: bool = c.query_row(
                        "SELECT EXISTS(SELECT 1 FROM categories WHERE id=?1 AND (archived=0 OR ?2))",
                        sql![cat,allow_archived],
                        |r| r.get(0),
                    )?;
                    if !ok {
                        return Err(invalid("Choose an active funding category."));
                    }
                }
                e.category_id.clone()
            };
            postings.push(post(asset_key.clone(), None, cat, amount));
            if external {
                postings.push(post("equity:contribution".into(), None, None, -amount));
            } else {
                cash_amount = -n;
            }
            if e.kind == "reinvest" {
                let d = parse_money(&e.amount)?;
                if d <= 0 {
                    return Err(invalid(
                        "Enter the gross dividend received for reinvestment.",
                    ));
                }
                postings.push(post(cash_key.clone(), Some(e.account_id.clone()), None, d));
                postings.push(post("income:passive".into(), None, None, -d));
            }
        }
        "sell" => {
            let net = add(gross(e)?, -f)?;
            if net < Decimal::ZERO {
                return Err(invalid("Sale fees exceed gross proceeds."));
            }
            cash_amount = net;
            postings.push(post(asset_key.clone(), None, None, -round_money(net)?));
        }
        "dividend" => {
            let d = parse_money(&e.amount)?;
            if d <= 0 {
                return Err(invalid("Dividend must be positive VND."));
            }
            cash_amount = Decimal::from(d);
            postings.push(post("income:passive".into(), None, None, -d));
        }
        "split" | "stock_dividend" => {
            positive(&e.quantity)?;
            postings.push(post(asset_key.clone(), None, None, 0));
            postings.push(post("equity:technical".into(), None, None, 0));
        }
        "adjustment" => {
            text(reason.unwrap_or(&e.note), 4000, true)?;
            parse_decimal(&e.quantity)?;
            let n = parse_money(&e.amount)?;
            if n == i64::MIN {
                return Err(invalid("Adjustment cannot be reversed."));
            }
            postings.push(post(asset_key.clone(), None, None, n));
            postings.push(post("equity:adjustment".into(), None, None, -n));
        }
        _ => return Err(invalid("Unsupported investment event.")),
    }
    if !matches!(
        e.kind.as_str(),
        "split" | "stock_dividend" | "adjustment" | "buy" | "opening" | "reinvest" | "sell"
    ) && e.quantity != "0"
    {
        return Err(invalid("Cash dividends do not change holdings."));
    }
    if cash_amount != Decimal::ZERO || postings.len() < 2 {
        postings.push(post(
            cash_key,
            Some(e.account_id.clone()),
            None,
            round_money(cash_amount)?,
        ));
    }
    let journal_amount = cashflow::money_string(
        postings
            .iter()
            .filter(|p| p.cash_account_id.is_some())
            .map(|p| i128::from(p.amount))
            .sum(),
    )?
    .parse::<i64>()
    .map_err(|_| invalid("Net cash movement overflow."))?;
    Ok((postings, journal_amount))
}
fn record(
    tx: &Transaction<'_>,
    e: &Trade,
    replacement: Option<&str>,
    order: Option<i64>,
    reason: Option<&str>,
) -> Result<Value, FinanceError> {
    actual(&e.date)?;
    load_asset(tx, &e.asset_id, true)?;
    text(&e.note, 4000, false)?;
    text(&e.fx_source, 200, false)?;
    let active: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1 AND archived=0)",
        [&e.account_id],
        |r| r.get(0),
    )?;
    if !active {
        return Err(invalid("Choose an active VND cash account."));
    }
    let (postings, journal_amount) = journal_legs(tx, e, reason, false)?;
    let id = storage::new_epoch()?;
    let mut payload = serde_json::to_value(e).unwrap();
    payload["source"] = json!(load_asset(tx, &e.asset_id, false)?.name);
    payload["incomeGroup"] = json!("passive");
    payload["investmentKind"] = json!(e.kind);
    ledger::post_event(
        tx,
        Event {
            id: &id,
            date: &e.date,
            kind: &format!("trade_{}", e.kind),
            account_id: &e.account_id,
            to_account_id: None,
            amount: journal_amount,
            payload: &payload,
            reversal_of: None,
            replacement_of: replacement,
            refund_line_id: None,
            audit_reason: reason,
        },
        &postings,
    )?;
    let seq: i64 = tx.query_row("SELECT sequence FROM events WHERE id=?1", [&id], |r| {
        r.get(0)
    })?;
    tx.execute(
        "INSERT INTO asset_events(event_id,asset_id,order_sequence,payload) VALUES(?1,?2,?3,?4)",
        sql![
            id,
            e.asset_id,
            order.unwrap_or(seq),
            serde_json::to_string(e).unwrap()
        ],
    )?;
    Ok(json!({"id":id,"entry":e,"orderSequence":order.unwrap_or(seq)}))
}
pub(super) fn validate_postings(c: &Connection) -> Result<(), FinanceError> {
    let mut q=c.prepare("SELECT a.event_id,a.payload,e.kind,e.business_date,e.account_id,e.amount,e.payload,e.audit_reason FROM asset_events a JOIN events e ON e.id=a.event_id")?;
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })? {
        let (id, raw, kind, date, account, amount, payload, reason) = row?;
        let t: Trade = serde_json::from_str(&raw)
            .map_err(|_| invalid("Invalid archived investment event."))?;
        let mut payload: Value = serde_json::from_str(&payload)
            .map_err(|_| invalid("Invalid investment journal payload."))?;
        if payload["investmentKind"] != t.kind || payload["incomeGroup"] != "passive" {
            return Err(invalid("Investment event classification is inconsistent."));
        }
        let obj = payload
            .as_object_mut()
            .ok_or_else(|| invalid("Invalid investment event."))?;
        obj.remove("source");
        obj.remove("incomeGroup");
        obj.remove("investmentKind");
        let (legs, expected_amount) = journal_legs(c, &t, reason.as_deref(), true)?;
        if payload != serde_json::to_value(&t).unwrap()
            || kind != format!("trade_{}", t.kind)
            || date != t.date
            || account != t.account_id
            || amount != expected_amount
        {
            return Err(invalid(
                "Investment journal metadata disagrees with its source event.",
            ));
        }
        ledger::validate_postings(c, &id, &legs)?;
    }
    Ok(())
}
fn original(c: &Connection, id: &str) -> Result<Ordered, FinanceError> {
    let raw:Option<(String,i64,bool)>=c.query_row("SELECT a.payload,a.order_sequence,EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=a.event_id) FROM asset_events a WHERE a.event_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let (raw, sequence, reversed) = raw.ok_or_else(missing)?;
    if reversed {
        return Err(invalid("This investment entry has already been reversed."));
    }
    Ok(Ordered {
        id: id.into(),
        sequence,
        trade: params(serde_json::from_str(&raw).map_err(|_| invalid("Invalid trade payload."))?)?,
    })
}
fn reverse(tx: &Transaction<'_>, o: &Ordered, reason: &str) -> Result<(), FinanceError> {
    text(reason, 4000, true)?;
    let mut q=tx.prepare("SELECT ledger_account,cash_account_id,category_id,amount FROM postings WHERE event_id=?1 ORDER BY id")?;
    let mut postings = vec![];
    for r in q.query_map([&o.id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })? {
        let (key, cash, cat, n) = r?;
        postings.push(post(
            key,
            cash,
            cat,
            n.checked_neg()
                .ok_or_else(|| invalid("Cannot reverse amount."))?,
        ));
    }
    let id = storage::new_epoch()?;
    ledger::post_event(
        tx,
        Event {
            id: &id,
            date: &o.trade.date,
            kind: "reversal",
            account_id: &o.trade.account_id,
            to_account_id: None,
            amount: postings
                .iter()
                .filter(|p| p.cash_account_id.is_some())
                .map(|p| p.amount)
                .sum(),
            payload: &json!({"assetId":o.trade.asset_id,"note":o.trade.note,"originalKind":o.trade.kind}),
            reversal_of: Some(&o.id),
            replacement_of: None,
            refund_line_id: None,
            audit_reason: Some(reason),
        },
        &postings,
    )?;
    Ok(())
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Correction {
    id: String,
    #[serde(default)]
    entry: Option<Trade>,
    reason: String,
    #[serde(default)]
    preview_token: Option<String>,
}
fn token(c: &Connection, v: &Value) -> Result<String, FinanceError> {
    let meta = storage::metadata(c)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    json!([
        meta.database_epoch,
        meta.finance_revision,
        meta.market_revision,
        v
    ])
    .to_string()
    .hash(&mut h);
    Ok(format!("{:016x}", h.finish()))
}
fn trade_write(
    tx: &Transaction<'_>,
    method: &str,
    input: Value,
    preview: bool,
) -> Result<Value, FinanceError> {
    if method == "finance.trades.create" {
        let mut e: Trade = params(input)?;
        if e.currency != "VND" && e.fx_source.trim().is_empty() {
            e.fx_source = "Manual".into();
        }
        return record(tx, &e, None, None, None);
    }
    let p: Correction = params(input.clone())?;
    let o = original(tx, &p.id)?;
    if !preview {
        let mut raw = input;
        raw.as_object_mut().unwrap().remove("previewToken");
        if p.preview_token.as_deref() != Some(token(tx, &json!([method, raw]))?.as_str()) {
            return Err(FinanceError::new(
                "stale_snapshot",
                "Preview the historical replay before saving this correction.",
            ));
        }
    }
    reverse(tx, &o, &p.reason)?;
    match method {
        "finance.trades.update" => {
            let mut e = p
                .entry
                .ok_or_else(|| invalid("Replacement entry required."))?;
            if e.asset_id != o.trade.asset_id || e.kind != o.trade.kind {
                return Err(invalid("Correction must retain asset and event kind."));
            }
            if e.currency != "VND" && e.fx_source.trim().is_empty() {
                e.fx_source = "Manual".into();
            }
            record(tx, &e, Some(&o.id), Some(o.sequence), Some(&p.reason))
        }
        "finance.trades.void" => {
            if p.entry.is_some() {
                return Err(invalid("Void accepts no replacement entry."));
            }
            Ok(json!({"id":p.id,"voided":true}))
        }
        _ => Err(invalid("Unsupported trade write.")),
    }
}

fn validate(tx: &Transaction<'_>, before: i64) -> Result<(), FinanceError> {
    ledger::validate_changed_balances(tx, before)?;
    super::budget::validate(tx)?;
    if let Some(from) = changed_from(tx, before)? {
        validate_all(tx, &from)?;
    }
    for a in catalog(tx)? {
        replay_position(&events(tx, a["id"].as_str().unwrap(), "9999-12-31")?)?;
    }
    value_portfolio(tx, &cashflow::today())?;
    Ok(())
}
fn max_sequence(c: &Connection) -> Result<i64, FinanceError> {
    Ok(
        c.query_row("SELECT COALESCE(max(sequence),0) FROM events", [], |r| {
            r.get(0)
        })?,
    )
}
pub fn changed_from(c: &Connection, before: i64) -> Result<Option<String>, FinanceError> {
    Ok(c.query_row(
        "SELECT min(business_date) FROM events WHERE sequence>?1",
        [before],
        |r| r.get(0),
    )?)
}
pub fn capture_snapshots(tx: &Transaction<'_>, from: &str) -> Result<(), FinanceError> {
    capture_snapshots_at_revision(tx, from, true)
}
pub fn capture_snapshots_at_revision(
    tx: &Transaction<'_>,
    from: &str,
    advance_finance: bool,
) -> Result<(), FinanceError> {
    let meta = storage::metadata(tx)?;
    let revision = meta.finance_revision + i64::from(advance_finance);
    let today = cashflow::today();
    let mut dates = BTreeSet::from([today.clone()]);
    let mut q=tx.prepare("SELECT business_date FROM (SELECT business_date FROM events UNION SELECT business_date FROM asset_values) WHERE business_date>=?1 AND business_date<=?2 ORDER BY 1")?;
    for d in q.query_map(sql![from, today], |r| r.get::<_, String>(0))? {
        dates.insert(d?);
    }
    for at in dates {
        let mut v = value_portfolio(tx, &at)?;
        v["snapshotKey"] = snapshot_key(tx, &at, &json!({}))?;
        v["snapshotKey"]["financeRevision"] = json!(revision);
        tx.execute("INSERT INTO valuation_snapshots(finance_revision,market_revision,business_date,payload) VALUES(?1,?2,?3,?4)",sql![revision,meta.market_revision,at,v.to_string()])?;
    }
    Ok(())
}
pub fn validate_all(c: &Connection, from: &str) -> Result<(), FinanceError> {
    let has: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets) OR EXISTS(SELECT 1 FROM debts)",
        [],
        |r| r.get(0),
    )?;
    if !has {
        return Ok(());
    }
    let mut q=c.prepare("SELECT business_date FROM (SELECT business_date FROM events UNION SELECT business_date FROM asset_values) WHERE business_date>=?1 ORDER BY 1")?;
    for d in q.query_map([from], |r| r.get::<_, String>(0))? {
        value_portfolio(c, &d?)?;
    }
    Ok(())
}
pub fn mutate(tx: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    let before = max_sequence(tx)?;
    let result = match method {
        "finance.assets.create" | "finance.assets.update" => {
            let mut a: Asset = params(input)?;
            a.name = text(&a.name, 200, true)?;
            a.unit = text(&a.unit, 50, true)?;
            a.symbol = text(&a.symbol, 100, false)?;
            a.exchange = text(&a.exchange, 100, false)?;
            a.price_source = text(&a.price_source, 200, false)?;
            if ![
                "savings",
                "gold",
                "property",
                "rental_property",
                "bonds",
                "dividend_stocks",
                "dividend_etfs",
                "stocks",
                "index_etfs",
                "crypto",
                "other",
            ]
            .contains(&a.kind.as_str())
                || !["Defense", "Safety", "Income", "Growth", "Speculation"]
                    .contains(&a.layer.as_str())
            {
                return Err(invalid(
                    "Choose a supported asset type and layer. Cash is sourced from accounts.",
                ));
            }
            if let Some(r) = &a.annual_rate {
                let r = parse_decimal(r)?;
                if r < Decimal::ZERO || r > Decimal::ONE || a.kind != "savings" {
                    return Err(invalid("Savings annual rate must be 0–1."));
                }
            }
            for d in [&a.start_date, &a.maturity_date, &a.interest_date]
                .into_iter()
                .flatten()
            {
                cashflow::date(d)?;
            }
            if a.start_date
                .as_ref()
                .zip(a.maturity_date.as_ref())
                .is_some_and(|(s, e)| e < s)
            {
                return Err(invalid("Maturity cannot precede savings start."));
            }
            let id = if method.ends_with(".update") {
                let id = a.id.clone().ok_or_else(missing)?;
                let old = load_asset(tx, &id, false)?;
                let used:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM asset_events WHERE asset_id=?1) OR EXISTS(SELECT 1 FROM asset_values WHERE asset_id=?1)",[&id],|r|r.get(0))?;
                if used && old.unit != a.unit {
                    return Err(invalid("Unit is fixed once an asset has events or quotes. Record an explicit conversion instead."));
                }
                id
            } else {
                if a.id.is_some() {
                    return Err(invalid("New assets cannot supply an ID."));
                }
                storage::new_epoch()?
            };
            a.id = Some(id.clone());
            tx.execute("INSERT INTO assets(id,payload) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",sql![id,serde_json::to_string(&a).unwrap()])?;
            json!({"id":id})
        }
        "finance.assets.archive" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct P {
                id: String,
                archived: bool,
            }
            let p: P = params(input)?;
            load_asset(tx, &p.id, false)?;
            tx.execute(
                "UPDATE assets SET archived=?2 WHERE id=?1",
                sql![p.id, p.archived],
            )?;
            json!({"id":p.id,"archived":p.archived})
        }
        "finance.assets.value" => {
            let mut q: Quote = params(input)?;
            actual(&q.date)?;
            let a = load_asset(tx, &q.asset_id, true)?;
            if q.unit.as_ref().is_some_and(|u| *u != a.unit) {
                return Err(invalid("Quote unit must match the asset unit."));
            }
            q.unit = Some(a.unit);
            if q.currency != "VND" && q.fx_source.trim().is_empty() {
                q.fx_source = "Manual".into();
            }
            let n = parse_decimal(&q.price)?;
            if n < Decimal::ZERO {
                return Err(invalid("Valuation price cannot be negative."));
            }
            fx(&q.currency, q.fx.as_deref())?;
            text(&q.source, 200, true)?;
            text(&q.fx_source, 200, false)?;
            let meta = storage::metadata(tx)?;
            if meta.market_revision == storage::MAX_REVISION {
                return Err(invalid("Market revision limit reached."));
            }
            tx.execute(
                "INSERT INTO asset_values(asset_id,business_date,payload) VALUES(?1,?2,?3)",
                sql![q.asset_id, q.date, serde_json::to_string(&q).unwrap()],
            )?;
            tx.execute(
                "UPDATE finance_meta SET market_revision=market_revision+1 WHERE id=1",
                [],
            )?;
            tx.execute(
                "UPDATE market_mappings SET manual_override=1 WHERE asset_id=?1",
                [&q.asset_id],
            )?;
            json!({"assetId":q.asset_id,"date":q.date})
        }
        "finance.trades.create" | "finance.trades.update" | "finance.trades.void" => {
            trade_write(tx, method, input, false)?
        }
        _ => {
            return Err(FinanceError::new(
                "unsupported",
                "This Portfolio mutation is unavailable.",
            ))
        }
    };
    validate(tx, before)?;
    Ok(result)
}

fn snapshot_key(c: &Connection, at: &str, scope: &Value) -> Result<Value, FinanceError> {
    let m = storage::metadata(c)?;
    Ok(
        json!({"databaseEpoch":m.database_epoch,"financeRevision":m.finance_revision,"marketRevision":m.market_revision,"formulaVersion":5,"valuationAsOf":at,"businessCutoff":at,"timezone":"Asia/Ho_Chi_Minh","scopeHash":token(c,scope)?}),
    )
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Filter {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    query: String,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    asset_id: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    history: bool,
    #[serde(default)]
    include_archived: bool,
    #[serde(default)]
    offset: u32,
    #[serde(default = "limit")]
    limit: u32,
    #[serde(default)]
    fields: Vec<String>,
}
fn page(mut items: Vec<Value>, f: &Filter) -> Result<Value, FinanceError> {
    if !(1..=100).contains(&f.limit) {
        return Err(invalid("Page limit must be 1–100."));
    }
    let total = items.len();
    items = items
        .into_iter()
        .skip(f.offset as usize)
        .take(f.limit as usize)
        .collect();
    if !f.fields.is_empty() {
        for item in &mut items {
            let mut v = json!({});
            for k in &f.fields {
                v[k] = item
                    .get(k)
                    .ok_or_else(|| invalid("Unknown projected field."))?
                    .clone();
            }
            *item = v;
        }
    }
    let next = f.offset as usize + items.len();
    Ok(json!({"items":items,"total":total,"nextOffset":if next<total{Some(next)}else{None}}))
}
fn trades(c: &Connection, f: &Filter) -> Result<Value, FinanceError> {
    let mut q=c.prepare("SELECT e.id,e.business_date,e.kind,e.payload,e.created_at,e.audit_reason,e.reversal_of,e.replacement_of,EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id),e.account_id FROM events e WHERE e.id IN(SELECT event_id FROM asset_events) OR e.reversal_of IN(SELECT event_id FROM asset_events) ORDER BY e.business_date DESC,e.sequence DESC")?;
    let mut out = vec![];
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let date: String = r.get(1)?;
        let kind: String = r.get(2)?;
        let raw: String = r.get(3)?;
        let v: Value =
            serde_json::from_str(&raw).map_err(|_| invalid("Invalid investment history."))?;
        let reversed: bool = r.get(8)?;
        if f.id
            .as_ref()
            .is_some_and(|id| r.get::<_, String>(0).ok().as_ref() != Some(id))
            || (!f.history && (reversed || kind == "reversal"))
            || f.as_of.as_ref().is_some_and(|d| date > *d)
            || f.from.as_ref().is_some_and(|d| date < *d)
            || f.to.as_ref().is_some_and(|d| date > *d)
            || f.asset_id.as_ref().is_some_and(|id| v["assetId"] != *id)
            || f.kind.as_ref().is_some_and(|k| v["kind"] != *k)
            || f.account_id
                .as_ref()
                .is_some_and(|a| r.get::<_, String>(9).ok().as_ref() != Some(a))
        {
            continue;
        }
        out.push(json!({"id":r.get::<_,String>(0)?,"date":date,"kind":if kind=="reversal"{"reversal"}else{v["kind"].as_str().unwrap_or("")},"entry":v,"createdAt":r.get::<_,String>(4)?,"reason":r.get::<_,Option<String>>(5)?,"reversalOf":r.get::<_,Option<String>>(6)?,"replacementOf":r.get::<_,Option<String>>(7)?,"status":if reversed{"reversed"}else{"active"}}));
    }
    page(out, f)
}
pub fn query(c: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    if method == "finance.trades.preview" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            method: String,
            params: Value,
        }
        let p: P = params(input)?;
        if ![
            "finance.trades.update",
            "finance.trades.void",
            "finance.trades.create",
        ]
        .contains(&p.method.as_str())
        {
            return Err(invalid("Invalid preview operation."));
        }
        let before = value_portfolio(c, &cashflow::today())?;
        c.execute_batch("SAVEPOINT portfolio_preview")?;
        let result = (|| {
            let sequence = max_sequence(c)?;
            trade_write(c, &p.method, p.params.clone(), true)?;
            validate(c, sequence)?;
            let after = value_portfolio(c, &cashflow::today())?;
            Ok::<_, FinanceError>(after)
        })();
        c.execute_batch("ROLLBACK TO portfolio_preview; RELEASE portfolio_preview")?;
        let after = result?;
        return Ok(
            json!({"before":before,"after":after,"previewToken":token(c,&json!([p.method,p.params]))?}),
        );
    }

    let f: Filter = params(input.clone())?;
    for d in [&f.as_of, &f.from, &f.to].into_iter().flatten() {
        cashflow::date(d)?;
    }
    if f.from
        .as_ref()
        .zip(f.to.as_ref())
        .is_some_and(|(a, b)| a > b)
    {
        return Err(invalid("Start date must precede end date."));
    }
    let at = f.as_of.clone().unwrap_or_else(cashflow::today);
    match method {
        "finance.assets.list" => page(
            catalog(c)?
                .into_iter()
                .filter(|a| f.include_archived || a["archived"] != true)
                .filter(|a| f.id.as_ref().is_none_or(|id| a["id"] == *id))
                .filter(|a| f.kind.as_ref().is_none_or(|kind| a["kind"] == *kind))
                .filter(|a| {
                    a["name"]
                        .as_str()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&f.query.to_lowercase())
                })
                .collect(),
            &f,
        ),
        "finance.trades.list" => trades(c, &f),
        "finance.trades.get" => {
            if f.id.is_none() {
                return Err(invalid("Investment event ID is required."));
            }
            let mut f = f;
            f.history = true;
            trades(c, &f)?["items"]
                .as_array()
                .and_then(|items| items.first())
                .cloned()
                .ok_or_else(missing)
        }
        "finance.trades.export" => {
            let mut items = vec![];
            let mut f = f;
            f.limit = 100;
            f.offset = 0;
            f.history = true;
            loop {
                let page = trades(c, &f)?;
                items.extend(page["items"].as_array().unwrap().clone());
                match page["nextOffset"].as_u64() {
                    Some(n) => f.offset = n as u32,
                    None => break,
                }
            }
            Ok(json!({"items":items,"snapshotKey":snapshot_key(c,&at,&input)?}))
        }
        "finance.portfolio.snapshots" => {
            let mut q =
                c.prepare("SELECT payload FROM valuation_snapshots ORDER BY sequence DESC")?;
            let mut out = vec![];
            for s in q.query_map([], |r| r.get::<_, String>(0))? {
                let v: Value =
                    serde_json::from_str(&s?).map_err(|_| invalid("Invalid snapshot."))?;
                let d = v["asOf"]
                    .as_str()
                    .ok_or_else(|| invalid("Invalid snapshot date."))?;
                if f.from.as_ref().is_none_or(|x| d >= x.as_str())
                    && f.to.as_ref().is_none_or(|x| d <= x.as_str())
                {
                    out.push(v);
                }
            }
            page(out, &f)
        }
        "finance.portfolio.get" => {
            let mut v = value_portfolio(c, &at)?;
            v["transactions"] = trades(c, &f)?;
            for (table, key) in [("accounts", "accounts"), ("categories", "categories")] {
                let mut q = c.prepare(&format!(
                    "SELECT id,name,archived FROM {table} ORDER BY name,id"
                ))?;
                let items=q.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"archived":r.get::<_,bool>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
                v[key] = json!(items);
            }
            let from = f.from.as_deref().unwrap_or(&at);
            let to = f.to.as_deref().unwrap_or(&at).min(&at);
            let mut dates = BTreeSet::<String>::new();
            let mut q=c.prepare("SELECT business_date FROM events UNION SELECT business_date FROM asset_values ORDER BY 1")?;
            for d in q.query_map([], |r| r.get::<_, String>(0))? {
                let d = d?;
                if d.as_str() >= from && d.as_str() <= to {
                    dates.insert(d);
                }
            }
            let first:Option<String>=c.query_row("SELECT min(business_date) FROM (SELECT business_date FROM events UNION SELECT business_date FROM asset_values)",[],|r|r.get(0))?;
            if from <= to && first.as_ref().is_some_and(|d| d.as_str() <= to) {
                if first.as_ref().is_some_and(|d| d.as_str() <= from) {
                    dates.insert(from.into());
                }
                dates.insert(to.into());
            }
            let mut history = vec![];
            for d in dates {
                let h = value_portfolio(c, &d)?;
                history.push(json!({"date":d,"recordedAssets":h["summary"]["recordedAssets"],"marketValue":h["summary"]["marketValue"],"cash":h["summary"]["cash"],"contributions":h["summary"]["contributions"],"totalStatus":h["summary"]["totalStatus"],"carryForwardCount":h["summary"]["carryForwardCount"],"oldestQuoteDate":h["summary"]["oldestQuoteDate"],"netInvestmentFunding":h["summary"]["netInvestmentFunding"]}));
            }
            v["history"] = json!(history);
            v["snapshotKey"] = snapshot_key(c, &at, &input)?;
            Ok(v)
        }
        _ => Err(FinanceError::new(
            "unsupported",
            "This Portfolio query is unavailable.",
        )),
    }
}
