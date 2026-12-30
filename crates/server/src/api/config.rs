//! Cấu hình dự án: khóa ingest, dashboard, pipeline, data mapping, SLO, lưu trữ vStorage.

use super::name;
use crate::{
    access::{Project, Role},
    archive, crypto,
    error::{bad, not_found, Out, Result},
    exec, pipeline::{LogRecord, Pipeline, Processor},
    query::{self, SloSource},
    row, rows,
    s3::{Bucket, Credentials},
    scalar,
    state::St,
};
use axum::{
    extract::{Path, State},
    routing::{delete, get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    let p = "/projects/{pid}";
    let r = |s: &str| format!("{p}{s}");
    Router::new()
        .route(&r("/keys"), get(keys).post(create_key))
        .route(&r("/keys/{id}"), delete(delete_key))
        .route(&r("/dashboards"), get(dashboards).post(create_dashboard))
        .route(&r("/dashboards/{id}"), get(dashboard).patch(update_dashboard).delete(delete_dashboard))
        .route(&r("/pipelines"), get(pipelines).post(create_pipeline))
        .route(&r("/pipelines/{id}"), patch(update_pipeline).delete(delete_pipeline))
        .route(&r("/query/pipeline-test"), post(test_pipeline))
        .route(&r("/mappings"), get(mappings).post(save_mapping).delete(delete_mapping))
        .route(&r("/slos"), get(slos).post(create_slo))
        .route(&r("/slos/{id}"), get(slo).delete(delete_slo))
        .route(&r("/archive"), get(archive_info).post(save_archive).delete(delete_archive))
        .route(&r("/rehydrations"), post(create_rehydration))
        .route(&r("/rehydrations/{id}"), delete(delete_rehydration))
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

// ---------- Khóa ingest ----------

async fn keys(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select id, name, kind, prefix, public_key, allowed_origins, last_used_at, created_at from ingest_keys where project_id = $1 order by created_at", a.id)?)
}

#[derive(Deserialize)]
struct NewKey {
    name: String,
    kind: String,
    #[serde(default)]
    allowed_origins: Vec<String>,
}

async fn create_key(State(st): State<St>, p: Project, Json(b): Json<NewKey>) -> Out {
    p.require(Role::Admin)?;
    let rum = b.kind == "rum";
    if scalar!(i64, &st.pg, "select count(*) from ingest_keys where project_id = $1", p.0.id)?.unwrap_or(0) >= 50 {
        return Err(bad("Tối đa 50 khóa mỗi dự án"));
    }
    let origins: Vec<String> = b.allowed_origins.iter().map(|o| o.trim().trim_end_matches('/').to_string()).filter(|o| !o.is_empty()).collect();
    if origins.iter().any(|o| !(o.starts_with("https://") || o.starts_with("http://")) || o.matches('/').count() != 2) {
        return Err(bad("Origin phải có dạng https://ten-mien, không kèm đường dẫn"));
    }
    let k = crypto::token(if rum { "vmr_" } else { "vmi_" });
    let mut r = row!(
        &st.pg,
        "insert into ingest_keys(project_id, name, kind, prefix, key_hash, public_key, allowed_origins) values ($1,$2,$3,$4,$5,$6,$7) returning id, name, kind, prefix",
        p.0.id, name(&b.name)?, &b.kind, crypto::token_hint(&k), crypto::hash_token(&k), rum.then_some(&k), origins
    )?
    .unwrap_or_default();
    r["key"] = json!(k);
    p.audit(&st, "key.created", &b.name, json!({"kind": b.kind})).await?;
    Ok(Json(r))
}

async fn delete_key(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    p.require(Role::Admin)?;
    found(exec!(&st.pg, "delete from ingest_keys where id = $1 and project_id = $2", id, p.0.id)?)?;
    st.ingest_cache.clear();
    p.audit(&st, "key.deleted", id, json!({})).await?;
    ok()
}

// ---------- Dashboard ----------

async fn dashboards(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select id, name, description, jsonb_array_length(widgets) as widgets, updated_at from dashboards where project_id = $1 order by name", a.id)?)
}

#[derive(Deserialize)]
pub struct DashboardBody {
    name: String,
    #[serde(default)]
    description: String,
    widgets: Value,
}

fn check_widgets(w: &Value) -> Result<()> {
    match w.as_array() {
        Some(a) if a.len() <= 60 && a.iter().all(Value::is_object) && w.to_string().len() < 256 * 1024 => Ok(()),
        _ => Err(bad("Dashboard cần danh sách tối đa 60 widget")),
    }
}

pub async fn create_dashboard(State(st): State<St>, p: Project, Json(b): Json<DashboardBody>) -> Out {
    p.0.quotas(&st).await?.require("custom_dashboards", "dashboard tùy chỉnh")?;
    check_widgets(&b.widgets)?;
    let r = row!(&st.pg, "insert into dashboards(project_id, name, description, widgets) values ($1,$2,$3,$4) returning id", p.0.id, name(&b.name)?, b.description.trim(), &b.widgets)?;
    p.audit(&st, "dashboard.created", &b.name, json!({})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn dashboard(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    Ok(Json(row!(&st.pg, "select id, name, description, widgets, updated_at from dashboards where id = $1 and project_id = $2", id, a.id)?.ok_or_else(not_found)?))
}

pub async fn update_dashboard(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<DashboardBody>) -> Out {
    check_widgets(&b.widgets)?;
    found(exec!(
        &st.pg,
        "update dashboards set name = $3, description = $4, widgets = $5, updated_at = now() where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, b.description.trim(), &b.widgets
    )?)?;
    p.audit(&st, "dashboard.updated", &b.name, json!({})).await?;
    ok()
}

async fn delete_dashboard(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from dashboards where id = $1 and project_id = $2", id, p.0.id)?)?;
    p.audit(&st, "dashboard.deleted", id, json!({})).await?;
    ok()
}

// ---------- Pipeline ----------

async fn pipelines(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select id, name, position, filter, processors, enabled from pipelines where project_id = $1 order by position, name", a.id)?)
}

#[derive(Deserialize)]
pub struct PipelineBody {
    name: String,
    #[serde(default)]
    position: i32,
    #[serde(default)]
    filter: String,
    processors: Vec<Processor>,
    #[serde(default = "yes")]
    enabled: bool,
}
fn yes() -> bool {
    true
}

pub async fn create_pipeline(State(st): State<St>, p: Project, Json(b): Json<PipelineBody>) -> Out {
    p.0.quotas(&st).await?.require("pipeline", "Log Pipeline")?;
    Pipeline::compile(&b.filter, &b.processors).map_err(bad)?;
    if scalar!(i64, &st.pg, "select count(*) from pipelines where project_id = $1", p.0.id)?.unwrap_or(0) >= 30 {
        return Err(bad("Tối đa 30 pipeline mỗi dự án"));
    }
    let r = row!(
        &st.pg,
        "insert into pipelines(project_id, name, position, filter, processors, enabled) values ($1,$2,$3,$4,$5,$6) returning id",
        p.0.id, name(&b.name)?, b.position, &b.filter, json!(b.processors), b.enabled
    )?;
    st.pipeline_cache.remove(&p.0.id);
    p.audit(&st, "pipeline.created", &b.name, json!({})).await?;
    Ok(Json(r.unwrap_or_default()))
}

pub async fn update_pipeline(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<PipelineBody>) -> Out {
    Pipeline::compile(&b.filter, &b.processors).map_err(bad)?;
    found(exec!(
        &st.pg,
        "update pipelines set name = $3, position = $4, filter = $5, processors = $6, enabled = $7 where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, b.position, &b.filter, json!(b.processors), b.enabled
    )?)?;
    st.pipeline_cache.remove(&p.0.id);
    p.audit(&st, "pipeline.updated", &b.name, json!({})).await?;
    ok()
}

async fn delete_pipeline(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from pipelines where id = $1 and project_id = $2", id, p.0.id)?)?;
    st.pipeline_cache.remove(&p.0.id);
    p.audit(&st, "pipeline.deleted", id, json!({})).await?;
    ok()
}

#[derive(Deserialize)]
struct TestPipeline {
    #[serde(default)]
    filter: String,
    processors: Vec<Processor>,
    sample: String,
}

async fn test_pipeline(_: Project, Json(b): Json<TestPipeline>) -> Out {
    let p = Pipeline::compile(&b.filter, &b.processors).map_err(bad)?;
    let mut r = LogRecord { ts: crate::ingest::now_ms(), level: "info".into(), body: vmonitor_common::text::truncate(&b.sample, 64 * 1024).into(), ..Default::default() };
    let kept = p.apply(&mut r);
    Ok(Json(json!({"kept": kept, "record": r})))
}

// ---------- Data mapping ----------

const FORMATS: [&str; 9] = ["bytes", "bits", "percent", "duration_ms", "duration_s", "date_ms", "date_s", "number", "text"];

async fn mappings(State(st): State<St>, Project(a, _): Project) -> Out {
    list(rows!(&st.pg, "select field, format, label from field_mappings where project_id = $1 order by field", a.id)?)
}

#[derive(Deserialize)]
pub struct Mapping {
    field: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    label: String,
}

pub async fn save_mapping(State(st): State<St>, p: Project, Json(b): Json<Mapping>) -> Out {
    if !FORMATS.contains(&b.format.as_str()) {
        return Err(bad("Định dạng không hỗ trợ"));
    }
    exec!(
        &st.pg,
        "insert into field_mappings(project_id, field, format, label) values ($1,$2,$3,$4) on conflict (project_id, field) do update set format = excluded.format, label = excluded.label",
        p.0.id, name(&b.field)?, &b.format, b.label.trim()
    )?;
    p.audit(&st, "mapping.saved", &b.field, json!({"format": b.format})).await?;
    ok()
}

async fn delete_mapping(State(st): State<St>, p: Project, Json(b): Json<Mapping>) -> Out {
    found(exec!(&st.pg, "delete from field_mappings where project_id = $1 and field = $2", p.0.id, &b.field)?)?;
    p.audit(&st, "mapping.deleted", &b.field, json!({})).await?;
    ok()
}

// ---------- SLO ----------

async fn with_status(st: &St, project: Uuid, mut s: Value) -> Result<Value> {
    let src: SloSource = serde_json::from_value(s["source"].clone()).map_err(|e| crate::error::Error::Internal(e.into()))?;
    let status = query::slo_status(st, project, &src, s["target_percent"].as_f64().unwrap_or(99.0), s["window_days"].as_i64().unwrap_or(30) as i32).await?;
    s["status"] = json!(status);
    Ok(s)
}

async fn slos(State(st): State<St>, Project(a, _): Project) -> Out {
    let l = rows!(&st.pg, "select id, name, source, target_percent, window_days from slos where project_id = $1 order by name", a.id)?;
    let mut out = vec![];
    for r in futures_util::future::join_all(l.into_iter().map(|s| with_status(&st, a.id, s))).await {
        out.push(r?);
    }
    list(out)
}

async fn slo(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let s = row!(&st.pg, "select id, name, source, target_percent, window_days from slos where id = $1 and project_id = $2", id, a.id)?.ok_or_else(not_found)?;
    Ok(Json(with_status(&st, a.id, s).await?))
}

#[derive(Deserialize)]
struct SloBody {
    name: String,
    source: SloSource,
    target_percent: f64,
    window_days: i32,
}

async fn create_slo(State(st): State<St>, p: Project, Json(b): Json<SloBody>) -> Out {
    p.0.quotas(&st).await?.require("slo", "báo cáo SLO/SLA")?;
    if let SloSource::Check { check_id, .. } = &b.source {
        scalar!(Uuid, &st.pg, "select id from checks where id = $1 and project_id = $2", check_id, p.0.id)?.ok_or_else(|| bad("Bài kiểm tra không thuộc dự án"))?;
    }
    if scalar!(i64, &st.pg, "select count(*) from slos where project_id = $1", p.0.id)?.unwrap_or(0) >= 50 {
        return Err(bad("Tối đa 50 SLO mỗi dự án"));
    }
    let r = row!(
        &st.pg,
        "insert into slos(project_id, name, source, target_percent, window_days) values ($1,$2,$3,$4,$5) returning id",
        p.0.id, name(&b.name)?, json!(b.source), b.target_percent, b.window_days
    )?;
    p.audit(&st, "slo.created", &b.name, json!({"target": b.target_percent})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn delete_slo(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from slos where id = $1 and project_id = $2", id, p.0.id)?)?;
    p.audit(&st, "slo.deleted", id, json!({})).await?;
    ok()
}

// ---------- Lưu trữ vStorage ----------

async fn archive_info(State(st): State<St>, Project(a, _): Project) -> Out {
    let c = row!(&st.pg, "select enabled, endpoint, region, bucket, prefix, archived_until, last_error from archive_configs where project_id = $1", a.id)?;
    let s = row!(&st.pg, "select count(*) as files, coalesce(sum(row_count),0)::bigint as row_count, coalesce(sum(byte_count),0)::bigint as bytes, min(hour) as first, max(hour) as last from archive_files where project_id = $1", a.id)?;
    let jobs = rows!(&st.pg, "select id, from_ts, to_ts, query, keep_days, status, row_count, error, created_by, created_at from rehydrations where project_id = $1 order by created_at desc limit 50", a.id)?;
    Ok(Json(json!({"config": c, "stats": s, "rehydrations": jobs})))
}

#[derive(Deserialize)]
struct ArchiveBody {
    enabled: bool,
    endpoint: String,
    region: String,
    bucket: String,
    #[serde(default)]
    prefix: String,
    /// Để trống để giữ thông tin xác thực cũ (chỉ khi không đổi endpoint).
    #[serde(default)]
    access_key: String,
    #[serde(default)]
    secret_key: String,
}

async fn save_archive(State(st): State<St>, p: Project, Json(b): Json<ArchiveBody>) -> Out {
    p.require(Role::Admin)?;
    p.0.quotas(&st).await?.require("archive", "lưu trữ log dài hạn trên vStorage")?;
    if b.bucket.is_empty() || !b.bucket.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) {
        return Err(bad("Tên bucket không hợp lệ"));
    }
    let cred = if b.secret_key.is_empty() {
        let old: Option<(String, Vec<u8>)> = sqlx::query_as("select endpoint, credentials_enc from archive_configs where project_id = $1").bind(p.0.id).fetch_optional(&st.pg).await?;
        match old {
            Some((e, c)) if e == b.endpoint => st.sealer.open_json(&c)?,
            _ => return Err(bad("Cần nhập access key và secret key")),
        }
    } else {
        Credentials { access_key: b.access_key.trim().into(), secret_key: b.secret_key.trim().into() }
    };
    let bucket = Bucket { endpoint: b.endpoint.trim().into(), region: b.region.trim().into(), bucket: b.bucket.clone(), cred, allow_private: st.cfg.allow_private_egress };
    archive::test_bucket(&bucket, &b.prefix).await.map_err(|e| bad(format!("Không dùng được kho lưu trữ: {e:#}")))?;
    exec!(
        &st.pg,
        "insert into archive_configs(project_id, enabled, endpoint, region, bucket, prefix, credentials_enc) values ($1,$2,$3,$4,$5,$6,$7)
         on conflict (project_id) do update set enabled = excluded.enabled, endpoint = excluded.endpoint, region = excluded.region, bucket = excluded.bucket,
           prefix = excluded.prefix, credentials_enc = excluded.credentials_enc, last_error = ''",
        p.0.id, b.enabled, &bucket.endpoint, &bucket.region, &b.bucket, b.prefix.trim(), st.sealer.seal_json(&bucket.cred)
    )?;
    p.audit(&st, "archive.saved", &b.bucket, json!({"enabled": b.enabled})).await?;
    ok()
}

/// Chỉ gỡ cấu hình; các tệp đã lưu trong bucket của khách được giữ nguyên.
async fn delete_archive(State(st): State<St>, p: Project) -> Out {
    p.require(Role::Admin)?;
    found(exec!(&st.pg, "delete from archive_configs where project_id = $1", p.0.id)?)?;
    p.audit(&st, "archive.deleted", "", json!({})).await?;
    ok()
}

#[derive(Deserialize)]
struct RehydrateBody {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    #[serde(default)]
    query: String,
    keep_days: i32,
}

async fn create_rehydration(State(st): State<St>, p: Project, Json(b): Json<RehydrateBody>) -> Out {
    p.0.quotas(&st).await?.require("rehydrate", "nạp lại log từ vStorage")?;
    crate::logquery::parse(&b.query).map_err(bad)?;
    if b.to <= b.from || b.to - b.from > chrono::Duration::days(31) {
        return Err(bad("Khoảng nạp lại tối đa 31 ngày"));
    }
    if scalar!(i64, &st.pg, "select count(*) from rehydrations where project_id = $1 and status in ('queued','running')", p.0.id)?.unwrap_or(0) >= 3 {
        return Err(bad("Đang có quá nhiều yêu cầu nạp lại, vui lòng đợi"));
    }
    let r = row!(
        &st.pg,
        "insert into rehydrations(project_id, from_ts, to_ts, query, keep_days, created_by) values ($1,$2,$3,$4,$5,$6) returning id",
        p.0.id, b.from, b.to, &b.query, b.keep_days, &p.1.email
    )?;
    p.audit(&st, "archive.rehydrate", format!("{} → {}", b.from, b.to), json!({"query": b.query})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn delete_rehydration(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    found(exec!(&st.pg, "delete from rehydrations where id = $1 and project_id = $2 and status in ('done','failed')", id, p.0.id)?)?;
    archive::purge(&st, p.0.id, id).await?;
    p.audit(&st, "archive.rehydration_deleted", id, json!({})).await?;
    ok()
}
