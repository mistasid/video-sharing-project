use askama::Template;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde_json::json;
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::{render, AppError, AppResult};
use crate::models::{AddStorageServerForm, AdSettings, AdSettingsForm, StorageServer, User};
use crate::monitor;
use crate::pipeline;
use crate::storage;
use crate::storage_servers;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin", get(dashboard))
        .route("/admin/videos", get(videos_list))
        .route("/admin/videos/{id}/delete", post(delete_video))
        .route("/admin/users", get(users_list))
        .route("/admin/users/{id}/ban", post(toggle_ban))
        .route("/admin/users/{id}/promote", post(toggle_admin))
        .route("/admin/queue", get(queue_page))
        .route("/admin/queue/{id}/cancel", post(cancel_job))
        .route("/admin/monitor", get(monitor_page))
        .route("/api/admin/monitor", get(monitor_json))
        .route("/api/admin/queue", get(queue_json))
        .route("/admin/storage", get(storage_page).post(add_storage_server))
        .route("/admin/storage/{id}/delete", post(delete_storage_server))
        .route("/admin/storage/{id}/toggle-active", post(toggle_storage_active))
        .route("/admin/storage/{id}/make-primary", post(make_storage_primary))
        .route("/admin/storage/{id}/test", post(test_storage_server))
        .route("/admin/ads", get(ads_page).post(update_ads))
}

struct Stats {
    total_users: i64,
    total_videos: i64,
    processing_videos: i64,
    failed_videos: i64,
    total_storage_label: String,
}

#[derive(Template)]
#[template(path = "admin_dashboard.html")]
struct DashboardTemplate {
    current_user: Option<User>,
    stats: Stats,
}

async fn dashboard(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
) -> AppResult<impl IntoResponse> {
    let total_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db)
        .await?;
    let total_videos: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM videos")
        .fetch_one(&state.db)
        .await?;
    let processing_videos: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM videos WHERE status = 'processing'")
            .fetch_one(&state.db)
            .await?;
    let failed_videos: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM videos WHERE status = 'failed'")
            .fetch_one(&state.db)
            .await?;
    let total_storage: i64 =
        sqlx::query_scalar("SELECT COALESCE(SUM(size_bytes), 0)::bigint FROM videos")
            .fetch_one(&state.db)
            .await?;

    let stats = Stats {
        total_users,
        total_videos,
        processing_videos,
        failed_videos,
        total_storage_label: format!("{:.2} GB", total_storage as f64 / (1024.0 * 1024.0 * 1024.0)),
    };

    render(DashboardTemplate {
        current_user: Some(admin),
        stats,
    })
}

struct VideoRow {
    id: Uuid,
    title: String,
    slug: String,
    status: String,
    views: i64,
    owner_username: String,
}

#[derive(Template)]
#[template(path = "admin_videos.html")]
struct VideosTemplate {
    current_user: Option<User>,
    videos: Vec<VideoRow>,
}

async fn videos_list(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
) -> AppResult<impl IntoResponse> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, String, i64, String)>(
        "SELECT v.id, v.title, v.slug, v.status, v.views, u.username \
         FROM videos v JOIN users u ON u.id = v.owner_id \
         ORDER BY v.created_at DESC LIMIT 500",
    )
    .fetch_all(&state.db)
    .await?;

    let videos = rows
        .into_iter()
        .map(|(id, title, slug, status, views, owner_username)| VideoRow {
            id,
            title,
            slug,
            status,
            views,
            owner_username,
        })
        .collect();

    render(VideosTemplate {
        current_user: Some(admin),
        videos,
    })
}

