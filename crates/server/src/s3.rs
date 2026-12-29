//! Client S3 tối giản (SigV4, path-style) cho vStorage và các kho tương thích S3.

use crate::{crypto::hmac_sha256, netguard};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub access_key: String,
    pub secret_key: String,
}

#[derive(Clone)]
pub struct Bucket {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub cred: Credentials,
    pub allow_private: bool,
}

fn encode_path(p: &str) -> String {
    p.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Tạo header Authorization theo AWS Signature V4 (không có query string).
fn sign(method: &str, host: &str, path: &str, hash: &str, amz_date: &str, region: &str, c: &Credentials) -> String {
    let date = &amz_date[..8];
    let canonical = format!("{method}\n{path}\n\nhost:{host}\nx-amz-content-sha256:{hash}\nx-amz-date:{amz_date}\n\nhost;x-amz-content-sha256;x-amz-date\n{hash}");
    let scope = format!("{date}/{region}/s3/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", hex::encode(Sha256::digest(canonical.as_bytes())));
    let mut k = format!("AWS4{}", c.secret_key).into_bytes();
    for part in [date, region, "s3", "aws4_request"] {
        k = hmac_sha256(&k, part.as_bytes());
    }
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={}",
        c.access_key,
        hex::encode(hmac_sha256(&k, to_sign.as_bytes()))
    )
}

impl Bucket {
    async fn request(&self, method: reqwest::Method, key: &str, body: Vec<u8>) -> Result<Vec<u8>> {
        let path = encode_path(&format!("/{}/{key}", self.bucket));
        let url = format!("{}{path}", self.endpoint.trim_end_matches('/'));
        let (http, u) = netguard::client_for(&url, self.allow_private).await?;
        let host = match u.port() {
            Some(p) => format!("{}:{p}", u.host_str().context("endpoint thiếu host")?),
            None => u.host_str().context("endpoint thiếu host")?.to_string(),
        };
        let hash = hex::encode(Sha256::digest(&body));
        let date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let auth = sign(method.as_str(), &host, u.path(), &hash, &date, &self.region, &self.cred);
        let r = http
            .request(method, u)
            .timeout(std::time::Duration::from_secs(120))
            .header("x-amz-content-sha256", hash)
            .header("x-amz-date", date)
            .header("authorization", auth)
            .body(body)
            .send()
            .await?;
        let status = r.status();
        let data = r.bytes().await?.to_vec();
        if !status.is_success() {
            bail!("kho lưu trữ trả {status}: {}", vmonitor_common::text::truncate(&String::from_utf8_lossy(&data), 300));
        }
        Ok(data)
    }

    pub async fn put(&self, key: &str, body: Vec<u8>) -> Result<()> {
        self.request(reqwest::Method::PUT, key, body).await.map(|_| ())
    }

    pub async fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.request(reqwest::Method::GET, key, vec![]).await
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        self.request(reqwest::Method::DELETE, key, vec![]).await.map(|_| ())
    }
}
