use std::path::PathBuf;

use axum::extract::{Multipart, Path, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::post;
use axum::Router;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::models::Video;
use crate::{storage, storage_servers, transcode, AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/watch/{id}/subtitles", post(add_subtitle))
        .route("/watch/{id}/subtitles/{sub_id}/delete", post(delete_subtitle))
}

async fn owns_or_admin(state: &AppState, video_id: Uuid, user: &crate::models::User) -> AppResult<Video> {
    let video = sqlx::query_as::<_, Video>("SELECT * FROM videos WHERE id = $1")
        .bind(video_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;

    if video.owner_id != user.id && !user.is_admin() {
        return Err(AppError::Forbidden);
    }
    Ok(video)
}

async fn add_subtitle(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(video_id): Path<Uuid>,
    mut multipart: Multipart,
) -> AppResult<impl IntoResponse> {
    let video = owns_or_admin(&state, video_id, &user).await?;

    let mut language = "en".to_string();
    let mut label = "English".to_string();
    let mut srt_path: Option<PathBuf> = None;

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
            "language" => {
                let v = field.text().await.map_err(|e| AppError::BadRequest(e.to_string()))?;
                if !v.trim().is_empty() {
                    language = v.trim().to_string();
                }
            }
            "label" => {
                let v = field.text().await.map_err(|e| AppError::BadRequest(e.to_string()))?;
                if !v.trim().is_empty() {
                    label = v.trim().to_string();
                }
            }
            "file" => {
                let dest = PathBuf::from(&state.cfg.upload_tmp_dir)
                    .join(format!("subtitle-{video_id}-{}.srt", Uuid::new_v4()));
                let mut out = tokio::fs::File::create(&dest)
                    .await
                    .map_err(|e| AppError::Other(e.into()))?;
                let mut total = 0usize;
                while let Some(chunk) = field
                    .chunk()
                    .await
                    .map_err(|e| AppError::BadRequest(e.to_string()))?
                {
                    total += chunk.len();
                    if total > 5 * 1024 * 1024 {
                        let _ = tokio::fs::remove_file(&dest).await;
                        return Err(AppError::BadRequest("Subtitle file is too large.".to_string()));
                    }
                    out.write_all(&chunk).await.map_err(|e| AppError::Other(e.into()))?;
                }
                out.flush().await.map_err(|e| AppError::Other(e.into()))?;
                srt_path = Some(dest);
            }
            _ => {}
        }
    }

    let Some(srt_path) = srt_path else {
        return Err(AppError::BadRequest("No subtitle file was uploaded.".to_string()));
    };

    let vtt_path = srt_path.with_extension("vtt");
    let convert_result =
        transcode::convert_srt_to_vtt(&state.cfg.ffmpeg_path, &srt_path, &vtt_path).await;
    let _ = tokio::fs::remove_file(&srt_path).await;
    convert_result.map_err(AppError::Other)?;

    let dest = storage_servers::for_video(&state, video.storage_server_id).await;
    let sub_id = Uuid::new_v4();
    let vtt_key = format!("videos/{video_id}/subtitles/{sub_id}.vtt");
    storage::upload_file(&dest.client, &dest.bucket, &vtt_key, &vtt_path)
        .await
        .map_err(AppError::Other)?;
    let _ = tokio::fs::remove_file(&vtt_path).await;

    sqlx::query(
        "INSERT INTO video_subtitles (id, video_id, language, label, vtt_key) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(sub_id)
    .bind(video_id)
    .bind(&language)
    .bind(&label)
    .bind(&vtt_key)
    .execute(&state.db)
    .await?;

    Ok(Redirect::to(&format!("/watch/{video_id}-{}", video.slug)))
}

async fn delete_subtitle(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((video_id, sub_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    let video = owns_or_admin(&state, video_id, &user).await?;

    let vtt_key: Option<String> =
        sqlx::query_scalar("SELECT vtt_key FROM video_subtitles WHERE id = $1 AND video_id = $2")
            .bind(sub_id)
            .bind(video_id)
            .fetch_optional(&state.db)
            .await?;

    if let Some(vtt_key) = vtt_key {
        let dest = storage_servers::for_video(&state, video.storage_server_id).await;
        let _ = storage::delete_object(&dest.client, &dest.bucket, &vtt_key).await;
    }

    sqlx::query("DELETE FROM video_subtitles WHERE id = $1 AND video_id = $2")
        .bind(sub_id)
        .bind(video_id)
        .execute(&state.db)
        .await?;

    Ok(Redirect::to(&format!("/watch/{video_id}-{}", video.slug)))
}
