use std::path::{Path, PathBuf};

use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{downloader, storage, storage_servers, transcode, AppState};

/// A snapshot of where a background job currently is, sent over a channel
/// to a dedicated writer task so ffmpeg's frequent progress lines don't
/// turn into one database write per line.
struct ProgressUpdate {
    stage: &'static str,
    progress: i16,
    fps: Option<f32>,
    speed_bytes_per_sec: Option<i64>,
}

fn work_dir_for(state: &AppState, video_id: Uuid) -> PathBuf {
    PathBuf::from(&state.cfg.upload_tmp_dir).join(format!("work-{video_id}"))
}

pub fn input_path_for(state: &AppState, video_id: Uuid) -> PathBuf {
    PathBuf::from(&state.cfg.upload_tmp_dir).join(format!("upload-{video_id}.bin"))
}

/// Entry point for a plain file upload: the file is already on disk.
pub async fn process_video(state: AppState, video_id: Uuid, input_path: PathBuf) {
    run_and_cleanup(state, video_id, input_path, None).await
}

/// Entry point for a "remote URL" upload: downloads the file first, then
/// runs the same encode pipeline.
pub async fn process_video_from_url(state: AppState, video_id: Uuid, url: String) {
    let input_path = input_path_for(&state, video_id);
    run_and_cleanup(state, video_id, input_path, Some(url)).await
}

async fn run_and_cleanup(state: AppState, video_id: Uuid, input_path: PathBuf, url: Option<String>) {
    if let Err(err) = run(&state, video_id, &input_path, url.as_deref()).await {
        tracing::error!("video {video_id} processing failed: {err:#}");
        let _ = sqlx::query(
            "UPDATE videos SET status = 'failed', stage = 'failed', error_message = $2 WHERE id = $1",
        )
        .bind(video_id)
        .bind(err.to_string())
        .execute(&state.db)
        .await;
    }

    let _ = tokio::fs::remove_file(&input_path).await;
    let work_dir = work_dir_for(&state, video_id);
    let _ = tokio::fs::remove_dir_all(&work_dir).await;
    state.jobs.lock().unwrap().remove(&video_id);
}

fn spawn_progress_writer(state: &AppState, video_id: Uuid) -> mpsc::UnboundedSender<ProgressUpdate> {
    let (tx, mut rx) = mpsc::unbounded_channel::<ProgressUpdate>();
    let db = state.db.clone();

    tokio::spawn(async move {
        while let Some(update) = rx.recv().await {
            let _ = sqlx::query(
                "UPDATE videos SET stage = $2, progress_percent = $3, current_fps = $4, \
                 speed_bytes_per_sec = $5 WHERE id = $1",
            )
            .bind(video_id)
            .bind(update.stage)
            .bind(update.progress)
            .bind(update.fps)
            .bind(update.speed_bytes_per_sec)
            .execute(&db)
            .await;
        }
    });

    tx
}

/// Remap a sub-stage's own 0-100 percent into this stage's slice of the
/// overall 0-100 progress bar.
fn remap(pct: u8, start: i16, end: i16) -> i16 {
    start + ((end - start) as i64 * pct as i64 / 100) as i16
}

