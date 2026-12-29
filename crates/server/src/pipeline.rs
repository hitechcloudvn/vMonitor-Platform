//! Log Pipeline: phân tích, chuẩn hóa, che dữ liệu nhạy cảm trước khi lưu.

use crate::logquery::{self, normalize_level, Expr};
use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LogRecord {
    /// Epoch mili giây.
    pub ts: i64,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub service: String,
    pub body: String,
    #[serde(default)]
    pub attrs: BTreeMap<String, String>,
    #[serde(default)]
    pub trace_id: String,
    #[serde(default)]
    pub span_id: String,
}

pub const MAX_ATTRS: usize = 128;

impl LogRecord {
    pub fn get(&self, f: &str) -> Option<&str> {
        Some(match f {
            "message" | "body" => &self.body,
            "level" => &self.level,
            "source" => &self.source,
            "host" => &self.host,
            "service" => &self.service,
            "trace_id" => &self.trace_id,
            "span_id" => &self.span_id,
            _ => return self.attrs.get(f).map(String::as_str),
        })
    }

    pub fn set(&mut self, f: &str, v: String) {
        match f {
            "message" | "body" => self.body = v,
            "level" => self.level = normalize_level(&v).0.into(),
            "source" => self.source = v,
            "host" => self.host = v,
            "service" => self.service = v,
            "trace_id" => self.trace_id = v,
            "span_id" => self.span_id = v,
            _ if self.attrs.len() < MAX_ATTRS || self.attrs.contains_key(f) => {
                self.attrs.insert(f.into(), v);
            }
            _ => {}
        }
    }

    fn take(&mut self, f: &str) -> Option<String> {
        match f {
            "message" | "body" | "level" => self.get(f).map(str::to_string),
            "source" => Some(std::mem::take(&mut self.source)),
            "host" => Some(std::mem::take(&mut self.host)),
            "service" => Some(std::mem::take(&mut self.service)),
            "trace_id" => Some(std::mem::take(&mut self.trace_id)),
            "span_id" => Some(std::mem::take(&mut self.span_id)),
            _ => self.attrs.remove(f),
        }
    }
}

fn message() -> String {
    "message".into()
}

