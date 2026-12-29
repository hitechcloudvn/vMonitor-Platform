use clap::Args;

#[derive(Args, Clone)]
pub struct Config {
    /// Địa chỉ lắng nghe cho console, API và OTLP/HTTP.
    #[arg(long, env = "VM_LISTEN", default_value = "0.0.0.0:8080")]
    pub listen: String,
    /// Địa chỉ OTLP/gRPC. Để trống để tắt.
    #[arg(long, env = "VM_GRPC_LISTEN", default_value = "0.0.0.0:4317")]
    pub grpc_listen: String,
    #[arg(long, env = "VM_DATABASE_URL", hide_env_values = true)]
    pub database_url: String,
    #[arg(long, env = "VM_CLICKHOUSE_URL", default_value = "http://127.0.0.1:8123")]
    pub clickhouse_url: String,
    #[arg(long, env = "VM_CLICKHOUSE_USER", default_value = "default")]
    pub clickhouse_user: String,
    #[arg(long, env = "VM_CLICKHOUSE_PASSWORD", default_value = "", hide_env_values = true)]
    pub clickhouse_password: String,
    #[arg(long, env = "VM_CLICKHOUSE_DB", default_value = "vmonitor")]
    pub clickhouse_db: String,
    /// Khóa 32 byte dạng hex dùng để mã hóa bí mật trong cơ sở dữ liệu.
    #[arg(long, env = "VM_MASTER_KEY", hide_env_values = true)]
    pub master_key: String,
    /// URL công khai của console, dùng trong email và liên kết cảnh báo.
    #[arg(long, env = "VM_PUBLIC_URL", default_value = "http://localhost:8080")]
    pub public_url: String,
    /// Tin header X-Forwarded-For. Chỉ bật khi đứng sau reverse proxy của bạn.
    #[arg(long, env = "VM_TRUST_PROXY", default_value_t = false, action = clap::ArgAction::Set)]
    pub trust_proxy: bool,
    /// Cho webhook và vStorage gọi tới IP nội bộ. Chỉ dùng khi tự vận hành trong mạng tin cậy.
    #[arg(long, env = "VM_ALLOW_PRIVATE_EGRESS", default_value_t = false, action = clap::ArgAction::Set)]
    pub allow_private_egress: bool,
    /// Chạy worker nền (cảnh báo, thông báo, hóa đơn, lưu trữ) trong tiến trình này.
    #[arg(long, env = "VM_WORKERS", default_value_t = true, action = clap::ArgAction::Set)]
    pub workers: bool,
}

impl Config {
    pub fn secure_cookie(&self) -> bool {
        self.public_url.starts_with("https://")
    }
}
