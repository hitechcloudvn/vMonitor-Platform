//! Truy vấn telemetry trên ClickHouse, dùng chung cho API, dashboard và cảnh báo.

use crate::{
    ch::Params,
    error::{bad, Result},
    logquery,
    state::St,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

/// Khoảng thời gian, epoch mili giây.
#[derive(Deserialize, Clone, Copy, Debug)]
pub struct Range {
    pub from: i64,
    pub to: i64,
}

pub const DAY: i64 = 86_400_000;

impl Range {
    pub fn last(ms: i64) -> Self {
        let to = crate::ingest::now_ms();
        Self { from: to - ms, to }
    }

    pub fn check(&self, max_days: i64) -> Result<()> {
        if self.from <= 0 || self.to <= self.from || self.to > 4_102_444_800_000 {
            return Err(bad("Khoảng thời gian không hợp lệ"));
        }
        if self.to - self.from > max_days * DAY + 60_000 {
            return Err(bad(format!("Khoảng thời gian tối đa {max_days} ngày")));
        }
        Ok(())
    }

    /// Bước gộp (giây) để biểu đồ có khoảng 240 điểm, làm tròn về mốc dễ đọc.
    pub fn step(&self) -> i64 {
        const NICE: [i64; 14] = [10, 20, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600, 43200, 86400];
        let want = (self.to - self.from) / 1000 / 240;
        NICE.into_iter().find(|s| *s >= want).unwrap_or(86400)
    }

    pub fn params(&self, project: Uuid) -> Params {
        Params::new().set("p", project).set("from", self.from).set("to", self.to)
    }
}

/// Điều kiện dự án và thời gian cho một bảng.
pub fn scope(col: &str) -> String {
    format!("project_id = {{p:UUID}} AND {col} >= fromUnixTimestamp64Milli({{from:Int64}}) AND {col} < fromUnixTimestamp64Milli({{to:Int64}})")
}

fn bucket(col: &str, step: i64) -> String {
    format!("intDiv(toUnixTimestamp({col}), {step}) * {step}")
}

// ---------- Metrics ----------

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct MetricQuery {
    pub name: String,
    #[serde(default)]
    pub agg: Agg,
    #[serde(default)]
    pub filters: Vec<LabelFilter>,
    #[serde(default)]
    pub group_by: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Agg {
    #[default]
    Avg,
    Min,
    Max,
    Sum,
    Last,
    P95,
    Count,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct LabelFilter {
    pub label: String,
    #[serde(default)]
    pub not: bool,
    /// Hỗ trợ `*`.
    pub value: String,
}

fn label_col(l: &str, p: &mut Params) -> String {
    match l {
        "host" | "service" => format!("toString({l})"),
        _ => format!("labels[{}]", p.string(l)),
    }
}

impl MetricQuery {
    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() || self.group_by.len() > 5 || self.filters.len() > 20 {
            return Err(bad("Truy vấn metric không hợp lệ (tối đa 5 nhóm, 20 bộ lọc)"));
        }
        Ok(())
    }

    fn filters(&self, p: &mut Params) -> String {
        let mut s = String::new();
        for f in &self.filters {
            let col = label_col(&f.label, p);
            let v = p.string(&f.value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_").replace('*', "%"));
            s += &format!(" AND {col} {} {v}", if f.not { "NOT LIKE" } else { "LIKE" });
        }
        s
    }

    fn groups(&self, p: &mut Params) -> String {
        if self.group_by.is_empty() {
            return "[]::Array(String)".into();
        }
        format!("[{}]", self.group_by.iter().map(|g| label_col(g, p)).collect::<Vec<_>>().join(","))
    }

    /// Hàm gộp trong một chuỗi và giữa các chuỗi.
    fn aggs(&self) -> (&'static str, &'static str) {
        match self.agg {
            Agg::Avg => ("avg(value)", "avg(x)"),
            Agg::Min => ("min(value)", "min(x)"),
            Agg::Max => ("max(value)", "max(x)"),
            Agg::Sum => ("avg(value)", "sum(x)"),
            Agg::Last => ("argMax(value, ts)", "avg(x)"),
            Agg::P95 => ("quantile(0.95)(value)", "quantile(0.95)(x)"),
            Agg::Count => ("count()", "sum(x)"),
        }
    }

    pub fn label(&self, g: &[String]) -> String {
        self.group_by.iter().zip(g).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ")
    }
}

#[derive(Serialize, Debug)]
pub struct Series {
    pub name: String,
    pub points: Vec<(i64, f64)>,
}

#[derive(Serialize, Debug)]
pub struct MetricResult {
    pub unit: String,
    /// Metric tích lũy được tự động đổi sang tốc độ mỗi giây.
    pub rate: bool,
    pub step: i64,
    pub truncated: bool,
    pub series: Vec<Series>,
}

const MAX_SERIES: usize = 60;

async fn metric_meta(st: &St, project: Uuid, name: &str) -> Result<(String, String)> {
    let r: Option<(String, String)> =
        sqlx::query_as("select unit, kind from metric_catalog where project_id = $1 and name = $2").bind(project).bind(name).fetch_optional(&st.pg).await?;
    Ok(r.unwrap_or_else(|| (String::new(), "gauge".into())))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

pub async fn metric_range(st: &St, project: Uuid, q: &MetricQuery, r: Range) -> Result<MetricResult> {
    q.validate()?;
    let (unit, kind) = metric_meta(st, project, &q.name).await?;
    let step = r.step();
    let rate = kind != "gauge" && q.agg != Agg::Count;
    let mut p = Params::new().set("p", project).set("n", &q.name).set("from", r.from - step * 1000).set("to", r.to).set("start", r.from / 1000 / step * step);
    let (f, g) = (q.filters(&mut p), q.groups(&mut p));
    let (inner, outer) = match (rate, kind.as_str()) {
        (true, "delta") => ("sum(value)", q.aggs().1),
        (true, _) => ("argMax(value, ts)", q.aggs().1),
        _ => q.aggs(),
    };
    let base = format!(
        "SELECT {} AS t, series, any({g}) AS g, {inner} AS x FROM metrics WHERE {} AND name = {{n:String}}{f} GROUP BY t, series",
        bucket("ts", step),
        scope("ts")
    );
    let base = match (rate, kind.as_str()) {
        (true, "delta") => format!("SELECT t, g, x / {step} AS x FROM ({base})"),
        // Bộ đếm về 0 khi tiến trình khởi động lại: phần tăng là giá trị mới.
        (true, _) => format!(
            "SELECT t, g, if(x >= px, x - px, x) / (t - pt) AS x FROM (
               SELECT t, g, x, lagInFrame(toNullable(x)) OVER w AS px, lagInFrame(toNullable(t)) OVER w AS pt
               FROM ({base}) WINDOW w AS (PARTITION BY series ORDER BY t ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)
             ) WHERE px IS NOT NULL"
        ),
        _ => base,
    };
    let sql = format!("SELECT t, g, toFloat64({outer}) AS v FROM ({base}) WHERE t >= {{start:Int64}} GROUP BY t, g ORDER BY g, t");
    let mut series: Vec<(Vec<String>, Series)> = vec![];
    let mut truncated = false;
    for row in st.ch.query(&sql, &p).await? {
        let g = strings(&row["g"]);
        if series.last().is_none_or(|s| s.0 != g) {
            if series.len() == MAX_SERIES {
                truncated = true;
                break;
            }
            let name = if g.is_empty() { q.name.clone() } else { q.label(&g) };
            series.push((g, Series { name, points: vec![] }));
        }
        if let (Some(t), Some(v)) = (row["t"].as_i64(), row["v"].as_f64()) {
            series.last_mut().unwrap().1.points.push((t * 1000, v));
        }
    }
    Ok(MetricResult { unit, rate, step, truncated, series: series.into_iter().map(|s| s.1).collect() })
}

/// Một giá trị cho mỗi nhóm trong cửa sổ thời gian, dùng cho cảnh báo và ô số liệu.
pub async fn metric_instant(st: &St, project: Uuid, q: &MetricQuery, r: Range) -> Result<Vec<(String, f64)>> {
    q.validate()?;
    let (_, kind) = metric_meta(st, project, &q.name).await?;
    let secs = ((r.to - r.from) / 1000).max(1);
    let mut p = r.params(project).set("n", &q.name);
    let (f, g) = (q.filters(&mut p), q.groups(&mut p));
    let (inner, outer) = match kind.as_str() {
        _ if q.agg == Agg::Count => (q.aggs().0.to_string(), q.aggs().1),
        "delta" => (format!("sum(value) / {secs}"), q.aggs().1),
        "counter" => (
            format!(
                "arraySum((a, b) -> if(b >= a, b - a, b), arrayPopBack(arrayMap(z -> z.2, arraySort(groupArray((ts, value)))) AS vs), arrayPopFront(vs)) / {secs}"
            ),
            q.aggs().1,
        ),
        _ => (q.aggs().0.to_string(), q.aggs().1),
    };
    let sql = format!(
        "SELECT g, toFloat64({outer}) AS v FROM (SELECT series, any({g}) AS g, {inner} AS x FROM metrics WHERE {} AND name = {{n:String}}{f} GROUP BY series)
         GROUP BY g ORDER BY v DESC LIMIT 1000",
        scope("ts")
    );
    Ok(st
        .ch
        .query(&sql, &p)
        .await?
        .into_iter()
        .filter_map(|r| Some((q.label(&strings(&r["g"])), r["v"].as_f64()?)))
        .collect())
}

pub async fn metric_labels(st: &St, project: Uuid, name: &str, r: Range) -> Result<Value> {
    let p = r.params(project).set("n", name);
    let labels = st
        .ch
        .query(
            &format!(
                "SELECT k, groupUniqArray(50)(v) AS values FROM (
                   SELECT DISTINCT kv.1 AS k, kv.2 AS v FROM metrics
                   ARRAY JOIN arrayConcat([('host', toString(host)), ('service', toString(service))], arrayZip(mapKeys(labels)::Array(String), mapValues(labels))) AS kv
                   WHERE {} AND name = {{n:String}} AND kv.2 != '' LIMIT 5000
                 ) GROUP BY k ORDER BY k",
                scope("ts")
            ),
            &p,
        )
        .await?;
    Ok(Value::Array(labels))
}

/// Z-score của giá trị hiện tại so với cùng khung giờ các ngày trước và giờ liền trước.
pub async fn metric_anomaly(st: &St, project: Uuid, q: &MetricQuery, window_secs: i64) -> Result<Vec<(String, f64)>> {
    let now = crate::ingest::now_ms();
    let w = window_secs * 1000;
    let current = metric_instant(st, project, q, Range { from: now - w, to: now }).await?;
    let mut history: std::collections::HashMap<String, Vec<f64>> = Default::default();
    // 12 cửa sổ gần nhất và cùng thời điểm 7 ngày trước.
    let ranges = (1..=12).map(|i| now - w * i).chain((1..=7).map(|d| now - DAY * d));
    for to in ranges {
        for (g, v) in metric_instant(st, project, q, Range { from: to - w, to }).await? {
            history.entry(g).or_default().push(v);
        }
    }
    Ok(current
        .into_iter()
        .filter_map(|(g, v)| {
            let h = history.get(&g).filter(|h| h.len() >= 8)?;
            Some((g, zscore(v, h)))
        })
        .collect())
}

pub fn zscore(v: f64, h: &[f64]) -> f64 {
    let mean = h.iter().sum::<f64>() / h.len() as f64;
    let sd = (h.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / h.len() as f64).sqrt();
    // Chuỗi gần như phẳng: coi độ lệch tối thiểu là 5% trung bình để tránh báo động vì nhiễu nhỏ.
    (v - mean) / sd.max(mean.abs() * 0.05).max(1e-9)
}

// ---------- Logs ----------

pub struct LogFilter {
    pub sql: String,
    pub params: Params,
}

pub fn log_filter(project: Uuid, query: &str, r: Range) -> Result<LogFilter> {
    let e = logquery::parse(query).map_err(bad)?;
    let mut params = r.params(project);
    let w = e.sql(&mut params);
    Ok(LogFilter { sql: format!("{} AND ({w})", scope("ts")), params })
}

const LOG_COLS: &str = "id, toUnixTimestamp64Milli(ts) AS ts_ms, level, source, host, service, body, attrs, trace_id, span_id, rehydration IS NOT NULL AS rehydrated";

/// Trang kết quả mới nhất trước con trỏ `(before_ts, before_id)`.
pub async fn log_search(st: &St, project: Uuid, query: &str, r: Range, limit: u32, before: Option<(i64, Uuid)>) -> Result<Vec<Value>> {
    let mut f = log_filter(project, query, r)?;
    if let Some((ts, id)) = before {
        f.params = f.params.set("bts", ts).set("bid", id);
        f.sql += " AND (ts, id) < (fromUnixTimestamp64Milli({bts:Int64}), {bid:UUID})";
    }
    Ok(st
        .ch
        .query(&format!("SELECT {LOG_COLS} FROM logs WHERE {} ORDER BY ts DESC, id DESC LIMIT {}", f.sql, limit.min(1000)), &f.params)
        .await?)
}

pub async fn log_histogram(st: &St, project: Uuid, query: &str, r: Range) -> Result<Value> {
    let f = log_filter(project, query, r)?;
    let step = r.step().max(10) * 3;
    let rows = st
        .ch
        .query(
            &format!(
                "SELECT {} AS t, level, count() AS n FROM logs WHERE {} GROUP BY t, level ORDER BY t",
                bucket("ts", step),
                f.sql
            ),
            &f.params,
        )
        .await?;
    Ok(json!({"step": step, "rows": rows}))
}

pub async fn log_count(st: &St, project: Uuid, query: &str, r: Range, group: Option<&str>) -> Result<Vec<(String, f64)>> {
    let mut f = log_filter(project, query, r)?;
    let g = match group {
        None | Some("") => "''".to_string(),
        Some(c @ ("host" | "service" | "source" | "level")) => format!("toString({c})"),
        Some(a) => format!("attrs[{}]", f.params.string(a)),
    };
    Ok(st
        .ch
        .query(&format!("SELECT {g} AS g, count() AS n FROM logs WHERE {} GROUP BY g ORDER BY n DESC LIMIT 1000", f.sql), &f.params)
        .await?
        .into_iter()
        .filter_map(|r| {
            let k = r["g"].as_str()?;
            let name = match group {
                Some(l) if !l.is_empty() => format!("{l}={k}"),
                _ => String::new(),
            };
            Some((name, r["n"].as_f64()?))
        })
        .collect())
}

pub async fn log_facets(st: &St, project: Uuid, query: &str, r: Range) -> Result<Value> {
    let f = log_filter(project, query, r)?;
    let rows = st
        .ch
        .query(
            &format!(
                "SELECT f.1 AS field, f.2 AS value, count() AS n FROM (SELECT level, source, host, service, attrs FROM logs WHERE {} ORDER BY ts DESC LIMIT 20000)
                 ARRAY JOIN arrayConcat([('level', toString(level)), ('source', toString(source)), ('host', toString(host)), ('service', toString(service))],
                    arrayZip(mapKeys(attrs)::Array(String), mapValues(attrs))) AS f
                 WHERE f.2 != '' AND length(f.2) <= 120 GROUP BY field, value ORDER BY field, n DESC LIMIT 8 BY field LIMIT 400",
                f.sql
            ),
            &f.params,
        )
        .await?;
    Ok(Value::Array(rows))
}

pub async fn log_patterns(st: &St, project: Uuid, query: &str, r: Range) -> Result<Value> {
    let f = log_filter(project, query, r)?;
    Ok(Value::Array(
        st.ch
            .query(
                &format!(
                    "SELECT toString(pattern) AS pattern, count() AS n, any(body) AS sample, any(level) AS level, any(source) AS source,
                       toUnixTimestamp64Milli(min(ts)) AS first_ms, toUnixTimestamp64Milli(max(ts)) AS last_ms
                     FROM logs WHERE {} GROUP BY pattern ORDER BY n DESC LIMIT 100",
                    f.sql
                ),
                &f.params,
            )
            .await?,
    ))
}

// ---------- APM ----------

const RED: &str = "count() AS n, countIf(error) AS errors, quantile(0.5)(duration_us) / 1000 AS p50, quantile(0.95)(duration_us) / 1000 AS p95,
    quantile(0.99)(duration_us) / 1000 AS p99, avg(duration_us) / 1000 AS avg,
    (countIf(NOT error AND duration_us <= 500000) + countIf(NOT error AND duration_us > 500000 AND duration_us <= 2000000) / 2) / count() AS apdex";

pub async fn apm_services(st: &St, project: Uuid, r: Range) -> Result<Vec<Value>> {
    Ok(st
        .ch
        .query(
            &format!("SELECT service, {RED}, any(resource['telemetry.sdk.language']) AS language FROM spans WHERE {} AND is_entry GROUP BY service ORDER BY n DESC LIMIT 500", scope("start")),
            &r.params(project),
        )
        .await?)
}

pub async fn apm_service(st: &St, project: Uuid, service: &str, r: Range) -> Result<Value> {
    let p = r.params(project).set("s", service);
    let w = format!("{} AND service = {{s:String}}", scope("start"));
    let step = r.step();
    let sql_series = format!("SELECT {} AS t, {RED} FROM spans WHERE {w} AND is_entry GROUP BY t ORDER BY t", bucket("start", step));
    let sql_ops = format!("SELECT name, any(kind) AS kind, {RED} FROM spans WHERE {w} AND is_entry GROUP BY name ORDER BY n DESC LIMIT 100");
    let sql_total = format!("SELECT {RED} FROM spans WHERE {w} AND is_entry");
    let sql_deps = format!("SELECT peer, peer_type, {RED} FROM spans WHERE {w} AND peer != '' GROUP BY peer, peer_type ORDER BY n DESC LIMIT 50");
    let sql_rel = format!("SELECT resource['service.version'] AS release, {RED} FROM spans WHERE {w} AND is_entry GROUP BY release ORDER BY n DESC LIMIT 20");
    let (series, ops, total, deps, releases) = tokio::try_join!(
        st.ch.query(&sql_series, &p),
        st.ch.query(&sql_ops, &p),
        st.ch.one(&sql_total, &p),
        st.ch.query(&sql_deps, &p),
        st.ch.query(&sql_rel, &p)
    )?;
    Ok(json!({"step": step, "series": series, "operations": ops, "total": total, "dependencies": deps, "releases": releases}))
}

pub async fn apm_map(st: &St, project: Uuid, r: Range) -> Result<Value> {
    let p = r.params(project);
    let w = scope("start");
    let edges_sql = format!(
        "SELECT p.service AS source, c.service AS target, count() AS n, countIf(c.error) AS errors, quantile(0.95)(c.duration_us) / 1000 AS p95
         FROM (SELECT trace_id, parent_id, service, error, duration_us FROM spans WHERE {w} AND parent_id != '') AS c
         INNER JOIN (SELECT trace_id, span_id, service FROM spans WHERE {w}) AS p ON c.trace_id = p.trace_id AND c.parent_id = p.span_id
         WHERE c.service != p.service GROUP BY source, target ORDER BY n DESC LIMIT 500"
    );
    // Đích ngoài: span client có peer mà không có span con thuộc dịch vụ khác.
    let ext_sql = format!(
        "SELECT service AS source, peer AS target, peer_type, count() AS n, countIf(error) AS errors, quantile(0.95)(duration_us) / 1000 AS p95
         FROM spans WHERE {w} AND peer != '' AND (trace_id, span_id) NOT IN
           (SELECT trace_id, parent_id FROM spans WHERE {w} AND parent_id != '' AND kind IN ('server', 'consumer'))
         GROUP BY source, target, peer_type ORDER BY n DESC LIMIT 500"
    );
    let (nodes, edges, ext) = tokio::try_join!(
        async { apm_services(st, project, r).await },
        async { Ok(st.ch.query(&edges_sql, &p).await?) },
        async { Ok(st.ch.query(&ext_sql, &p).await?) }
    )?;
    Ok(json!({"services": nodes, "edges": edges, "external": ext}))
}

#[derive(Deserialize)]
pub struct TraceSearch {
    #[serde(flatten)]
    pub range: Range,
    #[serde(default)]
    pub service: String,
    #[serde(default)]
    pub operation: String,
    #[serde(default)]
    pub min_ms: Option<f64>,
    #[serde(default)]
    pub errors: bool,
    #[serde(default)]
    pub trace_id: String,
    /// `slowest` hoặc mới nhất.
    #[serde(default)]
    pub sort: String,
}

pub async fn trace_search(st: &St, project: Uuid, q: &TraceSearch) -> Result<Vec<Value>> {
    let mut p = q.range.params(project);
    let mut w = scope("start");
    if !q.service.is_empty() {
        w += &format!(" AND service = {}", p.string(&q.service));
    }
    if !q.operation.is_empty() {
        w += &format!(" AND name = {}", p.string(&q.operation));
    }
    if let Some(ms) = q.min_ms {
        w += &format!(" AND duration_us >= {}", p.float(ms * 1000.0));
    }
    if q.errors {
        w += " AND error";
    }
    if !q.trace_id.is_empty() {
        w += &format!(" AND trace_id = {}", p.string(&q.trace_id.to_lowercase()));
    }
    let order = if q.sort == "slowest" { "max(duration_us)" } else { "max(start)" };
    let sql = format!(
        "SELECT trace_id, argMin(service, start) AS service, argMin(name, start) AS name, toUnixTimestamp64Milli(min(start)) AS ts,
           max(duration_us) / 1000 AS duration_ms, count() AS spans, countIf(error) AS errors, uniqExact(service) AS services, max(http_status) AS http_status
         FROM spans WHERE {} AND trace_id IN (SELECT trace_id FROM spans WHERE {w} AND ({}) GROUP BY trace_id ORDER BY {order} DESC LIMIT 100)
         GROUP BY trace_id ORDER BY {} DESC",
        scope("start"),
        if q.trace_id.is_empty() && q.min_ms.is_none() && !q.errors && q.operation.is_empty() { "is_entry" } else { "1" },
        if q.sort == "slowest" { "duration_ms" } else { "ts" }
    );
    Ok(st.ch.query(&sql, &p).await?)
}

pub async fn trace(st: &St, project: Uuid, id: &str) -> Result<Value> {
    let p = Params::new().set("p", project).set("t", id.to_lowercase());
    let spans_sql = "SELECT span_id, parent_id, service, name, kind, error, status_message, http_status, peer, toUnixTimestamp64Micro(start) AS start_us, duration_us, attrs, resource, events
         FROM spans WHERE project_id = {p:UUID} AND trace_id = {t:String} ORDER BY start LIMIT 5000";
    let logs_sql = format!("SELECT {LOG_COLS} FROM logs WHERE project_id = {{p:UUID}} AND trace_id = {{t:String}} ORDER BY logs.ts LIMIT 500");
    let (spans, logs) = tokio::try_join!(st.ch.query(spans_sql, &p), st.ch.query(&logs_sql, &p))?;
    if spans.is_empty() {
        return Err(crate::error::not_found());
    }
    Ok(json!({"spans": spans, "logs": logs}))
}

pub async fn errors(st: &St, project: Uuid, service: &str, origin: &str, r: Range) -> Result<Vec<Value>> {
    let mut p = r.params(project);
    let mut w = scope("ts");
    if !service.is_empty() {
        w += &format!(" AND service = {}", p.string(service));
    }
    if !origin.is_empty() {
        w += &format!(" AND origin = {}", p.string(origin));
    }
    Ok(st
        .ch
        .query(
            &format!(
                "SELECT toString(fingerprint) AS fingerprint, any(type) AS type, argMax(message, errors.ts) AS message, any(service) AS service, any(origin) AS origin,
                   count() AS n, toUnixTimestamp64Milli(min(errors.ts)) AS first_ms, toUnixTimestamp64Milli(max(errors.ts)) AS last_ms, uniqExact(operation) AS operations
                 FROM errors WHERE {w} GROUP BY fingerprint ORDER BY n DESC LIMIT 200"
            ),
            &p,
        )
        .await?)
}

pub async fn error_detail(st: &St, project: Uuid, fp: u64, r: Range) -> Result<Value> {
    let p = r.params(project).set("f", fp);
    let w = format!("{} AND fingerprint = {{f:UInt64}}", scope("ts"));
    let step = r.step() * 3;
    let q1 = format!("SELECT toUnixTimestamp64Milli(ts) AS ts_ms, type, message, stack, operation, service, origin, trace_id, span_id, release FROM errors WHERE {w} ORDER BY errors.ts DESC LIMIT 20");
    let q2 = format!("SELECT {} AS t, count() AS n FROM errors WHERE {w} GROUP BY t ORDER BY t", bucket("ts", step));
    let (samples, series) = tokio::try_join!(st.ch.query(&q1, &p), st.ch.query(&q2, &p))?;
    Ok(json!({"samples": samples, "series": series, "step": step}))
}

/// Giá trị APM theo dịch vụ cho cảnh báo: `error_rate` (%), `p95`/`p99`/`avg` (ms), `throughput` (req/s), `apdex`.
pub async fn apm_instant(st: &St, project: Uuid, field: &str, service: &str, operation: &str, r: Range) -> Result<Vec<(String, f64)>> {
    let secs = (r.to - r.from) / 1000;
    let expr = match field {
        "error_rate" => "100 * errors / n".to_string(),
        "throughput" => format!("n / {}", secs.max(1)),
        "p50" | "p95" | "p99" | "avg" | "apdex" => field.to_string(),
        _ => return Err(bad("Chỉ số APM không hỗ trợ")),
    };
    let mut p = r.params(project);
    let mut w = scope("start");
    if !service.is_empty() {
        w += &format!(" AND service = {}", p.string(service));
    }
    if !operation.is_empty() {
        w += &format!(" AND name = {}", p.string(operation));
    }
    let rows = st
        .ch
        .query(&format!("SELECT service, toFloat64({expr}) AS v FROM (SELECT service, {RED} FROM spans WHERE {w} AND is_entry GROUP BY service)"), &p)
        .await?;
    Ok(rows.into_iter().filter_map(|r| Some((format!("service={}", r["service"].as_str()?), r["v"].as_f64()?))).collect())
}

// ---------- RUM ----------

pub async fn rum_overview(st: &St, project: Uuid, app: &str, r: Range) -> Result<Value> {
    let mut p = r.params(project);
    let mut w = scope("ts");
    if !app.is_empty() {
        w += &format!(" AND app = {}", p.string(app));
    }
    let step = r.step() * 3;
    let b = bucket("ts", step);
    let sqls = [
        format!("SELECT app, any(platform) AS platform, countIf(kind = 'view') AS views, uniqExact(session) AS sessions FROM rum WHERE {} GROUP BY app ORDER BY views DESC LIMIT 100", scope("ts")),
        format!("SELECT countIf(kind = 'view') AS views, uniqExact(session) AS sessions, countIf(kind IN ('error','crash')) AS errors, uniqExactIf(session, kind IN ('error','crash')) AS error_sessions, countIf(kind = 'request') AS requests, countIf(kind = 'request' AND (status >= 400 OR status = 0)) AS failed_requests FROM rum WHERE {w}"),
        // Google khuyến nghị đánh giá Core Web Vitals ở phân vị 75.
        format!("SELECT name, quantile(0.75)(value) AS p75, count() AS n FROM rum WHERE {w} AND kind = 'vital' GROUP BY name"),
        format!("SELECT {b} AS t, countIf(kind = 'view') AS views, countIf(kind IN ('error','crash')) AS errors FROM rum WHERE {w} GROUP BY t ORDER BY t"),
        format!("SELECT {b} AS t, name, quantile(0.75)(value) AS p75 FROM rum WHERE {w} AND kind = 'vital' GROUP BY t, name ORDER BY t"),
        format!("SELECT page, countIf(kind = 'view') AS views, countIf(kind IN ('error','crash')) AS errors, quantileIf(0.75)(value, kind = 'vital' AND name = 'LCP') AS lcp, quantileIf(0.75)(value, kind = 'vital' AND name = 'INP') AS inp, quantileIf(0.75)(value, kind = 'vital' AND name = 'CLS') AS cls FROM rum WHERE {w} GROUP BY page ORDER BY views DESC LIMIT 50"),
        format!("SELECT name, count() AS n, quantile(0.95)(value) AS p95, countIf(status >= 400 OR status = 0) AS failed, any(trace_id) AS trace_id FROM rum WHERE {w} AND kind = 'request' GROUP BY name ORDER BY n DESC LIMIT 50"),
        format!("SELECT d.1 AS dim, d.2 AS value, uniqExact(session) AS sessions FROM rum ARRAY JOIN [('browser', toString(browser)), ('os', toString(os)), ('device', toString(device)), ('release', toString(release))] AS d WHERE {w} AND d.2 != '' GROUP BY d.1, d.2 ORDER BY dim, sessions DESC LIMIT 8 BY dim"),
    ];
    let mut out = vec![];
    for r in futures_util::future::join_all(sqls.iter().map(|s| st.ch.query(s, &p))).await {
        out.push(r?);
    }
    let mut it = out.into_iter();
    let mut next = || it.next().unwrap_or_default();
    Ok(json!({"apps": next(), "total": next().into_iter().next(), "vitals": next(), "series": next(), "vital_series": next(), "pages": next(), "requests": next(), "dims": next(), "step": step}))
}

pub async fn rum_instant(st: &St, project: Uuid, field: &str, app: &str, r: Range) -> Result<Vec<(String, f64)>> {
    let mut p = r.params(project);
    let mut w = scope("ts");
    if !app.is_empty() {
        w += &format!(" AND app = {}", p.string(app));
    }
    let expr = match field {
        "errors" => "countIf(kind IN ('error','crash'))",
        "error_session_rate" => "100 * uniqExactIf(session, kind IN ('error','crash')) / uniqExact(session)",
        "lcp" | "inp" | "cls" | "fid" | "ttfb" | "fcp" => {
            w += &format!(" AND kind = 'vital' AND name = '{}'", field.to_uppercase());
            "quantile(0.75)(value)"
        }
        _ => return Err(bad("Chỉ số RUM không hỗ trợ")),
    };
    let rows = st.ch.query(&format!("SELECT app, toFloat64({expr}) AS v FROM rum WHERE {w} GROUP BY app"), &p).await?;
    Ok(rows.into_iter().filter_map(|r| Some((format!("app={}", r["app"].as_str()?), r["v"].as_f64()?))).collect())
}

// ---------- Synthetic & SLO ----------

pub async fn check_history(st: &St, project: Uuid, check: Uuid, r: Range) -> Result<Value> {
    let p = r.params(project).set("c", check);
    let w = format!("{} AND check_id = {{c:UUID}}", scope("ts"));
    let step = r.step();
    let q1 = format!("SELECT {} AS t, location_id, avg(duration_ms) AS ms, countIf(NOT ok) AS fails, count() AS n FROM check_results FINAL WHERE {w} GROUP BY t, location_id ORDER BY t", bucket("ts", step));
    let q2 = format!("SELECT {} AS t, avg(dns_ms) AS dns, avg(connect_ms) AS connect, avg(tls_ms) AS tls, avg(ttfb_ms) AS ttfb, avg(download_ms) AS download FROM check_results FINAL WHERE {w} AND ok GROUP BY t ORDER BY t", bucket("ts", step * 3));
    let q3 = format!("SELECT location_id, count() AS n, countIf(ok) AS good, avg(duration_ms) AS avg_ms, quantile(0.95)(duration_ms) AS p95_ms FROM check_results FINAL WHERE {w} GROUP BY location_id");
    let q4 = format!("SELECT toUnixTimestamp64Milli(ts) AS ts_ms, location_id, ok, duration_ms, dns_ms, connect_ms, tls_ms, ttfb_ms, download_ms, status, error, resolved_ip, attempts, steps FROM check_results FINAL WHERE {w} ORDER BY check_results.ts DESC LIMIT 100");
    let (series, timing, locations, recent) =
        tokio::try_join!(st.ch.query(&q1, &p), st.ch.query(&q2, &p), st.ch.query(&q3, &p), st.ch.query(&q4, &p))?;
    Ok(json!({"step": step, "series": series, "timing": timing, "locations": locations, "recent": recent}))
}

pub async fn uptime_all(st: &St, project: Uuid, r: Range) -> Result<Vec<Value>> {
    Ok(st
        .ch
        .query(
            &format!("SELECT check_id, count() AS n, countIf(ok) AS good, avgIf(duration_ms, ok) AS avg_ms, quantileIf(0.95)(duration_ms, ok) AS p95_ms FROM check_results FINAL WHERE {} GROUP BY check_id", scope("ts")),
            &r.params(project),
        )
        .await?)
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SloSource {
    /// Tỷ lệ lần kiểm tra thành công, có thể kèm ngưỡng thời gian phản hồi.
    Check { check_id: Uuid, #[serde(default)] latency_ms: Option<f64> },
    /// Tỷ lệ request thành công của một dịch vụ APM.
    Service { service: String, #[serde(default)] latency_ms: Option<f64> },
}

#[derive(Serialize, Debug, Default)]
pub struct SloStatus {
    pub total: f64,
    pub good: f64,
    pub attained: Option<f64>,
    /// Phần ngân sách lỗi còn lại, %; âm khi đã vượt.
    pub budget_left: Option<f64>,
    pub burn_1h: Option<f64>,
    pub daily: Vec<Value>,
}

pub fn budget_left(good: f64, total: f64, target: f64) -> f64 {
    let allowed = total * (1.0 - target / 100.0);
    100.0 * (1.0 - (total - good) / allowed)
}

pub async fn slo_status(st: &St, project: Uuid, src: &SloSource, target: f64, days: i32) -> Result<SloStatus> {
    let r = Range::last(days as i64 * DAY);
    let mut p = r.params(project).set("hour", r.to - 3_600_000);
    let (table, ts, w, good) = match src {
        SloSource::Check { check_id, latency_ms } => {
            let w = format!("check_id = {}", { p = p.set("c", check_id); "{c:UUID}" });
            let good = latency_ms.map_or("ok".into(), |l| format!("ok AND duration_ms <= {}", p.float(l)));
            ("check_results FINAL", "ts", w, good)
        }
        SloSource::Service { service, latency_ms } => {
            let w = format!("is_entry AND service = {}", p.string(service));
            let good = latency_ms.map_or("NOT error".into(), |l| format!("NOT error AND duration_us <= {}", p.float(l * 1000.0)));
            ("spans", "start", w, good)
        }
    };
    let hour = format!("{ts} >= fromUnixTimestamp64Milli({{hour:Int64}})");
    let sql = format!(
        "SELECT toUnixTimestamp(toStartOfDay({ts})) AS t, count() AS n, countIf({good}) AS good, countIf({hour}) AS hn, countIf({hour} AND {good}) AS hgood
         FROM {table} WHERE {} AND {w} GROUP BY t ORDER BY t",
        scope(ts)
    );
    let daily = st.ch.query(&sql, &p).await?;
    let sum = |k: &str| daily.iter().filter_map(|r| r[k].as_f64()).sum::<f64>();
    let (total, good, hn, hgood) = (sum("n"), sum("good"), sum("hn"), sum("hgood"));
    Ok(SloStatus {
        total,
        good,
        attained: (total > 0.0).then_some(100.0 * good / total),
        budget_left: (total > 0.0).then(|| budget_left(good, total, target)),
        burn_1h: (hn > 0.0).then_some(((hn - hgood) / hn) / (1.0 - target / 100.0)),
        daily,
    })
}

/// Host im lặng quá `secs` giây (đã từng gửi dữ liệu trong 7 ngày).
pub async fn silent_hosts(st: &St, project: Uuid) -> Result<Vec<(String, f64)>> {
    Ok(sqlx::query_as::<_, (String, f64)>(
        "select 'host=' || name, extract(epoch from now() - last_seen)::float8 from hosts where project_id = $1 and last_seen > now() - interval '7 days'",
    )
    .bind(project)
    .fetch_all(&st.pg)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_and_steps() {
        assert!((budget_left(9995.0, 10000.0, 99.9) - 50.0).abs() < 1e-6);
        assert!(budget_left(9980.0, 10000.0, 99.9) < 0.0);
        assert_eq!(Range { from: 0, to: 3_600_000 }.step(), 20);
        assert_eq!(Range { from: 0, to: 30 * DAY }.step(), 21600);
        assert!(Range { from: 5, to: 1 }.check(30).is_err());
    }

    #[test]
    fn anomaly_score() {
        let h = [10.0, 11.0, 9.0, 10.0, 10.5, 9.5, 10.0, 10.0];
        assert!(zscore(10.4, &h) < 1.0);
        assert!(zscore(30.0, &h) > 10.0);
        assert!(zscore(100.1, &[100.0; 10]) < 1.0, "chuỗi phẳng không báo vì nhiễu nhỏ");
    }
}
