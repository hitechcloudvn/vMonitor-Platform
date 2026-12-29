//! Tổ chức, thành viên, nhóm, dự án, đăng ký gói và hóa đơn.

use super::{account::password_link, email, name, Page};
use crate::{
    access::{self, manage_child, org, platform_role, Role},
    auth::User,
    billing,
    error::{bad, conflict, forbidden, not_found, Out, Result},
    exec, ingest, notify, quota, row, rows, scalar,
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
        .route("/orgs", get(list).post(create))
        .route("/orgs/{id}", get(detail).patch(update))
        .route("/orgs/{id}/status", post(set_status))
        .route("/orgs/{id}/brand", post(set_brand))
        .route("/orgs/{id}/members", get(members).post(add_member))
        .route("/orgs/{id}/members/{user}", patch(update_member).delete(remove_member))
        .route("/orgs/{id}/groups", get(groups).post(create_group))
        .route("/orgs/{id}/groups/{group}", patch(update_group).delete(delete_group))
        .route("/orgs/{id}/projects", get(projects).post(create_project))
        .route("/projects/{pid}/settings", get(project_detail).patch(update_project).delete(delete_project))
        .route("/orgs/{id}/usage", get(usage))
        .route("/orgs/{id}/audit", get(audit))
        .route("/orgs/{id}/subscriptions", get(subscriptions).post(order))
        .route("/orgs/{id}/subscriptions/{sub}/activate", post(activate))
        .route("/orgs/{id}/subscriptions/{sub}/status", post(sub_status))
        .route("/orgs/{id}/subscriptions/{sub}/auto-renew", post(auto_renew))
        .route("/orgs/{id}/invoices", get(invoices))
        .route("/orgs/{id}/invoices/{inv}", get(invoice))
        .route("/orgs/{id}/prices", get(prices).post(set_price))
        .route("/orgs/{id}/reseller-stats", get(reseller_stats))
}

#[derive(Deserialize)]
struct ListQ {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    parent: Option<Uuid>,
    #[serde(flatten)]
    page: PageStr,
}

// serde_urlencoded + flatten chỉ đọc được số dưới dạng chuỗi.
#[derive(Deserialize)]
struct PageStr {
    #[serde(default)]
    q: String,
    #[serde(default)]
    offset: String,
}

async fn list(State(st): State<St>, u: User, Query(q): Query<ListQ>) -> Out {
    let page = Page { q: q.page.q.clone(), offset: q.page.offset.parse().unwrap_or(0) };
    let all = platform_role(&st, &u).await? >= Some(Role::Viewer);
    let r = rows!(
        &st.pg,
        "select o.id, o.name, o.kind, o.slug, o.status, o.parent_id, r.name as parent_name, o.contact_email, o.created_at, o.discount_percent, o.external_ref,
            (select count(*) from orgs c where c.parent_id = o.id) as children,
            (select count(*) from projects p where p.org_id = o.id) as projects,
            (select string_agg(pl.name, ', ') from subscriptions s join plans pl on pl.id = s.plan_id where s.org_id = o.id and s.status = 'active') as plans,
            (select count(*) from subscriptions s where s.org_id = o.id and s.status = 'pending') as pending
         from orgs o left join orgs r on r.id = o.parent_id
         where o.kind <> 'platform' and ($1 = '' or o.kind = $1) and ($2::uuid is null or o.parent_id = $2)
           and (o.name ilike $3 or o.slug ilike $3 or o.contact_email ilike $3 or o.external_ref ilike $3)
           and ($4 or o.parent_id in (select m.org_id from memberships m join orgs mo on mo.id = m.org_id where m.user_id = $5 and mo.kind = 'reseller' and mo.status = 'active' and m.role <> 'member'))
         order by o.created_at desc limit 100 offset $6",
        &q.kind, q.parent, page.like(), all, u.id, page.off()
    )?;
    Ok(Json(Value::Array(r)))
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        let c = match c {
            'à'..='å' | 'ă' | 'ạ' | 'ả' | 'ấ'..='ặ' => 'a',
            'è'..='ë' | 'ẹ'..='ệ' => 'e',
            'ì'..='ï' | 'ĩ' | 'ỉ' | 'ị' => 'i',
            'ò'..='ö' | 'ơ' | 'ọ'..='ợ' => 'o',
            'ù'..='ü' | 'ũ' | 'ư' | 'ụ'..='ự' => 'u',
            'ý' | 'ỳ'..='ỹ' => 'y',
            'đ' => 'd',
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        };
        if c != '-' || !out.ends_with('-') {
            out.push(c);
        }
    }
    let s: String = out.trim_matches('-').chars().take(40).collect();
    if s.is_empty() { "org".into() } else { s }
}

