use super::*;
use std::time::Instant;

fn query(s: &FinanceService, method: &str, params: Value) -> Value {
    s.query(QueryRequest {
        method: method.into(),
        params,
    })
    .unwrap()
}

use super::qa_fixtures::{memory, seed};

#[test]
fn large_history_queries_pages_and_exports_are_complete() {
    let count: usize = std::env::var("CADENCE_F10_PERF_COUNT")
        .ok()
        .map(|n| n.parse().unwrap())
        .unwrap_or(128);
    assert!(count >= 100);
    let path = std::env::var_os("CADENCE_F10_PERF_DB")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!(
                "cadence-f10-{}.sqlite3",
                storage::new_epoch().unwrap()
            ))
        });
    let reuse = std::env::var("CADENCE_F10_PERF_REUSE").as_deref() == Ok("1");
    assert!(!path.exists() || reuse, "Performance DB must be fresh");
    let s = FinanceService::open(&path).unwrap();
    if std::env::var("CADENCE_F10_PERF_CACHE").as_deref() == Ok("1") {
        s.database
            .lock()
            .unwrap()
            .connection
            .pragma_update(None, "cache_size", -65536)
            .unwrap();
    }
    let start = Instant::now();
    if !reuse {
        seed(&s, count);
    } else {
        assert_eq!(
            s.database
                .lock()
                .unwrap()
                .connection
                .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            count as i64
        );
    }
    let mut metrics = vec![
        json!({"name":"seed","durationMs":start.elapsed().as_secs_f64()*1000.0,"memory":memory()}),
    ];
    let mut measure = |name: &str, method: &str, p: Value, agent: bool| {
        let before = memory();
        let start = Instant::now();
        let v = if agent {
            agent_api::execute(&s, method, p).unwrap()
        } else {
            query(&s, method, p)
        };
        let duration = start.elapsed().as_secs_f64() * 1000.0;
        let row = json!({"name":name,"durationMs":duration,"before":before,"after":memory(),"responseBytes":v.to_string().len()});
        eprintln!("F10 PERF {row}");
        metrics.push(row);
        v
    };
    for (name, p, total, len, next) in [
        (
            "first",
            json!({"limit":100,"fields":["id","amount","date"]}),
            count,
            100,
            Some(100),
        ),
        (
            "last",
            json!({"offset":count-1,"limit":100,"fields":["id"]}),
            count,
            1,
            None,
        ),
        (
            "outside",
            json!({"offset":count+100,"limit":100,"fields":["id"]}),
            count,
            0,
            None,
        ),
        (
            "empty",
            json!({"keyword":"not in fixture","fields":["id"]}),
            0,
            0,
            None,
        ),
    ] {
        let v = measure(name, "finance.cashflow.list", p, true);
        assert_eq!(v["result"]["total"], total);
        assert_eq!(v["result"]["items"].as_array().unwrap().len(), len);
        assert_eq!(v["result"]["nextOffset"], json!(next));
    }
    let filtered = measure(
        "filter",
        "finance.cashflow.list",
        json!({"keyword":"CÀ PHÊ","limit":100,"fields":["id"]}),
        true,
    );
    assert_eq!(filtered["result"]["total"], count.div_ceil(97));
    for offset in [0, count + 1] {
        assert_eq!(
            agent_api::execute(
                &s,
                "finance.cashflow.list",
                json!({"offset":offset,"fields":["secret"]})
            )
            .unwrap_err()
            .code,
            "invalid_params"
        );
    }
    assert!(agent_api::execute(&s, "finance.cashflow.list", json!({"limit":101})).is_err());
    let page = measure(
        "ui-workspace",
        "finance.cashflow.workspace",
        json!({"from":"2025-01-01","to":"2025-12-31","asOf":"2025-12-31","limit":100}),
        false,
    );
    assert_eq!(page["result"]["transactions"]["total"], count);
    let income = count.div_ceil(10) as i64 * 10000;
    let expense = (count - count.div_ceil(10)) as i64 * 100;
    assert_eq!(
        page["result"]["summary"]["totalCash"],
        (income - expense).to_string()
    );
    let overview = measure(
        "overview",
        "finance.overview",
        json!({"from":"2025-01-01","to":"2025-12-31","asOf":"2025-12-31"}),
        false,
    );
    assert_eq!(
        overview["result"]["metrics"]["recordedNetWorth"],
        (income - expense).to_string()
    );
    let report = measure(
        "report-full",
        "finance.reports.get",
        json!({"period":"custom","from":"2025-01-01","to":"2025-12-31","asOf":"2025-12-31"}),
        false,
    );
    assert_eq!(
        report["result"]["sourceEvents"].as_array().unwrap().len(),
        count
    );
    let export = measure(
        "export-json",
        "finance.export",
        json!({"format":"json"}),
        false,
    );
    let archive: Value =
        serde_json::from_str(export["result"]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        archive["tables"]["events"]["rows"]
            .as_array()
            .unwrap()
            .len(),
        count
    );
    let start = Instant::now();
    let before = memory();
    let (mut offset, mut key, mut rows, mut bytes) = (0, Value::Null, 0usize, 0usize);
    loop {
        let mut p = json!({"format":"csv","table":"events","offset":offset,"limit":1000});
        if !key.is_null() {
            p["snapshotKey"] = key.clone();
        }
        let v = query(&s, "finance.export", p);
        let r = &v["result"];
        let content = r["content"].as_str().unwrap();
        let parsed = exchange::parse_csv(content, ',').unwrap();
        rows += parsed.len() - usize::from(offset == 0);
        bytes += content.len();
        key = r["snapshotKey"].clone();
        if r["nextOffset"].is_null() {
            break;
        }
        offset = r["nextOffset"].as_u64().unwrap();
    }
    assert_eq!(rows, count);
    metrics.push(json!({"name":"export-csv-chunks","durationMs":start.elapsed().as_secs_f64()*1000.0,"before":before,"after":memory(),"rows":rows,"bytes":bytes}));
    let integrity: String = s
        .database
        .lock()
        .unwrap()
        .connection
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    if let Ok(out) = std::env::var("CADENCE_F10_PERF_OUTPUT") {
        std::fs::write(&out,serde_json::to_vec_pretty(&json!({"count":count,"database":path,"build":"debug","metrics":metrics,"integrity":integrity})).unwrap()).unwrap();
        if let Ok(render) = std::env::var("CADENCE_F10_RENDER_FIXTURE") {
            std::fs::write(
                render,
                serde_json::to_vec(&json!({"workspace":page,"overview":overview,"report":report}))
                    .unwrap(),
            )
            .unwrap();
        }
    }
}
