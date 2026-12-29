use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// URL của vMonitor, ví dụ https://vmonitor.example.vn
    pub server: String,
    /// Khóa ingest. Có thể đặt qua biến môi trường VM_KEY thay vì ghi trong tệp.
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub hostname: String,
    /// Nhãn gắn vào mọi metric của host này.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default = "state_dir")]
    pub state_dir: PathBuf,
    #[serde(default)]
    pub metrics: Metrics,
    #[serde(default)]
    pub logs: Vec<LogSource>,
    #[serde(default)]
    pub syslog: Option<Syslog>,
    #[serde(default)]
    pub prometheus: Vec<Scrape>,
}

fn state_dir() -> PathBuf {
    "/var/lib/vmonitor-agent".into()
}
fn yes() -> bool {
    true
}
fn interval() -> u64 {
    30
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "interval")]
    pub interval_secs: u64,
    /// Tên tiến trình cần theo dõi số lượng, CPU và RAM.
    #[serde(default)]
    pub processes: Vec<String>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self { enabled: true, interval_secs: interval(), processes: vec![] }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct LogSource {
    /// Đường dẫn, hỗ trợ ký tự đại diện.
    pub path: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub service: String,
    /// Biểu thức nhận dạng dòng bắt đầu một log; các dòng không khớp được nối vào log trước (stack trace).
    #[serde(default)]
    pub multiline_start: Option<String>,
    /// Đọc cả nội dung có sẵn khi agent chạy lần đầu.
    #[serde(default)]
    pub from_beginning: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Syslog {
    #[serde(default)]
    pub udp: Option<String>,
    #[serde(default)]
    pub tcp: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Scrape {
    pub url: String,
    #[serde(default)]
    pub service: String,
    #[serde(default = "interval")]
    pub interval_secs: u64,
    /// Chỉ lấy metric có tiền tố này; để trống là lấy tất cả.
    #[serde(default)]
    pub include: Vec<String>,
}

pub fn load(path: &std::path::Path) -> Result<Config> {
    let text = std::fs::read_to_string(path).with_context(|| format!("không đọc được {}", path.display()))?;
    let mut c: Config = toml::from_str(&text).with_context(|| format!("cấu hình {} không hợp lệ", path.display()))?;
    if let Ok(k) = std::env::var("VM_KEY") {
        c.key = k;
    }
    if c.key.is_empty() {
        bail!("thiếu khóa ingest (key trong tệp cấu hình hoặc biến VM_KEY)");
    }
    if c.hostname.is_empty() {
        c.hostname = sysinfo::System::host_name().unwrap_or_else(|| "unknown".into());
    }
    c.server = c.server.trim_end_matches('/').into();
    c.metrics.interval_secs = c.metrics.interval_secs.max(10);
    Ok(c)
}
