//! Chặn SSRF: phân giải DNS trước, loại IP nội bộ, rồi ghim kết nối vào IP đã kiểm tra.

use anyhow::{bail, Context, Result};
use std::{net::SocketAddr, time::Duration};
use vmonitor_common::net::is_public;

/// Tạo HTTP client chỉ kết nối được tới các IP công cộng của `url`.
pub async fn client_for(url: &str, allow_private: bool) -> Result<(reqwest::Client, reqwest::Url)> {
    let u: reqwest::Url = url.parse().context("URL không hợp lệ")?;
    if !matches!(u.scheme(), "http" | "https") {
        bail!("chỉ hỗ trợ http/https");
    }
    let host = u.host_str().context("URL thiếu host")?.trim_matches(['[', ']']).to_string();
    let port = u.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .context("phân giải DNS quá thời gian")?
    .context("không phân giải được tên miền")?
    .filter(|a| allow_private || is_public(&a.ip()))
    .collect();
    if addrs.is_empty() {
        bail!("địa chỉ đích thuộc mạng nội bộ, không được phép");
    }
    let mut b = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        // Không theo chuyển hướng vì đích mới chưa được kiểm tra.
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("vMonitor/1.0");
    if host.parse::<std::net::IpAddr>().is_err() {
        b = b.resolve_to_addrs(&host, &addrs);
    }
    if allow_private {
        b = b.no_proxy();
    }
    Ok((b.build()?, u))
}
