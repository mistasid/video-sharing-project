use askama::Template;
use axum::extract::{Path, Query, State};
use axum::response::Html;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::OptionalUser;
use crate::error::{render, AppError, AppResult};
use crate::models::{AdSettings, Category, Comment, SubtitleVm, User, Video, VideoCardVm, VideoSubtitle};
use crate::storage::public_url_for;
use crate::storage_servers;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/categories/{slug}", get(category))
        .route("/search", get(search))
        .route("/watch/{id_slug}", get(watch))
        .route("/embed/{id}", get(embed))
}

async fn all_categories(state: &AppState) -> AppResult<Vec<Category>> {
    Ok(
        sqlx::query_as::<_, Category>("SELECT * FROM categories ORDER BY name")
            .fetch_all(&state.db)
            .await?,
    )
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomeTemplate {
    current_user: Option<User>,
}

async fn home(OptionalUser(current_user): OptionalUser) -> AppResult<Html<String>> {
    render(HomeTemplate { current_user })
}

#[derive(Template)]
#[template(path = "category.html")]
struct CategoryTemplate {
    current_user: Option<User>,
    categories: Vec<Category>,
    active_slug: String,
    category_name: String,
    videos: Vec<VideoCardVm>,
}

async fn category(
    State(state): State<AppState>,
    OptionalUser(current_user): OptionalUser,
    Path(slug): Path<String>,
) -> AppResult<Html<String>> {
    let category = sqlx::query_as::<_, Category>("SELECT * FROM categories WHERE slug = $1")
        .bind(&slug)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;

    let rows = sqlx::query_as::<_, Video>(
        "SELECT * FROM videos WHERE status = 'ready' AND visibility = 'public' \
         AND category_id = $1 ORDER BY created_at DESC LIMIT 60",
    )
    .bind(category.id)
    .fetch_all(&state.db)
    .await?;
    let endpoints = storage_servers::public_endpoints_for(&state, &rows).await;
    let videos = rows
        .iter()
        .map(|v| {
            let (ep, bucket) = endpoints
                .get(&v.storage_server_id)
                .or_else(|| endpoints.get(&None))
                .cloned()
                .unwrap_or_default();
            VideoCardVm::from(v, &ep, &bucket)
        })
        .collect();
    let categories = all_categories(&state).await?;

    render(CategoryTemplate {
        current_user,
        categories,
        active_slug: slug,
        category_name: category.name,
        videos,
    })
}

#[derive(Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
}

#[derive(Template)]
#[template(path = "search.html")]
struct SearchTemplate {
    current_user: Option<User>,
    categories: Vec<Category>,
    query: String,
    videos: Vec<VideoCardVm>,
}

async fn search(
    State(state): State<AppState>,
    OptionalUser(current_user): OptionalUser,
    Query(params): Query<SearchQuery>,
) -> AppResult<Html<String>> {
    let query = params.q.unwrap_or_default().trim().to_string();
    let videos = if query.is_empty() {
        vec![]
    } else {
        let pattern = format!("%{query}%");
        let rows = sqlx::query_as::<_, Video>(
            "SELECT * FROM videos WHERE status = 'ready' AND visibility = 'public' \
             AND (title ILIKE $1 OR description ILIKE $1) ORDER BY created_at DESC LIMIT 60",
        )
        .bind(&pattern)
        .fetch_all(&state.db)
        .await?;
        let endpoints = storage_servers::public_endpoints_for(&state, &rows).await;
        rows.iter()
            .map(|v| {
                let (ep, bucket) = endpoints
                    .get(&v.storage_server_id)
                    .or_else(|| endpoints.get(&None))
                    .cloned()
                    .unwrap_or_default();
                VideoCardVm::from(v, &ep, &bucket)
            })
            .collect()
    };
    let categories = all_categories(&state).await?;

    render(SearchTemplate {
        current_user,
        categories,
        query,
        videos,
    })
}

/// Parse the leading UUID out of a "{id}-{slug}" watch path segment.
fn parse_video_id(id_slug: &str) -> AppResult<Uuid> {
    let candidate = id_slug.get(0..36).unwrap_or(id_slug);
    Uuid::parse_str(candidate).map_err(|_| AppError::NotFound)
}

