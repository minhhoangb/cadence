use super::*;
#[test]
fn vn_share_and_gold_manual_units_are_explicit_and_never_advertised_auto() {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    for (kind, unit, price) in [
        ("stocks", "share", "125000"),
        ("gold", "lượng", "100000000"),
    ] {
        let a = write(
            &s,
            "finance.assets.create",
            json!({"name":kind,"kind":kind,"unit":unit}),
            &format!("manual-{kind}"),
        );
        let id = &a["result"]["id"];
        write(
            &s,
            "finance.assets.value",
            json!({"assetId":id,"date":cashflow::today(),"price":price,"currency":"VND","unit":unit,"source":"User statement"}),
            &format!("manual-value-{kind}"),
        );
        let meta = q(&s, "finance.status", json!({}));
        let bad=s.mutate(serde_json::from_value(json!({"method":"finance.assets.value","params":{"assetId":id,"date":cashflow::today(),"price":"10000000","unit":"chỉ","source":"Wrong unit"},"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":format!("wrong-unit-{kind}")})).unwrap());
        assert!(bad.is_err());
    }
    assert!(q(&s, "finance.market.get", json!({}))["result"]["mappings"]
        .as_array()
        .unwrap()
        .is_empty());
}
#[test]
fn older_provider_responses_never_promote_over_newer_evidence() {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    let a = write(
        &s,
        "finance.assets.create",
        json!({"name":"BTC","kind":"crypto","unit":"coin"}),
        "old-a",
    );
    let id = &a["result"]["id"];
    write(
        &s,
        "finance.market.map",
        json!({"assetId":id,"provider":"coingecko","instrumentId":"bitcoin","currency":"USD","unit":"coin"}),
        "old-map",
    );
    let now = chrono::Utc::now().timestamp();
    let date = cashflow::today();
    market::refresh_with(&s, now, |url, _| {
        Ok(if url.contains("frankfurter") {
            json!({"base":"USD","quote":"VND","rate":26000,"date":date})
        } else {
            json!({"bitcoin":{"usd":100,"last_updated_at":now}})
        })
    })
    .unwrap();
    {
        let db = s.database.lock().unwrap();
        db.connection
            .execute("UPDATE market_status SET next_at=0", [])
            .unwrap();
    }
    market::refresh_with(&s, now + 3601, |url, _| {
        Ok(if url.contains("frankfurter") {
            json!({"base":"USD","quote":"VND","rate":24000,"date":"2026-01-01"})
        } else {
            json!({"bitcoin":{"usd":1,"last_updated_at":now-1}})
        })
    })
    .unwrap();
    let db = s.database.lock().unwrap();
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM asset_values", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(db.connection.query_row("SELECT rate FROM fx_rates ORDER BY as_of DESC,fetched_at DESC,sequence DESC LIMIT 1",[],|r|r.get::<_,String>(0)).unwrap(),"26000");
}
#[test]
fn provider_decimal_spelling_and_bad_neighbor_are_independent() {
    let now = chrono::Utc::now().timestamp();
    let raw = format!(
        r#"{{"one":{{"usd":1.00,"last_updated_at":{now}}},"tiny":{{"usd":1e-8,"last_updated_at":{now}}},"bad":{{"usd":null,"last_updated_at":{now}}}}}"#
    );
    let rows = market::decode_crypto(
        &serde_json::from_str(&raw).unwrap(),
        &["one".into(), "tiny".into(), "bad".into()],
    )
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1, "1");
    assert_eq!(rows[1].1, "0.00000001");
}
fn q(s: &FinanceService, m: &str, p: Value) -> Value {
    s.query(QueryRequest {
        method: m.into(),
        params: p,
    })
    .unwrap()
}
fn write(s: &FinanceService, m: &str, p: Value, id: &str) -> Value {
    let a = q(s, "finance.status", json!({}));
    s.mutate(MutationRequest {
        method: m.into(),
        params: p,
        expected_database_epoch: a["databaseEpoch"].as_str().unwrap().into(),
        if_revision: a["financeRevision"].as_i64().unwrap(),
        request_id: id.into(),
    })
    .unwrap()
}
#[test]
fn f8_quote_only_revision_retains_cashflow_draft_and_old_report() {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    let a = write(
        &s,
        "finance.assets.create",
        json!({"name":"Bitcoin","kind":"crypto","unit":"coin"}),
        "asset",
    );
    let id = a["result"]["id"].as_str().unwrap();
    let before = q(&s, "finance.status", json!({}));
    write(
        &s,
        "finance.assets.value",
        json!({"assetId":id,"date":cashflow::today(),"price":"100","source":"Manual","unit":"coin"}),
        "quote",
    );
    let after = q(&s, "finance.status", json!({}));
    assert_eq!(before["financeRevision"], after["financeRevision"]);
    assert_ne!(before["marketRevision"], after["marketRevision"]);
}
#[test]
fn f8_market_decode_rejects_wrong_pair_and_preserves_decimal() {
    assert!(market::decode_fx(
        &json!({"base":"VND","quote":"USD","rate":0.00004,"date":"2026-12-01"})
    )
    .is_err());
    assert_eq!(
        market::decode_fx(&json!({"base":"USD","quote":"VND","rate":25881,"date":"2026-12-01"}))
            .unwrap()
            .0,
        "25881"
    );
    let b = market::decode_crypto(
        &json!({"bitcoin":{"usd":60559.123456789,"last_updated_at":1796133885}}),
        &["bitcoin".into()],
    )
    .unwrap();
    assert_eq!(b[0].1, "60559.123456789");
    assert!(
        market::decode_crypto(&json!({"BTC":{"usd":1}}), &["bitcoin".into()])
            .unwrap()
            .is_empty()
    );
}
#[test]
fn batching_cache_429_timeout_partial_and_manual_override_keep_last_quote() {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    let a = write(
        &s,
        "finance.assets.create",
        json!({"name":"Bitcoin","kind":"crypto","unit":"coin"}),
        "asset-fault",
    );
    let id = a["result"]["id"].as_str().unwrap();
    write(
        &s,
        "finance.market.map",
        json!({"assetId":id,"provider":"coingecko","instrumentId":"bitcoin","currency":"USD","unit":"coin"}),
        "map-fault",
    );
    let now = chrono::Utc::now().timestamp();
    let date = cashflow::today();
    let before = q(&s, "finance.status", json!({}));
    let first = market::refresh_with(&s, now, |url, _| {
        if url.contains("frankfurter") {
            Ok(json!({"base":"USD","quote":"VND","rate":25000,"date":date}))
        } else {
            Ok(json!({"bitcoin":{"usd":100,"last_updated_at":now}}))
        }
    })
    .unwrap();
    assert_eq!(first["result"]["updated"], 1);
    assert_eq!(first["financeRevision"], before["financeRevision"]);
    market::refresh_with(&s, now + 1, |_, _| panic!("cache must avoid network")).unwrap();
    let old = s
        .database
        .lock()
        .unwrap()
        .connection
        .query_row(
            "SELECT payload FROM asset_values ORDER BY sequence DESC LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap();
    market::refresh_with(&s, now + 601, |_, _| {
        Err(market::HttpFailure {
            code: "rate_limited",
            retry: 120,
        })
    })
    .unwrap();
    market::refresh_with(&s, now + 602, |_, _| {
        panic!("429 backoff must avoid network")
    })
    .unwrap();
    assert_eq!(
        s.database
            .lock()
            .unwrap()
            .connection
            .query_row(
                "SELECT payload FROM asset_values ORDER BY sequence DESC LIMIT 1",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        old
    );
    market::refresh_with(&s, now + 722, |_, _| {
        Err(market::HttpFailure {
            code: "network_error",
            retry: 60,
        })
    })
    .unwrap();
    assert_eq!(
        q(&s, "finance.market.get", json!({}))["result"]["providers"][0]["status"],
        "network_error"
    );
    write(
        &s,
        "finance.assets.value",
        json!({"assetId":id,"date":date,"price":"7","unit":"coin","source":"Manual FX override","currency":"USD","fx":"26000","fxSource":"User selected"}),
        "manual-fault",
    );
    let mapped = q(&s, "finance.market.get", json!({}));
    assert_eq!(mapped["result"]["mappings"][0]["manualOverride"], true);
    market::refresh_with(&s, now + 900, |_, _| {
        panic!("manual asset must not fetch crypto")
    })
    .unwrap();
    assert_eq!(s.database.lock().unwrap().connection.query_row("SELECT json_extract(payload,'$.price') FROM asset_values ORDER BY sequence DESC LIMIT 1",[],|r|r.get::<_,String>(0)).unwrap(),"7");
}
#[test]
fn auto_batch_is_partial_and_later_fx_cannot_backfill_earlier_day() {
    let s = FinanceService::open(Path::new(":memory:")).unwrap();
    for (n, coin) in ["bitcoin", "ethereum"].iter().enumerate() {
        let a = write(
            &s,
            "finance.assets.create",
            json!({"name":coin,"kind":"crypto","unit":"coin"}),
            &format!("partial-{n}"),
        );
        write(
            &s,
            "finance.market.map",
            json!({"assetId":a["result"]["id"],"provider":"coingecko","instrumentId":coin,"currency":"USD","unit":"coin"}),
            &format!("partial-map-{n}"),
        );
    }
    let now = chrono::Utc::now().timestamp();
    let today = cashflow::today();
    let mut calls = 0;
    let r = market::refresh_with(&s, now, |url, _| {
        calls += 1;
        if url.contains("frankfurter") {
            Ok(json!({"base":"USD","quote":"VND","rate":25000,"date":today}))
        } else {
            assert!(url.contains("bitcoin,ethereum"));
            Ok(json!({"bitcoin":{"usd":100,"last_updated_at":now-86400}}))
        }
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(r["result"]["updated"], 1);
    assert_eq!(r["result"]["market"]["providers"][0]["status"], "partial");
    assert_eq!(
        s.database
            .lock()
            .unwrap()
            .connection
            .query_row(
                "SELECT business_date FROM asset_values ORDER BY sequence DESC LIMIT 1",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        today
    );
}
