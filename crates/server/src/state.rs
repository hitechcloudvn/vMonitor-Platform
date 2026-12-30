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
    /// Metric sinh từ log, theo dự án.
    pub logmetric_cache: DashMap<Uuid, (Instant, Arc<Vec<crate::logmetrics::LogMetric>>)>,
    /// Phản hồi của trang trạng thái công khai, để lượng xem lớn không dồn vào cơ sở dữ liệu.
    pub status_cache: DashMap<String, (Instant, Arc<serde_json::Value>)>,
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
        self.hit_rate(key).0 <= max
    }

    /// Ghi nhận một lần gọi, trả số lần trong cửa sổ hiện tại và số giây đến khi cửa sổ mới bắt đầu.
    pub fn hit_rate(&self, key: String) -> (u32, u64) {
        let mut e = self.rate.entry(key).or_insert((Instant::now(), 0));
        if e.0.elapsed().as_secs() >= 60 {
            *e = (Instant::now(), 0);
        }
        e.1 = e.1.saturating_add(1);
        (e.1, 60 - e.0.elapsed().as_secs().min(59))
    }
}
