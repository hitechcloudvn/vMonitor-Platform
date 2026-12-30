//! Trang trạng thái công khai: thành phần, uptime theo ngày, sự cố và bảo trì.

use super::name;
use crate::{
    access::Project,
    auth::ClientIp,
    error::{bad, not_found, Error, Out, Result},
    exec,
    query::{Range, DAY},
    row, rows, scalar,
    state::St,
};
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/projects/{pid}/status-pages", get(list).post(create))
        .route("/projects/{pid}/status-pages/{id}", get(detail).patch(update).delete(remove))
        .route("/projects/{pid}/status-pages/{id}/posts", post(create_post))
        .route("/projects/{pid}/status-pages/{id}/posts/{item}", patch(update_post).delete(delete_post))
}

pub fn public_routes() -> Router<St> {
    Router::new()
        .route("/status/{slug}", get(public_page))
        .route("/status/{slug}/badge.svg", get(badge))
        .route("/status/{slug}/feed.xml", get(feed))
}

#[derive(Serialize, Deserialize, Clone)]
struct Component {
    name: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    check_id: Option<Uuid>,
    #[serde(default)]
    heartbeat_id: Option<Uuid>,
    /// Trạng thái đặt tay khi không gắn với bài kiểm tra: up, degraded, down.
    #[serde(default)]
    manual: String,
}

#[derive(Deserialize)]
struct PageBody {
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    published: bool,
    #[serde(default)]
    components: Vec<Component>,
}

impl PageBody {
    async fn check(&self, st: &St, project: Uuid) -> Result<()> {
        let s = self.slug.as_bytes();
        let edge = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        if !(4..=50).contains(&s.len()) || !edge(s.first()) || !edge(s.last()) || !s.iter().all(|c| edge(Some(c)) || *c == b'-') {
            return Err(bad("Đường dẫn dài 4 đến 50 ký tự, chỉ gồm chữ thường, số và dấu gạch ngang"));
        }
        if self.components.len() > 100 || self.description.len() > 2000 {
            return Err(bad("Tối đa 100 thành phần và 2000 ký tự mô tả"));
        }
        for c in &self.components {
            name(&c.name)?;
            if !["", "up", "degraded", "down"].contains(&c.manual.as_str()) || (c.check_id.is_some() && c.heartbeat_id.is_some()) {
                return Err(bad("Thành phần không hợp lệ"));
            }
        }
        let mut ids: Vec<Uuid> = self.components.iter().filter_map(|c| c.check_id.or(c.heartbeat_id)).collect();
        ids.sort();
        ids.dedup();
        let n = scalar!(
            i64,
            &st.pg,
            "select (select count(*) from checks where project_id = $1 and id = any($2)) + (select count(*) from heartbeats where project_id = $1 and id = any($2))",
            project, &ids
        )?;
        if n != Some(ids.len() as i64) {
            return Err(bad("Có bài kiểm tra hoặc heartbeat không thuộc dự án"));
        }
        Ok(())
    }
}

fn slug_taken(e: sqlx::Error) -> Error {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => crate::error::conflict("Đường dẫn này đã có người dùng"),
        _ => e.into(),
    }
}

async fn list(State(st): State<St>, Project(a, _): Project) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select s.id, s.slug, s.title, s.published, jsonb_array_length(s.components) as components,
            (select count(*) from status_posts p where p.page_id = s.id and p.status not in ('resolved','completed') and coalesce(p.ends_at, 'infinity') > now()) as open_posts
         from status_pages s where s.project_id = $1 order by s.title",
        a.id
    )?)))
}

async fn detail(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let mut p = row!(&st.pg, "select id, slug, title, description, published, components from status_pages where id = $1 and project_id = $2", id, a.id)?.ok_or_else(not_found)?;
    p["posts"] = Value::Array(rows!(&st.pg, "select id, kind, title, impact, status, starts_at, ends_at, updates from status_posts where page_id = $1 order by starts_at desc limit 100", id)?);
    Ok(Json(p))
}