#[derive(Deserialize)]
struct NewOrg {
    name: String,
    kind: String,
    #[serde(default)]
    parent_id: Option<Uuid>,
    owner_email: String,
    #[serde(default)]
    owner_name: String,
    #[serde(default)]
    contact_phone: String,
    #[serde(default)]
    tax_code: String,
    #[serde(default)]
    external_ref: String,
}

/// Quản trị viên tạo đại lý và khách trực tiếp; đại lý tạo khách của mình.
async fn create(State(st): State<St>, u: User, Json(b): Json<NewOrg>) -> Out {
    let is_platform = platform_role(&st, &u).await? >= Some(Role::Admin);
    let platform_id = scalar!(Uuid, &st.pg, "select id from orgs where kind = 'platform'")?.ok_or_else(|| bad("Chưa khởi tạo nền tảng"))?;
    let parent = match (b.kind.as_str(), b.parent_id) {
        ("reseller", _) if is_platform => platform_id,
        ("client", None) if is_platform => platform_id,
        ("client", Some(p)) => {
            let a = org(&st, &u, p, Role::Admin).await?;
            if a.org.kind != "reseller" || a.org.status != "active" {
                return Err(bad("Tổ chức cha phải là đại lý đang hoạt động"));
            }
            p
        }
        ("reseller" | "client", _) => return Err(forbidden("Bạn không có quyền tạo tổ chức này")),
        _ => return Err(bad("Loại tổ chức không hợp lệ")),
    };
    let (name, mail) = (name(&b.name)?, email(&b.owner_email)?);
    let mut tx = st.pg.begin().await?;
    let slug = format!("{}-{}", slugify(&name), &Uuid::new_v4().simple().to_string()[..6]);
    let id: Uuid = sqlx::query_scalar(
        "insert into orgs(parent_id, kind, name, slug, contact_email, contact_phone, tax_code, external_ref) values ($1,$2,$3,$4,$5,$6,$7,$8) returning id",
    )
    .bind(parent)
    .bind(&b.kind)
    .bind(&name)
    .bind(slug)
    .bind(&mail)
    .bind(b.contact_phone.trim())
    .bind(b.tax_code.trim())
    .bind(b.external_ref.trim())
    .fetch_one(&mut *tx)
    .await?;
    let (user, is_new) = ensure_user(&mut tx, &mail, &b.owner_name).await?;
    exec!(&mut *tx, "insert into memberships(org_id, user_id, role) values ($1,$2,'owner')", id, user)?;
    if b.kind == "client" {
        exec!(&mut *tx, "insert into projects(org_id, name, description) values ($1,'Mặc định','Dự án tạo tự động')", id)?;
    }
    tx.commit().await?;
    u.audit(&st, Some(id), "org.created", &name, json!({"kind": b.kind, "owner": mail})).await?;
    let link = invite(&st, user, is_new, &mail, &name).await?;
    Ok(Json(json!({"id": id, "invite_link": link})))
}

async fn ensure_user(tx: &mut sqlx::PgConnection, mail: &str, name: &str) -> Result<(Uuid, bool)> {
    let new: Option<Uuid> = sqlx::query_scalar("insert into users(email, name) values ($1,$2) on conflict (lower(email)) do nothing returning id")
        .bind(mail)
        .bind(name.trim())
        .fetch_optional(&mut *tx)
        .await?;
    match new {
        Some(id) => Ok((id, true)),
        None => Ok((sqlx::query_scalar("select id from users where lower(email) = lower($1)").bind(mail).fetch_one(&mut *tx).await?, false)),
    }
}

/// Chỉ tài khoản vừa tạo mới có liên kết đặt mật khẩu; tài khoản có sẵn không được lộ liên kết cho người mời.
async fn invite(st: &St, user: Uuid, is_new: bool, mail: &str, org: &str) -> Result<Option<String>> {
    let link = if is_new { Some(password_link(st, user, 72).await?) } else { None };
    let text = match &link {
        Some(l) => format!("Bạn được mời vào {org} trên vMonitor Platform.\n\nĐặt mật khẩu trong vòng 72 giờ:\n{l}"),
        None => format!("Tài khoản của bạn vừa được thêm vào {org} trên vMonitor Platform.\n\nĐăng nhập: {}", st.cfg.public_url),
    };
    let (st, mail, org) = (st.clone(), mail.to_string(), org.to_string());
    tokio::spawn(async move {
        if let Err(e) = notify::send_mail(&st, &[mail], &format!("Lời mời tham gia {}", org.replace(['\r', '\n'], " ")), &text).await {
            tracing::warn!(error = format!("{e:#}"), "không gửi được email mời");
        }
    });
    Ok(link)
}

