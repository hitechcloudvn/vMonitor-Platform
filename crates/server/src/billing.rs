//! Tính cước đăng ký dịch vụ. Khách của đại lý được tính cho đại lý theo giá sau chiết khấu.

use crate::{
    error::{bad, not_found, Result},
    exec,
    settings::{self, Billing},
    state::St,
};
use chrono::{DateTime, Months, Utc};
use uuid::Uuid;

/// Tiền Việt không có phần lẻ nên làm tròn đến đồng.
pub fn discounted(list: i64, percent: f64) -> i64 {
    (list as f64 * (1.0 - percent / 100.0)).round() as i64
}

pub fn vat(subtotal: i64, percent: f64) -> i64 {
    (subtotal as f64 * percent / 100.0).round() as i64
}

#[derive(sqlx::FromRow)]
struct SubRow {
    status: String,
    period_end: Option<DateTime<Utc>>,
    price: Option<i64>,
    plan_name: String,
    org_id: Uuid,
    org_name: String,
    reseller_id: Option<Uuid>,
    discount: f64,
}

/// Mở kỳ tiếp theo cho một đăng ký và lập hóa đơn trả trước. Trả về id hóa đơn nếu có phát sinh tiền.
pub async fn open_period(st: &St, sub: Uuid) -> Result<Option<Uuid>> {
    let cfg: Billing = settings::load(st, "billing").await?;
    let mut tx = st.pg.begin().await?;
    let s: SubRow = sqlx::query_as(
        "select s.status, s.period_end, coalesce(s.price_override, p.price_vnd) as price, p.name as plan_name, o.id as org_id, o.name as org_name,
                r.id as reseller_id, coalesce(r.discount_percent, 0)::float8 as discount
         from subscriptions s join plans p on p.id = s.plan_id join orgs o on o.id = s.org_id
         left join orgs r on r.id = o.parent_id and r.kind = 'reseller'
         where s.id = $1 for update of s",
    )
    .bind(sub)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(not_found)?;
    let now = Utc::now();
    let start = match (s.status.as_str(), s.period_end) {
        // Kỳ hiện tại còn hiệu lực: tiến trình khác vừa gia hạn.
        ("active", Some(e)) if e > now => return Ok(None),
        ("active", Some(e)) => e,
        _ => now,
    };
    let Some(price) = s.price else {
        return Err(bad("Gói theo báo giá cần nhập đơn giá trước khi kích hoạt"));
    };
    let end = start.checked_add_months(Months::new(1)).unwrap_or(start);
    exec!(
        &mut *tx,
        "update subscriptions set status = 'active', started_at = coalesce(started_at, $2), period_end = $3 where id = $1",
        sub, start, end
    )?;
    let amount = discounted(price, s.discount);
    let mut invoice = None;
    if amount > 0 {
        let tax = vat(amount, cfg.vat_percent);
        let id: Uuid = sqlx::query_scalar(
            "insert into invoices(number, org_id, subtotal_vnd, vat_percent, vat_vnd, total_vnd, due_at)
             values ('VM' || to_char(now(), 'YYYYMM') || '-' || lpad(nextval('invoice_seq')::text, 6, '0'), $1, $2, $3::float8::numeric, $4, $5, now() + make_interval(days => $6))
             returning id",
        )
        .bind(s.reseller_id.unwrap_or(s.org_id))
        .bind(amount)
        .bind(cfg.vat_percent)
        .bind(tax)
        .bind(amount + tax)
        .bind(cfg.due_days as i32)
        .fetch_one(&mut *tx)
        .await?;
        exec!(
            &mut *tx,
            "insert into invoice_items(invoice_id, subscription_id, description, period_start, period_end, list_vnd, amount_vnd) values ($1,$2,$3,$4,$5,$6,$7)",
            id, sub, format!("{} - {}", s.plan_name, s.org_name), start, end, price, amount
        )?;
        invoice = Some(id);
    }
    tx.commit().await?;
    st.quota_cache.remove(&s.org_id);
    Ok(invoice)
}

/// Gia hạn các đăng ký đến kỳ, đóng các đăng ký không tự gia hạn.
pub async fn renew_due(st: &St) -> Result<()> {
    exec!(&st.pg, "update subscriptions set status = 'cancelled' where status = 'active' and not auto_renew and period_end <= now()")?;
    let due: Vec<Uuid> = sqlx::query_scalar(
        "select s.id from subscriptions s join orgs o on o.id = s.org_id
         where s.status = 'active' and s.auto_renew and s.period_end <= now() and o.status = 'active'",
    )
    .fetch_all(&st.pg)
    .await?;
    for id in due {
        if let Err(e) = open_period(st, id).await {
            tracing::error!(subscription = %id, error = e.message(), "gia hạn thất bại");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money() {
        assert_eq!(discounted(1_490_000, 20.0), 1_192_000);
        assert_eq!(discounted(390_000, 12.5), 341_250);
        assert_eq!(vat(1_192_000, 10.0), 119_200);
        assert_eq!(vat(333, 8.0), 27);
    }
}
