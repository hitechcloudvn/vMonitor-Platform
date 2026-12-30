//! Mốc sự kiện, bộ lọc đã lưu, chia sẻ dashboard, metric từ log, báo cáo định kỳ và cấu hình dạng mã.

use super::{alerts, config, heartbeats, name};
use crate::{
    access::{Project, Role},
    auth::ClientIp,
    crypto,
    error::{bad, conflict, not_found, Error, Out, Result},
    exec, ingest, logmetrics, logquery,
    query::{self, MetricQuery, Range, DAY},
    report, row, rows, scalar,
    state::St,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    let r = |s: &str| format!("/projects/{{pid}}{s}");
    Router::new()
        .route(&r("/events"), get(events).post(create_event))
        .route(&r("/events/{id}"), delete(delete_event))
        .route(&r("/views"), get(views).post(save_view))
        .route(&r("/views/{id}"), delete(delete_view))
        .route(&r("/dashboards/{id}/shares"), get(shares).post(create_share))
        .route(&r("/dashboards/{id}/shares/{item}"), delete(delete_share))
        .route(&r("/log-metrics"), get(log_metrics).post(create_log_metric))
        .route(&r("/log-metrics/{id}"), patch(update_log_metric).delete(delete_log_metric))
        .route(&r("/report"), get(report_now))
        .route(&r("/report.csv"), get(report_csv))
        .route(&r("/reports"), get(reports).post(create_report))
        .route(&r("/reports/{id}"), patch(update_report).delete(delete_report))
        .route(&r("/reports/{id}/send"), post(send_report))
        .route(&r("/config"), get(export_config).post(import_config))
}

pub fn public_routes() -> Router<St> {
    Router::new().route("/dashboards/{token}", get(shared)).route("/dashboards/{token}/widgets/{n}", get(shared_widget))
}

fn list(v: Vec<Value>) -> Out {
    Ok(Json(Value::Array(v)))
}
fn ok() -> Out {
    Ok(Json(json!({"ok": true})))
}
fn found(n: u64) -> Result<()> {
    if n == 0 { Err(not_found()) } else { Ok(()) }
}
fn yes() -> bool {
    true
}
async fn limit(st: &St, table: &str, project: Uuid, max: i64) -> Result<()> {
    if scalar!(i64, &st.pg, &format!("select count(*) from {table} where project_id = $1"), project)?.unwrap_or(0) >= max {
        return Err(bad(format!("Tối đa {max} mục mỗi dự án")));
    }
    Ok(())
}

// ---------- Mốc sự kiện ----------

#[derive(Deserialize)]
struct EventQ {
    #[serde(default)]
    from: Option<i64>,
    #[serde(default)]
    to: Option<i64>,
    #[serde(default)]
    service: String,
}

async fn events(State(st): State<St>, Project(a, _): Project, Query(q): Query<EventQ>) -> Out {
    let r = Range { from: q.from.unwrap_or_else(|| ingest::now_ms() - 30 * DAY), to: q.to.unwrap_or_else(|| ingest::now_ms() + 60_000) };
    r.check(400)?;
    list(rows!(
        &st.pg,
        "select id, at, kind, title, text, service, version, url, created_by from events
         where project_id = $1 and at >= to_timestamp($2::float8 / 1000) and at < to_timestamp($3::float8 / 1000) and ($4 = '' or service in ('', $4)) order by at desc limit 200",
        a.id, r.from as f64, r.to as f64, &q.service
    )?)
}

#[derive(Deserialize)]
pub struct EventBody {
    #[serde(default = "deploy")]
    kind: String,
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    service: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    at: Option<DateTime<Utc>>,
}
fn deploy() -> String {
    "deploy".into()
}

