//! Synthetic Monitoring: bài kiểm tra, private location và API cho probe.

use super::name;
use crate::{
    access::{self, Project, Role},
    auth::User,
    crypto,
    error::{bad, not_found, quota as over_quota, unauthorized, Out, Result},
    exec, ingest,
    query::{self, Range, DAY},
    quota::{self, Quotas},
    row, rows, scalar,
    state::St,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;
use vmonitor_common::{
    check::{Assignment, AssignmentList, CheckResult, CheckSpec},
    text::truncate,
};

pub fn routes() -> Router<St> {
    Router::new()
        .route("/projects/{pid}/checks", get(list).post(create))
        .route("/projects/{pid}/checks/{id}", get(detail).patch(update).delete(remove))
        .route("/projects/{pid}/checks/{id}/run", post(run_now))
        .route("/projects/{pid}/checks/{id}/enabled", post(set_enabled))
        .route("/projects/{pid}/query/check-history/{id}", post(history))
        .route("/projects/{pid}/query/uptime", post(uptime))
        .route("/projects/{pid}/locations", get(available))
        .route("/orgs/{id}/locations", get(org_locations).post(create_location))
        .route("/orgs/{id}/locations/{loc}", patch(rename_location).delete(delete_location))
}

pub fn probe_routes() -> Router<St> {
    Router::new()
        .route("/probe/assignments", get(assignments))
        .route("/probe/results", post(results))
}

async fn list(State(st): State<St>, Project(a, _): Project) -> Out {
    let mut l = rows!(
        &st.pg,
        "select c.id, c.name, c.kind, c.target, c.interval_secs, c.enabled,
            coalesce((select jsonb_agg(jsonb_build_object('id', l.id, 'name', l.name, 'private', l.org_id is not null, 'ok', cl.ok, 'last_at', cl.last_at, 'error', cl.error,
                'duration_ms', cl.duration_ms, 'cert_days_left', cl.cert_days_left, 'failing_since', cl.failing_since) order by l.name)
              from check_locations cl join locations l on l.id = cl.location_id where cl.check_id = c.id), '[]') as locations
         from checks c where c.project_id = $1 order by c.name",
        a.id
    )?;
    let up = query::uptime_all(&st, a.id, Range::last(DAY)).await?;
    for c in &mut l {
        c["uptime_24h"] = up.iter().find(|u| u["check_id"] == c["id"]).cloned().unwrap_or(Value::Null);
    }
    Ok(Json(Value::Array(l)))
}

#[derive(Deserialize)]
struct CheckBody {
    name: String,
    spec: CheckSpec,
    interval_secs: i32,
    #[serde(default = "timeout")]
    timeout_ms: i32,
    #[serde(default = "one")]
    retries: i32,
    #[serde(default = "delay")]
    retry_delay_ms: i32,
    location_ids: Vec<Uuid>,
}
fn timeout() -> i32 {
    10_000
}
fn one() -> i32 {
    1
}
fn delay() -> i32 {
    1000
}

async fn validate(st: &St, org: Uuid, q: &Quotas, b: &CheckBody) -> Result<()> {
    b.spec.validate().map_err(bad)?;
    if matches!(b.spec, CheckSpec::Scenario { .. } | CheckSpec::Links { .. }) {
        q.require("scenario", "Synthetic Monitoring theo kịch bản")?;
    }
    let min = q.get("min_interval_secs").max(10);
    if (b.interval_secs as i64) < min {
        return Err(over_quota(format!("Gói hiện tại cho phép tần suất nhỏ nhất {min} giây")));
    }
    if b.interval_secs > 86400 {
        return Err(bad("Tần suất tối đa một ngày một lần"));
    }
    let mut ids = b.location_ids.clone();
    ids.sort();
    ids.dedup();
    if ids.is_empty() || ids.len() != b.location_ids.len() {
        return Err(bad("Chọn ít nhất một vị trí giám sát, không trùng lặp"));
    }
    q.check("locations", ids.len() as i64, "số vị trí giám sát mỗi bài kiểm tra")?;
    let n = scalar!(i64, &st.pg, "select count(*) from locations where id = any($1) and enabled and (org_id is null or org_id = $2)", &ids, org)?;
    if n != Some(ids.len() as i64) {
        return Err(bad("Có vị trí giám sát không tồn tại"));
    }
    Ok(())
}

async fn set_locations(tx: &mut sqlx::PgConnection, check: Uuid, ids: &[Uuid]) -> Result<()> {
    exec!(&mut *tx, "delete from check_locations where check_id = $1 and location_id <> all($2)", check, ids)?;
    exec!(&mut *tx, "insert into check_locations(check_id, location_id) select $1, unnest($2::uuid[]) on conflict do nothing", check, ids)?;
    Ok(())
}

/// Heartbeat tính chung hạn mức với bài kiểm tra.
pub async fn monitors(tx: &mut sqlx::PgConnection, org: Uuid) -> Result<i64> {
    Ok(scalar!(
        i64,
        &mut *tx,
        "select (select count(*) from checks c join projects p on p.id = c.project_id where p.org_id = $1)
              + (select count(*) from heartbeats h join projects p on p.id = h.project_id where p.org_id = $1)",
        org
    )?
    .unwrap_or(0))
}

async fn create(State(st): State<St>, p: Project, Json(b): Json<CheckBody>) -> Out {
    let q = p.0.quotas(&st).await?;
    validate(&st, p.0.org.id, &q, &b).await?;
    let mut tx = st.pg.begin().await?;
    // Khóa dòng tổ chức để các yêu cầu đồng thời không cùng vượt hạn mức.
    exec!(&mut *tx, "select id from orgs where id = $1 for update", p.0.org.id)?;
    let n = monitors(&mut tx, p.0.org.id).await?;
    q.check("checks", n + 1, "số bài kiểm tra")?;
    let id: Uuid = sqlx::query_scalar(
        "insert into checks(project_id, name, kind, target, spec_enc, interval_secs, timeout_ms, retries, retry_delay_ms) values ($1,$2,$3,$4,$5,$6,$7,$8,$9) returning id",
    )
    .bind(p.0.id)
    .bind(name(&b.name)?)
    .bind(b.spec.kind())
    .bind(b.spec.target())
    .bind(st.sealer.seal_json(&b.spec))
    .bind(b.interval_secs)
    .bind(b.timeout_ms)
    .bind(b.retries)
    .bind(b.retry_delay_ms)
    .fetch_one(&mut *tx)
    .await?;
    set_locations(&mut tx, id, &b.location_ids).await?;
    tx.commit().await?;
    p.audit(&st, "check.created", &b.name, json!({"kind": b.spec.kind(), "target": b.spec.target()})).await?;
    Ok(Json(json!({"id": id})))
}

async fn update(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<CheckBody>) -> Out {
    let q = p.0.quotas(&st).await?;
    validate(&st, p.0.org.id, &q, &b).await?;
    let mut tx = st.pg.begin().await?;
    let n = exec!(
        &mut *tx,
        "update checks set name=$3, kind=$4, target=$5, spec_enc=$6, interval_secs=$7, timeout_ms=$8, retries=$9, retry_delay_ms=$10, run_seq = run_seq + 1 where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, b.spec.kind(), b.spec.target(), st.sealer.seal_json(&b.spec), b.interval_secs, b.timeout_ms, b.retries, b.retry_delay_ms
    )?;
    if n == 0 {
        return Err(not_found());
    }
    set_locations(&mut tx, id, &b.location_ids).await?;
    tx.commit().await?;
    p.audit(&st, "check.updated", &b.name, json!({"target": b.spec.target()})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn detail(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let mut r = row!(
        &st.pg,
        "select id, name, kind, target, interval_secs, timeout_ms, retries, retry_delay_ms, enabled, created_at,
            coalesce((select jsonb_agg(jsonb_build_object('id', l.id, 'name', l.name, 'ok', cl.ok, 'last_at', cl.last_at, 'error', cl.error, 'duration_ms', cl.duration_ms,
                'cert_days_left', cl.cert_days_left, 'failing_since', cl.failing_since) order by l.name)
              from check_locations cl join locations l on l.id = cl.location_id where cl.check_id = checks.id), '[]') as locations
         from checks where id = $1 and project_id = $2",
        id, a.id
    )?
    .ok_or_else(not_found)?;
    let enc = scalar!(Vec<u8>, &st.pg, "select spec_enc from checks where id = $1", id)?.ok_or_else(not_found)?;
    let mut spec: Value = st.sealer.open_json(&enc)?;
    // Header và body có thể chứa token: chỉ người sửa được mới thấy.
    if a.role < Role::Editor {
        let hide = |r: &mut Value| {
            if let Some(o) = r.as_object_mut() {
                o.remove("headers");
                o.remove("body");
            }
        };
        hide(&mut spec);
        if let Some(steps) = spec["steps"].as_array_mut() {
            steps.iter_mut().for_each(hide);
        }
    }
    r["spec"] = spec;
    Ok(Json(r))
}

async fn remove(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if exec!(&st.pg, "delete from checks where id = $1 and project_id = $2", id, p.0.id)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "check.deleted", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn run_now(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if !st.allow_rate(format!("run:{id}"), 6) {
        return Err(bad("Mỗi bài kiểm tra chỉ chạy thủ công tối đa 6 lần mỗi phút"));
    }
    if exec!(&st.pg, "update checks set run_seq = run_seq + 1 where id = $1 and project_id = $2 and enabled", id, p.0.id)? == 0 {
        return Err(bad("Bài kiểm tra không tồn tại hoặc đang tạm dừng"));
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}

async fn set_enabled(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<Toggle>) -> Out {
    if exec!(&st.pg, "update checks set enabled = $3 where id = $1 and project_id = $2", id, p.0.id, b.enabled)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "check.enabled", id, json!({"enabled": b.enabled})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn history(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(r): Json<Range>) -> Out {
    r.check(92)?;
    Ok(Json(query::check_history(&st, a.id, id, r).await?))
}

async fn uptime(State(st): State<St>, Project(a, _): Project, Json(r): Json<Range>) -> Out {
    r.check(92)?;
    Ok(Json(Value::Array(query::uptime_all(&st, a.id, r).await?)))
}

// ---------- Vị trí ----------

async fn available(State(st): State<St>, Project(a, _): Project) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select id, name, region, org_id is not null as private, coalesce(last_seen > now() - interval '2 minutes', false) as online from locations where enabled and (org_id is null or org_id = $1) order by org_id nulls first, name",
        a.org.id
    )?)))
}

async fn org_locations(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    access::org(&st, &u, id, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select id, name, region, version, last_seen, coalesce(last_seen > now() - interval '2 minutes', false) as online, (select count(*) from check_locations c where c.location_id = l.id) as checks from locations l where org_id = $1 order by name",
        id
    )?)))
}

