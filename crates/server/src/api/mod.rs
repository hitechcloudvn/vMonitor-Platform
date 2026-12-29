pub mod account;
pub mod admin;
pub mod alerts;
pub mod config;
pub mod orgs;
pub mod synthetics;
pub mod telemetry;

use crate::{
    error::{bad, Result},
    state::St,
};
use axum::Router;
use serde::Deserialize;

pub fn router() -> Router<St> {
    Router::new()
        .merge(account::routes())
        .merge(orgs::routes())
        .merge(admin::routes())
        .merge(telemetry::routes())
        .merge(config::routes())
        .merge(synthetics::routes())
        .merge(alerts::routes())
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
