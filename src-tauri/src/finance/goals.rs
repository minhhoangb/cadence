use super::{
    cashflow::{self, date, money_string},
    ledger,
    money::{parse_decimal, parse_money, round_money},
    params, FinanceError,
};
use chrono::{Datelike, Months, NaiveDate};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use rust_decimal::{Decimal, MathematicalOps};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn overflow() -> FinanceError {
    FinanceError::invalid("The simulation exceeds supported decimal or VND precision. Reduce the amounts, rates or horizon.")
}
fn add(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_add(b).ok_or_else(overflow)
}
fn mul(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_mul(b).ok_or_else(overflow)
}
fn div(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_div(b).ok_or_else(overflow)
}
fn pow(a: Decimal, b: Decimal) -> Result<Decimal, FinanceError> {
    a.checked_powd(b).ok_or_else(overflow)
}
fn dec(value: Decimal) -> String {
    value.round_dp(18).normalize().to_string()
}
fn money(value: Decimal) -> Result<String, FinanceError> {
    Ok(round_money(value)?.to_string())
}
fn nonnegative(value: &str) -> Result<i64, FinanceError> {
    let n = parse_money(value)?;
    if n < 0 {
        return Err(FinanceError::invalid("Amount cannot be negative."));
    }
    Ok(n)
}
fn default_inflation() -> String {
    "0.045".into()
}
fn default_withdrawal() -> String {
    "0.04".into()
}
fn zero() -> String {
    "0".into()
}
fn default_return() -> String {
    "0.1".into()
}
fn anniversary(d: NaiveDate, year: i32) -> Result<NaiveDate, FinanceError> {
    NaiveDate::from_ymd_opt(year, d.month(), d.day())
        .or_else(|| NaiveDate::from_ymd_opt(year, d.month(), 28))
        .ok_or_else(|| FinanceError::invalid("Target date is outside the supported calendar."))
}
// Whole anniversaries stay exact; the remaining fraction uses that anniversary year's actual days.
fn years_between(start: NaiveDate, end: NaiveDate) -> Result<Decimal, FinanceError> {
    if end < start {
        return Err(FinanceError::invalid(
            "Date precedes the spending baseline.",
        ));
    }
    let mut years = end.year() - start.year();
    let mut anchor = anniversary(start, start.year() + years)?;
    if anchor > end {
        years -= 1;
        anchor = anniversary(start, start.year() + years)?;
    }
    let next = anniversary(start, start.year() + years + 1)?;
    add(
        Decimal::from(years),
        div(
            Decimal::from((end - anchor).num_days()),
            Decimal::from((next - anchor).num_days()),
        )?,
    )
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GoalInput {
    monthly_spending: String,
    baseline_date: String,
    #[serde(default)]
    target_date: Option<String>,
    #[serde(default)]
    target_year: Option<i32>,
    #[serde(default)]
    horizon_years: Option<i32>,
    #[serde(default = "default_inflation")]
    inflation: String,
    #[serde(default = "default_withdrawal")]
    withdrawal_rate: String,
    #[serde(default = "default_return")]
    expected_return: String,
    #[serde(default = "zero")]
    monthly_contribution: String,
    #[serde(default)]
    eligible_account_ids: Option<Vec<String>>,
    #[serde(default)]
    onboarding_step: Option<u8>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Goal {
    monthly_spending: String,
    baseline_date: String,
    target_date: String,
    target_mode: String,
    inflation: String,
    withdrawal_rate: String,
    expected_return: String,
    monthly_contribution: String,
    eligible_account_ids: Option<Vec<String>>,
}
fn validate_goal(c: &Connection, input: GoalInput) -> Result<Goal, FinanceError> {
    nonnegative(&input.monthly_spending)?;
    nonnegative(&input.monthly_contribution)?;
    let baseline = date(&input.baseline_date)?;
    if input.baseline_date > cashflow::today() {
        return Err(FinanceError::invalid(
            "Spending baseline cannot be in the future.",
        ));
    }
    if [
        input.target_date.is_some(),
        input.target_year.is_some(),
        input.horizon_years.is_some(),
    ]
    .into_iter()
    .filter(|v| *v)
    .count()
        != 1
    {
        return Err(FinanceError::invalid(
            "Choose one target date, target year or horizon.",
        ));
    }
    let (target, mode) = if let Some(d) = input.target_date {
        (date(&d)?, "date")
    } else if let Some(y) = input.target_year {
        (date(&format!("{y:04}-12-31"))?, "year")
    } else {
        let n = input.horizon_years.unwrap();
        if !(1..=100).contains(&n) {
            return Err(FinanceError::invalid(
                "Simulation horizon must be 1–100 years.",
            ));
        }
        (anniversary(baseline, baseline.year() + n)?, "horizon")
    };
    if target <= baseline || years_between(baseline, target)? > Decimal::from(100) {
        return Err(FinanceError::invalid(
            "Target must follow the baseline and be within 100 years.",
        ));
    }
    for (name, raw, min, max) in [
        (
            "inflation",
            &input.inflation,
            Decimal::new(-99, 2),
            Decimal::ONE,
        ),
        (
            "withdrawal rate",
            &input.withdrawal_rate,
            Decimal::ZERO,
            Decimal::ONE,
        ),
        (
            "expected return",
            &input.expected_return,
            Decimal::NEGATIVE_ONE,
            Decimal::from(10),
        ),
    ] {
        let n = parse_decimal(raw)?;
        if n < min || n > max || (name != "inflation" && n == min) {
            return Err(FinanceError::invalid("Inflation must be -99%–100%, withdrawal >0%–100%, and expected return >-100%–1000%."));
        }
    }
    if let Some(ids) = &input.eligible_account_ids {
        let mut seen = BTreeSet::new();
        for id in ids {
            if !seen.insert(id)
                || !c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1)",
                    [id],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(FinanceError::invalid(
                    "Choose unique existing FI cash accounts.",
                ));
            }
        }
    }
    Ok(Goal {
        monthly_spending: input.monthly_spending,
        baseline_date: input.baseline_date,
        target_date: target.to_string(),
        target_mode: mode.into(),
        inflation: input.inflation,
        withdrawal_rate: input.withdrawal_rate,
        expected_return: input.expected_return,
        monthly_contribution: input.monthly_contribution,
        eligible_account_ids: input.eligible_account_ids,
    })
}
pub(super) fn validate_archive(c: &Connection) -> Result<(), FinanceError> {
    let mut q = c.prepare("SELECT baseline_date,goal FROM goal_versions")?;
    for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (baseline, raw) = row?;
        let mut g: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|_| FinanceError::invalid("Invalid archived goal."))?;
        if g["baselineDate"] != baseline
            || !matches!(g["targetMode"].as_str(), Some("date" | "year" | "horizon"))
        {
            return Err(FinanceError::invalid("Invalid archived goal identity."));
        }
        g.as_object_mut()
            .ok_or_else(|| FinanceError::invalid("Invalid archived goal."))?
            .remove("targetMode");
        validate_goal(c, params(g)?)?;
    }
    Ok(())
}
fn load_goal(c: &Connection, cutoff: &str) -> Result<Option<(i64, Goal)>, FinanceError> {
    let raw:Option<(i64,String)>=c.query_row("SELECT version,goal FROM goal_versions WHERE baseline_date<=?1 ORDER BY baseline_date DESC,version DESC LIMIT 1",[cutoff],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    raw.map(|(v, s)| {
        Ok((
            v,
            serde_json::from_str(&s)
                .map_err(|_| FinanceError::new("data_corrupt", "A saved FI goal is invalid."))?,
        ))
    })
    .transpose()
}
pub(super) fn compute_fi(
    goal: &Goal,
    at_date: &str,
    eligible_net_assets: i64,
) -> Result<Value, FinanceError> {
    let baseline = date(&goal.baseline_date)?;
    let at = date(at_date)?;
    let target = date(&goal.target_date)?;
    let annual = add(Decimal::ONE, parse_decimal(&goal.inflation)?)?;
    let base_target = div(
        mul(
            Decimal::from(parse_money(&goal.monthly_spending)?),
            Decimal::from(12),
        )?,
        parse_decimal(&goal.withdrawal_rate)?,
    )?;
    let today_target = mul(base_target, pow(annual, years_between(baseline, at)?)?)?;
    let future_target = mul(base_target, pow(annual, years_between(baseline, target)?)?)?;
    let progress = if today_target.is_zero() {
        None
    } else {
        Some(div(Decimal::from(eligible_net_assets), today_target)?)
    };
    Ok(
        json!({"todayTarget":money(today_target)?,"futureTarget":money(future_target)?,"monthlySpending":money(div(mul(today_target,parse_decimal(&goal.withdrawal_rate)?)?,Decimal::from(12))?)?,"baselineDate":goal.baseline_date,"targetDate":goal.target_date,"targetMode":goal.target_mode,"eligibleNetAssets":eligible_net_assets.to_string(),"progress":progress.map(dec),"displayProgress":progress.map(|p|dec(p.clamp(Decimal::ZERO,Decimal::ONE))),"shortfall":money(add(today_target,-Decimal::from(eligible_net_assets))?.max(Decimal::ZERO))?,"overdue":at>target,"assumptions":{"inflation":goal.inflation,"withdrawalRate":goal.withdrawal_rate,"expectedReturn":goal.expected_return,"monthlyContribution":goal.monthly_contribution},"formula":"Spending × 12 ÷ withdrawal rate; inflate from baseline to each valuation date. Progress compares assets and target at the same date."}),
    )
}
pub(super) fn project_fi(goal: &Goal, at_date: &str, eligible: i64) -> Result<Value, FinanceError> {
    let start = date(at_date)?;
    let target = date(&goal.target_date)?;
    let annual = add(Decimal::ONE, parse_decimal(&goal.expected_return)?)?;
    let growth = pow(annual, div(Decimal::ONE, Decimal::from(12))?)?;
    let mut portfolio = Decimal::from(eligible);
    let contribution = Decimal::from(parse_money(&goal.monthly_contribution)?);
    let mut factor = Decimal::ONE;
    let mut annuity = Decimal::ZERO;
    let mut points = vec![];
    let mut previous = start;
    let mut months = 0;
    let fi = compute_fi(goal, at_date, eligible)?;
    let withdrawal = parse_decimal(&goal.withdrawal_rate)?;
    let point = |d: NaiveDate, p: Decimal| -> Result<Value, FinanceError> {
        let spend = mul(
            Decimal::from(parse_money(&goal.monthly_spending)?),
            pow(
                add(Decimal::ONE, parse_decimal(&goal.inflation)?)?,
                years_between(date(&goal.baseline_date)?, d)?,
            )?,
        )?;
        Ok(
            json!({"date":d.to_string(),"portfolio":money(p)?,"projectedSpending":money(spend)?,"withdrawalCapacity":money(div(mul(p,withdrawal)?,Decimal::from(12))?)?}),
        )
    };
    points.push(point(start, portfolio)?);
    if target > start {
        for n in 1..=1200 {
            let next = start
                .checked_add_months(Months::new(n))
                .ok_or_else(overflow)?;
            if next > target {
                break;
            }
            portfolio = add(mul(portfolio, growth)?, contribution)?;
            factor = mul(factor, growth)?;
            annuity = add(mul(annuity, growth)?, Decimal::ONE)?;
            points.push(point(next, portfolio)?);
            previous = next;
            months = n;
        }
        if previous < target {
            let next = start
                .checked_add_months(Months::new(months + 1))
                .ok_or_else(overflow)?;
            let fraction = div(
                Decimal::from((target - previous).num_days()),
                Decimal::from((next - previous).num_days()),
            )?;
            let partial = pow(growth, fraction)?;
            portfolio = mul(portfolio, partial)?;
            factor = mul(factor, partial)?;
            annuity = mul(annuity, partial)?;
            points.push(point(target, portfolio)?);
        }
    }
    let future = Decimal::from(parse_money(fi["futureTarget"].as_str().unwrap())?);
    let needed = add(future, -mul(Decimal::from(eligible), factor)?)?;
    let required = if needed <= Decimal::ZERO {
        Some("0".into())
    } else if annuity.is_zero() {
        None
    } else {
        Some(money(div(needed, annuity)?.ceil())?)
    };
    Ok(
        json!({"months":months,"points":points,"requiredMonthlyContribution":required,"status":if target<start{"overdue"}else if portfolio>=future{"projected_to_reach"}else if annuity.is_zero(){"no_contribution_periods"}else{"contribution_gap"},"assumptionOnly":true,"contributionTiming":"end_of_month","monthlyReturn":dec(add(growth,-Decimal::ONE)?)}),
    )
}

fn eligible_cash(c: &Connection, goal: &Goal, cutoff: &str) -> Result<i64, FinanceError> {
    let mut stmt = c.prepare("SELECT id FROM accounts")?;
    let mut total = 0i128;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let id = row?;
        if goal
            .eligible_account_ids
            .as_ref()
            .is_none_or(|ids| ids.contains(&id))
        {
            total += i128::from(ledger::balance(c, &id, cutoff)?);
        }
    }
    Ok(parse_money(&money_string(total)?)?)
}
pub(super) fn settings(c: &Connection) -> Result<Value, FinanceError> {
    let (name, birth, fx): (String, Option<i32>, Option<String>) = c.query_row(
        "SELECT display_name,birth_year,manual_usd_vnd FROM finance_settings WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (step, status, draft): (u8, String, String) = c.query_row(
        "SELECT step,status,draft FROM finance_onboarding WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let goal = load_goal(c, &cashflow::today())?;
    Ok(
        json!({"displayName":name,"birthYear":birth,"manualUsdVnd":fx,"fxSource":if fx.is_some(){"manual"}else{"unconfigured"},"goal":goal.as_ref().map(|(_,g)|g),"goalVersion":goal.as_ref().map(|(v,_)|v),"onboarding":{"step":step,"status":status,"draft":serde_json::from_str::<Value>(&draft).map_err(|_|FinanceError::new("data_corrupt","Onboarding draft is invalid."))?}}),
    )
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    display_name: String,
    #[serde(default)]
    birth_year: Option<i32>,
    #[serde(default)]
    manual_usd_vnd: Option<String>,
}
#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    monthly_spending: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    horizon_years: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inflation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    withdrawal_rate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    baseline_date: Option<String>,
}
pub(super) fn mutate(
    tx: &Transaction<'_>,
    method: &str,
    input: Value,
) -> Result<Value, FinanceError> {
    match method {
        "finance.goals.save" => {
            let p: GoalInput = params(input)?;
            let step = p.onboarding_step;
            if step.is_some_and(|s| s != 3) {
                return Err(FinanceError::invalid(
                    "Saving a setup goal advances to the assets step.",
                ));
            }
            let goal = validate_goal(tx, p)?;
            let last: Option<String> =
                tx.query_row("SELECT max(baseline_date) FROM goal_versions", [], |r| {
                    r.get(0)
                })?;
            if last.is_some_and(|d| d > goal.baseline_date) {
                return Err(FinanceError::invalid(
                    "A new baseline cannot precede the latest saved baseline.",
                ));
            }
            compute_fi(&goal, &goal.baseline_date, 0)?;
            project_fi(&goal, &goal.baseline_date, 0)?;
            tx.execute(
                "INSERT INTO goal_versions(baseline_date,goal) VALUES(?1,?2)",
                sql![
                    goal.baseline_date,
                    serde_json::to_string(&goal).map_err(|_| overflow())?
                ],
            )?;
            if step.is_some() {
                tx.execute(
                    "UPDATE finance_onboarding SET step=3,status='in_progress' WHERE id=1",
                    [],
                )?;
            }
            Ok(json!({"goal":goal,"version":tx.last_insert_rowid()}))
        }
        "finance.settings.update" => {
            let p: Profile = params(input.clone())?;
            let name = p.display_name.trim();
            if name.chars().count() > 200 || name.chars().any(|c| c.is_control()) {
                return Err(FinanceError::invalid(
                    "Display name must be at most 200 characters without control characters.",
                ));
            }
            if p.birth_year
                .is_some_and(|y| y < 1 || y > date(&cashflow::today()).unwrap().year())
            {
                return Err(FinanceError::invalid(
                    "Year of birth must be a valid year up to this year.",
                ));
            }
            if let Some(fx) = &p.manual_usd_vnd {
                if parse_decimal(fx)? <= Decimal::ZERO {
                    return Err(FinanceError::invalid("Manual USD/VND must be positive."));
                }
            }
            tx.execute(
                "UPDATE finance_settings SET display_name=?1 WHERE id=1",
                [name],
            )?;
            if input.get("birthYear").is_some() {
                tx.execute(
                    "UPDATE finance_settings SET birth_year=?1 WHERE id=1",
                    [p.birth_year],
                )?;
            }
            if input.get("manualUsdVnd").is_some() {
                tx.execute(
                    "UPDATE finance_settings SET manual_usd_vnd=?1 WHERE id=1",
                    [p.manual_usd_vnd],
                )?;
            }
            settings(tx)
        }
        "finance.onboarding.save" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                step: u8,
                status: String,
                #[serde(default)]
                draft: Draft,
            }
            let p: Input = params(input)?;
            if p.step > 4 || !["in_progress", "skipped", "completed"].contains(&p.status.as_str()) {
                return Err(FinanceError::invalid(
                    "Choose a valid onboarding step and status.",
                ));
            }
            for s in [
                &p.draft.monthly_spending,
                &p.draft.horizon_years,
                &p.draft.inflation,
                &p.draft.withdrawal_rate,
                &p.draft.baseline_date,
            ]
            .into_iter()
            .flatten()
            {
                if s.len() > 200 || s.chars().any(|c| c.is_control()) {
                    return Err(FinanceError::invalid(
                        "Onboarding draft field is too long or invalid.",
                    ));
                }
            }
            tx.execute(
                "UPDATE finance_onboarding SET step=?1,status=?2,draft=?3 WHERE id=1",
                sql![
                    p.step,
                    p.status,
                    serde_json::to_string(&p.draft).map_err(|_| overflow())?
                ],
            )?;
            Ok(settings(tx)?["onboarding"].clone())
        }
        _ => Err(FinanceError::new("unsupported", "Unknown goal mutation.")),
    }
}
pub(super) fn query(c: &Connection, method: &str, input: Value) -> Result<Value, FinanceError> {
    match method {
        "finance.goals.preview" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Input {
                goal: GoalInput,
                #[serde(default)]
                as_of: Option<String>,
                #[serde(default)]
                eligible_net_assets: Option<String>,
            }
            let p: Input = params(input)?;
            let g = validate_goal(c, p.goal)?;
            let at = p.as_of.unwrap_or_else(cashflow::today);
            let assets = match p.eligible_net_assets {
                Some(n) => parse_money(&n)?,
                None => {
                    let p = super::portfolio::value_portfolio(c, &at)?;
                    if p["summary"]["missingEligibleValuations"] != 0 {
                        return Err(FinanceError::invalid(
                            "Value all eligible holdings before previewing FI progress.",
                        ));
                    }
                    parse_money(&money_string(
                        i128::from(eligible_cash(c, &g, &at)?)
                            + i128::from(parse_money(
                                p["summary"]["eligibleMarketValue"].as_str().unwrap(),
                            )?)
                            - i128::from(super::debts::total(c, &at)?),
                    )?)?
                }
            };
            Ok(json!({"fi":compute_fi(&g,&at,assets)?,"projection":project_fi(&g,&at,assets)?}))
        }
        "finance.goals.history" => {
            fn limit() -> u32 {
                20
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                #[serde(default)]
                offset: u32,
                #[serde(default = "limit")]
                limit: u32,
            }
            let p: Input = params(input)?;
            if p.limit == 0 || p.limit > 100 {
                return Err(FinanceError::invalid("Page size must be 1–100."));
            }
            let total: i64 = c.query_row("SELECT count(*) FROM goal_versions", [], |r| r.get(0))?;
            let mut stmt=c.prepare("SELECT version,goal,created_at FROM goal_versions ORDER BY version DESC LIMIT ?1 OFFSET ?2")?;
            let mut items = vec![];
            for row in stmt.query_map(sql![p.limit, p.offset], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })? {
                let (v, g, t) = row?;
                items.push(json!({"version":v,"goal":serde_json::from_str::<Value>(&g).map_err(|_|FinanceError::new("data_corrupt","A saved goal is invalid."))?,"createdAt":t}));
            }
            Ok(
                json!({"items":items,"total":total,"nextOffset":if i64::from(p.offset)+i64::from(p.limit)<total{Some(u64::from(p.offset)+u64::from(p.limit))}else{None}}),
            )
        }
        "finance.overview" => overview(c, input),
        _ => Err(FinanceError::new("unsupported", "Unknown goal query.")),
    }
}