async fn add_event(st: &St, project: Uuid, by: &str, b: EventBody) -> Out {
    if !b.url.is_empty() && !b.url.starts_with("https://") && !b.url.starts_with("http://") {
        return Err(bad("Liên kết phải bắt đầu bằng http:// hoặc https://"));
    }
    if [b.text.len(), b.service.len(), b.version.len(), b.url.len()].into_iter().any(|n| n > 2000) {
        return Err(bad("Mỗi trường tối đa 2000 ký tự"));
    }
    if !st.allow_rate(format!("event:{project}"), 120) {
        return Err(Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Tối đa 120 mốc sự kiện mỗi phút".into()));
    }
    let r = row!(
        &st.pg,
        "insert into events(project_id, at, kind, title, text, service, version, url, created_by) values ($1,coalesce($2, now()),$3,$4,$5,$6,$7,$8,$9) returning id, at",
        project, b.at, &b.kind, name(&b.title)?, b.text.trim(), b.service.trim(), b.version.trim(), &b.url, by
    )?;
    Ok(Json(r.unwrap_or_default()))
}

async fn create_event(State(st): State<St>, p: Project, Json(b): Json<EventBody>) -> Out {
    add_event(&st, p.0.id, &p.1.email, b).await
}

/// CI/CD báo triển khai bằng chính khóa ingest, không cần API token của người dùng.
pub async fn ingest_event(State(st): State<St>, h: HeaderMap, b: Bytes) -> Out {
    let c = ingest::authorize(&st, ingest::key_from(&h), "ingest").await?;
    let b = serde_json::from_slice(&ingest::decode_body(&h, &b)?).map_err(|e| bad(format!("JSON không hợp lệ: {e}")))?;
    add_event(&st, c.project, "CI/CD", b).await
}

async fn delete_event(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from events where id = $1 and project_id = $2", id, p.0.id)?)?;
    p.audit(&st, "event.deleted", id, json!({})).await?;
    ok()
}

// ---------- Bộ lọc đã lưu ----------

async fn views(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select id, kind, name, params, created_by from saved_views where project_id = $1 order by name", a.id)?)
}

#[derive(Deserialize)]
struct View {
    kind: String,
    name: String,
    params: Value,
}

async fn save_view(State(st): State<St>, p: Project, Json(b): Json<View>) -> Out {
    if !b.params.is_object() || b.params.to_string().len() > 8000 {
        return Err(bad("Tham số bộ lọc không hợp lệ"));
    }
    limit(&st, "saved_views", p.0.id, 200).await?;
    let r = row!(
        &st.pg,
        "insert into saved_views(project_id, kind, name, params, created_by) values ($1,$2,$3,$4,$5)
         on conflict (project_id, kind, name) do update set params = excluded.params, created_by = excluded.created_by returning id",
        p.0.id, &b.kind, name(&b.name)?, &b.params, &p.1.email
    )?;
    Ok(Json(r.unwrap_or_default()))
}

async fn delete_view(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from saved_views where id = $1 and project_id = $2", id, p.0.id)?)?;
    ok()
}

// ---------- Chia sẻ dashboard ----------

async fn shares(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    list(rows!(
        &st.pg,
        "select s.id, s.prefix, s.expires_at, s.created_by, s.created_at from dashboard_shares s join dashboards d on d.id = s.dashboard_id where d.id = $1 and d.project_id = $2 order by s.created_at desc",
        id, a.id
    )?)
}

#[derive(Deserialize)]
struct NewShare {
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
}

async fn create_share(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<NewShare>) -> Out {
    p.require(Role::Admin)?;
    if scalar!(i64, &st.pg, "select count(*) from dashboard_shares where dashboard_id = $1", id)?.unwrap_or(0) >= 20 {
        return Err(bad("Tối đa 20 liên kết cho mỗi dashboard"));
    }
    let t = crypto::token("");
    let mut r = row!(
        &st.pg,
        "insert into dashboard_shares(dashboard_id, token_hash, prefix, expires_at, created_by) select id, $3, $4, $5, $6 from dashboards where id = $1 and project_id = $2 returning id",
        id, p.0.id, crypto::hash_token(&t), crypto::token_hint(&t), b.expires_at, &p.1.email
    )?
    .ok_or_else(not_found)?;
    p.audit(&st, "dashboard.shared", id, json!({"expires_at": b.expires_at})).await?;
    r["url"] = json!(format!("{}/#/share/{t}", st.cfg.public_url.trim_end_matches('/')));
    Ok(Json(r))
}

async fn delete_share(State(st): State<St>, p: Project, Path((_, id, item)): Path<(Uuid, Uuid, Uuid)>) -> Out {
    p.require(Role::Admin)?;
    found(exec!(
        &st.pg,
        "delete from dashboard_shares s using dashboards d where s.id = $3 and s.dashboard_id = $1 and d.id = $1 and d.project_id = $2",
        id, p.0.id, item
    )?)?;
    p.audit(&st, "dashboard.unshared", id, json!({})).await?;
    ok()
}

struct Shared {
    project: Uuid,
    name: String,
    description: String,
    widgets: Vec<Value>,
    brand: Value,
}

async fn open_share(st: &St, ip: &str, token: &str) -> Result<Shared> {
    if !st.allow_rate(format!("share:{ip}"), 300) {
        return Err(Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Bạn tải trang quá nhanh, vui lòng thử lại sau".into()));
    }
    let r: Option<(Uuid, String, String, Value, Value)> = sqlx::query_as(
        "select d.project_id, d.name, d.description, d.widgets, coalesce(par.brand, '{}') from dashboard_shares s join dashboards d on d.id = s.dashboard_id
            join projects p on p.id = d.project_id join orgs o on o.id = p.org_id left join orgs par on par.id = o.parent_id
         where s.token_hash = $1 and (s.expires_at is null or s.expires_at > now()) and o.status = 'active'",
    )
    .bind(crypto::hash_token(token))
    .fetch_optional(&st.pg)
    .await?;
    let (project, name, description, widgets, brand) = r.ok_or_else(not_found)?;
    // Danh sách log thô có thể chứa dữ liệu nhạy cảm nên không bao giờ đi qua liên kết công khai.
    let widgets = widgets.as_array().cloned().unwrap_or_default().into_iter().filter(|w| w["type"] != "logs").collect();
    Ok(Shared { project, name, description, widgets, brand })
}

async fn shared(State(st): State<St>, ClientIp(ip): ClientIp, Path(token): Path<String>) -> Out {
    let s = open_share(&st, &ip, &token).await?;
    let maps = rows!(&st.pg, "select field, format, label from field_mappings where project_id = $1", s.project)?;
    let w: Vec<Value> = s.widgets.iter().map(|w| json!({"type": w["type"], "title": w["title"], "w": w["w"], "text": w["text"], "threshold": w["threshold"], "metric": w["query"]["name"]})).collect();
    Ok(Json(json!({"name": s.name, "description": s.description, "widgets": w, "mappings": maps, "brand": {"name": s.brand["name"], "logo_url": s.brand["logo_url"], "color": s.brand["color"]}})))
}

#[derive(Deserialize)]
struct Mins {
    mins: i64,
}

/// Chỉ chạy đúng truy vấn đã lưu trong widget; người xem chỉ chọn được khoảng thời gian.
async fn shared_widget(State(st): State<St>, ClientIp(ip): ClientIp, Path((token, n)): Path<(String, usize)>, Query(q): Query<Mins>) -> Out {
    let s = open_share(&st, &ip, &token).await?;
    let w = s.widgets.get(n).ok_or_else(not_found)?;
    let mins = q.mins.clamp(5, 43_200);
    let r = Range::last(mins * 60_000);
    let metric = || serde_json::from_value::<MetricQuery>(w["query"].clone()).map_err(|_| bad("Widget chưa có truy vấn"));
    let log = w["log_query"].as_str().unwrap_or("");
    let values = |v: Vec<(String, f64)>| v.into_iter().take(10).map(|(n, v)| json!({"name": n, "value": v})).collect::<Vec<_>>();
    Ok(Json(match w["type"].as_str().unwrap_or("") {
        "timeseries" => json!(query::metric_range(&st, s.project, &metric()?, r).await?),
        t @ ("stat" | "top") => {
            let mut m = metric()?;
            let win = if t == "stat" { mins.min(5) } else { mins.min(60) };
            if t == "stat" {
                m.group_by.clear();
            }
            let meta: Option<(String, String)> = sqlx::query_as("select unit, kind from metric_catalog where project_id = $1 and name = $2").bind(s.project).bind(&m.name).fetch_optional(&st.pg).await?;
            let (unit, kind) = meta.unwrap_or_default();
            json!({"unit": unit, "kind": kind, "agg": w["query"]["agg"], "mins": win, "values": values(query::metric_instant(&st, s.project, &m, Range::last(win * 60_000)).await?)})
        }
        "log_count" => json!({"values": values(query::log_count(&st, s.project, log, r, None).await?)}),
        "log_top" => json!({"values": values(query::log_count(&st, s.project, log, r, w["group_by"].as_str()).await?)}),
        "log_hist" => query::log_histogram(&st, s.project, log, r).await?,
        _ => json!({}),
    }))
}

// ---------- Metric từ log ----------

async fn log_metrics(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select id, name, query, field, agg, group_by, unit, enabled from log_metrics where project_id = $1 order by name", a.id)?)
}

#[derive(Deserialize)]
struct LogMetricBody {
    name: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    field: String,
    agg: String,
    #[serde(default)]
    group_by: Vec<String>,
    #[serde(default)]
    unit: String,
    #[serde(default = "yes")]
    enabled: bool,
}

impl LogMetricBody {
    fn check(&self) -> Result<()> {
        let n = &self.name;
        if n.is_empty() || n.len() > 200 || !n.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) {
            return Err(bad("Tên metric chỉ gồm chữ không dấu, số, dấu chấm, gạch dưới và gạch ngang"));
        }
        if !self.query.trim().is_empty() {
            logquery::parse(&self.query).map_err(bad)?;
        }
        match logmetrics::agg(&self.agg) {
            None => return Err(bad("Cách tính là count, sum, avg hoặc max")),
            Some(logmetrics::Agg::Count) => {}
            Some(_) if self.field.trim().is_empty() => return Err(bad("Cần chọn trường số để tính")),
            Some(_) => {}
        }
        if self.group_by.len() > 5 || self.group_by.iter().any(|g| g.is_empty() || ["message", "body", "trace_id", "span_id"].contains(&g.as_str())) {
            return Err(bad("Tối đa 5 trường để tách, không dùng nội dung log hay trace_id"));
        }
        Ok(())
    }
}

async fn log_metric_ready(st: &St, p: &Project, b: &LogMetricBody) -> Result<()> {
    b.check()?;
    let q = p.0.quotas(st).await?;
    q.require("log_gb", "Log")?;
    q.require("metrics", "Metric")
}

async fn create_log_metric(State(st): State<St>, p: Project, Json(b): Json<LogMetricBody>) -> Out {
    log_metric_ready(&st, &p, &b).await?;
    limit(&st, "log_metrics", p.0.id, 50).await?;
    if scalar!(String, &st.pg, "select name from metric_catalog where project_id = $1 and name = $2", p.0.id, &b.name)?.is_some() {
        return Err(conflict("Đã có metric trùng tên"));
    }
    let r = row!(
        &st.pg,
        "insert into log_metrics(project_id, name, query, field, agg, group_by, unit, enabled) values ($1,$2,$3,$4,$5,$6,$7,$8) returning id",
        p.0.id, &b.name, b.query.trim(), b.field.trim(), &b.agg, &b.group_by, b.unit.trim(), b.enabled
    )?;
    st.logmetric_cache.remove(&p.0.id);
    p.audit(&st, "log_metric.created", &b.name, json!({"query": b.query})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update_log_metric(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<LogMetricBody>) -> Out {
    log_metric_ready(&st, &p, &b).await?;
    found(exec!(
        &st.pg,
        "update log_metrics set name=$3, query=$4, field=$5, agg=$6, group_by=$7, unit=$8, enabled=$9 where id = $1 and project_id = $2",
        id, p.0.id, &b.name, b.query.trim(), b.field.trim(), &b.agg, &b.group_by, b.unit.trim(), b.enabled
    )?)?;
    st.logmetric_cache.remove(&p.0.id);
    p.audit(&st, "log_metric.updated", &b.name, json!({"enabled": b.enabled})).await?;
    ok()
}

async fn delete_log_metric(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from log_metrics where id = $1 and project_id = $2", id, p.0.id)?)?;
    st.logmetric_cache.remove(&p.0.id);
    p.audit(&st, "log_metric.deleted", id, json!({})).await?;
    ok()
}

// ---------- Báo cáo ----------

#[derive(Deserialize)]
struct Days {
    #[serde(default = "week")]
    days: i64,
}
fn week() -> i64 {
    7
}

async fn report_now(State(st): State<St>, Project(a, _): Project, Query(q): Query<Days>) -> Out {
    Ok(Json(report::build(&st, a.id, Range::last(q.days.clamp(1, 90) * DAY)).await?))
}

async fn report_csv(State(st): State<St>, Project(a, _): Project, Query(q): Query<Days>) -> Result<Response> {
    let csv = report::uptime_csv(&st, a.id, Range::last(q.days.clamp(1, 90) * DAY)).await?;
    Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"uptime.csv\"")], csv).into_response())
}

