//! Chức năng của quản trị viên nền tảng.

use super::{name, Page};
use crate::{
    access::{platform, Role},
    auth::User,
    crypto,
    error::{bad, not_found, Out},
    exec, notify, row, rows,
    settings::{self, Billing, Sms, Smtp},
    state::St,
};
use axum::{
    extract::{Path, Query, State},
    routing::{get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/admin/overview", get(overview))
        .route("/admin/plans", get(plans).post(create_plan))
        .route("/admin/plans/{id}", patch(update_plan))
        .route("/admin/pending", get(pending))
        .route("/admin/invoices", get(invoices))
        .route("/admin/invoices/{id}/status", post(invoice_status))
        .route("/admin/users", get(users))
        .route("/admin/users/{id}/status", post(user_status))
        .route("/admin/locations", get(locations).post(create_location))
        .route("/admin/locations/{id}", patch(update_location).delete(delete_location))
        .route("/admin/audit", get(audit))
        .route("/admin/settings", get(get_settings))
        .route("/admin/settings/{key}", post(put_settings))
        .route("/admin/settings/smtp/test", post(test_smtp))
}

async fn overview(State(st): State<St>, u: User) -> Out {
    platform(&st, &u, Role::Viewer).await?;
    let mut r = row!(
        &st.pg,
        "select (select count(*) from orgs where kind = 'reseller') as resellers, (select count(*) from orgs where kind = 'client') as clients,
            (select count(*) from orgs where kind = 'client' and status = 'suspended') as suspended, (select count(*) from users) as users,
            (select count(*) from subscriptions where status = 'active') as active_subs, (select count(*) from subscriptions where status = 'pending') as pending_subs,
            (select coalesce(sum(round(coalesce(s.price_override, p.price_vnd) * (1 - coalesce(r.discount_percent, 0) / 100))), 0)::bigint from subscriptions s join plans p on p.id = s.plan_id
                join orgs o on o.id = s.org_id left join orgs r on r.id = o.parent_id and r.kind = 'reseller' where s.status = 'active') as mrr_vnd,
            (select coalesce(sum(total_vnd), 0)::bigint from invoices where status = 'unpaid') as unpaid_vnd,
            (select count(*) from invoices where status = 'unpaid' and due_at < now()) as overdue,
            (select count(*) from checks where enabled) as checks, (select count(*) from hosts where last_seen > now() - interval '5 minutes') as hosts,
            (select count(*) from incidents where status <> 'resolved') as open_incidents,
            (select count(*) from notifications where status = 'failed' and created_at > now() - interval '1 day') as failed_notifications,
            (select count(*) from notifications where status = 'queued') as queued_notifications"
    )?
    .unwrap_or_default();
    r["usage"] = Value::Array(rows!(&st.pg, "select day, kind, sum(amount)::bigint as amount from usage_daily where day > now()::date - 31 group by day, kind order by day")?);
    r["storage"] = match st
        .ch
        .query(
            "SELECT table, sum(rows) AS row_count, sum(bytes_on_disk) AS bytes FROM system.parts WHERE active AND database = currentDatabase() GROUP BY table ORDER BY sum(bytes_on_disk) DESC",
            &crate::ch::Params::new(),
        )
        .await
    {
        Ok(v) => Value::Array(v),
        Err(e) => {
            tracing::warn!(error = format!("{e:#}"), "không đọc được dung lượng ClickHouse");
            Value::Null
        }
    };
    r["top"] = Value::Array(rows!(
        &st.pg,
        "select o.id, o.name, u.kind, sum(u.amount)::bigint as amount from usage_daily u join orgs o on o.id = u.org_id
         where u.kind = 'log_bytes' and u.day >= date_trunc('month', now())::date group by o.id, u.kind order by amount desc limit 10"
    )?);
    Ok(Json(r))
}

async fn plans(State(st): State<St>, u: User) -> Out {
    platform(&st, &u, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select p.*, (select count(*) from subscriptions s where s.plan_id = p.id and s.status = 'active') as active_subs from plans p order by p.product, p.sort"
    )?)))
}

#[derive(Deserialize)]
struct PlanBody {
    product: String,
    code: String,
    name: String,
    price_vnd: Option<i64>,
    quotas: Value,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    recommended: bool,
    #[serde(default = "yes")]
    active: bool,
    #[serde(default)]
    sort: i32,
}
fn yes() -> bool {
    true
}

impl PlanBody {
    fn check(&self) -> crate::error::Result<()> {
        if self.price_vnd.is_some_and(|p| p < 0) {
            return Err(bad("Giá không được âm"));
        }
        if !self.quotas.as_object().is_some_and(|o| o.values().all(|v| v.as_i64().is_some_and(|n| n >= -1))) {
            return Err(bad("Hạn mức phải là object gồm các số nguyên từ -1"));
        }
        if self.code.is_empty() || !self.code.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(bad("Mã gói chỉ gồm chữ thường, số và dấu gạch ngang"));
        }
        Ok(())
    }
}

