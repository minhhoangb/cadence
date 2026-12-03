use super::{cashflow, goals, params, portfolio, storage, FinanceError};
use chrono::{Datelike, Duration, Months, NaiveDate};
use rusqlite::{params as sql, OptionalExtension, Transaction};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
};

fn period() -> String {
    "monthly".into()
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Range {
    #[serde(default = "period")]
    period: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    as_of: Option<String>,
}
fn normalized(mut r: Range) -> Result<Range, FinanceError> {
    let at = r.as_of.clone().unwrap_or_else(cashflow::today);
    let d = cashflow::date(&at)?;
    if at > cashflow::today() {
        return Err(FinanceError::invalid(
            "Report cutoff cannot be in the future.",
        ));
    }
    let from = match r.period.as_str() {
        "daily" => at.clone(),
        "weekly" => d
            .checked_sub_signed(Duration::days(i64::from(
                d.weekday().num_days_from_monday(),
            )))
            .filter(|d| d.year() > 0)
            .ok_or_else(|| FinanceError::invalid("Week starts outside the supported calendar."))?
            .to_string(),
        "monthly" => format!("{}-01", &at[..7]),
        "yearly" => format!("{}-01-01", &at[..4]),
        "custom" => r
            .from
            .clone()
            .ok_or_else(|| FinanceError::invalid("Choose a custom start date."))?,
        _ => {
            return Err(FinanceError::invalid(
                "Choose daily, weekly, monthly, yearly or custom.",
            ))
        }
    };
    let from = r.from.unwrap_or(from);
    let to = r.to.unwrap_or_else(|| at.clone());
    cashflow::date(&from)?;
    cashflow::date(&to)?;
    if from > to || to > at {
        return Err(FinanceError::invalid(
            "Report dates must satisfy from ≤ to ≤ cutoff.",
        ));
    }
    r.from = Some(from);
    r.to = Some(to);
    r.as_of = Some(at);
    Ok(r)
}
fn key(c: &Transaction<'_>, r: &Range) -> Result<Value, FinanceError> {
    let m = storage::metadata(c)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("reports", &r.period, &r.from, &r.to, &r.as_of).hash(&mut h);
    Ok(
        json!({"databaseEpoch":m.database_epoch,"financeRevision":m.finance_revision,"marketRevision":m.market_revision,"formulaVersion":7,"valuationAsOf":r.as_of,"businessCutoff":r.as_of,"timezone":"Asia/Ho_Chi_Minh","scopeHash":format!("{:016x}",h.finish())}),
    )
}
fn bucket(d: NaiveDate, p: &str) -> Result<(NaiveDate, NaiveDate), FinanceError> {
    let start = match p {
        "daily" => d,
        "weekly" => d
            .checked_sub_signed(Duration::days(i64::from(
                d.weekday().num_days_from_monday(),
            )))
            .ok_or_else(|| FinanceError::invalid("Unsupported week."))?,
        "yearly" => NaiveDate::from_ymd_opt(d.year(), 1, 1).unwrap(),
        _ => d.with_day(1).unwrap(),
    };
    let end = match p {
        "daily" => Some(d),
        "weekly" => start.checked_add_signed(Duration::days(6)),
        "yearly" => NaiveDate::from_ymd_opt(d.year(), 12, 31),
        _ => start
            .checked_add_months(Months::new(1))
            .and_then(|n| n.pred_opt()),
    }
    .unwrap_or(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap());
    Ok((start, end))
}
fn parse_saved(raw: &str) -> Result<Value, FinanceError> {
    serde_json::from_str(raw)
        .map_err(|_| FinanceError::new("data_corrupt", "A published report is damaged."))
}
pub(super) fn validate_archive(c: &rusqlite::Connection) -> Result<(), FinanceError> {
    let mut q = c.prepare(
        "SELECT id,root_id,parent_id,version,source_snapshot_key,payload FROM report_snapshots",
    )?;
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    })? {
        let (id, root, parent, version, raw, payload) = row?;
        let k = parse_saved(&raw)?;
        let report = parse_saved(&payload)?;
        let epoch = k["databaseEpoch"]
            .as_str()
            .ok_or_else(|| FinanceError::invalid("Report database epoch is missing."))?;
        if epoch.len() != 64
            || !epoch.bytes().all(|c| c.is_ascii_hexdigit())
            || k["financeRevision"]
                .as_i64()
                .is_none_or(|n| !(0..=storage::MAX_REVISION).contains(&n))
            || k["marketRevision"]
                .as_i64()
                .is_none_or(|n| !(0..=storage::MAX_REVISION).contains(&n))
            || k["formulaVersion"].as_i64().is_none_or(|n| n < 1)
            || !matches!(
                k["timezone"].as_str(),
                Some("Asia/Ho_Chi_Minh" | "Asia/Bangkok")
            )
            || k["scopeHash"]
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > 200)
            || report["snapshotKey"] != k
            || report["sourceSnapshotKey"] != k
        {
            return Err(FinanceError::invalid(
                "Report source snapshot key is invalid or inconsistent.",
            ));
        }
        for field in ["valuationAsOf", "businessCutoff"] {
            cashflow::date(
                k[field]
                    .as_str()
                    .ok_or_else(|| FinanceError::invalid("Report cutoff is missing."))?,
            )?;
        }
        let range = normalized(params(report["range"].clone())?)?;
        if range.as_of.as_deref() != k["businessCutoff"].as_str() {
            return Err(FinanceError::invalid(
                "Report range and source cutoff disagree.",
            ));
        }
        let root_exists:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM report_snapshots WHERE id=?1 AND root_id=?1 AND version=1)",[&root],|r|r.get(0))?;
        if !root_exists
            || (version == 1 && (id != root || parent.is_some()))
            || (version > 1 && parent.is_none())
        {
            return Err(FinanceError::invalid(
                "Published report version lineage is invalid.",
            ));
        }
        if let Some(parent) = parent {
            let valid:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM report_snapshots WHERE id=?1 AND root_id=?2 AND version<?3)",sql![parent,root,version],|r|r.get(0))?;
            if !valid {
                return Err(FinanceError::invalid("Published report parent is invalid."));
            }
        }
    }
    Ok(())
}
fn changed(c: &Transaction<'_>, k: &Value) -> Result<bool, FinanceError> {
    let m = storage::metadata(c)?;
    let source = k["financeRevision"]
        .as_i64()
        .ok_or_else(|| FinanceError::new("data_corrupt", "Invalid report source revision."))?;
    Ok(k["databaseEpoch"] != m.database_epoch
        || m.finance_revision < source
        || m.finance_revision > source + 1
        || k["marketRevision"] != m.market_revision
        || k["formulaVersion"] != 7)
}
fn saved(c: &Transaction<'_>, id: &str) -> Result<Value, FinanceError> {
    let row:Option<(String,i64,Option<String>,String,String)>=c.query_row("SELECT payload,version,parent_id,created_at,source_snapshot_key FROM report_snapshots WHERE id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
    let (raw, version, parent, created, k) =
        row.ok_or_else(|| FinanceError::new("not_found", "Published report was not found."))?;
    let k = parse_saved(&k)?;
    let newer = changed(c, &k)?;
    Ok(
        json!({"id":id,"version":version,"parentId":parent,"createdAt":created,"published":true,"report":parse_saved(&raw)?,"sourceSnapshotKey":k,"snapshotKey":k,"newerDataAvailable":newer,"correctionLabel":if newer{Some("Newer data or corrections are available. This published version is unchanged.")}else{None}}),
    )
}
fn live(c: &Transaction<'_>, r: &Range) -> Result<Value, FinanceError> {
    let from = r.from.as_deref().unwrap();
    let to = r.to.as_deref().unwrap();
    let at = r.as_of.as_deref().unwrap();
    let mut v = goals::query(
        c,
        "finance.overview",
        json!({"from":from,"to":to,"asOf":at}),
    )?;
    // Overview has a dashboard history window. Reports rebuild every recorded bucket in the requested range.
    let mut buckets: BTreeMap<String, (String, i128, i128)> = BTreeMap::new();
    let mut stmt=c.prepare("SELECT e.business_date,p.ledger_account,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE e.business_date>=?1 AND e.business_date<=?2 ORDER BY e.business_date,e.sequence")?;
    let mut rows = stmt.query(sql![from, to])?;
    while let Some(row) = rows.next()? {
        let d: String = row.get(0)?;
        let account: String = row.get(1)?;
        let n = i128::from(row.get::<_, i64>(2)?);
        let (start, end) = bucket(cashflow::date(&d)?, &r.period)?;
        let b = buckets
            .entry(start.to_string().max(from.into()))
            .or_insert((end.to_string().min(to.into()), 0, 0));
        if account.starts_with("income:") {
            b.1 -= n;
        } else if account.starts_with("expense:") {
            b.2 += n;
        }
    }
    let mut quote=c.prepare("SELECT DISTINCT business_date FROM asset_values WHERE business_date>=?1 AND business_date<=?2")?;
    for d in quote.query_map(sql![from, to], |r| r.get::<_, String>(0))? {
        let (start, end) = bucket(cashflow::date(&d?)?, &r.period)?;
        buckets
            .entry(start.to_string().max(from.into()))
            .or_insert((end.to_string().min(to.into()), 0, 0));
    }
    let mut history = vec![];
    for (start, (end, income, expense)) in buckets {
        let p = portfolio::value_portfolio(c, &end)?;
        history.push(json!({"from":start,"to":end,"income":cashflow::money_string(income)?,"expense":cashflow::money_string(expense)?,"savingsSurplus":cashflow::money_string(income-expense)?,"cash":p["summary"]["cash"],"recordedAssets":p["summary"]["recordedAssets"],"totalDebt":p["summary"]["totalDebt"],"recordedNetWorth":p["summary"]["recordedNetWorth"],"marketValue":p["summary"]["marketValue"],"unrealized":p["summary"]["unrealized"],"totalStatus":p["summary"]["totalStatus"],"carryForwardCount":p["summary"]["carryForwardCount"],"oldestQuoteDate":p["summary"]["oldestQuoteDate"]}));
    }
    let mut events=c.prepare("SELECT id,business_date,kind,payload,reversal_of,replacement_of FROM events WHERE business_date>=?1 AND business_date<=?2 ORDER BY business_date,sequence")?;
    let source=events.query_map(sql![from,to],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<String>>(5)?)))?.map(|r|{let(id,d,kind,raw,rev,replacement)=r?;Ok(json!({"id":id,"date":d,"kind":kind,"entry":parse_saved(&raw)?,"reversalOf":rev,"replacementOf":replacement}))}).collect::<Result<Vec<_>,FinanceError>>()?;
    let before = cashflow::date(from)?
        .pred_opt()
        .filter(|d| d.year() > 0)
        .map(|d| portfolio::value_portfolio(c, &d.to_string()))
        .transpose()?;
    let end = portfolio::value_portfolio(c, to)?;
    let mut investment = json!({"asOf":at,"cutoff":v["portfolio"]["summary"],"period":{}});
    for name in [
        "realizedNet",
        "distributions",
        "contributions",
        "feesAndTaxes",
        "investedFromCash",
        "netInvestmentFunding",
    ] {
        let a = end["summary"][name]
            .as_str()
            .unwrap()
            .parse::<i128>()
            .map_err(|_| FinanceError::invalid("Invalid investment aggregate."))?;
        let b = before
            .as_ref()
            .and_then(|v| v["summary"][name].as_str())
            .unwrap_or("0")
            .parse::<i128>()
            .map_err(|_| FinanceError::invalid("Invalid investment aggregate."))?;
        investment["period"][name] = json!(cashflow::money_string(a - b)?);
    }
    v["history"] = json!(history);
    v["sourceEvents"] = Value::Array(source);
    v["investment"] = investment;
    v["budget"] = super::budget::get(c, &at[..7], at)?;
    v["realIncome"] = super::real_income::report(c, from, to, at)?;
    v["range"] = json!({"from":from,"to":to,"asOf":at,"period":r.period});
    v["snapshotKey"] = key(c, r)?;
    v["sourceSnapshotKey"] = v["snapshotKey"].clone();
    v["published"] = json!(false);
    v["marketBrief"] = json!({"status":"unconfigured","citations":[],"message":"No cited market brief source is configured."});
    Ok(v)
}
pub fn query(c: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    match method {
        "finance.reports.get" => {
            if input.get("id").is_some() {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Id {
                    id: String,
                }
                let p: Id = params(input)?;
                return saved(c, &p.id);
            }
            let mut input = input;
            let expected = input.as_object_mut().and_then(|p| p.remove("snapshotKey"));
            let r = normalized(params(input)?)?;
            if expected
                .as_ref()
                .is_some_and(|k| key(c, &r).map(|current| current != *k).unwrap_or(true))
            {
                return Err(FinanceError::new(
                    "stale_snapshot",
                    "Refresh the whole report before using this snapshot.",
                ));
            }
            live(c, &r)
        }
        "finance.reports.list" => {
            fn limit() -> u32 {
                20
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct List {
                #[serde(default)]
                period: Option<String>,
                #[serde(default)]
                from: Option<String>,
                #[serde(default)]
                to: Option<String>,
                #[serde(default)]
                offset: u32,
                #[serde(default = "limit")]
                limit: u32,
                #[serde(default)]
                fields: Vec<String>,
            }
            let p: List = params(input)?;
            if p.period.as_ref().is_some_and(|v| {
                !["daily", "weekly", "monthly", "yearly", "custom"].contains(&v.as_str())
            }) {
                return Err(FinanceError::invalid("Unknown report period."));
            }
            for d in [&p.from, &p.to].into_iter().flatten() {
                cashflow::date(d)?;
            }
            if p.from
                .as_ref()
                .zip(p.to.as_ref())
                .is_some_and(|(a, b)| a > b)
            {
                return Err(FinanceError::invalid("Start date must precede end date."));
            }
            if p.limit == 0 || p.limit > 100 {
                return Err(FinanceError::invalid("Page size must be 1–100."));
            }
            const FILTER: &str = "(?1 IS NULL OR json_extract(payload,'$.range.period')=?1) AND (?2 IS NULL OR json_extract(payload,'$.range.to')>=?2) AND (?3 IS NULL OR json_extract(payload,'$.range.from')<=?3)";
            let total: i64 = c.query_row(
                &format!("SELECT count(*) FROM report_snapshots WHERE {FILTER}"),
                sql![p.period, p.from, p.to],
                |r| r.get(0),
            )?;
            let mut stmt=c.prepare(&format!("SELECT id FROM report_snapshots WHERE {FILTER} ORDER BY created_at DESC,rowid DESC LIMIT ?4 OFFSET ?5"))?;
            let mut items = vec![];
            for id in stmt.query_map(sql![p.period, p.from, p.to, p.limit, p.offset], |r| {
                r.get::<_, String>(0)
            })? {
                let mut v = saved(c, &id?)?;
                v["range"] = v["report"]["range"].clone();
                v.as_object_mut().unwrap().remove("report");
                if !p.fields.is_empty() {
                    let mut summary = serde_json::Map::new();
                    for f in &p.fields {
                        summary.insert(
                            f.clone(),
                            v.get(f).cloned().ok_or_else(|| {
                                FinanceError::invalid("Unknown report summary field.")
                            })?,
                        );
                    }
                    v = Value::Object(summary);
                }
                items.push(v);
            }
            Ok(
                json!({"items":items,"total":total,"nextOffset":if i64::from(p.offset)+i64::from(p.limit)<total{Some(u64::from(p.offset)+u64::from(p.limit))}else{None}}),
            )
        }
        _ => Err(FinanceError::new("unsupported", "Unknown report query.")),
    }
}
pub fn mutate(c: &Transaction<'_>, method: &str, input: Value) -> Result<Value, FinanceError> {
    if method != "finance.reports.generate" {
        return Err(FinanceError::new("unsupported", "Unknown report mutation."));
    }
    let mut input = input;
    let obj = input
        .as_object_mut()
        .ok_or_else(|| FinanceError::invalid("Invalid report parameters."))?;
    let expected = obj.remove("snapshotKey").ok_or_else(|| {
        FinanceError::invalid("Load the report and include its snapshot key before publishing.")
    })?;
    let parent = obj
        .remove("parentId")
        .map(|v| {
            v.as_str()
                .map(String::from)
                .ok_or_else(|| FinanceError::invalid("Invalid parent report ID."))
        })
        .transpose()?;
    let r = normalized(params(input)?)?;
    if key(c, &r)? != expected {
        return Err(FinanceError::new(
            "stale_snapshot",
            "Finance, market data or report scope changed. Refresh before publishing.",
        ));
    }
    let id = storage::new_epoch()?;
    let (root, version) = if let Some(parent) = &parent {
        let root: String = c
            .query_row(
                "SELECT root_id FROM report_snapshots WHERE id=?1",
                [parent],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| FinanceError::new("not_found", "Original report was not found."))?;
        let version: i64 = c.query_row(
            "SELECT max(version)+1 FROM report_snapshots WHERE root_id=?1",
            [&root],
            |r| r.get(0),
        )?;
        (root, version)
    } else {
        (id.clone(), 1)
    };
    let report = live(c, &r)?;
    c.execute("INSERT INTO report_snapshots(id,root_id,parent_id,version,source_snapshot_key,payload) VALUES(?1,?2,?3,?4,?5,?6)",sql![id,root,parent,version,expected.to_string(),report.to_string()])?;
    saved(c, &id)
}
