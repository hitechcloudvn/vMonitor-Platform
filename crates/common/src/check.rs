//! Đặc tả bài kiểm tra Synthetic và kết quả mà probe trả về.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckSpec {
    Http(HttpSpec),
    Tcp {
        host: String,
        port: u16,
    },
    Ping {
        host: String,
        #[serde(default = "default_ping_count")]
        count: u8,
    },
    /// Kiểm tra chứng chỉ TLS còn hạn tối thiểu `min_days` ngày.
    Ssl {
        host: String,
        #[serde(default = "default_https_port")]
        port: u16,
        #[serde(default = "default_ssl_days")]
        min_days: i64,
    },
    /// Quét liên kết hỏng trên một trang.
    Links {
        url: String,
        #[serde(default = "default_max_links")]
        max_links: u16,
    },
    /// Kịch bản nhiều bước HTTP, có trích biến giữa các bước.
    Scenario {
        steps: Vec<ScenarioStep>,
    },
}

fn default_ping_count() -> u8 {
    3
}
fn default_https_port() -> u16 {
    443
}
fn default_ssl_days() -> i64 {
    14
}
fn default_max_links() -> u16 {
    50
}
fn default_method() -> String {
    "GET".into()
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HttpSpec {
    pub url: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default = "yes")]
    pub follow_redirects: bool,
    #[serde(default = "yes")]
    pub verify_tls: bool,
    #[serde(default)]
    pub assertions: Vec<Assertion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScenarioStep {
    pub name: String,
    #[serde(flatten)]
    pub request: HttpSpec,
    #[serde(default)]
    pub extract: Vec<Extract>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Extract {
    /// Tên biến, dùng lại ở bước sau bằng `{{name}}`.
    pub name: String,
    pub from: ExtractFrom,
    /// JSON pointer, tên header hoặc biểu thức chính quy (nhóm 1) tùy `from`.
    pub path: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExtractFrom {
    Json,
    Header,
    Regex,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Assertion {
    pub target: AssertTarget,
    pub op: AssertOp,
    /// Header name hoặc JSON pointer khi `target` cần.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AssertTarget {
    Status,
    LatencyMs,
    Body,
    Header,
    Json,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AssertOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Contains,
    NotContains,
    Matches,
    Exists,
}

impl CheckSpec {
    pub fn kind(&self) -> &'static str {
        match self {
            CheckSpec::Http(_) => "http",
            CheckSpec::Tcp { .. } => "tcp",
            CheckSpec::Ping { .. } => "ping",
            CheckSpec::Ssl { .. } => "ssl",
            CheckSpec::Links { .. } => "links",
            CheckSpec::Scenario { .. } => "scenario",
        }
    }

    pub fn target(&self) -> String {
        match self {
            CheckSpec::Http(h) => h.url.clone(),
            CheckSpec::Tcp { host, port } | CheckSpec::Ssl { host, port, .. } => {
                format!("{host}:{port}")
            }
            CheckSpec::Ping { host, .. } => host.clone(),
            CheckSpec::Links { url, .. } => url.clone(),
            CheckSpec::Scenario { steps } => {
                steps.first().map(|s| s.request.url.clone()).unwrap_or_default()
            }
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        fn url(u: &str) -> Result<(), String> {
            if u.len() > 2048 {
                return Err("URL quá dài (tối đa 2048 ký tự)".into());
            }
            if u.starts_with("http://") || u.starts_with("https://") {
                Ok(())
            } else {
                Err(format!("URL phải bắt đầu bằng http:// hoặc https://: {u}"))
            }
        }
        fn host(h: &str) -> Result<(), String> {
            if h.is_empty()
                || h.len() > 253
                || !h.chars().all(|c| c.is_alphanumeric() || ".-_:".contains(c))
            {
                Err(format!("Host không hợp lệ: {h}"))
            } else {
                Ok(())
            }
        }
        fn http(h: &HttpSpec) -> Result<(), String> {
            const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
            if !METHODS.contains(&h.method.as_str()) {
                return Err(format!("Phương thức HTTP không hỗ trợ: {}", h.method));
            }
            if h.headers.iter().any(|(k, v)| {
                k.is_empty() || k.contains(['\r', '\n', ':', ' ']) || v.contains(['\r', '\n'])
            }) {
                return Err("Header không hợp lệ".into());
            }
            if h.body.as_ref().is_some_and(|b| b.len() > 256 * 1024) {
                return Err("Body tối đa 256 KB".into());
            }
            Ok(())
        }
        match self {
            CheckSpec::Http(h) => url(&h.url).and_then(|_| http(h)),
            CheckSpec::Tcp { host: h, port } => {
                if *port == 0 {
                    return Err("Cổng phải từ 1 đến 65535".into());
                }
                host(h)
            }
            CheckSpec::Ssl { host: h, .. } => host(h),
            CheckSpec::Ping { host: h, count } => {
                if !(1..=10).contains(count) {
                    return Err("Số gói ping phải từ 1 đến 10".into());
                }
                host(h)
            }
            CheckSpec::Links { url: u, max_links } => {
                if !(1..=200).contains(max_links) {
                    return Err("Số liên kết quét phải từ 1 đến 200".into());
                }
                url(u)
            }
            CheckSpec::Scenario { steps } => {
                if steps.is_empty() || steps.len() > 20 {
                    return Err("Kịch bản cần từ 1 đến 20 bước".into());
                }
                for s in steps {
                    // Bước sau có thể dựng URL hoàn toàn từ biến đã trích.
                    if !s.request.url.starts_with("{{") {
                        url(&s.request.url)?;
                    }
                    http(&s.request)?;
                }
                Ok(())
            }
        }
    }
}

/// Bài kiểm tra mà server giao cho một probe.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Assignment {
    pub check_id: Uuid,
    pub interval_secs: u32,
    pub timeout_ms: u32,
    pub retries: u8,
    pub retry_delay_ms: u32,
    /// Tăng lên mỗi khi người dùng bấm "Chạy ngay".
    pub run_seq: i64,
    pub spec: CheckSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssignmentList {
    /// Private location được phép truy cập dải IP nội bộ.
    pub allow_private: bool,
    pub assignments: Vec<Assignment>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Timing {
    pub dns_ms: f64,
    pub connect_ms: f64,
    pub tls_ms: f64,
    pub ttfb_ms: f64,
    pub download_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub name: String,
    pub ok: bool,
    pub duration_ms: f64,
    pub status: u16,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckResult {
    pub check_id: Uuid,
    /// Mã duy nhất để server bỏ qua kết quả gửi lại.
    pub run_id: Uuid,
    /// Thời điểm chạy, epoch mili giây.
    pub ts: i64,
    pub ok: bool,
    pub duration_ms: f64,
    pub timing: Timing,
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub resolved_ip: String,
    #[serde(default)]
    pub cert_days_left: Option<i64>,
    #[serde(default)]
    pub attempts: u8,
    #[serde(default)]
    pub steps: Vec<StepResult>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_defaults_and_validation() {
        let c: CheckSpec = serde_json::from_str(r#"{"kind":"http","url":"https://a.vn"}"#).unwrap();
        assert!(c.validate().is_ok());
        assert_eq!(c.kind(), "http");
        let CheckSpec::Http(h) = &c else { panic!() };
        assert!(h.verify_tls && h.follow_redirects && h.method == "GET");
        for bad in [
            r#"{"kind":"http","url":"ftp://a"}"#,
            r#"{"kind":"http","url":"http://a","method":"TRACE"}"#,
            r#"{"kind":"http","url":"http://a","headers":{"X":"a\r\nb"}}"#,
            r#"{"kind":"tcp","host":"a b","port":1}"#,
            r#"{"kind":"tcp","host":"a","port":0}"#,
            r#"{"kind":"scenario","steps":[]}"#,
        ] {
            let c: CheckSpec = serde_json::from_str(bad).unwrap();
            assert!(c.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn scenario_roundtrip() {
        let j = r#"{"kind":"scenario","steps":[{"name":"login","url":"https://a.vn/login","method":"POST","extract":[{"name":"t","from":"json","path":"/token"}]},{"name":"me","url":"{{base}}/me"}]}"#;
        let c: CheckSpec = serde_json::from_str(j).unwrap();
        assert!(c.validate().is_ok());
        let again: CheckSpec = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(c, again);
    }
}
