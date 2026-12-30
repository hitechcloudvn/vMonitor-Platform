//! Heartbeat: tác vụ định kỳ (cron, sao lưu, ETL) tự báo về; im lặng quá hạn là sự cố.

use super::{name, synthetics::monitors};
use crate::{
    access::{Project, Role},
    crypto,
    error::{bad, not_found, Error, Out, Result},
    exec, row, rows,
    state::St,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    routing::{any, get},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
use vmonitor_common::text::truncate;

/// Biểu thức SQL cho trạng thái hiện tại. Đã báo `start` thì phải xong trong thời gian chờ thêm.
pub const STATE: &str = "case
    when not enabled then 'paused'
    when last_ping_at is null then 'new'
    when failed then 'failed'
    when started_at is not null and now() > started_at + make_interval(secs => grace_secs) then 'late'
    when now() > coalesce(last_ok_at, created_at) + make_interval(secs => period_secs + grace_secs) then 'late'
    when started_at is not null then 'running'
    else 'ok' end";

pub fn routes() -> Router<St> {
    Router::new()
        .route("/projects/{pid}/heartbeats", get(list).post(create))
        .route("/projects/{pid}/heartbeats/{id}", get(detail).patch(update).delete(remove))
}

/// Địa chỉ báo về. Nhận mọi phương thức để dùng được với curl, wget và webhook.
pub fn ping_routes() -> Router<St> {
    Router::new().route("/ping/{key}", any(ping_ok)).route("/ping/{key}/{signal}", any(ping_signal))
}

fn url(st: &St, enc: &[u8]) -> Result<String> {
    let k: String = st.sealer.open_json(enc)?;
    Ok(format!("{}/ping/{k}", st.cfg.public_url.trim_end_matches('/')))
}

async fn list(State(st): State<St>, Project(a, _): Project) -> Out {
    let mut l = rows!(
        &st.pg,
        &format!("select id, name, period_secs, grace_secs, enabled, last_ping_at, last_ok_at, last_duration_ms, {STATE} as state from heartbeats where project_id = $1 order by name"),
        a.id
    )?;
    // Ai có URL đều báo về được nên chỉ người sửa được mới thấy.
    if a.role >= Role::Editor {
        let keys: Vec<(Uuid, Vec<u8>)> = sqlx::query_as("select id, key_enc from heartbeats where project_id = $1").bind(a.id).fetch_all(&st.pg).await?;
        for h in &mut l {
            if let Some((_, k)) = keys.iter().find(|(id, _)| h["id"] == json!(id)) {
                h["url"] = json!(url(&st, k)?);
            }
        }
    }
    Ok(Json(Value::Array(l)))
}

async fn detail(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let mut h = row!(
        &st.pg,
        &format!("select id, name, period_secs, grace_secs, enabled, last_ping_at, last_ok_at, last_duration_ms, created_at, {STATE} as state from heartbeats where id = $1 and project_id = $2"),
        id, a.id
    )?
    .ok_or_else(not_found)?;
    if a.role >= Role::Editor {
        let k: Vec<u8> = sqlx::query_scalar("select key_enc from heartbeats where id = $1").bind(id).fetch_one(&st.pg).await?;
        h["url"] = json!(url(&st, &k)?);
    }
    h["pings"] = Value::Array(rows!(&st.pg, "select at, kind, duration_ms, note from heartbeat_pings where heartbeat_id = $1 order by id desc limit 100", id)?);
    Ok(Json(h))
}

#[derive(Deserialize)]
pub struct Body {
    name: String,
    period_secs: i32,
    #[serde(default = "grace")]
    grace_secs: i32,
    #[serde(default = "yes")]
    enabled: bool,
}
fn grace() -> i32 {
    300
}
fn yes() -> bool {
    true
}

pub async fn create(State(st): State<St>, p: Project, Json(b): Json<Body>) -> Out {
    let q = p.0.quotas(&st).await?;
    let mut tx = st.pg.begin().await?;
    exec!(&mut *tx, "select id from orgs where id = $1 for update", p.0.org.id)?;
    let n = monitors(&mut tx, p.0.org.id).await?;
    q.check("checks", n + 1, "số bài kiểm tra và heartbeat")?;
    let k = crypto::token("");
    let r = row!(
        &mut *tx,
        "insert into heartbeats(project_id, name, key_hash, key_enc, period_secs, grace_secs, enabled) values ($1,$2,$3,$4,$5,$6,$7) returning id",
        p.0.id, name(&b.name)?, crypto::hash_token(&k), st.sealer.seal_json(&k), b.period_secs, b.grace_secs, b.enabled
    )?;
    tx.commit().await?;
    p.audit(&st, "heartbeat.created", &b.name, json!({"period_secs": b.period_secs})).await?;
    let mut r = r.unwrap_or_default();
    r["url"] = json!(url(&st, &st.sealer.seal_json(&k))?);
    Ok(Json(r))
}

pub async fn update(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<Body>) -> Out {
    // Bật lại thì tính hạn từ lúc bật, không báo trễ cho khoảng đã tạm dừng.
    let n = exec!(
        &st.pg,
        "update heartbeats set name = $3, period_secs = $4, grace_secs = $5, last_ok_at = case when $6 and not enabled and last_ok_at is not null then now() else last_ok_at end,
            started_at = case when enabled then started_at end, enabled = $6 where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, b.period_secs, b.grace_secs, b.enabled
    )?;
    if n == 0 {
        return Err(not_found());
    }
    p.audit(&st, "heartbeat.updated", &b.name, json!({"enabled": b.enabled})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn remove(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if exec!(&st.pg, "delete from heartbeats where id = $1 and project_id = $2", id, p.0.id)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "heartbeat.deleted", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn ping_ok(State(st): State<St>, Path(key): Path<String>, body: Bytes) -> Result<&'static str> {
    ping(&st, &key, "ok", &body).await
}

/// `start`, `fail`, `ok`, hoặc mã thoát của tiến trình (0 là thành công).
async fn ping_signal(State(st): State<St>, Path((key, signal)): Path<(String, String)>, body: Bytes) -> Result<&'static str> {
    let kind = match signal.as_str() {
        "start" => "start",
        "fail" => "fail",
        "ok" | "0" => "ok",
        s if s.parse::<u8>().is_ok() => "fail",
        _ => return Err(bad("Tín hiệu là start, ok, fail hoặc mã thoát từ 0 đến 255")),
    };
    ping(&st, &key, kind, &body).await
}

async fn ping(st: &St, key: &str, kind: &str, body: &[u8]) -> Result<&'static str> {
    if key.len() > 100 {
        return Err(not_found());
    }
    let hash = crypto::hash_token(key);
    if !st.allow_rate(format!("ping:{}", hex::encode(&hash[..12])), 60) {
        return Err(Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Tối đa 60 lần báo mỗi phút".into()));
    }
    let r: Option<(Uuid, Option<i64>)> = sqlx::query_as(
        "update heartbeats h set last_ping_at = now(),
            failed = case $2 when 'fail' then true when 'ok' then false else h.failed end,
            last_ok_at = case $2 when 'ok' then now() else h.last_ok_at end,
            started_at = case $2 when 'start' then now() end,
            last_duration_ms = case when $2 = 'start' then h.last_duration_ms else (extract(epoch from now() - h.started_at) * 1000)::bigint end
         from projects p join orgs o on o.id = p.org_id
         where h.key_hash = $1 and h.enabled and p.id = h.project_id and o.status = 'active'
         returning h.id, case when $2 <> 'start' then h.last_duration_ms end",
    )
    .bind(&hash)
    .bind(kind)
    .fetch_optional(&st.pg)
    .await?;
    let (id, ms) = r.ok_or_else(not_found)?;
    let note: String = String::from_utf8_lossy(&body[..body.len().min(4000)]).chars().filter(|c| !c.is_control() || *c == '\n').collect();
    exec!(&st.pg, "insert into heartbeat_pings(heartbeat_id, kind, duration_ms, note) values ($1,$2,$3,$4)", id, kind, ms, truncate(note.trim(), 1000))?;
    Ok("OK\n")
}