async fn reports(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select id, name, freq, emails, enabled, next_at, last_at, last_error from reports where project_id = $1 order by name", a.id)?)
}

#[derive(Deserialize)]
struct ReportBody {
    name: String,
    freq: String,
    emails: Vec<String>,
    #[serde(default = "yes")]
    enabled: bool,
}

impl ReportBody {
    fn check(&self) -> Result<Vec<String>> {
        if self.emails.is_empty() || self.emails.len() > 20 || !["daily", "weekly", "monthly"].contains(&self.freq.as_str()) {
            return Err(bad("Báo cáo cần tần suất hợp lệ và từ 1 đến 20 địa chỉ email"));
        }
        self.emails.iter().map(|e| super::email(e)).collect()
    }
}

async fn create_report(State(st): State<St>, p: Project, Json(b): Json<ReportBody>) -> Out {
    let to = b.check()?;
    limit(&st, "reports", p.0.id, 20).await?;
    let r = row!(
        &st.pg,
        "insert into reports(project_id, name, freq, emails, enabled, next_at) values ($1,$2,$3,$4,$5,$6) returning id, next_at",
        p.0.id, name(&b.name)?, &b.freq, &to, b.enabled, report::next_at(&b.freq, Utc::now())
    )?;
    p.audit(&st, "report.created", &b.name, json!({"freq": b.freq, "emails": to.len()})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update_report(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<ReportBody>) -> Out {
    let to = b.check()?;
    found(exec!(
        &st.pg,
        "update reports set name=$3, freq=$4, emails=$5, enabled=$6, next_at=$7 where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, &b.freq, &to, b.enabled, report::next_at(&b.freq, Utc::now())
    )?)?;
    p.audit(&st, "report.updated", &b.name, json!({"enabled": b.enabled, "emails": to.len()})).await?;
    ok()
}

async fn delete_report(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from reports where id = $1 and project_id = $2", id, p.0.id)?)?;
    p.audit(&st, "report.deleted", id, json!({})).await?;
    ok()
}

async fn send_report(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if !st.allow_rate(format!("report:{}", p.0.id), 3) {
        return Err(bad("Chỉ gửi thử tối đa 3 lần mỗi phút"));
    }
    scalar!(Uuid, &st.pg, "select id from reports where id = $1 and project_id = $2", id, p.0.id)?.ok_or_else(not_found)?;
    report::send(&st, id).await.map_err(|e| bad(format!("Gửi báo cáo thất bại: {}", e.message())))?;
    ok()
}

// ---------- Cấu hình dạng mã ----------

/// Xuất cấu hình theo tên thay vì ID để dùng lại được ở dự án khác. Không chứa bí mật.
async fn export_config(State(st): State<St>, Project(a, _): Project) -> Out {
    let p = a.id;
    let rules = rows!(
        &st.pg,
        "select r.name, r.config - 'check_id' - 'slo_id' - 'heartbeat_id' as config, r.severity, r.for_secs, r.renotify_secs, r.notify_resolved, r.message, r.enabled,
            (select name from checks where id::text = r.config->>'check_id') as check, (select name from slos where id::text = r.config->>'slo_id') as slo,
            (select name from heartbeats where id::text = r.config->>'heartbeat_id') as heartbeat, (select name from escalation_policies where id = r.policy_id) as policy,
            coalesce((select jsonb_agg(c.name order by c.name) from rule_channels rc join channels c on c.id = rc.channel_id where rc.rule_id = r.id), '[]') as channels
         from alert_rules r where r.project_id = $1 order by r.name",
        p
    )?;
    Ok(Json(json!({
        "version": 1,
        "mappings": rows!(&st.pg, "select field, format, label from field_mappings where project_id = $1 order by field", p)?,
        "pipelines": rows!(&st.pg, "select name, position, filter, processors, enabled from pipelines where project_id = $1 order by position, name", p)?,
        "log_metrics": rows!(&st.pg, "select name, query, field, agg, group_by, unit, enabled from log_metrics where project_id = $1 order by name", p)?,
        "dashboards": rows!(&st.pg, "select name, description, widgets from dashboards where project_id = $1 order by name", p)?,
        "heartbeats": rows!(&st.pg, "select name, period_secs, grace_secs, enabled from heartbeats where project_id = $1 order by name", p)?,
        "views": rows!(&st.pg, "select kind, name, params from saved_views where project_id = $1 order by kind, name", p)?,
        "rules": rules,
    })))
}

#[derive(Deserialize)]
struct Import {
    #[serde(default)]
    dry_run: bool,
    config: Value,
}

fn parse<T: DeserializeOwned>(v: &Value) -> Result<Json<T>> {
    serde_json::from_value(v.clone()).map(Json).map_err(|e| bad(format!("Cấu hình không hợp lệ: {e}")))
}

async fn id_of(st: &St, table: &str, col: &str, project: Uuid, n: &str) -> Result<Option<Uuid>> {
    Ok(scalar!(Uuid, &st.pg, &format!("select id from {table} where project_id = $1 and {col} = $2 limit 1"), project, n)?)
}

/// Đổi tên tham chiếu trong luật thành ID của dự án đích.
async fn resolve_rule(st: &St, project: Uuid, r: &Value) -> Result<Value> {
    let mut b = r.clone();
    for (key, table, field) in [("check", "checks", "check_id"), ("slo", "slos", "slo_id"), ("heartbeat", "heartbeats", "heartbeat_id")] {
        if let Some(n) = r[key].as_str() {
            b["config"][field] = json!(id_of(st, table, "name", project, n).await?.ok_or_else(|| bad(format!("Dự án chưa có {key} \"{n}\"")))?);
        }
    }
    if let Some(n) = r["policy"].as_str() {
        b["policy_id"] = json!(id_of(st, "escalation_policies", "name", project, n).await?.ok_or_else(|| bad(format!("Dự án chưa có chính sách leo thang \"{n}\"")))?);
    }
    let mut ids = vec![];
    for n in r["channels"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ids.push(id_of(st, "channels", "name", project, n).await?.ok_or_else(|| bad(format!("Dự án chưa có kênh \"{n}\"")))?);
    }
    b["channel_ids"] = json!(ids);
    Ok(b)
}

/// Tạo mới hoặc cập nhật theo tên; không xóa mục nào. Mục lỗi được báo riêng, các mục khác vẫn áp dụng.
async fn import_config(State(st): State<St>, p: Project, Json(b): Json<Import>) -> Out {
    const KINDS: [(&str, &str, &str); 7] = [
        ("mappings", "field_mappings", "field"),
        ("pipelines", "pipelines", "name"),
        ("log_metrics", "log_metrics", "name"),
        ("dashboards", "dashboards", "name"),
        ("heartbeats", "heartbeats", "name"),
        ("views", "saved_views", "name"),
        ("rules", "alert_rules", "name"),
    ];
    let o = b.config.as_object().ok_or_else(|| bad("Cấu hình phải là một đối tượng JSON"))?;
    if let Some(k) = o.keys().find(|k| *k != "version" && !KINDS.iter().any(|x| x.0 == k.as_str())) {
        return Err(bad(format!("Không hỗ trợ mục \"{k}\"")));
    }
    let mut out = vec![];
    for (kind, table, col) in KINDS {
        for item in o.get(kind).and_then(Value::as_array).into_iter().flatten() {
            let n = item[col].as_str().unwrap_or("").trim().to_string();
            let old = match kind {
                "mappings" => None,
                _ => id_of(&st, table, col, p.0.id, &n).await?,
            };
            let res = apply(&st, &p, kind, old, item, b.dry_run).await;
            let action = if old.is_some() { "update" } else { "create" };
            out.push(json!({"kind": kind, "name": n, "action": action, "error": res.err().map(|e| match e {
                Error::Internal(e) => { tracing::error!(error = format!("{e:#}"), "nhập cấu hình"); "Lỗi hệ thống".into() }
                e => e.message(),
            })}));
        }
    }
    if !b.dry_run {
        p.audit(&st, "config.imported", p.0.id, json!({"items": out.len(), "errors": out.iter().filter(|r| !r["error"].is_null()).count()})).await?;
    }
    Ok(Json(json!({"dry_run": b.dry_run, "results": out})))
}

async fn apply(st: &St, p: &Project, kind: &str, old: Option<Uuid>, v: &Value, dry: bool) -> Result<()> {
    let (s, p, path) = (State(st.clone()), p.clone(), |id| Path((Uuid::nil(), id)));
    macro_rules! upsert {
        ($t:ty, $v:expr, $create:path, $update:path) => {{
            let b: Json<$t> = parse($v)?;
            if !dry {
                let _ = match old {
                    Some(id) => $update(s, p, path(id), b).await?,
                    None => $create(s, p, b).await?,
                };
            }
        }};
    }
    match kind {
        "mappings" => {
            let b = parse(v)?;
            if !dry {
                let _ = config::save_mapping(s, p, b).await?;
            }
        }
        "pipelines" => upsert!(config::PipelineBody, v, config::create_pipeline, config::update_pipeline),
        "log_metrics" => upsert!(LogMetricBody, v, create_log_metric, update_log_metric),
        "dashboards" => upsert!(config::DashboardBody, v, config::create_dashboard, config::update_dashboard),
        "heartbeats" => upsert!(heartbeats::Body, v, heartbeats::create, heartbeats::update),
        "views" => {
            let b = parse(v)?;
            if !dry {
                let _ = save_view(s, p, b).await?;
            }
        }
        _ => {
            let v = resolve_rule(st, p.0.id, v).await?;
            upsert!(alerts::RuleBody, &v, alerts::create_rule, alerts::update_rule)
        }
    }
    Ok(())
}
