// Kết quả truy vấn SQL là bộ giá trị có kiểu ghi ngay tại chỗ, tách thành kiểu riêng chỉ khó đọc hơn.
#![allow(clippy::type_complexity)]

mod access;
mod alerting;
mod api;
mod archive;
mod auth;
mod billing;
mod ch;
mod config;
mod crypto;
mod db;
mod error;
mod ingest;
mod logmetrics;
mod logquery;
mod netguard;
mod notify;
mod openapi;
mod pipeline;
mod query;
mod quota;
mod report;
mod s3;
mod settings;
mod state;
mod web;
mod worker;

// Bộ cấp phát của musl chậm khi nhiều luồng; bản phát hành liên kết tĩnh nên dùng mimalloc.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::{bail, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderValue, StatusCode},
    routing::{get, post},
    Json, Router,
};
use clap::{Parser, Subcommand};
use config::Config;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use state::{App, St};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tower_http::{catch_panic::CatchPanicLayer, compression::CompressionLayer, cors, set_header::SetResponseHeaderLayer};

#[derive(Parser)]
#[command(name = "vmonitor-server", version, about = "vMonitor Platform: Metric, Log, Synthetic và vAPM")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Chạy server (tự cập nhật schema khi khởi động).
    Serve(Box<Config>),
    /// Tạo tổ chức nền tảng và quản trị viên đầu tiên. Mật khẩu đọc từ VM_ADMIN_PASSWORD.
    CreateAdmin {
        #[command(flatten)]
        cfg: Box<Config>,
        #[arg(long)]
        email: String,
    },
    /// Sinh khóa cho VM_MASTER_KEY.
    GenKey,
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_env("VM_LOG").unwrap_or_else(|_| "info,sqlx=warn".into());
    if std::env::var("VM_LOG_FORMAT").as_deref() == Ok("json") {
        tracing_subscriber::fmt().json().with_env_filter(filter).init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
    #[allow(deprecated)] // ring không có trao đổi khóa hậu lượng tử, đổi lại build không cần cmake
    let _ = rustls::crypto::ring::default_provider().install_default();
    match Cli::parse().cmd {
        Cmd::GenKey => {
            println!("{}", crypto::token(""));
            Ok(())
        }
        Cmd::CreateAdmin { cfg, email } => create_admin(connect(*cfg).await?, &email).await,
        Cmd::Serve(cfg) => serve(connect(*cfg).await?).await,
    }
}

async fn connect(cfg: Config) -> Result<St> {
    let sealer = crypto::Sealer::new(&cfg.master_key)?;
    let pg = PgPoolOptions::new()
        .max_connections(30)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&cfg.database_url)
        .await
        .context("không kết nối được PostgreSQL")?;
    sqlx::migrate!().run(&pg).await.context("cập nhật schema PostgreSQL")?;
    let ch = ch::Ch::new(&cfg)?;
    // ClickHouse trong Docker Compose có thể sẵn sàng chậm hơn server.
    for i in 0.. {
        match ch.migrate().await {
            Ok(()) => break,
            Err(e) if i < 15 => {
                tracing::warn!(error = format!("{e:#}"), "chờ ClickHouse");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e.context("cập nhật schema ClickHouse")),
        }
    }
    Ok(Arc::new(App {
        cfg,
        pg,
        ch,
        sealer,
        quota_cache: Default::default(),
        ingest_cache: Default::default(),
        pipeline_cache: Default::default(),
        logmetric_cache: Default::default(),
        status_cache: Default::default(),
        month_usage: Default::default(),
        pending_usage: Default::default(),
        known: Default::default(),
        rate: Default::default(),
    }))
}

