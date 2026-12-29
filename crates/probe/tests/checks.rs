use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use vmonitor_common::check::{Assignment, CheckResult};
use vmonitor_probe::{run::run, Policy};

/// Máy chủ HTTP tối giản cho test.
async fn server() -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = vec![0; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split(' ').nth(1).unwrap_or("/").to_string();
                let auth = req.contains("authorization: Bearer tok-1") || req.contains("Authorization: Bearer tok-1");
                let (code, head, body) = match path.as_str() {
                    "/ok" => ("200 OK", "", "xin chao".to_string()),
                    "/login" => ("200 OK", "", json!({"data":{"token":"tok-1"}}).to_string()),
                    "/me" if auth => ("200 OK", "", json!({"name":"An"}).to_string()),
                    "/me" => ("401 Unauthorized", "", String::new()),
                    "/redir" => ("302 Found", "location: /ok\r\n", String::new()),
                    "/loop" => ("302 Found", "location: /loop\r\n", String::new()),
                    "/slow" => {
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        ("200 OK", "", String::new())
                    }
                    "/page" => ("200 OK", "", r#"<a href="/ok">a</a> <img src='/missing'> <a href="mailto:x@y">m</a>"#.into()),
                    "/missing" => ("404 Not Found", "", String::new()),
                    _ => ("500 Internal Server Error", "", String::new()),
                };
                let r = format!("HTTP/1.1 {code}\r\ncontent-length: {}\r\n{head}connection: close\r\n\r\n{body}", body.len());
                let _ = s.write_all(r.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

async fn go(spec: Value, private: bool) -> CheckResult {
    let a = Assignment {
        check_id: uuid::Uuid::nil(),
        interval_secs: 60,
        timeout_ms: 1500,
        retries: 1,
        retry_delay_ms: 10,
        run_seq: 0,
        spec: serde_json::from_value(spec).unwrap(),
    };
    run(&a, Policy { allow_private: private }).await
}

#[tokio::test]
async fn http_checks() {
    let b = server().await;
    let r = go(json!({"kind":"http","url":format!("{b}/redir"),"assertions":[
        {"target":"status","op":"eq","value":"200"},{"target":"body","op":"contains","value":"chao"},{"target":"latency_ms","op":"lt","value":"1000"}]}), true).await;
    assert!(r.ok, "{}", r.error);
    assert_eq!((r.status, r.attempts, r.resolved_ip.as_str()), (200, 1, "127.0.0.1"));

    let r = go(json!({"kind":"http","url":format!("{b}/boom")}), true).await;
    assert!(!r.ok && r.error.contains("500") && r.attempts == 2);
    let r = go(json!({"kind":"http","url":format!("{b}/missing"),"assertions":[{"target":"status","op":"eq","value":"404"}]}), true).await;
    assert!(r.ok);
    let r = go(json!({"kind":"http","url":format!("{b}/loop")}), true).await;
    assert!(r.error.contains("chuyển hướng"), "{}", r.error);
    let r = go(json!({"kind":"http","url":format!("{b}/slow")}), true).await;
    assert!(r.error.contains("quá thời gian"), "{}", r.error);
}

#[tokio::test]
async fn public_location_cannot_reach_private_network() {
    let b = server().await;
    for spec in [json!({"kind":"http","url":format!("{b}/ok")}), json!({"kind":"tcp","host":"localhost","port":80}), json!({"kind":"ping","host":"169.254.169.254"})] {
        let r = go(spec, false).await;
        assert!(!r.ok && r.error.contains("nội bộ"), "{}", r.error);
    }
}

#[tokio::test]
async fn scenario_extracts_and_reuses_variables() {
    let b = server().await;
    let steps = |path: &str| {
        json!({"kind":"scenario","steps":[
            {"name":"Đăng nhập","url":format!("{b}/login"),"method":"POST","body":"{}","extract":[{"name":"t","from":"json","path":path}]},
            {"name":"Hồ sơ","url":format!("{b}/me"),"headers":{"authorization":"Bearer {{t}}"},"assertions":[{"target":"json","path":"name","op":"eq","value":"An"}]}]})
    };
    let r = go(steps("/data/token"), true).await;
    assert!(r.ok && r.steps.len() == 2, "{}", r.error);
    let r = go(steps("/nope"), true).await;
    assert!(!r.ok && r.steps.len() == 1 && r.error.contains("Đăng nhập"));
}

#[tokio::test]
async fn links_and_tcp() {
    let b = server().await;
    let r = go(json!({"kind":"links","url":format!("{b}/page")}), true).await;
    assert!(!r.ok && r.error.contains("1/2 liên kết hỏng"), "{}", r.error);
    let port: u16 = b.rsplit(':').next().unwrap().parse().unwrap();
    assert!(go(json!({"kind":"tcp","host":"127.0.0.1","port":port}), true).await.ok);
    assert!(!go(json!({"kind":"tcp","host":"127.0.0.1","port":1}), true).await.ok);
}
