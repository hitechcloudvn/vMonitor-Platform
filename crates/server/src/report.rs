//! Báo cáo vận hành theo kỳ: uptime, sự cố, dịch vụ, log. Dùng cho API, console và email định kỳ.

use crate::{
    error::{Error, Result},
    exec, notify,
    query::{self, Range, DAY},
    row, rows,
    state::St,
};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveTime, TimeZone, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

fn vn() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("múi giờ hợp lệ")
}

/// Lần gửi kế tiếp lúc 8 giờ sáng giờ Việt Nam: hằng ngày, thứ Hai, hoặc ngày 1.
pub fn next_at(freq: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    let mut d = now.with_timezone(&vn()).date_naive();
    loop {
        let at = vn().from_local_datetime(&d.and_time(NaiveTime::from_hms_opt(8, 0, 0).expect("giờ hợp lệ"))).unwrap().with_timezone(&Utc);
        let fits = match freq {
            "weekly" => d.weekday() == chrono::Weekday::Mon,
            "monthly" => d.day() == 1,
            _ => true,
        };
        if fits && at > now {
            return at;
        }
        d += Duration::days(1);
    }
}

pub async fn build(st: &St, project: Uuid, r: Range) -> Result<Value> {
    let names: Vec<(Uuid, String)> = sqlx::query_as("select id, name from checks where project_id = $1").bind(project).fetch_all(&st.pg).await?;
    let (up, mut services, logs) = tokio::try_join!(query::uptime_all(st, project, r), query::apm_services(st, project, r), query::log_count(st, project, "", r, Some("level")))?;
    let mut uptime: Vec<Value> = up
        .into_iter()
        .filter_map(|u| {
            let name = names.iter().find(|(id, _)| u["check_id"] == json!(id))?.1.clone();
            let (n, good) = (u["n"].as_f64()?, u["good"].as_f64()?);
            Some(json!({"name": name, "runs": n, "uptime": if n > 0.0 { 100.0 * good / n } else { 0.0 }, "avg_ms": u["avg_ms"], "p95_ms": u["p95_ms"]}))
        })
        .collect();
    uptime.sort_by(|a, b| a["uptime"].as_f64().partial_cmp(&b["uptime"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
    let (from, to) = (r.from as f64, r.to as f64);
    let inc = row!(
        &st.pg,
        "select count(*) as total, count(*) filter (where severity = 'critical') as critical, count(*) filter (where status <> 'resolved') as open,
            extract(epoch from avg(acked_at - opened_at))::float8 as mtta_secs, extract(epoch from avg(resolved_at - opened_at))::float8 as mttr_secs
         from incidents where project_id = $1 and opened_at >= to_timestamp($2 / 1000) and opened_at < to_timestamp($3 / 1000)",
        project, from, to
    )?;
    let noisy = rows!(
        &st.pg,
        "select coalesce(r.name, i.title) as name, count(*) as n from incidents i left join alert_rules r on r.id = i.rule_id
         where i.project_id = $1 and i.opened_at >= to_timestamp($2 / 1000) and i.opened_at < to_timestamp($3 / 1000) group by 1 order by n desc, name limit 5",
        project, from, to
    )?;
    services.truncate(20);
    let deploys = rows!(
        &st.pg,
        "select count(*) as n from events where project_id = $1 and kind = 'deploy' and at >= to_timestamp($2 / 1000) and at < to_timestamp($3 / 1000)",
        project, from, to
    )?;
    let logs: Vec<Value> = logs.into_iter().map(|(g, n)| json!({"level": g.trim_start_matches("level="), "n": n})).collect();
    Ok(json!({"from": r.from, "to": r.to, "uptime": uptime, "incidents": inc, "top_rules": noisy, "services": services, "logs": logs, "deploys": deploys.first().map(|d| d["n"].clone())}))
}

/// Uptime theo ngày của từng bài kiểm tra, để đối soát SLA.
pub async fn uptime_csv(st: &St, project: Uuid, r: Range) -> Result<String> {
    let names: Vec<(Uuid, String)> = sqlx::query_as("select id, name from checks where project_id = $1 order by name").bind(project).fetch_all(&st.pg).await?;
    let sql = format!(
        "SELECT check_id, toString(toDate(ts, 'Asia/Ho_Chi_Minh')) AS d, count() AS n, countIf(ok) AS good, avgIf(duration_ms, ok) AS ms FROM check_results FINAL WHERE {} GROUP BY check_id, d ORDER BY d",
        query::scope("ts")
    );
    let data = st.ch.query(&sql, &r.params(project)).await?;
    // BOM để Excel nhận đúng tiếng Việt.
    let mut out = String::from("\u{feff}ngay,bai_kiem_tra,so_lan,thanh_cong,uptime_phan_tram,trung_binh_ms\r\n");
    for d in data {
        let Some((_, name)) = names.iter().find(|(id, _)| d["check_id"] == json!(id)) else { continue };
        let (n, good) = (d["n"].as_f64().unwrap_or(0.0), d["good"].as_f64().unwrap_or(0.0));
        out += &format!("{},{},{n},{good},{:.4},{:.1}\r\n", d["d"].as_str().unwrap_or(""), cell(name), if n > 0.0 { 100.0 * good / n } else { 0.0 }, d["ms"].as_f64().unwrap_or(0.0));
    }
    Ok(out)
}

/// Bọc ô CSV; thêm dấu nháy đơn trước ký tự khiến Excel hiểu là công thức.
fn cell(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

fn dur(v: &Value) -> String {
    match v.as_f64() {
        None => "chưa có".into(),
        Some(s) if s < 60.0 => format!("{s:.0} giây"),
        Some(s) if s < 3600.0 => format!("{:.0} phút", s / 60.0),
        Some(s) => format!("{:.1} giờ", s / 3600.0),
    }
}

pub fn text(r: &Value) -> String {
    let day = |k: &str| Utc.timestamp_millis_opt(r[k].as_i64().unwrap_or(0)).single().map(|t| t.with_timezone(&vn()).format("%d/%m/%Y %H:%M").to_string()).unwrap_or_default();
    let i = &r["incidents"];
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    let mut l = vec![format!("Từ {} đến {} (giờ Việt Nam)", day("from"), day("to")), String::new(), "SỰ CỐ".into()];
    l.push(format!("  {} sự cố, {} nghiêm trọng, {} còn mở", n(&i["total"]), n(&i["critical"]), n(&i["open"])));
    if n(&i["total"]) > 0 {
        l.push(format!("  Thời gian nhận xử lý trung bình: {}", dur(&i["mtta_secs"])));
        l.push(format!("  Thời gian khôi phục trung bình: {}", dur(&i["mttr_secs"])));
        for t in r["top_rules"].as_array().into_iter().flatten() {
            l.push(format!("  - {}: {} lần", t["name"].as_str().unwrap_or(""), n(&t["n"])));
        }
    }
    let mut section = |title: &str, rows: Vec<String>| {
        if !rows.is_empty() {
            l.push(String::new());
            l.push(title.into());
            l.extend(rows);
        }
    };
    let arr = |k: &str| r[k].as_array().cloned().unwrap_or_default();
    section(
        "ĐỘ SẴN SÀNG",
        arr("uptime").iter().map(|u| format!("  - {}: {:.3}%, trung bình {:.0} ms", u["name"].as_str().unwrap_or(""), u["uptime"].as_f64().unwrap_or(0.0), u["avg_ms"].as_f64().unwrap_or(0.0))).collect(),
    );
    section(
        "DỊCH VỤ",
        arr("services")
            .iter()
            .map(|s| {
                let (req, err) = (s["n"].as_f64().unwrap_or(0.0), s["errors"].as_f64().unwrap_or(0.0));
                format!("  - {}: {req:.0} request, lỗi {:.2}%, p95 {:.0} ms", s["service"].as_str().unwrap_or(""), if req > 0.0 { 100.0 * err / req } else { 0.0 }, s["p95"].as_f64().unwrap_or(0.0))
            })
            .collect(),
    );
    section("LOG", arr("logs").iter().map(|x| format!("  - {}: {:.0}", x["level"].as_str().unwrap_or(""), x["n"].as_f64().unwrap_or(0.0))).collect());
    if n(&r["deploys"]) > 0 {
        section("THAY ĐỔI", vec![format!("  {} lần triển khai", n(&r["deploys"]))]);
    }
    l.join("\n")
}

pub async fn send(st: &St, id: Uuid) -> Result<()> {
    let (project, name, freq, to, pname, brand): (Uuid, String, String, Vec<String>, String, Option<String>) = sqlx::query_as(
        "select r.project_id, r.name, r.freq, r.emails, p.name, nullif(par.brand->>'name', '') from reports r join projects p on p.id = r.project_id
            join orgs o on o.id = p.org_id left join orgs par on par.id = o.parent_id where r.id = $1",
    )
    .bind(id)
    .fetch_one(&st.pg)
    .await?;
    let days = match freq.as_str() {
        "daily" => 1,
        "weekly" => 7,
        _ => 30,
    };
    let r = build(st, project, Range::last(days * DAY)).await?;
    let body = format!(
        "{name}\nDự án: {pname}\n{}\n\nXem trong console: {}/#/p/{project}/reports\n\n-- {}",
        text(&r),
        st.cfg.public_url.trim_end_matches('/'),
        brand.as_deref().unwrap_or("vMonitor Platform")
    );
    notify::send_mail(st, &to, &format!("[Báo cáo] {name} - {pname}").replace(['\r', '\n'], " "), &body).await.map_err(Error::Internal)
}

pub async fn send_due(st: &St) -> Result<()> {
    let due: Vec<(Uuid, String)> = sqlx::query_as(
        "select r.id, r.freq from reports r join projects p on p.id = r.project_id join orgs o on o.id = p.org_id where r.enabled and r.next_at <= now() and o.status = 'active' order by r.next_at limit 50",
    )
    .fetch_all(&st.pg)
    .await?;
    for (id, freq) in due {
        // Dời lịch trước khi gửi: gặp sự cố giữa chừng thì lỡ một kỳ chứ không gửi lặp.
        exec!(&st.pg, "update reports set next_at = $2, last_at = now() where id = $1", id, next_at(&freq, Utc::now()))?;
        let err = send(st, id).await.err().map(|e| e.message()).unwrap_or_default();
        if !err.is_empty() {
            tracing::warn!(report = %id, error = err, "gửi báo cáo thất bại");
        }
        exec!(&st.pg, "update reports set last_error = $2 where id = $1", id, vmonitor_common::text::truncate(&err, 500))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule() {
        let t = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        // 07:30 và 08:30 sáng thứ Tư 01/01/2025 giờ Việt Nam.
        let (a, b) = (t("2025-01-01T00:30:00Z"), t("2025-01-01T01:30:00Z"));
        assert_eq!(next_at("daily", a), t("2025-01-01T01:00:00Z"));
        assert_eq!(next_at("daily", b), t("2025-01-02T01:00:00Z"));
        assert_eq!(next_at("weekly", b), t("2025-01-06T01:00:00Z"));
        assert_eq!(next_at("monthly", b), t("2025-02-01T01:00:00Z"));
    }

    #[test]
    fn rendering() {
        let s = text(&json!({"from": 0, "to": DAY, "incidents": {"total": 2, "critical": 1, "open": 0, "mttr_secs": 600.0}, "top_rules": [{"name": "CPU", "n": 2}],
            "uptime": [{"name": "Web", "uptime": 99.95, "avg_ms": 120.4}], "services": [], "logs": []}));
        assert!(s.contains("2 sự cố, 1 nghiêm trọng") && s.contains("10 phút") && s.contains("Web: 99.950%") && !s.contains("DỊCH VỤ"));
        assert_eq!(cell("=1+\"a\""), "\"'=1+\"\"a\"\"\"");
    }
}
