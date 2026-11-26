use askama::Template;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::Router;
use uuid::Uuid;

use crate::auth::CurrentUser;
use crate::error::{render, AppError, AppResult};
use crate::models::{User, Video};
use crate::storage;
use crate::storage_servers;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/account", get(account_page))
        .route("/account/videos/{id}/delete", post(delete_own_video))
}

#[derive(Template)]
#[template(path = "account.html")]
struct AccountTemplate {
    current_user: Option<User>,
    videos: Vec<Video>,
    storage_used_label: String,
}

async fn account_page(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> AppResult<impl IntoResponse> {
    let videos = sqlx::query_as::<_, Video>(
        "SELECT * FROM videos WHERE owner_id = $1 ORDER BY created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;

    let storage_used_label = format!(
        "{:.1} MB",
        user.storage_used_bytes as f64 / (1024.0 * 1024.0)
    );

    render(AccountTemplate {
        current_user: Some(user),
        videos,
        storage_used_label,
    })
}

async fn delete_own_video(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let video = sqlx::query_as::<_, Video>("SELECT * FROM videos WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;

    if video.owner_id != user.id {
        return Err(AppError::Forbidden);
    }

    let dest = storage_servers::for_video(&state, video.storage_server_id).await;
    storage::delete_prefix(&dest.client, &dest.bucket, &format!("videos/{id}"))
        .await
        .map_err(AppError::Other)?;

    sqlx::query("DELETE FROM videos WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    sqlx::query("UPDATE users SET storage_used_bytes = GREATEST(storage_used_bytes - $2, 0) WHERE id = $1")
        .bind(user.id)
        .bind(video.size_bytes)
        .execute(&state.db)
        .await?;

    Ok(Redirect::to("/account"))
}
