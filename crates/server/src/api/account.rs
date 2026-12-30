use super::name;
use crate::{
    access,
    auth::{ClientIp, User, COOKIE, SESSION_HOURS},
    crypto,
    error::{bad, not_found, Error, Out, Result},
    exec, notify, row, rows, scalar,
    state::St,
};
use axum::{
    extract::{Path, State},
    http::{header::SET_COOKIE, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/branding", get(branding))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/forgot", post(forgot))
        .route("/auth/set-password", post(set_password))
        .route("/me", get(me).patch(update_me))
        .route("/me/password", post(change_password))
        .route("/me/totp", post(totp_begin).delete(totp_disable))
        .route("/me/totp/confirm", post(totp_confirm))
        .route("/me/sessions", get(sessions).delete(revoke_sessions))
        .route("/me/tokens", get(tokens).post(create_token))
        .route("/me/tokens/{id}", delete(delete_token))
}

/// Thương hiệu theo tên miền, để trang đăng nhập của đại lý mang nhãn của họ.
async fn branding(State(st): State<St>, h: HeaderMap) -> Out {
    let host = h.get("host").and_then(|v| v.to_str().ok()).unwrap_or("").split(':').next().unwrap_or("").to_lowercase();
    let b = scalar!(Value, &st.pg, "select brand from orgs where custom_domain = $1 and kind = 'reseller' and status = 'active'", host)?;
    Ok(Json(b.unwrap_or(json!({}))))
}

#[derive(Deserialize)]
struct Login {
    email: String,
    password: String,
    #[serde(default)]
    code: String,
}

fn denied() -> Error {
    Error::Api(StatusCode::UNAUTHORIZED, "invalid_credentials", "Email hoặc mật khẩu không đúng".into())
}

fn too_many() -> Error {
    Error::Api(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Bạn thử quá nhiều lần, vui lòng đợi rồi thử lại".into())
}

#[derive(sqlx::FromRow)]
struct LoginRow {
    id: Uuid,
    password_hash: Option<String>,
    status: String,
    totp_enabled: bool,
    totp_secret: Option<Vec<u8>>,
    totp_last_step: i64,
    locked: bool,
}

async fn verify(hash: Option<String>, pw: String) -> Result<bool> {
    // Tài khoản không tồn tại vẫn phải băm để thời gian phản hồi không tiết lộ điều đó.
static DUMMY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| crypto::hash_password("khong-ton-tai").expect("argon2"));
    let ok = tokio::task::spawn_blocking(move || {
        let r = crypto::verify_password(&pw, hash.as_deref().unwrap_or(&DUMMY));
        r && hash.is_some()
    })
    .await
    .map_err(|e| Error::Internal(e.into()))?;
    Ok(ok)
}

async fn login(State(st): State<St>, ClientIp(ip): ClientIp, h: HeaderMap, Json(b): Json<Login>) -> Result<Response> {
    if !st.allow_rate(format!("login:{ip}"), 20) || b.password.len() > 1024 {
        return Err(too_many());
    }
    let u: Option<LoginRow> = sqlx::query_as(
        "select id, password_hash, status, totp_enabled, totp_secret, totp_last_step, coalesce(locked_until > now(), false) as locked
         from users where lower(email) = lower($1)",
    )
    .bind(b.email.trim())
    .fetch_optional(&st.pg)
    .await?;
    if u.as_ref().is_some_and(|u| u.locked) {
        return Err(too_many());
    }
    let ok = verify(u.as_ref().and_then(|u| u.password_hash.clone()), b.password).await?;
    let Some(u) = u else { return Err(denied()) };
    let fail = || async {
        exec!(
            &st.pg,
            "update users set failed_logins = failed_logins + 1, locked_until = case when failed_logins + 1 >= 10 then now() + interval '15 minutes' else locked_until end where id = $1",
            u.id
        )
    };
    if !ok || u.status != "active" {
        fail().await?;
        return Err(denied());
    }
    if u.totp_enabled {
        if b.code.is_empty() {
            return Ok(Json(json!({"mfa_required": true})).into_response());
        }
        let secret = st.sealer.open(u.totp_secret.as_deref().unwrap_or_default())?;
        let step = crypto::verify_totp(&secret, &b.code, Utc::now().timestamp(), u.totp_last_step);
        // Cập nhật có điều kiện để một mã không dùng được hai lần đồng thời.
        let used = match step {
            Some(s) => exec!(&st.pg, "update users set totp_last_step = $2 where id = $1 and totp_last_step < $2", u.id, s)? == 1,
            None => false,
        };
        if !used {
            fail().await?;
            return Err(Error::Api(StatusCode::UNAUTHORIZED, "invalid_code", "Mã xác thực không đúng".into()));
        }
    }
    exec!(&st.pg, "update users set failed_logins = 0, locked_until = null, last_login_at = now() where id = $1", u.id)?;
    let token = crypto::token("");
    let ua = h.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("");
    exec!(
        &st.pg,
        "insert into sessions(token_hash, user_id, ip, user_agent, expires_at) values ($1,$2,$3,$4, now() + make_interval(hours => $5))",
        crypto::hash_token(&token), u.id, &ip, vmonitor_common::text::truncate(ua, 300), SESSION_HOURS as i32
    )?;
    exec!(&st.pg, "insert into audit_logs(user_id, actor, ip, action) values ($1,$2,$3,'auth.login')", u.id, b.email.trim(), &ip)?;
    Ok(([(SET_COOKIE, set_cookie(&st, &token, SESSION_HOURS * 3600))], Json(json!({"ok": true}))).into_response())
}

