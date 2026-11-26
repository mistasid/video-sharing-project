mod auth;
mod config;
mod downloader;
mod error;
mod models;
mod monitor;
mod pipeline;
mod routes;
mod slugify;
mod storage;
mod storage_servers;
mod transcode;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::DefaultBodyLimit;
use sqlx::postgres::PgPoolOptions;
use tokio::task::AbortHandle;
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use config::Config;

/// Registry of currently-running background encode/download jobs, keyed by
/// video id, so the admin queue can cancel one in flight.
pub type JobRegistry = Arc<Mutex<HashMap<Uuid, AbortHandle>>>;

#[derive(Clone)]
pub struct AppState {
    pub db: sqlx::PgPool,
    pub s3: aws_sdk_s3::Client,
    pub cfg: Arc<Config>,
    pub jobs: JobRegistry,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();

    let cfg = Config::from_env();

    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&cfg.database_url)
        .await?;
    sqlx::migrate!("./migrations").run(&db).await?;

    let s3 = storage::build_s3_client(&cfg).await;
    storage::ensure_bucket(&s3, &cfg.s3_bucket).await?;

    tokio::fs::create_dir_all(&cfg.upload_tmp_dir).await?;

    let bind_addr = cfg.bind_addr.clone();
    let max_upload_bytes = cfg.max_upload_bytes;

    let state = AppState {
        db,
        s3,
        cfg: Arc::new(cfg),
        jobs: Arc::new(Mutex::new(HashMap::new())),
    };

    let app = routes::build_router()
        .nest_service("/static", ServeDir::new("static"))
        .layer(DefaultBodyLimit::max(max_upload_bytes))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    tracing::info!("listening on {bind_addr}");
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
