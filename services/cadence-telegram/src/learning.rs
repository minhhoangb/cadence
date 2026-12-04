use super::*;
pub fn answer(tx: &Transaction, id: &str, text: &str, answer_id: i64) -> Result<bool> {
    let n = normalize(text);
    let raw: String = tx
        .query_row("SELECT catalog FROM relay_meta", [], |r| r.get(0))
        .map_err(err)?;
    let catalog: Value = serde_json::from_str(&raw).map_err(err)?;
    let target = n
        .split_once("xep ")
        .map(|(_, s)| s)
        .unwrap_or(&n)
        .replace("chi lan nay", "")
        .trim_matches([',', '.', ' '])
        .to_owned();
    let categories = catalog["categories"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|v| {
                    v["archived"] != true
                        && v["name"]
                            .as_str()
                            .is_some_and(|name| normalize(name) == target)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if categories.len() != 1 {
        return Ok(false);
    }
    let i = ingest::item(tx, id)?;
    let (version, resolved): (i64, bool) = tx
        .query_row(
            "SELECT version,resolved FROM message_items WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    if resolved {
        return Ok(true);
    }
    let cat = categories[0]["id"].as_str().ok_or("invalid_category")?;
    ingest::answer(
        tx,
        &json!({"itemId":id,"categoryId":cat,"ifVersion":version}),
    )?;
    if !n.contains("chi lan nay") {
        let product = text
            .split_once("là ")
            .or_else(|| text.split_once("la "))
            .map(|(_, s)| s.split_once(',').map(|(p, _)| p).unwrap_or(s).trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(&i.product);
        ingest::save_rule(
            tx,
            &json!({"ifRuleRevision":ingest::rule_revision(tx)?,"pattern":i.description,"product":product,"categoryId":cat,"sourceAnswerId":answer_id.to_string()}),
        )?;
    }
    Ok(true)
}
