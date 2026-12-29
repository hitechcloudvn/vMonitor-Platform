//! Client HTTP/1.1 tự đo từng giai đoạn: DNS, TCP, TLS, chờ byte đầu, tải nội dung.

use crate::{ms, resolve, Policy};
use anyhow::{anyhow, bail, Context, Result};
use http_body_util::{BodyExt, Full};
use hyper::{body::Bytes, Request};
use hyper_util::rt::TokioIo;
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, LazyLock},
    time::Instant,
};
use tokio::net::TcpStream;
use tokio_rustls::{client::TlsStream, TlsConnector};
use url::Url;
use vmonitor_common::check::{HttpSpec, Timing};

const MAX_BODY: usize = 5 << 20;

#[derive(Debug, Default)]
pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub timing: Timing,
    pub ip: String,
    pub cert_days_left: Option<i64>,
    pub url: String,
}

/// Bỏ kiểm tra chứng chỉ: chỉ dùng khi người dùng tắt `verify_tls` cho hệ thống nội bộ tự ký.
#[derive(Debug)]
struct NoVerify;

impl ServerCertVerifier for NoVerify {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        #[allow(deprecated)]
        rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
    }
}

#[allow(deprecated)] // Dùng ring để build không cần cmake.
fn builder() -> rustls::ConfigBuilder<ClientConfig, rustls::WantsVerifier> {
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions().expect("TLS 1.2/1.3")
}

static STRICT: LazyLock<Arc<ClientConfig>> = LazyLock::new(|| {
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    // Thêm CA của hệ điều hành để private location tin được CA nội bộ.
    for c in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(c);
    }
    let mut c = builder().with_root_certificates(roots).with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(c)
});
static LOOSE: LazyLock<Arc<ClientConfig>> = LazyLock::new(|| {
    let mut c = builder().dangerous().with_custom_certificate_verifier(Arc::new(NoVerify)).with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(c)
});

pub async fn tcp(addr: SocketAddr) -> Result<TcpStream> {
    let s = TcpStream::connect(addr).await.with_context(|| format!("không kết nối được {addr}"))?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

/// Bắt tay TLS, trả về luồng và số ngày còn lại của chứng chỉ máy chủ.
pub async fn tls(s: TcpStream, host: &str, verify: bool) -> Result<(TlsStream<TcpStream>, Option<i64>)> {
    let name = ServerName::try_from(host.trim_matches(['[', ']']).to_string()).context("tên máy chủ TLS không hợp lệ")?;
    let cfg = if verify { STRICT.clone() } else { LOOSE.clone() };
    let t = TlsConnector::from(cfg).connect(name, s).await.map_err(|e| anyhow!("lỗi TLS: {e}"))?;
    let days = t.get_ref().1.peer_certificates().and_then(|c| c.first()).and_then(|c| {
        let (_, x) = x509_parser::parse_x509_certificate(c).ok()?;
        Some((x.validity().not_after.timestamp() - chrono::Utc::now().timestamp()).div_euclid(86400))
    });
    Ok((t, days))
}

async fn once(url: &Url, spec: &HttpSpec, method: &str, body: &[u8], p: Policy) -> Result<Response> {
    let host = url.host_str().context("URL thiếu host")?;
    let port = url.port_or_known_default().context("URL thiếu cổng")?;
    let mut t = Timing::default();
    let c = Instant::now();
    let addr = resolve(host, port, p).await?;
    t.dns_ms = ms(c);
    let c = Instant::now();
    let sock = tcp(addr).await?;
    t.connect_ms = ms(c);

    let mut req = Request::builder().method(method).uri(&url[url::Position::BeforePath..url::Position::AfterQuery]);
    let has = |n: &str| spec.headers.keys().any(|k| k.eq_ignore_ascii_case(n));
    if !has("host") {
        let h = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.into(),
        };
        req = req.header("host", h);
    }
    if !has("user-agent") {
        req = req.header("user-agent", concat!("vMonitor-Synthetic/", env!("CARGO_PKG_VERSION")));
    }
    if !has("accept") {
        req = req.header("accept", "*/*");
    }
    for (k, v) in &spec.headers {
        req = req.header(k, v);
    }
    let req = req.body(Full::new(Bytes::copy_from_slice(body)))?;

    let mut days = None;
    let (mut sender, conn) = if url.scheme() == "https" {
        let c = Instant::now();
        let (s, d) = tls(sock, host, spec.verify_tls).await?;
        t.tls_ms = ms(c);
        days = d;
        let (s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(s)).await?;
        (s, tokio::spawn(async move { conn.await.map_err(anyhow::Error::from) }))
    } else {
        let (s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(sock)).await?;
        (s, tokio::spawn(async move { conn.await.map_err(anyhow::Error::from) }))
    };
    // Ngắt kết nối khi hàm kết thúc hoặc bị hủy vì quá thời gian.
    let _guard = AbortOnDrop(conn.abort_handle());

    let c = Instant::now();
    let resp = sender.send_request(req).await.context("máy chủ ngắt kết nối trước khi trả lời")?;
    t.ttfb_ms = ms(c);
    let status = resp.status().as_u16();
    let mut headers = BTreeMap::new();
    for (k, v) in resp.headers() {
        headers.insert(k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned());
    }
    let c = Instant::now();
    let mut body = Vec::new();
    let mut stream = resp.into_body();
    while let Some(f) = stream.frame().await {
        if let Some(d) = f.context("tải nội dung bị gián đoạn")?.data_ref() {
            body.extend_from_slice(d);
            if body.len() > MAX_BODY {
                body.truncate(MAX_BODY);
                break;
            }
        }
    }
    t.download_ms = ms(c);
    Ok(Response { status, headers, body, timing: t, ip: addr.ip().to_string(), cert_days_left: days, url: url.to_string() })
}

