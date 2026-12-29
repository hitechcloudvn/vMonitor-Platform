//! Real User Monitoring cho trình duyệt và ứng dụng di động.

use super::{authorize, consume, expires, now_ms, storage, ts_ok, ts_str, write_errors, ErrorRow, Outcome};
use crate::{
    auth::ClientIp,
    error::{bad, forbidden, Error, Result},
    pipeline::flatten,
    quota::UNLIMITED,
    state::St,
};
use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use vmonitor_common::text::truncate;

#[derive(Deserialize)]
struct Batch {
    app: String,
    #[serde(default)]
    release: String,
    #[serde(default)]
    platform: String,
    session: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    os: String,
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    /// view | vital | error | request | action | crash
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: f64,
    #[serde(default)]
    ts: Option<i64>,
    #[serde(default)]
    page: String,
    #[serde(default)]
    status: u16,
    #[serde(default)]
    trace_id: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    stack: String,
    #[serde(default)]
    attrs: Map<String, Value>,
}

fn user_agent(ua: &str) -> (&'static str, &'static str, &'static str) {
    let has = |s: &str| ua.contains(s);
    let browser = if has("Edg/") { "Edge" } else if has("OPR/") { "Opera" } else if has("coc_coc_browser") { "Cốc Cốc" }
        else if has("Firefox/") || has("FxiOS") { "Firefox" } else if has("Chrome/") || has("CriOS") { "Chrome" }
        else if has("Safari/") { "Safari" } else { "Khác" };
    let os = if has("Windows") { "Windows" } else if has("Android") { "Android" } else if has("iPhone") || has("iPad") { "iOS" }
        else if has("Mac OS") { "macOS" } else if has("Linux") { "Linux" } else { "Khác" };
    let device = if has("iPad") || has("Tablet") { "tablet" } else if has("Mobi") { "mobile" } else { "desktop" };
    (browser, os, device)
}

fn origin_allowed(allowed: &[String], origin: Option<&str>) -> bool {
    // SDK di động không gửi Origin. Danh sách rỗng nghĩa là chưa giới hạn.
    allowed.is_empty() || origin.is_none_or(|o| allowed.iter().any(|a| a.trim_end_matches('/') == o))
}

pub async fn collect(
    State(st): State<St>,
    ClientIp(ip): ClientIp,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
    b: Bytes,
) -> Result<Json<Outcome>> {
    let c = authorize(&st, q.get("key").cloned().or_else(|| super::key_from(&h)), "rum").await?;
    if !origin_allowed(&c.origins, h.get("origin").and_then(|v| v.to_str().ok())) {
        return Err(forbidden("Origin không nằm trong danh sách cho phép của khóa RUM"));
    }
    if !st.allow_rate(format!("rum:{}:{ip}", c.project), 600) {
        return Err(Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Quá nhiều yêu cầu".into()));
    }
    let b = super::decode_body(&h, &b)?;
    if b.len() > 512 * 1024 {
        return Err(bad("Lô sự kiện tối đa 512 KB"));
    }
    let batch: Batch = serde_json::from_slice(&b).map_err(|e| bad(format!("JSON không hợp lệ: {e}")))?;
    let mut out = Outcome::default();
    if !c.quotas.has("rum_events_million") {
        out.reject(batch.events.len(), "Gói dịch vụ chưa bao gồm giám sát người dùng");
        return Ok(Json(out));
    }
    let ret = c.quotas.retention("trace");
    let (browser, os, device) = user_agent(h.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or(""));
    let platform = match batch.platform.as_str() {
        p @ ("android" | "ios") => p,
        _ => "browser",
    };
    let app = truncate(&batch.app, 100).to_string();
    let release = truncate(&batch.release, 100).to_string();
    let now = now_ms();
    let (mut rows, mut errors) = (vec![], vec![]);
    for e in batch.events.into_iter().take(500) {
        let ts = e.ts.unwrap_or(now);
        if !matches!(e.kind.as_str(), "view" | "vital" | "error" | "request" | "action" | "crash") || !ts_ok(ts, ret) || !e.value.is_finite() {
            out.reject(1, "Sự kiện không hợp lệ");
            continue;
        }
        if matches!(e.kind.as_str(), "error" | "crash") {
            errors.push(ErrorRow {
                ts,
                origin: platform.into(),
                service: app.clone(),
                kind: if e.name.is_empty() { "Error".into() } else { e.name.clone() },
                message: e.message.clone(),
                stack: e.stack,
                operation: e.page.clone(),
                trace_id: e.trace_id.clone(),
                release: release.clone(),
                ..Default::default()
            });
        }
        let attrs: BTreeMap<String, String> =
            flatten(e.attrs).into_iter().take(32).map(|(k, v)| (k, truncate(&v, 1024).to_string())).collect();
        rows.push(json!({
            "project_id": c.project, "ts": ts_str(ts), "app": app, "platform": platform, "release": release, "kind": e.kind,
            "name": truncate(&e.name, 500), "value": e.value, "page": truncate(&e.page, 1000), "session": truncate(&batch.session, 64),
            "browser": if platform == "browser" { browser } else { "" },
            "os": if batch.os.is_empty() { os } else { truncate(&batch.os, 60) },
            "device": if batch.device.is_empty() { device } else { truncate(&batch.device, 60) },
            "status": e.status, "trace_id": e.trace_id, "attrs": attrs, "expires": expires(ts, ret),
        }));
    }
    let limit = c.quotas.get("rum_events_million");
    let limit = if limit == UNLIMITED { limit } else { limit * 1_000_000 };
    if !consume(&st, &c, "rum_events", rows.len() as i64, limit).await? {
        out.reject(rows.len(), "Đã dùng hết số sự kiện trong tháng của gói");
        return Ok(Json(out));
    }
    st.ch.insert("rum", &rows).await.map_err(storage)?;
    write_errors(&st, &c, errors, ret).await?;
    out.accepted = rows.len();
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_and_agents() {
        let a = vec!["https://shop.vn/".to_string()];
        assert!(origin_allowed(&a, Some("https://shop.vn")));
        assert!(!origin_allowed(&a, Some("https://shop.vn.evil.com")));
        assert!(origin_allowed(&[], Some("https://x")));
        assert_eq!(user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17) Mobile Safari/604"), ("Safari", "iOS", "mobile"));
    }
}
