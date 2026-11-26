use std::collections::HashMap;

use aws_sdk_s3::Client;
use uuid::Uuid;

use crate::models::{StorageServer, Video};
use crate::{storage, AppState};

/// Where to read/write bytes for one video (or for a brand new upload).
pub struct ResolvedStorage {
    pub client: Client,
    pub bucket: String,
    pub public_endpoint: String,
    pub server_id: Option<Uuid>,
}

fn default_storage(state: &AppState) -> ResolvedStorage {
    ResolvedStorage {
        client: state.s3.clone(),
        bucket: state.cfg.s3_bucket.clone(),
        public_endpoint: state.cfg.s3_public_endpoint.clone(),
        server_id: None,
    }
}

fn from_server(server: StorageServer) -> ResolvedStorage {
    let client = storage::build_s3_client_raw(
        &server.endpoint,
        &server.region,
        &server.access_key,
        &server.secret_key,
    );
    ResolvedStorage {
        client,
        bucket: server.bucket,
        public_endpoint: server.public_endpoint,
        server_id: Some(server.id),
    }
}

async fn fetch_primary(state: &AppState) -> Option<StorageServer> {
    sqlx::query_as::<_, StorageServer>(
        "SELECT * FROM storage_servers WHERE is_active = true \
         ORDER BY is_primary DESC, created_at ASC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
}

async fn fetch_by_id(state: &AppState, id: Uuid) -> Option<StorageServer> {
    sqlx::query_as::<_, StorageServer>("SELECT * FROM storage_servers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
}

/// Where a brand new upload should land: the active primary registered
/// server if one exists, otherwise this instance's default storage.
pub async fn for_upload(state: &AppState) -> ResolvedStorage {
    match fetch_primary(state).await {
        Some(server) => {
            let resolved = from_server(server);
            let _ = storage::ensure_bucket(&resolved.client, &resolved.bucket).await;
            resolved
        }
        None => default_storage(state),
    }
}

/// Resolve the storage backend a specific, already-uploaded video lives on.
pub async fn for_video(state: &AppState, storage_server_id: Option<Uuid>) -> ResolvedStorage {
    match storage_server_id {
        Some(id) => fetch_by_id(state, id).await.map(from_server).unwrap_or_else(|| default_storage(state)),
        None => default_storage(state),
    }
}

/// Batch-resolve (public_endpoint, bucket) for a list of videos in one
/// extra query, keyed by their `storage_server_id` (None = default storage)
/// - used when rendering a grid so we don't do a lookup per card.
pub async fn public_endpoints_for(
    state: &AppState,
    videos: &[Video],
) -> HashMap<Option<Uuid>, (String, String)> {
    let mut map = HashMap::new();
    map.insert(
        None,
        (state.cfg.s3_public_endpoint.clone(), state.cfg.s3_bucket.clone()),
    );

    let mut ids: Vec<Uuid> = videos.iter().filter_map(|v| v.storage_server_id).collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return map;
    }

    let servers = sqlx::query_as::<_, StorageServer>("SELECT * FROM storage_servers WHERE id = ANY($1)")
        .bind(&ids)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    for s in servers {
        map.insert(Some(s.id), (s.public_endpoint.clone(), s.bucket.clone()));
    }
    map
}
