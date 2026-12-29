//! Prometheus remote write 1.0, để nối hệ thống mã nguồn mở sẵn có.

use super::{authorize, decode_body, key_from, write_metrics, Sample};
use crate::{error::{bad, Result}, state::St};
use axum::{body::Bytes, extract::State, http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}};
use prost::Message;

#[derive(Clone, PartialEq, Message)]
pub struct WriteRequest {
    #[prost(message, repeated, tag = "1")]
    pub timeseries: Vec<TimeSeries>,
}
#[derive(Clone, PartialEq, Message)]
pub struct TimeSeries {
    #[prost(message, repeated, tag = "1")]
    pub labels: Vec<Label>,
    #[prost(message, repeated, tag = "2")]
    pub samples: Vec<PSample>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Label {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub value: String,
}
#[derive(Clone, PartialEq, Message)]
pub struct PSample {
    #[prost(double, tag = "1")]
    pub value: f64,
    #[prost(int64, tag = "2")]
    pub timestamp: i64,
}

pub fn convert(req: WriteRequest) -> Vec<Sample> {
    let mut out = vec![];
    for ts in req.timeseries {
        let mut s = Sample { kind: "gauge", ..Default::default() };
        for l in ts.labels {
            match l.name.as_str() {
                "__name__" => s.name = l.value,
                "host" | "hostname" => s.host = l.value,
                "service" => s.service = l.value,
                _ => {
                    s.labels.insert(l.name, l.value);
                }
            }
        }
        if ["_total", "_count", "_sum", "_bucket"].iter().any(|x| s.name.ends_with(x)) {
            s.kind = "counter";
        }
        // NaN đánh dấu chuỗi đã ngừng, không phải số liệu.
        out.extend(ts.samples.iter().filter(|p| p.value.is_finite()).map(|p| Sample { ts: p.timestamp, value: p.value, ..s.clone() }));
    }
    out
}

pub async fn remote_write(State(st): State<St>, h: HeaderMap, b: Bytes) -> Result<Response> {
    let c = authorize(&st, key_from(&h), "ingest").await?;
    let req = WriteRequest::decode(decode_body(&h, &b)?.as_slice()).map_err(|_| bad("Protobuf remote write không hợp lệ"))?;
    let o = write_metrics(&st, &c, convert(req)).await?;
    if o.rejected > 0 {
        // Prometheus không gửi lại khi nhận 4xx, và ghi thông điệp này vào log.
        return Ok((StatusCode::BAD_REQUEST, format!("nhận {}, từ chối {}: {}", o.accepted, o.rejected, o.message)).into_response());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}
