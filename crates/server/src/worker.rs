//! Vòng lặp nền. Việc cần chạy đơn lẻ được bảo vệ bằng advisory lock để chạy nhiều bản server an toàn.

use crate::{alerting, archive, billing, error::Error, exec, ingest, notify, report, state::St};
use std::{future::Future, time::Duration};

fn spawn<F, Fut>(name: &'static str, every: Duration, st: St, f: F)
where
    F: Fn(St) -> Fut + Send + 'static,
    Fut: Future<Output = anyhow::Result<()>> + Send,
{
    tokio::spawn(async move {
        let mut t = tokio::time::interval(every);
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            t.tick().await;
            if let Err(e) = f(st.clone()).await {
                tracing::error!(worker = name, error = format!("{e:#}"), "worker lỗi");
            }
        }
    });
}

/// Chạy `f` nếu giành được khóa; tiến trình khác đang giữ thì bỏ qua lượt này.
async fn locked<Fut: Future<Output = anyhow::Result<()>>>(st: &St, id: i64, f: Fut) -> anyhow::Result<()> {
    let mut tx = st.pg.begin().await?;
    let got: bool = sqlx::query_scalar("select pg_try_advisory_xact_lock($1)").bind(0x766d_0000 + id).fetch_one(&mut *tx).await?;
    let r = if got { f.await } else { Ok(()) };
    tx.commit().await?;
    r
}

fn any(e: Error) -> anyhow::Error {
    anyhow::anyhow!(e.message())
}

pub fn start(st: &St) {
    // Bộ đếm lượng dùng nằm trong bộ nhớ từng tiến trình nên mọi tiến trình đều phải chạy.
    spawn("usage", Duration::from_secs(5), st.clone(), |st| async move { ingest::flush_usage(&st).await.map_err(any) });
    spawn("cache", Duration::from_secs(60), st.clone(), |st| async move {
        st.known.retain(|_, t| t.elapsed() < Duration::from_secs(900));
        st.rate.retain(|_, v| v.0.elapsed() < Duration::from_secs(120));
        st.ingest_cache.retain(|_, v| v.0.elapsed() < Duration::from_secs(60));
        st.quota_cache.retain(|_, v| v.0.elapsed() < Duration::from_secs(60));
        st.logmetric_cache.retain(|_, v| v.0.elapsed() < Duration::from_secs(60));
        st.status_cache.retain(|_, v| v.0.elapsed() < Duration::from_secs(60));
        st.pipeline_cache.retain(|_, v| v.0.elapsed() < Duration::from_secs(60));
        Ok(())
    });
    if !st.cfg.workers {
        return;
    }
    spawn("alerts", Duration::from_secs(10), st.clone(), |st| async move { locked(&st, 1, async { alerting::tick(&st).await.map_err(any) }).await });
    spawn("notify", Duration::from_secs(3), st.clone(), |st| async move { while notify::run_queue(&st).await? == 50 {} Ok(()) });
    spawn("billing", Duration::from_secs(300), st.clone(), |st| async move { locked(&st, 2, async { billing::renew_due(&st).await.map_err(any) }).await });
    spawn("reports", Duration::from_secs(60), st.clone(), |st| async move { locked(&st, 5, async { report::send_due(&st).await.map_err(any) }).await });
    spawn("archive", Duration::from_secs(60), st.clone(), |st| async move { locked(&st, 3, archive::export_due(&st)).await });
    spawn("rehydrate", Duration::from_secs(5), st.clone(), |st| async move { locked(&st, 4, async { while archive::rehydrate_next(&st).await? {} Ok(()) }).await });
    spawn("cleanup", Duration::from_secs(3600), st.clone(), |st| async move {
        for sql in [
            "delete from sessions where expires_at < now()",
            "delete from password_links where expires_at < now()",
            "delete from notifications where status <> 'queued' and created_at < now() - interval '90 days'",
            "delete from heartbeat_pings where at < now() - interval '30 days'",
            "delete from events where at < now() - interval '400 days'",
            "delete from oncall_overrides where ends_at < now() - interval '30 days'",
            "delete from audit_logs where at < now() - interval '365 days'",
            "delete from hosts where last_seen < now() - interval '30 days'",
            "delete from metric_catalog where last_seen < now() - interval '100 days'",
            "delete from log_sources where last_seen < now() - interval '100 days'",
        ] {
            exec!(&st.pg, sql)?;
        }
        Ok(())
    });
}