async fn create_plan(State(st): State<St>, u: User, Json(b): Json<PlanBody>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    b.check()?;
    let r = row!(
        &st.pg,
        "insert into plans(product, code, name, price_vnd, quotas, features, recommended, active, sort) values ($1,$2,$3,$4,$5,$6,$7,$8,$9) returning id",
        &b.product, &b.code, name(&b.name)?, b.price_vnd, &b.quotas, json!(b.features), b.recommended, b.active, b.sort
    )?;
    u.audit(&st, None, "plan.created", &b.code, json!({"price_vnd": b.price_vnd})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update_plan(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<PlanBody>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    b.check()?;
    let n = exec!(
        &st.pg,
        "update plans set product=$2, code=$3, name=$4, price_vnd=$5, quotas=$6, features=$7, recommended=$8, active=$9, sort=$10 where id = $1",
        id, &b.product, &b.code, name(&b.name)?, b.price_vnd, &b.quotas, json!(b.features), b.recommended, b.active, b.sort
    )?;
    if n == 0 {
        return Err(not_found());
    }
    st.quota_cache.clear();
    u.audit(&st, None, "plan.updated", &b.code, json!({"price_vnd": b.price_vnd, "quotas": b.quotas})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn pending(State(st): State<St>, u: User) -> Out {
    platform(&st, &u, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select s.id, s.org_id, o.name as org, r.name as reseller, p.name as plan, p.price_vnd, s.note, s.created_at
         from subscriptions s join orgs o on o.id = s.org_id join plans p on p.id = s.plan_id left join orgs r on r.id = o.parent_id and r.kind = 'reseller'
         where s.status = 'pending' order by s.created_at"
    )?)))
}

async fn invoices(State(st): State<St>, u: User, Query(p): Query<Page>) -> Out {
    platform(&st, &u, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select i.id, i.number, i.org_id, o.name as org, o.kind, i.status, i.total_vnd, i.created_at, i.due_at, i.paid_at, i.payment_ref, i.status = 'unpaid' and i.due_at < now() as overdue
         from invoices i join orgs o on o.id = i.org_id where i.number ilike $1 or o.name ilike $1 or i.status = $2 order by i.created_at desc limit 100 offset $3",
        p.like(), &p.q, p.off()
    )?)))
}

#[derive(Deserialize)]
struct InvoiceStatus {
    status: String,
    #[serde(default)]
    payment_ref: String,
}

async fn invoice_status(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<InvoiceStatus>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    if !matches!(b.status.as_str(), "paid" | "void") {
        return Err(bad("Chỉ chuyển sang đã thanh toán hoặc hủy"));
    }
    let r = row!(
        &st.pg,
        "update invoices set status = $2, payment_ref = $3, paid_at = case when $2 = 'paid' then now() end where id = $1 and status = 'unpaid' returning org_id, number",
        id, &b.status, b.payment_ref.trim()
    )?
    .ok_or_else(|| bad("Hóa đơn không tồn tại hoặc đã được xử lý"))?;
    u.audit(&st, r["org_id"].as_str().and_then(|s| s.parse().ok()), "invoice.status", r["number"].as_str().unwrap_or(""), json!({"status": b.status, "ref": b.payment_ref})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn users(State(st): State<St>, u: User, Query(p): Query<Page>) -> Out {
    platform(&st, &u, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select u.id, u.email, u.name, u.status, u.totp_enabled, u.last_login_at, u.created_at,
            (select string_agg(o.name || ' (' || m.role || ')', ', ') from memberships m join orgs o on o.id = m.org_id where m.user_id = u.id) as orgs
         from users u where u.email ilike $1 or u.name ilike $1 order by u.created_at desc limit 100 offset $2",
        p.like(), p.off()
    )?)))
}

#[derive(Deserialize)]
struct Status {
    status: String,
}

async fn user_status(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<Status>) -> Out {
    let role = platform(&st, &u, Role::Admin).await?;
    if id == u.id {
        return Err(bad("Không thể tự khóa tài khoản của mình"));
    }
    // Admin nền tảng không khóa được owner nền tảng.
    if role < Role::Owner {
        let owner = crate::scalar!(bool, &st.pg, "select exists(select 1 from memberships m join orgs o on o.id = m.org_id where o.kind = 'platform' and m.role = 'owner' and m.user_id = $1)", id)?;
        if owner == Some(true) {
            return Err(crate::error::forbidden("Không thể thay đổi owner nền tảng"));
        }
    }
    if exec!(&st.pg, "update users set status = $2 where id = $1", id, &b.status)? == 0 {
        return Err(not_found());
    }
    if b.status != "active" {
        exec!(&st.pg, "delete from sessions where user_id = $1", id)?;
    }
    u.audit(&st, None, "user.status", id, json!({"status": b.status})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn locations(State(st): State<St>, u: User) -> Out {
    platform(&st, &u, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select l.id, l.name, l.region, l.enabled, l.version, l.last_seen, o.name as org, (select count(*) from check_locations c where c.location_id = l.id) as checks,
                coalesce(l.last_seen > now() - interval '2 minutes', false) as online
         from locations l left join orgs o on o.id = l.org_id order by l.org_id nulls first, l.name"
    )?)))
}

