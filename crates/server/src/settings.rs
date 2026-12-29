//! Cấu hình toàn hệ thống do quản trị viên nền tảng chỉnh trong console. Bí mật được mã hóa.

use crate::{exec, error::Result, state::St};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;

pub async fn load<T: DeserializeOwned + Default>(st: &St, key: &str) -> Result<T> {
    let r: Option<Option<Vec<u8>>> = sqlx::query_scalar("select value_enc from settings where key = $1").bind(key).fetch_optional(&st.pg).await?;
    Ok(match r.flatten() {
        Some(b) => st.sealer.open_json(&b)?,
        None => T::default(),
    })
}

pub async fn save<T: Serialize>(st: &St, key: &str, v: &T) -> Result<()> {
    exec!(&st.pg, "insert into settings(key, value_enc) values ($1,$2) on conflict (key) do update set value_enc = excluded.value_enc", key, st.sealer.seal_json(v))?;
    Ok(())
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
    /// none | starttls | tls
    pub security: String,
    pub username: String,
    pub password: String,
    pub from: String,
}

/// Cổng SMS bất kỳ có API HTTP. `{{phone}}` và `{{message}}` được thay khi gửi.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Sms {
    pub url: String,
    pub method: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    /// Chuỗi phải có trong phản hồi để coi là thành công (nhiều cổng trả HTTP 200 cả khi lỗi).
    pub success_contains: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Billing {
    pub vat_percent: f64,
    pub due_days: i64,
}

impl Default for Billing {
    fn default() -> Self {
        Self { vat_percent: 10.0, due_days: 7 }
    }
}
