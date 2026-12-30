//! Luật cảnh báo, kênh thông báo, sự cố và lịch tắt cảnh báo.

use super::name;
use crate::{
    access::{Project, Role},
    alerting::{self, RuleConfig},
    error::{bad, not_found, Out, Result},
    exec,
    notify::Channel,
    quota::Quotas,
    row, rows, scalar,
    state::St,
};
use axum::{
    extract::{Path, Query, State},
    routing::{delete, get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<St> {
    let r = |s: &str| format!("/projects/{{pid}}{s}");
    Router::new()
        .route(&r("/rules"), get(rules).post(create_rule))
        .route(&r("/rules/{id}"), patch(update_rule).delete(delete_rule))
        .route(&r("/query/rule-preview"), post(preview))
        .route(&r("/channels"), get(channels).post(create_channel))
        .route(&r("/channels/{id}"), patch(update_channel).delete(delete_channel))
        .route(&r("/channels/{id}/test"), post(test_channel))
        .route(&r("/incidents"), get(incidents))
        .route(&r("/incidents/{id}"), get(incident))
        .route(&r("/incidents/{id}/ack"), post(ack))
        .route(&r("/incidents/{id}/comment"), post(comment))
        .route(&r("/silences"), get(silences).post(create_silence))
        .route(&r("/silences/{id}"), delete(delete_silence))
        .route(&r("/notifications"), get(notifications))
}

fn ok() -> Out {
    Ok(Json(json!({"ok": true})))
}

async fn rules(State(st): State<St>, Project(a, _): Project) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select r.id, r.name, r.kind, r.config, r.severity, r.for_secs, r.renotify_secs, r.notify_resolved, r.message, r.policy_id, r.enabled, r.last_eval_at, r.last_error,
            coalesce((select jsonb_agg(jsonb_build_object('id', c.id, 'name', c.name, 'kind', c.kind)) from rule_channels rc join channels c on c.id = rc.channel_id where rc.rule_id = r.id), '[]') as channels,
            coalesce((select jsonb_object_agg(state, n) from (select state, count(*) as n from alert_states where rule_id = r.id group by state) x), '{}') as states
         from alert_rules r where r.project_id = $1 order by r.name",
        a.id
    )?)))
}

#[derive(Deserialize)]
pub struct RuleBody {
    pub name: String,
    pub config: RuleConfig,
    pub severity: String,
    #[serde(default)]
    for_secs: i32,
    #[serde(default)]
    renotify_secs: i32,
    #[serde(default = "yes")]
    notify_resolved: bool,
    #[serde(default)]
    message: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub channel_ids: Vec<Uuid>,
    /// Chính sách leo thang khi chưa ai nhận xử lý.
    #[serde(default)]
    pub policy_id: Option<Uuid>,
}
fn yes() -> bool {
    true
}

async fn check_rule(st: &St, project: Uuid, q: &Quotas, b: &RuleBody) -> Result<()> {
    b.config.validate()?;
    if b.config.is_advanced() {
        q.require("advanced_alerts", "quy tắc cảnh báo nâng cao")?;
    }
    if let Some(x) = b.policy_id {
        scalar!(Uuid, &st.pg, "select id from escalation_policies where id = $1 and project_id = $2", x, project)?.ok_or_else(|| bad("Chính sách leo thang không thuộc dự án"))?;
    }
    match &b.config {
        RuleConfig::Heartbeat { heartbeat_id: Some(h) } => {
            scalar!(Uuid, &st.pg, "select id from heartbeats where id = $1 and project_id = $2", h, project)?.ok_or_else(|| bad("Heartbeat không thuộc dự án"))?;
        }
        RuleConfig::Check { check_id: Some(c), .. } => {
            scalar!(Uuid, &st.pg, "select id from checks where id = $1 and project_id = $2", c, project)?.ok_or_else(|| bad("Bài kiểm tra không thuộc dự án"))?;
        }
        RuleConfig::Slo { slo_id, .. } => {
            scalar!(Uuid, &st.pg, "select id from slos where id = $1 and project_id = $2", slo_id, project)?.ok_or_else(|| bad("SLO không thuộc dự án"))?;
        }
        _ => {}
    }
    Ok(())
}