async fn delete_video(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let video = sqlx::query_as::<_, crate::models::Video>("SELECT * FROM videos WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    let (size_bytes, owner_id) = (video.size_bytes, video.owner_id);

    let dest = storage_servers::for_video(&state, video.storage_server_id).await;
    storage::delete_prefix(&dest.client, &dest.bucket, &format!("videos/{id}"))
        .await
        .map_err(AppError::Other)?;

    sqlx::query("DELETE FROM videos WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    sqlx::query("UPDATE users SET storage_used_bytes = GREATEST(storage_used_bytes - $2, 0) WHERE id = $1")
        .bind(owner_id)
        .bind(size_bytes)
        .execute(&state.db)
        .await?;

    Ok(Redirect::to("/admin/videos"))
}

#[derive(Template)]
#[template(path = "admin_users.html")]
struct UsersTemplate {
    current_user: Option<User>,
    users: Vec<User>,
}

async fn users_list(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
) -> AppResult<impl IntoResponse> {
    let users = sqlx::query_as::<_, User>("SELECT * FROM users ORDER BY created_at DESC LIMIT 500")
        .fetch_all(&state.db)
        .await?;

    render(UsersTemplate {
        current_user: Some(admin),
        users,
    })
}

async fn toggle_ban(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    sqlx::query("UPDATE users SET is_banned = NOT is_banned WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Redirect::to("/admin/users"))
}

async fn toggle_admin(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    sqlx::query(
        "UPDATE users SET role = CASE WHEN role = 'admin' THEN 'user' ELSE 'admin' END WHERE id = $1",
    )
    .bind(id)
    .execute(&state.db)
    .await?;
    Ok(Redirect::to("/admin/users"))
}

struct QueueRow {
    id: Uuid,
    title: String,
    owner_username: String,
    source_url: Option<String>,
}

#[derive(Template)]
#[template(path = "admin_queue.html")]
struct QueueTemplate {
    current_user: Option<User>,
    jobs: Vec<QueueRow>,
}

async fn queue_page(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
) -> AppResult<impl IntoResponse> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, Option<String>)>(
        "SELECT v.id, v.title, u.username, v.source_url \
         FROM videos v JOIN users u ON u.id = v.owner_id \
         WHERE v.status = 'processing' ORDER BY v.created_at ASC",
    )
    .fetch_all(&state.db)
    .await?;

    let jobs = rows
        .into_iter()
        .map(|(id, title, owner_username, source_url)| QueueRow {
            id,
            title,
            owner_username,
            source_url,
        })
        .collect();

    render(QueueTemplate {
        current_user: Some(admin),
        jobs,
    })
}

async fn queue_json(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let rows = sqlx::query_as::<_, (Uuid, String, i16, Option<f32>, Option<i64>)>(
        "SELECT id, stage, progress_percent, current_fps, speed_bytes_per_sec \
         FROM videos WHERE status = 'processing'",
    )
    .fetch_all(&state.db)
    .await?;

    let items: Vec<_> = rows
        .into_iter()
        .map(|(id, stage, progress, fps, speed)| {
            json!({
                "id": id,
                "stage": stage,
                "progress": progress,
                "fps": fps,
                "speed_bytes_per_sec": speed,
            })
        })
        .collect();

    Ok(Json(json!({ "jobs": items })))
}

async fn cancel_job(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let video = sqlx::query_as::<_, crate::models::Video>("SELECT * FROM videos WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;

    if video.status != "processing" {
        return Err(AppError::BadRequest(
            "That job has already finished.".to_string(),
        ));
    }

    if let Some(handle) = state.jobs.lock().unwrap().remove(&id) {
        handle.abort();
    }

    // Best-effort cleanup of anything the job may have left behind.
    let _ = tokio::fs::remove_file(pipeline::input_path_for(&state, id)).await;
    let _ = tokio::fs::remove_dir_all(
        std::path::PathBuf::from(&state.cfg.upload_tmp_dir).join(format!("work-{id}")),
    )
    .await;
    let dest = storage_servers::for_video(&state, video.storage_server_id).await;
    let _ = storage::delete_prefix(&dest.client, &dest.bucket, &format!("videos/{id}")).await;

    sqlx::query("DELETE FROM videos WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    Ok(Redirect::to("/admin/queue"))
}

#[derive(Template)]
#[template(path = "admin_monitor.html")]
struct MonitorTemplate {
    current_user: Option<User>,
    snap: monitor::SystemSnapshot,
}

async fn monitor_page(AdminUser(admin): AdminUser) -> AppResult<impl IntoResponse> {
    let snap = monitor::snapshot().await;
    render(MonitorTemplate {
        current_user: Some(admin),
        snap,
    })
}

async fn monitor_json(AdminUser(_admin): AdminUser) -> AppResult<Json<serde_json::Value>> {
    let snap = monitor::snapshot().await;
    Ok(Json(json!({
        "cpu_percent": snap.cpu_percent,
        "cpu_count": snap.cpu_count,
        "mem_used_bytes": snap.mem_used_bytes,
        "mem_total_bytes": snap.mem_total_bytes,
        "mem_percent": snap.mem_percent(),
        "disk_used_bytes": snap.disk_used_bytes,
        "disk_total_bytes": snap.disk_total_bytes,
        "disk_percent": snap.disk_percent(),
        "uptime_label": snap.uptime_label(),
        "load_avg_1": snap.load_avg_1,
        "load_avg_5": snap.load_avg_5,
        "load_avg_15": snap.load_avg_15,
    })))
}

#[derive(Template)]
#[template(path = "admin_storage.html")]
struct StorageTemplate {
    current_user: Option<User>,
    servers: Vec<StorageServer>,
    error: Option<String>,
}

async fn storage_page(AdminUser(admin): AdminUser, State(state): State<AppState>) -> AppResult<impl IntoResponse> {
    let servers = sqlx::query_as::<_, StorageServer>("SELECT * FROM storage_servers ORDER BY created_at ASC")
        .fetch_all(&state.db)
        .await?;

    render(StorageTemplate {
        current_user: Some(admin),
        servers,
        error: None,
    })
}

async fn add_storage_server(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Form(form): Form<AddStorageServerForm>,
) -> AppResult<impl IntoResponse> {
    let name = form.name.trim().to_string();
    let endpoint = form.endpoint.trim().trim_end_matches('/').to_string();
    let public_endpoint = form.public_endpoint.trim().trim_end_matches('/').to_string();
    let region = form.region.trim().to_string();
    let bucket = form.bucket.trim().to_string();
    let access_key = form.access_key.trim().to_string();
    let secret_key = form.secret_key.trim().to_string();

    if name.is_empty() || endpoint.is_empty() || public_endpoint.is_empty() || bucket.is_empty()
        || access_key.is_empty() || secret_key.is_empty()
    {
        let servers = sqlx::query_as::<_, StorageServer>("SELECT * FROM storage_servers ORDER BY created_at ASC")
            .fetch_all(&state.db)
            .await?;
        return Ok(render(StorageTemplate {
            current_user: Some(admin),
            servers,
            error: Some("All fields except region are required.".to_string()),
        })?
        .into_response());
    }

    let region = if region.is_empty() { "us-east-1".to_string() } else { region };

    sqlx::query(
        "INSERT INTO storage_servers (name, endpoint, public_endpoint, region, bucket, access_key, secret_key) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&name)
    .bind(&endpoint)
    .bind(&public_endpoint)
    .bind(&region)
    .bind(&bucket)
    .bind(&access_key)
    .bind(&secret_key)
    .execute(&state.db)
    .await?;

    Ok(Redirect::to("/admin/storage").into_response())
}

async fn delete_storage_server(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    // Videos already on this server keep their storage_server_id as NULL
    // (ON DELETE SET NULL) and simply fall back to the default storage for
    // future reads/deletes - their existing files are not touched here.
    sqlx::query("DELETE FROM storage_servers WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Redirect::to("/admin/storage"))
}

async fn toggle_storage_active(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    sqlx::query("UPDATE storage_servers SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Redirect::to("/admin/storage"))
}

async fn make_storage_primary(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE storage_servers SET is_primary = false")
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE storage_servers SET is_primary = true, is_active = true WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/storage"))
}

async fn test_storage_server(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let server = sqlx::query_as::<_, StorageServer>("SELECT * FROM storage_servers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;

    let client = storage::build_s3_client_raw(&server.endpoint, &server.region, &server.access_key, &server.secret_key);
    match storage::ensure_bucket(&client, &server.bucket).await {
        Ok(()) => Ok(Json(json!({ "ok": true, "message": "Connected and bucket is ready." }))),
        Err(e) => Ok(Json(json!({ "ok": false, "message": e.to_string() }))),
    }
}

async fn fetch_ad_settings(state: &AppState) -> AppResult<AdSettings> {
    Ok(
        sqlx::query_as::<_, AdSettings>("SELECT * FROM ad_settings WHERE id = true")
            .fetch_one(&state.db)
            .await?,
    )
}

#[derive(Template)]
#[template(path = "admin_ads.html")]
struct AdsTemplate {
    current_user: Option<User>,
    settings: AdSettings,
}

async fn ads_page(AdminUser(admin): AdminUser, State(state): State<AppState>) -> AppResult<impl IntoResponse> {
    let settings = fetch_ad_settings(&state).await?;
    render(AdsTemplate {
        current_user: Some(admin),
        settings,
    })
}

async fn update_ads(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Form(form): Form<AdSettingsForm>,
) -> AppResult<impl IntoResponse> {
    let ads_enabled = form.ads_enabled.is_some();
    let anti_adblock_enabled = form.anti_adblock_enabled.is_some();
    let vast_tag_url = form.vast_tag_url.trim();
    let vast_tag_url = if vast_tag_url.is_empty() { None } else { Some(vast_tag_url) };
    let message = form.anti_adblock_message.trim();

    sqlx::query(
        "UPDATE ad_settings SET ads_enabled = $1, vast_tag_url = $2, anti_adblock_enabled = $3, \
         anti_adblock_message = $4, updated_at = now() WHERE id = true",
    )
    .bind(ads_enabled)
    .bind(vast_tag_url)
    .bind(anti_adblock_enabled)
    .bind(message)
    .execute(&state.db)
    .await?;

    Ok(Redirect::to("/admin/ads"))
}
