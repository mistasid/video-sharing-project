use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::storage::public_url_for;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub role: String,
    pub is_banned: bool,
    pub storage_used_bytes: i64,
    pub created_at: DateTime<Utc>,
}

impl User {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Category {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Video {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub category_id: Option<Uuid>,
    pub title: String,
    pub description: String,
    pub slug: String,
    pub status: String,
    pub visibility: String,
    pub duration_seconds: i32,
    pub size_bytes: i64,
    pub thumbnail_key: Option<String>,
    pub hls_master_key: Option<String>,
    pub mp4_key: Option<String>,
    pub views: i64,
    pub likes: i32,
    pub dislikes: i32,
    pub error_message: Option<String>,
    pub progress_percent: i16,
    pub stage: String,
    pub current_fps: Option<f32>,
    pub speed_bytes_per_sec: Option<i64>,
    pub source_url: Option<String>,
    pub storage_server_id: Option<Uuid>,
    pub source_height: Option<i32>,
    pub created_at: DateTime<Utc>,
}

impl Video {
    pub fn quality_label(&self) -> Option<String> {
        self.source_height.map(|h| format!("{h}p"))
    }

    pub fn duration_formatted(&self) -> String {
        let total = self.duration_seconds.max(0) as u32;
        let h = total / 3600;
        let m = (total % 3600) / 60;
        let s = total % 60;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        }
    }

    pub fn stage_label(&self) -> &'static str {
        match self.stage.as_str() {
            "queued" => "Queued",
            "downloading" => "Downloading",
            "probing" => "Probing",
            "thumbnail" => "Generating thumbnail",
            "encoding_mp4" => "Encoding MP4",
            "encoding_hls" => "Encoding HLS",
            "uploading" => "Uploading to storage",
            "ready" => "Ready",
            "failed" => "Failed",
            _ => "Processing",
        }
    }

    pub fn speed_label(&self) -> Option<String> {
        self.speed_bytes_per_sec.map(|b| {
            let mb = b as f64 / (1024.0 * 1024.0);
            if mb >= 1.0 {
                format!("{mb:.1} MB/s")
            } else {
                format!("{:.0} KB/s", b as f64 / 1024.0)
            }
        })
    }

    pub fn fps_label(&self) -> Option<String> {
        self.current_fps.map(|f| format!("{f:.1} fps"))
    }
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Comment {
    pub id: Uuid,
    pub video_id: Uuid,
    pub user_id: Uuid,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub username: String,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct VideoSubtitle {
    pub id: Uuid,
    pub video_id: Uuid,
    pub language: String,
    pub label: String,
    pub vtt_key: String,
    pub created_at: DateTime<Utc>,
}

/// A subtitle track ready to render as a `<track>` element.
#[derive(Debug, Clone, Serialize)]
pub struct SubtitleVm {
    pub id: Uuid,
    pub language: String,
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct AdSettings {
    pub id: bool,
    pub ads_enabled: bool,
    pub vast_tag_url: Option<String>,
    pub anti_adblock_enabled: bool,
    pub anti_adblock_message: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct AdSettingsForm {
    pub ads_enabled: Option<String>,
    pub vast_tag_url: String,
    pub anti_adblock_enabled: Option<String>,
    pub anti_adblock_message: String,
}

#[derive(Debug, Deserialize)]
pub struct RegisterForm {
    pub username: String,
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct LoginForm {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct CommentForm {
    pub body: String,
}

#[derive(Debug, Deserialize)]
pub struct VoteForm {
    pub value: i16,
}

#[derive(Debug, Deserialize)]
pub struct UrlUploadForm {
    pub title: String,
    pub description: String,
    pub category_id: String,
    pub source_url: String,
}

/// Flattened, display-ready view of a video for use in grids/cards.
#[derive(Debug, Clone, Serialize)]
pub struct VideoCardVm {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub thumbnail_url: String,
    pub duration_formatted: String,
    pub views: i64,
}

impl VideoCardVm {
    pub fn from(video: &Video, public_endpoint: &str, bucket: &str) -> Self {
        let thumbnail_url = video
            .thumbnail_key
            .as_deref()
            .map(|k| public_url_for(public_endpoint, bucket, k))
            .unwrap_or_else(|| "/static/img/placeholder.svg".to_string());

        Self {
            id: video.id,
            slug: video.slug.clone(),
            title: video.title.clone(),
            thumbnail_url,
            duration_formatted: video.duration_formatted(),
            views: video.views,
        }
    }

    pub fn watch_path(&self) -> String {
        format!("/watch/{}-{}", self.id, self.slug)
    }
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct StorageServer {
    pub id: Uuid,
    pub name: String,
    pub endpoint: String,
    pub public_endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub is_active: bool,
    pub is_primary: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct AddStorageServerForm {
    pub name: String,
    pub endpoint: String,
    pub public_endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
}
