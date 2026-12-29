//! Chạy một bài kiểm tra, gồm thử lại, đánh giá điều kiện và kịch bản nhiều bước.

use crate::{
    http::{self, Response},
    ms, ping, resolve, Policy,
};
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};
use uuid::Uuid;
use vmonitor_common::check::*;
use vmonitor_common::text::truncate;

#[derive(Default)]
struct Outcome {
    timing: Timing,
    status: u16,
    ip: String,
    cert: Option<i64>,
    steps: Vec<StepResult>,
    /// Thời gian đo riêng (ping); `None` thì lấy tổng thời gian chạy.
    duration: Option<f64>,
    error: Option<String>,
}

pub async fn run(a: &Assignment, p: Policy) -> CheckResult {
    let ts = chrono::Utc::now().timestamp_millis();
    let mut attempts = 0;
    let (mut out, mut elapsed);
    loop {
        attempts += 1;
        let start = Instant::now();
        out = match tokio::time::timeout(Duration::from_millis(a.timeout_ms as u64), execute(&a.spec, p, a.timeout_ms)).await {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => Outcome { error: Some(format!("{e:#}")), ..Default::default() },
            Err(_) => Outcome { error: Some(format!("quá thời gian {} ms", a.timeout_ms)), ..Default::default() },
        };
        elapsed = ms(start);
        if out.error.is_none() || attempts > a.retries {
            break;
        }
        tokio::time::sleep(Duration::from_millis(a.retry_delay_ms as u64)).await;
    }
    CheckResult {
        check_id: a.check_id,
        run_id: Uuid::new_v4(),
        ts,
        ok: out.error.is_none(),
        duration_ms: out.duration.unwrap_or(elapsed),
        timing: out.timing,
        status: out.status,
        error: out.error.unwrap_or_default(),
        resolved_ip: out.ip,
        cert_days_left: out.cert,
        attempts,
        steps: out.steps,
    }
}

async fn execute(spec: &CheckSpec, p: Policy, timeout_ms: u32) -> Result<Outcome> {
    match spec {
        CheckSpec::Http(h) => {
            let start = Instant::now();
            let r = http::fetch(h, p).await?;
            let error = check(h, &r, ms(start)).err().map(|e| e.to_string());
            Ok(Outcome { timing: r.timing, status: r.status, ip: r.ip, cert: r.cert_days_left, error, ..Default::default() })
        }
        CheckSpec::Tcp { host, port } => {
            let mut o = Outcome::default();
            let c = Instant::now();
            let addr = resolve(host, *port, p).await?;
            o.timing.dns_ms = ms(c);
            let c = Instant::now();
            http::tcp(addr).await?;
            o.timing.connect_ms = ms(c);
            o.ip = addr.ip().to_string();
            Ok(o)
        }
        CheckSpec::Ping { host, count } => {
            let c = Instant::now();
            let ip = resolve(host, 0, p).await?.ip();
            let dns = ms(c);
            let rtt = ping(ip, *count, Duration::from_millis(timeout_ms as u64 * 9 / 10)).await?;
            Ok(Outcome { timing: Timing { dns_ms: dns, connect_ms: rtt, ..Default::default() }, ip: ip.to_string(), duration: Some(rtt), ..Default::default() })
        }
        CheckSpec::Ssl { host, port, min_days } => {
            let mut o = Outcome::default();
            let c = Instant::now();
            let addr = resolve(host, *port, p).await?;
            o.timing.dns_ms = ms(c);
            let c = Instant::now();
            let s = http::tcp(addr).await?;
            o.timing.connect_ms = ms(c);
            let c = Instant::now();
            let (_, days) = http::tls(s, host, true).await?;
            o.timing.tls_ms = ms(c);
            o.ip = addr.ip().to_string();
            o.cert = days;
            match days {
                Some(d) if d < *min_days => o.error = Some(format!("chứng chỉ còn {d} ngày, thấp hơn ngưỡng {min_days} ngày")),
                None => o.error = Some("không đọc được chứng chỉ".into()),
                _ => {}
            }
            Ok(o)
        }
        CheckSpec::Links { url, max_links } => links(url, *max_links as usize, p).await,
        CheckSpec::Scenario { steps } => scenario(steps, p).await,
    }
}

