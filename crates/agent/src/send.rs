use anyhow::Result;
use reqwest::StatusCode;
use serde::Serialize;
use std::{io::Write, time::Duration};

#[derive(Clone)]
pub struct Sender {
    http: reqwest::Client,
    base: String,
    key: String,
}

pub enum Sent {
    Ok,
    /// Server từ chối vĩnh viễn (dữ liệu sai): gửi lại cũng vô ích.
    Rejected,
    Retry,
}

impl Sender {
    pub fn new(base: &str, key: &str) -> Result<Self> {
        Ok(Self { http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build()?, base: base.into(), key: key.into() })
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub async fn post(&self, path: &str, body: &impl Serialize) -> Sent {
        let gz = || -> Result<Vec<u8>> {
            let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            e.write_all(&serde_json::to_vec(body)?)?;
            Ok(e.finish()?)
        };
        let gz = match gz() {
            Ok(b) => b,
            Err(e) => {
                tracing::error!(error = %e, "không đóng gói được dữ liệu");
                return Sent::Rejected;
            }
        };
        let r = self
            .http
            .post(format!("{}{path}", self.base))
            .header("x-vm-key", &self.key)
            .header("content-type", "application/json")
            .header("content-encoding", "gzip")
            .body(gz)
            .send()
            .await;
        match r {
            Ok(r) if r.status().is_success() => {
                let o: serde_json::Value = r.json().await.unwrap_or_default();
                if o["rejected"].as_u64().unwrap_or(0) > 0 {
                    tracing::warn!(rejected = %o["rejected"], reason = %o["message"], "server từ chối một phần dữ liệu");
                }
                Sent::Ok
            }
            Ok(r) if matches!(r.status(), StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE | StatusCode::UNSUPPORTED_MEDIA_TYPE) => {
                tracing::error!(status = %r.status(), "server từ chối dữ liệu");
                Sent::Rejected
            }
            Ok(r) => {
                tracing::warn!(status = %r.status(), "gửi thất bại, sẽ thử lại");
                Sent::Retry
            }
            Err(e) => {
                tracing::warn!(error = %e.without_url(), "không kết nối được server, sẽ thử lại");
                Sent::Retry
            }
        }
    }

    /// Gửi đến khi thành công hoặc bị từ chối hẳn.
    pub async fn post_until_done(&self, path: &str, body: &impl Serialize) {
        let mut wait = Duration::from_secs(1);
        while matches!(self.post(path, body).await, Sent::Retry) {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }
}
