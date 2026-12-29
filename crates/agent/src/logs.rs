//! Theo dõi tệp log: nhớ vị trí đọc, xử lý xoay vòng và log nhiều dòng.

use crate::{
    config::{Config, LogSource},
    send::Sender,
};
use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const CHUNK: u64 = 1 << 20;
const MAX_LINE: usize = 256 * 1024;
/// Chờ thêm chừng này trước khi chốt log nhiều dòng cuối cùng.
const MULTILINE_WAIT: Duration = Duration::from_secs(3);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
struct Pos {
    inode: u64,
    offset: u64,
}

struct Tail {
    file: File,
    pos: Pos,
    idle_since: Instant,
}

pub struct Tailer {
    src: LogSource,
    start: Option<Regex>,
    files: HashMap<PathBuf, Tail>,
}

/// Tách các log hoàn chỉnh, trả về phần đã dùng (byte).
fn split(buf: &[u8], start: Option<&Regex>, flush: bool) -> (Vec<String>, usize) {
    let mut out: Vec<String> = vec![];
    let mut used = 0;
    let mut open: Option<(String, usize)> = None; // log nhiều dòng đang gom và vị trí bắt đầu
    let mut at = 0;
    while let Some(i) = buf[at..].iter().position(|b| *b == b'\n') {
        let line = String::from_utf8_lossy(&buf[at..at + i]).trim_end_matches('\r').to_string();
        let next = at + i + 1;
        match start {
            None => {
                out.push(line);
                used = next;
            }
            Some(re) => {
                let continues = !re.is_match(&line) && open.as_ref().is_some_and(|o| o.0.len() < MAX_LINE);
                if continues {
                    let o = open.as_mut().expect("đã kiểm tra");
                    o.0.push('\n');
                    o.0.push_str(&line);
                } else if let Some((done, _)) = open.replace((line, at)) {
                    out.push(done);
                    used = at;
                }
            }
        }
        at = next;
    }
    if let Some((last, _)) = open.filter(|_| flush) {
        out.push(last);
        used = at;
    }
    // Một dòng dài bất thường không có ký tự xuống dòng: cắt để không kẹt mãi.
    if used == 0 && buf.len() as u64 >= CHUNK {
        out.push(String::from_utf8_lossy(&buf[..MAX_LINE.min(buf.len())]).into_owned());
        used = buf.len();
    }
    (out, used)
}

impl Tailer {
    fn new(src: LogSource) -> Result<Self> {
        let start = src.multiline_start.as_deref().map(Regex::new).transpose().context("multiline_start không hợp lệ")?;
        Ok(Self { src, start, files: HashMap::new() })
    }

    fn open(path: &Path, offset: u64) -> Result<Tail> {
        let file = File::open(path)?;
        let m = file.metadata()?;
        Ok(Tail { pos: Pos { inode: m.ino(), offset: offset.min(m.len()) }, file, idle_since: Instant::now() })
    }

    /// Đọc một lượt mới từ mọi tệp. `first` là lần quét đầu sau khi agent khởi động.
    fn poll(&mut self, saved: &HashMap<PathBuf, Pos>, first: bool) -> Vec<(PathBuf, String)> {
        let mut out = vec![];
        for path in glob::glob(&self.src.path).into_iter().flatten().flatten() {
            let Ok(m) = std::fs::metadata(&path) else { continue };
            if !m.is_file() {
                continue;
            }
            if !self.files.contains_key(&path) {
                let offset = match saved.get(&path) {
                    Some(p) if p.inode == m.ino() && p.offset <= m.len() => p.offset,
                    Some(_) => 0, // đã xoay vòng khi agent tắt
                    // Tệp có sẵn từ trước: chỉ đọc phần mới, trừ khi được yêu cầu.
                    None if first && !self.src.from_beginning => m.len(),
                    None => 0,
                };
                match Self::open(&path, offset) {
                    Ok(t) => {
                        self.files.insert(path.clone(), t);
                    }
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "không mở được tệp log");
                        continue;
                    }
                }
            }
            let t = self.files.get_mut(&path).expect("vừa thêm");
            let rotated = t.pos.inode != m.ino();
            // Khi đã xoay vòng, đọc nốt phần còn lại của tệp cũ qua handle đang giữ.
            let mut again = Self::read(t, self.start.as_ref(), rotated, &path, &mut out);
            while rotated && again {
                again = Self::read(t, self.start.as_ref(), true, &path, &mut out);
            }
            if rotated {
                if let Ok(mut n) = Self::open(&path, 0) {
                    Self::read(&mut n, self.start.as_ref(), false, &path, &mut out);
                    self.files.insert(path, n);
                }
            }
        }
        // Bỏ handle của các tệp đã bị xóa.
        self.files.retain(|p, _| p.exists());
        out
    }

    /// Trả `true` nếu đã đọc được dữ liệu.
    fn read(t: &mut Tail, start: Option<&Regex>, flush: bool, path: &Path, out: &mut Vec<(PathBuf, String)>) -> bool {
        let Ok(len) = t.file.metadata().map(|m| m.len()) else { return false };
        if len < t.pos.offset {
            t.pos.offset = 0; // bị cắt ngắn (copytruncate)
        }
        if len == t.pos.offset {
            t.idle_since = Instant::now();
            return false;
        }
        let mut buf = vec![];
        if t.file.seek(SeekFrom::Start(t.pos.offset)).is_err() || (&mut t.file).take(CHUNK).read_to_end(&mut buf).is_err() {
            return false;
        }
        let (lines, used) = split(&buf, start, flush || t.idle_since.elapsed() > MULTILINE_WAIT);
        if used == 0 {
            return false;
        }
        t.pos.offset += used as u64;
        t.idle_since = Instant::now();
        out.extend(lines.into_iter().filter(|l| !l.trim().is_empty()).map(|l| (path.to_path_buf(), l)));
        true
    }
}

