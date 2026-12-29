//! vMonitor Agent: gửi metric, log và syslog của host về vMonitor Platform.

mod config;
mod logs;
mod metrics;
mod send;
mod syslog;

use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use tokio::task::JoinSet;

#[derive(Parser)]
#[command(name = "vmonitor-agent", version)]
struct Args {
    #[arg(long, short, env = "VM_CONFIG", default_value = "/etc/vmonitor/agent.toml")]
    config: PathBuf,
    /// Chỉ kiểm tra tệp cấu hình rồi thoát.
    #[arg(long)]
    check: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_env("VM_LOG").unwrap_or_else(|_| "info".into())).init();
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args = Args::parse();
    let c = config::load(&args.config)?;
    if args.check {
        println!("Cấu hình hợp lệ");
        return Ok(());
    }
    let s = send::Sender::new(&c.server, &c.key)?;
    tracing::info!(host = c.hostname, server = c.server, "agent khởi động");
    let mut set: JoinSet<Result<()>> = JoinSet::new();
    if c.metrics.enabled {
        let (c, s) = (c.clone(), s.clone());
        set.spawn(async move {
            metrics::run(c, s).await;
            Ok(())
        });
    }
    for t in c.prometheus.clone() {
        let (c, s) = (c.clone(), s.clone());
        set.spawn(async move {
            metrics::scrape(c, t, s).await;
            Ok(())
        });
    }
    if !c.logs.is_empty() {
        set.spawn(logs::run(c.clone(), s.clone()));
    }
    if let Some(x) = c.syslog.clone() {
        set.spawn(syslog::run(x, s.clone()));
    }
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => Ok(()),
        _ = term.recv() => Ok(()),
        // Một thành phần dừng là lỗi: thoát để systemd khởi động lại.
        Some(r) = set.join_next() => r?,
    }
}
