pub mod account;
pub mod admin;
pub mod alerts;
pub mod config;
pub mod extras;
pub mod heartbeats;
pub mod oncall;
pub mod orgs;
pub mod status;
pub mod synthetics;
pub mod telemetry;

use crate::{
    error::{bad, Error, Result},
    state::St,
};
use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;

pub fn router() -> Router<St> {
    resources().merge(account::routes()).merge(synthetics::probe_routes())
}

/// Tài nguyên dùng chung cho console và REST API công khai.
fn resources() -> Router<St> {
    Router::new()
        .merge(orgs::routes())
        .merge(admin::routes())
        .merge(telemetry::routes())
        .merge(config::routes())
        .merge(synthetics::routes())
        .merge(alerts::routes())
        .merge(heartbeats::routes())
        .merge(oncall::routes())
        .merge(status::routes())
        .merge(extras::routes())
}

/// Phần xem công khai, không đăng nhập.
pub fn public() -> Router<St> {
    status::public_routes().merge(extras::public_routes())
}

/// REST API `/api/v1`: cùng tài nguyên với console nhưng chỉ nhận API token.
pub fn v1(st: St) -> Router<St> {
    resources()
        .route("/me", get(account::me))
        .layer(axum::middleware::from_fn_with_state(st, v1_guard))
        .route("/openapi.json", get(crate::openapi::serve))
}

const V1_PER_MINUTE: u32 = 600;

/// Chặn cookie để REST API không có bề mặt CSRF, và giới hạn tần suất theo token.
async fn v1_guard(State(st): State<St>, req: Request, next: Next) -> Response {
    let token = req.headers().get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let Some(t) = token.filter(|t| t.starts_with("vmt_") && t.len() < 200) else {
        let m = "Cần header Authorization: Bearer với API token bắt đầu bằng vmt_";
        return Error::Api(StatusCode::UNAUTHORIZED, "unauthorized", m.into()).into_response();
    };
    let (n, reset) = st.hit_rate(format!("v1:{}", hex::encode(&crate::crypto::hash_token(t)[..12])));
    let mut r = if n > V1_PER_MINUTE {
        let mut r = Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", format!("Vượt quá {V1_PER_MINUTE} yêu cầu mỗi phút")).into_response();
        r.headers_mut().insert("retry-after", reset.into());
        r
    } else {
        next.run(req).await
    };
    let h = r.headers_mut();
    h.insert("x-ratelimit-limit", V1_PER_MINUTE.into());
    h.insert("x-ratelimit-remaining", V1_PER_MINUTE.saturating_sub(n).into());
    h.insert("x-ratelimit-reset", reset.into());
    if let Ok(v) = HeaderValue::from_str(&uuid::Uuid::now_v7().to_string()) {
        h.insert("x-request-id", v);
    }
    r
}

/// Kiểm tra tên hiển thị: không rỗng, độ dài hợp lý, không có ký tự điều khiển.
pub fn name(s: &str) -> Result<String> {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > 120 || t.chars().any(char::is_control) {
        return Err(bad("Tên cần từ 1 đến 120 ký tự"));
    }
    Ok(t.into())
}

pub fn email(s: &str) -> Result<String> {
    let t = s.trim().to_lowercase();
    if t.len() > 254 || t.parse::<lettre::Address>().is_err() {
        return Err(bad("Email không hợp lệ"));
    }
    Ok(t)
}

#[derive(Deserialize)]
pub struct Page {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub offset: i64,
}

impl Page {
    pub fn like(&self) -> String {
        format!("%{}%", self.q.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
    }
    pub fn off(&self) -> i64 {
        self.offset.max(0)
    }
}
