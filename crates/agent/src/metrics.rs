//! Thu thập chỉ số hệ thống và endpoint Prometheus.

use crate::{
    config::{Config, Scrape},
    send::{Sender, Sent},
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use sysinfo::{Disks, Networks, ProcessesToUpdate, System};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Sample {
    pub name: String,
    pub value: f64,
    pub ts: i64,
    pub unit: &'static str,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub service: String,
    pub labels: BTreeMap<String, String>,
}

struct Collector {
    sys: System,
    disks: Disks,
    nets: Networks,
    last: Instant,
    processes: Vec<String>,
    labels: BTreeMap<String, String>,
}

impl Collector {
    fn new(c: &Config) -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        Self {
            sys,
            disks: Disks::new_with_refreshed_list(),
            nets: Networks::new_with_refreshed_list(),
            last: Instant::now(),
            processes: c.metrics.processes.clone(),
            labels: c.labels.clone(),
        }
    }

    fn collect(&mut self) -> Vec<Sample> {
        let ts = chrono::Utc::now().timestamp_millis();
        let secs = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.disks.refresh(true);
        self.nets.refresh(true);
        let mut out = vec![];
        let base = self.labels.clone();
        let mut add = |name: &str, value: f64, unit: &'static str, labels: &[(&str, &str)]| {
            let mut l = base.clone();
            l.extend(labels.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            out.push(Sample { name: name.into(), value, ts, unit, kind: "gauge", service: String::new(), labels: l });
        };
        let pct = |a: u64, b: u64| if b > 0 { a as f64 * 100.0 / b as f64 } else { 0.0 };
        let s = &self.sys;
        add("system.cpu.usage", s.global_cpu_usage() as f64, "percent", &[]);
        add("system.cpu.cores", s.cpus().len() as f64, "", &[]);
        let l = System::load_average();
        add("system.load.1m", l.one, "", &[]);
        add("system.load.5m", l.five, "", &[]);
        add("system.load.15m", l.fifteen, "", &[]);
        // "Đã dùng" không tính cache có thể thu hồi.
        let used = s.total_memory().saturating_sub(s.available_memory());
        add("system.memory.total", s.total_memory() as f64, "bytes", &[]);
        add("system.memory.used", used as f64, "bytes", &[]);
        add("system.memory.usage", pct(used, s.total_memory()), "percent", &[]);
        add("system.swap.usage", pct(s.used_swap(), s.total_swap()), "percent", &[]);
        add("system.uptime", System::uptime() as f64, "duration_s", &[]);
        let mut seen = HashSet::new();
        for d in &self.disks {
            let (dev, mount) = (d.name().to_string_lossy(), d.mount_point().to_string_lossy());
            // Bind mount lặp lại cùng thiết bị, squashfs của snap luôn đầy 100%.
            if d.total_space() == 0 || mount.starts_with("/snap") || !seen.insert(dev.to_string()) {
                continue;
            }
            let used = d.total_space().saturating_sub(d.available_space());
            let l = [("device", &*dev), ("mount", &*mount)];
            add("system.disk.total", d.total_space() as f64, "bytes", &l);
            add("system.disk.used", used as f64, "bytes", &l);
            add("system.disk.usage", pct(used, d.total_space()), "percent", &l);
            let u = d.usage();
            add("system.disk.read", u.read_bytes as f64 / secs, "bytes/s", &l);
            add("system.disk.write", u.written_bytes as f64 / secs, "bytes/s", &l);
        }
        for (name, n) in &self.nets {
            if name == "lo" || name.starts_with("veth") {
                continue;
            }
            let l = [("interface", name.as_str())];
            add("system.net.rx", n.received() as f64 / secs, "bytes/s", &l);
            add("system.net.tx", n.transmitted() as f64 / secs, "bytes/s", &l);
            add("system.net.errors", (n.errors_on_received() + n.errors_on_transmitted()) as f64 / secs, "", &l);
        }
        if !self.processes.is_empty() {
            self.sys.refresh_processes(ProcessesToUpdate::All, true);
            for want in &self.processes {
                let (mut n, mut cpu, mut mem) = (0u32, 0.0, 0u64);
                // Trên Linux danh sách này gồm cả luồng, chỉ tính tiến trình.
                for p in self.sys.processes().values().filter(|p| p.thread_kind().is_none() && p.name().to_string_lossy() == want.as_str()) {
                    n += 1;
                    cpu += p.cpu_usage() as f64;
                    mem += p.memory();
                }
                let l = [("process", want.as_str())];
                add("process.count", n as f64, "", &l);
                add("process.cpu.usage", cpu, "percent", &l);
                add("process.memory.used", mem as f64, "bytes", &l);
            }
        }
        out
    }
}

fn meta() -> serde_json::Value {
    let s = System::new_all();
    let ips: Vec<String> = Networks::new_with_refreshed_list()
        .iter()
        .filter(|(n, _)| *n != "lo" && !n.starts_with("veth") && !n.starts_with("docker") && !n.starts_with("br-"))
        .flat_map(|(_, d)| d.ip_networks().iter().map(|i| i.addr.to_string()).collect::<Vec<_>>())
        .filter(|i| !i.starts_with("fe80"))
        .collect();
    json!({
        "os": System::long_os_version(), "kernel": System::kernel_version(), "arch": System::cpu_arch(),
        "cpu": s.cpus().first().map(|c| c.brand().trim().to_string()), "cores": s.cpus().len(), "memory": s.total_memory(),
        "ips": ips, "agent_version": env!("CARGO_PKG_VERSION"),
    })
}

/// Giữ tối đa một giờ số liệu (ở chu kỳ 30 giây) khi mất kết nối.
const MAX_BUFFER: usize = 120;

