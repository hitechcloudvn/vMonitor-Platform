//! Lưu trữ log dài hạn trên vStorage (S3) và nạp lại để tìm kiếm.

use crate::{
    error::Error,
    exec,
    ingest::{log_row, now_ms},
    logquery,
    pipeline::LogRecord,
    quota,
    s3::{Bucket, Credentials},
    state::St,
};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::io::{BufRead, Read, Write};
use uuid::Uuid;

const PAGE: usize = 50_000;

fn any(e: Error) -> anyhow::Error {
    anyhow!(e.message())
}

#[derive(sqlx::FromRow)]
struct Cfg {
    project_id: Uuid,
    org_id: Uuid,
    endpoint: String,
    region: String,
    bucket: String,
    prefix: String,
    credentials_enc: Vec<u8>,
    archived_until: DateTime<Utc>,
}

const CFG: &str = "select a.project_id, p.org_id, a.endpoint, a.region, a.bucket, a.prefix, a.credentials_enc, a.archived_until
    from archive_configs a join projects p on p.id = a.project_id join orgs o on o.id = p.org_id";

impl Cfg {
    fn bucket(&self, st: &St) -> Result<Bucket> {
        Ok(Bucket {
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            cred: st.sealer.open_json::<Credentials>(&self.credentials_enc)?,
            allow_private: st.cfg.allow_private_egress,
        })
    }
}

/// Xuất từng giờ đã khép lại. Chờ thêm 15 phút để log đến muộn kịp vào.
pub async fn export_due(st: &St) -> Result<()> {
    let list: Vec<Cfg> = sqlx::query_as(&format!("{CFG} where a.enabled and o.status = 'active' and a.archived_until < now() - interval '75 minutes'")).fetch_all(&st.pg).await?;
    for c in list {
        if !quota::effective(st, c.org_id).await.map_err(any)?.has("archive") {
            continue;
        }
        let mut hour = c.archived_until;
        let mut err = String::new();
        for _ in 0..48 {
            if hour + Duration::minutes(75) > Utc::now() {
                break;
            }
            if let Err(e) = export_hour(st, &c, hour).await {
                err = format!("{e:#}");
                tracing::warn!(project = %c.project_id, error = err, "lưu trữ log lỗi");
                break;
            }
            hour += Duration::hours(1);
        }
        exec!(
            &st.pg,
            "update archive_configs set archived_until = $2, last_error = $3 where project_id = $1 and archived_until = $4",
            c.project_id, hour, vmonitor_common::text::truncate(&err, 500), c.archived_until
        )?;
    }
    Ok(())
}

async fn export_hour(st: &St, c: &Cfg, hour: DateTime<Utc>) -> Result<()> {
    let bucket = c.bucket(st)?;
    let (from, to) = (hour.timestamp_millis(), (hour + Duration::hours(1)).timestamp_millis());
    let mut after: (i64, Uuid) = (from - 1, Uuid::nil());
    for part in 0.. {
        let p = crate::ch::Params::new().set("p", c.project_id).set("from", from).set("to", to).set("ats", after.0).set("aid", after.1);
        let rows = st
            .ch
            .query(
                &format!(
                    "SELECT toString(id) AS id, toUnixTimestamp64Milli(logs.ts) AS ts, level, source, host, service, body, attrs, trace_id, span_id FROM logs
                     WHERE project_id = {{p:UUID}} AND logs.ts >= fromUnixTimestamp64Milli({{from:Int64}}) AND logs.ts < fromUnixTimestamp64Milli({{to:Int64}}) AND rehydration IS NULL
                       AND (logs.ts, logs.id) > (fromUnixTimestamp64Milli({{ats:Int64}}), {{aid:UUID}}) ORDER BY logs.ts, logs.id LIMIT {PAGE}"
                ),
                &p,
            )
            .await?;
        let Some(last) = rows.last() else { break };
        after = (last["ts"].as_i64().unwrap_or(to), last["id"].as_str().unwrap_or("").parse()?);
        let n = rows.len();
        let gz = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
            for r in rows {
                writeln!(e, "{r}")?;
            }
            Ok(e.finish()?)
        })
        .await??;
        let prefix = c.prefix.trim_matches('/');
        let key = format!(
            "{}{}/{}-{part:04}.ndjson.gz",
            if prefix.is_empty() { String::new() } else { format!("{prefix}/") },
            c.project_id,
            hour.format("%Y/%m/%d/%H")
        );
        let size = gz.len() as i64;
        bucket.put(&key, gz).await?;
        exec!(
            &st.pg,
            "insert into archive_files(project_id, hour, object_key, row_count, byte_count) values ($1,$2,$3,$4,$5)
             on conflict (project_id, object_key) do update set row_count = excluded.row_count, byte_count = excluded.byte_count, created_at = now()",
            c.project_id, hour, &key, n as i64, size
        )?;
        if n < PAGE {
            break;
        }
    }
    Ok(())
}

