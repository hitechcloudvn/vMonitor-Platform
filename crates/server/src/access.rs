//! Phân quyền ba tầng: nền tảng (admin) → đại lý (reseller) → khách hàng (client).

use crate::{
    auth::User,
    error::{forbidden, not_found, Error, Result},
    quota::{self, Quotas},
    state::St,
};
use axum::http::Method;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Chỉ có quyền thông qua nhóm.
    Member,
    Viewer,
    Editor,
    Admin,
    Owner,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "member" => Role::Member,
            "viewer" => Role::Viewer,
            "editor" => Role::Editor,
            "admin" => Role::Admin,
            "owner" => Role::Owner,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Member => "member",
            Role::Viewer => "viewer",
            Role::Editor => "editor",
            Role::Admin => "admin",
            Role::Owner => "owner",
        }
    }
}

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Org {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub kind: String,
    pub name: String,
    pub status: String,
}

/// Quyền của người dùng trên một tổ chức.
pub struct OrgAccess {
    pub org: Org,
    pub role: Role,
    /// Vào bằng quyền của tổ chức cấp trên chứ không phải thành viên trực tiếp.
    pub support: bool,
}

/// Quyền thành viên trực tiếp trên tổ chức nền tảng.
pub async fn platform_role(st: &St, user: &User) -> Result<Option<Role>> {
    let r: Option<String> = sqlx::query_scalar(
        "select m.role from memberships m join orgs o on o.id = m.org_id where o.kind = 'platform' and m.user_id = $1",
    )
    .bind(user.id)
    .fetch_optional(&st.pg)
    .await?;
    Ok(r.as_deref().and_then(Role::parse))
}

pub async fn platform(st: &St, user: &User, min: Role) -> Result<Role> {
    match platform_role(st, user).await? {
        Some(r) if r >= min => Ok(r),
        _ => Err(forbidden("Chỉ quản trị viên nền tảng được thực hiện")),
    }
}

async fn resolve(st: &St, user: &User, org_id: Uuid) -> Result<Option<OrgAccess>> {
    let Some(org) = sqlx::query_as::<_, Org>("select id, parent_id, kind, name, status from orgs where id = $1")
        .bind(org_id)
        .fetch_optional(&st.pg)
        .await?
    else {
        return Ok(None);
    };
    let direct: Option<String> = sqlx::query_scalar("select role from memberships where org_id = $1 and user_id = $2")
        .bind(org_id)
        .bind(user.id)
        .fetch_optional(&st.pg)
        .await?;
    let direct = direct.as_deref().and_then(Role::parse);
    // Cấp trên: đại lý cha, rồi nền tảng. Chỉ viewer trở lên mới được kế thừa.
    let mut upper = platform_role(st, user).await?.filter(|_| org.kind != "platform");
    if let Some(parent) = org.parent_id {
        let r: Option<String> = sqlx::query_scalar(
            "select m.role from memberships m join orgs o on o.id = m.org_id
             where m.org_id = $1 and m.user_id = $2 and o.kind = 'reseller' and o.status = 'active'",
        )
        .bind(parent)
        .bind(user.id)
        .fetch_optional(&st.pg)
        .await?;
        upper = upper.max(r.as_deref().and_then(Role::parse));
    }
    // Người cấp trên không bao giờ thành owner của khách hàng.
    let upper = upper.filter(|r| *r >= Role::Viewer).map(|r| r.min(Role::Admin));
    let support = upper > direct;
    Ok(direct.max(upper).map(|role| OrgAccess { org, role, support }))
}

/// Yêu cầu quyền tối thiểu trên tổ chức. Tổ chức không thấy được trả 404 để không lộ sự tồn tại.
pub async fn org(st: &St, user: &User, org_id: Uuid, min: Role) -> Result<OrgAccess> {
    let a = resolve(st, user, org_id).await?.ok_or_else(not_found)?;
    if a.role < min {
        return Err(forbidden("Bạn không đủ quyền trên tổ chức này"));
    }
    Ok(a)
}

/// Quyền quản lý tổ chức con: gói, hóa đơn, trạng thái. Chỉ dành cho cấp trên.
pub async fn manage_child(st: &St, user: &User, org_id: Uuid) -> Result<OrgAccess> {
    let a = org(st, user, org_id, Role::Admin).await?;
    let Some(parent) = a.org.parent_id else {
        return Err(forbidden("Không thể quản lý tổ chức nền tảng"));
    };
    if platform_role(st, user).await? >= Some(Role::Admin) {
        return Ok(a);
    }
    match resolve(st, user, parent).await? {
        Some(p) if p.org.kind == "reseller" && p.org.status == "active" && p.role >= Role::Admin => Ok(a),
        _ => Err(forbidden("Chỉ đại lý hoặc quản trị viên nền tảng được thực hiện")),
    }
}

#[derive(Clone)]
pub struct ProjectAccess {
    pub id: Uuid,
    pub org: Org,
    pub role: Role,
}

impl ProjectAccess {
    pub async fn quotas(&self, st: &St) -> Result<Quotas> {
        quota::effective(st, self.org.id).await
    }
}

pub async fn project(st: &St, user: &User, project_id: Uuid, min: Role) -> Result<ProjectAccess> {
    let org_id: Uuid = sqlx::query_scalar("select org_id from projects where id = $1")
        .bind(project_id)
        .fetch_optional(&st.pg)
        .await?
        .ok_or_else(not_found)?;
    let a = resolve(st, user, org_id).await?.ok_or_else(not_found)?;
    let grants: Vec<String> = sqlx::query_scalar(
        "select g.role from group_grants g join group_members m on m.group_id = g.group_id
         where g.project_id = $1 and m.user_id = $2",
    )
    .bind(project_id)
    .bind(user.id)
    .fetch_all(&st.pg)
    .await?;
    let role = grants.iter().filter_map(|r| Role::parse(r)).max().unwrap_or(Role::Member).max(a.role);
    if role < Role::Viewer {
        return Err(not_found());
    }
    if role < min {
        return Err(forbidden("Bạn không đủ quyền trên dự án này"));
    }
    if a.org.status != "active" && !a.support && min > Role::Viewer {
        return Err(forbidden("Tổ chức đang bị tạm ngưng"));
    }
    Ok(ProjectAccess { id: project_id, org: a.org, role })
}

/// Trích `/projects/{pid}/...`: GET và `/query/` cần viewer, còn lại cần editor.
#[derive(Clone)]
pub struct Project(pub ProjectAccess, pub User);

impl axum::extract::FromRequestParts<St> for Project {
    type Rejection = Error;

    async fn from_request_parts(p: &mut axum::http::request::Parts, st: &St) -> Result<Self> {
        let user = User::from_request_parts(p, st).await?;
        let params = axum::extract::RawPathParams::from_request_parts(p, st).await.map_err(|_| not_found())?;
        let pid = params
            .iter()
            .find(|(k, _)| *k == "pid")
            .and_then(|(_, v)| v.parse().ok())
            .ok_or_else(not_found)?;
        let read = p.method == Method::GET || p.uri.path().contains("/query/");
        let a = project(st, &user, pid, if read { Role::Viewer } else { Role::Editor }).await?;
        Ok(Project(a, user))
    }
}

impl Project {
    pub fn require(&self, min: Role) -> Result<()> {
        if self.0.role >= min {
            Ok(())
        } else {
            Err(forbidden("Bạn không đủ quyền trên dự án này"))
        }
    }

    pub async fn audit(&self, st: &St, action: &str, target: impl ToString, detail: serde_json::Value) -> Result<()> {
        self.1.audit(st, Some(self.0.org.id), action, target, detail).await
    }
}
