//! Tiếp nhận telemetry: xác thực khóa, áp hạn mức, chuẩn hóa rồi ghi ClickHouse.

pub mod agent;
pub mod otlp;
pub mod prom;
pub mod rum;

use crate::{
    crypto, exec,
    error::{Error, Result},
    logmetrics,
    logquery::normalize_level,
    pipeline::{self, Fnv, LogRecord, Pipeline, Processor},
    quota::{self, Quotas},
    scalar,
    state::St,
};
use axum::http::{HeaderMap, StatusCode};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    sync::{atomic::AtomicI64, atomic::Ordering::Relaxed, Arc},
    time::{Duration, Instant},
};
use uuid::Uuid;
use vmonitor_common::text::truncate;

pub const GB: i64 = 1 << 30;
const MAX_BODY: u64 = 64 << 20;
const MAX_LOG_BYTES: usize = 256 * 1024;
const MAX_VALUE: usize = 8 * 1024;

pub struct IngestCtx {
    pub org: Uuid,
    pub project: Uuid,
    pub kind: String,
    pub origins: Vec<String>,
    pub quotas: Quotas,
}

/// Số phần tử nhận, từ chối, và lý do đầu tiên.
#[derive(Default, Debug, Serialize)]
pub struct Outcome {
    pub accepted: usize,
    pub rejected: usize,
    pub message: String,
}

impl Outcome {
    pub fn reject(&mut self, n: usize, m: impl Into<String>) {
        self.rejected += n;
        if self.message.is_empty() {
            self.message = m.into();
        }
    }
}

fn err(s: StatusCode, code: &'static str, m: &str) -> Error {
    Error::Api(s, code, m.into())
}

pub fn key_from(headers: &HeaderMap) -> Option<String> {
    let h = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
    h("x-vm-key")
        .or_else(|| h("authorization").and_then(|v| v.strip_prefix("Bearer ")))
        .map(|s| s.trim().to_string())
}

/// Xác thực khóa ingest, cache 15 giây kể cả khóa sai.
pub async fn authorize(st: &St, key: Option<String>, kind: &str) -> Result<Arc<IngestCtx>> {
    let bad_key = || err(StatusCode::UNAUTHORIZED, "invalid_key", "Khóa ingest không hợp lệ hoặc đã bị thu hồi");
    let hash = crypto::hash_token(&key.filter(|k| k.len() < 200).ok_or_else(bad_key)?);
    let cached = st.ingest_cache.get(&hash).filter(|e| e.0.elapsed() < Duration::from_secs(15)).map(|e| e.1.clone());
    let ctx = match cached {
        Some(c) => c,
        None => {
            let r: Option<(Uuid, Uuid, String, Vec<String>)> = sqlx::query_as(
                "update ingest_keys k set last_used_at = now() from projects p join orgs o on o.id = p.org_id
                 left join orgs r on r.id = o.parent_id
                 where k.key_hash = $1 and p.id = k.project_id and o.status = 'active' and coalesce(r.status,'active') = 'active'
                 returning p.org_id, p.id, k.kind, k.allowed_origins",
            )
            .bind(&hash)
            .fetch_optional(&st.pg)
            .await?;
            let c = match r {
                Some((org, project, kind, origins)) => {
                    let quotas = quota::effective(st, org).await?;
                    Some(Arc::new(IngestCtx { org, project, kind, origins, quotas }))
                }
                None => None,
            };
            st.ingest_cache.insert(hash, (Instant::now(), c.clone()));
            c
        }
    };
    ctx.filter(|c| c.kind == kind).ok_or_else(bad_key)
}

