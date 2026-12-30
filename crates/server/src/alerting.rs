//! Đánh giá luật cảnh báo, quản lý vòng đời sự cố và xếp hàng thông báo.

use crate::{
    error::{bad, Error, Result},
    exec,
    logquery,
    query::{self, MetricQuery, Range, SloSource},
    rows,
    state::St,
};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Cond {
    Gt,
    Gte,
    Lt,
    Lte,
    /// Lệch bất thường so với lịch sử, ngưỡng là số độ lệch chuẩn.
    Anomaly,
}

impl Cond {
    pub fn hit(self, v: f64, t: f64) -> bool {
        match self {
            Cond::Gt => v > t,
            Cond::Gte => v >= t,
            Cond::Lt => v < t,
            Cond::Lte => v <= t,
            Cond::Anomaly => v.abs() >= t,
        }
    }
    fn sign(self) -> &'static str {
        match self {
            Cond::Gt => ">",
            Cond::Gte => "≥",
            Cond::Lt => "<",
            Cond::Lte => "≤",
            Cond::Anomaly => "lệch chuẩn ≥",
        }
    }
}

fn window() -> i64 {
    300
}
fn one() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RuleConfig {
    Metric { query: MetricQuery, condition: Cond, threshold: f64, #[serde(default = "window")] window_secs: i64 },
    HostDown { silent_secs: i64 },
    Log { query: String, #[serde(default)] group_by: String, condition: Cond, threshold: f64, #[serde(default = "window")] window_secs: i64 },
    Apm { field: String, #[serde(default)] service: String, #[serde(default)] operation: String, condition: Cond, threshold: f64, #[serde(default = "window")] window_secs: i64 },
    Rum { field: String, #[serde(default)] app: String, condition: Cond, threshold: f64, #[serde(default = "window")] window_secs: i64 },
    /// Lỗi khi ít nhất `min_locations` vị trí thất bại `fail_count` lần liên tiếp.
    Check { #[serde(default)] check_id: Option<Uuid>, #[serde(default = "one")] min_locations: i64, #[serde(default = "one")] fail_count: i64 },
    /// Tác vụ định kỳ không báo về đúng hạn hoặc tự báo thất bại.
    Heartbeat { #[serde(default)] heartbeat_id: Option<Uuid> },
    /// Tốc độ đốt ngân sách lỗi trong một giờ.
    Slo { slo_id: Uuid, burn_rate: f64 },
}

pub struct Eval {
    pub group: String,
    pub value: f64,
    pub hit: bool,
    pub detail: String,
}

fn fmt(v: f64) -> String {
    if v.abs() >= 100.0 || v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.2}") }
}

impl RuleConfig {
    pub fn kind(&self) -> &'static str {
        match self {
            RuleConfig::Metric { .. } => "metric",
            RuleConfig::HostDown { .. } => "host_down",
            RuleConfig::Log { .. } => "log",
            RuleConfig::Apm { .. } => "apm",
            RuleConfig::Rum { .. } => "rum",
            RuleConfig::Check { .. } => "check",
            RuleConfig::Slo { .. } => "slo",
            RuleConfig::Heartbeat { .. } => "heartbeat",
        }
    }

    pub fn validate(&self) -> Result<()> {
        let (win, cond, thr) = match self {
            RuleConfig::Metric { query, window_secs, condition, threshold } => {
                query.validate()?;
                (*window_secs, *condition, *threshold)
            }
            RuleConfig::Log { query, window_secs, condition, threshold, .. } => {
                logquery::parse(query).map_err(bad)?;
                (*window_secs, *condition, *threshold)
            }
            RuleConfig::Apm { field, window_secs, condition, threshold, .. } => {
                if !["error_rate", "throughput", "p50", "p95", "p99", "avg", "apdex"].contains(&field.as_str()) {
                    return Err(bad("Chỉ số APM không hỗ trợ"));
                }
                (*window_secs, *condition, *threshold)
            }
            RuleConfig::Rum { field, window_secs, condition, threshold, .. } => {
                if !["errors", "error_session_rate", "lcp", "inp", "cls", "fid", "ttfb", "fcp"].contains(&field.as_str()) {
                    return Err(bad("Chỉ số RUM không hỗ trợ"));
                }
                (*window_secs, *condition, *threshold)
            }
            RuleConfig::Heartbeat { .. } => return Ok(()),
            RuleConfig::HostDown { silent_secs } => {
                return if (120..=86400).contains(silent_secs) { Ok(()) } else { Err(bad("Thời gian mất kết nối từ 120 đến 86400 giây")) }
            }
            RuleConfig::Check { min_locations, fail_count, .. } => {
                return if *min_locations >= 1 && (1..=20).contains(fail_count) { Ok(()) } else { Err(bad("Số vị trí và số lần lỗi không hợp lệ")) }
            }
            RuleConfig::Slo { burn_rate, .. } => return if *burn_rate > 0.0 { Ok(()) } else { Err(bad("Burn rate phải lớn hơn 0")) },
        };
        if !(60..=86400).contains(&win) {
            return Err(bad("Cửa sổ đánh giá từ 60 đến 86400 giây"));
        }
        if !thr.is_finite() {
            return Err(bad("Ngưỡng không hợp lệ"));
        }
        if cond == Cond::Anomaly && !matches!(self, RuleConfig::Metric { .. }) {
            return Err(bad("Phát hiện bất thường chỉ áp dụng cho metric"));
        }
        Ok(())
    }

    pub fn is_advanced(&self) -> bool {
        matches!(self, RuleConfig::Metric { condition: Cond::Anomaly, .. } | RuleConfig::Slo { .. })
    }

    pub async fn evaluate(&self, st: &St, project: Uuid) -> Result<Vec<Eval>> {
        let plain = |list: Vec<(String, f64)>, c: Cond, t: f64, what: &str| {
            list.into_iter()
                .map(|(group, value)| Eval { hit: c.hit(value, t), detail: format!("{what} = {} (ngưỡng {} {})", fmt(value), c.sign(), fmt(t)), group, value })
                .collect::<Vec<_>>()
        };
        Ok(match self {
            RuleConfig::Metric { query: q, condition: Cond::Anomaly, threshold, window_secs } => {
                plain(query::metric_anomaly(st, project, q, *window_secs).await?, Cond::Anomaly, *threshold, &format!("Độ lệch của {}", q.name))
            }
            RuleConfig::Metric { query: q, condition, threshold, window_secs } => {
                plain(query::metric_instant(st, project, q, Range::last(window_secs * 1000)).await?, *condition, *threshold, &q.name)
            }
            RuleConfig::Log { query: q, group_by, condition, threshold, window_secs } => {
                let mut l = query::log_count(st, project, q, Range::last(window_secs * 1000), Some(group_by)).await?;
                if group_by.is_empty() && l.is_empty() {
                    l.push((String::new(), 0.0));
                }
                plain(l, *condition, *threshold, &format!("Số log khớp \"{q}\""))
            }
            RuleConfig::Apm { field, service, operation, condition, threshold, window_secs } => {
                plain(query::apm_instant(st, project, field, service, operation, Range::last(window_secs * 1000)).await?, *condition, *threshold, field)
            }
            RuleConfig::Rum { field, app, condition, threshold, window_secs } => {
                plain(query::rum_instant(st, project, field, app, Range::last(window_secs * 1000)).await?, *condition, *threshold, field)
            }
            RuleConfig::HostDown { silent_secs } => query::silent_hosts(st, project)
                .await?
                .into_iter()
                .map(|(group, value)| Eval { hit: value > *silent_secs as f64, detail: format!("Không nhận dữ liệu trong {} giây", fmt(value)), group, value })
                .collect(),
            RuleConfig::Check { check_id, min_locations, fail_count } => {
                // Bỏ qua vị trí đã ngừng báo cáo để kết quả cũ không giữ sự cố mãi.
                let l: Vec<(String, i64, i64, String)> = sqlx::query_as(
                    "select 'check=' || c.name, count(*) filter (where cl.ok is not null),
                            count(*) filter (where not cl.ok and cl.fail_count >= $3),
                            coalesce(string_agg(l.name || ': ' || cl.error, '; ') filter (where not cl.ok), '')
                     from checks c join check_locations cl on cl.check_id = c.id join locations l on l.id = cl.location_id
                     where c.project_id = $1 and c.enabled and l.enabled and ($2::uuid is null or c.id = $2)
                       and cl.last_at > now() - make_interval(secs => c.interval_secs * 3 + 300)
                     group by c.id, c.name",
                )
                .bind(project)
                .bind(check_id)
                .bind(*fail_count as i32)
                .fetch_all(&st.pg)
                .await?;
                l.into_iter()
                    .map(|(group, total, bad, errs)| Eval {
                        // Yêu cầu nhiều vị trí hơn số đang có thì tính là tất cả.
                        hit: total > 0 && bad >= (*min_locations).min(total),
                        value: bad as f64,
                        detail: if bad > 0 { format!("{bad}/{total} vị trí lỗi. {errs}") } else { format!("{total} vị trí bình thường") },
                        group,
                    })
                    .collect()
            }
            RuleConfig::Heartbeat { heartbeat_id } => {
                let l: Vec<(String, String, f64)> = sqlx::query_as(&format!(
                    "select 'heartbeat=' || name, {}, extract(epoch from now() - coalesce(last_ping_at, created_at))::float8
                     from heartbeats h where project_id = $1 and enabled and ($2::uuid is null or id = $2)",
                    crate::api::heartbeats::STATE
                ))
                .bind(project)
                .bind(heartbeat_id)
                .fetch_all(&st.pg)
                .await?;
                l.into_iter()
                    .map(|(group, state, value)| Eval {
                        hit: matches!(state.as_str(), "late" | "failed"),
                        detail: match state.as_str() {
                            "failed" => "Tác vụ báo thất bại".into(),
                            "late" => format!("Quá hạn, lần báo cuối cách đây {} phút", fmt((value / 60.0).round())),
                            _ => "Tác vụ chạy đúng hạn".into(),
                        },
                        group,
                        value,
                    })
                    .collect()
            }
            RuleConfig::Slo { slo_id, burn_rate } => {
                let r: Option<(String, Value, f64, i32)> =
                    sqlx::query_as("select name, source, target_percent, window_days from slos where id = $1 and project_id = $2").bind(slo_id).bind(project).fetch_optional(&st.pg).await?;
                let (name, source, target, days) = r.ok_or_else(|| bad("SLO không còn tồn tại"))?;
                let src: SloSource = serde_json::from_value(source).map_err(|e| Error::Internal(e.into()))?;
                let s = query::slo_status(st, project, &src, target, days).await?;
                s.burn_1h
                    .map(|b| Eval {
                        group: format!("slo={name}"),
                        value: b,
                        hit: b >= *burn_rate,
                        detail: format!("Burn rate 1 giờ {} (ngưỡng {}), ngân sách lỗi còn {}%", fmt(b), fmt(*burn_rate), fmt(s.budget_left.unwrap_or(0.0))),
                    })
                    .into_iter()
                    .collect()
            }
        })
    }
}

#[derive(sqlx::FromRow, Clone)]
struct Rule {
    id: Uuid,
    project_id: Uuid,
    name: String,
    config: Value,
    severity: String,
    for_secs: i32,
    renotify_secs: i32,
    notify_resolved: bool,
    message: String,
    policy_id: Option<Uuid>,
    project: String,
    brand: Option<String>,
}

pub async fn tick(st: &St) -> Result<()> {
    let rules: Vec<Rule> = sqlx::query_as(
        "select r.id, r.project_id, r.name, r.config, r.severity, r.for_secs, r.renotify_secs, r.notify_resolved, r.message, r.policy_id, p.name as project,
                nullif(par.brand->>'name', '') as brand
         from alert_rules r join projects p on p.id = r.project_id join orgs o on o.id = p.org_id left join orgs par on par.id = o.parent_id
         where r.enabled and o.status = 'active' and (r.last_eval_at is null or r.last_eval_at < now() - interval '25 seconds')
         order by r.last_eval_at nulls first limit 5000",
    )
    .fetch_all(&st.pg)
    .await?;
    futures_util::stream::iter(rules)
        .for_each_concurrent(12, |r| async move {
            let res = eval_rule(st, &r).await;
            let err = res.err().map(|e| e.message()).unwrap_or_default();
            if !err.is_empty() {
                tracing::warn!(rule = %r.id, error = err, "đánh giá cảnh báo lỗi");
            }
            let _ = exec!(&st.pg, "update alert_rules set last_eval_at = now(), last_error = $2 where id = $1", r.id, vmonitor_common::text::truncate(&err, 500));
        })
        .await;
    escalate(st).await
}

/// Một bước leo thang: sau `after_mins` phút kể từ bước trước mà chưa ai nhận thì báo tiếp.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub after_mins: i64,
    #[serde(default)]
    pub channel_ids: Vec<Uuid>,
    #[serde(default)]
    pub schedule_ids: Vec<Uuid>,
}

/// Số giây chờ tới bước thứ `n` (đếm liên tục qua các vòng lặp); `None` khi đã hết.
pub fn step_delay(steps: &[Step], repeats: i32, n: i32) -> Option<i64> {
    let len = steps.len() as i32;
    (len > 0 && n < len * (repeats + 1)).then(|| (steps[(n % len) as usize].after_mins * 60).max(if n >= len && n % len == 0 { 60 } else { 0 }))
}

type Due = (Uuid, i32, Value, i32, Value);

/// Báo bước kế tiếp cho sự cố chưa được nhận xử lý. Đang tạm tắt cảnh báo thì chờ tới khi hết hạn tắt.
async fn escalate(st: &St) -> Result<()> {
    let due: Vec<Due> = sqlx::query_as(
        "select i.id, i.escalation_step, e.steps, e.repeats,
                jsonb_build_object('incident_id', i.id, 'rule_id', r.id, 'title', i.title, 'severity', i.severity, 'group', i.group_key, 'value', i.value, 'detail', i.detail,
                    'message', r.message, 'project', p.name, 'project_id', p.id, 'brand', coalesce(nullif(par.brand->>'name', ''), 'vMonitor Platform'))
         from incidents i join alert_rules r on r.id = i.rule_id join escalation_policies e on e.id = r.policy_id join projects p on p.id = i.project_id
              join orgs o on o.id = p.org_id left join orgs par on par.id = o.parent_id
         where i.status = 'open' and i.next_escalation_at <= now() and o.status = 'active'
           and not exists (select 1 from silences s where s.project_id = i.project_id and (s.rule_id is null or s.rule_id = i.rule_id)
                           and now() between s.starts_at and s.ends_at and (s.group_match = '' or position(s.group_match in i.group_key) > 0))
         order by i.next_escalation_at limit 500",
    )
    .fetch_all(&st.pg)
    .await?;
    for (id, n, steps, repeats, mut payload) in due {
        let steps: Vec<Step> = serde_json::from_value(steps).unwrap_or_default();
        let next = step_delay(&steps, repeats, n + 1);
        let mut tx = st.pg.begin().await?;
        // Người trực có thể vừa nhận xử lý: chỉ gửi khi sự cố vẫn đang chờ đúng bước này.
        let mine = exec!(
            &mut *tx,
            "update incidents set escalation_step = $2 + 1, next_escalation_at = now() + make_interval(secs => $3::float8) where id = $1 and status = 'open' and escalation_step = $2",
            id, n, next.map(|s| s as f64)
        )?;
        let Some(step) = (!steps.is_empty()).then(|| &steps[n as usize % steps.len()]).filter(|_| mine > 0) else {
            tx.commit().await?;
            continue;
        };
        payload["at"] = json!(Utc::now().to_rfc3339());
        payload["url"] = json!(format!("{}/#/p/{}/alerts/incidents/{id}", st.cfg.public_url.trim_end_matches('/'), payload["project_id"].as_str().unwrap_or("")));
        let project: Uuid = payload["project_id"].as_str().and_then(|s| s.parse().ok()).unwrap_or_default();
        let mut names: Vec<String> = sqlx::query_scalar(
            "with c as (select id, name from channels where id = any($1) and project_id = $2 and enabled),
                  n as (insert into notifications(project_id, channel_id, incident_id, event, payload) select $2, id, $3, 'escalate', $4 from c)
             select name from c",
        )
        .bind(&step.channel_ids)
        .bind(project)
        .bind(id)
        .bind(&payload)
        .fetch_all(&mut *tx)
        .await?;
        for m in crate::api::oncall::on_duty(&mut tx, project, &step.schedule_ids, Utc::now()).await? {
            for t in m.targets() {
                exec!(&mut *tx, "insert into notifications(project_id, incident_id, event, payload, target) values ($1,$2,'escalate',$3,$4)", project, id, &payload, json!(t))?;
            }
            names.push(m.name);
        }
        let who = if names.is_empty() { "không có ai nhận".to_string() } else { names.join(", ") };
        event(&mut tx, id, "escalated", &format!("Bước {}: {who}", n as usize % steps.len() + 1)).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Bắt đầu đồng hồ leo thang khi sự cố được báo lần đầu.
async fn start_escalation(tx: &mut sqlx::PgConnection, policy: Option<Uuid>, incident: Uuid) -> Result<()> {
    exec!(
        &mut *tx,
        "update incidents set next_escalation_at = now() + make_interval(mins => (select (steps->0->>'after_mins')::int from escalation_policies where id = $2)) where id = $1",
        incident, policy
    )?;
    Ok(())
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Move {
    None,
    Pending,
    Fire,
    Clear,
    Resolve,
}

/// Chuyển trạng thái: ok → pending → firing → ok.
pub fn transition(state: &str, hit: bool, held_secs: i64, for_secs: i64) -> Move {
    match (state, hit) {
        ("firing", true) => Move::None,
        ("firing", false) => Move::Resolve,
        ("pending", false) => Move::Clear,
        ("pending", true) if held_secs >= for_secs => Move::Fire,
        ("pending", true) => Move::None,
        (_, true) if for_secs == 0 => Move::Fire,
        (_, true) => Move::Pending,
        _ => Move::None,
    }
}

async fn eval_rule(st: &St, r: &Rule) -> Result<()> {
    let cfg: RuleConfig = serde_json::from_value(r.config.clone()).map_err(|e| bad(format!("Cấu hình luật hỏng: {e}")))?;
    let mut evals = cfg.evaluate(st, r.project_id).await?;
    let states: Vec<(String, String, DateTime<Utc>)> =
        sqlx::query_as("select group_key, state, since from alert_states where rule_id = $1 and state <> 'ok'").bind(r.id).fetch_all(&st.pg).await?;
    let mut states: HashMap<String, (String, DateTime<Utc>)> = states.into_iter().map(|(g, s, t)| (g, (s, t))).collect();
    // Nhóm đang cảnh báo nhưng không còn dữ liệu: metric giữ nguyên tối đa 24 giờ, loại khác coi như đã hết.
    let hold = matches!(cfg, RuleConfig::Metric { .. });
    for (g, (_, since)) in &states {
        if !evals.iter().any(|e| &e.group == g) && (!hold || Utc::now() - *since > chrono::Duration::hours(24)) {
            evals.push(Eval { group: g.clone(), value: 0.0, hit: false, detail: "Không còn dữ liệu".into() });
        }
    }
    let silences: Vec<String> = sqlx::query_scalar(
        "select group_match from silences where project_id = $1 and (rule_id is null or rule_id = $2) and now() between starts_at and ends_at",
    )
    .bind(r.project_id)
    .bind(r.id)
    .fetch_all(&st.pg)
    .await?;
    for e in evals {
        let (state, since) = states.remove(&e.group).unwrap_or(("ok".into(), Utc::now()));
        let mv = transition(&state, e.hit, (Utc::now() - since).num_seconds(), r.for_secs as i64);
        let silenced = silences.iter().any(|m| m.is_empty() || e.group.contains(m.as_str()));
        match mv {
            Move::None if state == "firing" => remind(st, r, &e, silenced).await?,
            Move::None => {}
            Move::Pending => set_state(st, r.id, &e, "pending").await?,
            Move::Clear => {
                exec!(&st.pg, "delete from alert_states where rule_id = $1 and group_key = $2", r.id, &e.group)?;
            }
            Move::Fire => fire(st, r, &e, silenced).await?,
            Move::Resolve => resolve(st, r, &e).await?,
        }
    }
    Ok(())
}

async fn set_state(st: &St, rule: Uuid, e: &Eval, s: &str) -> Result<()> {
    exec!(
        &st.pg,
        "insert into alert_states(rule_id, group_key, state, value) values ($1,$2,$3,$4)
         on conflict (rule_id, group_key) do update set state = excluded.state, value = excluded.value, since = now()",
        rule, &e.group, s, e.value
    )?;
    Ok(())
}

fn title(r: &Rule, e: &Eval) -> String {
    if e.group.is_empty() { r.name.clone() } else { format!("{} ({})", r.name, e.group) }
}

async fn enqueue(st: &St, tx: &mut sqlx::PgConnection, r: &Rule, e: &Eval, incident: Uuid, event: &str) -> Result<u64> {
    let payload = json!({
        "incident_id": incident, "rule_id": r.id, "title": title(r, e), "severity": r.severity, "group": e.group, "value": e.value,
        "detail": e.detail, "message": r.message, "project": r.project, "project_id": r.project_id,
        "brand": r.brand.as_deref().unwrap_or("vMonitor Platform"), "at": Utc::now().to_rfc3339(),
        "url": format!("{}/#/p/{}/alerts/incidents/{incident}", st.cfg.public_url.trim_end_matches('/'), r.project_id),
    });
    Ok(exec!(
        &mut *tx,
        "insert into notifications(project_id, channel_id, incident_id, event, payload)
         select $1, c.id, $2, $3, $4 from rule_channels rc join channels c on c.id = rc.channel_id where rc.rule_id = $5 and c.enabled",
        r.project_id, incident, event, payload, r.id
    )?)
}

async fn event(tx: &mut sqlx::PgConnection, incident: Uuid, kind: &str, msg: &str) -> Result<()> {
    exec!(&mut *tx, "insert into incident_events(incident_id, kind, message) values ($1,$2,$3)", incident, kind, msg)?;
    Ok(())
}

async fn fire(st: &St, r: &Rule, e: &Eval, silenced: bool) -> Result<()> {
    let mut tx = st.pg.begin().await?;
    exec!(
        &mut *tx,
        "insert into alert_states(rule_id, group_key, state, value) values ($1,$2,'firing',$3)
         on conflict (rule_id, group_key) do update set state = 'firing', value = excluded.value, since = now()",
        r.id, &e.group, e.value
    )?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "insert into incidents(project_id, rule_id, group_key, title, detail, severity, value, last_notified_at)
         values ($1,$2,$3,$4,$5,$6,$7, case when $8 then null else now() end)
         on conflict (rule_id, group_key) where status <> 'resolved' do nothing returning id",
    )
    .bind(r.project_id)
    .bind(r.id)
    .bind(&e.group)
    .bind(title(r, e))
    .bind(&e.detail)
    .bind(&r.severity)
    .bind(e.value)
    .bind(silenced)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = id {
        event(&mut tx, id, "opened", &e.detail).await?;
        if silenced {
            event(&mut tx, id, "silenced", "Không gửi thông báo do đang trong lịch tắt cảnh báo").await?;
        } else {
            let n = enqueue(st, &mut tx, r, e, id, "firing").await?;
            start_escalation(&mut tx, r.policy_id, id).await?;
            event(&mut tx, id, "notified", &format!("Gửi tới {n} kênh")).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Nhắc lại sự cố chưa được xác nhận, và gửi thông báo đầu tiên khi lịch tắt cảnh báo kết thúc.
async fn remind(st: &St, r: &Rule, e: &Eval, silenced: bool) -> Result<()> {
    if silenced {
        return Ok(());
    }
    let mut tx = st.pg.begin().await?;
    let id: Option<(Uuid, bool)> = sqlx::query_as(
        "update incidents i set last_notified_at = now(), value = $3 from (select id, last_notified_at is null as first from incidents
            where rule_id = $1 and group_key = $2 and status = 'open' for update) o
         where i.id = o.id and (o.first or ($4 > 0 and i.last_notified_at < now() - make_interval(secs => $4)))
         returning i.id, o.first",
    )
    .bind(r.id)
    .bind(&e.group)
    .bind(e.value)
    .bind(r.renotify_secs)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, first)) = id {
        let n = enqueue(st, &mut tx, r, e, id, if first { "firing" } else { "renotify" }).await?;
        if first {
            start_escalation(&mut tx, r.policy_id, id).await?;
        }
        event(&mut tx, id, "notified", &format!("Gửi tới {n} kênh")).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn resolve(st: &St, r: &Rule, e: &Eval) -> Result<()> {
    let mut tx = st.pg.begin().await?;
    exec!(&mut *tx, "delete from alert_states where rule_id = $1 and group_key = $2", r.id, &e.group)?;
    let id: Option<(Uuid, bool)> = sqlx::query_as(
        "update incidents set status = 'resolved', resolved_at = now() where rule_id = $1 and group_key = $2 and status <> 'resolved'
         returning id, last_notified_at is not null",
    )
    .bind(r.id)
    .bind(&e.group)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, told)) = id {
        event(&mut tx, id, "resolved", &e.detail).await?;
        // Chưa từng báo sự cố thì không báo phục hồi.
        if told && r.notify_resolved {
            enqueue(st, &mut tx, r, e, id, "resolved").await?;
            // Báo cả những nơi được gọi trong lúc leo thang, trừ kênh đã nằm trong luật.
            exec!(
                &mut *tx,
                "insert into notifications(project_id, channel_id, target, incident_id, event, payload)
                 select distinct on (n.channel_id, n.target) n.project_id, n.channel_id, n.target, n.incident_id, 'resolved', l.payload
                 from notifications n left join lateral (select payload from notifications where incident_id = $1 and event = 'resolved' limit 1) x on true
                      cross join lateral (select coalesce(x.payload, n.payload || jsonb_build_object('detail', $3::text, 'at', now())) as payload) l
                 where n.incident_id = $1 and n.event = 'escalate' and (n.channel_id is null or n.channel_id not in (select channel_id from rule_channels where rule_id = $2))",
                id, r.id, &e.detail
            )?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Đóng sự cố khi luật bị xóa hoặc tắt, để không còn sự cố mồ côi.
pub async fn close_rule(st: &St, rule: Uuid, actor: &str) -> Result<()> {
    let ids = rows!(&st.pg, "update incidents set status = 'resolved', resolved_at = now() where rule_id = $1 and status <> 'resolved' returning id", rule)?;
    for i in ids {
        let id: Option<Uuid> = i["id"].as_str().and_then(|s| s.parse().ok());
        exec!(&st.pg, "insert into incident_events(incident_id, kind, actor, message) values ($1,'resolved',$2,'Luật cảnh báo đã tắt hoặc bị xóa')", id, actor)?;
    }
    exec!(&st.pg, "delete from alert_states where rule_id = $1", rule)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine() {
        assert_eq!(transition("ok", true, 0, 0), Move::Fire);
        assert_eq!(transition("ok", true, 0, 60), Move::Pending);
        assert_eq!(transition("pending", true, 30, 60), Move::None);
        assert_eq!(transition("pending", true, 60, 60), Move::Fire);
        assert_eq!(transition("pending", false, 30, 60), Move::Clear);
        assert_eq!(transition("firing", true, 0, 0), Move::None);
        assert_eq!(transition("firing", false, 0, 0), Move::Resolve);
        assert_eq!(transition("ok", false, 0, 0), Move::None);
    }

    #[test]
    fn escalation_order() {
        let s = |m| Step { after_mins: m, channel_ids: vec![], schedule_ids: vec![] };
        let l = [s(0), s(10)];
        assert_eq!((0..5).map(|n| step_delay(&l, 1, n)).collect::<Vec<_>>(), [Some(0), Some(600), Some(60), Some(600), None]);
        assert_eq!(step_delay(&l, 0, 2), None);
        assert_eq!(step_delay(&[], 3, 0), None);
    }

    #[test]
    fn config_shape() {
        let c: RuleConfig = serde_json::from_value(json!({"kind":"metric","query":{"name":"cpu","agg":"avg","group_by":["host"]},"condition":"gt","threshold":80})).unwrap();
        assert!(c.validate().is_ok() && c.kind() == "metric" && !c.is_advanced());
        let c: RuleConfig = serde_json::from_value(json!({"kind":"log","query":"level:error","condition":"anomaly","threshold":3})).unwrap();
        assert!(c.validate().is_err());
    }
}