/// Ghi, đọc và xóa một object thử để xác nhận cấu hình.
pub async fn test_bucket(b: &Bucket, prefix: &str) -> Result<()> {
    let key = format!("{}/vmonitor-test-{}", prefix.trim_matches('/'), Uuid::new_v4()).trim_start_matches('/').to_string();
    b.put(&key, b"ok".to_vec()).await?;
    let got = b.get(&key).await;
    let _ = b.delete(&key).await;
    if got? != b"ok" {
        return Err(anyhow!("đọc lại dữ liệu không khớp"));
    }
    Ok(())
}

/// Chạy một yêu cầu nạp lại. Bộ gọi giữ khóa nên không có hai tiến trình cùng chạy.
pub async fn rehydrate_next(st: &St) -> Result<bool> {
    // Yêu cầu 'running' ở đây là của tiến trình đã chết giữa chừng.
    let job: Option<(Uuid, Uuid, DateTime<Utc>, DateTime<Utc>, String, i32)> = sqlx::query_as(
        "update rehydrations set status = 'running' where id = (select id from rehydrations where status in ('queued','running') order by created_at limit 1)
         returning id, project_id, from_ts, to_ts, query, keep_days",
    )
    .fetch_optional(&st.pg)
    .await?;
    let Some((id, project, from, to, q, keep)) = job else { return Ok(false) };
    let r = rehydrate(st, id, project, from, to, &q, keep).await;
    match r {
        Ok(n) => exec!(&st.pg, "update rehydrations set status = 'done', row_count = $2, finished_at = now() where id = $1", id, n)?,
        Err(e) => {
            let _ = purge(st, project, id).await;
            exec!(&st.pg, "update rehydrations set status = 'failed', error = $2, finished_at = now() where id = $1", id, vmonitor_common::text::truncate(&format!("{e:#}"), 500))?
        }
    };
    Ok(true)
}

pub async fn purge(st: &St, project: Uuid, id: Uuid) -> Result<()> {
    st.ch
        .exec("DELETE FROM logs WHERE project_id = {p:UUID} AND rehydration = {r:UUID}", &crate::ch::Params::new().set("p", project).set("r", id))
        .await
}

async fn rehydrate(st: &St, id: Uuid, project: Uuid, from: DateTime<Utc>, to: DateTime<Utc>, q: &str, keep: i32) -> Result<i64> {
    purge(st, project, id).await?;
    let c: Cfg = sqlx::query_as(&format!("{CFG} where a.project_id = $1")).bind(project).fetch_optional(&st.pg).await?.ok_or_else(|| anyhow!("chưa cấu hình vStorage"))?;
    let bucket = c.bucket(st)?;
    let expr = std::sync::Arc::new(logquery::parse(q).map_err(|e| anyhow!(e))?);
    // Phần còn trong hạn nóng vẫn tìm được trực tiếp; nạp lại sẽ tạo bản trùng.
    let hot = now_ms() - quota::effective(st, c.org_id).await.map_err(any)?.retention("log") * crate::query::DAY;
    let (from_ms, to_ms) = (from.timestamp_millis(), to.timestamp_millis().min(hot));
    let files: Vec<String> = sqlx::query_scalar("select object_key from archive_files where project_id = $1 and hour > $2 - interval '1 hour' and hour < $3 order by object_key")
        .bind(project)
        .bind(from)
        .bind(to)
        .fetch_all(&st.pg)
        .await?;
    let expires = Utc::now().timestamp() + keep as i64 * 86400;
    let mut total = 0;
    for f in files {
        let gz = bucket.get(&f).await?;
        let expr = expr.clone();
        let rows = tokio::task::spawn_blocking(move || -> Result<Vec<Value>> {
            let mut out = vec![];
            let limited = flate2::read::MultiGzDecoder::new(gz.as_slice()).take(4 << 30);
            for line in std::io::BufReader::new(limited).lines() {
                let r: LogRecord = serde_json::from_str(&line?)?;
                if r.ts >= from_ms && r.ts < to_ms && expr.matches(&r) {
                    out.push(log_row(project, &r, expires, Some(id)));
                }
            }
            Ok(out)
        })
        .await??;
        for chunk in rows.chunks(5000) {
            st.ch.insert("logs", chunk).await?;
        }
        total += rows.len() as i64;
    }
    Ok(total)
}