fn load_state(p: &Path) -> HashMap<PathBuf, Pos> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_state(p: &Path, s: &HashMap<PathBuf, Pos>) -> Result<()> {
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(s)?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

pub async fn run(c: Config, s: Sender) -> Result<()> {
    std::fs::create_dir_all(&c.state_dir).with_context(|| format!("không tạo được {}", c.state_dir.display()))?;
    let file = c.state_dir.join("log-positions.json");
    let mut tails = c.logs.iter().cloned().map(Tailer::new).collect::<Result<Vec<_>>>()?;
    let mut state = load_state(&file);
    let mut first = true;
    loop {
        let mut batch: Vec<Value> = vec![];
        let ts = chrono::Utc::now().timestamp_millis();
        for t in &mut tails {
            for (path, line) in t.poll(&state, first) {
                let source = if t.src.source.is_empty() { path.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { t.src.source.clone() };
                batch.push(entry(&line, ts, &c.hostname, &source, &t.src.service, &path.to_string_lossy()));
            }
        }
        first = false;
        let busy = !batch.is_empty();
        for chunk in batch.chunks(2000) {
            // Tệp log chính là bộ đệm: chưa gửi được thì chưa đọc tiếp và chưa lưu vị trí.
            s.post_until_done("/ingest/v1/logs", &chunk).await;
        }
        let new: HashMap<PathBuf, Pos> = tails.iter().flat_map(|t| t.files.iter().map(|(p, t)| (p.clone(), t.pos))).collect();
        if new != state {
            if let Err(e) = save_state(&file, &new) {
                tracing::error!(error = %e, "không lưu được vị trí đọc log");
            }
            state = new;
        }
        tokio::time::sleep(Duration::from_millis(if busy { 100 } else { 1000 })).await;
    }
}

/// Dòng JSON được gửi dạng object để server tách trường; dòng thường được đoán mức độ.
fn entry(line: &str, ts: i64, host: &str, source: &str, service: &str, path: &str) -> Value {
    let mut o = match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(o)) => o,
        _ => {
            let mut o = serde_json::Map::new();
            o.insert("message".into(), json!(line));
            o.insert("level".into(), json!(guess_level(line)));
            o
        }
    };
    if !["ts", "timestamp", "@timestamp", "time", "date"].iter().any(|k| o.contains_key(*k)) {
        o.insert("ts".into(), json!(ts));
    }
    for (k, v) in [("host", host), ("source", source), ("service", service), ("log.file.path", path)] {
        if !v.is_empty() {
            o.entry(k).or_insert_with(|| json!(v));
        }
    }
    Value::Object(o)
}

pub fn guess_level(line: &str) -> &'static str {
    let head: String = line.chars().take(200).collect::<String>().to_ascii_uppercase();
    let word = |w: &str| head.split(|c: char| !c.is_ascii_alphabetic()).any(|t| t == w);
    if word("FATAL") || word("CRITICAL") || word("CRIT") || word("PANIC") || word("EMERG") {
        "fatal"
    } else if word("ERROR") || word("ERR") || word("SEVERE") {
        "error"
    } else if word("WARN") || word("WARNING") {
        "warn"
    } else if word("DEBUG") {
        "debug"
    } else {
        "info"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn src(path: &Path, multi: Option<&str>) -> LogSource {
        LogSource { path: path.to_string_lossy().into(), source: String::new(), service: String::new(), multiline_start: multi.map(Into::into), from_beginning: false }
    }
    fn lines(v: Vec<(PathBuf, String)>) -> Vec<String> {
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn follows_rotation_and_truncation() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.log");
        std::fs::write(&p, "cu\n").unwrap();
        let mut t = Tailer::new(src(&p, None)).unwrap();
        let none = HashMap::new();
        assert!(t.poll(&none, true).is_empty(), "bỏ qua nội dung có sẵn");
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all("một\nhai\ndở".as_bytes()).unwrap();
        assert_eq!(lines(t.poll(&none, false)), ["một", "hai"]);
        f.write_all(" dang\nbon\n".as_bytes()).unwrap();
        std::fs::rename(&p, d.path().join("a.log.1")).unwrap();
        std::fs::write(&p, "moi\n").unwrap();
        assert_eq!(lines(t.poll(&none, false)), ["dở dang", "bon", "moi"]);
        std::fs::write(&p, "x\n").unwrap();
        assert_eq!(lines(t.poll(&none, false)), ["x"]);
    }

    #[test]
    fn resumes_from_saved_position() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.log");
        std::fs::write(&p, "1\n2\n").unwrap();
        let ino = std::fs::metadata(&p).unwrap().ino();
        let saved = HashMap::from([(p.clone(), Pos { inode: ino, offset: 2 })]);
        assert_eq!(lines(Tailer::new(src(&p, None)).unwrap().poll(&saved, true)), ["2"]);
    }

    #[test]
    fn multiline() {
        let re = Regex::new(r"^\d{4}-").unwrap();
        let b = b"2025-01 loi\n  at a\n  at b\n2025-02 tiep\n  at c\n";
        let (l, used) = split(b, Some(&re), false);
        assert_eq!((l, used), (vec!["2025-01 loi\n  at a\n  at b".to_string()], 26));
        let (l, used) = split(b, Some(&re), true);
        assert_eq!((l.len(), used), (2, b.len()));
    }

    #[test]
    fn levels() {
        assert_eq!(guess_level("2025 [ERROR] x"), "error");
        assert_eq!(guess_level("no errors found"), "info");
        assert_eq!(guess_level("WARN: y"), "warn");
    }
}
