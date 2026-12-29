//! OTLP/HTTP (protobuf và JSON) và OTLP/gRPC.

use super::{authorize, decode_body, key_from, now_ms, write_logs, write_metrics, write_spans, ErrorRow, Outcome, Sample, SpanRow};
use crate::{
    error::Error,
    pipeline::{flatten, LogRecord},
    state::St,
};
use axum::{
    body::Bytes,
    extract::State,
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::{logs_service_server::LogsService, *},
        metrics::v1::{metrics_service_server::MetricsService, *},
        trace::v1::{trace_service_server::TraceService, *},
    },
    common::v1::{any_value::Value as Av, AnyValue, KeyValue},
    metrics::v1::{metric::Data, number_data_point, AggregationTemporality},
    resource::v1::Resource,
    trace::v1::{span::SpanKind, status::StatusCode as SpanStatus},
};
use prost::Message;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn any(v: Option<&AnyValue>) -> Value {
    match v.and_then(|v| v.value.as_ref()) {
        None => Value::Null,
        Some(Av::StringValue(s)) => json!(s),
        Some(Av::BoolValue(b)) => json!(b),
        Some(Av::IntValue(i)) => json!(i),
        Some(Av::DoubleValue(d)) => json!(d),
        Some(Av::BytesValue(b)) => json!(hex::encode(b)),
        Some(Av::ArrayValue(a)) => Value::Array(a.values.iter().map(|v| any(Some(v))).collect()),
        Some(Av::KvlistValue(k)) => Value::Object(k.values.iter().map(|k| (k.key.clone(), any(k.value.as_ref()))).collect()),
        #[allow(unreachable_patterns)]
        _ => Value::Null,
    }
}

fn attrs(a: &[KeyValue]) -> BTreeMap<String, String> {
    flatten(a.iter().map(|k| (k.key.clone(), any(k.value.as_ref()))).collect()).into_iter().take(128).collect()
}

fn resource(r: Option<&Resource>) -> BTreeMap<String, String> {
    r.map(|r| attrs(&r.attributes)).unwrap_or_default()
}

fn pick(m: &BTreeMap<String, String>, keys: &[&str]) -> String {
    keys.iter().find_map(|k| m.get(*k)).cloned().unwrap_or_default()
}

fn service(res: &BTreeMap<String, String>) -> String {
    let s = pick(res, &["service.name"]);
    if s.is_empty() {
        "unknown_service".into()
    } else {
        s
    }
}

pub fn spans(req: ExportTraceServiceRequest) -> Vec<SpanRow> {
    let mut out = vec![];
    for rs in req.resource_spans {
        let res = resource(rs.resource.as_ref());
        let svc = service(&res);
        let release = pick(&res, &["service.version"]);
        for s in rs.scope_spans.into_iter().flat_map(|s| s.spans) {
            let a = attrs(&s.attributes);
            let kind = match s.kind() {
                SpanKind::Server => "server",
                SpanKind::Client => "client",
                SpanKind::Producer => "producer",
                SpanKind::Consumer => "consumer",
                _ => "internal",
            };
            let status = s.status.clone().unwrap_or_default();
            let http: u16 = pick(&a, &["http.response.status_code", "http.status_code"]).parse().unwrap_or(0);
            // 4xx phía server là lỗi của người gọi nên không tính là lỗi dịch vụ.
            let error = status.code() == SpanStatus::Error || http >= 500 || (http >= 400 && kind == "client");
            let (peer, peer_type) = if matches!(kind, "client" | "producer") {
                let db = pick(&a, &["db.system.name", "db.system"]);
                let mq = pick(&a, &["messaging.system"]);
                if !db.is_empty() {
                    let ns = pick(&a, &["db.namespace", "db.name", "server.address"]);
                    (if ns.is_empty() { db } else { format!("{db}/{ns}") }, "db")
                } else if !mq.is_empty() {
                    let d = pick(&a, &["messaging.destination.name", "messaging.destination"]);
                    (if d.is_empty() { mq } else { format!("{mq}/{d}") }, "queue")
                } else {
                    let p = pick(&a, &["peer.service", "server.address", "net.peer.name", "http.host", "rpc.service"]);
                    let t = if p.is_empty() { "" } else { "external" };
                    (p, t)
                }
            } else {
                (String::new(), "")
            };
            let (tid, sid) = (hex::encode(&s.trace_id), hex::encode(&s.span_id));
            let start_ms = (s.start_time_unix_nano / 1_000_000) as i64;
            let events: Vec<Value> = s
                .events
                .iter()
                .take(64)
                .map(|e| json!({"ts": e.time_unix_nano / 1_000_000, "name": e.name, "attrs": attrs(&e.attributes)}))
                .collect();
            let exc = s.events.iter().rev().find(|e| e.name == "exception").map(|e| attrs(&e.attributes));
            let err = match exc {
                Some(x) => Some((pick(&x, &["exception.type"]), pick(&x, &["exception.message"]), pick(&x, &["exception.stacktrace"]))),
                None if error && !status.message.is_empty() => Some(("SpanError".to_string(), status.message.clone(), String::new())),
                None => None,
            };
            let us = s.start_time_unix_nano / 1000;
            out.push(SpanRow {
                start_ms,
                row: json!({
                    "start": format!("{}.{:06}", us / 1_000_000, us % 1_000_000),
                    "duration_us": s.end_time_unix_nano.saturating_sub(s.start_time_unix_nano) / 1000,
                    "trace_id": tid, "span_id": sid, "parent_id": hex::encode(&s.parent_span_id),
                    "service": svc, "name": s.name, "kind": kind, "error": error as u8,
                    "status_message": status.message, "http_status": http, "peer": peer, "peer_type": peer_type,
                    "is_entry": (matches!(kind, "server" | "consumer") || s.parent_span_id.is_empty()) as u8,
                    "attrs": a, "resource": res, "events": serde_json::to_string(&events).unwrap_or_default(),
                }),
                error: err.map(|(kind, message, stack)| ErrorRow {
                    ts: start_ms,
                    origin: "span".into(),
                    service: svc.clone(),
                    kind,
                    message,
                    stack,
                    operation: s.name.clone(),
                    trace_id: tid,
                    span_id: sid,
                    release: release.clone(),
                }),
            });
        }
    }
    out
}