/// Giải nén body theo Content-Encoding với giới hạn kích thước sau giải nén.
pub fn decode_body(headers: &HeaderMap, body: &[u8]) -> Result<Vec<u8>> {
    let enc = headers.get("content-encoding").and_then(|v| v.to_str().ok()).unwrap_or("identity");
    let mut out = Vec::new();
    match enc {
        "" | "identity" => return Ok(body.to_vec()),
        "gzip" => {
            flate2::read::MultiGzDecoder::new(body)
                .take(MAX_BODY + 1)
                .read_to_end(&mut out)
                .map_err(|_| err(StatusCode::BAD_REQUEST, "bad_encoding", "Dữ liệu gzip hỏng"))?;
        }
        "snappy" => {
            let n = snap::raw::decompress_len(body).unwrap_or(usize::MAX);
            if n as u64 > MAX_BODY {
                return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "Dữ liệu quá lớn"));
            }
            out = snap::raw::Decoder::new()
                .decompress_vec(body)
                .map_err(|_| err(StatusCode::BAD_REQUEST, "bad_encoding", "Dữ liệu snappy hỏng"))?;
        }
        _ => return Err(err(StatusCode::UNSUPPORTED_MEDIA_TYPE, "bad_encoding", "Kiểu nén không hỗ trợ")),
    }
    if out.len() as u64 > MAX_BODY {
        return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "Dữ liệu quá lớn"));
    }
    Ok(out)
}

/// Lỗi ghi kho dữ liệu trả 503 để agent và SDK tự gửi lại.
pub fn storage(e: anyhow::Error) -> Error {
    tracing::error!(error = format!("{e:#}"), "ghi telemetry thất bại");
    err(StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable", "Kho dữ liệu tạm thời không sẵn sàng")
}

async fn month_counter(st: &St, org: Uuid, kind: &str) -> Result<Arc<AtomicI64>> {
    if let Some(c) = st.month_usage.get(&(org, kind.to_string())) {
        return Ok(c.clone());
    }
    let n = month_total(st, org, kind).await?;
    Ok(st.month_usage.entry((org, kind.to_string())).or_insert_with(|| Arc::new(AtomicI64::new(n))).clone())
}

pub async fn month_total(st: &St, org: Uuid, kind: &str) -> Result<i64> {
    Ok(scalar!(
        i64,
        &st.pg,
        "select coalesce(sum(amount),0)::bigint from usage_daily
         where org_id = $1 and kind = $2 and day >= date_trunc('month', now() at time zone 'utc')::date",
        org, kind
    )?
    .unwrap_or(0))
}

/// Cộng lượng dùng nếu còn hạn mức tháng.
async fn consume(st: &St, c: &IngestCtx, kind: &str, amount: i64, limit: i64) -> Result<bool> {
    let ctr = month_counter(st, c.org, kind).await?;
    if limit != quota::UNLIMITED && ctr.load(Relaxed) + amount > limit {
        return Ok(false);
    }
    ctr.fetch_add(amount, Relaxed);
    *st.pending_usage.entry((c.org, c.project, kind.into())).or_insert(0) += amount;
    Ok(true)
}

/// Ghi lượng dùng đang chờ xuống PostgreSQL và đồng bộ lại tổng tháng.
pub async fn flush_usage(st: &St) -> Result<()> {
    let keys: Vec<_> = st.pending_usage.iter().map(|e| e.key().clone()).collect();
    for k in keys {
        let Some((_, n)) = st.pending_usage.remove(&k) else { continue };
        let r = exec!(
            &st.pg,
            "insert into usage_daily(org_id, project_id, day, kind, amount)
             select $1,$2,(now() at time zone 'utc')::date,$3,$4 where exists (select 1 from orgs where id = $1)
             on conflict (org_id, project_id, day, kind) do update set amount = usage_daily.amount + excluded.amount",
            k.0, k.1, &k.2, n
        );
        if let Err(e) = r {
            // Chưa ghi được thì trả lại hàng đợi, không làm mất số liệu tính cước.
            *st.pending_usage.entry(k).or_insert(0) += n;
            return Err(e.into());
        }
    }
    let ctrs: Vec<_> = st.month_usage.iter().map(|e| (e.key().clone(), e.value().clone())).collect();
    for ((org, kind), c) in ctrs {
        let pending: i64 = st.pending_usage.iter().filter(|e| e.key().0 == org && e.key().2 == kind).map(|e| *e.value()).sum();
        c.store(month_total(st, org, &kind).await? + pending, Relaxed);
    }
    Ok(())
}

/// Danh mục các thực thể bị giới hạn số lượng.
#[derive(Clone, Copy)]
struct Catalog {
    kind: &'static str,
    quota: &'static str,
    table: &'static str,
    window: &'static str,
    label: &'static str,
}
const HOSTS: Catalog = Catalog { kind: "host", quota: "hosts", table: "hosts", window: "24 hours", label: "số host" };
const METRICS: Catalog = Catalog { kind: "metric", quota: "metrics", table: "metric_catalog", window: "7 days", label: "số metric" };
const SOURCES: Catalog = Catalog { kind: "source", quota: "log_sources", table: "log_sources", window: "7 days", label: "số nguồn log" };

/// Cho phép thực thể đã biết, hoặc đăng ký thực thể mới nếu còn hạn mức của tổ chức.
async fn admit(st: &St, c: &IngestCtx, cat: Catalog, name: &str) -> Result<bool> {
    let key = (c.project, cat.kind, name.to_string());
    if let Some(t) = st.known.get(&key) {
        if t.elapsed() < Duration::from_secs(60) {
            return Ok(true);
        }
    }
    let denied = (c.project, "denied", format!("{}:{name}", cat.kind));
    if st.known.get(&denied).is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
        return Ok(false);
    }
    let limit = c.quotas.get(cat.quota);
    let n = sqlx::query(&format!(
        "insert into {t}(project_id, name) select $1, $2
         where exists (select 1 from {t} where project_id = $1 and name = $2 and last_seen > now() - interval '{w}')
            or $3 = -1
            or (select count(*) from {t} x join projects p on p.id = x.project_id
                where p.org_id = $4 and x.last_seen > now() - interval '{w}') < $3
         on conflict (project_id, name) do update set last_seen = now()",
        t = cat.table,
        w = cat.window
    ))
    .bind(c.project)
    .bind(name)
    .bind(limit)
    .bind(c.org)
    .execute(&st.pg)
    .await?
    .rows_affected();
    st.known.insert(if n > 0 { key } else { denied }, Instant::now());
    Ok(n > 0)
}

