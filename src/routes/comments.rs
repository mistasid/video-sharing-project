use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::post;
use axum::{Form, Router};
use uuid::Uuid;

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::models::{CommentForm, VoteForm};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/watch/{id}/comments", post(add_comment))
        .route("/watch/{id}/vote", post(vote))
}

async fn video_slug(state: &AppState, id: Uuid) -> AppResult<String> {
    sqlx::query_scalar::<_, String>("SELECT slug FROM videos WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

async fn add_comment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Form(form): Form<CommentForm>,
) -> AppResult<impl IntoResponse> {
    let body = form.body.trim().to_string();
    let slug = video_slug(&state, id).await?;

    if !body.is_empty() {
        sqlx::query("INSERT INTO comments (video_id, user_id, body) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(user.id)
            .bind(&body)
            .execute(&state.db)
            .await?;
    }

    Ok(Redirect::to(&format!("/watch/{id}-{slug}")))
}

async fn vote(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Form(form): Form<VoteForm>,
) -> AppResult<impl IntoResponse> {
    let slug = video_slug(&state, id).await?;
    let value = if form.value >= 0 { 1i16 } else { -1i16 };

    let existing = sqlx::query_scalar::<_, i16>(
        "SELECT value FROM video_votes WHERE video_id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?;

    let mut tx = state.db.begin().await?;

    if existing == Some(value) {
        sqlx::query("DELETE FROM video_votes WHERE video_id = $1 AND user_id = $2")
            .bind(id)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO video_votes (video_id, user_id, value) VALUES ($1, $2, $3) \
             ON CONFLICT (video_id, user_id) DO UPDATE SET value = EXCLUDED.value",
        )
        .bind(id)
        .bind(user.id)
        .bind(value)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query(
        "UPDATE videos SET \
            likes = (SELECT COUNT(*) FROM video_votes WHERE video_id = $1 AND value = 1), \
            dislikes = (SELECT COUNT(*) FROM video_votes WHERE video_id = $1 AND value = -1) \
         WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Redirect::to(&format!("/watch/{id}-{slug}")))
}
