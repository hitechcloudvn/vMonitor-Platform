use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug)]
pub enum Error {
    /// Lỗi do người gọi, kèm mã máy đọc được và thông điệp tiếng Việt.
    Api(StatusCode, &'static str, String),
    Internal(anyhow::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
pub type Out = Result<Json<serde_json::Value>>;

pub fn bad(m: impl Into<String>) -> Error {
    Error::Api(StatusCode::BAD_REQUEST, "bad_request", m.into())
}
pub fn forbidden(m: impl Into<String>) -> Error {
    Error::Api(StatusCode::FORBIDDEN, "forbidden", m.into())
}
pub fn not_found() -> Error {
    Error::Api(StatusCode::NOT_FOUND, "not_found", "Không tìm thấy dữ liệu".into())
}
pub fn conflict(m: impl Into<String>) -> Error {
    Error::Api(StatusCode::CONFLICT, "conflict", m.into())
}
pub fn quota(m: impl Into<String>) -> Error {
    Error::Api(StatusCode::PAYMENT_REQUIRED, "quota_exceeded", m.into())
}
pub fn unauthorized() -> Error {
    Error::Api(StatusCode::UNAUTHORIZED, "unauthorized", "Cần đăng nhập".into())
}

impl Error {
    pub fn message(&self) -> String {
        match self {
            Error::Api(_, _, m) => m.clone(),
            Error::Internal(e) => format!("{e:#}"),
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match self {
            Error::Api(s, code, m) => (s, Json(json!({"error": code, "message": m}))).into_response(),
            Error::Internal(e) => {
                tracing::error!(error = format!("{e:#}"), "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"error": "internal", "message": "Lỗi hệ thống, vui lòng thử lại"})),
                )
                    .into_response()
            }
        }
    }
}

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Error::Internal(e)
    }
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(d) = &e {
            if d.is_unique_violation() {
                return conflict("Dữ liệu đã tồn tại");
            }
            if d.is_foreign_key_violation() {
                return conflict("Dữ liệu đang được tham chiếu hoặc tham chiếu không tồn tại");
            }
            if d.is_check_violation() {
                return bad("Giá trị nằm ngoài phạm vi cho phép");
            }
        }
        Error::Internal(e.into())
    }
}