#[derive(Deserialize)]
struct LocationBody {
    name: String,
    #[serde(default)]
    region: String,
}

async fn create_location(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<LocationBody>) -> Out {
    let a = access::org(&st, &u, id, Role::Admin).await?;
    if a.org.kind != "client" {
        return Err(bad("Private location thuộc về tổ chức khách hàng"));
    }
    let n = scalar!(i64, &st.pg, "select count(*) from locations where org_id = $1", id)?.unwrap_or(0);
    quota::effective(&st, id).await?.check("private_locations", n + 1, "số private location")?;
    let t = crypto::token("vml_");
    let mut r = row!(&st.pg, "insert into locations(org_id, name, region, token_hash) values ($1,$2,$3,$4) returning id, name", id, name(&b.name)?, b.region.trim(), crypto::hash_token(&t))?.unwrap_or_default();
    r["token"] = json!(t);
    u.audit(&st, Some(id), "location.created", &b.name, json!({})).await?;
    Ok(Json(r))
}

async fn rename_location(State(st): State<St>, u: User, Path((id, loc)): Path<(Uuid, Uuid)>, Json(b): Json<LocationBody>) -> Out {
    access::org(&st, &u, id, Role::Admin).await?;
    if exec!(&st.pg, "update locations set name = $3, region = $4 where id = $1 and org_id = $2", loc, id, name(&b.name)?, b.region.trim())? == 0 {
        return Err(not_found());
    }
    Ok(Json(json!({"ok": true})))
}

