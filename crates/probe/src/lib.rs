//! Bộ thực thi bài kiểm tra Synthetic.

pub mod http;
pub mod run;

use anyhow::{bail, Context, Result};
use std::{
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};
use vmonitor_common::net::is_public;

/// Chính sách mạng của vị trí giám sát.
#[derive(Clone, Copy)]
pub struct Policy {
    /// Vị trí công cộng không được chạm vào mạng nội bộ của nhà cung cấp.
    pub allow_private: bool,
}

pub fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Phân giải và chọn địa chỉ hợp lệ; kết nối sau đó dùng đúng IP này để chống DNS rebinding.
pub async fn resolve(host: &str, port: u16, p: Policy) -> Result<SocketAddr> {
    let h = host.trim_matches(['[', ']']);
    let all: Vec<SocketAddr> = tokio::net::lookup_host((h, port)).await.with_context(|| format!("không phân giải được tên miền {h}"))?.collect();
    if all.is_empty() {
        bail!("tên miền {h} không có địa chỉ IP");
    }
    let mut ok: Vec<SocketAddr> = all.into_iter().filter(|a| p.allow_private || is_public(&a.ip())).collect();
    if ok.is_empty() {
        bail!("địa chỉ nội bộ không được phép từ vị trí công cộng, hãy dùng private location");
    }
    // Nhiều máy chủ probe không có IPv6 nên ưu tiên IPv4.
    ok.sort_by_key(|a| a.is_ipv6());
    Ok(ok[0])
}

pub async fn ping(ip: IpAddr, count: u8, timeout: Duration) -> Result<f64> {
    let cfg = match ip {
        IpAddr::V4(_) => surge_ping::Config::default(),
        IpAddr::V6(_) => surge_ping::Config::builder().kind(surge_ping::ICMP::V6).build(),
    };
    let client = surge_ping::Client::new(&cfg).context("không mở được socket ICMP (cần CAP_NET_RAW hoặc net.ipv4.ping_group_range)")?;
    let id = u16::from_le_bytes(uuid::Uuid::new_v4().as_bytes()[..2].try_into().expect("2 byte"));
    let mut pinger = client.pinger(ip, surge_ping::PingIdentifier(id)).await;
    pinger.timeout(timeout / count.max(1) as u32);
    let (mut sum, mut got) = (0.0, 0u32);
    for i in 0..count {
        if let Ok((_, d)) = pinger.ping(surge_ping::PingSequence(i as u16), &[0; 56]).await {
            sum += d.as_secs_f64() * 1000.0;
            got += 1;
        }
    }
    let lost = count as u32 - got;
    if got == 0 {
        bail!("mất toàn bộ {count} gói ICMP");
    }
    // Mất hơn nửa số gói thì coi như không ổn định.
    if lost * 2 > count as u32 {
        bail!("mất {lost}/{count} gói ICMP");
    }
    Ok(sum / got as f64)
}