struct AbortOnDrop(tokio::task::AbortHandle);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Gửi yêu cầu, theo chuyển hướng tối đa 10 lần. Thời gian các chặng được cộng dồn.
pub async fn fetch(spec: &HttpSpec, p: Policy) -> Result<Response> {
    let mut url: Url = spec.url.parse().context("URL không hợp lệ")?;
    let mut spec = spec.clone();
    let mut method = spec.method.clone();
    let mut body = spec.body.clone().unwrap_or_default().into_bytes();
    let mut total = Timing::default();
    for _ in 0..=10 {
        if !matches!(url.scheme(), "http" | "https") {
            bail!("giao thức không hỗ trợ: {}", url.scheme());
        }
        let mut r = once(&url, &spec, &method, &body, p).await?;
        for (a, b) in [
            (&mut total.dns_ms, r.timing.dns_ms),
            (&mut total.connect_ms, r.timing.connect_ms),
            (&mut total.tls_ms, r.timing.tls_ms),
            (&mut total.ttfb_ms, r.timing.ttfb_ms),
            (&mut total.download_ms, r.timing.download_ms),
        ] {
            *a += b;
        }
        let next = r.headers.get("location").filter(|_| spec.follow_redirects && matches!(r.status, 301 | 302 | 303 | 307 | 308)).cloned();
        let Some(loc) = next else {
            r.timing = total;
            return Ok(r);
        };
        let to = url.join(&loc).context("địa chỉ chuyển hướng không hợp lệ")?;
        if to.origin() != url.origin() {
            // Không chuyển thông tin xác thực sang máy chủ khác.
            spec.headers.retain(|k, _| !["authorization", "cookie", "proxy-authorization", "host"].contains(&k.to_ascii_lowercase().as_str()));
        }
        if r.status == 303 || (matches!(r.status, 301 | 302) && method == "POST") {
            method = "GET".into();
            body.clear();
        }
        url = to;
    }
    bail!("quá nhiều lần chuyển hướng")
}