fn savings_rate(income: i128, expense: i128) -> Result<Option<String>, FinanceError> {
    if income <= 0 {
        return Ok(None);
    }
    let income = parse_money(&money_string(income)?)?;
    let expense = parse_money(&money_string(expense)?)?;
    Ok(Some(dec(div(
        add(Decimal::from(income), -Decimal::from(expense))?,
        Decimal::from(income),
    )?)))
}
fn overview(c: &Connection, input: Value) -> Result<Value, FinanceError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        #[serde(default)]
        as_of: Option<String>,
        #[serde(default)]
        from: Option<String>,
        #[serde(default)]
        to: Option<String>,
    }
    let p: Input = params(input)?;
    let at = p.as_of.unwrap_or_else(cashflow::today);
    let day = date(&at)?;
    let from = p.from.unwrap_or_else(|| format!("{}-01", &at[..7]));
    let to = p.to.unwrap_or_else(|| at.clone());
    date(&from)?;
    date(&to)?;
    if from > to {
        return Err(FinanceError::invalid("Start date must precede end date."));
    }
    let mut result = cashflow::query(
        c,
        "finance.overview",
        json!({"asOf":at,"from":from,"to":to}),
    )?;
    let mut groups: BTreeMap<String, i128> = [
        ("active".into(), 0),
        ("scalable".into(), 0),
        ("passive".into(), 0),
    ]
    .into();
    // History uses only real journal months, including reversals; projections never enter this map.
    let history_start = day
        .checked_sub_months(Months::new(11))
        .filter(|d| d.year() > 0)
        .unwrap_or(NaiveDate::from_ymd_opt(1, 1, 1).unwrap())
        .with_day(1)
        .unwrap()
        .to_string();
    let mut history: BTreeMap<String, (i128, i128, i128, i128)> = BTreeMap::new();
    let mut cash_before = 0i128;
    let mut stmt=c.prepare("SELECT e.business_date,p.ledger_account,p.cash_account_id,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE e.business_date<=?1 ORDER BY e.business_date,e.sequence")?;
    let mut rows = stmt.query([&at])?;
    while let Some(r) = rows.next()? {
        let d: String = r.get(0)?;
        let key: String = r.get(1)?;
        let cash: Option<String> = r.get(2)?;
        let n = i128::from(r.get::<_, i64>(3)?);
        if d >= from && d <= to {
            if let Some(group) = key.strip_prefix("income:") {
                if let Some(total) = groups.get_mut(group) {
                    *total -= n;
                }
            }
        }
        if d < history_start {
            if cash.is_some() {
                cash_before += n;
            }
            continue;
        }
        let h = history.entry(d[..7].into()).or_default();
        if cash.is_some() {
            h.2 += n;
        } else if key.starts_with("income:") {
            h.0 -= n;
            if key == "income:passive" {
                h.3 -= n;
            }
        } else if key.starts_with("expense:") {
            h.1 += n;
        }
    }
    let mut quote_months = c.prepare("SELECT DISTINCT substr(business_date,1,7) FROM asset_values WHERE business_date>=?1 AND business_date<=?2")?;
    for month in quote_months.query_map(sql![history_start, at], |r| r.get::<_, String>(0))? {
        history.entry(month?).or_default();
    }
    let mut actual = vec![];
    for (month, (income, expense, cash, passive)) in history {
        cash_before += cash;
        let month_end = date(&format!("{month}-01"))?
            .checked_add_months(Months::new(1))
            .and_then(|d| d.pred_opt())
            .unwrap_or(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap())
            .to_string();
        let cutoff = month_end.as_str().min(at.as_str());
        let valuation = super::portfolio::value_portfolio(c, cutoff)?;
        actual.push(json!({"month":month,"income":money_string(income)?,"expense":money_string(expense)?,"recordedCash":money_string(cash_before)?,"passiveIncome":money_string(passive)?,"recordedAssets":valuation["summary"]["recordedAssets"],"totalDebt":valuation["summary"]["totalDebt"],"recordedNetWorth":valuation["summary"]["recordedNetWorth"],"totalStatus":valuation["summary"]["totalStatus"],"valuationAsOf":cutoff}));
    }
    let income = parse_money(result["summary"]["income"].as_str().unwrap())?;
    let expense = parse_money(result["summary"]["expense"].as_str().unwrap())?;
    let mut account_stmt = c.prepare("SELECT id,name FROM accounts ORDER BY id")?;
    let mut alerts = vec![];
    let mut unverified = 0;
    for row in
        account_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
    {
        let (id, name) = row?;
        let reconciled:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM events e WHERE account_id=?1 AND kind IN ('opening','adjustment') AND business_date<=?2 AND NOT EXISTS(SELECT 1 FROM events r WHERE r.reversal_of=e.id))",sql![id,at],|r|r.get(0))?;
        if !reconciled {
            unverified += 1;
            alerts.push(json!({"kind":"tracked_balance","accountId":id,"message":format!("{name}: add an opening balance or reconcile.")}));
        }
        if ledger::balance(c, &id, &at)? < 0 {
            alerts.push(json!({"kind":"negative_cash","accountId":id,"message":format!("{name}: recorded cash is negative.")}));
        }
    }
    let settings = settings(c)?;
    let goal = load_goal(c, &at)?;
    result["fi"] = Value::Null;
    result["projection"] = Value::Null;
    let portfolio = super::portfolio::value_portfolio(c, &at)?;
    if let Some((version, g)) = goal {
        let eligible = (|| {
            let total = i128::from(eligible_cash(c, &g, &at)?)
                + i128::from(parse_money(
                    portfolio["summary"]["eligibleMarketValue"]
                        .as_str()
                        .unwrap(),
                )?)
                - i128::from(super::debts::total(c, &at)?);
            parse_money(&money_string(total)?)
        })();
        if portfolio["summary"]["missingEligibleValuations"] == 0 {
            match eligible {
                Ok(eligible) => {
                    match compute_fi(&g, &at, eligible) {
                        Ok(fi) => {
                            result["fi"] = fi;
                            result["fi"]["goalVersion"] = json!(version);
                        }
                        Err(error) => result["fiError"] = json!(error),
                    }
                    match project_fi(&g, &at, eligible) {
                        Ok(projection) => result["projection"] = projection,
                        Err(error) => result["projectionError"] = json!(error),
                    }
                }
                Err(error) => {
                    result["fiError"] = json!(error);
                    result["projectionError"] = json!(error);
                }
            }
        }
    }
    if portfolio["summary"]["missingEligibleValuations"] != 0 {
        result["fiError"] = json!({"code":"incomplete_valuation","message":"Value all eligible holdings to calculate FI progress and projection."});
    }
    result["metrics"] = json!({"savingsRate":savings_rate(i128::from(income),i128::from(expense))?,"savingsSurplus":money_string(i128::from(income)-i128::from(expense))?,"incomeGroups":groups.into_iter().map(|(k,v)|Ok((k,money_string(v)?))).collect::<Result<BTreeMap<_,_>,FinanceError>>()?,"moneyAvailable":null,"recordedAssets":result["summary"]["totalCash"],"recordedNetWorth":result["summary"]["totalCash"],"totalDebt":null});
    result["metrics"]["recordedAssets"] = portfolio["summary"]["recordedAssets"].clone();
    let debt = super::debts::summary(c, &at)?;
    result["metrics"]["totalDebt"] = debt["totalDebt"].clone();
    result["metrics"]["recordedNetWorth"] = json!(money_string(
        i128::from(parse_money(
            portfolio["summary"]["recordedAssets"].as_str().unwrap()
        )?) - i128::from(super::debts::total(c, &at)?)
    )?);
    if debt["overdue"] != "0" {
        alerts.push(json!({"kind":"overdue_debt","message":format!("Overdue scheduled debt payments: {} VND. Record actual payments in Debts.",debt["overdue"].as_str().unwrap())}));
    }
    if let Some(next) = debt["nextDue"].as_object() {
        alerts.push(json!({"kind":"debt_due","debtId":next["debtId"],"message":format!("Next unpaid debt installment: {} · {} VND.",next["date"].as_str().unwrap(),next["remaining"].as_str().unwrap())}));
    }
    result["debts"] = debt;
    result["portfolio"] = portfolio.clone();
    let budget = super::budget::get(c, &at[..7], &at)?;
    result["metrics"]["moneyAvailable"] = budget["summary"]["readyToAssign"].clone();
    result["budget"] = json!({"summary":budget["summary"],"asOf":budget["asOf"]});
    if budget["summary"]["readyToAssign"]
        .as_str()
        .is_some_and(|n| n.starts_with('-'))
    {
        alerts.push(json!({"kind":"overassigned_budget","message":"Budget is overassigned. Review allocations and recorded cash."}));
    }
    result["history"] = json!(actual);
    result["alerts"] = json!(alerts);
    result["settings"] = settings;
    result["range"] = json!({"from":from,"to":to});
    result["coverage"] = json!({"complete":unverified==0 && portfolio["summary"]["missingValuations"]==0,"cashBalancesVerified":unverified==0,"scope":"recorded_assets","missingDomains":[],"missingValuations":portfolio["summary"]["missingValuations"],"totalStatus":portfolio["summary"]["totalStatus"],"message":"Recorded cash + unique market assets − outstanding debt once. Asset links do not deduct debt again. Missing prices remain excluded from a labeled subtotal; unrecorded holdings, liabilities or openings are not independently verified."});
    result["snapshotKey"]["formulaVersion"] = json!(5);
    result["scope"] = json!("recorded_assets");
    Ok(result)
}
