//! Gửi thông báo qua Email, SMS, Slack và Webhook.

use crate::{
    crypto, exec, netguard, quota,
    settings::{self, Sms, Smtp},
    state::St,
};
use anyhow::{bail, Context, Result};
use lettre::{
    message::{header::ContentType, Mailbox},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Channel {
    Email { to: Vec<String> },
    Sms { to: Vec<String> },
    Slack { url: String },
    Webhook {
        url: String,
        #[serde(default)]
        secret: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
    /// URL của workflow "Post to a channel when a webhook request is received".
    Teams { url: String },
    Discord { url: String },
    GoogleChat { url: String },
    Telegram { bot_token: String, chat_id: String },
    /// `region`: rỗng hoặc `eu`.
    Pagerduty { routing_key: String, #[serde(default)] region: String },
}

impl Channel {
    pub fn kind(&self) -> &'static str {
        match self {
            Channel::Email { .. } => "email",
            Channel::Sms { .. } => "sms",
            Channel::Slack { .. } => "slack",
            Channel::Webhook { .. } => "webhook",
            Channel::Teams { .. } => "teams",
            Channel::Discord { .. } => "discord",
            Channel::GoogleChat { .. } => "google_chat",
            Channel::Telegram { .. } => "telegram",
            Channel::Pagerduty { .. } => "pagerduty",
        }
    }

    pub fn is_chat(&self) -> bool {
        !matches!(self, Channel::Email { .. } | Channel::Sms { .. } | Channel::Webhook { .. })
    }

    /// Mô tả hiển thị, không lộ bí mật nằm trong URL.
    pub fn summary(&self) -> String {
        match self {
            Channel::Email { to } | Channel::Sms { to } => to.join(", "),
            Channel::Telegram { chat_id, .. } => format!("chat {chat_id}"),
            Channel::Pagerduty { region, .. } => if region == "eu" { "PagerDuty EU" } else { "PagerDuty" }.into(),
            Channel::Slack { url } | Channel::Webhook { url, .. } | Channel::Teams { url } | Channel::Discord { url } | Channel::GoogleChat { url } => {
                url.parse::<reqwest::Url>().ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default()
            }
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Channel::Email { to } => {
                if to.is_empty() || to.len() > 50 {
                    return Err("Cần từ 1 đến 50 địa chỉ email".into());
                }
                match to.iter().find(|a| a.parse::<Mailbox>().is_err()) {
                    Some(a) => Err(format!("Email không hợp lệ: {a}")),
                    None => Ok(()),
                }
            }
            Channel::Sms { to } => {
                if to.is_empty() || to.len() > 20 {
                    return Err("Cần từ 1 đến 20 số điện thoại".into());
                }
                let ok = |p: &String| {
                    let d = p.strip_prefix('+').unwrap_or(p);
                    (9..=15).contains(&d.len()) && d.chars().all(|c| c.is_ascii_digit())
                };
                match to.iter().find(|p| !ok(p)) {
                    Some(p) => Err(format!("Số điện thoại không hợp lệ: {p}")),
                    None => Ok(()),
                }
            }
            Channel::Telegram { bot_token, chat_id } => {
                // Token nằm trong đường dẫn nên chỉ nhận đúng dạng số:chuỗi.
                let ok = bot_token.split_once(':').is_some_and(|(a, b)| {
                    !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.len() >= 20 && b.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                });
                let id = chat_id.strip_prefix('-').unwrap_or(chat_id);
                let chat = chat_id.strip_prefix('@').is_some_and(|n| n.len() >= 5) || (!id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()));
                if !ok {
                    Err("Bot token Telegram không hợp lệ".into())
                } else if !chat {
                    Err("Chat ID là số, hoặc @tên_kênh công khai".into())
                } else {
                    Ok(())
                }
            }
            Channel::Pagerduty { routing_key, region } => {
                if routing_key.len() != 32 || !routing_key.bytes().all(|c| c.is_ascii_alphanumeric()) || !matches!(region.as_str(), "" | "us" | "eu") {
                    Err("Integration key PagerDuty gồm 32 ký tự".into())
                } else {
                    Ok(())
                }
            }
            Channel::Slack { url } | Channel::Webhook { url, .. } | Channel::Teams { url } | Channel::Discord { url } | Channel::GoogleChat { url } => match url.parse::<reqwest::Url>() {
                Ok(u) if matches!(u.scheme(), "http" | "https") => Ok(()),
                _ => Err("URL không hợp lệ".into()),
            },
        }
    }
}

pub async fn send_mail(st: &St, to: &[String], subject: &str, text: &str) -> Result<()> {
    let s: Smtp = settings::load(st, "smtp").await.map_err(|e| anyhow::anyhow!(e.message()))?;
    if s.host.is_empty() {
        bail!("quản trị viên chưa cấu hình máy chủ SMTP");
    }
    let mut b = match s.security.as_str() {
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&s.host)?,
        "starttls" => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&s.host)?,
        _ => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&s.host),
    }
    .timeout(Some(Duration::from_secs(20)));
    if s.port > 0 {
        b = b.port(s.port);
    }
    if !s.username.is_empty() {
        b = b.credentials(Credentials::new(s.username, s.password));
    }
    let mut m = Message::builder().from(s.from.parse().context("địa chỉ gửi không hợp lệ")?).subject(subject);
    for t in to {
        m = m.bcc(t.parse()?);
    }
    // Người nhận nằm ở BCC để không lộ địa chỉ của nhau.
    if to.len() == 1 {
        m = m.to(to[0].parse()?);
    } else {
        m = m.to(s.from.parse()?);
    }
    b.build().send(m.header(ContentType::TEXT_PLAIN).body(text.to_string())?).await?;
    Ok(())
}