async fn set_channels(st: &St, project: Uuid, rule: Uuid, ids: &[Uuid]) -> Result<()> {
    exec!(&st.pg, "delete from rule_channels where rule_id = $1 and channel_id <> all($2)", rule, ids)?;
    exec!(&st.pg, "insert into rule_channels(rule_id, channel_id) select $1, id from channels where project_id = $2 and id = any($3) on conflict do nothing", rule, project, ids)?;
    Ok(())
}

pub async fn create_rule(State(st): State<St>, p: Project, Json(b): Json<RuleBody>) -> Out {
    let q = p.0.quotas(&st).await?;
    check_rule(&st, p.0.id, &q, &b).await?;
    let n = scalar!(i64, &st.pg, "select count(*) from alert_rules r join projects p on p.id = r.project_id where p.org_id = $1", p.0.org.id)?.unwrap_or(0);
    q.check("alert_rules", n + 1, "số luật cảnh báo")?;
    let id = scalar!(
        Uuid,
        &st.pg,
        "insert into alert_rules(project_id, name, kind, config, severity, for_secs, renotify_secs, notify_resolved, message, enabled, policy_id) values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) returning id",
        p.0.id, name(&b.name)?, b.config.kind(), json!(b.config), &b.severity, b.for_secs, b.renotify_secs, b.notify_resolved, b.message.trim(), b.enabled, b.policy_id
    )?
    .ok_or_else(not_found)?;
    set_channels(&st, p.0.id, id, &b.channel_ids).await?;
    p.audit(&st, "rule.created", &b.name, json!({"kind": b.config.kind()})).await?;
    Ok(Json(json!({"id": id})))
}

pub async fn update_rule(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<RuleBody>) -> Out {
    check_rule(&st, p.0.id, &p.0.quotas(&st).await?, &b).await?;
    let old = scalar!(Value, &st.pg, "select config from alert_rules where id = $1 and project_id = $2", id, p.0.id)?.ok_or_else(not_found)?;
    exec!(
        &st.pg,
        "update alert_rules set name=$2, kind=$3, config=$4, severity=$5, for_secs=$6, renotify_secs=$7, notify_resolved=$8, message=$9, enabled=$10, policy_id=$11, last_eval_at=null, last_error='' where id = $1",
        id, name(&b.name)?, b.config.kind(), json!(b.config), &b.severity, b.for_secs, b.renotify_secs, b.notify_resolved, b.message.trim(), b.enabled, b.policy_id
    )?;
    set_channels(&st, p.0.id, id, &b.channel_ids).await?;
    // Đổi điều kiện hoặc tắt luật thì trạng thái cũ không còn ý nghĩa.
    if !b.enabled || old != json!(b.config) {
        alerting::close_rule(&st, id, &p.1.email).await?;
    }
    p.audit(&st, "rule.updated", &b.name, json!({"enabled": b.enabled})).await?;
    ok()
}

async fn delete_rule(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    scalar!(Uuid, &st.pg, "select id from alert_rules where id = $1 and project_id = $2", id, p.0.id)?.ok_or_else(not_found)?;
    alerting::close_rule(&st, id, &p.1.email).await?;
    exec!(&st.pg, "delete from alert_rules where id = $1", id)?;
    p.audit(&st, "rule.deleted", id, json!({})).await?;
    ok()
}

/// Đánh giá thử một cấu hình ngay bây giờ, không tạo sự cố.
async fn preview(State(st): State<St>, Project(a, _): Project, Json(c): Json<RuleConfig>) -> Out {
    c.validate()?;
    let mut v = c.evaluate(&st, a.id).await?;
    v.sort_by_key(|e| !e.hit);
    Ok(Json(json!(v.into_iter().take(50).map(|e| json!({"group": e.group, "value": e.value, "hit": e.hit, "detail": e.detail})).collect::<Vec<_>>())))
}

// ---------- Kênh ----------

async fn channels(State(st): State<St>, Project(a, _): Project) -> Out {
    Ok(Json(Value::Array(rows!(&st.pg, "select id, name, kind, summary, enabled, created_at from channels where project_id = $1 order by name", a.id)?)))
}

#[derive(Deserialize)]
struct ChannelBody {
    name: String,
    /// Bỏ trống khi cập nhật để giữ cấu hình cũ.
    config: Option<Channel>,
    #[serde(default = "yes")]
    enabled: bool,
}

