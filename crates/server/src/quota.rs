//! Hạn mức hiệu lực của tổ chức, gộp từ mọi gói đang hoạt động.

use crate::{
    error::{quota, Result},
    state::St,
};
use serde_json::{Map, Value};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const UNLIMITED: i64 = -1;

#[derive(Clone, Debug, Default)]
pub struct Quotas(pub Map<String, Value>);

impl Quotas {
    pub fn get(&self, k: &str) -> i64 {
        self.0.get(k).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn has(&self, feature: &str) -> bool {
        self.get(feature) != 0
    }

    pub fn allows(&self, k: &str, wanted_total: i64) -> bool {
        let q = self.get(k);
        q == UNLIMITED || wanted_total <= q
    }

    /// Số ngày giữ dữ liệu của một loại telemetry, tối thiểu 1 ngày.
    pub fn retention(&self, signal: &str) -> i64 {
        self.get(&format!("retention_{signal}")).max(1)
    }

    pub fn require(&self, feature: &str, label: &str) -> Result<()> {
        if self.has(feature) {
            Ok(())
        } else {
            Err(quota(format!("Gói dịch vụ hiện tại chưa bao gồm {label}. Vui lòng nâng cấp gói.")))
        }
    }

    pub fn check(&self, k: &str, wanted_total: i64, label: &str) -> Result<()> {
        if self.allows(k, wanted_total) {
            Ok(())
        } else {
            Err(quota(format!("Đã đạt hạn mức {label} của gói ({}). Vui lòng nâng cấp gói.", self.get(k))))
        }
    }

    pub fn merge(&mut self, other: &Map<String, Value>) {
        for (k, v) in other {
            let Some(v) = v.as_i64() else { continue };
            let merged = match self.0.get(k).and_then(Value::as_i64) {
                None => v,
                Some(cur) => {
                    if k == "min_interval_secs" {
                        cur.min(v)
                    } else if cur == UNLIMITED || v == UNLIMITED {
                        UNLIMITED
                    } else if k.starts_with("retention_") || matches!(k.as_str(), "locations" | "users") || is_flag(k) {
                        cur.max(v)
                    } else {
                        cur + v
                    }
                }
            };
            self.0.insert(k.clone(), merged.into());
        }
    }
}

fn is_flag(k: &str) -> bool {
    matches!(
        k,
        "sms" | "slack" | "scenario" | "pipeline" | "iam_groups" | "custom_dashboards" | "archive" | "rehydrate" | "slo"
            | "advanced_alerts"
    )
}

/// Hạn mức hiệu lực, cache 15 giây.
pub async fn effective(st: &St, org: Uuid) -> Result<Quotas> {
    if let Some(e) = st.quota_cache.get(&org) {
        if e.0.elapsed() < Duration::from_secs(15) {
            return Ok(e.1.clone());
        }
    }
    let list: Vec<(Value, Value)> = sqlx::query_as(
        "select p.quotas, s.quotas_override from subscriptions s join plans p on p.id = s.plan_id
         where s.org_id = $1 and s.status = 'active' and (s.period_end is null or s.period_end > now())",
    )
    .bind(org)
    .fetch_all(&st.pg)
    .await?;
    let mut q = Quotas::default();
    for (base, over) in list {
        let mut one = base.as_object().cloned().unwrap_or_default();
        one.extend(over.as_object().cloned().unwrap_or_default());
        q.merge(&one);
    }
    st.quota_cache.insert(org, (Instant::now(), q.clone()));
    Ok(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merging_plans() {
        let mut q = Quotas::default();
        q.merge(json!({"checks":10,"retention_log":7,"min_interval_secs":300,"sms":1}).as_object().unwrap());
        q.merge(json!({"checks":25,"retention_log":15,"min_interval_secs":60,"sms":1}).as_object().unwrap());
        assert_eq!((q.get("checks"), q.get("retention_log"), q.get("min_interval_secs"), q.get("sms")), (35, 15, 60, 1));
        q.merge(json!({"checks":-1}).as_object().unwrap());
        assert!(q.allows("checks", 1_000_000));
        assert!(!q.allows("log_gb", 1));
        assert!(!q.has("pipeline"));
    }
}