async fn can_view(video: &Video, user: &Option<User>) -> bool {
    if video.visibility != "private" {
        return true;
    }
    match user {
        Some(u) => u.id == video.owner_id || u.is_admin(),
        None => false,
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
#[template(path = "watch.html")]
struct WatchTemplate {
    current_user: Option<User>,
    video: Video,
    owner_username: String,
    category_name: Option<String>,
    comments: Vec<Comment>,
    hls_url: Option<String>,
    mp4_url: Option<String>,
    thumbnail_url: Option<String>,
    embed_code: String,
    my_vote: i16,
    subtitles: Vec<SubtitleVm>,
    ad_settings: AdSettings,
    is_owner_or_admin: bool,
}

async fn watch(
    State(state): State<AppState>,
    OptionalUser(current_user): OptionalUser,
    Path(id_slug): Path<String>,
) -> AppResult<Html<String>> {
    let video_id = parse_video_id(&id_slug)?;

    let video = sqlx::query_as::<_, Video>("SELECT * FROM videos WHERE id = $1")
        .bind(video_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;

    if !can_view(&video, &current_user).await {
        return Err(AppError::NotFound);
    }

    sqlx::query("UPDATE videos SET views = views + 1 WHERE id = $1")
        .bind(video_id)
        .execute(&state.db)
        .await?;

    let owner_username = sqlx::query_scalar::<_, String>("SELECT username FROM users WHERE id = $1")
        .bind(video.owner_id)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or_else(|| "unknown".to_string());

    let category_name = match video.category_id {
        Some(cat_id) => sqlx::query_scalar::<_, String>("SELECT name FROM categories WHERE id = $1")
            .bind(cat_id)
            .fetch_optional(&state.db)
            .await?,
        None => None,
    };

    let comments = sqlx::query_as::<_, Comment>(
        "SELECT c.id, c.video_id, c.user_id, c.body, c.created_at, u.username \
         FROM comments c JOIN users u ON u.id = c.user_id \
         WHERE c.video_id = $1 ORDER BY c.created_at DESC LIMIT 200",
    )
    .bind(video_id)
    .fetch_all(&state.db)
    .await?;

    let my_vote = if let Some(user) = &current_user {
        sqlx::query_scalar::<_, i16>(
            "SELECT value FROM video_votes WHERE video_id = $1 AND user_id = $2",
        )
        .bind(video_id)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or(0)
    } else {
        0
    };

    let dest = storage_servers::for_video(&state, video.storage_server_id).await;
    let hls_url = video
        .hls_master_key
        .as_deref()
        .map(|k| public_url_for(&dest.public_endpoint, &dest.bucket, k));
    let mp4_url = video
        .mp4_key
        .as_deref()
        .map(|k| public_url_for(&dest.public_endpoint, &dest.bucket, k));
    let thumbnail_url = video
        .thumbnail_key
        .as_deref()
        .map(|k| public_url_for(&dest.public_endpoint, &dest.bucket, k));
    let embed_code = format!(
        "<iframe src=\"{}/embed/{}\" width=\"640\" height=\"360\" frameborder=\"0\" allow=\"fullscreen\" allowfullscreen></iframe>",
        state.cfg.public_base_url, video.id
    );

    let sub_rows = sqlx::query_as::<_, VideoSubtitle>(
        "SELECT * FROM video_subtitles WHERE video_id = $1 ORDER BY created_at ASC",
    )
    .bind(video_id)
    .fetch_all(&state.db)
    .await?;
    let subtitles = sub_rows
        .into_iter()
        .map(|s| SubtitleVm {
            id: s.id,
            language: s.language,
            label: s.label,
            url: public_url_for(&dest.public_endpoint, &dest.bucket, &s.vtt_key),
        })
        .collect();

    let ad_settings = fetch_ad_settings(&state).await?;
    let is_owner_or_admin = current_user
        .as_ref()
        .map(|u| u.id == video.owner_id || u.is_admin())
        .unwrap_or(false);

    render(WatchTemplate {
        current_user,
        video,
        owner_username,
        category_name,
        comments,
        hls_url,
        mp4_url,
        thumbnail_url,
        embed_code,
        my_vote,
        subtitles,
        ad_settings,
        is_owner_or_admin,
    })
}

#[derive(Template)]
#[template(path = "embed.html")]
struct EmbedTemplate {
    current_user: Option<User>,
    video: Video,
    hls_url: Option<String>,
    mp4_url: Option<String>,
    subtitles: Vec<SubtitleVm>,
    ad_settings: AdSettings,
}

async fn embed(
    State(state): State<AppState>,
    Path(video_id): Path<Uuid>,
) -> AppResult<Html<String>> {
    let video = sqlx::query_as::<_, Video>(
        "SELECT * FROM videos WHERE id = $1 AND status = 'ready' AND visibility != 'private'",
    )
    .bind(video_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;

    let dest = storage_servers::for_video(&state, video.storage_server_id).await;
    let hls_url = video
        .hls_master_key
        .as_deref()
        .map(|k| public_url_for(&dest.public_endpoint, &dest.bucket, k));
    let mp4_url = video
        .mp4_key
        .as_deref()
        .map(|k| public_url_for(&dest.public_endpoint, &dest.bucket, k));

    let sub_rows = sqlx::query_as::<_, VideoSubtitle>(
        "SELECT * FROM video_subtitles WHERE video_id = $1 ORDER BY created_at ASC",
    )
    .bind(video_id)
    .fetch_all(&state.db)
    .await?;
    let subtitles = sub_rows
        .into_iter()
        .map(|s| SubtitleVm {
            id: s.id,
            language: s.language,
            label: s.label,
            url: public_url_for(&dest.public_endpoint, &dest.bucket, &s.vtt_key),
        })
        .collect();

    let ad_settings = fetch_ad_settings(&state).await?;

    render(EmbedTemplate {
        current_user: None,
        video,
        hls_url,
        mp4_url,
        subtitles,
        ad_settings,
    })
}
