use super::{cashflow, money::parse_decimal, params, storage, FinanceError, FinanceService};
use rusqlite::{params as sql, Connection, OptionalExtension, Transaction};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, io::Read, time::Duration};
fn invalid() -> FinanceError {
    FinanceError::new("provider_data_invalid","The provider returned an invalid symbol, unit, timestamp or decimal. Previous quotes were kept.")
}
fn provider_decimal(v: &Value) -> Result<String, FinanceError> {
    if !v.is_number() {
        return Err(invalid());
    }
    let raw = v.to_string();
    let number = if raw.contains(['e', 'E']) {
        Decimal::from_scientific(&raw)
    } else {
        Decimal::from_str_exact(&raw)
    }
    .map_err(|_| invalid())?;
    if number <= Decimal::ZERO {
        return Err(invalid());
    }
    Ok(number.normalize().to_string())
}
pub fn decode_fx(v: &Value) -> Result<(String, String), FinanceError> {
    if v["base"] != "USD" || v["quote"] != "VND" {
        return Err(invalid());
    }
    let rate = provider_decimal(&v["rate"])?;
    if parse_decimal(&rate)? <= Decimal::ZERO {
        return Err(invalid());
    }
    let date = v["date"].as_str().ok_or_else(invalid)?;
    cashflow::date(date)?;
    if date > cashflow::today().as_str() {
        return Err(invalid());
    }
    Ok((rate, date.into()))
}
pub fn decode_crypto(
    v: &Value,
    ids: &[String],
) -> Result<Vec<(String, String, i64)>, FinanceError> {
    let mut rows = vec![];
    if !v.is_object() {
        return Err(invalid());
    }
    for id in ids {
        let q = &v[id];
        if q.is_null() {
            continue;
        }
        let Ok(rate) = provider_decimal(&q["usd"]) else {
            continue;
        };
        let Some(at) = q["last_updated_at"].as_i64() else {
            continue;
        };
        if parse_decimal(&rate)? <= Decimal::ZERO
            || at <= 0
            || at > chrono::Utc::now().timestamp() + 60
        {
            continue;
        }
        rows.push((id.clone(), rate, at));
    }
    Ok(rows)
}
#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Mapping {
    pub asset_id: String,
    pub provider: String,
    pub instrument_id: String,
    pub currency: String,
    pub unit: String,
    #[serde(default)]
    pub manual_override: bool,
}
fn mappings(c: &Connection) -> Result<Vec<Mapping>, FinanceError> {
    let mut q=c.prepare("SELECT m.asset_id,m.provider,m.instrument_id,m.currency,m.unit,m.manual_override FROM market_mappings m JOIN assets a ON a.id=m.asset_id WHERE a.archived=0 ORDER BY m.asset_id")?;
    let rows = q
        .query_map([], |r| {
            Ok(Mapping {
                asset_id: r.get(0)?,
                provider: r.get(1)?,
                instrument_id: r.get(2)?,
                currency: r.get(3)?,
                unit: r.get(4)?,
                manual_override: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
pub fn query(c: &Connection) -> Result<Value, FinanceError> {
    let auto: bool = c.query_row(
        "SELECT auto_prices FROM market_config WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    let mut q = c.prepare(
        "SELECT provider,status,next_at,last_success FROM market_status ORDER BY provider",
    )?;
    let status=q.query_map([],|r|Ok(json!({"provider":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,"nextAt":r.get::<_,i64>(2)?,"lastSuccess":r.get::<_,Option<i64>>(3)?})))?.collect::<Result<Vec<_>,_>>()?;
    let fx:Option<Value>=c.query_row("SELECT rate,source,as_of,fetched_at FROM fx_rates ORDER BY as_of DESC,fetched_at DESC,sequence DESC LIMIT 1",[],|r|Ok(json!({"rate":r.get::<_,String>(0)?,"source":r.get::<_,String>(1)?,"asOf":r.get::<_,String>(2)?,"fetchedAt":r.get::<_,i64>(3)?}))).optional()?;
    Ok(
        json!({"autoPrices":auto,"mappings":mappings(c)?,"providers":status,"fx":fx,"capabilities":[{"provider":"frankfurter","scope":"USD/VND","status":"verified_reference","source":"https://frankfurter.dev"},{"provider":"coingecko","scope":"crypto/USD","status":"keyless_verified_demo_key_unverified","source":"https://www.coingecko.com/en/api"},{"scope":"VN shares, international shares, gold, property","status":"manual"}]}),
    )
}
pub fn mutate(tx: &Transaction, method: &str, input: Value) -> Result<Value, FinanceError> {
    match method {
        "finance.market.configure" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Config {
                auto_prices: bool,
            }
            let p: Config = params(input)?;
            tx.execute(
                "UPDATE market_config SET auto_prices=?1 WHERE id=1",
                [p.auto_prices],
            )?;
            Ok(json!({"autoPrices":p.auto_prices}))
        }
        "finance.market.map" => {
            let p: Mapping = params(input)?;
            let raw: String = tx.query_row(
                "SELECT payload FROM assets WHERE id=?1 AND archived=0",
                [&p.asset_id],
                |r| r.get(0),
            )?;
            let a: Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
            if p.provider != "coingecko"
                || p.currency != "USD"
                || a["kind"] != "crypto"
                || a["unit"] != p.unit
                || p.instrument_id.is_empty()
                || p.instrument_id.len() > 100
                || !p
                    .instrument_id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return Err(invalid());
            }
            tx.execute("INSERT INTO market_mappings VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(asset_id) DO UPDATE SET provider=excluded.provider,instrument_id=excluded.instrument_id,currency=excluded.currency,unit=excluded.unit,manual_override=excluded.manual_override",sql![p.asset_id,p.provider,p.instrument_id,p.currency,p.unit,p.manual_override])?;
            Ok(json!({"assetId":p.asset_id}))
        }
        _ => Err(FinanceError::invalid("Unsupported market operation.")),
    }
}
pub fn evidence(c: &Connection, id: &str, at: &str) -> Result<Option<Value>, FinanceError> {
    Ok(c.query_row("SELECT e.provider,e.instrument_id,e.as_of,e.fetched_at,e.fx_as_of FROM asset_values v LEFT JOIN market_evidence e ON e.value_sequence=v.sequence WHERE v.asset_id=?1 AND v.business_date<=?2 ORDER BY v.business_date DESC,v.sequence DESC LIMIT 1",sql![id,at],|r|{let provider:Option<String>=r.get(0)?;Ok(provider.map(|p|json!({"provider":p,"instrumentId":r.get::<_,String>(1).unwrap_or_default(),"asOf":r.get::<_,i64>(2).unwrap_or(0),"fetchedAt":r.get::<_,i64>(3).unwrap_or(0),"fxAsOf":r.get::<_,String>(4).unwrap_or_default()})))}).optional()?.flatten())
}
pub(super) struct HttpFailure {
    pub code: &'static str,
    pub retry: i64,
}
fn fetch(url: &str, key: Option<&str>) -> Result<Value, HttpFailure> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| HttpFailure {
            code: "network_error",
            retry: 60,
        })?;
    let mut request = client.get(url);
    if let Some(key) = key {
        request = request.header("x-cg-demo-api-key", key)
    }
    let response = request.send().map_err(|_| HttpFailure {
        code: "network_error",
        retry: 60,
    })?;
    let status = response.status().as_u16();
    let retry = response
        .headers()
        .get("retry-after")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    if status != 200 {
        return Err(HttpFailure {
            code: match status {
                429 => "rate_limited",
                401 | 403 => "credential_required",
                _ => "http_error",
            },
            retry,
        });
    }
    let mut bytes = vec![];
    response
        .take(1_048_577)
        .read_to_end(&mut bytes)
        .map_err(|_| HttpFailure {
            code: "network_error",
            retry: 60,
        })?;
    if bytes.len() > 1_048_576 {
        return Err(HttpFailure {
            code: "response_too_large",
            retry: 60,
        });
    }
    serde_json::from_slice(&bytes).map_err(|_| HttpFailure {
        code: "invalid_response",
        retry: 60,
    })
}
fn due(c: &Connection, provider: &str, now: i64) -> Result<bool, FinanceError> {
    Ok(c.query_row(
        "SELECT next_at<=?1 FROM market_status WHERE provider=?2",
        sql![now, provider],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(true))
}
fn record_status(
    tx: &Transaction,
    provider: &str,
    status: &str,
    now: i64,
    retry: i64,
    success: bool,
) -> Result<(), FinanceError> {
    let failures: i64 = tx
        .query_row(
            "SELECT failures FROM market_status WHERE provider=?1",
            [provider],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let delay = if success {
        retry
    } else {
        retry.max((1i64 << (failures.min(6) as u32)).min(60) + now.rem_euclid(3))
    };
    tx.execute("INSERT INTO market_status(provider,status,failures,next_at,last_success) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(provider) DO UPDATE SET status=excluded.status,failures=excluded.failures,next_at=excluded.next_at,last_success=COALESCE(excluded.last_success,market_status.last_success)",sql![provider,status,if success{0}else{failures+1},now+delay,if success{Some(now)}else{None}])?;
    Ok(())
}
pub fn refresh(service: &FinanceService) -> Result<Value, FinanceError> {
    refresh_with(service, chrono::Utc::now().timestamp(), fetch)
}
pub fn refresh_auto(service: &FinanceService) -> Result<Value, FinanceError> {
    refresh_policy(service, chrono::Utc::now().timestamp(), fetch, true)
}
pub(super) fn refresh_with(
    service: &FinanceService,
    now: i64,
    fetch: impl FnMut(&str, Option<&str>) -> Result<Value, HttpFailure>,
) -> Result<Value, FinanceError> {
    refresh_policy(service, now, fetch, false)
}
fn refresh_policy(
    service: &FinanceService,
    now: i64,
    mut fetch: impl FnMut(&str, Option<&str>) -> Result<Value, HttpFailure>,
    require_auto: bool,
) -> Result<Value, FinanceError> {
    if require_auto {
        let db = service.database.lock().map_err(|_| invalid())?;
        let enabled: bool =
            db.connection
                .query_row("SELECT auto_prices FROM market_config", [], |r| r.get(0))?;
        if !enabled {
            return Ok(storage::envelope(
                &storage::metadata(&db.connection)?,
                json!({"updated":0}),
            ));
        }
    }
    let (epoch, map, fx_due, cg_due) = {
        let db = service.database.lock().map_err(|_| invalid())?;
        (
            storage::metadata(&db.connection)?.database_epoch,
            mappings(&db.connection)?,
            due(&db.connection, "frankfurter", now)?,
            due(&db.connection, "coingecko", now)?,
        )
    };
    let fx = if fx_due {
        Some(
            fetch("https://api.frankfurter.dev/v2/rate/usd/vnd", None).and_then(|v| {
                decode_fx(&v).map_err(|_| HttpFailure {
                    code: "invalid_response",
                    retry: 60,
                })
            }),
        )
    } else {
        None
    };
    let ids = map
        .iter()
        .filter(|m| !m.manual_override)
        .map(|m| m.instrument_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let key = service.secrets.get("coingecko")?;
    let mut quotes = vec![];
    let mut failure = None;
    if cg_due {
        for batch in ids.chunks(100) {
            if super::workers::cancelled() {
                break;
            }
            let url=format!("https://api.coingecko.com/api/v3/simple/price?ids={}&vs_currencies=usd&include_last_updated_at=true&precision=full",batch.join(","));
            match fetch(&url, key.as_deref()).and_then(|v| {
                decode_crypto(&v, batch).map_err(|_| HttpFailure {
                    code: "invalid_response",
                    retry: 60,
                })
            }) {
                Ok(q) => quotes.extend(q),
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
    }
    let mut db = service.database.lock().map_err(|_| invalid())?;
    let tx = db
        .connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if storage::metadata(&tx)?.database_epoch != epoch {
        return Err(FinanceError::new(
            "stale_database_epoch",
            "Finance was restored during refresh. Previous requests were discarded.",
        ));
    }
    if tx.query_row("SELECT writer_fenced FROM relay_state", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Err(FinanceError::new(
            "writer_handed_off",
            "Prices are paused on the retired desktop writer.",
        ));
    }
    if require_auto
        && (!tx.query_row("SELECT auto_prices FROM market_config", [], |r| {
            r.get::<_, bool>(0)
        })? || super::workers::cancelled())
    {
        let meta = storage::metadata(&tx)?;
        tx.rollback()?;
        return Ok(storage::envelope(
            &meta,
            json!({"updated":0,"discarded":true}),
        ));
    }
    if let Some(result) = fx {
        match result {
            Ok((rate, date)) => {
                let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM fx_rates WHERE rate=?1 AND as_of=?2 AND source='Frankfurter blended reference')",sql![rate,date],|r|r.get(0))?;
                if !exists {
                    tx.execute("INSERT INTO fx_rates(base,quote,rate,source,as_of,fetched_at) VALUES('USD','VND',?1,'Frankfurter blended reference',?2,?3)",sql![rate,date,now])?;
                    if storage::metadata(&tx)?.market_revision >= storage::MAX_REVISION {
                        return Err(invalid());
                    }
                    tx.execute(
                        "UPDATE finance_meta SET market_revision=market_revision+1 WHERE id=1",
                        [],
                    )?;
                }
                record_status(&tx, "frankfurter", "reference", now, 3600, true)?
            }
            Err(e) => record_status(&tx, "frankfurter", e.code, now, e.retry, false)?,
        }
    }
    let rate: Option<(String, String)> = tx
        .query_row(
            "SELECT rate,as_of FROM fx_rates WHERE as_of<=?1 ORDER BY as_of DESC,fetched_at DESC,sequence DESC LIMIT 1",
            [cashflow::today()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let mut inserted = 0;
    let current = mappings(&tx)?;
    for m in map
        .iter()
        .filter(|m| !m.manual_override && current.contains(m))
    {
        if let (Some((_, price, as_of)), Some((fx, fx_date))) = (
            quotes.iter().find(|q| q.0 == m.instrument_id),
            rate.as_ref(),
        ) {
            let date = finance_input::business_date(*as_of, false)
                .map_err(|_| invalid())?
                .max(fx_date.clone());
            let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM market_evidence e JOIN asset_values v ON v.sequence=e.value_sequence WHERE v.asset_id=?1 AND e.as_of=?2 AND e.fx_as_of=?3 AND json_extract(v.payload,'$.fx')=?4 AND json_extract(v.payload,'$.price')=?5)",sql![m.asset_id,as_of,fx_date,fx,price],|r|r.get(0))?;
            let newest:Option<(i64,i64)>=tx.query_row("SELECT e.as_of,e.fetched_at FROM market_evidence e JOIN asset_values v ON v.sequence=e.value_sequence WHERE v.asset_id=?1 AND e.instrument_id=?2 ORDER BY e.as_of DESC,e.fetched_at DESC LIMIT 1",sql![m.asset_id,m.instrument_id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            if exists || newest.is_some_and(|old| (*as_of, now) <= old) {
                continue;
            }
            super::portfolio::mutate(
                &tx,
                "finance.assets.value",
                json!({"assetId":m.asset_id,"date":date,"price":price,"currency":"USD","fx":fx,"source":"CoinGecko","fxSource":"Frankfurter blended reference","unit":m.unit}),
            )?;
            let seq = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO market_evidence VALUES(?1,'coingecko',?2,?3,?4,?5)",
                sql![seq, m.instrument_id, as_of, now, fx_date],
            )?;
            tx.execute(
                "UPDATE market_mappings SET manual_override=0 WHERE asset_id=?1",
                [&m.asset_id],
            )?;
            inserted += 1;
        }
    }
    if cg_due && !ids.is_empty() {
        if let Some(e) = failure {
            record_status(&tx, "coingecko", e.code, now, e.retry, false)?
        } else {
            record_status(
                &tx,
                "coingecko",
                if quotes.len() < ids.len() {
                    "partial"
                } else if rate.is_none() {
                    "missing_fx"
                } else {
                    "available"
                },
                now,
                600,
                true,
            )?
        }
    }
    if inserted > 0 {
        super::portfolio::capture_snapshots_at_revision(&tx, &cashflow::today(), false)?;
    }
    tx.commit()?;
    Ok(storage::envelope(
        &storage::metadata(&db.connection)?,
        json!({"updated":inserted,"market":query(&db.connection)?}),
    ))
}
