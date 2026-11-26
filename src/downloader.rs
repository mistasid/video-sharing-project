use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

/// Stream a remote URL to `dest`, reporting bytes-per-second roughly twice a
/// second. Fails if the response exceeds `max_bytes`.
pub async fn download_url(
    url: &str,
    dest: &Path,
    max_bytes: usize,
    mut on_progress: impl FnMut(i64),
) -> anyhow::Result<()> {
    let response = reqwest::get(url).await?.error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(dest).await?;

    let mut total: usize = 0;
    let mut window_bytes: u64 = 0;
    let mut window_start = Instant::now();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        total += chunk.len();
        if total > max_bytes {
            anyhow::bail!("remote file exceeds the maximum upload size");
        }
        file.write_all(&chunk).await?;
        window_bytes += chunk.len() as u64;

        let elapsed = window_start.elapsed();
        if elapsed >= Duration::from_millis(500) {
            let bps = (window_bytes as f64 / elapsed.as_secs_f64()) as i64;
            on_progress(bps);
            window_bytes = 0;
            window_start = Instant::now();
        }
    }

    file.flush().await?;
    if total == 0 {
        anyhow::bail!("downloaded file was empty");
    }
    Ok(())
}
