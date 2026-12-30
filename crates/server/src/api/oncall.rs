//! Lịch trực luân phiên và chính sách leo thang.

use super::name;
use crate::{
    access::Project,
    alerting::Step,
    error::{bad, not_found, Out, Result},
    exec,
    notify::Channel,
    row, rows, scalar,
    state::St,
};
use axum::{
    extract::{Path, State},
    routing::{delete, get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/projects/{pid}/oncall", get(list).post(create))
        .route("/projects/{pid}/oncall/{id}", patch(update).delete(remove))
        .route("/projects/{pid}/oncall/{id}/overrides", post(add_override))
        .route("/projects/{pid}/oncall/{id}/overrides/{item}", delete(delete_override))
        .route("/projects/{pid}/escalations", get(policies).post(create_policy))
        .route("/projects/{pid}/escalations/{id}", patch(update_policy).delete(delete_policy))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Member {
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
}

impl Member {
    pub fn targets(&self) -> Vec<Channel> {
        let mut v = vec![];
        if !self.email.is_empty() {
            v.push(Channel::Email { to: vec![self.email.clone()] });
        }
        if !self.phone.is_empty() {
            v.push(Channel::Sms { to: vec![self.phone.clone()] });
        }
        v
    }
    fn check(&self) -> Result<()> {
        name(&self.name)?;
        let t = self.targets();
        if t.is_empty() {
            return Err(bad(format!("{} cần có email hoặc số điện thoại", self.name)));
        }
        t.iter().try_for_each(|c| c.validate().map_err(bad))
    }
}

/// Người trực tại một thời điểm và lúc bàn giao tiếp theo.
pub fn current(members: &[Member], starts: DateTime<Utc>, rotation_secs: i64, at: DateTime<Utc>) -> Option<(&Member, DateTime<Utc>)> {
    if members.is_empty() || at < starts || rotation_secs <= 0 {
        return None;
    }
    let n = (at - starts).num_seconds() / rotation_secs;
    Some((&members[(n % members.len() as i64) as usize], starts + Duration::seconds((n + 1) * rotation_secs)))
}

pub async fn on_duty(tx: &mut sqlx::PgConnection, project: Uuid, schedules: &[Uuid], at: DateTime<Utc>) -> Result<Vec<Member>> {
    let l: Vec<(Value, DateTime<Utc>, i32, Option<Value>)> = sqlx::query_as(
        "select s.members, s.starts_at, s.rotation_secs,
                (select o.member from oncall_overrides o where o.schedule_id = s.id and $3 >= o.starts_at and $3 < o.ends_at order by o.starts_at desc limit 1)
         from oncall_schedules s where s.project_id = $1 and s.id = any($2)",
    )
    .bind(project)
    .bind(schedules)
    .bind(at)
    .fetch_all(&mut *tx)
    .await?;
    let mut out: Vec<Member> = vec![];
    for (members, starts, rot, over) in l {
        let members: Vec<Member> = serde_json::from_value(members).unwrap_or_default();
        let m = over.and_then(|o| serde_json::from_value(o).ok()).or_else(|| current(&members, starts, rot as i64, at).map(|c| c.0.clone()));
        out.extend(m.filter(|m| !out.contains(m)));
    }
    Ok(out)
}

async fn list(State(st): State<St>, Project(a, _): Project) -> Out {
    let mut l = rows!(
        &st.pg,
        "select s.id, s.name, s.starts_at, s.rotation_secs, s.members,
            coalesce((select jsonb_agg(jsonb_build_object('id', o.id, 'member', o.member, 'starts_at', o.starts_at, 'ends_at', o.ends_at) order by o.starts_at)
                      from oncall_overrides o where o.schedule_id = s.id and o.ends_at > now()), '[]') as overrides
         from oncall_schedules s where s.project_id = $1 order by s.name",
        a.id
    )?;
    let (now, mut tx) = (Utc::now(), st.pg.acquire().await?);
    for s in &mut l {
        let id: Uuid = s["id"].as_str().and_then(|x| x.parse().ok()).unwrap_or_default();
        s["on_duty"] = json!(on_duty(&mut tx, a.id, &[id], now).await?.into_iter().next());
        let members: Vec<Member> = serde_json::from_value(s["members"].clone()).unwrap_or_default();
        let (start, rot) = (s["starts_at"].as_str().and_then(|x| x.parse::<DateTime<Utc>>().ok()).unwrap_or(now), s["rotation_secs"].as_i64().unwrap_or(0));
        let mut at = now.max(start);
        let mut next = vec![];
        while let Some((m, until)) = current(&members, start, rot, at).filter(|_| next.len() < 6) {
            next.push(json!({"name": m.name, "from": at, "to": until}));
            at = until;
        }
        s["upcoming"] = json!(next);
    }
    Ok(Json(Value::Array(l)))
}

#[derive(Deserialize)]
struct Schedule {
    name: String,
    starts_at: DateTime<Utc>,
    rotation_secs: i32,
    members: Vec<Member>,
}

impl Schedule {
    fn check(&self) -> Result<()> {
        if self.members.is_empty() || self.members.len() > 50 {
            return Err(bad("Lịch trực cần từ 1 đến 50 người"));
        }
        self.members.iter().try_for_each(Member::check)
    }
}

async fn create(State(st): State<St>, p: Project, Json(b): Json<Schedule>) -> Out {
    b.check()?;
    if scalar!(i64, &st.pg, "select count(*) from oncall_schedules where project_id = $1", p.0.id)?.unwrap_or(0) >= 50 {
        return Err(bad("Tối đa 50 lịch trực mỗi dự án"));
    }
    let r = row!(
        &st.pg,
        "insert into oncall_schedules(project_id, name, starts_at, rotation_secs, members) values ($1,$2,$3,$4,$5) returning id",
        p.0.id, name(&b.name)?, b.starts_at, b.rotation_secs, json!(b.members)
    )?;
    p.audit(&st, "oncall.created", &b.name, json!({"members": b.members.len()})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<Schedule>) -> Out {
    b.check()?;
    if exec!(
        &st.pg,
        "update oncall_schedules set name = $3, starts_at = $4, rotation_secs = $5, members = $6 where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, b.starts_at, b.rotation_secs, json!(b.members)
    )? == 0
    {
        return Err(not_found());
    }
    p.audit(&st, "oncall.updated", &b.name, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn remove(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let used = scalar!(
        String,
        &st.pg,
        "select name from escalation_policies where project_id = $1 and exists (select 1 from jsonb_array_elements(steps) s where s->'schedule_ids' ? $2) limit 1",
        p.0.id, id.to_string()
    )?;
    if let Some(n) = used {
        return Err(bad(format!("Lịch đang được dùng trong chính sách \"{n}\"")));
    }
    if exec!(&st.pg, "delete from oncall_schedules where id = $1 and project_id = $2", id, p.0.id)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "oncall.deleted", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Override {
    member: Member,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
}

async fn add_override(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<Override>) -> Out {
    b.member.check()?;
    if b.ends_at <= b.starts_at {
        return Err(bad("Thời điểm kết thúc phải sau thời điểm bắt đầu"));
    }
    let r = row!(
        &st.pg,
        "insert into oncall_overrides(schedule_id, member, starts_at, ends_at) select id, $3, $4, $5 from oncall_schedules where id = $1 and project_id = $2 returning id",
        id, p.0.id, json!(b.member), b.starts_at, b.ends_at
    )?
    .ok_or_else(not_found)?;
    p.audit(&st, "oncall.override_created", &b.member.name, json!({"schedule": id, "until": b.ends_at})).await?;
    Ok(Json(r))
}

async fn delete_override(State(st): State<St>, p: Project, Path((_, id, item)): Path<(Uuid, Uuid, Uuid)>) -> Out {
    if exec!(
        &st.pg,
        "delete from oncall_overrides o using oncall_schedules s where o.id = $3 and o.schedule_id = $1 and s.id = $1 and s.project_id = $2",
        id, p.0.id, item
    )? == 0
    {
        return Err(not_found());
    }
    p.audit(&st, "oncall.override_deleted", item, json!({"schedule": id})).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Leo thang ----------

async fn policies(State(st): State<St>, Project(a, _): Project) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select e.id, e.name, e.steps, e.repeats, (select count(*) from alert_rules r where r.policy_id = e.id) as rules from escalation_policies e where e.project_id = $1 order by e.name",
        a.id
    )?)))
}

#[derive(Deserialize)]
struct Policy {
    name: String,
    steps: Vec<Step>,
    #[serde(default)]
    repeats: i32,
}

impl Policy {
    async fn check(&self, st: &St, project: Uuid) -> Result<()> {
        if self.steps.is_empty() || self.steps.len() > 10 {
            return Err(bad("Chính sách cần từ 1 đến 10 bước"));
        }
        for (i, s) in self.steps.iter().enumerate() {
            if !(0..=1440).contains(&s.after_mins) || (i > 0 && s.after_mins == 0) {
                return Err(bad("Thời gian chờ từ 0 đến 1440 phút; từ bước hai phải ít nhất 1 phút"));
            }
            if s.channel_ids.is_empty() && s.schedule_ids.is_empty() {
                return Err(bad(format!("Bước {} chưa có nơi nhận", i + 1)));
            }
        }
        let all = |f: fn(&Step) -> &Vec<Uuid>| {
            let mut v: Vec<Uuid> = self.steps.iter().flat_map(|s| f(s).clone()).collect();
            v.sort();
            v.dedup();
            v
        };
        let (c, s) = (all(|s| &s.channel_ids), all(|s| &s.schedule_ids));
        let n = scalar!(
            i64,
            &st.pg,
            "select (select count(*) from channels where project_id = $1 and id = any($2)) + (select count(*) from oncall_schedules where project_id = $1 and id = any($3))",
            project, &c, &s
        )?;
        if n != Some((c.len() + s.len()) as i64) {
            return Err(bad("Có kênh hoặc lịch trực không thuộc dự án"));
        }
        Ok(())
    }
}

async fn create_policy(State(st): State<St>, p: Project, Json(b): Json<Policy>) -> Out {
    b.check(&st, p.0.id).await?;
    let r = row!(
        &st.pg,
        "insert into escalation_policies(project_id, name, steps, repeats) values ($1,$2,$3,$4) returning id",
        p.0.id, name(&b.name)?, json!(b.steps), b.repeats
    )?;
    p.audit(&st, "escalation.created", &b.name, json!({"steps": b.steps.len()})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update_policy(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<Policy>) -> Out {
    b.check(&st, p.0.id).await?;
    if exec!(
        &st.pg,
        "update escalation_policies set name = $3, steps = $4, repeats = $5 where id = $1 and project_id = $2",
        id, p.0.id, name(&b.name)?, json!(b.steps), b.repeats
    )? == 0
    {
        return Err(not_found());
    }
    p.audit(&st, "escalation.updated", &b.name, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_policy(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if exec!(&st.pg, "delete from escalation_policies where id = $1 and project_id = $2", id, p.0.id)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "escalation.deleted", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation() {
        let m = |n: &str| Member { name: n.into(), email: format!("{n}@x.vn"), phone: String::new() };
        let l = [m("an"), m("binh")];
        let t0: DateTime<Utc> = "2025-01-06T01:00:00Z".parse().unwrap();
        let who = |h| current(&l, t0, 86400, t0 + Duration::hours(h)).map(|(m, u)| (m.name.clone(), (u - t0).num_hours()));
        assert_eq!(who(-1), None);
        assert_eq!(who(0), Some(("an".into(), 24)));
        assert_eq!(who(24), Some(("binh".into(), 48)));
        assert_eq!(who(49), Some(("an".into(), 72)));
        assert!(Member { name: "x".into(), email: String::new(), phone: String::new() }.check().is_err());
    }
}
