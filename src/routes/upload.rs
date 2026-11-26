use std::path::PathBuf;

use askama::Template;
use axum::extract::{Multipart, Path, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::auth::{CurrentUser, OptionalUser};
use crate::error::{render, AppError, AppResult};
use crate::models::{Category, User, UrlUploadForm};
use crate::slugify::slugify;
use crate::{pipeline, AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/upload", get(upload_form).post(upload_submit))
        .route("/upload/url", post(upload_from_url))
        .route("/api/videos/{id}/status", get(video_status))
}

#[derive(Template)]
#[template(path = "upload.html")]
struct UploadTemplate {
    current_user: Option<User>,
    categories: Vec<Category>,
    error: Option<String>,
}

async fn upload_form(
    State(state): State<AppState>,
    OptionalUser(current_user): OptionalUser,
) -> AppResult<axum::response::Response> {
    let Some(user) = current_user else {
        return Ok(Redirect::to("/login").into_response());
    };

    let categories = sqlx::query_as::<_, Category>("SELECT * FROM categories ORDER BY name")
        .fetch_all(&state.db)
        .await?;

    let html = render(UploadTemplate {
        current_user: Some(user),
        categories,
        error: None,
    })?;
    Ok(html.into_response())
}

async fn upload_submit(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    mut multipart: Multipart,
) -> AppResult<axum::response::Response> {
    let mut title = String::new();
    let mut description = String::new();
    let mut category_id: Option<Uuid> = None;
    let mut saved_path: Option<PathBuf> = None;
    let video_id = Uuid::new_v4();

    tokio::fs::create_dir_all(&state.cfg.upload_tmp_dir)
        .await
        .map_err(|e| AppError::Other(e.into()))?;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(e.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();

        match name.as_str() {
            "title" => {
                title = field
                    .text()
                    .await
                    .map_err(|e| AppError::BadRequest(e.to_string()))?;
            }
            "description" => {
                description = field
                    .text()
                    .await
                    .map_err(|e| AppError::BadRequest(e.to_string()))?;
            }
            "category_id" => {
                let raw = field
                    .text()
                    .await
                    .map_err(|e| AppError::BadRequest(e.to_string()))?;
                category_id = Uuid::parse_str(raw.trim()).ok();
            }
            "file" => {
                let dest = PathBuf::from(&state.cfg.upload_tmp_dir)
                    .join(format!("upload-{video_id}.bin"));
                let mut out = tokio::fs::File::create(&dest)
                    .await
                    .map_err(|e| AppError::Other(e.into()))?;

                let mut total: usize = 0;
                while let Some(chunk) = field
                    .chunk()
                    .await
                    .map_err(|e| AppError::BadRequest(e.to_string()))?
                {
                    total += chunk.len();
                    if total > state.cfg.max_upload_bytes {
                        let _ = tokio::fs::remove_file(&dest).await;
                        return Err(AppError::BadRequest("File is too large.".to_string()));
                    }
                    out.write_all(&chunk)
                        .await
                        .map_err(|e| AppError::Other(e.into()))?;
                }
                out.flush().await.map_err(|e| AppError::Other(e.into()))?;
                saved_path = Some(dest);
            }
            _ => {}
        }
    }

    let title = title.trim().to_string();
    let Some(saved_path) = saved_path else {
        return Err(AppError::BadRequest("No file was uploaded.".to_string()));
    };
    if title.is_empty() {
        let _ = tokio::fs::remove_file(&saved_path).await;
        return Err(AppError::BadRequest("Title is required.".to_string()));
    }

    let slug = slugify(&title);

    sqlx::query(
        "INSERT INTO videos (id, owner_id, category_id, title, description, slug, status) \
         VALUES ($1, $2, $3, $4, $5, $6, 'processing')",
    )
    .bind(video_id)
    .bind(user.id)
    .bind(category_id)
    .bind(&title)
    .bind(&description)
    .bind(&slug)
    .execute(&state.db)
    .await?;

    let handle = tokio::spawn(pipeline::process_video(state.clone(), video_id, saved_path));
    state.jobs.lock().unwrap().insert(video_id, handle.abort_handle());

    Ok(Redirect::to(&format!("/watch/{video_id}-{slug}")).into_response())
}

async fn upload_from_url(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Form(form): Form<UrlUploadForm>,
) -> AppResult<impl IntoResponse> {
    let title = form.title.trim().to_string();
    let source_url = form.source_url.trim().to_string();

    if title.is_empty() {
        return Err(AppError::BadRequest("Title is required.".to_string()));
    }
    if !(source_url.starts_with("http://") || source_url.starts_with("https://")) {
        return Err(AppError::BadRequest(
            "Please provide a valid http(s) URL.".to_string(),
        ));
    }

    let category_id = Uuid::parse_str(form.category_id.trim()).ok();
    let video_id = Uuid::new_v4();
    let slug = slugify(&title);

    tokio::fs::create_dir_all(&state.cfg.upload_tmp_dir)
        .await
        .map_err(|e| AppError::Other(e.into()))?;

    sqlx::query(
        "INSERT INTO videos (id, owner_id, category_id, title, description, slug, status, stage, source_url) \
         VALUES ($1, $2, $3, $4, $5, $6, 'processing', 'queued', $7)",
    )
    .bind(video_id)
    .bind(user.id)
    .bind(category_id)
    .bind(&title)
    .bind(form.description.trim())
    .bind(&slug)
    .bind(&source_url)
    .execute(&state.db)
    .await?;

    let handle = tokio::spawn(pipeline::process_video_from_url(
        state.clone(),
        video_id,
        source_url,
    ));
    state.jobs.lock().unwrap().insert(video_id, handle.abort_handle());

    Ok(Redirect::to(&format!("/watch/{video_id}-{slug}")))
}

async fn video_status(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let row = sqlx::query_as::<_, (String, Option<String>, String, i16, Option<f32>, Option<i64>)>(
        "SELECT status, error_message, stage, progress_percent, current_fps, speed_bytes_per_sec \
         FROM videos WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;

    Ok(Json(json!({
        "status": row.0,
        "error": row.1,
        "stage": row.2,
        "progress": row.3,
        "fps": row.4,
        "speed_bytes_per_sec": row.5,
    })))
}
