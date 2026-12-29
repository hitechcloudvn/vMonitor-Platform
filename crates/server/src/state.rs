use crate::{ch::Ch, config::Config, crypto::Sealer, ingest::IngestCtx, pipeline::Pipeline, quota::Quotas};
use dashmap::DashMap;
use sqlx::PgPool;
use std::{
    sync::{atomic::AtomicI64, Arc},
    time::Instant,
};
use uuid::Uuid;

pub struct App {
    pub cfg: Config,
    pub pg: PgPool,
    pub ch: Ch,
    pub sealer: Sealer,
    pub quota_cache: DashMap<Uuid, (Instant, Quotas)>,
    pub ingest_cache: DashMap<Vec<u8>, (Instant, Option<Arc<IngestCtx>>)>,
    pub pipeline_cache: DashMap<Uuid, (Instant, Arc<Vec<Pipeline>>)>,
    /// Tổng dùng trong tháng theo (org, loại); đồng bộ định kỳ từ PostgreSQL.
    pub month_usage: DashMap<(Uuid, String), Arc<AtomicI64>>,
    /// Lượng dùng chưa ghi xuống PostgreSQL theo (org, project, loại).
    pub pending_usage: DashMap<(Uuid, Uuid, String), i64>,
    /// Host, metric, nguồn log đã biết: (project, loại, tên) và lần ghi gần nhất.
    pub known: DashMap<(Uuid, &'static str, String), Instant>,
    /// Đếm theo cửa sổ một phút để chống dò mật khẩu và lạm dụng.
    pub rate: DashMap<String, (Instant, u32)>,
}

pub type St = Arc<App>;

impl App {
    /// `true` nếu khóa còn trong giới hạn `max` lần mỗi phút.
    pub fn allow_rate(&self, key: String, max: u32) -> bool {
        let mut e = self.rate.entry(key).or_insert((Instant::now(), 0));
        if e.0.elapsed().as_secs() >= 60 {
            *e = (Instant::now(), 0);
        }
        e.1 += 1;
        e.1 <= max
    }
}
