//! Metric sinh từ log: đếm hoặc tổng hợp một trường số ngay lúc tiếp nhận.

use crate::{
    error::Result,
    ingest::Sample,
    logquery::{self, Expr},
    pipeline::LogRecord,
    state::St,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Agg {
    Count,
    Sum,
    Avg,
    Max,
}

pub struct LogMetric {
    pub name: String,
    pub filter: Option<Expr>,
    pub field: String,
    pub agg: Agg,
    pub group_by: Vec<String>,
    pub unit: String,
}

pub fn agg(s: &str) -> Option<Agg> {
    Some(match s {
        "count" => Agg::Count,
        "sum" => Agg::Sum,
        "avg" => Agg::Avg,
        "max" => Agg::Max,
        _ => return None,
    })
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    name: String,
    host: String,
    service: String,
    labels: BTreeMap<String, String>,
    /// Mỗi phút một điểm để dữ liệu gửi bù rơi đúng thời gian.
    minute: i64,
}
struct Val {
    agg: Agg,
    unit: String,
    n: f64,
    sum: f64,
    max: f64,
    ts: i64,
}
#[derive(Default)]
pub struct Acc(HashMap<Key, Val>);

impl LogMetric {
    pub fn observe(&self, r: &LogRecord, acc: &mut Acc) {
        if self.filter.as_ref().is_some_and(|f| !f.matches(r)) {
            return;
        }
        let v = if self.agg == Agg::Count {
            1.0
        } else {
            match r.get(&self.field).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()) {
                Some(v) => v,
                None => return,
            }
        };
        let (mut host, mut service, mut labels) = (String::new(), String::new(), BTreeMap::new());
        for g in &self.group_by {
            let v = r.get(g).unwrap_or("").to_string();
            match g.as_str() {
                "host" => host = v,
                "service" => service = v,
                _ => {
                    labels.insert(g.clone(), v);
                }
            }
        }
        let k = Key { name: self.name.clone(), host, service, labels, minute: r.ts.div_euclid(60_000) };
        let e = acc.0.entry(k).or_insert_with(|| Val { agg: self.agg, unit: self.unit.clone(), n: 0.0, sum: 0.0, max: f64::MIN, ts: r.ts });
        e.n += 1.0;
        e.sum += v;
        e.max = e.max.max(v);
        e.ts = e.ts.max(r.ts);
    }
}

pub fn samples(acc: Acc) -> Vec<Sample> {
    acc.0
        .into_iter()
        .map(|(k, v)| Sample {
            name: k.name,
            host: k.host,
            service: k.service,
            labels: k.labels,
            // Đếm và tổng cộng dồn được giữa các lần gửi; trung bình và lớn nhất là giá trị tức thời.
            kind: if matches!(v.agg, Agg::Count | Agg::Sum) { "delta" } else { "gauge" },
            unit: v.unit,
            ts: v.ts,
            value: match v.agg {
                Agg::Count => v.n,
                Agg::Sum => v.sum,
                Agg::Avg => v.sum / v.n,
                Agg::Max => v.max,
            },
        })
        .collect()
}

pub async fn load(st: &St, project: Uuid) -> Result<Arc<Vec<LogMetric>>> {
    if let Some(e) = st.logmetric_cache.get(&project) {
        if e.0.elapsed() < Duration::from_secs(10) {
            return Ok(e.1.clone());
        }
    }
    let l: Vec<(String, String, String, String, Vec<String>, String)> =
        sqlx::query_as("select name, query, field, agg, group_by, unit from log_metrics where project_id = $1 and enabled").bind(project).fetch_all(&st.pg).await?;
    let v = Arc::new(
        l.into_iter()
            .filter_map(|(name, q, field, a, group_by, unit)| {
                let filter = if q.trim().is_empty() { None } else { Some(logquery::parse(&q).ok()?) };
                Some(LogMetric { name, filter, field, agg: agg(&a)?, group_by, unit })
            })
            .collect::<Vec<_>>(),
    );
    st.logmetric_cache.insert(project, (Instant::now(), v.clone()));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_by_minute_and_group() {
        let m = |a, f: &str| LogMetric { name: "m".into(), filter: Some(logquery::parse("level:error").unwrap()), field: f.into(), agg: a, group_by: vec!["service".into(), "code".into()], unit: String::new() };
        let r = |ts, level: &str, code: &str, ms: &str| {
            let mut r = LogRecord { ts, level: level.into(), service: "api".into(), ..Default::default() };
            r.set("code", code.into());
            r.set("ms", ms.into());
            r
        };
        let logs = [r(1000, "error", "500", "10"), r(2000, "error", "500", "30"), r(3000, "error", "502", "x"), r(4000, "info", "200", "5"), r(61_000, "error", "500", "1")];
        let run = |m: LogMetric| {
            let mut a = Acc::default();
            logs.iter().for_each(|l| m.observe(l, &mut a));
            let mut s: Vec<_> = samples(a).into_iter().map(|s| (s.ts, s.labels["code"].clone(), s.value, s.kind, s.service)).collect();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            s
        };
        let api = || "api".to_string();
        assert_eq!(run(m(Agg::Count, "")), vec![(2000, "500".into(), 2.0, "delta", api()), (3000, "502".into(), 1.0, "delta", api()), (61_000, "500".into(), 1.0, "delta", api())]);
        assert_eq!(run(m(Agg::Avg, "ms")), vec![(2000, "500".into(), 20.0, "gauge", api()), (61_000, "500".into(), 1.0, "gauge", api())]);
        assert_eq!(run(m(Agg::Max, "ms"))[0].2, 30.0);
    }
}