async fn detail(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    let a = org(&st, &u, id, Role::Member).await?;
    let mut r = row!(
        &st.pg,
        "select o.id, o.name, o.kind, o.slug, o.status, o.parent_id, r.name as parent_name, o.contact_email, o.contact_phone, o.tax_code, o.address, o.external_ref,
                o.brand, o.custom_domain, o.discount_percent, o.created_at from orgs o left join orgs r on r.id = o.parent_id where o.id = $1",
        id
    )?
    .ok_or_else(not_found)?;
    r["role"] = json!(a.role);
    r["support"] = json!(a.support);
    r["can_manage"] = json!(manage_child(&st, &u, id).await.is_ok());
    if a.support {
        u.audit(&st, Some(id), "org.support_access", &a.org.name, json!({})).await?;
    }
    Ok(Json(r))
}

#[derive(Deserialize)]
struct UpdateOrg {
    name: String,
    #[serde(default)]
    contact_email: String,
    #[serde(default)]
    contact_phone: String,
    #[serde(default)]
    tax_code: String,
    #[serde(default)]
    address: String,
    /// Chỉ quản trị viên nền tảng đổi được chiết khấu.
    #[serde(default)]
    discount_percent: Option<f64>,
}

async fn update(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<UpdateOrg>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    if let Some(d) = b.discount_percent {
        if platform_role(&st, &u).await? < Some(Role::Admin) || a.org.kind != "reseller" {
            return Err(forbidden("Chỉ quản trị viên nền tảng đổi được chiết khấu đại lý"));
        }
        exec!(&st.pg, "update orgs set discount_percent = $2::float8::numeric where id = $1", id, d)?;
    }
    exec!(
        &st.pg,
        "update orgs set name = $2, contact_email = $3, contact_phone = $4, tax_code = $5, address = $6 where id = $1",
        id, name(&b.name)?, b.contact_email.trim(), b.contact_phone.trim(), b.tax_code.trim(), b.address.trim()
    )?;
    u.audit(&st, Some(id), "org.updated", &b.name, json!({"discount_percent": b.discount_percent})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Status {
    status: String,
}

async fn set_status(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<Status>) -> Out {
    manage_child(&st, &u, id).await?;
    exec!(&st.pg, "update orgs set status = $2 where id = $1", id, &b.status)?;
    st.ingest_cache.clear();
    u.audit(&st, Some(id), "org.status", id, json!({"status": b.status})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Brand {
    #[serde(default)]
    name: String,
    #[serde(default)]
    logo_url: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    support_email: String,
    #[serde(default)]
    custom_domain: String,
}

async fn set_brand(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<Brand>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    if a.org.kind != "reseller" {
        return Err(bad("Chỉ đại lý có thương hiệu riêng"));
    }
    if !b.color.is_empty() && !(b.color.len() == 7 && b.color.starts_with('#') && b.color[1..].chars().all(|c| c.is_ascii_hexdigit())) {
        return Err(bad("Màu phải có dạng #rrggbb"));
    }
    if !b.logo_url.is_empty() && !b.logo_url.starts_with("https://") {
        return Err(bad("Logo phải là liên kết https://"));
    }
    let d = b.custom_domain.trim().to_lowercase();
    if !d.is_empty() && (!d.contains('.') || !d.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))) {
        return Err(bad("Tên miền không hợp lệ"));
    }
    let brand = json!({"name": b.name.trim(), "logo_url": b.logo_url, "color": b.color, "support_email": b.support_email.trim()});
    exec!(&st.pg, "update orgs set brand = $2, custom_domain = nullif($3, '') where id = $1", id, brand, &d)?;
    u.audit(&st, Some(id), "org.brand", &d, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Thành viên ----------

async fn members(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    org(&st, &u, id, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select u.id, u.email, u.name, m.role, u.status, u.totp_enabled, u.last_login_at, m.created_at from memberships m join users u on u.id = m.user_id where m.org_id = $1 order by u.email",
        id
    )?)))
}

#[derive(Deserialize)]
struct NewMember {
    email: String,
    #[serde(default)]
    name: String,
    role: String,
}

/// Không ai cấp được vai trò cao hơn vai trò của mình.
fn grantable(actor: Role, role: &str) -> Result<Role> {
    let r = Role::parse(role).ok_or_else(|| bad("Vai trò không hợp lệ"))?;
    if r > actor {
        return Err(forbidden("Không thể cấp vai trò cao hơn vai trò của bạn"));
    }
    Ok(r)
}

async fn add_member(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<NewMember>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    let role = grantable(a.role, &b.role)?;
    let mail = email(&b.email)?;
    if a.org.kind == "client" {
        let n = scalar!(i64, &st.pg, "select count(*) from memberships where org_id = $1", id)?.unwrap_or(0);
        quota::effective(&st, id).await?.check("users", n + 1, "tài khoản vận hành")?;
    }
    let mut tx = st.pg.begin().await?;
    let (user, is_new) = ensure_user(&mut tx, &mail, &b.name).await?;
    if exec!(&mut *tx, "insert into memberships(org_id, user_id, role) values ($1,$2,$3) on conflict do nothing", id, user, role.as_str())? == 0 {
        return Err(conflict("Người dùng đã là thành viên"));
    }
    tx.commit().await?;
    u.audit(&st, Some(id), "member.added", &mail, json!({"role": role})).await?;
    let link = invite(&st, user, is_new, &mail, &a.org.name).await?;
    Ok(Json(json!({"id": user, "invite_link": link})))
}

/// Người thao tác phải có vai trò không thấp hơn người bị thao tác.
async fn target_role(st: &St, actor: Role, org: Uuid, user: Uuid) -> Result<Role> {
    let cur = scalar!(String, &st.pg, "select role from memberships where org_id = $1 and user_id = $2", org, user)?.ok_or_else(not_found)?;
    let cur = Role::parse(&cur).unwrap_or(Role::Member);
    if cur > actor {
        return Err(forbidden("Không thể thay đổi thành viên có vai trò cao hơn bạn"));
    }
    Ok(cur)
}

#[derive(Deserialize)]
struct RoleBody {
    role: String,
}

/// Khóa các dòng owner để hai yêu cầu đồng thời không cùng xóa hết owner.
async fn keep_owner(tx: &mut sqlx::PgConnection, org: Uuid) -> Result<()> {
    let left: Vec<Uuid> = sqlx::query_scalar("select user_id from memberships where org_id = $1 and role = 'owner'").bind(org).fetch_all(&mut *tx).await?;
    if left.is_empty() {
        return Err(bad("Tổ chức phải còn ít nhất một owner"));
    }
    Ok(())
}

async fn update_member(State(st): State<St>, u: User, Path((id, user)): Path<(Uuid, Uuid)>, Json(b): Json<RoleBody>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    let role = grantable(a.role, &b.role)?;
    target_role(&st, a.role, id, user).await?;
    let mut tx = st.pg.begin().await?;
    exec!(&mut *tx, "select id from orgs where id = $1 for update", id)?;
    exec!(&mut *tx, "update memberships set role = $3 where org_id = $1 and user_id = $2", id, user, role.as_str())?;
    keep_owner(&mut tx, id).await?;
    tx.commit().await?;
    u.audit(&st, Some(id), "member.role", user, json!({"role": role})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn remove_member(State(st): State<St>, u: User, Path((id, user)): Path<(Uuid, Uuid)>) -> Out {
    // Thành viên luôn tự rời được tổ chức.
    if user != u.id {
        let a = org(&st, &u, id, Role::Admin).await?;
        target_role(&st, a.role, id, user).await?;
    }
    let mut tx = st.pg.begin().await?;
    exec!(&mut *tx, "select id from orgs where id = $1 for update", id)?;
    if exec!(&mut *tx, "delete from memberships where org_id = $1 and user_id = $2", id, user)? == 0 {
        return Err(not_found());
    }
    exec!(&mut *tx, "delete from group_members where user_id = $2 and group_id in (select id from groups where org_id = $1)", id, user)?;
    keep_owner(&mut tx, id).await?;
    tx.commit().await?;
    u.audit(&st, Some(id), "member.removed", user, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Nhóm ----------

async fn groups(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    org(&st, &u, id, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select g.id, g.name,
            coalesce((select jsonb_agg(jsonb_build_object('id', u.id, 'email', u.email)) from group_members m join users u on u.id = m.user_id where m.group_id = g.id), '[]') as members,
            coalesce((select jsonb_agg(jsonb_build_object('project_id', p.id, 'project', p.name, 'role', gg.role)) from group_grants gg join projects p on p.id = gg.project_id where gg.group_id = g.id), '[]') as grants
         from groups g where g.org_id = $1 order by g.name",
        id
    )?)))
}

#[derive(Deserialize)]
struct GroupBody {
    name: String,
    #[serde(default)]
    members: Vec<Uuid>,
    #[serde(default)]
    grants: Vec<Grant>,
}

#[derive(Deserialize)]
struct Grant {
    project_id: Uuid,
    role: String,
}

async fn save_group(st: &St, org_id: Uuid, group: Uuid, b: &GroupBody) -> Result<()> {
    let mut tx = st.pg.begin().await?;
    exec!(&mut *tx, "delete from group_members where group_id = $1", group)?;
    exec!(&mut *tx, "delete from group_grants where group_id = $1", group)?;
    // Chỉ nhận thành viên và dự án thuộc đúng tổ chức này.
    let m = exec!(
        &mut *tx,
        "insert into group_members(group_id, user_id) select $1, user_id from memberships where org_id = $2 and user_id = any($3)",
        group, org_id, &b.members
    )?;
    if m as usize != b.members.len() {
        return Err(bad("Có người dùng không phải thành viên của tổ chức"));
    }
    for g in &b.grants {
        if exec!(&mut *tx, "insert into group_grants(group_id, project_id, role) select $1, id, $3 from projects where id = $2 and org_id = $4", group, g.project_id, &g.role, org_id)? == 0 {
            return Err(bad("Dự án không thuộc tổ chức"));
        }
    }
    tx.commit().await?;
    Ok(())
}

async fn create_group(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<GroupBody>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    quota::effective(&st, id).await?.require("iam_groups", "phân quyền theo nhóm")?;
    let g = scalar!(Uuid, &st.pg, "insert into groups(org_id, name) values ($1,$2) returning id", id, name(&b.name)?)?.ok_or_else(not_found)?;
    if let Err(e) = save_group(&st, id, g, &b).await {
        exec!(&st.pg, "delete from groups where id = $1", g)?;
        return Err(e);
    }
    u.audit(&st, Some(id), "group.created", &b.name, json!({})).await?;
    Ok(Json(json!({"id": g})))
}

async fn update_group(State(st): State<St>, u: User, Path((id, g)): Path<(Uuid, Uuid)>, Json(b): Json<GroupBody>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    quota::effective(&st, id).await?.require("iam_groups", "phân quyền theo nhóm")?;
    if exec!(&st.pg, "update groups set name = $3 where id = $2 and org_id = $1", id, g, name(&b.name)?)? == 0 {
        return Err(not_found());
    }
    save_group(&st, id, g, &b).await?;
    u.audit(&st, Some(id), "group.updated", &b.name, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_group(State(st): State<St>, u: User, Path((id, g)): Path<(Uuid, Uuid)>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    if exec!(&st.pg, "delete from groups where id = $2 and org_id = $1", id, g)? == 0 {
        return Err(not_found());
    }
    u.audit(&st, Some(id), "group.deleted", g, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Dự án ----------

async fn projects(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    org(&st, &u, id, Role::Viewer).await?;
    Ok(Json(Value::Array(rows!(&st.pg, "select id, name, description, created_at from projects where org_id = $1 order by name", id)?)))
}

#[derive(Deserialize)]
struct ProjectBody {
    name: String,
    #[serde(default)]
    description: String,
}

async fn create_project(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<ProjectBody>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    if a.org.kind != "client" {
        return Err(bad("Chỉ tổ chức khách hàng có dự án"));
    }
    if scalar!(i64, &st.pg, "select count(*) from projects where org_id = $1", id)?.unwrap_or(0) >= 100 {
        return Err(bad("Tối đa 100 dự án mỗi tổ chức"));
    }
    let r = row!(&st.pg, "insert into projects(org_id, name, description) values ($1,$2,$3) returning id, name", id, name(&b.name)?, b.description.trim())?;
    u.audit(&st, Some(id), "project.created", &b.name, json!({})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn project_detail(State(st): State<St>, access::Project(a, _): access::Project) -> Out {
    let mut r = row!(&st.pg, "select p.id, p.name, p.description, p.org_id, o.name as org_name, o.status as org_status from projects p join orgs o on o.id = p.org_id where p.id = $1", a.id)?.ok_or_else(not_found)?;
    r["role"] = json!(a.role);
    r["quotas"] = Value::Object(a.quotas(&st).await?.0);
    Ok(Json(r))
}

async fn update_project(State(st): State<St>, p: access::Project, Json(b): Json<ProjectBody>) -> Out {
    p.require(Role::Admin)?;
    exec!(&st.pg, "update projects set name = $2, description = $3 where id = $1", p.0.id, name(&b.name)?, b.description.trim())?;
    p.audit(&st, "project.updated", &b.name, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_project(State(st): State<St>, p: access::Project) -> Out {
    // Xóa dự án là việc của quản trị tổ chức, quyền admin theo nhóm không đủ.
    org(&st, &p.1, p.0.org.id, Role::Admin).await?;
    exec!(&st.pg, "delete from projects where id = $1", p.0.id)?;
    st.ingest_cache.clear();
    for t in ["metrics", "logs", "spans", "errors", "rum", "check_results"] {
        st.ch.exec(&format!("DELETE FROM {t} WHERE project_id = {{p:UUID}}"), &crate::ch::Params::new().set("p", p.0.id)).await?;
    }
    p.audit(&st, "project.deleted", p.0.id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Hạn mức và sử dụng ----------

async fn usage(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    org(&st, &u, id, Role::Viewer).await?;
    let q = quota::effective(&st, id).await?;
    let used = row!(
        &st.pg,
        "select (select count(*) from checks c join projects p on p.id = c.project_id where p.org_id = $1) as checks,
                (select count(*) from hosts h join projects p on p.id = h.project_id where p.org_id = $1 and h.last_seen > now() - interval '24 hours') as hosts,
                (select count(*) from metric_catalog h join projects p on p.id = h.project_id where p.org_id = $1 and h.last_seen > now() - interval '7 days') as metrics,
                (select count(*) from log_sources h join projects p on p.id = h.project_id where p.org_id = $1 and h.last_seen > now() - interval '7 days') as log_sources,
                (select count(*) from alert_rules h join projects p on p.id = h.project_id where p.org_id = $1) as alert_rules,
                (select count(*) from memberships where org_id = $1) as users,
                (select count(*) from locations where org_id = $1) as private_locations",
        id
    )?
    .unwrap_or_default();
    let daily = rows!(
        &st.pg,
        "select day, kind, sum(amount)::bigint as amount from usage_daily where org_id = $1 and day > now()::date - 31 group by day, kind order by day",
        id
    )?;
    let mut month = json!({});
    for k in ["log_bytes", "spans", "rum_events", "samples"] {
        month[k] = json!(ingest::month_total(&st, id, k).await?);
    }
    Ok(Json(json!({"quotas": q.0, "used": used, "month": month, "daily": daily})))
}

async fn audit(State(st): State<St>, u: User, Path(id): Path<Uuid>, Query(p): Query<Page>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select id, at, actor, ip, action, target, detail from audit_logs where org_id = $1 and (action ilike $2 or actor ilike $2 or target ilike $2) order by id desc limit 100 offset $3",
        id, p.like(), p.off()
    )?)))
}

// ---------- Gói dịch vụ ----------

async fn subscriptions(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    let a = org(&st, &u, id, Role::Viewer).await?;
    // Khách của đại lý thấy giá bán lẻ của đại lý.
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select s.id, s.status, p.id as plan_id, p.name as plan, p.product, coalesce(rp.price_vnd, s.price_override, p.price_vnd) as price_vnd, s.quotas_override,
                s.created_at, s.started_at, s.period_end, s.auto_renew, s.note
         from subscriptions s join plans p on p.id = s.plan_id left join reseller_prices rp on rp.plan_id = p.id and rp.reseller_id = $2
         where s.org_id = $1 order by s.created_at desc",
        id, a.org.parent_id
    )?)))
}

#[derive(Deserialize)]
struct Order {
    plan_id: Uuid,
    #[serde(default)]
    note: String,
}

/// Khách đặt gói; cấp trên duyệt bằng `activate`.
async fn order(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<Order>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    if a.org.kind != "client" {
        return Err(bad("Chỉ tổ chức khách hàng đăng ký gói"));
    }
    if scalar!(i64, &st.pg, "select count(*) from subscriptions where org_id = $1 and status = 'pending'", id)?.unwrap_or(0) >= 10 {
        return Err(bad("Đang có quá nhiều yêu cầu chờ duyệt"));
    }
    let r = row!(
        &st.pg,
        "insert into subscriptions(org_id, plan_id, status, note) select $1, id, 'pending', $3 from plans where id = $2 and active returning id",
        id, b.plan_id, vmonitor_common::text::truncate(b.note.trim(), 1000)
    )?
    .ok_or_else(not_found)?;
    u.audit(&st, Some(id), "subscription.ordered", b.plan_id, json!({})).await?;
    Ok(Json(r))
}

async fn find_sub(st: &St, org: Uuid, sub: Uuid) -> Result<(String, Option<i64>)> {
    sqlx::query_as("select s.status, p.price_vnd from subscriptions s join plans p on p.id = s.plan_id where s.id = $1 and s.org_id = $2")
        .bind(sub)
        .bind(org)
        .fetch_optional(&st.pg)
        .await?
        .ok_or_else(not_found)
}

#[derive(Deserialize, Default)]
struct Activate {
    #[serde(default)]
    price_vnd: Option<i64>,
    #[serde(default)]
    quotas: Option<Value>,
}

async fn activate(State(st): State<St>, u: User, Path((id, sub)): Path<(Uuid, Uuid)>, Json(b): Json<Activate>) -> Out {
    manage_child(&st, &u, id).await?;
    let (status, list) = find_sub(&st, id, sub).await?;
    let is_platform = platform_role(&st, &u).await? >= Some(Role::Admin);
    // Đại lý không được tự đặt giá vốn hay nới hạn mức.
    if !is_platform && (b.price_vnd.is_some() || b.quotas.is_some() || list.is_none()) {
        return Err(forbidden("Gói theo báo giá hoặc hạn mức riêng cần quản trị viên nền tảng duyệt"));
    }
    if !matches!(status.as_str(), "pending" | "suspended" | "active") {
        return Err(bad("Đăng ký đã hủy, vui lòng tạo đăng ký mới"));
    }
    if let Some(q) = &b.quotas {
        if !q.as_object().is_some_and(|o| o.values().all(|v| v.as_i64().is_some_and(|n| n >= -1))) {
            return Err(bad("Hạn mức phải là các số nguyên từ -1"));
        }
    }
    exec!(
        &st.pg,
        "update subscriptions set price_override = coalesce($2, price_override), quotas_override = coalesce($3, quotas_override) where id = $1",
        sub, b.price_vnd, &b.quotas
    )?;
    // Tạm ngưng rồi mở lại trong kỳ đã trả tiền thì không tính tiền lần nữa.
    let resumed = exec!(&st.pg, "update subscriptions set status = 'active' where id = $1 and status = 'suspended' and period_end > now()", sub)?;
    let invoice = if resumed > 0 { None } else { billing::open_period(&st, sub).await? };
    st.quota_cache.remove(&id);
    st.ingest_cache.clear();
    u.audit(&st, Some(id), "subscription.activated", sub, json!({"price_vnd": b.price_vnd, "quotas": b.quotas})).await?;
    Ok(Json(json!({"invoice_id": invoice})))
}

async fn sub_status(State(st): State<St>, u: User, Path((id, sub)): Path<(Uuid, Uuid)>, Json(b): Json<Status>) -> Out {
    let (status, _) = find_sub(&st, id, sub).await?;
    match b.status.as_str() {
        "cancelled" if status == "pending" => {
            org(&st, &u, id, Role::Admin).await?;
        }
        "cancelled" | "suspended" => {
            manage_child(&st, &u, id).await?;
        }
        _ => return Err(bad("Trạng thái không hợp lệ")),
    }
    exec!(&st.pg, "update subscriptions set status = $2 where id = $1 and status <> 'cancelled'", sub, &b.status)?;
    st.quota_cache.remove(&id);
    st.ingest_cache.clear();
    u.audit(&st, Some(id), "subscription.status", sub, json!({"status": b.status})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}

async fn auto_renew(State(st): State<St>, u: User, Path((id, sub)): Path<(Uuid, Uuid)>, Json(b): Json<Toggle>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    find_sub(&st, id, sub).await?;
    exec!(&st.pg, "update subscriptions set auto_renew = $2 where id = $1", sub, b.enabled)?;
    u.audit(&st, Some(id), "subscription.auto_renew", sub, json!({"enabled": b.enabled})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn invoices(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select id, number, status, subtotal_vnd, vat_vnd, total_vnd, created_at, due_at, paid_at, status = 'unpaid' and due_at < now() as overdue from invoices where org_id = $1 order by created_at desc limit 200",
        id
    )?)))
}

async fn invoice(State(st): State<St>, u: User, Path((id, inv)): Path<(Uuid, Uuid)>) -> Out {
    org(&st, &u, id, Role::Admin).await?;
    let mut r = row!(
        &st.pg,
        "select i.*, o.name as org_name, o.tax_code, o.address, o.contact_email from invoices i join orgs o on o.id = i.org_id where i.id = $1 and i.org_id = $2",
        inv, id
    )?
    .ok_or_else(not_found)?;
    r["items"] = Value::Array(rows!(&st.pg, "select description, period_start, period_end, list_vnd, amount_vnd from invoice_items where invoice_id = $1 order by id", inv)?);
    Ok(Json(r))
}

// ---------- Đại lý ----------

async fn prices(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    let a = org(&st, &u, id, Role::Viewer).await?;
    // Khách xem bảng giá do đại lý của mình bán; đại lý xem thêm giá vốn.
    let (reseller, own) = if a.org.kind == "reseller" { (Some(id), true) } else { (a.org.parent_id, false) };
    let list = rows!(
        &st.pg,
        "select p.id, p.product, p.code, p.name, p.quotas, p.features, p.recommended, p.price_vnd as list_vnd, coalesce(rp.price_vnd, p.price_vnd) as price_vnd,
                case when $2 then round(p.price_vnd * (1 - o.discount_percent / 100))::bigint end as cost_vnd
         from plans p left join orgs o on o.id = $1 left join reseller_prices rp on rp.plan_id = p.id and rp.reseller_id = $1
         where p.active order by array_position(array['platform','metric','log','synthetic','apm'], p.product), p.sort",
        reseller, own
    )?;
    Ok(Json(Value::Array(list)))
}

#[derive(Deserialize)]
struct PriceBody {
    plan_id: Uuid,
    price_vnd: Option<i64>,
}

async fn set_price(State(st): State<St>, u: User, Path(id): Path<Uuid>, Json(b): Json<PriceBody>) -> Out {
    let a = org(&st, &u, id, Role::Admin).await?;
    if a.org.kind != "reseller" {
        return Err(bad("Chỉ đại lý có bảng giá riêng"));
    }
    match b.price_vnd {
        Some(p) => exec!(&st.pg, "insert into reseller_prices(reseller_id, plan_id, price_vnd) values ($1,$2,$3) on conflict (reseller_id, plan_id) do update set price_vnd = excluded.price_vnd", id, b.plan_id, p)?,
        None => exec!(&st.pg, "delete from reseller_prices where reseller_id = $1 and plan_id = $2", id, b.plan_id)?,
    };
    u.audit(&st, Some(id), "reseller.price", b.plan_id, json!({"price_vnd": b.price_vnd})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn reseller_stats(State(st): State<St>, u: User, Path(id): Path<Uuid>) -> Out {
    org(&st, &u, id, Role::Viewer).await?;
    let r = row!(
        &st.pg,
        "select (select count(*) from orgs where parent_id = $1) as clients,
                (select count(*) from orgs where parent_id = $1 and status = 'active') as active_clients,
                count(*) filter (where s.status = 'active') as active_subs, count(*) filter (where s.status = 'pending') as pending_subs,
                coalesce(sum(coalesce(rp.price_vnd, s.price_override, p.price_vnd)) filter (where s.status = 'active'), 0)::bigint as retail_vnd,
                coalesce(sum(round(coalesce(s.price_override, p.price_vnd) * (1 - r.discount_percent / 100))) filter (where s.status = 'active'), 0)::bigint as cost_vnd,
                (select coalesce(sum(total_vnd), 0)::bigint from invoices where org_id = $1 and status = 'unpaid') as unpaid_vnd
         from orgs r left join orgs o on o.parent_id = r.id left join subscriptions s on s.org_id = o.id left join plans p on p.id = s.plan_id
         left join reseller_prices rp on rp.plan_id = p.id and rp.reseller_id = r.id where r.id = $1",
        id
    )?;
    Ok(Json(r.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Công ty Cổ phần Đại Việt"), "cong-ty-co-phan-dai-viet");
        assert_eq!(slugify("***"), "org");
    }

    #[test]
    fn cannot_grant_above_own_role() {
        assert!(grantable(Role::Admin, "owner").is_err());
        assert!(grantable(Role::Admin, "editor").is_ok());
        assert!(grantable(Role::Owner, "root").is_err());
    }
}
