use super::*;
pub fn summary(tx: &Transaction, query: &str) -> Result<String> {
    let r = super::sync::summary(tx)?;
    let snapshot = &r["snapshot"];
    let (title, content) = if snapshot.is_null() {
        (
            "Snapshot",
            "Chia sẻ số dư đang tắt hoặc chưa có snapshot.".into(),
        )
    } else if query.starts_with("/month") {
        let requested = query.split_whitespace().nth(1);
        let period = snapshot["periodMonth"].as_str();
        if requested.is_some() && requested != period {
            ("Tháng yêu cầu",format!("Chưa có snapshot cho {}. Snapshot hiện có: {}. Cần PC online đồng bộ đúng kỳ; không lấy tháng khác thay thế.",requested.unwrap(),period.unwrap_or("chưa rõ")))
        } else {
            (
                "Tháng",
                format!(
                    "Kỳ {}: {}",
                    period.unwrap_or("chưa rõ"),
                    snapshot["aggregates"]["month"]
                ),
            )
        }
    } else if query.starts_with("/today") {
        let today = business_date(chrono::Utc::now().timestamp(), false).map_err(str::to_owned)?;
        if snapshot["periodDate"] != today {
            (
                "Hôm nay",
                "Chưa có snapshot cho hôm nay; cần PC online cập nhật.".into(),
            )
        } else {
            ("Hôm nay", snapshot["aggregates"]["today"].to_string())
        }
    } else if query.starts_with("/budget") {
        (
            "Ngân sách",
            format!(
                "Kỳ {}: {}",
                snapshot["periodMonth"], snapshot["aggregates"]["budget"]
            ),
        )
    } else {
        ("Số dư đã ghi", snapshot["accounts"].to_string())
    };
    let content = content.chars().take(2300).collect::<String>();
    Ok(format!("{title}: {content}\nSnapshot lúc {} UTC; key {}.\n{} lệnh chưa apply. {} khoản đã ghi nhưng số dư hiển thị chưa cập nhật. Không cộng queue vào số dư thực tế.",snapshot["asOf"],snapshot["snapshotKey"],r["notApplied"],r["appliedButNotInSnapshot"]))
}
