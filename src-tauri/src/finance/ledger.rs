use super::{cashflow::money_string, FinanceError};
use rusqlite::{params, Connection, Transaction};
use serde_json::Value;

pub struct Posting {
    pub ledger_account: String,
    pub cash_account_id: Option<String>,
    pub category_id: Option<String>,
    pub amount: i64,
}
pub struct Event<'a> {
    pub id: &'a str,
    pub date: &'a str,
    pub kind: &'a str,
    pub account_id: &'a str,
    pub to_account_id: Option<&'a str>,
    pub amount: i64,
    pub payload: &'a Value,
    pub reversal_of: Option<&'a str>,
    pub replacement_of: Option<&'a str>,
    pub refund_line_id: Option<&'a str>,
    pub audit_reason: Option<&'a str>,
}
pub fn post_event(
    tx: &Transaction<'_>,
    event: Event<'_>,
    postings: &[Posting],
) -> Result<(), FinanceError> {
    let sum: i128 = postings.iter().map(|p| i128::from(p.amount)).sum();
    if postings.len() < 2 || sum != 0 {
        return Err(FinanceError::invalid("Journal postings must balance."));
    }
    let search = ["note", "source", "payee"]
        .iter()
        .map(|key| event.payload[*key].as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    tx.execute("INSERT INTO events(id,business_date,kind,account_id,to_account_id,amount,payload,reversal_of,replacement_of,refund_line_id,search_text,audit_reason) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![event.id,event.date,event.kind,event.account_id,event.to_account_id,event.amount,event.payload.to_string(),event.reversal_of,event.replacement_of,event.refund_line_id,search,event.audit_reason])?;
    for p in postings {
        tx.execute("INSERT INTO postings(event_id,ledger_account,cash_account_id,category_id,amount) VALUES(?1,?2,?3,?4,?5)",params![event.id,p.ledger_account,p.cash_account_id,p.category_id,p.amount])?;
    }
    Ok(())
}
pub fn balance(connection: &Connection, account: &str, at_date: &str) -> Result<i64, FinanceError> {
    let mut stmt=connection.prepare("SELECT p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE p.cash_account_id=?1 AND e.business_date<=?2")?;
    let mut sum = 0i128;
    for amount in stmt.query_map(params![account, at_date], |r| r.get::<_, i64>(0))? {
        sum += i128::from(amount?);
    }
    money_string(sum)?
        .parse()
        .map_err(|_| FinanceError::invalid("Account balance exceeds int64 VND."))
}

pub fn validate_changed_balances(tx: &Connection, after_sequence: i64) -> Result<(), FinanceError> {
    let mut affected=tx.prepare("SELECT DISTINCT p.cash_account_id FROM events e JOIN postings p ON p.event_id=e.id WHERE e.sequence>?1 AND p.cash_account_id IS NOT NULL")?;
    let accounts: Vec<String> = affected
        .query_map([after_sequence], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for account in accounts {
        let mut stmt=tx.prepare("SELECT e.business_date,p.amount FROM postings p JOIN events e ON e.id=p.event_id WHERE p.cash_account_id=?1 ORDER BY e.business_date,e.sequence,p.id")?;
        let mut rows = stmt.query([account])?;
        let mut day: Option<String> = None;
        let mut total = 0i128;
        while let Some(row) = rows.next()? {
            let date: String = row.get(0)?;
            if day.as_ref().is_some_and(|old| old != &date) {
                money_string(total)?;
            }
            total += i128::from(row.get::<_, i64>(1)?);
            day = Some(date);
        }
        money_string(total)?;
    }
    Ok(())
}

pub(super) fn validate_postings(
    c: &Connection,
    id: &str,
    expected: &[Posting],
) -> Result<(), FinanceError> {
    let mut q = c.prepare(
        "SELECT ledger_account,cash_account_id,category_id,amount FROM postings WHERE event_id=?1",
    )?;
    let mut actual = q
        .query_map([id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut wanted = expected
        .iter()
        .map(|p| {
            (
                p.ledger_account.clone(),
                p.cash_account_id.clone(),
                p.category_id.clone(),
                p.amount,
            )
        })
        .collect::<Vec<_>>();
    actual.sort();
    wanted.sort();
    if actual != wanted {
        return Err(FinanceError::new(
            "data_corrupt",
            "Journal postings disagree with their source event.",
        ));
    }
    Ok(())
}