fn get(url: &str) -> HttpSpec {
    HttpSpec { url: url.into(), method: "GET".into(), headers: Default::default(), body: None, follow_redirects: true, verify_tls: true, assertions: vec![] }
}

pub fn extract_links(base: &url::Url, html: &str) -> BTreeSet<String> {
    let re = Regex::new(r#"(?i)<(?:a|link|script|img|iframe|source)\b[^>]*?\s(?:href|src)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("regex");
    re.captures_iter(html)
        .filter_map(|c| c.get(1).or(c.get(2)))
        .filter_map(|m| base.join(&m.as_str().trim().replace("&amp;", "&")).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|mut u| {
            u.set_fragment(None);
            u.to_string()
        })
        .collect()
}

async fn links(url: &str, max: usize, p: Policy) -> Result<Outcome> {
    let r = http::fetch(&get(url), p).await?;
    if r.status >= 400 {
        return Ok(Outcome { status: r.status, ip: r.ip, timing: r.timing, error: Some(format!("trang trả về HTTP {}", r.status)), ..Default::default() });
    }
    let base: url::Url = r.url.parse()?;
    let list: Vec<String> = extract_links(&base, &String::from_utf8_lossy(&r.body)).into_iter().take(max).collect();
    let mut steps = vec![];
    // Tối đa 8 liên kết cùng lúc để không gây tải cho trang được kiểm tra.
    for chunk in list.chunks(8) {
        let mut set = tokio::task::JoinSet::new();
        for u in chunk.iter().cloned() {
            set.spawn(async move {
                let start = Instant::now();
                let r = tokio::time::timeout(Duration::from_secs(10), http::fetch(&get(&u), p)).await;
                let (status, error) = match r {
                    Ok(Ok(r)) if r.status == 404 || r.status == 410 || r.status >= 500 => (r.status, format!("HTTP {}", r.status)),
                    // 401/403/429 nghĩa là liên kết tồn tại nhưng chặn robot.
                    Ok(Ok(r)) => (r.status, String::new()),
                    Ok(Err(e)) => (0, format!("{e:#}")),
                    Err(_) => (0, "quá thời gian".into()),
                };
                StepResult { ok: error.is_empty(), name: u, duration_ms: ms(start), status, error }
            });
        }
        while let Some(Ok(s)) = set.join_next().await {
            steps.push(s);
        }
    }
    let broken: Vec<&StepResult> = steps.iter().filter(|s| !s.ok).collect();
    let error = (!broken.is_empty()).then(|| {
        let sample = broken.iter().take(3).map(|s| format!("{} ({})", s.name, s.error)).collect::<Vec<_>>().join(", ");
        format!("{}/{} liên kết hỏng: {sample}", broken.len(), steps.len())
    });
    steps.sort_by_key(|s| s.ok);
    Ok(Outcome { status: r.status, ip: r.ip, timing: r.timing, cert: r.cert_days_left, error, steps, ..Default::default() })
}

fn fill(s: &str, vars: &HashMap<String, String>) -> String {
    let mut s = s.to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{{{k}}}}}"), v);
    }
    s
}

async fn scenario(steps: &[ScenarioStep], p: Policy) -> Result<Outcome> {
    let mut vars = HashMap::new();
    let mut o = Outcome::default();
    for s in steps {
        let mut spec = s.request.clone();
        spec.url = fill(&spec.url, &vars);
        spec.body = spec.body.map(|b| fill(&b, &vars));
        spec.headers.values_mut().for_each(|v| *v = fill(v, &vars));
        for a in &mut spec.assertions {
            a.value = fill(&a.value, &vars);
        }
        let start = Instant::now();
        let res = async {
            let r = http::fetch(&spec, p).await?;
            check(&spec, &r, ms(start)).map_err(|e| (e, r.status)).map(|_| r).or_else(|(e, st)| {
                o.status = st;
                Err(e)
            })
        }
        .await;
        let mut step = StepResult { name: s.name.clone(), ok: true, duration_ms: ms(start), status: 0, error: String::new() };
        let r = res.and_then(|r| {
            for e in &s.extract {
                let v = extract(e, &r).ok_or_else(|| anyhow!("không trích được biến {}", e.name))?;
                vars.insert(e.name.clone(), v);
            }
            Ok(r)
        });
        match r {
            Ok(r) => {
                step.status = r.status;
                o.status = r.status;
                o.ip = r.ip;
                o.cert = r.cert_days_left.or(o.cert);
                let (t, n) = (&mut o.timing, r.timing);
                t.dns_ms += n.dns_ms;
                t.connect_ms += n.connect_ms;
                t.tls_ms += n.tls_ms;
                t.ttfb_ms += n.ttfb_ms;
                t.download_ms += n.download_ms;
                o.steps.push(step);
            }
            Err(e) => {
                step.ok = false;
                step.status = o.status;
                step.error = format!("{e:#}");
                o.error = Some(format!("Bước \"{}\": {}", s.name, step.error));
                o.steps.push(step);
                break;
            }
        }
    }
    Ok(o)
}

