//! Nhận syslog (RFC 3164 và 5424) từ thiết bị mạng, tường lửa rồi chuyển tiếp.

use crate::{config::Syslog, send::Sender};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::{TcpListener, UdpSocket},
    sync::mpsc,
};

const SEVERITY: [&str; 8] = ["fatal", "fatal", "fatal", "error", "warn", "info", "info", "debug"];

pub fn parse(raw: &str, peer: &str, now: i64) -> Value {
    let raw = raw.trim_end_matches(['\n', '\r', '\0']);
    let mut o = json!({"ts": now, "host": peer, "source": "syslog", "level": "info", "message": raw, "net.peer.ip": peer});
    let Some((pri, rest)) = raw.strip_prefix('<').and_then(|r| r.split_once('>')).and_then(|(p, r)| Some((p.parse::<u16>().ok()?, r))) else {
        return o;
    };
    o["level"] = json!(SEVERITY[(pri & 7) as usize]);
    o["syslog.facility"] = json!(pri >> 3);
    if let Some(r) = rest.strip_prefix("1 ") {
        // RFC 5424: TIMESTAMP HOST APP PROCID MSGID [SD] MSG
        let p: Vec<&str> = r.splitn(6, ' ').collect();
        if p.len() == 6 {
            if let Ok(t) = chrono::DateTime::parse_from_rfc3339(p[0]) {
                o["ts"] = json!(t.timestamp_millis());
            }
            if p[1] != "-" {
                o["host"] = json!(p[1]);
            }
            if p[2] != "-" {
                o["service"] = json!(p[2]);
            }
            let (sd, msg) = split_sd(p[5]);
            if sd != "-" {
                o["syslog.sd"] = json!(sd);
            }
            o["message"] = json!(msg.trim_start_matches('\u{feff}'));
        }
        return o;
    }
    // RFC 3164: "Mmm dd hh:mm:ss host tag[pid]: msg". Giờ không có múi giờ nên dùng giờ nhận.
    let is_date = rest.len() > 16 && rest.is_char_boundary(16) && rest.as_bytes()[3] == b' ' && rest.as_bytes()[9] == b':' && rest.as_bytes()[12] == b':';
    let body = if is_date { &rest[16..] } else { rest };
    let body = match body.split_once(' ') {
        Some((h, r)) if is_date => {
            o["host"] = json!(h);
            r
        }
        _ => body,
    };
    match body.split_once(": ") {
        Some((tag, msg)) if !tag.contains(' ') && tag.len() <= 64 => {
            o["service"] = json!(tag.split('[').next().unwrap_or(tag));
            o["message"] = json!(msg);
        }
        _ => o["message"] = json!(body),
    }
    o
}

fn split_sd(s: &str) -> (&str, &str) {
    if !s.starts_with('[') {
        return s.split_once(' ').unwrap_or((s, ""));
    }
    let (mut quoted, mut esc) = (false, false);
    let b = s.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            _ if esc => esc = false,
            b'\\' => esc = true,
            b'"' => quoted = !quoted,
            b']' if !quoted && b.get(i + 1) != Some(&b'[') => return (&s[..=i], s[i + 1..].trim_start()),
            _ => {}
        }
    }
    (s, "")
}

pub async fn run(c: Syslog, s: Sender) -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<(String, SocketAddr)>(50_000);
    if let Some(a) = &c.udp {
        let sock = UdpSocket::bind(a).await.with_context(|| format!("không mở được syslog UDP {a}"))?;
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut buf = vec![0; 65536];
            let mut dropped = 0u64;
            loop {
                let Ok((n, peer)) = sock.recv_from(&mut buf).await else { continue };
                if tx.try_send((String::from_utf8_lossy(&buf[..n]).into_owned(), peer)).is_err() {
                    dropped += 1;
                    if dropped.is_power_of_two() {
                        tracing::warn!(dropped, "hàng đợi syslog đầy, đang bỏ gói UDP");
                    }
                }
            }
        });
    }
    if let Some(a) = &c.tcp {
        let l = TcpListener::bind(a).await.with_context(|| format!("không mở được syslog TCP {a}"))?;
        let tx = tx.clone();
        tokio::spawn(async move {
            loop {
                let Ok((sock, peer)) = l.accept().await else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let tx = tx.clone();
                tokio::spawn(async move {
                    use tokio::io::AsyncReadExt;
                    let mut r = BufReader::new(sock);
                    loop {
                        let mut line = vec![];
                        // Giới hạn mỗi dòng 256 KB.
                        match (&mut r).take(256 * 1024).read_until(b'\n', &mut line).await {
                            Ok(0) | Err(_) => return,
                            Ok(_) => {}
                        }
                        let text = String::from_utf8_lossy(&line);
                        // Bỏ độ dài đứng đầu của kiểu đóng khung "octet counting".
                        let t = match text.split_once(' ') {
                            Some((n, r)) if r.starts_with('<') && n.bytes().all(|b| b.is_ascii_digit()) => r,
                            _ => &text,
                        };
                        if !t.trim().is_empty() && tx.send((t.to_string(), peer)).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
    }
    drop(tx);
    let mut buf = vec![];
    while rx.recv_many(&mut buf, 2000).await > 0 {
        let now = chrono::Utc::now().timestamp_millis();
        let list: Vec<Value> = buf.drain(..).map(|(m, p)| parse(&m, &p.ip().to_string(), now)).collect();
        s.post_until_done("/ingest/v1/logs", &list).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3164_and_5424() {
        let v = parse("<34>Oct 11 22:14:15 fw01 sshd[42]: Failed password", "10.0.0.1", 7);
        assert_eq!((v["level"].as_str(), v["host"].as_str(), v["service"].as_str(), v["message"].as_str()), (Some("fatal"), Some("fw01"), Some("sshd"), Some("Failed password")));
        let v = parse(r#"<165>1 2025-01-01T00:00:00Z sw1 app - ID47 [x a="b\]c"][y z="1"] xin chào"#, "10.0.0.1", 7);
        assert_eq!((v["ts"].as_i64(), v["host"].as_str(), v["message"].as_str(), v["level"].as_str()), (Some(1735689600000), Some("sw1"), Some("xin chào"), Some("info")));
        assert_eq!(parse("rác không có pri", "1.1.1.1", 7)["message"], "rác không có pri");
        parse("<13>đđđđđđđđđđđđđđ", "1.1.1.1", 7);
        parse("<13>1 ", "1.1.1.1", 7);
    }
}
