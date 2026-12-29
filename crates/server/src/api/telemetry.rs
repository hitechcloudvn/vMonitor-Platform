//! API đọc telemetry. Dùng POST `/query/...` với JSON, chỉ cần quyền xem.

use crate::{
    access::Project,
    error::{bad, not_found, Out, Result},
    exec,
    query::{self, MetricQuery, Range, TraceSearch, DAY},
    rows, scalar,
    state::St,
};
use axum::{
    extract::{Path, State},
    http::header::{CONTENT_DISPOSITION, CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    let p = "/projects/{pid}";
    Router::new()
        .route(&format!("{p}/overview"), get(overview))
        .route(&format!("{p}/hosts"), get(hosts))
        .route(&format!("{p}/hosts/{{name}}"), delete(delete_host))
        .route(&format!("{p}/metrics"), get(catalog))
        .route(&format!("{p}/query/metric"), post(metric))
        .route(&format!("{p}/query/metric-instant"), post(metric_instant))
        .route(&format!("{p}/query/metric-labels"), post(metric_labels))
        .route(&format!("{p}/query/logs"), post(logs))
        .route(&format!("{p}/query/logs-histogram"), post(logs_histogram))
        .route(&format!("{p}/query/logs-facets"), post(logs_facets))
        .route(&format!("{p}/query/logs-patterns"), post(logs_patterns))
        .route(&format!("{p}/query/logs-count"), post(logs_count))
        .route(&format!("{p}/query/logs-export"), post(logs_export))
        .route(&format!("{p}/query/services"), post(services))
        .route(&format!("{p}/query/service"), post(service))
        .route(&format!("{p}/query/service-map"), post(service_map))
        .route(&format!("{p}/query/traces"), post(traces))
        .route(&format!("{p}/traces/{{trace}}"), get(trace))
        .route(&format!("{p}/query/errors"), post(errors))
        .route(&format!("{p}/query/error"), post(error))
        .route(&format!("{p}/query/rum"), post(rum))
}

fn arr(v: Vec<Value>) -> Out {
    Ok(Json(Value::Array(v)))
}

async fn overview(State(st): State<St>, Project(a, _): Project) -> Out {
    let incidents = rows!(
        &st.pg,
        "select id, title, severity, status, opened_at from incidents where project_id = $1 and status <> 'resolved' order by array_position(array['critical','warning','info'], severity), opened_at desc limit 20",
        a.id
    )?;
    let counts = crate::row!(
        &st.pg,
        "select (select count(*) from hosts where project_id = $1 and last_seen > now() - interval '5 minutes') as hosts_up,
                (select count(*) from hosts where project_id = $1) as hosts,
                (select count(*) from checks where project_id = $1 and enabled) as checks,
                (select count(distinct c.id) from checks c join check_locations l on l.check_id = c.id where c.project_id = $1 and c.enabled and not l.ok) as checks_down,
                (select count(*) from alert_rules where project_id = $1 and enabled) as rules,
                (select count(*) from ingest_keys where project_id = $1) as keys,
                (select count(*) from channels where project_id = $1) as channels",
        a.id
    )?;
    let r = Range::last(DAY);
    let (services, uptime, logs) = tokio::try_join!(
        query::apm_services(&st, a.id, r),
        query::uptime_all(&st, a.id, r),
        query::log_histogram(&st, a.id, "", r)
    )?;
    Ok(Json(json!({"incidents": incidents, "counts": counts, "services": services, "uptime": uptime, "logs": logs})))
}

async fn hosts(State(st): State<St>, Project(a, _): Project) -> Out {
    let mut list = rows!(
        &st.pg,
        "select name, meta, first_seen, last_seen, last_seen > now() - interval '3 minutes' as up from hosts where project_id = $1 order by name limit 2000",
        a.id
    )?;
    let p = Range::last(300_000).params(a.id);
    let now = st
        .ch
        .query(
            &format!(
                "SELECT host, name, argMax(value, ts) AS v FROM metrics WHERE {} AND name IN ('system.cpu.usage', 'system.memory.usage', 'system.load.1m') AND host != '' GROUP BY host, name",
                query::scope("ts")
            ),
            &p,
        )
        .await?;
    let disk = st
        .ch
        .query(&format!("SELECT host, max(value) AS v FROM metrics WHERE {} AND name = 'system.disk.usage' GROUP BY host", query::scope("ts")), &p)
        .await?;
    for h in &mut list {
        let find = |m: &str| now.iter().find(|r| r["host"] == h["name"] && r["name"] == m).map(|r| r["v"].clone());
        let (cpu, mem, load) = (find("system.cpu.usage"), find("system.memory.usage"), find("system.load.1m"));
        let d = disk.iter().find(|r| r["host"] == h["name"]).map(|r| r["v"].clone());
        h["cpu"] = json!(cpu);
        h["memory"] = json!(mem);
        h["load"] = json!(load);
        h["disk"] = json!(d);
    }
    arr(list)
}

async fn delete_host(State(st): State<St>, p: Project, Path((_, name)): Path<(Uuid, String)>) -> Out {
    if exec!(&st.pg, "delete from hosts where project_id = $1 and name = $2", p.0.id, &name)? == 0 {
        return Err(not_found());
    }
    st.known.remove(&(p.0.id, "host", name.clone()));
    p.audit(&st, "host.deleted", name, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn catalog(State(st): State<St>, Project(a, _): Project) -> Out {
    arr(rows!(&st.pg, "select name, unit, kind, last_seen from metric_catalog where project_id = $1 order by name limit 5000", a.id)?)
}

#[derive(Deserialize)]
struct MetricBody {
    #[serde(flatten)]
    range: Range,
    query: MetricQuery,
}

async fn metric(State(st): State<St>, Project(a, _): Project, Json(b): Json<MetricBody>) -> Out {
    b.range.check(92)?;
    Ok(Json(json!(query::metric_range(&st, a.id, &b.query, b.range).await?)))
}

async fn metric_instant(State(st): State<St>, Project(a, _): Project, Json(b): Json<MetricBody>) -> Out {
    b.range.check(92)?;
    let unit = scalar!(String, &st.pg, "select unit from metric_catalog where project_id = $1 and name = $2", a.id, &b.query.name)?;
    let v = query::metric_instant(&st, a.id, &b.query, b.range).await?;
    Ok(Json(json!({"unit": unit, "values": v.into_iter().map(|(g, v)| json!({"name": g, "value": v})).collect::<Vec<_>>()})))
}

#[derive(Deserialize)]
struct NameBody {
    #[serde(flatten)]
    range: Range,
    #[serde(default)]
    name: String,
}

async fn metric_labels(State(st): State<St>, Project(a, _): Project, Json(b): Json<NameBody>) -> Out {
    b.range.check(92)?;
    Ok(Json(query::metric_labels(&st, a.id, &b.name, b.range).await?))
}

#[derive(Deserialize)]
struct LogBody {
    #[serde(flatten)]
    range: Range,
    #[serde(default)]
    query: String,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    before_ts: Option<i64>,
    #[serde(default)]
    before_id: Option<Uuid>,
    #[serde(default)]
    group_by: Option<String>,
}

// Log đã nạp lại có thể cũ hơn nhiều so với thời hạn nóng.
const LOG_DAYS: i64 = 400;

async fn logs(State(st): State<St>, Project(a, _): Project, Json(b): Json<LogBody>) -> Out {
    b.range.check(LOG_DAYS)?;
    arr(query::log_search(&st, a.id, &b.query, b.range, b.limit.unwrap_or(100), b.before_ts.zip(b.before_id)).await?)
}

async fn logs_histogram(State(st): State<St>, Project(a, _): Project, Json(b): Json<LogBody>) -> Out {
    b.range.check(LOG_DAYS)?;
    Ok(Json(query::log_histogram(&st, a.id, &b.query, b.range).await?))
}

async fn logs_facets(State(st): State<St>, Project(a, _): Project, Json(b): Json<LogBody>) -> Out {
    b.range.check(LOG_DAYS)?;
    Ok(Json(query::log_facets(&st, a.id, &b.query, b.range).await?))
}

async fn logs_patterns(State(st): State<St>, Project(a, _): Project, Json(b): Json<LogBody>) -> Out {
    b.range.check(LOG_DAYS)?;
    Ok(Json(query::log_patterns(&st, a.id, &b.query, b.range).await?))
}

async fn logs_count(State(st): State<St>, Project(a, _): Project, Json(b): Json<LogBody>) -> Out {
    b.range.check(LOG_DAYS)?;
    let v = query::log_count(&st, a.id, &b.query, b.range, b.group_by.as_deref()).await?;
    Ok(Json(json!({"values": v.into_iter().take(50).map(|(g, v)| json!({"name": g, "value": v})).collect::<Vec<_>>()})))
}

/// Xuất tối đa 50.000 dòng NDJSON.
async fn logs_export(State(st): State<St>, Project(a, _): Project, Json(b): Json<LogBody>) -> Result<Response> {
    b.range.check(LOG_DAYS)?;
    let (mut out, mut before, mut n) = (String::new(), None, 0);
    while n < 50_000 {
        let page = query::log_search(&st, a.id, &b.query, b.range, 1000, before).await?;
        let Some(last) = page.last() else { break };
        before = last["ts_ms"].as_i64().zip(last["id"].as_str().and_then(|s| s.parse().ok()));
        n += page.len();
        for r in &page {
            out += &r.to_string();
            out.push('\n');
        }
        if page.len() < 1000 {
            break;
        }
    }
    Ok(([(CONTENT_TYPE, "application/x-ndjson"), (CONTENT_DISPOSITION, "attachment; filename=\"logs.ndjson\"")], out).into_response())
}

async fn services(State(st): State<St>, Project(a, _): Project, Json(r): Json<Range>) -> Out {
    r.check(31)?;
    arr(query::apm_services(&st, a.id, r).await?)
}

async fn service(State(st): State<St>, Project(a, _): Project, Json(b): Json<NameBody>) -> Out {
    b.range.check(31)?;
    Ok(Json(query::apm_service(&st, a.id, &b.name, b.range).await?))
}

async fn service_map(State(st): State<St>, Project(a, _): Project, Json(r): Json<Range>) -> Out {
    // Ghép span cha-con khá nặng nên giới hạn một ngày.
    r.check(1)?;
    Ok(Json(query::apm_map(&st, a.id, r).await?))
}

async fn traces(State(st): State<St>, Project(a, _): Project, Json(b): Json<TraceSearch>) -> Out {
    b.range.check(31)?;
    arr(query::trace_search(&st, a.id, &b).await?)
}

async fn trace(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, String)>) -> Out {
    if id.len() > 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad("Trace ID không hợp lệ"));
    }
    Ok(Json(query::trace(&st, a.id, &id).await?))
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(flatten)]
    range: Range,
    #[serde(default)]
    service: String,
    #[serde(default)]
    origin: String,
    #[serde(default)]
    fingerprint: String,
}

async fn errors(State(st): State<St>, Project(a, _): Project, Json(b): Json<ErrorBody>) -> Out {
    b.range.check(31)?;
    arr(query::errors(&st, a.id, &b.service, &b.origin, b.range).await?)
}

async fn error(State(st): State<St>, Project(a, _): Project, Json(b): Json<ErrorBody>) -> Out {
    b.range.check(31)?;
    let fp = b.fingerprint.parse().map_err(|_| bad("Mã lỗi không hợp lệ"))?;
    Ok(Json(query::error_detail(&st, a.id, fp, b.range).await?))
}

async fn rum(State(st): State<St>, Project(a, _): Project, Json(b): Json<NameBody>) -> Out {
    b.range.check(31)?;
    Ok(Json(query::rum_overview(&st, a.id, &b.name, b.range).await?))
}