async fn check_channel(st: &St, p: &Project, c: &Channel) -> Result<()> {
    c.validate().map_err(bad)?;
    let q = p.0.quotas(st).await?;
    match c {
        Channel::Sms { .. } => q.require("sms", "cảnh báo SMS"),
        c if c.is_chat() => q.require("slack", "cảnh báo qua ứng dụng chat và PagerDuty"),
        _ => Ok(()),
    }
}

async fn create_channel(State(st): State<St>, p: Project, Json(b): Json<ChannelBody>) -> Out {
    let c = b.config.ok_or_else(|| bad("Thiếu cấu hình kênh"))?;
    check_channel(&st, &p, &c).await?;
    if scalar!(i64, &st.pg, "select count(*) from channels where project_id = $1", p.0.id)?.unwrap_or(0) >= 100 {
        return Err(bad("Tối đa 100 kênh mỗi dự án"));
    }
    let r = row!(
        &st.pg,
        "insert into channels(project_id, name, kind, config_enc, summary, enabled) values ($1,$2,$3,$4,$5,$6) returning id",
        p.0.id, name(&b.name)?, c.kind(), st.sealer.seal_json(&c), c.summary(), b.enabled
    )?;
    p.audit(&st, "channel.created", &b.name, json!({"kind": c.kind()})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn update_channel(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<ChannelBody>) -> Out {
    let n = match &b.config {
        Some(c) => {
            check_channel(&st, &p, c).await?;
            exec!(
                &st.pg,
                "update channels set name=$3, kind=$4, config_enc=$5, summary=$6, enabled=$7 where id = $1 and project_id = $2",
                id, p.0.id, name(&b.name)?, c.kind(), st.sealer.seal_json(c), c.summary(), b.enabled
            )?
        }
        None => exec!(&st.pg, "update channels set name=$3, enabled=$4 where id = $1 and project_id = $2", id, p.0.id, name(&b.name)?, b.enabled)?,
    };
    if n == 0 {
        return Err(not_found());
    }
    p.audit(&st, "channel.updated", &b.name, json!({})).await?;
    ok()
}

async fn delete_channel(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if exec!(&st.pg, "delete from channels where id = $1 and project_id = $2", id, p.0.id)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "channel.deleted", id, json!({})).await?;
    ok()
}

async fn test_channel(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if !st.allow_rate(format!("chtest:{}", p.0.id), 5) {
        return Err(bad("Chỉ gửi thử tối đa 5 lần mỗi phút"));
    }
    let enc = scalar!(Vec<u8>, &st.pg, "select config_enc from channels where id = $1 and project_id = $2", id, p.0.id)?.ok_or_else(not_found)?;
    let c: Channel = st.sealer.open_json(&enc)?;
    check_channel(&st, &p, &c).await?;
    let payload = json!({
        "title": "Kiểm tra kênh thông báo", "severity": "info", "detail": "Kênh này đã sẵn sàng nhận cảnh báo từ vMonitor.", "message": "",
        "project": p.0.org.name, "brand": "vMonitor Platform", "at": Utc::now().to_rfc3339(), "url": st.cfg.public_url,
    });
    crate::notify::deliver(&st, &c, "test", &payload).await.map_err(|e| bad(format!("Gửi thử thất bại: {e:#}")))?;
    ok()
}

// ---------- Sự cố ----------

#[derive(Deserialize)]
struct IncidentQ {
    #[serde(default)]
    status: String,
    #[serde(default)]
    offset: i64,
}

async fn incidents(State(st): State<St>, Project(a, _): Project, Query(q): Query<IncidentQ>) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select i.id, i.title, i.detail, i.severity, i.status, i.value, i.opened_at, i.acked_at, i.acked_by, i.resolved_at, r.kind, r.name as rule
         from incidents i left join alert_rules r on r.id = i.rule_id
         where i.project_id = $1 and ($2 = '' or ($2 = 'active' and i.status <> 'resolved') or i.status = $2) order by i.opened_at desc limit 100 offset $3",
        a.id, &q.status, q.offset.max(0)
    )?)))
}

