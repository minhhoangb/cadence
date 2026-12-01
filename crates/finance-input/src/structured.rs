use super::*;
use rust_decimal::prelude::ToPrimitive;
use serde_json::json;
pub fn cash_action(text: &str, date: &str) -> Option<Item> {
    let w = text.split_whitespace().collect::<Vec<_>>();
    let pair = |key: &str| {
        w.iter()
            .find_map(|v| v.strip_prefix(&format!("{key}=")))
            .map(str::to_owned)
    };
    let after = |key: &str| {
        w.iter()
            .position(|v| *v == key)
            .and_then(|n| w.get(n + 1))
            .map(|v| v.to_string())
    };
    let zero = |key: &str| {
        pair(key)
            .map(|v| if v == "0" { Some(v) } else { amount(&v).ok() })
            .unwrap_or(Some("0".into()))
    };
    let (method, description, payload, extra, total, valid) = if text.starts_with("/paydebt ")
        || text.starts_with("tra no ")
    {
        let alias = if text.starts_with('/') {
            w.get(1).unwrap_or(&"").to_string()
        } else {
            w.get(2).unwrap_or(&"").to_string()
        };
        let principal = zero("principal");
        let interest = zero("interest");
        let fee = zero("fee");
        let sum = principal
            .as_ref()
            .zip(interest.as_ref())
            .zip(fee.as_ref())
            .and_then(|((p, i), f)| {
                p.parse::<i64>()
                    .ok()?
                    .checked_add(i.parse().ok()?)?
                    .checked_add(f.parse().ok()?)
            })
            .filter(|v| *v > 0)
            .map(|v| v.to_string());
        (
            "finance.debts.pay",
            alias.clone(),
            json!({"principal":principal,"interest":interest,"fee":fee,"date":date,"categoryId":"category-unknown"}),
            json!({"debtAlias":alias,"accountAlias":pair("from")}),
            sum.clone(),
            sum.is_some(),
        )
    } else if text.starts_with("chuyen ") || text.starts_with("/transfer ") {
        let money = w.get(1).and_then(|v| amount(v).ok());
        let from = pair("from").or_else(|| after("tu"));
        let to = pair("to").or_else(|| after("sang"));
        let valid = money.is_some()
            && from.is_some()
            && to.is_some()
            && from != to
            && zero("fee").is_some();
        (
            "finance.transfers.create",
            "chuyển tiền".into(),
            json!({"amount":money,"date":date,"fee":zero("fee"),"categoryId":"category-unknown","note":"Telegram"}),
            json!({"accountAlias":from,"toAccountAlias":to}),
            money,
            valid,
        )
    } else {
        return None;
    };
    let mut extra = extra;
    extra["payload"] = payload;
    Some(Item {
        description: description.clone(),
        product: description,
        amount: total,
        business_date: date.into(),
        category_id: "category-unknown".into(),
        issue: if valid {
            None
        } else {
            Some("clarify_intent".into())
        },
        method: method.into(),
        extra,
    })
}
pub fn investment(text: &str, date: &str) -> Option<Item> {
    let words = text.split_whitespace().collect::<Vec<_>>();
    let kind = if text.starts_with("/buy ") || text.starts_with("mua ") && text.contains("co phieu")
    {
        "buy"
    } else if text.starts_with("/sell ") || text.starts_with("ban ") && text.contains("co phieu") {
        "sell"
    } else if text.starts_with("/dividend ") || text.starts_with("co tuc ") {
        "dividend"
    } else {
        return None;
    };
    let pair = |key: &str| {
        words
            .iter()
            .find_map(|w| w.strip_prefix(&format!("{key}=")))
            .map(str::to_owned)
    };
    let after = |key: &str| {
        words
            .iter()
            .position(|w| *w == key)
            .and_then(|i| words.get(i + 1))
            .map(|w| w.to_string())
    };
    let alias = if text.starts_with('/') {
        words.get(1).unwrap_or(&"").to_string()
    } else {
        after("phieu").or_else(|| after("tuc")).unwrap_or_default()
    };
    let qty = pair("qty").or_else(|| {
        if words
            .get(1)
            .is_some_and(|w| Decimal::from_str_exact(w).is_ok())
        {
            Some(words[1].to_string())
        } else {
            None
        }
    });
    let price = pair("price").or_else(|| after("gia"));
    let currency = pair("currency").unwrap_or("vnd".into()).to_uppercase();
    let fx = pair("fx");
    let amt = pair("amount").and_then(|a| amount(&a).ok());
    let canonical = |v: &str| {
        Decimal::from_str_exact(v)
            .ok()
            .filter(|n| *n > Decimal::ZERO && n.normalize().to_string() == v)
            .map(|_| v.to_string())
    };
    let qty = qty.and_then(|v| canonical(&v));
    let price = price.and_then(|v| canonical(&v));
    let fee = pair("fee")
        .map(|s| if s == "0" { Some(s) } else { amount(&s).ok() })
        .unwrap_or(Some("0".into()));
    let tax = pair("tax")
        .map(|s| if s == "0" { Some(s) } else { amount(&s).ok() })
        .unwrap_or(Some("0".into()));
    let total = (|| {
        let value = if kind == "dividend" {
            Decimal::from_str_exact(amt.as_deref()?).ok()?
        } else {
            Decimal::from_str_exact(qty.as_deref()?)
                .ok()?
                .checked_mul(Decimal::from_str_exact(price.as_deref()?).ok()?)?
                .checked_mul(if currency == "VND" {
                    Decimal::ONE
                } else {
                    Decimal::from_str_exact(fx.as_deref()?).ok()?
                })?
        };
        let total = value
            .checked_add(Decimal::from_str_exact(fee.as_deref()?).ok()?)?
            .checked_add(Decimal::from_str_exact(tax.as_deref()?).ok()?)?;
        total
            .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
            .to_i64()
            .filter(|v| *v > 0)
            .map(|v| v.to_string())
    })();
    let valid = !alias.is_empty()
        && total.is_some()
        && fee.is_some()
        && tax.is_some()
        && currency.len() == 3
        && currency.bytes().all(|b| b.is_ascii_uppercase())
        && (kind == "dividend" && amt.is_some()
            || kind != "dividend" && qty.is_some() && price.is_some())
        && (currency == "VND" || fx.as_ref().and_then(|v| canonical(v)).is_some());
    let mut payload = json!({"kind":kind,"quantity":qty.unwrap_or("0".into()),"price":price.unwrap_or("0".into()),"amount":amt.unwrap_or("0".into()),"fee":fee.unwrap_or("0".into()),"tax":tax.unwrap_or("0".into()),"currency":currency,"date":date,"accountId":"account-default","categoryId":"category-unknown","fxSource":if fx.is_some(){"User execution FX"}else{""}});
    if let Some(fx) = fx {
        payload["fx"] = json!(fx);
    }
    Some(Item {
        description: alias.clone(),
        product: alias.clone(),
        amount: if valid { total } else { None },
        business_date: date.into(),
        category_id: "category-unknown".into(),
        issue: if valid {
            None
        } else {
            Some("clarify_intent".into())
        },
        method: "finance.trades.create".into(),
        extra: json!({"payload":payload,"assetAlias":alias,"accountAlias":pair("from").or_else(||pair("to"))}),
    })
}
