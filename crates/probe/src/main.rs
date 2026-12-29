//! vMonitor Probe: chạy ở mỗi vị trí giám sát (công cộng hoặc riêng tư), kéo việc từ server.
//! Chỉ cần kết nối ra ngoài nên đặt được sau NAT hoặc tường lửa.

use anyhow::{Context, Result};
use clap::Parser;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, Semaphore};
use uuid::Uuid;
use vmonitor_common::check::{Assignment, AssignmentList, CheckResult};
use vmonitor_probe::{run::run, Policy};

#[derive(Parser)]
#[command(name = "vmonitor-probe", version)]
struct Args {
    #[arg(long, env = "VM_SERVER")]
    server: String,
    /// Token của vị trí, tạo trong console.
    #[arg(long, env = "VM_LOCATION_TOKEN", hide_env_values = true)]
    token: String,
    /// Số bài kiểm tra chạy đồng thời.
    #[arg(long, env = "VM_CONCURRENCY", default_value_t = 100)]
    concurrency: usize,
}

struct Job {
    a: Assignment,
    next: Instant,
}

/// Rải đều các bài kiểm tra trong chu kỳ, ổn định qua các lần khởi động.
fn jitter(id: Uuid, interval: u32) -> Duration {
    Duration::from_millis((id.as_u128() % (interval as u128 * 1000).max(1)) as u64)
}

fn sync(jobs: &mut HashMap<Uuid, Job>, list: Vec<Assignment>, now: Instant) {
    let mut keep = HashMap::with_capacity(list.len());
    for a in list {
        let next = match jobs.remove(&a.check_id) {
            Some(j) if j.a.run_seq != a.run_seq => now,
            Some(j) if j.a.interval_secs == a.interval_secs => j.next,
            // Bài mới chạy trong vòng 5 giây để người dùng thấy kết quả ngay.
            _ => now + jitter(a.check_id, a.interval_secs.min(5)),
        };
        keep.insert(a.check_id, Job { a, next });
    }
    *jobs = keep;
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_env("VM_LOG").unwrap_or_else(|_| "info".into())).init();
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args = Args::parse();
    let base = args.server.trim_end_matches('/').to_string();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let (tx, rx) = mpsc::channel::<CheckResult>(10_000);
    tokio::spawn(report(http.clone(), base.clone(), args.token.clone(), rx));

    let slots = Arc::new(Semaphore::new(args.concurrency.max(1)));
    let mut jobs: HashMap<Uuid, Job> = HashMap::new();
    let mut policy = Policy { allow_private: false };
    let mut poll = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tracing::info!(server = base, "probe khởi động");
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = tokio::signal::ctrl_c() => return Ok(()),
            _ = term.recv() => return Ok(()),
        }
        let now = Instant::now();
        if now >= poll {
            poll = now + Duration::from_secs(5);
            match assignments(&http, &base, &args.token).await {
                Ok(l) => {
                    policy.allow_private = l.allow_private;
                    sync(&mut jobs, l.assignments, now);
                }
                // Mất kết nối server thì vẫn chạy tiếp danh sách đang có.
                Err(e) => tracing::warn!(error = format!("{e:#}"), "không lấy được danh sách bài kiểm tra"),
            }
        }
        for j in jobs.values_mut().filter(|j| j.next <= now) {
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                tracing::warn!("đã dùng hết suất chạy đồng thời, tăng VM_CONCURRENCY");
                break;
            };
            j.next = now + Duration::from_secs(j.a.interval_secs as u64);
            let (a, tx) = (j.a.clone(), tx.clone());
            tokio::spawn(async move {
                let r = run(&a, policy).await;
                drop(slot);
                if tx.send(r).await.is_err() {
                    tracing::error!("kênh gửi kết quả đã đóng");
                }
            });
        }
    }
}

async fn assignments(http: &reqwest::Client, base: &str, token: &str) -> Result<AssignmentList> {
    Ok(http
        .get(format!("{base}/api/console/probe/assignments"))
        .bearer_auth(token)
        .header("x-vm-version", env!("CARGO_PKG_VERSION"))
        .send()
        .await?
        .error_for_status()
        .context("server từ chối token")?
        .json()
        .await?)
}

/// Gửi kết quả theo lô, giữ lại và thử tiếp khi server không sẵn sàng.
async fn report(http: reqwest::Client, base: String, token: String, mut rx: mpsc::Receiver<CheckResult>) {
    let mut buf: Vec<CheckResult> = vec![];
    let mut wait = Duration::from_secs(1);
    loop {
        if buf.is_empty() {
            match rx.recv().await {
                Some(r) => buf.push(r),
                None => return,
            }
        }
        tokio::time::sleep(wait).await;
        while buf.len() < 10_000 {
            match rx.try_recv() {
                Ok(r) => buf.push(r),
                Err(_) => break,
            }
        }
        let n = buf.len().min(500);
        let r = http.post(format!("{base}/api/console/probe/results")).bearer_auth(&token).json(&buf[..n]).send().await.and_then(|r| r.error_for_status());
        match r {
            Ok(_) => {
                buf.drain(..n);
                wait = Duration::from_secs(1);
            }
            Err(e) => {
                tracing::warn!(error = %e, pending = buf.len(), "gửi kết quả thất bại");
                wait = (wait * 2).min(Duration::from_secs(60));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmonitor_common::check::CheckSpec;

    fn a(id: u128, interval: u32, seq: i64) -> Assignment {
        Assignment { check_id: Uuid::from_u128(id), interval_secs: interval, timeout_ms: 1000, retries: 0, retry_delay_ms: 0, run_seq: seq, spec: CheckSpec::Tcp { host: "a".into(), port: 1 } }
    }

    #[test]
    fn schedule_sync() {
        let (mut jobs, now) = (HashMap::new(), Instant::now());
        sync(&mut jobs, vec![a(1, 60, 0), a(2, 60, 0)], now);
        assert!(jobs.values().all(|j| j.next < now + Duration::from_secs(5)));
        let later = now + Duration::from_secs(50);
        jobs.values_mut().for_each(|j| j.next = later);
        sync(&mut jobs, vec![a(1, 60, 1)], now);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[&Uuid::from_u128(1)].next, now, "chạy ngay khi run_seq đổi");
        jobs.values_mut().for_each(|j| j.next = later);
        sync(&mut jobs, vec![a(1, 60, 1)], now);
        assert_eq!(jobs[&Uuid::from_u128(1)].next, later, "không đổi thì giữ lịch");
    }
}