async fn incident(State(st): State<St>, Project(a, _): Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    let mut r = row!(
        &st.pg,
        "select i.*, r.name as rule, r.kind, r.config, r.message from incidents i left join alert_rules r on r.id = i.rule_id where i.id = $1 and i.project_id = $2",
        id, a.id
    )?
    .ok_or_else(not_found)?;
    r["events"] = Value::Array(rows!(&st.pg, "select at, kind, actor, message from incident_events where incident_id = $1 order by id", id)?);
    r["notifications"] = Value::Array(rows!(
        &st.pg,
        "select n.event, n.status, n.attempts, n.error, n.created_at, n.sent_at, coalesce(c.name, 'Người trực: ' || (n.target->'to'->>0)) as channel, coalesce(c.kind, n.target->>'kind') as kind from notifications n left join channels c on c.id = n.channel_id where n.incident_id = $1 order by n.created_at",
        id
    )?);
    Ok(Json(r))
}

async fn ack(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if exec!(&st.pg, "update incidents set status = 'ack', acked_at = now(), acked_by = $3 where id = $1 and project_id = $2 and status = 'open'", id, p.0.id, &p.1.email)? == 0 {
        return Err(bad("Sự cố không tồn tại hoặc đã được xử lý"));
    }
    exec!(&st.pg, "insert into incident_events(incident_id, kind, actor) values ($1,'ack',$2)", id, &p.1.email)?;
    ok()
}

#[derive(Deserialize)]
struct Comment {
    message: String,
}

async fn comment(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>, Json(b): Json<Comment>) -> Out {
    let m = b.message.trim();
    if m.is_empty() || m.len() > 4000 {
        return Err(bad("Ghi chú từ 1 đến 4000 ký tự"));
    }
    if exec!(&st.pg, "insert into incident_events(incident_id, kind, actor, message) select id, 'comment', $3, $4 from incidents where id = $1 and project_id = $2", id, p.0.id, &p.1.email, m)? == 0 {
        return Err(not_found());
    }
    ok()
}

// ---------- Tắt cảnh báo tạm thời ----------

async fn silences(State(st): State<St>, Project(a, _): Project) -> Out {
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select s.id, s.rule_id, r.name as rule, s.group_match, s.reason, s.starts_at, s.ends_at, s.created_by, now() between s.starts_at and s.ends_at as active
         from silences s left join alert_rules r on r.id = s.rule_id where s.project_id = $1 and s.ends_at > now() - interval '30 days' order by s.ends_at desc",
        a.id
    )?)))
}

#[derive(Deserialize)]
struct SilenceBody {
    #[serde(default)]
    rule_id: Option<Uuid>,
    #[serde(default)]
    group_match: String,
    #[serde(default)]
    reason: String,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
}

async fn create_silence(State(st): State<St>, p: Project, Json(b): Json<SilenceBody>) -> Out {
    if let Some(r) = b.rule_id {
        scalar!(Uuid, &st.pg, "select id from alert_rules where id = $1 and project_id = $2", r, p.0.id)?.ok_or_else(|| bad("Luật không thuộc dự án"))?;
    }
    if b.ends_at <= b.starts_at {
        return Err(bad("Thời điểm kết thúc phải sau thời điểm bắt đầu"));
    }
    let r = row!(
        &st.pg,
        "insert into silences(project_id, rule_id, group_match, reason, starts_at, ends_at, created_by) values ($1,$2,$3,$4,$5,$6,$7) returning id",
        p.0.id, b.rule_id, b.group_match.trim(), b.reason.trim(), b.starts_at, b.ends_at, &p.1.email
    )?;
    p.audit(&st, "silence.created", &b.reason, json!({"until": b.ends_at})).await?;
    Ok(Json(r.unwrap_or_default()))
}

async fn delete_silence(State(st): State<St>, p: Project, Path((_, id)): Path<(Uuid, Uuid)>) -> Out {
    if exec!(&st.pg, "delete from silences where id = $1 and project_id = $2", id, p.0.id)? == 0 {
        return Err(not_found());
    }
    p.audit(&st, "silence.deleted", id, json!({})).await?;
    ok()
}

async fn notifications(State(st): State<St>, p: Project) -> Out {
    p.require(Role::Viewer)?;
    Ok(Json(Value::Array(rows!(
        &st.pg,
        "select n.id, n.event, n.payload->>'title' as title, n.status, n.attempts, n.error, n.created_at, n.sent_at, coalesce(c.name, 'Người trực: ' || (n.target->'to'->>0)) as channel, coalesce(c.kind, n.target->>'kind') as kind
         from notifications n left join channels c on c.id = n.channel_id where n.project_id = $1 order by n.created_at desc limit 100",
        p.0.id
    )?)))
}