/// Cấu hình bộ xử lý như người dùng nhập.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Processor {
    /// Tách JSON thành các trường, lồng nhau nối bằng dấu chấm.
    Json {
        #[serde(default = "message")]
        source: String,
    },
    Grok {
        #[serde(default = "message")]
        source: String,
        pattern: String,
    },
    Regex {
        #[serde(default = "message")]
        source: String,
        pattern: String,
    },
    /// Tách `key=value`, hỗ trợ giá trị trong nháy kép.
    Kv {
        #[serde(default = "message")]
        source: String,
    },
    Rename { from: String, to: String },
    Remove { field: String },
    Set { field: String, value: String },
    Convert { field: String, to: Convert },
    /// Lấy thời gian của log từ một trường. `format` theo strftime, hoặc `iso8601`, `unix`, `unix_ms`.
    Date { field: String, format: String },
    Mask { preset: Mask, #[serde(default)] pattern: String },
    /// Bỏ log khớp điều kiện.
    Drop { query: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Convert {
    Integer,
    Float,
    Boolean,
    /// "1.5GB" → 1610612736
    Bytes,
    /// "250ms", "1.5s" → mili giây
    DurationMs,
    /// "12.5%" → 12.5
    Percentage,
    Lowercase,
    Uppercase,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Mask {
    Email,
    Phone,
    Card,
    Custom,
}

enum Step {
    Json(String),
    Regex(String, Regex),
    Kv(String),
    Rename(String, String),
    Remove(String),
    Set(String, String),
    Convert(String, Convert),
    Date(String, String),
    Mask(Regex, Mask),
    Drop(Expr),
}

pub struct Pipeline {
    filter: Expr,
    steps: Vec<Step>,
}

fn compile_regex(p: &str) -> Result<Regex, String> {
    if p.len() > 4096 {
        return Err("Biểu thức quá dài".into());
    }
    RegexBuilder::new(p).size_limit(2 << 20).build().map_err(|e| format!("Biểu thức không hợp lệ: {e}"))
}

const GROK: &[(&str, &str)] = &[
    ("WORD", r"\b\w+\b"),
    ("NOTSPACE", r"\S+"),
    ("SPACE", r"\s*"),
    ("DATA", r".*?"),
    ("GREEDYDATA", r".*"),
    ("INT", r"[+-]?\d+"),
    ("NUMBER", r"[+-]?(?:\d+(?:\.\d+)?|\.\d+)"),
    ("USER", r"[a-zA-Z0-9._@-]+"),
    ("IP", r"(?:\d{1,3}(?:\.\d{1,3}){3}|[0-9A-Fa-f:]*:[0-9A-Fa-f:.]+)"),
    ("HOSTNAME", r"[0-9A-Za-z][0-9A-Za-z.-]*"),
    ("IPORHOST", r"(?:%{IP}|%{HOSTNAME})"),
    ("UUID", r"[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}"),
    ("QUOTEDSTRING", r#""(?:[^"\\]|\\.)*""#),
    ("LOGLEVEL", r"(?i:trace|debug|info|notice|warn(?:ing)?|err(?:or)?|crit(?:ical)?|fatal|severe|alert|emerg(?:ency)?)"),
    ("TIMESTAMP_ISO8601", r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(?::\d{2}(?:[.,]\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?"),
    ("HTTPDATE", r"\d{2}/\w{3}/\d{4}:\d{2}:\d{2}:\d{2} [+-]\d{4}"),
    ("SYSLOGTIMESTAMP", r"\w{3} +\d{1,2} \d{2}:\d{2}:\d{2}"),
    ("URIPATH", r"/[^\s?#]*"),
    ("URIPATHPARAM", r"/\S*"),
    (
        "COMMONAPACHELOG",
        r#"%{IPORHOST:client_ip} \S+ %{NOTSPACE:user} \[%{HTTPDATE:timestamp}\] "(?:%{WORD:method} %{NOTSPACE:path}(?: HTTP/%{NUMBER:http_version})?|%{DATA:raw_request})" %{NUMBER:status} (?:%{NUMBER:bytes}|-)"#,
    ),
    ("COMBINEDAPACHELOG", r#"%{COMMONAPACHELOG} "%{DATA:referrer}" "%{DATA:user_agent}""#),
];

static GROK_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%\{(\w+)(?::([\w.@-]+))?\}").unwrap());

fn grok(pattern: &str) -> Result<Regex, String> {
    let mut p = pattern.to_string();
    for _ in 0..6 {
        if !GROK_REF.is_match(&p) {
            break;
        }
        let mut err = None;
        p = GROK_REF
            .replace_all(&p, |c: &regex::Captures| {
                let Some((_, body)) = GROK.iter().find(|(n, _)| *n == &c[1]) else {
                    err = Some(format!("Mẫu grok không tồn tại: {}", &c[1]));
                    return String::new();
                };
                match c.get(2) {
                    // Tên nhóm của crate regex không nhận '-' và '@'.
                    Some(f) => format!("(?P<{}>{body})", f.as_str().replace(['-', '@'], "_")),
                    None => format!("(?:{body})"),
                }
            })
            .into_owned();
        if let Some(e) = err {
            return Err(e);
        }
        if p.len() > 32768 {
            return Err("Mẫu grok quá dài".into());
        }
    }
    RegexBuilder::new(&p).size_limit(8 << 20).build().map_err(|e| format!("Mẫu grok không hợp lệ: {e}"))
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+").unwrap());
static PHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\+84|\b0)(?:[ .-]?\d){9}\b").unwrap());
static CARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d(?:[ -]?\d){12,18}\b").unwrap());

fn luhn(s: &str) -> bool {
    let d: Vec<u32> = s.chars().filter_map(|c| c.to_digit(10)).collect();
    d.iter()
        .rev()
        .enumerate()
        .map(|(i, &x)| if i % 2 == 1 { if x * 2 > 9 { x * 2 - 9 } else { x * 2 } } else { x })
        .sum::<u32>()
        % 10
        == 0
}

impl Pipeline {
    pub fn compile(filter: &str, procs: &[Processor]) -> Result<Self, String> {
        if procs.len() > 50 {
            return Err("Tối đa 50 bộ xử lý trong một pipeline".into());
        }
        let steps = procs
            .iter()
            .map(|p| {
                Ok(match p.clone() {
                    Processor::Json { source } => Step::Json(source),
                    Processor::Grok { source, pattern } => Step::Regex(source, grok(&pattern)?),
                    Processor::Regex { source, pattern } => Step::Regex(source, compile_regex(&pattern)?),
                    Processor::Kv { source } => Step::Kv(source),
                    Processor::Rename { from, to } => Step::Rename(from, to),
                    Processor::Remove { field } => Step::Remove(field),
                    Processor::Set { field, value } => Step::Set(field, value),
                    Processor::Convert { field, to } => Step::Convert(field, to),
                    Processor::Date { field, format } => Step::Date(field, format),
                    Processor::Mask { preset, pattern } => Step::Mask(
                        match preset {
                            Mask::Email => EMAIL.clone(),
                            Mask::Phone => PHONE.clone(),
                            Mask::Card => CARD.clone(),
                            Mask::Custom => compile_regex(&pattern)?,
                        },
                        preset,
                    ),
                    Processor::Drop { query } => Step::Drop(logquery::parse(&query)?),
                })
            })
            .enumerate()
            .map(|(i, r): (usize, Result<Step, String>)| r.map_err(|e| format!("Bộ xử lý {}: {e}", i + 1)))
            .collect::<Result<_, _>>()?;
        Ok(Self { filter: logquery::parse(filter)?, steps })
    }

    /// Trả `false` nếu bản ghi bị bỏ. Bước nào không áp dụng được thì giữ nguyên dữ liệu.
    pub fn apply(&self, r: &mut LogRecord) -> bool {
        if !self.filter.matches(r) {
            return true;
        }
        for s in &self.steps {
            match s {
                Step::Json(src) => {
                    if let Some(Value::Object(o)) = r.get(src).and_then(|v| serde_json::from_str(v).ok()) {
                        apply_json(r, o);
                    }
                }
                Step::Regex(src, re) => {
                    let Some(text) = r.get(src).map(str::to_string) else { continue };
                    if let Some(c) = re.captures(&text) {
                        for n in re.capture_names().flatten() {
                            if let Some(m) = c.name(n) {
                                r.set(n, m.as_str().into());
                            }
                        }
                    }
                }
                Step::Kv(src) => {
                    let Some(text) = r.get(src).map(str::to_string) else { continue };
                    for (k, v) in parse_kv(&text) {
                        r.set(&k, v);
                    }
                }
                Step::Rename(from, to) => {
                    if let Some(v) = r.take(from).filter(|v| !v.is_empty()) {
                        r.set(to, v);
                    }
                }
                Step::Remove(f) => {
                    r.take(f);
                }
                Step::Set(f, v) => r.set(f, v.clone()),
                Step::Convert(f, to) => {
                    if let Some(v) = r.get(f).and_then(|v| convert(v, *to)) {
                        r.set(f, v);
                    }
                }
                Step::Date(f, fmt) => {
                    if let Some(t) = r.get(f).and_then(|v| parse_date(v, fmt)) {
                        r.ts = t;
                    }
                }
                Step::Mask(re, preset) => {
                    let mask = |s: &str| {
                        re.replace_all(s, |c: &regex::Captures| {
                            if *preset == Mask::Card && !luhn(&c[0]) {
                                c[0].to_string()
                            } else {
                                "***".to_string()
                            }
                        })
                        .into_owned()
                    };
                    r.body = mask(&r.body);
                    r.attrs.values_mut().for_each(|v| *v = mask(v));
                }
                Step::Drop(e) => {
                    if e.matches(r) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Gộp một object JSON vào bản ghi, nhận dạng các tên trường phổ biến.
pub fn apply_json(r: &mut LogRecord, o: serde_json::Map<String, Value>) {
    for (k, v) in flatten(o) {
        match k.as_str() {
            "level" | "severity" | "lvl" | "loglevel" | "log.level" => r.set("level", v),
            "msg" | "message" | "log" => r.body = v,
            "service" | "service.name" | "app" => r.service = v,
            "host" | "hostname" => r.host = v,
            "trace_id" | "traceId" | "trace.id" => r.trace_id = v,
            "span_id" | "spanId" | "span.id" => r.span_id = v,
            _ => r.set(&k, v),
        }
    }
}

pub fn flatten(o: serde_json::Map<String, Value>) -> Vec<(String, String)> {
    fn go(prefix: &str, v: Value, depth: u8, out: &mut Vec<(String, String)>) {
        match v {
            Value::Object(m) if depth < 6 => {
                for (k, v) in m {
                    let key = if prefix.is_empty() { k } else { format!("{prefix}.{k}") };
                    go(&key, v, depth + 1, out);
                }
            }
            Value::Null => {}
            Value::String(s) => out.push((prefix.into(), s)),
            v => out.push((prefix.into(), v.to_string())),
        }
    }
    let mut out = vec![];
    go("", Value::Object(o), 0, &mut out);
    out
}

fn parse_kv(s: &str) -> Vec<(String, String)> {
    static KV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([\w.@-]+)=(?:"((?:[^"\\]|\\.)*)"|([^\s,;]*))"#).unwrap());
    KV.captures_iter(s)
        .map(|c| {
            let v = c.get(2).or(c.get(3)).map(|m| m.as_str()).unwrap_or("");
            (c[1].to_string(), v.replace("\\\"", "\""))
        })
        .collect()
}

fn split_unit(v: &str) -> Option<(f64, String)> {
    let v = v.trim();
    let i = v.find(|c: char| !(c.is_ascii_digit() || ".-+".contains(c))).unwrap_or(v.len());
    Some((v[..i].parse().ok()?, v[i..].trim().to_ascii_lowercase()))
}

fn num(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        format!("{}", f as i64)
    } else {
        f.to_string()
    }
}

pub fn convert(v: &str, to: Convert) -> Option<String> {
    Some(match to {
        Convert::Integer => format!("{}", v.trim().parse::<f64>().ok()?.trunc() as i64),
        Convert::Float => num(v.trim().parse::<f64>().ok()?),
        Convert::Boolean => match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => "true".into(),
            "0" | "false" | "no" | "off" => "false".into(),
            _ => return None,
        },
        Convert::Bytes => {
            let (n, u) = split_unit(v)?;
            let p = match u.trim_end_matches('b').trim_end_matches('i') {
                "" => 0,
                "k" => 1,
                "m" => 2,
                "g" => 3,
                "t" => 4,
                "p" => 5,
                _ => return None,
            };
            num((n * 1024f64.powi(p)).round())
        }
        Convert::DurationMs => {
            let (n, u) = split_unit(v)?;
            num(n * match u.as_str() {
                "ns" => 1e-6,
                "us" | "µs" => 1e-3,
                "ms" => 1.0,
                "" | "s" => 1e3,
                "m" | "min" => 6e4,
                "h" => 3.6e6,
                _ => return None,
            })
        }
        Convert::Percentage => {
            let (n, u) = split_unit(v)?;
            match u.as_str() {
                "" | "%" => num(n),
                _ => return None,
            }
        }
        Convert::Lowercase => v.to_lowercase(),
        Convert::Uppercase => v.to_uppercase(),
    })
}

pub fn parse_date(v: &str, fmt: &str) -> Option<i64> {
    let v = v.trim();
    match fmt {
        "unix" => v.parse::<f64>().ok().map(|f| (f * 1e3) as i64),
        "unix_ms" => v.parse().ok(),
        "iso8601" => {
            let v = v.replacen(' ', "T", 1).replace(',', ".");
            DateTime::parse_from_rfc3339(&v)
                .or_else(|_| DateTime::parse_from_str(&v, "%Y-%m-%dT%H:%M:%S%.f%z"))
                .map(|d| d.timestamp_millis())
                .ok()
                .or_else(|| {
                    NaiveDateTime::parse_from_str(&v, "%Y-%m-%dT%H:%M:%S%.f")
                        .ok()
                        .map(|d| Utc.from_utc_datetime(&d).timestamp_millis())
                })
        }
        f => {
            // chrono panic khi format sai lúc hiển thị, còn khi parse chỉ trả lỗi.
            DateTime::parse_from_str(v, f).map(|d| d.timestamp_millis()).ok().or_else(|| {
                NaiveDateTime::parse_from_str(v, f).ok().map(|d| Utc.from_utc_datetime(&d).timestamp_millis())
            })
        }
    }
}

/// Băm mẫu log: thay các token có chữ số bằng `*` để gom các dòng cùng dạng.
pub fn pattern_hash(body: &str) -> u64 {
    let mut h = Fnv::new();
    for (i, tok) in vmonitor_common::text::truncate(body, 1000)
        .split(|c: char| c.is_whitespace() || "=,;:()[]{}\"'/".contains(c))
        .filter(|t| !t.is_empty())
        .take(40)
        .enumerate()
    {
        if i > 0 {
            h.write(b" ");
        }
        h.write(if tok.bytes().any(|b| b.is_ascii_digit()) { b"*" } else { tok.as_bytes() });
    }
    h.0
}

/// FNV-1a 64 bit: ổn định giữa các phiên bản, khác với hasher mặc định của Rust.
pub struct Fnv(pub u64);

impl Fnv {
    pub fn new() -> Self {
        Fnv(0xcbf29ce484222325)
    }
    pub fn write(&mut self, b: &[u8]) {
        for x in b {
            self.0 = (self.0 ^ *x as u64).wrapping_mul(0x100000001b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(procs: Value, body: &str) -> Option<LogRecord> {
        let p: Vec<Processor> = serde_json::from_value(procs).unwrap();
        let mut r = LogRecord { body: body.into(), level: "info".into(), ..Default::default() };
        Pipeline::compile("", &p).unwrap().apply(&mut r).then_some(r)
    }

    #[test]
    fn nginx_access_log() {
        let r = run(
            json!([
                {"type":"grok","pattern":"%{COMBINEDAPACHELOG}"},
                {"type":"date","field":"timestamp","format":"%d/%b/%Y:%H:%M:%S %z"},
                {"type":"remove","field":"timestamp"},
                {"type":"rename","from":"client_ip","to":"net.client"}
            ]),
            r#"203.0.113.9 - - [10/Oct/2025:13:55:36 +0700] "GET /a?b=1 HTTP/1.1" 502 2326 "-" "curl/8""#,
        )
        .unwrap();
        assert_eq!(r.attrs["status"], "502");
        assert_eq!(r.attrs["path"], "/a?b=1");
        assert_eq!(r.attrs["net.client"], "203.0.113.9");
        assert_eq!(r.ts, 1760079336000);
        assert!(!r.attrs.contains_key("timestamp"));
    }

    #[test]
    fn json_kv_convert() {
        let r = run(
            json!([{"type":"json"},{"type":"convert","field":"size","to":"bytes"},{"type":"convert","field":"took","to":"duration_ms"}]),
            r#"{"msg":"done","level":"WARNING","size":"1.5GB","took":"1.5s","http":{"status":200},"service":"pay"}"#,
        )
        .unwrap();
        assert_eq!((r.body.as_str(), r.level.as_str(), r.service.as_str()), ("done", "warn", "pay"));
        assert_eq!((r.attrs["size"].as_str(), r.attrs["took"].as_str(), r.attrs["http.status"].as_str()), ("1610612736", "1500", "200"));
        let r = run(json!([{"type":"kv"}]), r#"user=an msg="xin chao" n=5"#).unwrap();
        assert_eq!((r.attrs["msg"].as_str(), r.attrs["n"].as_str()), ("xin chao", "5"));
    }

    #[test]
    fn masking() {
        let r = run(
            json!([{"type":"mask","preset":"email"},{"type":"mask","preset":"phone"},{"type":"mask","preset":"card"}]),
            "a.b@c.vn 0912345678 +84 912 345 678 4111 1111 1111 1111 order 1234567890123456",
        )
        .unwrap();
        assert_eq!(r.body, "*** *** *** *** order 1234567890123456");
    }

    #[test]
    fn drop_and_bad_config() {
        assert!(run(json!([{"type":"drop","query":"health"}]), "GET /health").is_none());
        let bad: Vec<Processor> = serde_json::from_value(json!([{"type":"grok","pattern":"%{NOPE:x}"}])).unwrap();
        assert!(Pipeline::compile("", &bad).is_err());
    }

    #[test]
    fn patterns_group_similar_lines() {
        assert_eq!(pattern_hash("user 12 login from 10.0.0.1"), pattern_hash("user 99 login from 10.9.8.7"));
        assert_ne!(pattern_hash("user 12 login"), pattern_hash("user 12 logout"));
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("2025-01-01 00:00:00,500", "iso8601"), Some(1735689600500));
        assert_eq!(parse_date("2025-01-01T07:00:00+07:00", "iso8601"), Some(1735689600000));
        assert_eq!(parse_date("rác", "%Q"), None);
    }
}