fn json_at(body: &[u8], path: &str) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    // Nhận cả JSON pointer (/a/0/b) và dạng chấm (a.0.b).
    let ptr = if path.is_empty() || path.starts_with('/') { path.to_string() } else { format!("/{}", path.replace('.', "/")) };
    Some(match v.pointer(&ptr)? {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    })
}

fn extract(e: &Extract, r: &Response) -> Option<String> {
    match e.from {
        ExtractFrom::Json => json_at(&r.body, &e.path),
        ExtractFrom::Header => r.headers.get(&e.path.to_ascii_lowercase()).cloned(),
        ExtractFrom::Regex => {
            let re = Regex::new(&e.path).ok()?;
            let body = String::from_utf8_lossy(&r.body);
            let c = re.captures(&body)?;
            Some(c.get(1).or(c.get(0))?.as_str().to_string())
        }
    }
}

fn check(spec: &HttpSpec, r: &Response, elapsed: f64) -> Result<()> {
    // Không khai báo điều kiện về mã trạng thái thì mặc định chỉ chấp nhận dưới 400.
    if !spec.assertions.iter().any(|a| a.target == AssertTarget::Status) && r.status >= 400 {
        bail!("HTTP {}", r.status);
    }
    for a in &spec.assertions {
        let (label, got) = match a.target {
            AssertTarget::Status => ("mã trạng thái".to_string(), Some(r.status.to_string())),
            AssertTarget::LatencyMs => ("thời gian phản hồi".into(), Some(format!("{elapsed:.0}"))),
            AssertTarget::Body => ("nội dung".into(), Some(String::from_utf8_lossy(&r.body).into_owned())),
            AssertTarget::Header => (format!("header {}", a.path), r.headers.get(&a.path.to_ascii_lowercase()).cloned()),
            AssertTarget::Json => (format!("JSON {}", a.path), json_at(&r.body, &a.path)),
        };
        if !holds(a.op, got.as_deref(), &a.value)? {
            let shown = match (&got, a.target) {
                (None, _) => "không có".to_string(),
                (Some(_), AssertTarget::Body) => "không khớp".into(),
                (Some(g), _) => truncate(g, 100).to_string(),
            };
            bail!("{label}: nhận {shown}, cần {} {}", op_text(a.op), truncate(&a.value, 100));
        }
    }
    Ok(())
}

fn op_text(o: AssertOp) -> &'static str {
    match o {
        AssertOp::Eq => "=",
        AssertOp::Ne => "≠",
        AssertOp::Lt => "<",
        AssertOp::Gt => ">",
        AssertOp::Contains => "chứa",
        AssertOp::NotContains => "không chứa",
        AssertOp::Matches => "khớp",
        AssertOp::Exists => "tồn tại",
    }
}

fn holds(op: AssertOp, got: Option<&str>, want: &str) -> Result<bool> {
    let Some(g) = got else {
        return Ok(matches!(op, AssertOp::Ne | AssertOp::NotContains));
    };
    let nums = || Some((g.trim().parse::<f64>().ok()?, want.trim().parse::<f64>().ok()?));
    Ok(match op {
        AssertOp::Eq => g == want,
        AssertOp::Ne => g != want,
        AssertOp::Lt => nums().is_some_and(|(a, b)| a < b),
        AssertOp::Gt => nums().is_some_and(|(a, b)| a > b),
        AssertOp::Contains => g.contains(want),
        AssertOp::NotContains => !g.contains(want),
        AssertOp::Matches => Regex::new(want).map_err(|e| anyhow!("biểu thức không hợp lệ: {e}"))?.is_match(g),
        AssertOp::Exists => true,
    })
}