async fn create_admin(st: St, email: &str) -> Result<()> {
    let any = |e: error::Error| anyhow::anyhow!(e.message());
    let email = api::email(email).map_err(any)?;
    let password = std::env::var("VM_ADMIN_PASSWORD").context("đặt mật khẩu qua biến môi trường VM_ADMIN_PASSWORD")?;
    let hash = api::account::hash_password(password).await.map_err(any)?;
    let exists: bool = sqlx::query_scalar("select exists(select 1 from memberships m join orgs o on o.id = m.org_id where o.kind = 'platform' and m.role = 'owner')").fetch_one(&st.pg).await?;
    if exists {
        bail!("nền tảng đã có quản trị viên; hãy thêm người mới trong console");
    }
    let mut tx = st.pg.begin().await?;
    let org: uuid::Uuid = match sqlx::query_scalar("select id from orgs where kind = 'platform'").fetch_optional(&mut *tx).await? {
        Some(id) => id,
        None => sqlx::query_scalar("insert into orgs(kind, name, slug) values ('platform', 'HiTechCloud', 'platform') returning id").fetch_one(&mut *tx).await?,
    };
    let user: uuid::Uuid = sqlx::query_scalar("insert into users(email, name, password_hash) values ($1, 'Quản trị viên', $2) returning id").bind(&email).bind(hash).fetch_one(&mut *tx).await?;
    exec!(&mut *tx, "insert into memberships(org_id, user_id, role) values ($1,$2,'owner')", org, user)?;
    tx.commit().await?;
    println!("Đã tạo quản trị viên {email}");
    Ok(())
}

async fn health(State(st): State<St>) -> (StatusCode, Json<serde_json::Value>) {
    let pg = sqlx::query("select 1").execute(&st.pg).await.is_ok();
    let ch = st.ch.query("SELECT 1 AS x", &ch::Params::new()).await.is_ok();
    let code = if pg && ch { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (code, Json(json!({"postgres": pg, "clickhouse": ch, "version": env!("CARGO_PKG_VERSION")})))
}

fn app(st: St) -> Router {
    let api = api::router()
        .fallback(|| async { error::not_found() })
        .layer(DefaultBodyLimit::max(2 << 20))
        .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-store")));
    // Chỉ endpoint RUM mở CORS vì trình duyệt của khách gọi từ tên miền bất kỳ, không kèm cookie.
    let rum = Router::new()
        .route("/rum/v1/events", post(ingest::rum::collect))
        .layer(cors::CorsLayer::new().allow_origin(cors::Any).allow_methods([axum::http::Method::POST]).allow_headers([header::CONTENT_TYPE]))
        .layer(DefaultBodyLimit::max(1 << 20));
    let ingest = Router::new()
        .route("/v1/traces", post(ingest::otlp::http_traces))
        .route("/v1/logs", post(ingest::otlp::http_logs))
        .route("/v1/metrics", post(ingest::otlp::http_metrics))
        .route("/api/v1/write", post(ingest::prom::remote_write))
        .route("/ingest/v1/metrics", post(ingest::agent::metrics))
        .route("/ingest/v1/logs", post(ingest::agent::logs))
        .route("/ingest/v1/events", post(api::extras::ingest_event))
        .layer(DefaultBodyLimit::max(20 << 20));
    let v1 = api::v1(st.clone())
        .fallback(|| async { error::not_found() })
        .layer(DefaultBodyLimit::max(2 << 20))
        .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-store")));
    // Trang trạng thái, dashboard chia sẻ và heartbeat không cần đăng nhập.
    let open = Router::new().nest("/api/public", api::public()).merge(api::heartbeats::ping_routes()).layer(DefaultBodyLimit::max(64 << 10));
    Router::new()
        .nest("/api/console", api)
        .nest("/api/v1", v1)
        .merge(open)
        .merge(ingest)
        .merge(rum)
        .route("/healthz", get(health))
        .fallback(web::asset)
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::overriding(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::overriding(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer")))
        .layer(CatchPanicLayer::new())
        .with_state(st)
}

async fn serve(st: St) -> Result<()> {
    worker::start(&st);
    if !st.cfg.grpc_listen.is_empty() {
        let addr: SocketAddr = st.cfg.grpc_listen.parse().context("VM_GRPC_LISTEN")?;
        let s = st.clone();
        tokio::spawn(async move {
            if let Err(e) = ingest::otlp::serve_grpc(s, addr).await {
                tracing::error!(error = format!("{e:#}"), "OTLP/gRPC dừng");
                std::process::exit(1);
            }
        });
        tracing::info!(%addr, "OTLP/gRPC sẵn sàng");
    }
    let l = tokio::net::TcpListener::bind(&st.cfg.listen).await.with_context(|| format!("không mở được {}", st.cfg.listen))?;
    tracing::info!(addr = %l.local_addr()?, "vMonitor sẵn sàng");
    axum::serve(l, app(st.clone()).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        })
        .await?;
    // Ghi nốt lượng dùng còn trong bộ nhớ để không thất thoát cước.
    if let Err(e) = ingest::flush_usage(&st).await {
        tracing::error!(error = e.message(), "ghi lượng dùng khi tắt lỗi");
    }
    Ok(())
}