async fn create(State(st): State<St>, p: Project, Json(b): Json<PageBody>) -> Out {
    b.check(&st, p.0.id).await?;
    if scalar!(i64, &st.pg, "select count(*) from status_pages where project_id = $1", p.0.id)?.unwrap_or(0) >= 10 {
        return Err(bad("Tối đa 10 trang trạng thái mỗi dự án"));
    }
    let r = row!(
        &st.pg,
        "insert into status_pages(project_id, slug, title, description, published, components) values ($1,$2,$3,$4,$5,$6) returning id",
        p.0.id, &b.slug, name(&b.title)?, b.description.trim(), b.published, json!(b.components)
    )
    .map_err(slug_taken)?;
    p.audit(&st, "status_page.created", &b.slug, json!({"published": b.published})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<PageBody>) -> Out {
    b.check(&st, p.0.id).await?;
    let old = scalar!(String, &st.pg, "select slug from status_pages where id = $1 and project_id = $2", id, p.0.id)?.ok_or_else(not_found)?;
    exec!(
        &st.pg,
        "update status_pages set slug = $2, title = $3, description = $4, published = $5, components = $6 where id = $1",
        id, &b.slug, name(&b.title)?, b.description.trim(), b.published, json!(b.components)
    )
    .map_err(slug_taken)?;
    st.status_cache.remove(&old);
    st.status_cache.remove(&b.slug);
    p.audit(&st, "status_page.updated", &b.slug, json!({"published": b.published})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn remove(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let slug = scalar!(String, &st.pg, "delete from status_pages where id = $1 and project_id = $2 returning slug", id, p.0.id)?.ok_or_else(not_found)?;
    st.status_cache.remove(&slug);
    p.audit(&st, "status_page.deleted", slug, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Bài đăng ----------

#[derive(Deserialize)]
struct NewPost {
    kind: String,
    title: String,
    #[serde(default = "minor")]
    impact: String,
    #[serde(default)]
    status: String,
    message: String,
    #[serde(default)]
    starts_at: Option<DateTime<Utc>>,
    #[serde(default)]
    ends_at: Option<DateTime<Utc>>,
}
fn minor() -> String {
    "minor".into()
}

fn valid_status(kind: &str, s: &str) -> Result<()> {
    let ok: &[&str] = if kind == "maintenance" { &["scheduled", "in_progress", "completed"] } else { &["investigating", "identified", "monitoring", "resolved"] };
    if ok.contains(&s) { Ok(()) } else { Err(bad("Trạng thái không phù hợp với loại bài đăng")) }
}
fn message(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || s.len() > 5000 { Err(bad("Nội dung từ 1 đến 5000 ký tự")) } else { Ok(s) }
}

async fn create_post(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<NewPost>) -> Out {
    let status = match (b.kind.as_str(), b.status.as_str()) {
        ("maintenance", "") => "scheduled",
        (_, "") => "investigating",
        (_, s) => s,
    };
    valid_status(&b.kind, status)?;
    if b.kind == "maintenance" && b.ends_at.is_none_or(|e| e <= b.starts_at.unwrap_or_else(Utc::now)) {
        return Err(bad("Bảo trì cần thời điểm kết thúc sau thời điểm bắt đầu"));
    }
    let slug = scalar!(String, &st.pg, "select slug from status_pages where id = $1 and project_id = $2", id, p.0.id)?.ok_or_else(not_found)?;
    let ups = json!([{"at": Utc::now(), "status": status, "message": message(&b.message)?}]);
    let r = row!(
        &st.pg,
        "insert into status_posts(page_id, kind, title, impact, status, starts_at, ends_at, updates) values ($1,$2,$3,$4,$5,coalesce($6, now()),$7,$8) returning id",
        id, &b.kind, name(&b.title)?, &b.impact, status, b.starts_at, b.ends_at.filter(|_| b.kind == "maintenance"), ups
    )?;
    st.status_cache.remove(&slug);
    p.audit(&st, "status_post.created", &b.title, json!({"page": slug, "kind": b.kind})).await?;
    Ok(Json(r.unwrap_or_default()))
}

#[derive(Deserialize)]
struct PostUpdate {
    status: String,
    message: String,
    #[serde(default)]
    impact: Option<String>,
}

async fn update_post(State(st): State<St>, p: Project, Path((_, id, item)): Path<(Uuid, Uuid, Uuid)>, Json(b): Json<PostUpdate>) -> Out {
    let (slug, kind): (String, String) = sqlx::query_as("select s.slug, t.kind from status_posts t join status_pages s on s.id = t.page_id where t.id = $1 and s.id = $2 and s.project_id = $3")
        .bind(item)
        .bind(id)
        .bind(p.0.id)
        .fetch_optional(&st.pg)
        .await?
        .ok_or_else(not_found)?;
    valid_status(&kind, &b.status)?;
    let up = json!([{"at": Utc::now(), "status": b.status, "message": message(&b.message)?}]);
    exec!(
        &st.pg,
        "update status_posts set status = $2, impact = coalesce($3, impact), updates = updates || $4,
            ends_at = case when $2 in ('resolved','completed') then now() when kind = 'incident' then null else ends_at end where id = $1",
        item, &b.status, b.impact, up
    )?;
    st.status_cache.remove(&slug);
    p.audit(&st, "status_post.updated", item, json!({"page": slug, "status": b.status})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_post(State(st): State<St>, p: Project, Path((_, id, item)): Path<(Uuid, Uuid, Uuid)>) -> Out {
    let slug = scalar!(
        String,
        &st.pg,
        "delete from status_posts t using status_pages s where t.id = $1 and s.id = $2 and t.page_id = s.id and s.project_id = $3 returning s.slug",
        item, id, p.0.id
    )?
    .ok_or_else(not_found)?;
    st.status_cache.remove(&slug);
    p.audit(&st, "status_post.deleted", item, json!({"page": slug})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Công khai ----------

fn check_state(ok: i64, bad: i64) -> &'static str {
    match (ok, bad) {
        (0, 0) => "unknown",
        (_, 0) => "up",
        (0, _) => "down",
        _ => "degraded",
    }
}

/// Mức chung của trang: sự cố đăng tay có thể nâng mức nhưng không che lỗi đo được.
fn overall(components: &[Value], posts: &[Value]) -> &'static str {
    let any = |s: &str| components.iter().any(|c| c["status"] == s);
    let live = |kind: &str| posts.iter().any(|p| p["active"] == true && p["kind"] == kind);
    let major = posts.iter().any(|p| p["active"] == true && p["kind"] == "incident" && p["impact"] == "major");
    let known = components.iter().filter(|c| c["status"] != "unknown").count();
    let down = components.iter().filter(|c| c["status"] == "down").count();
    if major || (down > 0 && down == known) {
        "down"
    } else if down > 0 || any("degraded") || live("incident") {
        "degraded"
    } else if live("maintenance") {
        "maintenance"
    } else {
        "up"
    }
}

async fn build(st: &St, slug: &str) -> Result<Value> {
    let r: Option<(Uuid, Uuid, String, String, Value, Value)> = sqlx::query_as(
        "select s.id, s.project_id, s.title, s.description, s.components, coalesce(par.brand, '{}')
         from status_pages s join projects p on p.id = s.project_id join orgs o on o.id = p.org_id left join orgs par on par.id = o.parent_id
         where s.slug = $1 and s.published and o.status = 'active'",
    )
    .bind(slug)
    .fetch_optional(&st.pg)
    .await?;
    let (id, project, title, description, comps, brand) = r.ok_or_else(not_found)?;
    let comps: Vec<Component> = serde_json::from_value(comps).unwrap_or_default();
    let checks: Vec<Uuid> = comps.iter().filter_map(|c| c.check_id).collect();
    let live: HashMap<Uuid, (i64, i64)> = sqlx::query_as::<_, (Uuid, i64, i64)>(
        "select c.id, count(*) filter (where cl.ok), count(*) filter (where not cl.ok) from checks c join check_locations cl on cl.check_id = c.id
         where c.id = any($1) and c.enabled and cl.last_at > now() - make_interval(secs => c.interval_secs * 3 + 300) group by c.id",
    )
    .bind(&checks)
    .fetch_all(&st.pg)
    .await?
    .into_iter()
    .map(|(i, a, b)| (i, (a, b)))
    .collect();
    let beats: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>(&format!("select id, {} from heartbeats where project_id = $1", super::heartbeats::STATE))
        .bind(project)
        .fetch_all(&st.pg)
        .await?
        .into_iter()
        .collect();
    let mut days: HashMap<String, Vec<Value>> = HashMap::new();
    if !checks.is_empty() {
        let list = checks.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT check_id, toUnixTimestamp(toStartOfDay(ts, 'Asia/Ho_Chi_Minh')) AS t, count() AS n, countIf(ok) AS good
             FROM check_results FINAL WHERE {} AND check_id IN ({list}) GROUP BY check_id, t ORDER BY t",
            crate::query::scope("ts")
        );
        for r in st.ch.query(&sql, &Range::last(90 * DAY).params(project)).await? {
            days.entry(r["check_id"].as_str().unwrap_or("").into()).or_default().push(json!([r["t"], r["n"], r["good"]]));
        }
    }
    // Chỉ tên thành phần được công khai: không lộ URL, vị trí hay nội dung lỗi.
    let components: Vec<Value> = comps
        .iter()
        .map(|c| {
            let status = match (c.check_id, c.heartbeat_id) {
                (Some(i), _) => live.get(&i).map_or("unknown", |(a, b)| check_state(*a, *b)),
                (_, Some(i)) => match beats.get(&i).map(String::as_str) {
                    Some("ok" | "running") => "up",
                    Some("late" | "failed") => "down",
                    _ => "unknown",
                },
                _ if c.manual.is_empty() => "up",
                _ => c.manual.as_str(),
            };
            json!({"name": c.name, "group": c.group, "status": status, "days": c.check_id.map(|i| days.get(&i.to_string()).cloned().unwrap_or_default())})
        })
        .collect();
    let posts = rows!(
        &st.pg,
        "select kind, title, impact, starts_at, ends_at, updates,
            case when kind = 'maintenance' and status <> 'completed' then
                case when ends_at <= now() then 'completed' when starts_at <= now() then 'in_progress' else 'scheduled' end else status end as status,
            case when kind = 'maintenance' then status <> 'completed' and now() >= starts_at and now() < ends_at else status <> 'resolved' end as active
         from status_posts where page_id = $1 and (starts_at > now() - interval '30 days' or status not in ('resolved','completed')) order by starts_at desc limit 50",
        id
    )?;
    Ok(json!({
        "title": title, "description": description, "overall": overall(&components, &posts), "components": components, "posts": posts, "updated_at": Utc::now(),
        "brand": {"name": brand["name"], "logo_url": brand["logo_url"], "color": brand["color"]},
    }))
}

async fn cached(st: &St, ip: &str, slug: &str) -> Result<Arc<Value>> {
    if let Some(e) = st.status_cache.get(slug) {
        if e.0.elapsed() < Duration::from_secs(20) {
            return Ok(e.1.clone());
        }
    }
    // Chỉ lượt phải tính lại mới bị giới hạn, nên người xem bình thường không bao giờ chạm tới.
    if !st.allow_rate(format!("status:{ip}"), 60) {
        return Err(Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Bạn tải trang quá nhanh, vui lòng thử lại sau".into()));
    }
    let v = Arc::new(build(st, slug).await?);
    st.status_cache.insert(slug.into(), (Instant::now(), v.clone()));
    Ok(v)
}

async fn public_page(State(st): State<St>, ClientIp(ip): ClientIp, Path(slug): Path<String>) -> Result<Response> {
    let v = cached(&st, &ip, &slug).await?;
    // Mở CORS vì dữ liệu này vốn công khai và khách thường nhúng vào website của họ.
    Ok(([(header::CACHE_CONTROL, "public, max-age=20"), (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], Json((*v).clone())).into_response())
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn label(s: &str) -> (&'static str, &'static str) {
    match s {
        "up" => ("Hoạt động bình thường", "#0a7d1c"),
        "degraded" => ("Gián đoạn một phần", "#9a6700"),
        "maintenance" => ("Đang bảo trì", "#1257c0"),
        _ => ("Gián đoạn nghiêm trọng", "#b42324"),
    }
}

async fn badge(State(st): State<St>, ClientIp(ip): ClientIp, Path(slug): Path<String>) -> Result<Response> {
    let v = cached(&st, &ip, &slug).await?;
    let (text, color) = label(v["overall"].as_str().unwrap_or(""));
    let w = text.chars().count() * 7 + 34;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="24" role="img" aria-label="{text}"><rect width="{w}" height="24" rx="6" fill="{color}"/><circle cx="13" cy="12" r="4" fill="#fff"/><text x="24" y="16" fill="#fff" font-family="system-ui,sans-serif" font-size="12">{text}</text></svg>"##
    );
    Ok(([(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=60")], svg).into_response())
}

async fn feed(State(st): State<St>, ClientIp(ip): ClientIp, Path(slug): Path<String>) -> Result<Response> {
    let v = cached(&st, &ip, &slug).await?;
    let link = format!("{}/status/{slug}", st.cfg.public_url.trim_end_matches('/'));
    let mut items = String::new();
    for p in v["posts"].as_array().into_iter().flatten() {
        let ups = p["updates"].as_array().cloned().unwrap_or_default();
        let last = ups.last().cloned().unwrap_or_default();
        let id = format!("{link}#{}", p["starts_at"].as_str().unwrap_or(""));
        items += &format!(
            "<entry><id>{}</id><title>{}</title><updated>{}</updated><link href=\"{}\"/><summary>{}</summary></entry>",
            xml(&id), xml(p["title"].as_str().unwrap_or("")), xml(last["at"].as_str().unwrap_or("")), xml(&link), xml(last["message"].as_str().unwrap_or(""))
        );
    }
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><feed xmlns=\"http://www.w3.org/2005/Atom\"><id>{0}</id><title>{1}</title><updated>{2}</updated><link href=\"{0}\"/><author><name>{1}</name></author>{items}</feed>",
        xml(&link), xml(v["title"].as_str().unwrap_or("")), xml(v["updated_at"].as_str().unwrap_or(""))
    );
    Ok(([(header::CONTENT_TYPE, "application/atom+xml; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=60")], body).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overall_level() {
        let c = |s: &str| json!({"status": s});
        let p = |k: &str, i: &str, a: bool| json!({"kind": k, "impact": i, "active": a});
        assert_eq!(overall(&[c("up"), c("unknown")], &[p("incident", "major", false)]), "up");
        assert_eq!(overall(&[c("up"), c("down")], &[]), "degraded");
        assert_eq!(overall(&[c("down"), c("unknown")], &[]), "down");
        assert_eq!(overall(&[c("up")], &[p("incident", "minor", true)]), "degraded");
        assert_eq!(overall(&[c("up")], &[p("incident", "major", true)]), "down");
        assert_eq!(overall(&[c("up")], &[p("maintenance", "none", true)]), "maintenance");
        assert_eq!((check_state(0, 0), check_state(2, 0), check_state(1, 1), check_state(0, 2)), ("unknown", "up", "degraded", "down"));
    }
}