fn fill(tpl: &str, phone: &str, msg: &str, enc: impl Fn(&str) -> String) -> String {
    tpl.replace("{{phone}}", &enc(phone)).replace("{{message}}", &enc(msg))
}

fn json_escape(s: &str) -> String {
    let q = serde_json::to_string(s).unwrap_or_default();
    q[1..q.len() - 1].to_string()
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

async fn send_sms(st: &St, to: &[String], msg: &str) -> Result<()> {
    let s: Sms = settings::load(st, "sms").await.map_err(|e| anyhow::anyhow!(e.message()))?;
    if s.url.is_empty() {
        bail!("quản trị viên chưa cấu hình cổng SMS");
    }
    let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build()?;
    for phone in to {
        let url = fill(&s.url, phone, msg, url_encode);
        let is_json = s.body.trim_start().starts_with('{');
        let body = if is_json { fill(&s.body, phone, msg, json_escape) } else { fill(&s.body, phone, msg, url_encode) };
        let mut r = http.request(if s.method == "GET" { reqwest::Method::GET } else { reqwest::Method::POST }, url);
        if s.method != "GET" {
            r = r.header("content-type", if is_json { "application/json" } else { "application/x-www-form-urlencoded" }).body(body);
        }
        for (k, v) in &s.headers {
            r = r.header(k, v);
        }
        let resp = r.send().await.map_err(|e| e.without_url())?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() || (!s.success_contains.is_empty() && !text.contains(&s.success_contains)) {
            bail!("cổng SMS trả {status}: {}", vmonitor_common::text::truncate(&text, 200));
        }
    }
    Ok(())
}

fn label(ev: &str) -> &'static str {
    match ev {
        "resolved" => "ĐÃ PHỤC HỒI",
        "renotify" => "NHẮC LẠI",
        "escalate" => "CHƯA AI NHẬN",
        "test" => "KIỂM TRA",
        _ => "CẢNH BÁO",
    }
}

fn severity(s: &str) -> &'static str {
    match s {
        "critical" => "Nghiêm trọng",
        "warning" => "Cảnh báo",
        _ => "Thông tin",
    }
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.into() } else { s.chars().take(n - 1).chain(['…']).collect() }
}

