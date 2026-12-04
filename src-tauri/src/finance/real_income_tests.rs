use super::*;
use rust_decimal::Decimal;

#[test]
fn real_income_income_reference_and_scope_keep_ledger_amounts() {
    let s = service();
    m(&s,"finance.cashflow.create",json!({"kind":"income","accountId":"account-default","date":"2024-01-01","amount":"40000000"})).unwrap();
    let a = q(&s, json!({"month":"2024-01","purchase":"100"}));
    let b = q(&s, json!({"month":"2024-01","purchase":"200"}));
    assert_eq!(a["incomeReference"]["active"], "40000000");
    assert_ne!(a["snapshotKey"], b["snapshotKey"]);
}
use serde_json::{json, Value};
fn service() -> FinanceService {
    FinanceService::open(Path::new(":memory:")).unwrap()
}
fn q(s: &FinanceService, p: Value) -> Value {
    s.query(QueryRequest {
        method: "finance.realIncome.get".into(),
        params: p,
    })
    .unwrap()["result"]
        .clone()
}
fn m(s: &FinanceService, method: &str, p: Value) -> Result<Value, FinanceError> {
    let meta = s
        .query(QueryRequest {
            method: "finance.status".into(),
            params: json!({}),
        })
        .unwrap();
    s.mutate(serde_json::from_value(json!({"method":method,"params":p,"expectedDatabaseEpoch":meta["databaseEpoch"],"ifRevision":meta["financeRevision"],"requestId":storage::new_epoch().unwrap()})).unwrap()).map(|v|v["result"].clone())
}
fn profile(s: &FinanceService, month: &str, salary: &str) {
    m(
        s,
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":month,"salary":salary,"hoursPerWeek":"40","extraHoursMonth":"20"}),
    )
    .unwrap();
}
fn cost(s: &FinanceService, month: &str, amount: &str) {
    m(s,"finance.realIncome.saveCost",json!({"month":month,"itemKey":"commute","name":"Commute","group":"commute","mode":"manual","amount":amount,"extraHours":"0"})).unwrap();
}
#[test]
fn real_income_exact_wage_and_purchase_no_invented_age() {
    let s = service();
    profile(&s, "2024-01", "40000000");
    cost(&s, "2024-01", "4000000");
    let v = q(&s, json!({"month":"2024-01","purchase":"2000000"}));
    let wage: Decimal = v["wage"]["realHourlyWage"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let hours: Decimal = v["energy"]["purchaseHours"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (wage - Decimal::from_str_exact("186206.896551724").unwrap()).abs()
            < Decimal::from_str_exact("0.000001").unwrap()
    );
    assert!(
        (hours - Decimal::from_str_exact("10.740740741").unwrap()).abs()
            < Decimal::from_str_exact("0.00000001").unwrap()
    );
    assert!(v["energy"]["remainingHours"].is_null());
    assert_eq!(
        q(&s, json!({"month":"2023-12"}))["wage"]["status"],
        "missing_profile"
    );
}
#[test]
fn real_income_nonpositive_wage_never_divides_and_assumptions_explicit() {
    let s = service();
    m(&s,"finance.realIncome.saveProfile",json!({"effectiveMonth":"2024-01","salary":"0","hoursPerWeek":"0","age":"30","expectedAge":"76","freeTimeRatio":"0.5","fixedHoursDaily":"8"})).unwrap();
    let v = q(&s, json!({"month":"2024-01","purchase":"2000000"}));
    assert!(v["wage"]["realHourlyWage"].is_null());
    assert!(v["energy"]["purchaseHours"].is_null());
    assert_eq!(v["energy"]["remainingHours"], "403227.72");
    assert_eq!(v["energy"]["freeHours"], "201613.86");
}
#[test]
fn real_income_historical_profiles_and_review_answers() {
    let s = service();
    profile(&s, "2024-01", "40000000");
    profile(&s, "2024-02", "80000000");
    let r=m(&s,"finance.realIncome.saveReview",json!({"mode":"simulation","name":"Book","date":"2024-01-12","amount":"2000000","valueGroup":"self_investment","satisfaction":"unanswered","alignment":"neutral","afterFi":"no"})).unwrap();
    let v = q(&s, json!({"month":"2024-01","needsReview":true}));
    assert_eq!(v["reviews"]["total"], 1);
    assert_eq!(v["reviews"]["items"][0]["id"], r["id"]);
    assert_eq!(v["reviews"]["items"][0]["wageEffectiveMonth"], "2024-01");
    assert_eq!(v["reviews"]["items"][0]["alignment"], "neutral");
    assert_eq!(v["profile"]["salary"], "40000000");
    assert_eq!(
        q(&s, json!({"month":"2024-02"}))["profile"]["salary"],
        "80000000"
    );
}
#[test]
fn real_income_linked_cost_follows_only_chosen_corrected_line_no_actual_post() {
    let s = service();
    profile(&s, "2024-01", "40000000");
    let e=m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":"2024-01-05","amount":"5000000","splits":[{"categoryId":"category-unknown","amount":"1000000"},{"categoryId":"category-fees","amount":"4000000"}]})).unwrap();
    let line = e["splits"][1]["id"].clone();
    assert!(line.is_string());
    m(&s,"finance.realIncome.saveCost",json!({"month":"2024-01","name":"Work","itemKey":"work","group":"other","mode":"linked","splitLineId":line,"extraHours":"0"})).unwrap();
    assert_eq!(
        q(&s, json!({"month":"2024-01"}))["wage"]["workRelatedCashCosts"],
        "4000000"
    );
    m(&s,"finance.cashflow.update",json!({"id":e["id"],"reason":"Correct line","entry":{"kind":"expense","accountId":"account-default","date":"2024-01-05","amount":"6000000","splits":[{"id":e["splits"][0]["id"],"categoryId":"category-unknown","amount":"1000000"},{"id":line,"categoryId":"category-fees","amount":"5000000"}]}})).unwrap();
    let v = q(&s, json!({"month":"2024-01"}));
    assert_eq!(v["wage"]["workRelatedCashCosts"], "5000000");
    let summary = s
        .query(QueryRequest {
            method: "finance.cashflow.workspace".into(),
            params: json!({"from":"2024-01-01","to":"2024-01-31"}),
        })
        .unwrap();
    assert_eq!(summary["result"]["summary"]["expense"], "6000000");
}
#[test]
fn real_income_mutual_exclusion_removal_and_strict_validation() {
    let s = service();
    profile(&s, "2024-01", "40000000");
    cost(&s, "2024-01", "4000000");
    assert!(m(&s,"finance.realIncome.saveCost",json!({"month":"2024-01","itemKey":"commute","name":"Duplicate","group":"other","mode":"manual","amount":"1","extraHours":"0"})).is_err());
    let v = q(&s, json!({"month":"2024-01"}));
    let id = v["costs"]["items"][0]["id"].clone();
    m(&s, "finance.realIncome.removeCost", json!({"id":id})).unwrap();
    assert_eq!(
        q(&s, json!({"month":"2024-01"}))["wage"]["workRelatedCashCosts"],
        "0"
    );
    assert!(m(
        &s,
        "finance.realIncome.saveProfile",
        json!({"effectiveMonth":"2024-13","salary":"1","hoursPerWeek":"40"})
    )
    .is_err());
    assert!(m(&s,"finance.realIncome.saveProfile",json!({"effectiveMonth":"2024-01","salary":"1","hoursPerWeek":"40","age":"20","birthDate":"2000-01-01"})).is_err());
    assert!(m(
        &s,
        "finance.realIncome.saveCost",
        json!({"month":"2024-01","name":"Both","mode":"linked","amount":"1","splitLineId":"x"})
    )
    .is_err());
}

#[test]
fn real_income_lineage_reorder_void_restore_and_ambiguous_removal() {
    let s = service();
    profile(&s, "2024-01", "40000000");
    let e=m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":"2024-01-05","amount":"300","splits":[{"categoryId":"category-unknown","amount":"100"},{"categoryId":"category-fees","amount":"200"}]})).unwrap();
    let line = e["splits"][1]["id"].clone();
    m(&s,"finance.realIncome.saveCost",json!({"month":"2024-01","name":"Work","mode":"linked","splitLineId":line,"extraHours":"0"})).unwrap();
    m(
        &s,
        "finance.realIncome.saveReview",
        json!({"mode":"linked","splitLineId":line,"valueGroup":"essentials"}),
    )
    .unwrap();
    let changed=m(&s,"finance.cashflow.update",json!({"id":e["id"],"reason":"Reorder lines","entry":{"kind":"expense","accountId":"account-default","date":"2024-01-05","amount":"400","splits":[{"id":line,"categoryId":"category-fees","amount":"300"},{"id":e["splits"][0]["id"],"categoryId":"category-unknown","amount":"100"}]}})).unwrap();
    assert_eq!(
        q(&s, json!({"month":"2024-01"}))["wage"]["workRelatedCashCosts"],
        "300"
    );
    m(
        &s,
        "finance.cashflow.void",
        json!({"id":changed["id"],"reason":"Void"}),
    )
    .unwrap();
    let v = q(&s, json!({"month":"2024-01"}));
    assert_eq!(v["wage"]["status"], "unavailable_source");
    assert_eq!(v["reviews"]["items"][0]["sourceUnavailable"], true);
    let restored = m(
        &s,
        "finance.cashflow.restore",
        json!({"id":changed["id"],"reason":"Restore"}),
    )
    .unwrap();
    assert_eq!(
        q(&s, json!({"month":"2024-01"}))["wage"]["workRelatedCashCosts"],
        "300"
    );
    m(&s,"finance.cashflow.update",json!({"id":restored["id"],"reason":"Ambiguous replacement","entry":{"kind":"expense","accountId":"account-default","date":"2024-01-05","amount":"300","splits":[{"categoryId":"category-fees","amount":"200"},{"categoryId":"category-unknown","amount":"100"}]}})).unwrap();
    assert_eq!(
        q(&s, json!({"month":"2024-01"}))["wage"]["status"],
        "unavailable_source"
    );
}

#[test]
fn export_real_income_native_fixture_when_requested() {
    let Ok(path) = std::env::var("CADENCE_F7_REAL_FIXTURE_FILE") else {
        return;
    };
    let s = service();
    let month = cashflow::today()[..7].to_owned();
    profile(&s, &month, "40000000");
    cost(&s, &month, "4000000");
    let e=m(&s,"finance.cashflow.create",json!({"kind":"expense","accountId":"account-default","date":format!("{month}-01"),"amount":"2000000","payee":"Book for long-term learning","categoryId":"category-unknown"})).unwrap();
    m(&s,"finance.realIncome.saveReview",json!({"mode":"linked","splitLineId":e["splits"][0]["id"],"valueGroup":"self_investment","satisfaction":"yes","alignment":"neutral","afterFi":"unanswered"})).unwrap();
    let response = s
        .query(QueryRequest {
            method: "finance.realIncome.get".into(),
            params: json!({"month":month,"purchase":"2000000"}),
        })
        .unwrap();
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json!({"workspace":response})).unwrap(),
    )
    .unwrap();
}