pub fn logs(req: ExportLogsServiceRequest) -> Vec<LogRecord> {
    let mut out = vec![];
    for rl in req.resource_logs {
        let res = resource(rl.resource.as_ref());
        for l in rl.scope_logs.into_iter().flat_map(|s| s.log_records) {
            let ns = if l.time_unix_nano > 0 { l.time_unix_nano } else { l.observed_time_unix_nano };
            let level = match l.severity_number {
                0 => l.severity_text.as_str(),
                1..=4 => "trace",
                5..=8 => "debug",
                9..=12 => "info",
                13..=16 => "warn",
                17..=20 => "error",
                _ => "fatal",
            };
            let mut a = attrs(&l.attributes);
            for k in ["deployment.environment.name", "deployment.environment", "service.version", "k8s.pod.name", "k8s.namespace.name"] {
                if let Some(v) = res.get(k) {
                    a.entry(k.into()).or_insert_with(|| v.clone());
                }
            }
            out.push(LogRecord {
                ts: if ns > 0 { (ns / 1_000_000) as i64 } else { now_ms() },
                level: level.into(),
                source: String::new(),
                host: pick(&res, &["host.name", "k8s.node.name"]),
                service: pick(&res, &["service.name"]),
                body: match any(l.body.as_ref()) {
                    Value::String(s) => s,
                    Value::Null => String::new(),
                    v => v.to_string(),
                },
                attrs: a,
                trace_id: hex::encode(&l.trace_id),
                span_id: hex::encode(&l.span_id),
            });
        }
    }
    out
}

