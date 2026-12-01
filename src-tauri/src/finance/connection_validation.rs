use super::*;
use rusqlite::Connection;
pub fn validate(c: &Connection) -> Result<(), FinanceError> {
    let mut fx = c.prepare("SELECT base,quote,rate,as_of,source FROM fx_rates")?;
    for row in fx.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (base, quote, rate, date, source) = row?;
        if base != "USD"
            || quote != "VND"
            || money::parse_decimal(&rate)? <= rust_decimal::Decimal::ZERO
            || source.is_empty()
            || date > cashflow::today()
        {
            return Err(FinanceError::invalid("Invalid archived FX evidence."));
        }
        cashflow::date(&date)?;
    }
    let mut maps=c.prepare("SELECT m.asset_id,m.provider,m.instrument_id,m.currency,m.unit,a.payload FROM market_mappings m JOIN assets a ON a.id=m.asset_id")?;
    for row in maps.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    })? {
        let (_, provider, instrument, currency, unit, raw) = row?;
        let asset: Value = serde_json::from_str(&raw)
            .map_err(|_| FinanceError::invalid("Invalid asset mapping."))?;
        if provider != "coingecko"
            || currency != "USD"
            || asset["kind"] != "crypto"
            || asset["unit"] != unit
            || instrument.is_empty()
            || instrument.len() > 100
            || !instrument
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(FinanceError::invalid("Invalid archived provider mapping."));
        }
    }
    let invalid_evidence:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM market_evidence e JOIN asset_values v ON v.sequence=e.value_sequence JOIN market_mappings m ON m.asset_id=v.asset_id WHERE e.provider!='coingecko' OR e.as_of<=0 OR e.as_of>e.fetched_at+60 OR e.fx_as_of>v.business_date OR json_extract(v.payload,'$.currency')!='USD' OR json_extract(v.payload,'$.source')!='CoinGecko')",[],|r|r.get(0))?;
    if invalid_evidence {
        return Err(FinanceError::invalid("Invalid archived market provenance."));
    }
    let mut receipts = c.prepare(
        "SELECT command_id,digest,entity_id,payload,command FROM remote_command_receipts",
    )?;
    for row in receipts.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (id, digest, entity, raw, command) = row?;
        let command: finance_input::Command = serde_json::from_str(&command)
            .map_err(|_| FinanceError::invalid("Invalid archived authorized command."))?;
        command
            .validate()
            .map_err(|_| FinanceError::invalid("Invalid archived command digest."))?;
        if command.command_id != id || command.payload_digest != digest {
            return Err(FinanceError::invalid(
                "Authorized command does not match its receipt.",
            ));
        }
        let r: Value = serde_json::from_str(&raw)
            .map_err(|_| FinanceError::invalid("Invalid remote receipt."))?;
        if r["commandId"] != id
            || r["payloadDigest"] != digest
            || id.len() != 64
            || digest.len() != 64
            || r["authorizedSequence"].as_i64().is_none_or(|n| n <= 0)
        {
            return Err(FinanceError::invalid(
                "Invalid archived remote command identity.",
            ));
        }
        if r["status"] == "applied" {
            let entity =
                entity.ok_or_else(|| FinanceError::invalid("Applied receipt has no entity."))?;
            let exists:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE id=?1) OR EXISTS(SELECT 1 FROM real_income_reviews WHERE id=?1)",[entity],|r|r.get(0))?;
            if !exists {
                return Err(FinanceError::invalid(
                    "An applied receipt is missing its ledger/review entity.",
                ));
            }
        }
    }
    let invalid_sources:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM remote_source_links l LEFT JOIN remote_command_receipts r ON r.command_id=l.source_command_id WHERE r.command_id IS NULL OR r.digest!=l.digest OR r.source_item_id!=l.source_item_id OR r.entity_id!=l.entity_id OR json_extract(r.payload,'$.status')!='applied')",[],|r|r.get(0))?;
    if invalid_sources {
        return Err(FinanceError::invalid(
            "Remote source links do not match committed receipts.",
        ));
    }
    Ok(())
}