async fn delete_location(State(st): State<St>, u: User, Path((id, loc)): Path<(Uuid, Uuid)>) -> Out {
    access::org(&st, &u, id, Role::Admin).await?;
    if exec!(&st.pg, "delete from locations where id = $1 and org_id = $2 and not exists (select 1 from check_locations where location_id = $1)", loc, id)? == 0 {
        return Err(bad("Vị trí không tồn tại hoặc còn bài kiểm tra đang dùng"));
    }
    u.audit(&st, Some(id), "location.deleted", loc, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Probe ----------

struct Location {
    id: Uuid,
    org: Option<Uuid>,
}

async fn probe_auth(st: &St, h: &HeaderMap) -> Result<Location> {
    let t = ingest::key_from(h).ok_or_else(unauthorized)?;
    let v = h.get("x-vm-version").and_then(|v| v.to_str().ok()).unwrap_or("");
    let r: Option<(Uuid, Option<Uuid>)> = sqlx::query_as("update locations set last_seen = now(), version = $2 where token_hash = $1 and enabled returning id, org_id")
        .bind(crypto::hash_token(&t))
        .bind(truncate(v, 40))
        .fetch_optional(&st.pg)
        .await?;
    let (id, org) = r.ok_or_else(unauthorized)?;
    Ok(Location { id, org })
}

async fn assignments(State(st): State<St>, h: HeaderMap) -> Result<Json<AssignmentList>> {
    let l = probe_auth(&st, &h).await?;
    let list: Vec<(Uuid, Vec<u8>, i32, i32, i32, i32, i64)> = sqlx::query_as(
        "select c.id, c.spec_enc, c.interval_secs, c.timeout_ms, c.retries, c.retry_delay_ms, c.run_seq
         from check_locations cl join checks c on c.id = cl.check_id join projects p on p.id = c.project_id join orgs o on o.id = p.org_id
         where cl.location_id = $1 and c.enabled and o.status = 'active'
           and exists (select 1 from subscriptions s where s.org_id = o.id and s.status = 'active' and (s.period_end is null or s.period_end > now()))",
    )
    .bind(l.id)
    .fetch_all(&st.pg)
    .await?;
    let mut out = vec![];
    for (check_id, enc, interval, timeout, retries, delay, run_seq) in list {
        out.push(Assignment {
            check_id,
            interval_secs: interval as u32,
            timeout_ms: timeout as u32,
            retries: retries as u8,
            retry_delay_ms: delay as u32,
            run_seq,
            spec: st.sealer.open_json(&enc)?,
        });
    }
    Ok(Json(AssignmentList { allow_private: l.org.is_some(), assignments: out }))
}

async fn results(State(st): State<St>, h: HeaderMap, Json(list): Json<Vec<CheckResult>>) -> Out {
    let l = probe_auth(&st, &h).await?;
    if list.len() > 1000 {
        return Err(bad("Tối đa 1000 kết quả mỗi lần"));
    }
    let ids: Vec<Uuid> = list.iter().map(|r| r.check_id).collect();
    // Probe chỉ được báo cáo cho các bài kiểm tra đã giao cho chính nó.
    let known: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "select c.id, c.project_id, p.org_id from check_locations cl join checks c on c.id = cl.check_id join projects p on p.id = c.project_id where cl.location_id = $1 and c.id = any($2)",
    )
    .bind(l.id)
    .bind(&ids)
    .fetch_all(&st.pg)
    .await?;
    let known: HashMap<Uuid, (Uuid, Uuid)> = known.into_iter().map(|(c, p, o)| (c, (p, o))).collect();
    let now = ingest::now_ms();
    let mut rows = vec![];
    let mut fresh = vec![];
    for r in list {
        let Some((project, org)) = known.get(&r.check_id) else { continue };
        if r.ts > now + 600_000 || r.ts < now - DAY || !r.duration_ms.is_finite() {
            continue;
        }
        let ret = quota::effective(&st, *org).await?.retention("check");
        let t = &r.timing;
        rows.push(json!({
            "project_id": project, "check_id": r.check_id, "location_id": l.id, "run_id": r.run_id, "ts": ingest::ts_str(r.ts), "ok": r.ok as u8,
            "duration_ms": r.duration_ms, "dns_ms": t.dns_ms, "connect_ms": t.connect_ms, "tls_ms": t.tls_ms, "ttfb_ms": t.ttfb_ms, "download_ms": t.download_ms,
            "status": r.status, "error": truncate(&r.error, 1000), "resolved_ip": truncate(&r.resolved_ip, 64), "attempts": r.attempts,
            "steps": serde_json::to_string(&r.steps).unwrap_or_default(), "expires": r.ts / 1000 + ret * 86400,
        }));
        fresh.push(r);
    }
    st.ch.insert("check_results", &rows).await.map_err(ingest::storage)?;
    fresh.sort_by_key(|r| r.ts);
    for r in &fresh {
        // Kết quả gửi lại hoặc đến muộn không được ghi đè trạng thái mới hơn.
        exec!(
            &st.pg,
            "update check_locations set last_at = to_timestamp($3::float8 / 1000), ok = $4, error = $5, duration_ms = $6, cert_days_left = $7,
                fail_count = case when $4 then 0 else fail_count + 1 end,
                failing_since = case when $4 then null else coalesce(failing_since, to_timestamp($3::float8 / 1000)) end
             where check_id = $1 and location_id = $2 and (last_at is null or last_at < to_timestamp($3::float8 / 1000))",
            r.check_id, l.id, r.ts, r.ok, truncate(&r.error, 500), r.duration_ms, r.cert_days_left.map(|d| d as i32)
        )?;
    }
    Ok(Json(json!({"accepted": rows.len()})))
}