#[derive(Deserialize)]
struct NewLocation {
    name: String,
    #[serde(default)]
    region: String,
}

async fn create_location(State(st): State<St>, u: User, Json(b): Json<NewLocation>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    let t = crypto::token("vml_");
    let mut r = row!(&st.pg, "insert into locations(name, region, token_hash) values ($1,$2,$3) returning id, name", name(&b.name)?, b.region.trim(), crypto::hash_token(&t))?.unwrap_or_default();
    r["token"] = json!(t);
    u.audit(&st, None, "location.created", &b.name, json!({})).await?;
    Ok(Json(r))
}

#[derive(Deserialize)]
struct UpdateLocation {
    name: String,
    #[serde(default)]
    region: String,
    enabled: bool,
}

async fn update_location(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<UpdateLocation>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    if exec!(&st.pg, "update locations set name = $2, region = $3, enabled = $4 where id = $1 and org_id is null", id, name(&b.name)?, b.region.trim(), b.enabled)? == 0 {
        return Err(not_found());
    }
    u.audit(&st, None, "location.updated", &b.name, json!({"enabled": b.enabled})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_location(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    if exec!(&st.pg, "delete from locations where id = $1 and org_id is null and not exists (select 1 from check_locations where location_id = $1)", id)? == 0 {
        return Err(bad("Vị trí không tồn tại hoặc còn bài kiểm tra đang dùng"));
    }
    u.audit(&st, None, "location.deleted", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn audit(State(st): State<St>, u: User, Query(p): Query<Page>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select a.id, a.at, o.name as org, a.actor, a.ip, a.action, a.target, a.detail from audit_logs a left join orgs o on o.id = a.org_id
         where a.action ilike $1 or a.actor ilike $1 or a.target ilike $1 or o.name ilike $1 order by a.id desc limit 100 offset $2",
        p.like(), p.off()
    )?)))
}

const KEEP: &str = "********";

async fn get_settings(State(st): State<St>, u: User) -> Out {
    platform(&st, &u, Role::Admin).await?;
    let mut smtp: Smtp = settings::load(&st, "smtp").await?;
    if !smtp.password.is_empty() {
        smtp.password = KEEP.into();
    }
    let mut sms: Sms = settings::load(&st, "sms").await?;
    // Header và body của cổng SMS chứa khóa API nên chỉ cho biết đã cấu hình.
    sms.headers.values_mut().for_each(|v| *v = KEEP.into());
    let body_set = !sms.body.is_empty();
    sms.body = if body_set { KEEP.into() } else { String::new() };
    let billing: Billing = settings::load(&st, "billing").await?;
    Ok(Json(json!({"smtp": smtp, "sms": sms, "billing": billing})))
}

async fn put_settings(State(st): State<St>, u: User, Path(key): Path<String>, Json(b): Json<Value>) -> Out {
    platform(&st, &u, Role::Admin).await?;
    let parse = |e: serde_json::Error| bad(format!("Cấu hình không hợp lệ: {e}"));
    match key.as_str() {
        "smtp" => {
            let mut v: Smtp = serde_json::from_value(b).map_err(parse)?;
            if v.password == KEEP {
                let old: Smtp = settings::load(&st, "smtp").await?;
                if old.host != v.host {
                    return Err(bad("Đổi máy chủ SMTP cần nhập lại mật khẩu"));
                }
                v.password = old.password;
            }
            settings::save(&st, "smtp", &v).await?;
        }
        "sms" => {
            let mut v: Sms = serde_json::from_value(b).map_err(parse)?;
            let old: Sms = settings::load(&st, "sms").await?;
            let kept = v.body == KEEP || v.headers.values().any(|x| x == KEEP);
            if kept && old.url != v.url {
                return Err(bad("Đổi URL cổng SMS cần nhập lại header và body"));
            }
            if v.body == KEEP {
                v.body = old.body.clone();
            }
            for (k, x) in v.headers.iter_mut().filter(|(_, x)| *x == KEEP) {
                *x = old.headers.get(k).cloned().unwrap_or_default();
            }
            settings::save(&st, "sms", &v).await?;
        }
        "billing" => {
            let v: Billing = serde_json::from_value(b).map_err(parse)?;
            if !(0.0..=100.0).contains(&v.vat_percent) || !(0..=365).contains(&v.due_days) {
                return Err(bad("VAT từ 0 đến 100%, hạn thanh toán từ 0 đến 365 ngày"));
            }
            settings::save(&st, "billing", &v).await?;
        }
        _ => return Err(not_found()),
    }
    u.audit(&st, None, "settings.updated", &key, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn test_smtp(State(st): State<St>, u: User) -> Out {
    platform(&st, &u, Role::Admin).await?;
    notify::send_mail(&st, std::slice::from_ref(&u.email), "vMonitor: kiểm tra SMTP", "Máy chủ SMTP đã cấu hình đúng.")
        .await
        .map_err(|e| bad(format!("Gửi thử thất bại: {e:#}")))?;
    Ok(Json(json!({"ok": true})))
}
