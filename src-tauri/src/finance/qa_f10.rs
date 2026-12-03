//! Debug-only full-product scenario, on the already validated disposable QA profile.
use super::qa::{cli_call as cli, cli_write as write};
use super::*;
fn check(ok: bool, code: &str) -> Result<(), FinanceError> {
    if ok {
        Ok(())
    } else {
        Err(relay_client::failure(code))
    }
}
fn native(app: &tauri::AppHandle, m: &str, p: Value, write: bool) -> Result<Value, FinanceError> {
    with_service(app, |s| {
        if !write {
            return s.query(QueryRequest {
                method: m.into(),
                params: p,
            });
        }
        let state = s.query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })?;
        s.mutate(params(json!({"method":m,"params":p,"expectedDatabaseEpoch":state["databaseEpoch"],"ifRevision":state["financeRevision"],"requestId":storage::new_epoch()?}))?)
    })
}
fn workspace(app: &tauri::AppHandle, seed: bool) -> Result<Value, FinanceError> {
    let r = crate::agent::qa_workspace(app, seed)
        .map_err(|_| relay_client::failure("qa_workspace_observation"))?;
    check(r["ok"] == true, "qa_workspace_failed")?;
    Ok(r["result"].clone())
}
pub fn scenario(app: &tauri::AppHandle) -> Result<Value, FinanceError> {
    for (m, p) in [
        (
            "tasks.create",
            json!({"title":"F10 task sentinel","date":"2026-01-01"}),
        ),
        ("projects.create", json!({"title":"F10 project sentinel"})),
        (
            "notes.create",
            json!({"title":"F10 note sentinel","content":"Keep this unchanged"}),
        ),
    ] {
        cli(m, p)?;
    }
    let before = workspace(app, true)?;
    native(
        app,
        "finance.goals.save",
        json!({"monthlySpending":"12000000","baselineDate":"2025-01-01","horizonYears":20,"onboardingStep":3}),
        true,
    )?;
    native(
        app,
        "finance.onboarding.save",
        json!({"step":4,"status":"completed"}),
        true,
    )?;
    write(
        "finance.accounts.opening",
        json!({"accountId":"account-default","amount":"1000000","date":"2025-01-01"}),
        "f10-opening",
    )?;
    let food = write(
        "finance.categories.create",
        json!({"name":"Food QA"}),
        "f10-food",
    )?["result"]["id"]
        .clone();
    let investing = write(
        "finance.categories.create",
        json!({"name":"Investing QA"}),
        "f10-investing",
    )?["result"]["id"]
        .clone();
    let date = cashflow::today();
    let month = &date[..7];
    write(
        "finance.cashflow.create",
        json!({"kind":"income","amount":"10000000","accountId":"account-default","date":date,"source":"QA salary"}),
        "f10-salary",
    )?;
    let expense = write(
        "finance.cashflow.create",
        json!({"kind":"expense","amount":"100000","accountId":"account-default","date":date,"splits":[{"categoryId":food,"amount":"60000"},{"categoryId":"category-unknown","amount":"40000"}],"payee":"QA split"}),
        "f10-split",
    )?;
    let line = expense["result"]["splits"][0]["id"].clone();
    // The detail supplies generated native split IDs; oracle values remain constants.
    let detail = cli(
        "finance.cashflow.get",
        json!({"id":expense["result"]["id"]}),
    )?;
    let line = if line.is_null() {
        detail["result"]["splits"][0]["id"].clone()
    } else {
        line
    };
    write(
        "finance.cashflow.refund",
        json!({"lineId":line,"accountId":"account-default","amount":"10000","date":date}),
        "f10-refund",
    )?;
    for (cat, amount, id) in [
        (food.clone(), "500000", "f10-budget-food"),
        (json!("category-unknown"), "500000", "f10-budget-unknown"),
        (investing.clone(), "1000000", "f10-budget-investing"),
    ] {
        write(
            "finance.budget.assign",
            json!({"month":month,"categoryId":cat,"amount":amount}),
            id,
        )?;
    }
    let asset = write(
        "finance.assets.create",
        json!({"name":"QA stock","kind":"stocks","unit":"share"}),
        "f10-asset",
    )?["result"]["id"]
        .clone();
    for (kind, quantity, price, fee, tax, id) in [
        ("opening", "2", "50000", "0", "0", "f10-position"),
        ("buy", "10", "100000", "10000", "0", "f10-buy"),
        ("sell", "5", "130000", "5000", "1000", "f10-sell"),
    ] {
        write(
            "finance.trades.create",
            json!({"assetId":asset,"kind":kind,"date":date,"quantity":quantity,"price":price,"fee":fee,"tax":tax,"categoryId":investing}),
            id,
        )?;
    }
    write(
        "finance.trades.create",
        json!({"assetId":asset,"kind":"dividend","date":date,"amount":"20000"}),
        "f10-dividend",
    )?;
    write(
        "finance.assets.value",
        json!({"assetId":asset,"date":date,"price":"140000","source":"QA manual"}),
        "f10-quote",
    )?;
    let debt=write("finance.debts.create",json!({"name":"QA opening debt","kind":"loan","mode":"opening","principal":"500000","date":"2025-01-01","terms":{"annualRate":"0","months":24,"method":"equal_principal","firstDueDate":"2025-02-01"}}),"f10-debt")?["result"]["id"].clone();
    write(
        "finance.debts.pay",
        json!({"debtId":debt,"date":date,"principal":"100000","interest":"10000","categoryId":"category-unknown"}),
        "f10-pay",
    )?;
    write(
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":month,"salary":"10000000","hoursPerWeek":"40"}),
        "f10-wage",
    )?;
    write(
        "finance.realIncome.saveCost",
        json!({"month":month,"name":"QA linked work cost","mode":"linked","splitLineId":line}),
        "f10-cost",
    )?;
    write(
        "finance.realIncome.saveReview",
        json!({"mode":"linked","splitLineId":line,"satisfaction":"yes","alignment":"neutral","afterFi":"no"}),
        "f10-review",
    )?;
    let p = cli("finance.portfolio.get", json!({}))?;
    let pos = &p["result"]["positions"][0];
    for (k, v) in [
        ("quantity", "7"),
        ("bookCost", "647500"),
        ("realizedNet", "181500"),
        ("unrealized", "332500"),
        ("marketValue", "980000"),
    ] {
        check(pos[k] == v, &format!("qa_f10_position_{k}"))?;
    }
    let overview = cli("finance.overview", json!({}))?;
    for (k, v) in [
        ("recordedAssets", "11362000"),
        ("recordedNetWorth", "10962000"),
        ("totalDebt", "400000"),
        ("savingsSurplus", "9848000"),
    ] {
        check(
            overview["result"]["metrics"][k] == v,
            &format!("qa_f10_metric_{k}"),
        )?;
    }
    check(
        overview["result"]["summary"]["totalCash"] == "10382000",
        "qa_f10_cash",
    )?;
    let budget = cli("finance.budget.get", json!({"month":month}))?;
    check(
        budget["result"]["summary"]["readyToAssign"] == "9664000",
        "qa_f10_budget",
    )?;
    let real = cli("finance.realIncome.get", json!({"month":month}))?;
    check(
        real["result"]["wage"]["workRelatedCashCosts"] == "60000",
        "qa_f10_work_cost",
    )?;
    let live = cli("finance.reports.get", json!({}))?;
    let report = write(
        "finance.reports.generate",
        json!({"snapshotKey":live["result"]["snapshotKey"]}),
        "f10-report",
    )?;
    let archive = native(app, "finance.export", json!({"format":"json"}), false)?;
    // Full archive imports into another isolated DB, never over an existing ledger.
    let imported = FinanceService::open(&qa::database_path()?.with_file_name("import.sqlite3"))?;
    let input = json!({"format":"json","content":archive["result"]["content"]});
    let preview = imported.query(QueryRequest {
        method: "finance.import.preview".into(),
        params: input.clone(),
    })?;
    check(
        preview["result"]["canCommit"] == true,
        "qa_f10_import_preview",
    )?;
    let state = imported.query(QueryRequest {
        method: "finance.status".into(),
        params: json!({}),
    })?;
    let mut input = input;
    input["previewToken"] = preview["result"]["previewToken"].clone();
    imported.mutate(params(json!({"method":"finance.import.commit","params":input,"expectedDatabaseEpoch":state["databaseEpoch"],"ifRevision":state["financeRevision"],"requestId":"f10-import"}))?)?;
    check(
        imported.query(QueryRequest {
            method: "finance.overview".into(),
            params: json!({}),
        })?["result"]["metrics"]["recordedNetWorth"]
            == "10962000",
        "qa_f10_import_value",
    )?;
    let backup = native(app, "finance.backup.create", json!({}), true)?;
    let bytes = native(
        app,
        "finance.backup.read",
        json!({"backupId":backup["result"]["backupId"]}),
        false,
    )?;
    write(
        "finance.cashflow.create",
        json!({"kind":"expense","accountId":"account-default","amount":"1","date":cashflow::today()}),
        "f10-between-backup-restore",
    )?;
    check(
        cli("finance.overview", json!({}))?["result"]["summary"]["totalCash"] == "10381999",
        "qa_f10_restore_perturbation",
    )?;
    let old = cli("finance.status", json!({}))?;
    let preview = native(
        app,
        "finance.backup.preview",
        json!({"dataHex":bytes["result"]["dataHex"]}),
        false,
    )?;
    let restored = native(
        app,
        "finance.backup.restore",
        json!({"dataHex":bytes["result"]["dataHex"],"previewToken":preview["result"]["previewToken"]}),
        true,
    )?;
    check(
        restored["databaseEpoch"] != old["databaseEpoch"],
        "qa_f10_restore_epoch",
    )?;
    check(
        cli("finance.overview", json!({}))?["result"]["summary"]["totalCash"] == "10382000",
        "qa_f10_financial_rollback",
    )?;
    let receipt = cli(
        "finance.requests.get",
        json!({"expectedDatabaseEpoch":restored["databaseEpoch"],"requestId":"f10-report","summary":true}),
    )?;
    // Restored receipts stay bound to their source epoch; they cannot authorize replay.
    check(
        receipt["result"]["found"] == false,
        "qa_f10_old_receipt_fenced",
    )?;
    let dom = crate::agent::qa_overview(app).map_err(|_| relay_client::failure("qa_f10_dom"))?;
    check(
        dom["result"]["recordedAssets"] == "11,362,000 ₫",
        "qa_f10_assets_cell",
    )?;
    check(workspace(app, false)? == before, "qa_f10_workspace_changed")?;
    let state = cli("finance.status", json!({}))?;
    let proof = json!({"purpose":"cadence-f10-restart","databaseEpoch":state["databaseEpoch"],"financeRevision":state["financeRevision"],"workspace":before,"reportId":report["result"]["id"]});
    std::fs::write(
        qa::database_path()?.with_file_name("f10-restart.json"),
        proof.to_string(),
    )
    .map_err(|_| relay_client::failure("qa_proof_write"))?;
    Ok(
        json!({"cash":"10382000","debt":"400000","quantity":"7","bookCost":"647500","realizedNet":"181500","unrealized":"332500","budgetReady":"9664000","netWorth":"10962000","fullArchiveImported":true,"backupRestored":true,"workspacePreserved":true,"databaseEpoch":state["databaseEpoch"],"reportId":report["result"]["id"]}),
    )
}
pub fn restart(app: &tauri::AppHandle) -> Result<Value, FinanceError> {
    let proof: Value = serde_json::from_slice(
        &std::fs::read(qa::database_path()?.with_file_name("f10-restart.json"))
            .map_err(|_| relay_client::failure("qa_proof_missing"))?,
    )
    .map_err(|_| relay_client::failure("qa_proof_invalid"))?;
    let state = cli("finance.status", json!({}))?;
    check(
        state["databaseEpoch"] == proof["databaseEpoch"]
            && state["financeRevision"] == proof["financeRevision"],
        "qa_restart_metadata",
    )?;
    let v = cli("finance.overview", json!({}))?;
    check(
        v["result"]["summary"]["totalCash"] == "10382000",
        "qa_restart_cash",
    )?;
    check(
        workspace(app, false)? == proof["workspace"],
        "qa_restart_workspace",
    )?;
    let r = cli("finance.reports.get", json!({"id":proof["reportId"]}))?;
    check(
        r["result"]["report"]["metrics"]["recordedNetWorth"] == "10962000",
        "qa_restart_report",
    )?;
    let receipt = cli(
        "finance.requests.get",
        json!({"expectedDatabaseEpoch":state["databaseEpoch"],"requestId":"f10-report","summary":true}),
    )?;
    check(
        receipt["result"]["found"] == false,
        "qa_restart_old_receipt",
    )?;
    let performance = large_cli(app)?;
    app.state::<workers::Workers>().stop();
    Ok(
        json!({"ok":true,"restartPreservedEpochRevision":true,"workspacePreserved":true,"cash":"10382000","publishedReportPreserved":true,"oldReceiptFenced":true,"workerStopped":true,"largeHistoryCli":performance}),
    )
}

