//! Xác thực người dùng bằng cookie phiên hoặc API token cá nhân, và ghi nhật ký kiểm toán.

use crate::{
    crypto, exec,
    error::{forbidden, unauthorized, Error, Result},
    state::St,
};
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{request::Parts, HeaderMap, Method},
};
use serde_json::Value;
use std::net::SocketAddr;
use uuid::Uuid;

pub const COOKIE: &str = "vm_session";
pub const SESSION_HOURS: i64 = 12;

#[derive(Clone, Debug)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub ip: String,
    /// Băm của phiên hiện tại; `None` khi gọi bằng API token.
    pub session: Option<Vec<u8>>,
}

pub fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>, trust_proxy: bool) -> String {
    if trust_proxy {
        // Phần tử cuối do reverse proxy của ta thêm; các phần tử trước do client tự khai.
        if let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .map(str::trim)
            .filter(|v| v.parse::<std::net::IpAddr>().is_ok())
        {
            return ip.into();
        }
    }
    peer.map(|p| p.ip().to_string()).unwrap_or_default()
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// IP phía client, dùng cho endpoint chưa đăng nhập.
pub struct ClientIp(pub String);

impl FromRequestParts<St> for ClientIp {
    type Rejection = Error;
    async fn from_request_parts(p: &mut Parts, st: &St) -> Result<Self> {
        let peer = p.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
        Ok(Self(client_ip(&p.headers, peer, st.cfg.trust_proxy)))
    }
}

impl FromRequestParts<St> for User {
    type Rejection = Error;

    async fn from_request_parts(p: &mut Parts, st: &St) -> Result<Self> {
        let ClientIp(ip) = ClientIp::from_request_parts(p, st).await?;
        let mutating = !matches!(p.method, Method::GET | Method::HEAD);
        let bearer = p.headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));

        if let Some(t) = bearer {
            let r: Option<(Uuid, String, String, String, Option<Uuid>)> = sqlx::query_as(
                "update api_tokens t set last_used_at = now() from users u
                 where t.token_hash = $1 and u.id = t.user_id and u.status = 'active'
                   and (t.expires_at is null or t.expires_at > now())
                 returning u.id, u.email, u.name, t.scope, t.project_id",
            )
            .bind(crypto::hash_token(t))
            .fetch_optional(&st.pg)
            .await?;
            let (id, email, name, scope, only) = r.ok_or_else(unauthorized)?;
            // Kiểm ngay tại đây theo đường dẫn để mọi API, kể cả API thêm sau này, đều bị ràng buộc.
            if let Some(only) = only {
                let pid = p.uri.path().strip_prefix("/projects/").and_then(|s| s.split('/').next());
                if pid.and_then(|s| s.parse::<Uuid>().ok()) != Some(only) {
                    return Err(forbidden("API token chỉ dùng được cho một dự án"));
                }
            }
            // Các truy vấn telemetry dùng POST nhưng chỉ đọc.
            let read_only_post = p.uri.path().contains("/query/");
            if mutating && scope != "write" && !read_only_post {
                return Err(forbidden("API token chỉ có quyền đọc"));
            }
            return Ok(User { id, email, name, ip, session: None });
        }

        let hash = crypto::hash_token(cookie(&p.headers, COOKIE).ok_or_else(unauthorized)?);
        // Trang khác không tự gắn được header này nếu không qua CORS, nên nó chặn CSRF.
        if mutating && !p.headers.contains_key("x-vm-request") {
            return Err(forbidden("Thiếu header X-VM-Request"));
        }
        let r: Option<(Uuid, String, String)> = sqlx::query_as(
            "select u.id, u.email, u.name from sessions s join users u on u.id = s.user_id
             where s.token_hash = $1 and s.expires_at > now() and u.status = 'active'",
        )
        .bind(&hash)
        .fetch_optional(&st.pg)
        .await?;
        let (id, email, name) = r.ok_or_else(unauthorized)?;
        Ok(User { id, email, name, ip, session: Some(hash) })
    }
}

impl User {
    /// Các thao tác bảo mật tài khoản chỉ làm được trong phiên đăng nhập.
    pub fn require_session(&self) -> Result<&[u8]> {
        self.session.as_deref().ok_or_else(|| forbidden("Thao tác này cần phiên đăng nhập, không dùng được API token"))
    }

    pub async fn audit(&self, st: &St, org: Option<Uuid>, action: &str, target: impl ToString, detail: Value) -> Result<()> {
        exec!(
            &st.pg,
            "insert into audit_logs(org_id, user_id, actor, ip, action, target, detail) values ($1,$2,$3,$4,$5,$6,$7)",
            org, self.id, &self.email, &self.ip, action, target.to_string(), detail
        )?;
        Ok(())
    }
}