// ---------- Metrics ----------

#[derive(Default, Clone, Debug)]
pub struct Sample {
    pub name: String,
    pub host: String,
    pub service: String,
    pub labels: BTreeMap<String, String>,
    /// gauge | counter (tích lũy) | delta
    pub kind: &'static str,
    pub unit: String,
    pub ts: i64,
    pub value: f64,
}

pub fn ts_str(ms: i64) -> String {
    format!("{}.{:03}", ms.div_euclid(1000), ms.rem_euclid(1000))
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Thời gian hợp lệ: trong hạn giữ dữ liệu và không vượt quá 10 phút trong tương lai.
fn ts_ok(ts: i64, retention_days: i64) -> bool {
    let now = now_ms();
    ts > now - retention_days * 86_400_000 && ts < now + 600_000
}

fn expires(ts: i64, retention_days: i64) -> i64 {
    ts / 1000 + retention_days * 86400
}

pub async fn write_metrics(st: &St, c: &IngestCtx, samples: Vec<Sample>) -> Result<Outcome> {
    let mut out = Outcome::default();
    if !c.quotas.has("metrics") {
        out.reject(samples.len(), "Gói dịch vụ chưa bao gồm Metric");
        return Ok(out);
    }
    let ret = c.quotas.retention("metric");
    let mut names: HashMap<String, bool> = HashMap::new();
    let mut hosts: HashMap<String, bool> = HashMap::new();
    let mut units: BTreeMap<String, (String, &'static str)> = BTreeMap::new();
    let mut rows = Vec::with_capacity(samples.len());
    for mut s in samples {
        if s.name.is_empty() || s.name.len() > 200 || !s.value.is_finite() || !ts_ok(s.ts, ret) {
            out.reject(1, "Tên metric, giá trị hoặc thời gian không hợp lệ");
            continue;
        }
        s.host = truncate(&s.host, 253).into();
        while s.labels.len() > 32 {
            s.labels.pop_last();
        }
        let ok = match names.get(&s.name) {
            Some(b) => *b,
            None => {
                let b = admit(st, c, METRICS, &s.name).await?;
                names.insert(s.name.clone(), b);
                b
            }
        };
        if !ok {
            out.reject(1, format!("Vượt hạn mức {}", METRICS.label));
            continue;
        }
        if !s.host.is_empty() {
            let ok = match hosts.get(&s.host) {
                Some(b) => *b,
                None => {
                    let b = admit(st, c, HOSTS, &s.host).await?;
                    hosts.insert(s.host.clone(), b);
                    b
                }
            };
            if !ok {
                out.reject(1, format!("Vượt hạn mức {}", HOSTS.label));
                continue;
            }
        }
        units.entry(s.name.clone()).or_insert_with(|| (s.unit.clone(), s.kind));
        let mut h = Fnv::new();
        for p in [&s.name, &s.host, &s.service] {
            h.write(p.as_bytes());
            h.write(&[0]);
        }
        for (k, v) in &mut s.labels {
            *v = truncate(v, 512).into();
            h.write(k.as_bytes());
            h.write(&[1]);
            h.write(v.as_bytes());
            h.write(&[0]);
        }
        rows.push(json!({
            "project_id": c.project, "name": s.name, "host": s.host, "service": s.service, "series": h.0,
            "labels": s.labels, "kind": s.kind, "ts": ts_str(s.ts), "value": s.value, "expires": expires(s.ts, ret),
        }));
    }
    for (name, (unit, kind)) in units {
        // Chỉ cập nhật mô tả khi metric vừa được làm mới trong danh mục.
        let mark = (c.project, "unit", name.clone());
        if st.known.get(&mark).is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
            exec!(
                &st.pg,
                "update metric_catalog set unit = case when $3 = '' then unit else $3 end, kind = $4 where project_id = $1 and name = $2",
                c.project, &name, &unit, kind
            )?;
            st.known.insert(mark, Instant::now());
        }
    }
    st.ch.insert("metrics", &rows).await.map_err(storage)?;
    out.accepted = rows.len();
    *st.pending_usage.entry((c.org, c.project, "samples".into())).or_insert(0) += rows.len() as i64;
    Ok(out)
}

// ---------- Logs ----------

pub async fn pipelines(st: &St, project: Uuid) -> Result<Arc<Vec<Pipeline>>> {
    if let Some(e) = st.pipeline_cache.get(&project) {
        if e.0.elapsed() < Duration::from_secs(10) {
            return Ok(e.1.clone());
        }
    }
    let list: Vec<(String, Value)> =
        sqlx::query_as("select filter, processors from pipelines where project_id = $1 and enabled order by position, name")
            .bind(project)
            .fetch_all(&st.pg)
            .await?;
    let v = Arc::new(
        list.into_iter()
            .filter_map(|(f, p)| Pipeline::compile(&f, &serde_json::from_value::<Vec<Processor>>(p).ok()?).ok())
            .collect::<Vec<_>>(),
    );
    st.pipeline_cache.insert(project, (Instant::now(), v.clone()));
    Ok(v)
}

pub fn log_size(r: &LogRecord) -> i64 {
    (r.body.len() + r.attrs.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>()) as i64
}

pub fn log_row(project: Uuid, r: &LogRecord, expires: i64, rehydration: Option<Uuid>) -> Value {
    let (level, num) = normalize_level(&r.level);
    json!({
        "project_id": project, "ts": ts_str(r.ts), "id": Uuid::now_v7(), "level": level, "level_num": num,
        "source": r.source, "host": r.host, "service": r.service, "body": r.body, "attrs": r.attrs,
        "trace_id": r.trace_id, "span_id": r.span_id, "pattern": pipeline::pattern_hash(&r.body),
        "rehydration": rehydration, "expires": expires,
    })
}

pub async fn write_logs(st: &St, c: &IngestCtx, logs: Vec<LogRecord>) -> Result<Outcome> {
    let mut out = Outcome::default();
    if !c.quotas.has("log_gb") {
        out.reject(logs.len(), "Gói dịch vụ chưa bao gồm Log");
        return Ok(out);
    }
    let ret = c.quotas.retention("log");
    let pipes = if c.quotas.has("pipeline") { pipelines(st, c.project).await? } else { Arc::default() };
    let derived = if c.quotas.has("metrics") { logmetrics::load(st, c.project).await? } else { Arc::default() };
    let mut sources: HashMap<String, bool> = HashMap::new();
    let (mut rows, mut errors, mut bytes) = (vec![], vec![], 0i64);
    let mut acc = logmetrics::Acc::default();
    for mut r in logs {
        r.body = truncate(&r.body, MAX_LOG_BYTES).into();
        // Tính cước theo dữ liệu gửi lên, trước khi pipeline biến đổi.
        bytes += log_size(&r);
        r.level = normalize_level(&r.level).0.into();
        if !pipes.iter().all(|p| p.apply(&mut r)) {
            out.accepted += 1; // pipeline chủ động bỏ, không phải lỗi
            continue;
        }
        if !ts_ok(r.ts, ret) {
            out.reject(1, "Thời gian log nằm ngoài thời hạn lưu trữ");
            continue;
        }
        if r.source.is_empty() {
            r.source = [&r.service, &r.host].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| "default".into());
        }
        for f in [&mut r.source, &mut r.host, &mut r.service] {
            *f = truncate(f, 200).into();
        }
        while r.attrs.len() > pipeline::MAX_ATTRS {
            r.attrs.pop_last();
        }
        r.attrs.values_mut().filter(|v| v.len() > MAX_VALUE).for_each(|v| *v = truncate(v, MAX_VALUE).into());
        let ok = match sources.get(&r.source) {
            Some(b) => *b,
            None => {
                let b = admit(st, c, SOURCES, &r.source).await?;
                sources.insert(r.source.clone(), b);
                b
            }
        };
        if !ok {
            out.reject(1, format!("Vượt hạn mức {}", SOURCES.label));
            continue;
        }
        if let Some(t) = r.attrs.get("exception.type") {
            let get = |k: &str| r.attrs.get(k).cloned().unwrap_or_default();
            errors.push(ErrorRow {
                ts: r.ts,
                origin: "log".into(),
                service: r.service.clone(),
                kind: t.clone(),
                message: get("exception.message"),
                stack: get("exception.stacktrace"),
                trace_id: r.trace_id.clone(),
                span_id: r.span_id.clone(),
                ..Default::default()
            });
        }
        for m in derived.iter() {
            m.observe(&r, &mut acc);
        }
        rows.push(log_row(c.project, &r, expires(r.ts, ret), None));
    }
    let limit = c.quotas.get("log_gb");
    let limit = if limit == quota::UNLIMITED { limit } else { limit * GB };
    if !consume(st, c, "log_bytes", bytes, limit).await? {
        out.reject(rows.len(), "Đã dùng hết dung lượng log trong tháng của gói");
        return Ok(out);
    }
    st.ch.insert("logs", &rows).await.map_err(storage)?;
    write_errors(st, c, errors, ret).await?;
    let samples = logmetrics::samples(acc);
    if !samples.is_empty() {
        // Log đã ghi xong; lỗi ở đây không được trả về vì client sẽ gửi lại và tạo log trùng.
        if let Err(e) = write_metrics(st, c, samples).await {
            tracing::warn!(project = %c.project, error = e.message(), "không ghi được metric từ log");
        }
    }
    out.accepted += rows.len();
    Ok(out)
}

