use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub mod coverage;
mod structured;
use sha2::{Digest, Sha256};
use std::str::FromStr;
pub fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
pub fn opaque() -> Result<String, &'static str> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|_| "random_unavailable")?;
    Ok(b.iter().map(|v| format!("{v:02x}")).collect())
}
pub fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' => 'a',
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => {
                'e'
            }
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' => 'o',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => {
                'u'
            }
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
            'đ' => 'd',
            c => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn amount(s: &str) -> Result<String, &'static str> {
    let s = s.trim().to_lowercase();
    let s = s
        .trim_end_matches(['đ', '₫'])
        .trim_end_matches("vnd")
        .trim();
    let (number, mult) = if let Some((a, b)) = s.split_once("tr") {
        if !b.is_empty() {
            if a.is_empty()
                || !a.bytes().all(|c| c.is_ascii_digit())
                || !b.bytes().all(|c| c.is_ascii_digit())
                || b.len() > 6
            {
                return Err("amount_unclear");
            }
            let n = format!("{a}.{}", b);
            return scaled(&n, 1_000_000);
        }
        (a, 1_000_000)
    } else if let Some(a) = s.strip_suffix('k') {
        (a, 1000)
    } else {
        (s, 1)
    };
    let n = if mult == 1 && number.contains('.') {
        let p = number.split('.').collect::<Vec<_>>();
        if p.len() < 3
            || p[0].is_empty()
            || p[0].len() > 3
            || p[1..].iter().any(|s| s.len() != 3)
            || !p.iter().all(|s| s.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err("amount_unclear");
        }
        p.join("")
    } else {
        number.replace(',', ".")
    };
    scaled(&n, mult)
}
fn scaled(n: &str, mult: i64) -> Result<String, &'static str> {
    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return Err("amount_unclear");
    }
    let n = Decimal::from_str(n)
        .map_err(|_| "amount_unclear")?
        .checked_mul(Decimal::from(mult))
        .ok_or("amount_overflow")?;
    if n <= Decimal::ZERO || !n.fract().is_zero() || n > Decimal::from(i64::MAX) {
        return Err("amount_unclear");
    }
    Ok(n.normalize().to_string())
}
pub fn business_date(sent_at: i64, yesterday: bool) -> Result<String, &'static str> {
    let d = DateTime::<Utc>::from_timestamp(sent_at, 0).ok_or("invalid_date")? + Duration::hours(7)
        - Duration::days(if yesterday { 1 } else { 0 });
    Ok(d.format("%Y-%m-%d").to_string())
}
pub fn parse(s: &str, sent_at: i64, rules: &[Rule]) -> Vec<Item> {
    let normalized = normalize(s);
    let mut date = match business_date(sent_at, normalized.contains("hom qua")) {
        Ok(d) => d,
        Err(_) => return vec![],
    };
    let mut ambiguous = [
        "khong ", "chua ", "dinh ", "ngay mai", "mai ", " va ", " moi ly", " moi mon",
    ]
    .iter()
    .any(|v| normalized.contains(v))
        || normalized
            .split_whitespace()
            .next()
            .is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit()));
    let mut clean = normalized.replace("hom qua", "").replace("hom nay", "");
    let mut invalid_explicit_date = false;
    if let Some((prefix, suffix)) = clean.clone().split_once(" ngay ") {
        let d = suffix.trim();
        if chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()
            && d.len() == 10
            && d <= business_date(sent_at, false).unwrap_or_default().as_str()
        {
            date = d.into();
            clean = prefix.into();
        } else {
            ambiguous = true;
            invalid_explicit_date = true;
            clean = prefix.into();
        }
    }
    if let Some(mut item) = structured::investment(&clean, &date) {
        if ambiguous {
            item.issue = Some("clarify_intent".into());
        }
        return vec![item];
    }
    let mut account_alias = None;
    if let Some(mut item) = structured::cash_action(&clean, &date) {
        if ambiguous {
            item.issue = Some("clarify_intent".into());
        }
        return vec![item];
    }
    for separator in [" tu ", " vao "] {
        if let Some((prefix, suffix)) = clean.clone().split_once(separator) {
            account_alias = Some(suffix.trim().to_string());
            clean = prefix.into();
            break;
        }
    }
    let mut prefix_money = None;
    {
        let tokens = clean.split_whitespace().collect::<Vec<_>>();
        if tokens.first().is_some_and(|v| ["chi", "thu"].contains(v))
            && tokens.get(1).is_some_and(|v| amount(v).is_ok())
        {
            prefix_money = amount(tokens[1]).ok();
            let boundary = tokens
                .iter()
                .enumerate()
                .skip(2)
                .find(|(_, w)| ["mua", "chi", "thu", "nhan"].contains(w))
                .map(|(n, _)| n)
                .unwrap_or(tokens.len());
            clean = format!(
                "{} {} {} {}",
                tokens[0],
                tokens[2..boundary].join(" "),
                tokens[1],
                tokens[boundary..].join(" ")
            );
        }
    }
    let mut chunks = vec![];
    let mut words = vec![];
    for token in clean.split_whitespace() {
        let t = token
            .trim_matches([';', ':', '!', '?', ','])
            .trim_end_matches('.');
        words.push(t);
        if amount(t).is_ok() {
            chunks.push(words.join(" "));
            words.clear();
        }
    }
    if !words.is_empty() {
        chunks.push(words.join(" "));
    }
    chunks
        .into_iter()
        .filter_map(|chunk| {
            let chunk_income=chunk.split_whitespace().skip_while(|w|["moi","vua"].contains(w)).next().is_some_and(|w|["thu","nhan"].contains(&w));
            let mut tokens = chunk.split_whitespace().collect::<Vec<_>>();
            let money = tokens.last().and_then(|v| amount(v).ok());
            if money.is_some() {
                tokens.pop();
            }
            while tokens.first().is_some_and(|t| {
                [
                    "moi", "vua", "an", "mua", "uong", "tra", "chi", "nhan", "thu",
                ]
                .contains(t)
            }) {
                tokens.remove(0);
            }
            let name = tokens.join(" ").trim_matches([',', ';']).to_string();
            if name.is_empty() {
                return None;
            }
            let mut matches = rules
                .iter()
                .filter(|r| r.enabled && r.effective_from<=sent_at && if r.scope=="contains" {format!(" {name} ").contains(&format!(" {} ",normalize(&r.pattern)))}else{normalize(&r.pattern)==name})
                .filter(|r|{let minimum=r.conditions["minimum"].as_str().and_then(|v|v.parse::<i64>().ok());let maximum=r.conditions["maximum"].as_str().and_then(|v|v.parse::<i64>().ok());let n=money.as_deref().and_then(|v|v.parse::<i64>().ok());minimum.is_none_or(|v|n.is_some_and(|n|n>=v))&&maximum.is_none_or(|v|n.is_some_and(|n|n<=v))})
                .collect::<Vec<_>>();
            let score=|r:&&Rule|(r.scope!="contains",normalize(&r.pattern).len(),r.conditions.as_object().map(|o|o.len()).unwrap_or(0),r.priority);
            if let Some(best)=matches.iter().map(score).max(){matches.retain(|r|score(&r)==best);}
            let (product, category) = if matches.len() == 1 {
                (matches[0].product.clone(), matches[0].category_id.clone())
            } else if matches.len() > 1 {
                (name.clone(), "category-unknown".into())
            } else {
                match name.as_str() {
                    "cf" | "ca phe" => ("cà phê".into(), "seed:coffee".into()),
                    "cfs" | "ca phe sua" => ("cà phê sữa".into(), "seed:coffee".into()),
                    "bun bo" | "banh mi" | "com" | "pho" | "do an" => {
                        (name.clone(), "seed:food".into())
                    }
                    _ => (name.clone(), "category-unknown".into()),
                }
            };
            let income = chunk_income;
            let issue = if ambiguous {
                Some("clarify_intent".into())
            } else if money.is_none() {
                Some("awaiting_amount".into())
            } else if category == "category-unknown" && !income {
                Some("classification".into())
            } else {
                None
            };
            Some(Item {
                description: name,
                product,
                amount: money,
                business_date: date.clone(),
                category_id: category,
                issue,
                method: "finance.cashflow.create".into(),
                extra: serde_json::json!({"kind":if income{"income"}else{"expense"},"accountAlias":account_alias,"prefixMoney":prefix_money,"invalidExplicitDate":invalid_explicit_date,"ruleId":matches.first().map(|r|&r.id),"ruleRevision":matches.first().map(|r|r.revision)}),
            })
        })
        .collect()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Command {
    pub schema_version: u32,
    pub command_id: String,
    pub workspace_id: String,
    pub origin_binding_generation: i64,
    pub authorized_sequence: i64,
    pub method: String,
    pub payload: Value,
    pub payload_digest: String,
    pub business_date: String,
    pub source_item_id: String,
    pub catalog_version: i64,
    pub depends_on: Option<String>,
    pub source: SourceRef,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceRef {
    pub message_batch_id: String,
    pub telegram_update_id: i64,
    pub telegram_message_id: i64,
    pub chat_id: i64,
    pub original_sent_at: i64,
    pub item_version: i64,
    pub authorization_source: String,
    pub policy_version: i64,
}
impl Command {
    pub fn financial_digest(&self) -> String {
        digest(&serde_json::json!([
            self.schema_version,
            self.command_id,
            self.workspace_id,
            self.origin_binding_generation,
            self.authorized_sequence,
            self.method,
            self.payload,
            self.business_date,
            self.source_item_id,
            self.catalog_version,
            self.depends_on,
            self.source
        ]))
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != 1
            || self.command_id.len() != 64
            || !self.command_id.bytes().all(|b| b.is_ascii_hexdigit())
            || self.authorized_sequence <= 0
            || self.source_item_id.len() != 64
            || self.source.message_batch_id.len() != 64
            || self.source.policy_version != 1
            || self.payload_digest != self.financial_digest()
        {
            Err("invalid_command")
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub pattern: String,
    pub product: String,
    pub category_id: String,
    pub revision: i64,
    pub enabled: bool,
    pub source_answer_id: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub conditions: Value,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub effective_from: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Item {
    pub description: String,
    pub product: String,
    pub amount: Option<String>,
    pub business_date: String,
    pub category_id: String,
    pub issue: Option<String>,
    pub method: String,
    pub extra: Value,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_explicit_date_never_falls_back_to_today_and_mixed_items_keep_intent() {
        let items = parse("cf 15k ngày 2026-02-30", 1796058000, &[]);
        assert!(items
            .iter()
            .all(|i| i.issue.as_deref() == Some("clarify_intent")));
        let p = parse("thu lương 100k mua bánh mì 15k", 1796058000, &[]);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].extra["kind"], "income");
        assert_eq!(p[1].extra["kind"], "expense");
        let transfer = parse("/transfer 15k from=bank to=wallet", 1796058000, &[]);
        assert_eq!(transfer[0].method, "finance.transfers.create");
    }
    #[test]
    fn punctuation_prefix_amount_explicit_date_and_execution_fields() {
        let at = 1796058000;
        let p = parse("cf 15k, mua bánh mì 20k", at, &[]);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].amount.as_deref(), Some("15000"));
        let p = parse("chi 85k cơm trưa từ ví ngày 2026-11-29", at, &[]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].amount.as_deref(), Some("85000"));
        assert_eq!(p[0].business_date, "2026-11-29");
        assert_eq!(p[0].extra["accountAlias"], "vi");
        let p = parse("mua 10 cổ phiếu FPT giá 125000", at, &[]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, "finance.trades.create");
        assert_eq!(p[0].extra["payload"]["quantity"], "10");
        assert_eq!(p[0].extra["payload"]["price"], "125000");
        assert_eq!(
            parse("mua cổ phiếu FPT", at, &[])[0].issue.as_deref(),
            Some("clarify_intent")
        );
    }
    #[test]
    fn n7_is_not_vacuous() {
        for s in [
            "không mua cf 15k",
            "mai định mua cf 15k",
            "2 ly cf 30k",
            "cf và bánh mì 40k",
        ] {
            let p = parse(s, 1796058000, &[]);
            assert!(!p.is_empty());
            assert!(p
                .iter()
                .all(|i| i.issue.as_deref() == Some("clarify_intent")));
        }
    }
    #[test]
    fn exact_money_grammar() {
        for (s, want) in [
            ("85k", "85000"),
            ("1tr2", "1200000"),
            ("1,2tr", "1200000"),
            ("1.200.000", "1200000"),
            ("9007199254740993", "9007199254740993"),
        ] {
            assert_eq!(amount(s), Ok(want.into()));
        }
        for s in ["1.200", "12.34.567", "0", "-20k", "9223372036854775808"] {
            assert!(amount(s).is_err(), "{s}");
        }
    }
    #[test]
    fn n1_n2_n3_n4_multi_item() {
        let d = 1796058000;
        let items = parse("mới ăn bún bò 40k mua bánh mì 15k", d, &[]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].amount.as_deref(), Some("40000"));
        assert_eq!(items[1].amount.as_deref(), Some("15000"));
        assert_eq!(parse("cfs 15k", d, &[])[0].product, "cà phê sữa");
        assert_eq!(parse("cf 15k", d, &[])[0].product, "cà phê");
        assert_eq!(
            parse("cà phê sữa", d, &[])[0].issue.as_deref(),
            Some("awaiting_amount")
        );
        assert_eq!(
            parse("mua abcxyz 30k", d, &[])[0].category_id,
            "category-unknown"
        );
    }
    #[test]
    fn n7_do_not_invent_execution() {
        for s in [
            "không mua cf 15k",
            "mai định mua cf 15k",
            "2 ly cf 30k",
            "cf và bánh mì 40k",
        ] {
            assert!(
                parse(s, 1796058000, &[])
                    .iter()
                    .all(|i| i.issue.as_deref() == Some("clarify_intent")),
                "{s}"
            );
        }
    }
    #[test]
    fn date_from_original_timestamp_and_rule_no_price_learning() {
        let r = Rule {
            id: "r".into(),
            pattern: "nuoc nha".into(),
            product: "trà".into(),
            category_id: "drinks".into(),
            revision: 1,
            enabled: true,
            source_answer_id: "answer".into(),
            ..Default::default()
        };
        let i = parse("hôm qua nước nhà 15k", 1796057940, &[r.clone()]);
        assert_eq!(i[0].business_date, "2026-11-29");
        assert_eq!(i[0].category_id, "drinks");
        assert_eq!(
            parse("nước nhà", 1796057940, &[r])[0].issue.as_deref(),
            Some("awaiting_amount")
        );
    }
}
