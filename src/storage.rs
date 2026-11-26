use std::path::Path;

use aws_sdk_s3::config::Credentials;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;

use crate::config::Config;

pub async fn build_s3_client(cfg: &Config) -> Client {
    build_s3_client_raw(
        &cfg.s3_endpoint,
        &cfg.s3_region,
        &cfg.s3_access_key,
        &cfg.s3_secret_key,
    )
}

/// Build an S3 client for an arbitrary endpoint/credential set - used both
/// for the instance's default storage and for additional registered
/// storage servers (see `storage_servers`).
pub fn build_s3_client_raw(endpoint: &str, region: &str, access_key: &str, secret_key: &str) -> Client {
    let creds = Credentials::new(access_key, secret_key, None, None, "video-sharing-static");

    let s3_config = aws_sdk_s3::Config::builder()
        .behavior_version(aws_config::BehaviorVersion::latest())
        .endpoint_url(endpoint)
        .region(aws_sdk_s3::config::Region::new(region.to_string()))
        .credentials_provider(creds)
        .force_path_style(true)
        .build();

    Client::from_conf(s3_config)
}

/// Create the bucket if it doesn't exist yet, and make it publicly readable
/// so video files can be served directly by URL (fine for a self-hosted MVP).
pub async fn ensure_bucket(client: &Client, bucket: &str) -> anyhow::Result<()> {
    let exists = client.head_bucket().bucket(bucket).send().await.is_ok();
    if !exists {
        client.create_bucket().bucket(bucket).send().await?;
    }

    let policy = format!(
        r#"{{
            "Version": "2012-10-17",
            "Statement": [{{
                "Effect": "Allow",
                "Principal": "*",
                "Action": ["s3:GetObject"],
                "Resource": ["arn:aws:s3:::{bucket}/*"]
            }}]
        }}"#
    );
    // Not every S3-compatible server supports bucket policies (e.g. some
    // lightweight dev servers). Don't let that block startup - worst case,
    // object URLs just need signing instead of being anonymously public.
    if let Err(e) = client
        .put_bucket_policy()
        .bucket(bucket)
        .policy(policy)
        .send()
        .await
    {
        tracing::warn!("could not set public-read bucket policy (continuing anyway): {e}");
    }

    Ok(())
}

pub fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("m3u8") => "application/vnd.apple.mpegurl",
        Some("ts") => "video/mp2t",
        Some("mp4") => "video/mp4",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("vtt") => "text/vtt",
        _ => "application/octet-stream",
    }
}

pub async fn upload_file(
    client: &Client,
    bucket: &str,
    key: &str,
    local_path: &Path,
) -> anyhow::Result<()> {
    let body = ByteStream::from_path(local_path).await?;
    client
        .put_object()
        .bucket(bucket)
        .key(key)
        .content_type(content_type_for(local_path))
        .body(body)
        .send()
        .await?;
    Ok(())
}

pub async fn delete_object(client: &Client, bucket: &str, key: &str) -> anyhow::Result<()> {
    client.delete_object().bucket(bucket).key(key).send().await?;
    Ok(())
}

/// Upload every file in `local_dir` under `key_prefix/` in the bucket.
/// Used for HLS output directories (master + variant playlists + .ts segments).
pub async fn upload_dir(
    client: &Client,
    bucket: &str,
    key_prefix: &str,
    local_dir: &Path,
) -> anyhow::Result<()> {
    let mut entries = tokio::fs::read_dir(local_dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.is_file() {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| anyhow::anyhow!("invalid file name in {:?}", path))?;
            let key = format!("{key_prefix}/{file_name}");
            upload_file(client, bucket, &key, &path).await?;
        }
    }
    Ok(())
}

/// Delete every object under `prefix` in the bucket (used when a video is removed).
pub async fn delete_prefix(client: &Client, bucket: &str, prefix: &str) -> anyhow::Result<()> {
    let mut continuation: Option<String> = None;

    loop {
        let mut req = client.list_objects_v2().bucket(bucket).prefix(prefix);
        if let Some(token) = &continuation {
            req = req.continuation_token(token);
        }
        let resp = req.send().await?;

        let keys: Vec<_> = resp
            .contents()
            .iter()
            .filter_map(|o| o.key().map(|k| k.to_string()))
            .collect();

        for key in keys {
            client.delete_object().bucket(bucket).key(key).send().await?;
        }

        if resp.is_truncated().unwrap_or(false) {
            continuation = resp.next_continuation_token().map(|s| s.to_string());
        } else {
            break;
        }
    }

    Ok(())
}

pub fn public_url_for(public_endpoint: &str, bucket: &str, key: &str) -> String {
    format!("{}/{}/{}", public_endpoint.trim_end_matches('/'), bucket, key)
}