// ---------- Errors ----------

#[derive(Default, Clone, Debug)]
pub struct ErrorRow {
    pub ts: i64,
    pub origin: String,
    pub service: String,
    pub kind: String,
    pub message: String,
    pub stack: String,
    pub operation: String,
    pub trace_id: String,
    pub span_id: String,
    pub release: String,
}

/// Gom lỗi theo loại và các khung stack đầu, bỏ số dòng và địa chỉ thay đổi giữa các bản build.
pub fn fingerprint(e: &ErrorRow) -> u64 {
    let mut h = Fnv::new();
    h.write(e.service.as_bytes());
    h.write(&[0]);
    h.write(e.kind.as_bytes());
    let frames: Vec<&str> = e
        .stack
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.starts_with("at ") || l.starts_with("File ") || l.starts_with('#') || l.contains("(") && l.contains(':') || l.contains('@')
        })
        .take(5)
        .collect();
    if frames.is_empty() {
        h.write(&pipeline::pattern_hash(&e.message).to_le_bytes());
    }
    for f in frames {
        h.write(&f.bytes().filter(|b| !b.is_ascii_digit()).collect::<Vec<_>>());
        h.write(&[0]);
    }
    h.0
}

pub async fn write_errors(st: &St, c: &IngestCtx, list: Vec<ErrorRow>, ret: i64) -> Result<()> {
    let rows: Vec<Value> = list
        .iter()
        .map(|e| {
            json!({
                "project_id": c.project, "ts": ts_str(e.ts), "fingerprint": fingerprint(e), "origin": e.origin,
                "service": e.service, "type": truncate(&e.kind, 300), "message": truncate(&e.message, 4000),
                "stack": truncate(&e.stack, 32_000), "operation": truncate(&e.operation, 500), "trace_id": e.trace_id,
                "span_id": e.span_id, "release": e.release, "expires": expires(e.ts, ret),
            })
        })
        .collect();
    st.ch.insert("errors", &rows).await.map_err(storage)
}