pub fn metrics(req: ExportMetricsServiceRequest) -> Vec<Sample> {
    let mut out = vec![];
    for rm in req.resource_metrics {
        let res = resource(rm.resource.as_ref());
        let host = pick(&res, &["host.name"]);
        let svc = pick(&res, &["service.name"]);
        for m in rm.scope_metrics.into_iter().flat_map(|s| s.metrics) {
            let mut push = |suffix: &str, kind: &'static str, unit: &str, ns: u64, a: &[KeyValue], extra: Option<(&str, String)>, value: f64| {
                let mut labels = attrs(a);
                if let Some((k, v)) = extra {
                    labels.insert(k.into(), v);
                }
                out.push(Sample {
                    name: format!("{}{suffix}", m.name),
                    host: host.clone(),
                    service: svc.clone(),
                    labels,
                    kind,
                    unit: unit.into(),
                    ts: (ns / 1_000_000) as i64,
                    value,
                });
            };
            let sum_kind = |t: i32| if t == AggregationTemporality::Delta as i32 { "delta" } else { "counter" };
            let num = |v: &Option<number_data_point::Value>| match v {
                Some(number_data_point::Value::AsDouble(d)) => *d,
                Some(number_data_point::Value::AsInt(i)) => *i as f64,
                None => f64::NAN,
            };
            match &m.data {
                Some(Data::Gauge(g)) => {
                    for p in &g.data_points {
                        push("", "gauge", &m.unit, p.time_unix_nano, &p.attributes, None, num(&p.value));
                    }
                }
                Some(Data::Sum(s)) => {
                    // UpDownCounter tăng giảm tự do nên xem như gauge.
                    let k = if s.is_monotonic { sum_kind(s.aggregation_temporality) } else { "gauge" };
                    for p in &s.data_points {
                        push("", k, &m.unit, p.time_unix_nano, &p.attributes, None, num(&p.value));
                    }
                }
                Some(Data::Histogram(h)) => {
                    let k = sum_kind(h.aggregation_temporality);
                    for p in &h.data_points {
                        let t = p.time_unix_nano;
                        push("_count", k, "", t, &p.attributes, None, p.count as f64);
                        push("_sum", k, &m.unit, t, &p.attributes, None, p.sum.unwrap_or(0.0));
                        if let Some(v) = p.max {
                            push("_max", "gauge", &m.unit, t, &p.attributes, None, v);
                        }
                    }
                }
                Some(Data::ExponentialHistogram(h)) => {
                    let k = sum_kind(h.aggregation_temporality);
                    for p in &h.data_points {
                        push("_count", k, "", p.time_unix_nano, &p.attributes, None, p.count as f64);
                        push("_sum", k, &m.unit, p.time_unix_nano, &p.attributes, None, p.sum.unwrap_or(0.0));
                    }
                }
                Some(Data::Summary(s)) => {
                    for p in &s.data_points {
                        push("_count", "counter", "", p.time_unix_nano, &p.attributes, None, p.count as f64);
                        push("_sum", "counter", &m.unit, p.time_unix_nano, &p.attributes, None, p.sum);
                        for q in &p.quantile_values {
                            push("", "gauge", &m.unit, p.time_unix_nano, &p.attributes, Some(("quantile", q.quantile.to_string())), q.value);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn is_json(h: &HeaderMap) -> bool {
    h.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json"))
}

/// google.rpc.Status, định dạng lỗi mà OTLP/HTTP quy định.
#[derive(Clone, PartialEq, Message)]
struct RpcStatus {
    #[prost(int32, tag = "1")]
    code: i32,
    #[prost(string, tag = "2")]
    message: String,
}

fn fail(json_mode: bool, e: Error) -> Response {
    let (status, message) = match e {
        Error::Api(s, _, m) => (s, m),
        Error::Internal(e) => {
            tracing::error!(error = format!("{e:#}"), "otlp");
            (StatusCode::SERVICE_UNAVAILABLE, "Lỗi tạm thời".into())
        }
    };
    if json_mode {
        (status, axum::Json(json!({"message": message}))).into_response()
    } else {
        (status, [(CONTENT_TYPE, "application/x-protobuf")], RpcStatus { code: 0, message }.encode_to_vec()).into_response()
    }
}

fn reply<T: Message + serde::Serialize>(json_mode: bool, r: T) -> Response {
    if json_mode {
        axum::Json(r).into_response()
    } else {
        ([(CONTENT_TYPE, "application/x-protobuf")], r.encode_to_vec()).into_response()
    }
}

fn decode<T: Message + Default + serde::de::DeserializeOwned>(h: &HeaderMap, b: &[u8]) -> Result<T, Error> {
    let raw = decode_body(h, b)?;
    if is_json(h) {
        serde_json::from_slice(&raw).map_err(|e| crate::error::bad(format!("JSON OTLP không hợp lệ: {e}")))
    } else {
        T::decode(raw.as_slice()).map_err(|e| crate::error::bad(format!("Protobuf OTLP không hợp lệ: {e}")))
    }
}

macro_rules! signal {
    ($http:ident, $req:ty, $resp:ident, $partial:ident, $field:ident, $convert:ident, $write:ident) => {
        async fn $convert(st: &St, key: Option<String>, req: $req) -> Result<$resp, Error> {
            let c = authorize(st, key, "ingest").await?;
            let o: Outcome = $write(st, &c, self::$http(req)).await?;
            Ok($resp {
                partial_success: (o.rejected > 0).then(|| $partial { $field: o.rejected as i64, error_message: o.message }),
            })
        }
    };
}
signal!(spans, ExportTraceServiceRequest, ExportTraceServiceResponse, ExportTracePartialSuccess, rejected_spans, take_spans, write_spans);
signal!(logs, ExportLogsServiceRequest, ExportLogsServiceResponse, ExportLogsPartialSuccess, rejected_log_records, take_logs, write_logs);
signal!(metrics, ExportMetricsServiceRequest, ExportMetricsServiceResponse, ExportMetricsPartialSuccess, rejected_data_points, take_metrics, write_metrics);

macro_rules! http_handler {
    ($name:ident, $take:ident) => {
        pub async fn $name(State(st): State<St>, h: HeaderMap, b: Bytes) -> Response {
            let j = is_json(&h);
            let r = match decode(&h, &b) {
                Ok(req) => $take(&st, key_from(&h), req).await,
                Err(e) => Err(e),
            };
            match r {
                Ok(r) => reply(j, r),
                Err(e) => fail(j, e),
            }
        }
    };
}
http_handler!(http_traces, take_spans);
http_handler!(http_logs, take_logs);
http_handler!(http_metrics, take_metrics);

pub struct Grpc(pub St);

fn grpc_status(e: Error) -> tonic::Status {
    match e {
        Error::Api(StatusCode::UNAUTHORIZED, _, _) => tonic::Status::unauthenticated("invalid ingest key"),
        Error::Api(StatusCode::SERVICE_UNAVAILABLE, _, _) => tonic::Status::unavailable("storage unavailable"),
        Error::Api(_, code, _) => tonic::Status::invalid_argument(code),
        Error::Internal(e) => {
            tracing::error!(error = format!("{e:#}"), "otlp grpc");
            tonic::Status::unavailable("temporary error")
        }
    }
}

macro_rules! grpc {
    ($trait:ident, $req:ty, $resp:ty, $take:ident) => {
        #[tonic::async_trait]
        impl $trait for Grpc {
            async fn export(&self, r: tonic::Request<$req>) -> Result<tonic::Response<$resp>, tonic::Status> {
                let key = key_from(&r.metadata().clone().into_headers());
                $take(&self.0, key, r.into_inner()).await.map(tonic::Response::new).map_err(grpc_status)
            }
        }
    };
}
grpc!(TraceService, ExportTraceServiceRequest, ExportTraceServiceResponse, take_spans);
grpc!(LogsService, ExportLogsServiceRequest, ExportLogsServiceResponse, take_logs);
grpc!(MetricsService, ExportMetricsServiceRequest, ExportMetricsServiceResponse, take_metrics);

pub async fn serve_grpc(st: St, addr: std::net::SocketAddr) -> anyhow::Result<()> {
    use opentelemetry_proto::tonic::collector::{
        logs::v1::logs_service_server::LogsServiceServer, metrics::v1::metrics_service_server::MetricsServiceServer,
        trace::v1::trace_service_server::TraceServiceServer,
    };
    use tonic::codec::CompressionEncoding::Gzip;
    const MAX: usize = 32 << 20;
    tonic::transport::Server::builder()
        .add_service(TraceServiceServer::new(Grpc(st.clone())).accept_compressed(Gzip).max_decoding_message_size(MAX))
        .add_service(MetricsServiceServer::new(Grpc(st.clone())).accept_compressed(Gzip).max_decoding_message_size(MAX))
        .add_service(LogsServiceServer::new(Grpc(st)).accept_compressed(Gzip).max_decoding_message_size(MAX))
        .serve(addr)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_trace_with_exception() {
        let r: ExportTraceServiceRequest = serde_json::from_value(json!({"resourceSpans":[{
            "resource":{"attributes":[{"key":"service.name","value":{"stringValue":"shop"}}]},
            "scopeSpans":[{"spans":[{
                "traceId":"5b8efff798038103d269b633813fc60c","spanId":"eee19b7ec3c1b174","name":"SELECT","kind":3,
                "startTimeUnixNano":"1735689600000000000","endTimeUnixNano":"1735689600250000000",
                "attributes":[{"key":"db.system","value":{"stringValue":"postgresql"}},{"key":"db.name","value":{"stringValue":"orders"}}],
                "events":[{"timeUnixNano":"1735689600100000000","name":"exception","attributes":[
                    {"key":"exception.type","value":{"stringValue":"DbError"}},{"key":"exception.message","value":{"stringValue":"boom"}}]}],
                "status":{"code":2}}]}]}]}))
        .unwrap();
        let s = spans(r).pop().unwrap();
        assert_eq!(s.row["trace_id"], "5b8efff798038103d269b633813fc60c");
        assert_eq!((s.row["duration_us"].as_u64(), s.row["peer"].as_str(), s.row["peer_type"].as_str()), (Some(250000), Some("postgresql/orders"), Some("db")));
        assert_eq!(s.row["error"], 1);
        let e = s.error.unwrap();
        assert_eq!((e.kind.as_str(), e.message.as_str(), e.service.as_str()), ("DbError", "boom", "shop"));
    }
}
