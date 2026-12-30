//! Console nhúng sẵn trong binary, phục vụ kèm chính sách bảo mật nội dung.

use axum::{
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "web/"]
struct Assets;

const CSP: &str = "default-src 'self'; img-src 'self' https: data:; style-src 'self' 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

pub async fn asset(uri: Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        // Trang trạng thái có địa chỉ riêng cho từng khách; slug do trang tự đọc.
        p if p.strip_prefix("status/").is_some_and(|s| !s.is_empty() && !s.contains('/')) => "status.html",
        p => p,
    };
    let Some(f) = Assets::get(path) else {
        return (StatusCode::NOT_FOUND, "404").into_response();
    };
    let etag = format!("\"{}\"", hex::encode(&f.metadata.sha256_hash()[..8]));
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mime = if mime.type_() == "text" || mime.subtype() == "javascript" { format!("{mime}; charset=utf-8") } else { mime.to_string() };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, "no-cache".into()),
            (header::CONTENT_SECURITY_POLICY, CSP.into()),
        ],
        f.data.into_owned(),
    )
        .into_response()
}