// ---------- Spans ----------

pub struct SpanRow {
    pub row: Value,
    pub start_ms: i64,
    pub error: Option<ErrorRow>,
}

pub async fn write_spans(st: &St, c: &IngestCtx, spans: Vec<SpanRow>) -> Result<Outcome> {
    let mut out = Outcome::default();
    if !c.quotas.has("spans_million") {
        out.reject(spans.len(), "Gói dịch vụ chưa bao gồm vAPM");
        return Ok(out);
    }
    let ret = c.quotas.retention("trace");
    let (mut rows, mut errors) = (vec![], vec![]);
    for mut s in spans {
        if !ts_ok(s.start_ms, ret) {
            out.reject(1, "Thời gian span nằm ngoài thời hạn lưu trữ");
            continue;
        }
        s.row["project_id"] = json!(c.project);
        s.row["expires"] = json!(expires(s.start_ms, ret));
        rows.push(s.row);
        errors.extend(s.error);
    }
    let limit = c.quotas.get("spans_million");
    let limit = if limit == quota::UNLIMITED { limit } else { limit * 1_000_000 };
    if !consume(st, c, "spans", rows.len() as i64, limit).await? {
        out.reject(rows.len(), "Đã dùng hết số span trong tháng của gói");
        return Ok(out);
    }
    st.ch.insert("spans", &rows).await.map_err(storage)?;
    write_errors(st, c, errors, ret).await?;
    out.accepted = rows.len();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_ignores_line_numbers() {
        let e = |stack: &str, msg: &str| ErrorRow { kind: "E".into(), stack: stack.into(), message: msg.into(), ..Default::default() };
        assert_eq!(fingerprint(&e("E: x\n  at foo (a.js:10:2)", "a")), fingerprint(&e("E: y\n  at foo (a.js:12:9)", "b")));
        assert_ne!(fingerprint(&e("at foo (a.js:1)", "")), fingerprint(&e("at bar (a.js:1)", "")));
        assert_eq!(fingerprint(&e("", "order 12 failed")), fingerprint(&e("", "order 77 failed")));
    }

    #[test]
    fn gzip_bomb_is_rejected() {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::best());
        let chunk = vec![0u8; 1 << 20];
        for _ in 0..70 {
            e.write_all(&chunk).unwrap();
        }
        let b = e.finish().unwrap();
        let mut h = HeaderMap::new();
        h.insert("content-encoding", "gzip".parse().unwrap());
        assert!(decode_body(&h, &b).is_err());
    }

    #[test]
    fn timestamps() {
        assert_eq!(ts_str(1735689600005), "1735689600.005");
    }
}