fn large_cli(app: &tauri::AppHandle) -> Result<Value, FinanceError> {
    let original = cli("finance.cashflow.list", json!({"limit":1,"fields":["id"]}))?["result"]
        ["total"]
        .as_u64()
        .unwrap();
    let filtered_original = cli(
        "finance.cashflow.list",
        json!({"keyword":"CÀ PHÊ","limit":1,"fields":["id"]}),
    )?["result"]["total"]
        .as_u64()
        .unwrap();
    with_service(app, |s| {
        qa_fixtures::seed(s, 100000);
        Ok(json!({}))
    })?;
    let total = original + 100000;
    let mut metrics = vec![];
    for (name, p, expected, rows) in [
        (
            "first",
            json!({"limit":100,"fields":["id","amount"]}),
            total,
            100,
        ),
        (
            "last",
            json!({"offset":total-1,"limit":100,"fields":["id"]}),
            total,
            1,
        ),
        (
            "outside",
            json!({"offset":total+1,"limit":100,"fields":["id"]}),
            total,
            0,
        ),
        (
            "empty",
            json!({"keyword":"not in fixture","fields":["id"]}),
            0,
            0,
        ),
        (
            "filter",
            json!({"keyword":"CÀ PHÊ","limit":100,"fields":["id"]}),
            filtered_original + 100000usize.div_ceil(97) as u64,
            100,
        ),
    ] {
        let before = qa_fixtures::memory();
        let start = std::time::Instant::now();
        let v = cli("finance.cashflow.list", p)?;
        check(
            v["result"]["total"] == expected
                && v["result"]["items"].as_array().unwrap().len() == rows,
            &format!("qa_large_cli_page_{name}"),
        )?;
        if name == "last" || name == "outside" || name == "empty" {
            check(v["result"]["nextOffset"].is_null(), "qa_large_cli_next")?;
        }
        metrics.push(json!({"name":name,"durationMs":start.elapsed().as_secs_f64()*1000.0,"before":before,"after":qa_fixtures::memory(),"rows":rows,"total":expected}));
        let _ = std::fs::write(
            qa::database_path()?.with_file_name("large-cli-progress.json"),
            json!({"metrics":metrics}).to_string(),
        );
    }
    let start = std::time::Instant::now();
    let overview = cli("finance.overview", json!({}))?;
    check(
        overview["result"]["summary"]["totalCash"] == "101382000",
        "qa_large_cli_cash",
    )?;
    metrics.push(json!({"name":"overview-current","durationMs":start.elapsed().as_secs_f64()*1000.0,"memory":qa_fixtures::memory()}));
    let start = std::time::Instant::now();
    cli("finance.reports.get", json!({}))?;
    metrics.push(json!({"name":"report-current-month","durationMs":start.elapsed().as_secs_f64()*1000.0,"memory":qa_fixtures::memory()}));
    with_service(app, |s| {
        let db = s.database.lock().unwrap();
        check(
            db.connection
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?
                == "ok",
            "qa_large_integrity",
        )?;
        Ok(json!({}))
    })?;
    Ok(
        json!({"seeded":100000,"total":total,"metrics":metrics,"transport":"authenticated TCP -> WebView -> native service","fullHistoryReport":"Native full-history report is measured separately; Agent retains 8MiB/8s limits."}),
    )
}
