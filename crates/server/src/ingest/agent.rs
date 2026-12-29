//! Giao thức JSON của vMonitor Agent và của các bộ gửi log HTTP (Fluent Bit, Vector, curl).

use super::{authorize, decode_body, key_from, now_ms, write_logs, write_metrics, Outcome, Sample};
use crate::{
    error::{bad, Result},
    exec,
    pipeline::{apply_json, parse_date, LogRecord},
    state::St,
};
use axum::{
    body::Bytes,
    extract::{Query, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct MetricBatch {
    #[serde(default)]
    host: String,
    /// Thông tin tĩnh của host: hệ điều hành, CPU, IP, phiên bản agent.
    #[serde(default)]
    meta: Option<Value>,
    samples: Vec<InSample>,
}

#[derive(Deserialize)]
struct InSample {
    name: String,
    value: f64,
    #[serde(default)]
    ts: Option<i64>,
    #[serde(default)]
    unit: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    service: String,
    #[serde(default)]
    labels: BTreeMap<String, String>,
}

pub async fn metrics(State(st): State<St>, h: HeaderMap, b: Bytes) -> Result<Json<Outcome>> {
    let c = authorize(&st, key_from(&h), "ingest").await?;
    let m: MetricBatch = serde_json::from_slice(&decode_body(&h, &b)?).map_err(|e| bad(format!("JSON không hợp lệ: {e}")))?;
    let now = now_ms();
    let samples = m
        .samples
        .into_iter()
        .map(|s| Sample {
            name: s.name,
            host: m.host.clone(),
            service: s.service,
            labels: s.labels,
            kind: match s.kind.as_str() {
                "counter" => "counter",
                "delta" => "delta",
                _ => "gauge",
            },
            unit: s.unit,
            ts: s.ts.unwrap_or(now),
            value: s.value,
        })
        .collect();
    let o = write_metrics(&st, &c, samples).await?;
    if let Some(meta) = m.meta.filter(|v| v.is_object() && v.to_string().len() < 8192) {
        exec!(&st.pg, "update hosts set meta = $3 where project_id = $1 and name = $2", c.project, &m.host, meta)?;
    }
    Ok(Json(o))
}

#[derive(Deserialize)]
pub struct LogDefaults {
    #[serde(default)]
    source: String,
    #[serde(default)]
    service: String,
    #[serde(default)]
    host: String,
}

/// Nhận mảng JSON, NDJSON hoặc văn bản thuần (mỗi dòng một log).
pub fn parse_logs(raw: &[u8], d: &LogDefaults, now: i64) -> Result<Vec<LogRecord>> {
    let text = String::from_utf8_lossy(raw);
    let t = text.trim_start();
    let items: Vec<Value> = if t.starts_with('[') {
        serde_json::from_str(t).map_err(|e| bad(format!("JSON không hợp lệ: {e}")))?
    } else {
        t.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str::<Value>(l).ok().filter(Value::is_object).unwrap_or_else(|| Value::String(l.into())))
            .collect()
    };
    Ok(items
        .into_iter()
        .map(|v| {
            let mut r = LogRecord { ts: now, source: d.source.clone(), service: d.service.clone(), host: d.host.clone(), ..Default::default() };
            match v {
                Value::Object(mut o) => {
                    for k in ["ts", "timestamp", "@timestamp", "time", "date"] {
                        let Some(v) = o.get(k) else { continue };
                        let t = match v {
                            Value::Number(n) => n.as_f64().map(epoch_ms),
                            Value::String(s) => parse_date(s, "iso8601"),
                            _ => None,
                        };
                        if let Some(t) = t {
                            r.ts = t;
                            o.remove(k);
                            break;
                        }
                    }
                    if let Some(Value::Object(a)) = o.remove("attrs") {
                        o.extend(a);
                    }
                    let whole = Value::Object(o.clone()).to_string();
                    apply_json(&mut r, o);
                    if r.body.is_empty() {
                        r.body = whole;
                    }
                }
                Value::String(s) => r.body = s,
                v => r.body = v.to_string(),
            }
            r
        })
        .collect())
}

/// Đoán đơn vị epoch (giây, mili, micro, nano giây) theo độ lớn.
fn epoch_ms(n: f64) -> i64 {
    match n.abs() {
        x if x < 1e11 => (n * 1e3) as i64,
        x if x < 1e14 => n as i64,
        x if x < 1e17 => (n / 1e3) as i64,
        _ => (n / 1e6) as i64,
    }
}

pub async fn logs(State(st): State<St>, Query(d): Query<LogDefaults>, h: HeaderMap, b: Bytes) -> Result<Json<Outcome>> {
    let c = authorize(&st, key_from(&h), "ingest").await?;
    let list = parse_logs(&decode_body(&h, &b)?, &d, now_ms())?;
    Ok(Json(write_logs(&st, &c, list).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_shapes() {
        let d = LogDefaults { source: "s".into(), service: String::new(), host: String::new() };
        let l = parse_logs(br#"[{"ts":1735689600,"message":"a","level":"err","x":{"y":1}}, "plain"]"#, &d, 5).unwrap();
        assert_eq!((l[0].ts, l[0].body.as_str(), l[0].level.as_str(), l[0].attrs["x.y"].as_str()), (1735689600000, "a", "error", "1"));
        assert_eq!((l[1].ts, l[1].body.as_str(), l[1].source.as_str()), (5, "plain", "s"));
        let l = parse_logs(b"{\"time\":\"2025-01-01T00:00:00Z\",\"log\":\"n\"}\nraw line\n\n", &d, 5).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].ts, l[0].body.as_str()), (1735689600000, "n"));
        assert_eq!(epoch_ms(1735689600000000000.0), 1735689600000);
    }
}