pub async fn run(c: Config, s: Sender) {
    let mut col = Collector::new(&c);
    let mut buf: VecDeque<Vec<Sample>> = VecDeque::new();
    let mut tick = tokio::time::interval(Duration::from_secs(c.metrics.interval_secs));
    let mut meta_at: Option<Instant> = None;
    tokio::time::sleep(Duration::from_secs(1)).await;
    loop {
        tick.tick().await;
        buf.push_back(col.collect());
        if buf.len() > MAX_BUFFER {
            buf.pop_front();
        }
        while let Some(b) = buf.front() {
            let with_meta = meta_at.is_none_or(|t| t.elapsed() > Duration::from_secs(3600));
            let body = json!({"host": c.hostname, "samples": b, "meta": with_meta.then(meta)});
            match s.post("/ingest/v1/metrics", &body).await {
                Sent::Retry => break,
                Sent::Ok if with_meta => meta_at = Some(Instant::now()),
                _ => {}
            }
            buf.pop_front();
        }
    }
}

/// Đọc định dạng văn bản của Prometheus.
pub fn parse_prom(text: &str, include: &[String], ts: i64) -> Vec<Sample> {
    let mut kinds: BTreeMap<&str, &str> = BTreeMap::new();
    let mut out = vec![];
    for line in text.lines().map(str::trim) {
        if let Some(t) = line.strip_prefix("# TYPE ") {
            if let Some((n, k)) = t.split_once(' ') {
                kinds.insert(n, k);
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, labels, rest) = match line.find('{') {
            Some(i) => match split_labels(&line[i + 1..]) {
                Some((l, r)) => (&line[..i], l, r),
                None => continue,
            },
            None => match line.split_once(char::is_whitespace) {
                Some((n, r)) => (n, BTreeMap::new(), r),
                None => continue,
            },
        };
        if !include.is_empty() && !include.iter().any(|p| name.starts_with(p.as_str())) {
            continue;
        }
        let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()) else { continue };
        let base = ["_bucket", "_count", "_sum"].iter().find_map(|s| name.strip_suffix(s)).filter(|b| kinds.contains_key(b));
        let counter = match base {
            Some(b) => matches!(kinds[b], "histogram" | "summary"),
            None => kinds.get(name).is_some_and(|k| *k == "counter"),
        };
        out.push(Sample { name: name.into(), value, ts, unit: "", kind: if counter { "counter" } else { "gauge" }, service: String::new(), labels });
    }
    out
}

fn split_labels(s: &str) -> Option<(BTreeMap<String, String>, &str)> {
    let mut out = BTreeMap::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches([' ', ',']);
        if let Some(r) = rest.strip_prefix('}') {
            return Some((out, r));
        }
        let (k, r) = rest.split_once("=\"")?;
        let mut v = String::new();
        let mut it = r.char_indices();
        let end = loop {
            match it.next()? {
                (_, '\\') => match it.next()?.1 {
                    'n' => v.push('\n'),
                    c => v.push(c),
                },
                (i, '"') => break i + 1,
                (_, c) => v.push(c),
            }
        };
        out.insert(k.trim().into(), v);
        rest = &r[end..];
    }
}

pub async fn scrape(c: Config, t: Scrape, s: Sender) {
    let mut tick = tokio::time::interval(Duration::from_secs(t.interval_secs.max(10)));
    loop {
        tick.tick().await;
        let r = async { s.http().get(&t.url).timeout(Duration::from_secs(10)).send().await?.error_for_status()?.text().await }.await;
        let up = r.is_ok();
        let ts = chrono::Utc::now().timestamp_millis();
        let mut samples = match &r {
            Ok(text) => parse_prom(text, &t.include, ts),
            Err(e) => {
                tracing::warn!(url = t.url, error = %e, "không thu thập được endpoint Prometheus");
                vec![]
            }
        };
        samples.push(Sample { name: "scrape.up".into(), value: up as u8 as f64, ts, unit: "", kind: "gauge", service: String::new(), labels: [("target".to_string(), t.url.clone())].into() });
        for x in &mut samples {
            x.service = t.service.clone();
            for (k, v) in &c.labels {
                x.labels.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        for chunk in samples.chunks(2000) {
            // Lần sau sẽ có số mới nên không giữ lại khi gửi lỗi.
            s.post("/ingest/v1/metrics", &json!({"host": c.hostname, "samples": chunk})).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prometheus_text() {
        let t = "# HELP x\n# TYPE http_requests_total counter\nhttp_requests_total{path=\"/a\\\"b,}\",code=\"200\"} 5 1700000000\n# TYPE lat histogram\nlat_bucket{le=\"0.5\"} 3\nlat_sum 1.5\ntemp 21.5\nbad NaN\n";
        let s = parse_prom(t, &[], 9);
        assert_eq!(s.len(), 4);
        assert_eq!((s[0].kind, s[0].value, s[0].labels["path"].as_str(), s[0].labels["code"].as_str()), ("counter", 5.0, "/a\"b,}", "200"));
        assert_eq!((s[1].kind, s[2].kind, s[3].kind), ("counter", "counter", "gauge"));
        assert_eq!(parse_prom(t, &["temp".into()], 9).len(), 1);
    }

    #[test]
    fn collects_core_metrics() {
        let c: Config = toml::from_str("server=\"x\"\n[metrics]\nprocesses=[\"khong-co\"]").unwrap();
        let s = Collector::new(&c).collect();
        for n in ["system.cpu.usage", "system.memory.usage", "system.load.1m", "process.count"] {
            assert!(s.iter().any(|x| x.name == n && x.value.is_finite()), "{n}");
        }
    }
}
