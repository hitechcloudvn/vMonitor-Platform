//! Tài liệu OpenAPI 3.1 của REST API, dựng từ bảng `openapi.txt`.

use axum::{extract::State, http::header, response::IntoResponse, Json};
use serde_json::{json, Map, Value};

use crate::state::St;

const TABLE: &str = include_str!("openapi.txt");

struct Op {
    method: &'static str,
    path: &'static str,
    tag: &'static str,
    summary: &'static str,
    query: &'static str,
    body: &'static str,
}

fn ops() -> impl Iterator<Item = Op> {
    TABLE.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|l| {
        let mut c = l.splitn(5, '|').map(str::trim);
        let (method, path) = c.next()?.split_once(' ')?;
        Some(Op { method, path, tag: c.next()?, summary: c.next()?, query: c.next().unwrap_or(""), body: c.next().unwrap_or("") })
    })
}

/// Suy schema từ ví dụ để công cụ sinh client có kiểu dữ liệu cho từng trường.
fn schema(v: &Value) -> Value {
    match v {
        Value::Object(o) => json!({"type": "object", "properties": o.iter().map(|(k, v)| (k.clone(), schema(v))).collect::<Map<_, _>>()}),
        Value::Array(a) => json!({"type": "array", "items": a.first().map(schema).unwrap_or(json!({}))}),
        Value::Number(n) if n.is_i64() => json!({"type": "integer"}),
        Value::Number(_) => json!({"type": "number"}),
        Value::Bool(_) => json!({"type": "boolean"}),
        _ => json!({"type": "string"}),
    }
}

fn operation_id(o: &Op) -> String {
    let path: String = o.path.split('/').filter(|s| !s.is_empty()).map(|s| s.trim_matches(['{', '}']).replace(['-', '.'], "_")).collect::<Vec<_>>().join("_");
    format!("{}_{path}", o.method.to_lowercase())
}

pub fn document(server: &str) -> Value {
    let mut paths = Map::new();
    let mut tags: Vec<&str> = vec![];
    for o in ops() {
        if !tags.contains(&o.tag) {
            tags.push(o.tag);
        }
        let mut params: Vec<Value> = o
            .path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
            .map(|n| json!({"name": n, "in": "path", "required": true, "schema": if matches!(n, "name" | "trace" | "key") { json!({"type": "string"}) } else { json!({"type": "string", "format": "uuid"}) }}))
            .collect();
        for (k, v) in o.query.split_whitespace().filter_map(|q| q.split_once('=')) {
            let t = if v.parse::<i64>().is_ok() { "integer" } else { "string" };
            params.push(json!({"name": k, "in": "query", "required": false, "schema": {"type": t}, "example": v.parse::<i64>().map(Value::from).unwrap_or(v.into())}));
        }
        let error = |d: &str| json!({"description": d, "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Error"}}}});
        let mut op = json!({
            "operationId": operation_id(&o), "tags": [o.tag], "summary": o.summary, "parameters": params,
            "responses": {
                "200": {"description": "Thành công", "content": {"application/json": {"schema": {}}}},
                "400": error("Dữ liệu gửi lên không hợp lệ"), "401": error("Thiếu hoặc sai token"), "403": error("Token không đủ quyền"),
                "404": error("Không tồn tại hoặc không được thấy"), "429": error("Vượt giới hạn tần suất"),
            },
        });
        if o.method != "GET" {
            op["responses"]["402"] = error("Vượt hạn mức của gói");
        }
        if let Ok(b) = serde_json::from_str::<Value>(o.body) {
            op["requestBody"] = json!({"required": true, "content": {"application/json": {"schema": schema(&b), "example": b}}});
        }
        paths.entry(o.path).or_insert_with(|| json!({}))[o.method.to_lowercase()] = op;
    }
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "vMonitor Platform API", "version": env!("CARGO_PKG_VERSION"),
            "description": "Xác thực bằng header `Authorization: Bearer vmt_...`; tạo token trong console, mục Tài khoản. Token `read` gọi được GET và mọi đường dẫn `/query/`. Giới hạn 600 yêu cầu mỗi phút cho một token, xem header `X-RateLimit-*`. Thời gian trong `/query/` là epoch mili giây. Lỗi trả JSON `{error, message}`.",
        },
        "servers": [{"url": format!("{}/api/v1", server.trim_end_matches('/'))}],
        "security": [{"token": []}],
        "tags": tags.iter().map(|t| json!({"name": t})).collect::<Vec<_>>(),
        "paths": paths,
        "components": {
            "securitySchemes": {"token": {"type": "http", "scheme": "bearer"}},
            "schemas": {"Error": {"type": "object", "required": ["error", "message"], "properties": {"error": {"type": "string", "description": "Mã lỗi cho máy đọc"}, "message": {"type": "string"}}}},
        },
    })
}

pub async fn serve(State(st): State<St>) -> impl IntoResponse {
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], Json(document(&st.cfg.public_url)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Mọi route phải có trong tài liệu và ngược lại.
    #[test]
    fn documents_every_route() {
        let src = [
            include_str!("api/orgs.rs"),
            include_str!("api/admin.rs"),
            include_str!("api/telemetry.rs"),
            include_str!("api/config.rs"),
            include_str!("api/synthetics.rs"),
            include_str!("api/alerts.rs"),
            include_str!("api/heartbeats.rs"),
            include_str!("api/oncall.rs"),
            include_str!("api/status.rs"),
            include_str!("api/extras.rs"),
        ];
        let route = regex::Regex::new(r#"\.route\((&r\()?(?:&format!\()?"([^"]+)"\)*,\s*([^\n]+)"#).unwrap();
        let verb = regex::Regex::new(r"\b(get|post|patch|delete)\(").unwrap();
        let mut code = BTreeSet::from(["GET /me".to_string()]);
        for s in src {
            for c in route.captures_iter(s) {
                let p = c[2].replace("{{", "{").replace("}}", "}").replace("{p}", "/projects/{pid}");
                let p = if c.get(1).is_some() { format!("/projects/{{pid}}{p}") } else { p };
                if ["/probe/", "/status/", "/ping/", "/dashboards/"].iter().any(|x| p.starts_with(x)) {
                    continue;
                }
                code.extend(verb.captures_iter(&c[3]).map(|m| format!("{} {p}", m[1].to_uppercase())));
            }
        }
        let doc: BTreeSet<String> = ops().map(|o| format!("{} {}", o.method, o.path)).collect();
        assert!(code.len() > 100);
        assert_eq!(code.difference(&doc).collect::<Vec<_>>(), Vec::<&String>::new(), "route chưa có tài liệu");
        assert_eq!(doc.difference(&code).collect::<Vec<_>>(), Vec::<&String>::new(), "tài liệu thừa");
        for o in ops().filter(|o| !o.body.is_empty()) {
            assert!(serde_json::from_str::<Value>(o.body).is_ok(), "ví dụ hỏng: {} {}", o.method, o.path);
        }
        let ids: BTreeSet<String> = ops().map(|o| operation_id(&o)).collect();
        assert_eq!(ids.len(), doc.len(), "operationId bị trùng");
    }
}
