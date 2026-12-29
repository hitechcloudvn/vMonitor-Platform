//! Client ClickHouse tối giản qua HTTP: tham số luôn được bind phía server.

use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::{fmt::Write, time::Duration};

#[derive(Clone)]
pub struct Ch {
    http: reqwest::Client,
    url: String,
    user: String,
    password: String,
    db: String,
}

/// Danh sách tham số có tên cho truy vấn.
#[derive(Default, Clone, Debug)]
pub struct Params(Vec<(String, String)>);

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    /// Thêm tham số có tên cố định, dùng trong SQL là `{name:Type}`.
    pub fn set(mut self, name: &str, v: impl ToString) -> Self {
        self.0.push((name.into(), escape(&v.to_string())));
        self
    }

    /// Thêm tham số ẩn danh kiểu String và trả về placeholder.
    pub fn string(&mut self, v: &str) -> String {
        self.push(v, "String")
    }

    pub fn float(&mut self, v: f64) -> String {
        self.push(&v.to_string(), "Float64")
    }

    fn push(&mut self, v: &str, ty: &str) -> String {
        let name = format!("a{}", self.0.len());
        self.0.push((name.clone(), escape(v)));
        format!("{{{name}:{ty}}}")
    }
}

/// Giá trị tham số được ClickHouse đọc theo định dạng TSV.
fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r").replace('\0', "\\0")
}

impl Ch {
    pub fn new(c: &Config) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(60)).build()?,
            url: c.clickhouse_url.trim_end_matches('/').into(),
            user: c.clickhouse_user.clone(),
            password: c.clickhouse_password.clone(),
            db: c.clickhouse_db.clone(),
        })
    }

    async fn send(&self, query: &[(&str, &str)], params: &Params, body: Vec<u8>) -> Result<String> {
        let ps: Vec<(String, &str)> = params.0.iter().map(|(k, v)| (format!("param_{k}"), v.as_str())).collect();
        let r = self
            .http
            .post(&self.url)
            .header("X-ClickHouse-User", &self.user)
            .header("X-ClickHouse-Key", &self.password)
            // Alias trùng tên cột (`any(level) AS level`) không được thay vào WHERE.
            .query(&[("database", self.db.as_str()), ("prefer_column_name_to_alias", "1")])
            .query(query)
            .query(&ps)
            .body(body)
            .send()
            .await
            .context("không kết nối được ClickHouse")?;
        let ok = r.status().is_success();
        let failed = r.headers().contains_key("x-clickhouse-exception-code");
        let text = r.text().await?;
        if !ok || failed {
            bail!("ClickHouse: {}", vmonitor_common::text::truncate(&text, 600));
        }
        Ok(text)
    }

    pub async fn migrate(&self) -> Result<()> {
        for stmt in include_str!("schema_ch.sql").split(";\n").map(str::trim).filter(|s| !s.is_empty()) {
            self.send(&[], &Params::new(), stmt.as_bytes().to_vec()).await?;
        }
        Ok(())
    }

    pub async fn exec(&self, sql: &str, params: &Params) -> Result<()> {
        self.send(&[], params, sql.as_bytes().to_vec()).await.map(|_| ())
    }

    /// Truy vấn chỉ đọc, có giới hạn thời gian và bộ nhớ để một khách hàng không chiếm hết tài nguyên.
    pub async fn query(&self, sql: &str, params: &Params) -> Result<Vec<Value>> {
        let text = self
            .send(
                &[
                    ("readonly", "2"),
                    ("max_execution_time", "25"),
                    ("max_memory_usage", "4000000000"),
                    ("max_result_rows", "100000"),
                    ("result_overflow_mode", "break"),
                    ("wait_end_of_query", "1"),
                    ("output_format_json_quote_64bit_integers", "0"),
                    ("output_format_json_quote_denormals", "0"),
                    ("default_format", "JSONEachRow"),
                ],
                params,
                sql.as_bytes().to_vec(),
            )
            .await?;
        text.lines().map(|l| Ok(serde_json::from_str(l)?)).collect()
    }

    pub async fn one(&self, sql: &str, params: &Params) -> Result<Value> {
        Ok(self.query(sql, params).await?.into_iter().next().unwrap_or(Value::Null))
    }

    /// Ghi theo lô. ClickHouse gom các lô nhỏ (async insert) và chỉ xác nhận khi đã ghi đĩa.
    pub async fn insert<T: Serialize>(&self, table: &str, rows: &[T]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut body = String::with_capacity(rows.len() * 256);
        for r in rows {
            writeln!(body, "{}", serde_json::to_string(r)?)?;
        }
        let q = format!("INSERT INTO {table} FORMAT JSONEachRow");
        self.send(
            &[
                ("query", &q),
                ("async_insert", "1"),
                ("wait_for_async_insert", "1"),
                ("async_insert_busy_timeout_max_ms", "500"),
                ("date_time_input_format", "best_effort"),
            ],
            &Params::new(),
            body.into_bytes(),
        )
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_are_escaped() {
        let mut p = Params::new();
        assert_eq!(p.string("a\tb\\"), "{a0:String}");
        assert_eq!(p.0[0].1, "a\\tb\\\\");
    }
}
