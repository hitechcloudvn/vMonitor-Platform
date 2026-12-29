//! Macro truy vấn PostgreSQL trả JSON để các API đọc giữ được gọn.

/// `rows!(pool, "select ...", a, b)` trả `Vec<serde_json::Value>`.
/// Nhận cả câu lệnh có `RETURNING` vì truy vấn được bọc trong CTE.
#[macro_export]
macro_rules! rows {
    ($pool:expr, $sql:expr $(, $arg:expr)* $(,)?) => {
        sqlx::query_scalar::<_, serde_json::Value>(&format!("with t as ({}) select to_jsonb(t) from t", $sql))
            $(.bind($arg))*
            .fetch_all($pool)
            .await
    };
}

/// Như `rows!` nhưng trả `Option<Value>` của dòng đầu tiên.
#[macro_export]
macro_rules! row {
    ($pool:expr, $sql:expr $(, $arg:expr)* $(,)?) => {
        sqlx::query_scalar::<_, serde_json::Value>(&format!("with t as ({}) select to_jsonb(t) from t", $sql))
            $(.bind($arg))*
            .fetch_optional($pool)
            .await
    };
}

/// Thực thi và trả số dòng bị ảnh hưởng.
#[macro_export]
macro_rules! exec {
    ($pool:expr, $sql:expr $(, $arg:expr)* $(,)?) => {
        sqlx::query($sql)$(.bind($arg))*.execute($pool).await.map(|r| r.rows_affected())
    };
}

/// Lấy một giá trị vô hướng.
#[macro_export]
macro_rules! scalar {
    ($ty:ty, $pool:expr, $sql:expr $(, $arg:expr)* $(,)?) => {
        sqlx::query_scalar::<_, $ty>($sql)$(.bind($arg))*.fetch_optional($pool).await
    };
}