/// Dựng URL và nội dung cho các dịch vụ chat và trực sự cố.
fn chat_request(ch: &Channel, ev: &str, p: &Value) -> Option<(String, Value)> {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    let head = format!("[{}] {}", label(ev), s("title"));
    let text = [s("detail"), s("message")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
    let foot = format!("{} · {} · {}", s("brand"), s("project"), severity(&s("severity")));
    let good = ev == "resolved";
    Some(match ch {
        Channel::Teams { url } => {
            let color = if good { "Good" } else if s("severity") == "critical" { "Attention" } else { "Warning" };
            let line = |t: &str, extra: Value| {
                let mut b = json!({"type": "TextBlock", "wrap": true, "text": cut(t, 3000)});
                b.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
                b
            };
            let mut body = vec![line(&head, json!({"weight": "Bolder", "size": "Medium", "color": color}))];
            if !text.is_empty() {
                body.push(line(&text, json!({})));
            }
            body.push(line(&foot, json!({"isSubtle": true, "size": "Small"})));
            let card = json!({"type": "AdaptiveCard", "$schema": "http://adaptivecards.io/schemas/adaptive-card.json", "version": "1.4", "body": body,
                "actions": [{"type": "Action.OpenUrl", "title": "Xem chi tiết", "url": s("url")}]});
            (url.clone(), json!({"type": "message", "attachments": [{"contentType": "application/vnd.microsoft.card.adaptive", "contentUrl": null, "content": card}]}))
        }
        Channel::Discord { url } => {
            let color = if good { 0x0aac23 } else if s("severity") == "critical" { 0xdc3c3d } else { 0xfbb315 };
            // Tắt mention để nội dung log không gọi được @everyone.
            (url.clone(), json!({"allowed_mentions": {"parse": []}, "embeds": [{"title": cut(&head, 256), "url": s("url"), "description": cut(&text, 3000), "color": color, "footer": {"text": cut(&foot, 1000)}}]}))
        }
        Channel::GoogleChat { url } => (
            url.clone(),
            json!({"cardsV2": [{"cardId": "vmonitor", "card": {"header": {"title": cut(&head, 200), "subtitle": cut(&foot, 200)}, "sections": [{"widgets": [
                {"textParagraph": {"text": cut(&html(if text.is_empty() { " " } else { &text }), 3000)}},
                {"buttonList": {"buttons": [{"text": "Xem chi tiết", "onClick": {"openLink": {"url": s("url")}}}]}}
            ]}]}}]}),
        ),
        Channel::Telegram { bot_token, chat_id } => (
            format!("https://api.telegram.org/bot{bot_token}/sendMessage"),
            json!({"chat_id": chat_id, "text": cut(&format!("{head}\n{text}\n\n{foot}\n{}", s("url")), 4000), "disable_web_page_preview": true}),
        ),
        Channel::Pagerduty { routing_key, region } => (
            format!("https://events.{}pagerduty.com/v2/enqueue", if region == "eu" { "eu." } else { "" }),
            json!({
                "routing_key": routing_key, "event_action": if good { "resolve" } else { "trigger" },
                "dedup_key": if s("incident_id").is_empty() { "vmonitor-test".into() } else { s("incident_id") },
                "client": s("brand"), "client_url": s("url"),
                "payload": {"summary": cut(&head, 1000), "source": s("project"), "severity": if ["critical", "warning"].contains(&s("severity").as_str()) { s("severity") } else { "info".into() },
                    "timestamp": s("at"), "custom_details": {"detail": s("detail"), "message": s("message"), "group": s("group"), "value": p["value"]}},
            }),
        ),
        _ => return None,
    })
}

fn html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub async fn deliver(st: &St, ch: &Channel, ev: &str, p: &Value) -> Result<()> {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    let head = format!("[{}] {}", label(ev), s("title"));
    match ch {
        Channel::Email { to } => {
            let mut lines = vec![
                head.clone(),
                String::new(),
                format!("Mức độ: {}", severity(&s("severity"))),
                format!("Dự án: {}", s("project")),
                format!("Thời gian: {}", s("at")),
            ];
            for k in ["detail", "message"] {
                if !s(k).is_empty() {
                    lines.push(String::new());
                    lines.push(s(k));
                }
            }
            lines.extend([String::new(), format!("Xem chi tiết: {}", s("url")), String::new(), format!("-- {}", s("brand"))]);
            send_mail(st, to, &head.replace(['\r', '\n'], " "), &lines.join("\n")).await
        }
        Channel::Sms { to } => {
            let m = format!("{head} - {}", s("project"));
            send_sms(st, to, &m.chars().take(300).collect::<String>()).await
        }
        Channel::Slack { url } => {
            let color = match (ev, p["severity"].as_str()) {
                ("resolved", _) => "#0aac23",
                (_, Some("critical")) => "#dc3c3d",
                (_, Some("warning")) => "#fbb315",
                _ => "#257de0",
            };
            // Slack dùng &, <, > làm cú pháp điều khiển nên phải thoát.
            let esc = |t: String| html(&t);
            let body = json!({"attachments": [{
                "color": color, "fallback": esc(head.clone()), "title": esc(head), "title_link": s("url"),
                "text": esc([s("detail"), s("message")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n")),
                "footer": esc(format!("{} · {}", s("brand"), s("project"))),
            }]});
            post(st, url, &BTreeMap::new(), "", &body).await
        }
        Channel::Webhook { url, secret, headers } => {
            let mut body = p.clone();
            body["event"] = json!(ev);
            post(st, url, headers, secret, &body).await
        }
        ch => {
            let (url, body) = chat_request(ch, ev, p).context("kênh không hỗ trợ")?;
            post(st, &url, &BTreeMap::new(), "", &body).await
        }
    }
}

async fn post(st: &St, url: &str, headers: &BTreeMap<String, String>, secret: &str, body: &Value) -> Result<()> {
    let (http, u) = netguard::client_for(url, st.cfg.allow_private_egress).await?;
    let raw = serde_json::to_vec(body)?;
    let ts = chrono::Utc::now().timestamp().to_string();
    let mut r = http.post(u).header("content-type", "application/json").header("x-vm-timestamp", &ts);
    if !secret.is_empty() {
        let mut signed = format!("{ts}.").into_bytes();
        signed.extend(&raw);
        r = r.header("x-vm-signature", format!("sha256={}", hex::encode(crypto::hmac_sha256(secret.as_bytes(), &signed))));
    }
    for (k, v) in headers {
        r = r.header(k, v);
    }
    // Không ghi URL vào lỗi vì URL Slack/Webhook thường chứa bí mật.
    let status = r.body(raw).send().await.map_err(|e| e.without_url())?.status();
    if !status.is_success() {
        bail!("đích trả về {status}");
    }
    Ok(())
}

const MAX_ATTEMPTS: i32 = 6;

/// Lấy và gửi các thông báo đến hạn. Mỗi thông báo được "thuê" trước khi gửi nên nhiều tiến trình chạy song song an toàn.
pub async fn run_queue(st: &St) -> Result<usize> {
    let due: Vec<(Uuid, Uuid, Option<Uuid>, Option<Value>, String, Value, i32)> = sqlx::query_as(
        "update notifications set attempts = attempts + 1, next_at = now() + make_interval(secs => 30 * power(2, attempts))
         where id in (select id from notifications where status = 'queued' and next_at <= now() order by next_at limit 50 for update skip locked)
         returning id, project_id, channel_id, target, event, payload, attempts",
    )
    .fetch_all(&st.pg)
    .await?;
    let n = due.len();
    futures_util::future::join_all(due.into_iter().map(|(id, project, channel, target, ev, payload, attempts)| async move {
        let r = send_one(st, project, channel, target, &ev, &payload).await;
        let res = match &r {
            Ok(()) => exec!(&st.pg, "update notifications set status = 'sent', sent_at = now(), error = '' where id = $1", id),
            Err(e) => {
                let msg = format!("{e:#}");
                tracing::warn!(notification = %id, attempts, error = msg, "gửi thông báo thất bại");
                exec!(
                    &st.pg,
                    "update notifications set status = case when attempts >= $3 then 'failed' else 'queued' end, error = $2 where id = $1",
                    id, vmonitor_common::text::truncate(&msg, 500), MAX_ATTEMPTS
                )
            }
        };
        if let Err(e) = res {
            tracing::error!(error = %e, "không cập nhật được trạng thái thông báo");
        }
    }))
    .await;
    Ok(n)
}

async fn send_one(st: &St, project: Uuid, channel: Option<Uuid>, target: Option<Value>, ev: &str, payload: &Value) -> Result<()> {
    if let Some(t) = target {
        let ch: Channel = serde_json::from_value(t)?;
        let org: Uuid = sqlx::query_scalar("select org_id from projects where id = $1").bind(project).fetch_one(&st.pg).await?;
        allowed(st, org, &ch).await?;
        return deliver(st, &ch, ev, payload).await;
    }
    let (enc, enabled, org): (Vec<u8>, bool, Uuid) =
        sqlx::query_as("select c.config_enc, c.enabled, p.org_id from channels c join projects p on p.id = c.project_id where c.id = $1")
            .bind(channel)
            .fetch_one(&st.pg)
            .await?;
    if !enabled && ev != "test" {
        bail!("kênh đang tắt");
    }
    let ch: Channel = st.sealer.open_json(&enc)?;
    allowed(st, org, &ch).await?;
    deliver(st, &ch, ev, payload).await
}

async fn allowed(st: &St, org: Uuid, ch: &Channel) -> Result<()> {
    let flag = match ch {
        Channel::Sms { .. } => "sms",
        c if c.is_chat() => "slack",
        _ => return Ok(()),
    };
    let q = quota::effective(st, org).await.map_err(|e| anyhow::anyhow!(e.message()))?;
    if !q.has(flag) {
        bail!("gói dịch vụ không bao gồm kênh {}", ch.kind());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_encoding() {
        assert_eq!(fill(r#"{"to":"{{phone}}","m":"{{message}}"}"#, "09", "a \"b\"\n", json_escape), r#"{"to":"09","m":"a \"b\"\n"}"#);
        assert_eq!(fill("p={{phone}}&m={{message}}", "+84", "a&b", url_encode), "p=%2B84&m=a%26b");
    }

    #[test]
    fn chat_payloads() {
        let p = json!({"incident_id": "i1", "title": "CPU <cao>", "severity": "critical", "detail": "a & b", "message": "", "project": "P", "brand": "B", "url": "https://x/#/1", "at": "t", "value": 1.5});
        let pd = Channel::Pagerduty { routing_key: "a".repeat(32), region: "eu".into() };
        let (u, b) = chat_request(&pd, "firing", &p).unwrap();
        assert_eq!((u.as_str(), b["event_action"].as_str(), b["dedup_key"].as_str()), ("https://events.eu.pagerduty.com/v2/enqueue", Some("trigger"), Some("i1")));
        assert_eq!(chat_request(&pd, "resolved", &p).unwrap().1["event_action"], "resolve");
        let tg = Channel::Telegram { bot_token: format!("123:{}", "a".repeat(35)), chat_id: "-1001".into() };
        assert!(tg.validate().is_ok() && !tg.summary().contains("aaa"));
        let (u, b) = chat_request(&tg, "firing", &p).unwrap();
        assert!(u.ends_with("/sendMessage") && b["text"].as_str().unwrap().contains("CPU <cao>"));
        assert!(Channel::Telegram { bot_token: "1:a/../x".into(), chat_id: "1".into() }.validate().is_err());
        let (_, b) = chat_request(&Channel::Discord { url: "https://d/x".into() }, "firing", &p).unwrap();
        assert_eq!(b["allowed_mentions"]["parse"], json!([]));
        let (_, b) = chat_request(&Channel::GoogleChat { url: "https://g/x".into() }, "firing", &p).unwrap();
        assert!(b.to_string().contains("a &amp; b"));
        assert_eq!(serde_json::from_value::<Channel>(json!({"kind": "google_chat", "url": "https://g"})).unwrap().kind(), "google_chat");
    }

    #[test]
    fn validation_and_summary() {
        let w = Channel::Slack { url: "https://hooks.slack.com/services/T/B/secret".into() };
        assert_eq!(w.summary(), "hooks.slack.com");
        assert!(w.validate().is_ok());
        assert!(Channel::Email { to: vec!["x".into()] }.validate().is_err());
        assert!(Channel::Sms { to: vec!["+84912345678".into()] }.validate().is_ok());
        assert!(Channel::Sms { to: vec!["09-12".into()] }.validate().is_err());
    }
}