fn set_cookie(st: &St, v: &str, max_age: i64) -> String {
    let secure = if st.cfg.secure_cookie() { "; Secure" } else { "" };
    format!("{COOKIE}={v}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

async fn logout(State(st): State<St>, u: User) -> Result<Response> {
    exec!(&st.pg, "delete from sessions where token_hash = $1", u.require_session()?)?;
    Ok(([(SET_COOKIE, set_cookie(&st, "", 0))], Json(json!({"ok": true}))).into_response())
}

/// Tạo liên kết đặt mật khẩu dùng một lần.
pub async fn password_link(st: &St, user: Uuid, hours: i32) -> Result<String> {
    let t = crypto::token("");
    exec!(&st.pg, "insert into password_links(token_hash, user_id, expires_at) values ($1,$2, now() + make_interval(hours => $3))", crypto::hash_token(&t), user, hours)?;
    Ok(format!("{}/#/set-password/{t}", st.cfg.public_url.trim_end_matches('/')))
}

#[derive(Deserialize)]
struct Forgot {
    email: String,
}

async fn forgot(State(st): State<St>, ClientIp(ip): ClientIp, Json(b): Json<Forgot>) -> Out {
    if !st.allow_rate(format!("forgot:{ip}"), 5) || !st.allow_rate(format!("forgot-to:{}", b.email.trim().to_lowercase()), 2) {
        return Err(too_many());
    }
    // Gửi nền để thời gian phản hồi không cho biết email có tồn tại hay không.
    tokio::spawn(async move {
        let r: Result<()> = async {
            let Some((id, email)) = sqlx::query_as::<_, (Uuid, String)>("select id, email from users where lower(email) = lower($1) and status = 'active'")
                .bind(b.email.trim())
                .fetch_optional(&st.pg)
                .await?
            else {
                return Ok(());
            };
            let link = password_link(&st, id, 1).await?;
            notify::send_mail(
                &st,
                &[email],
                "Đặt lại mật khẩu vMonitor",
                &format!("Bạn vừa yêu cầu đặt lại mật khẩu. Liên kết có hiệu lực trong 1 giờ:\n\n{link}\n\nNếu không phải bạn, hãy bỏ qua email này."),
            )
            .await?;
            Ok(())
        }
        .await;
        if let Err(e) = r {
            tracing::error!(error = e.message(), "gửi email đặt lại mật khẩu lỗi");
        }
    });
    Ok(Json(json!({"message": "Nếu email tồn tại, chúng tôi đã gửi liên kết đặt lại mật khẩu."})))
}

fn check_password(p: &str) -> Result<()> {
    if p.chars().count() < 10 || p.len() > 1024 {
        return Err(bad("Mật khẩu cần ít nhất 10 ký tự"));
    }
    Ok(())
}

pub async fn hash_password(p: String) -> Result<String> {
    check_password(&p)?;
    Ok(tokio::task::spawn_blocking(move || crypto::hash_password(&p)).await.map_err(|e| Error::Internal(e.into()))??)
}

#[derive(Deserialize)]
struct SetPassword {
    token: String,
    password: String,
}

async fn set_password(State(st): State<St>, ClientIp(ip): ClientIp, Json(b): Json<SetPassword>) -> Out {
    if !st.allow_rate(format!("setpw:{ip}"), 10) {
        return Err(too_many());
    }
    let h = hash_password(b.password).await?;
    let mut tx = st.pg.begin().await?;
    let user: Option<Uuid> = sqlx::query_scalar("delete from password_links where token_hash = $1 and expires_at > now() returning user_id")
        .bind(crypto::hash_token(&b.token))
        .fetch_optional(&mut *tx)
        .await?;
    let user = user.ok_or_else(|| bad("Liên kết không hợp lệ hoặc đã hết hạn"))?;
    exec!(&mut *tx, "update users set password_hash = $2, failed_logins = 0, locked_until = null where id = $1", user, h)?;
    exec!(&mut *tx, "delete from sessions where user_id = $1", user)?;
    exec!(&mut *tx, "delete from password_links where user_id = $1", user)?;
    exec!(&mut *tx, "insert into audit_logs(user_id, ip, action) values ($1,$2,'auth.password_reset')", user, &ip)?;
    tx.commit().await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn me(State(st): State<St>, u: User) -> Out {
    let orgs = rows!(
        &st.pg,
        "select o.id, o.name, o.kind, o.status, o.brand, m.role from memberships m join orgs o on o.id = m.org_id where m.user_id = $1 order by o.kind desc, o.name",
        u.id
    )?;
    // Dự án thấy được: theo vai trò tổ chức hoặc theo nhóm.
    let projects = rows!(
        &st.pg,
        "select p.id, p.name, p.org_id, o.name as org_name from projects p join orgs o on o.id = p.org_id
         where exists (select 1 from memberships m where m.org_id = o.id and m.user_id = $1 and m.role <> 'member')
            or exists (select 1 from group_grants g join group_members gm on gm.group_id = g.group_id where g.project_id = p.id and gm.user_id = $1)
         order by o.name, p.name",
        u.id
    )?;
    let totp = scalar!(bool, &st.pg, "select totp_enabled from users where id = $1", u.id)?.unwrap_or(false);
    let brand = scalar!(
        Value,
        &st.pg,
        "select r.brand from memberships m join orgs o on o.id = m.org_id join orgs r on r.id = coalesce(case when o.kind = 'reseller' then o.id end, o.parent_id)
         where m.user_id = $1 and r.kind = 'reseller' and r.brand <> '{}' limit 1",
        u.id
    )?;
    Ok(Json(json!({
        "id": u.id, "email": u.email, "name": u.name, "totp_enabled": totp, "orgs": orgs, "projects": projects, "brand": brand,
        "platform_role": access::platform_role(&st, &u).await?,
    })))
}

#[derive(Deserialize)]
struct UpdateMe {
    name: String,
}

async fn update_me(State(st): State<St>, u: User, Json(b): Json<UpdateMe>) -> Out {
    exec!(&st.pg, "update users set name = $2 where id = $1", u.id, name(&b.name)?)?;
    Ok(Json(json!({"ok": true})))
}

async fn confirm_password(st: &St, u: &User, pw: String) -> Result<()> {
    if !st.allow_rate(format!("confirm:{}", u.id), 10) {
        return Err(too_many());
    }
    let h = scalar!(Option<String>, &st.pg, "select password_hash from users where id = $1", u.id)?.flatten();
    if verify(h, pw).await? {
        Ok(())
    } else {
        Err(bad("Mật khẩu hiện tại không đúng"))
    }
}

#[derive(Deserialize)]
struct ChangePassword {
    current: String,
    password: String,
}

async fn change_password(State(st): State<St>, u: User, Json(b): Json<ChangePassword>) -> Out {
    let session = u.require_session()?.to_vec();
    confirm_password(&st, &u, b.current).await?;
    exec!(&st.pg, "update users set password_hash = $2 where id = $1", u.id, hash_password(b.password).await?)?;
    exec!(&st.pg, "delete from sessions where user_id = $1 and token_hash <> $2", u.id, session)?;
    u.audit(&st, None, "account.password_changed", "", json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Confirm {
    password: String,
}

async fn totp_begin(State(st): State<St>, u: User, Json(b): Json<Confirm>) -> Out {
    u.require_session()?;
    confirm_password(&st, &u, b.password).await?;
    let s = crypto::new_totp_secret();
    if exec!(&st.pg, "update users set totp_secret = $2, totp_last_step = 0 where id = $1 and not totp_enabled", u.id, st.sealer.seal(&s))? == 0 {
        return Err(bad("Xác thực hai lớp đã được bật"));
    }
    let b32 = crypto::base32(&s);
    Ok(Json(json!({"secret": b32, "uri": format!("otpauth://totp/vMonitor:{}?secret={b32}&issuer=vMonitor", u.email)})))
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

async fn totp_confirm(State(st): State<St>, u: User, Json(b): Json<Code>) -> Out {
    u.require_session()?;
    if !st.allow_rate(format!("totp:{}", u.id), 10) {
        return Err(too_many());
    }
    let s = scalar!(Option<Vec<u8>>, &st.pg, "select totp_secret from users where id = $1", u.id)?.flatten().ok_or_else(|| bad("Chưa khởi tạo xác thực hai lớp"))?;
    let step = crypto::verify_totp(&st.sealer.open(&s)?, &b.code, Utc::now().timestamp(), 0).ok_or_else(|| bad("Mã xác thực không đúng"))?;
    exec!(&st.pg, "update users set totp_enabled = true, totp_last_step = $2 where id = $1", u.id, step)?;
    u.audit(&st, None, "account.totp_enabled", "", json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn totp_disable(State(st): State<St>, u: User, Json(b): Json<Confirm>) -> Out {
    u.require_session()?;
    confirm_password(&st, &u, b.password).await?;
    exec!(&st.pg, "update users set totp_enabled = false, totp_secret = null where id = $1", u.id)?;
    u.audit(&st, None, "account.totp_disabled", "", json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn sessions(State(st): State<St>, u: User) -> Out {
    let cur = u.session.clone().unwrap_or_default();
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select ip, user_agent, created_at, expires_at, token_hash = $2 as current from sessions where user_id = $1 and expires_at > now() order by created_at desc",
        u.id, cur
    )?)))
}

/// Đăng xuất mọi phiên khác.
async fn revoke_sessions(State(st): State<St>, u: User) -> Out {
    let cur = u.require_session()?;
    let n = exec!(&st.pg, "delete from sessions where user_id = $1 and token_hash <> $2", u.id, cur)?;
    Ok(Json(json!({"revoked": n})))
}

async fn tokens(State(st): State<St>, u: User) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select t.id, t.name, t.prefix, t.scope, t.project_id, p.name as project, t.expires_at, t.last_used_at, t.created_at from api_tokens t left join projects p on p.id = t.project_id where t.user_id = $1 order by t.created_at desc",
        u.id
    )?)))
}

#[derive(Deserialize)]
struct NewToken {
    name: String,
    scope: String,
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
    /// Bỏ trống để token dùng được cho mọi dự án của người tạo.
    #[serde(default)]
    project_id: Option<Uuid>,
}

async fn create_token(State(st): State<St>, u: User, Json(b): Json<NewToken>) -> Out {
    u.require_session()?;
    if !matches!(b.scope.as_str(), "read" | "write") {
        return Err(bad("Quyền của token là read hoặc write"));
    }
    if let Some(p) = b.project_id {
        crate::access::project(&st, &u, p, crate::access::Role::Viewer).await?;
    }
    let t = crypto::token("vmt_");
    let r = row!(
        &st.pg,
        "insert into api_tokens(user_id, name, prefix, token_hash, scope, expires_at, project_id) values ($1,$2,$3,$4,$5,$6,$7) returning id, name, prefix, scope, expires_at, project_id",
        u.id, name(&b.name)?, crypto::token_hint(&t), crypto::hash_token(&t), &b.scope, b.expires_at, b.project_id
    )?;
    u.audit(&st, None, "account.token_created", &b.name, json!({"scope": b.scope, "project": b.project_id})).await?;
    // Token gốc chỉ trả về một lần này.
    let mut r = r.unwrap_or_default();
    r["token"] = json!(t);
    Ok(Json(r))
}

async fn delete_token(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    if exec!(&st.pg, "delete from api_tokens where id = $1 and user_id = $2", id, u.id)? == 0 {
        return Err(not_found());
    }
    u.audit(&st, None, "account.token_deleted", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}