async fn run(
    state: &AppState,
    video_id: Uuid,
    input_path: &Path,
    url: Option<&str>,
) -> anyhow::Result<()> {
    let tx = spawn_progress_writer(state, video_id);
    let work_dir = work_dir_for(state, video_id);
    tokio::fs::create_dir_all(&work_dir).await?;

    if let Some(url) = url {
        let _ = tx.send(ProgressUpdate {
            stage: "downloading",
            progress: 0,
            fps: None,
            speed_bytes_per_sec: None,
        });
        downloader::download_url(url, input_path, state.cfg.max_upload_bytes, |bps| {
            let _ = tx.send(ProgressUpdate {
                stage: "downloading",
                progress: 0,
                fps: None,
                speed_bytes_per_sec: Some(bps),
            });
        })
        .await?;
    }

    let _ = tx.send(ProgressUpdate {
        stage: "probing",
        progress: 2,
        fps: None,
        speed_bytes_per_sec: None,
    });
    let duration = transcode::probe_duration_seconds(&state.cfg.ffprobe_path, input_path).await?;
    let source_height = transcode::probe_video_height(&state.cfg.ffprobe_path, input_path)
        .await
        .unwrap_or(720);
    let thumb_at = (duration / 10).clamp(1, 10);

    let _ = tx.send(ProgressUpdate {
        stage: "thumbnail",
        progress: 5,
        fps: None,
        speed_bytes_per_sec: None,
    });
    let thumb_path = work_dir.join("thumbnail.jpg");
    transcode::generate_thumbnail(&state.cfg.ffmpeg_path, input_path, &thumb_path, thumb_at)
        .await?;

    let mp4_path = work_dir.join("video.mp4");
    transcode::transcode_to_mp4(
        &state.cfg.ffmpeg_path,
        input_path,
        &mp4_path,
        duration,
        |pct, fps| {
            let _ = tx.send(ProgressUpdate {
                stage: "encoding_mp4",
                progress: remap(pct, 5, 35),
                fps,
                speed_bytes_per_sec: None,
            });
        },
    )
    .await?;

    let hls_dir = work_dir.join("hls");
    let master_name = transcode::transcode_to_hls(
        &state.cfg.ffmpeg_path,
        input_path,
        &hls_dir,
        duration,
        source_height,
        |pct, fps| {
            let _ = tx.send(ProgressUpdate {
                stage: "encoding_hls",
                progress: remap(pct, 35, 90),
                fps,
                speed_bytes_per_sec: None,
            });
        },
    )
    .await?;

    let _ = tx.send(ProgressUpdate {
        stage: "uploading",
        progress: 90,
        fps: None,
        speed_bytes_per_sec: None,
    });

    let dest = storage_servers::for_upload(state).await;
    // Record the chosen server immediately (not just on success) so that if
    // this job is cancelled mid-upload, admin cleanup targets the right
    // storage backend instead of assuming the default one.
    let _ = sqlx::query("UPDATE videos SET storage_server_id = $2 WHERE id = $1")
        .bind(video_id)
        .bind(dest.server_id)
        .execute(&state.db)
        .await;

    let prefix = format!("videos/{video_id}");
    let thumb_key = format!("{prefix}/thumbnail.jpg");
    let mp4_key = format!("{prefix}/video.mp4");
    let hls_prefix = format!("{prefix}/hls");
    let hls_master_key = format!("{hls_prefix}/{master_name}");

    storage::upload_file(&dest.client, &dest.bucket, &thumb_key, &thumb_path).await?;
    storage::upload_file(&dest.client, &dest.bucket, &mp4_key, &mp4_path).await?;
    storage::upload_dir(&dest.client, &dest.bucket, &hls_prefix, &hls_dir).await?;

    let size_bytes = tokio::fs::metadata(input_path).await.map(|m| m.len() as i64).unwrap_or(0);

    let mut dbtx = state.db.begin().await?;

    sqlx::query(
        r#"UPDATE videos
           SET status = 'ready',
               stage = 'ready',
               progress_percent = 100,
               current_fps = NULL,
               speed_bytes_per_sec = NULL,
               duration_seconds = $2,
               size_bytes = $3,
               thumbnail_key = $4,
               mp4_key = $5,
               hls_master_key = $6,
               storage_server_id = $7,
               source_height = $8,
               error_message = NULL
           WHERE id = $1"#,
    )
    .bind(video_id)
    .bind(duration)
    .bind(size_bytes)
    .bind(&thumb_key)
    .bind(&mp4_key)
    .bind(&hls_master_key)
    .bind(dest.server_id)
    .bind(source_height as i32)
    .execute(&mut *dbtx)
    .await?;

    sqlx::query(
        r#"UPDATE users SET storage_used_bytes = storage_used_bytes + $2
           WHERE id = (SELECT owner_id FROM videos WHERE id = $1)"#,
    )
    .bind(video_id)
    .bind(size_bytes)
    .execute(&mut *dbtx)
    .await?;

    dbtx.commit().await?;

    tracing::info!("video {video_id} processed successfully");
    Ok(())
}
