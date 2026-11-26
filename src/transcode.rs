use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// Convert an SRT subtitle file to WebVTT, which is what HTML5 `<track>`
/// elements (and therefore Video.js) actually require.
pub async fn convert_srt_to_vtt(ffmpeg_path: &str, input: &Path, output: &Path) -> anyhow::Result<()> {
    let status = Command::new(ffmpeg_path)
        .kill_on_drop(true)
        .arg("-y")
        .arg("-i")
        .arg(input)
        .arg(output)
        .status()
        .await?;

    if !status.success() {
        anyhow::bail!("ffmpeg SRT->VTT conversion failed with status {status}");
    }
    Ok(())
}

/// Probe a media file's duration in whole seconds using ffprobe.
pub async fn probe_duration_seconds(ffprobe_path: &str, input: &Path) -> anyhow::Result<i32> {
    let output = Command::new(ffprobe_path)
        .kill_on_drop(true)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(input)
        .output()
        .await?;

    if !output.status.success() {
        anyhow::bail!(
            "ffprobe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let seconds: f64 = text.trim().parse().unwrap_or(0.0);
    Ok(seconds.round() as i32)
}

/// Grab a single JPEG thumbnail at `at_seconds` into the video.
pub async fn generate_thumbnail(
    ffmpeg_path: &str,
    input: &Path,
    output: &Path,
    at_seconds: i32,
) -> anyhow::Result<()> {
    let status = Command::new(ffmpeg_path)
        .kill_on_drop(true)
        .args(["-y", "-ss"])
        .arg(at_seconds.to_string())
        .arg("-i")
        .arg(input)
        .args(["-frames:v", "1", "-q:v", "3"])
        .arg(output)
        .status()
        .await?;

    if !status.success() {
        anyhow::bail!("ffmpeg thumbnail generation failed with status {status}");
    }
    Ok(())
}

fn parse_ffmpeg_time(s: &str) -> Option<f64> {
    let s = s.trim();
    let mut parts = s.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// Run an ffmpeg command that has progress reporting enabled, parsing its
/// `-progress pipe:1` key=value stream to report (percent, fps) at most a
/// few times a second. Kills the ffmpeg process if this future is dropped
/// (e.g. the surrounding task is aborted via admin cancellation).
async fn run_with_progress(
    mut cmd: Command,
    total_duration_secs: i32,
    mut on_progress: impl FnMut(u8, Option<f32>),
) -> anyhow::Result<()> {
    cmd.arg("-progress").arg("pipe:1").arg("-nostats");
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    cmd.kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let mut lines = BufReader::new(stdout).lines();

    let mut current_out_time_secs: f64 = 0.0;
    let mut current_fps: Option<f32> = None;
    let mut last_emit = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);

    while let Some(line) = lines.next_line().await? {
        if let Some(v) = line.strip_prefix("out_time=") {
            if let Some(secs) = parse_ffmpeg_time(v) {
                current_out_time_secs = secs;
            }
        } else if let Some(v) = line.strip_prefix("fps=") {
            current_fps = v.trim().parse::<f32>().ok().filter(|f| *f > 0.0);
        } else if line.starts_with("progress=") && last_emit.elapsed() >= Duration::from_millis(400)
        {
            let pct = if total_duration_secs > 0 {
                ((current_out_time_secs / total_duration_secs as f64) * 100.0).clamp(0.0, 100.0) as u8
            } else {
                0
            };
            on_progress(pct, current_fps);
            last_emit = Instant::now();
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        anyhow::bail!("ffmpeg failed with status {status}");
    }
    on_progress(100, current_fps);
    Ok(())
}

/// Transcode to a single, widely-compatible MP4 (H.264 + AAC) used for
/// direct download and as a fallback for players without HLS support.
pub async fn transcode_to_mp4(
    ffmpeg_path: &str,
    input: &Path,
    output: &Path,
    total_duration_secs: i32,
    on_progress: impl FnMut(u8, Option<f32>),
) -> anyhow::Result<()> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.arg("-y")
        .arg("-i")
        .arg(input)
        .args([
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "23",
            "-vf", "scale=-2:720",
            "-c:a", "aac", "-b:a", "128k",
            "-movflags", "+faststart",
        ])
        .arg(output);

    run_with_progress(cmd, total_duration_secs, on_progress).await
}

/// Package an adaptive-bitrate HLS ladder (480p + 720p) with a master
/// playlist, so Video.js (via its built-in VHS engine) can switch quality.
/// Returns the file name of the master playlist inside `output_dir`.
pub async fn transcode_to_hls(
    ffmpeg_path: &str,
    input: &Path,
    output_dir: &Path,
    total_duration_secs: i32,
    on_progress: impl FnMut(u8, Option<f32>),
) -> anyhow::Result<String> {
    tokio::fs::create_dir_all(output_dir).await?;

    let segment_pattern = output_dir.join("%v_%03d.ts");
    let stream_pattern = output_dir.join("%v.m3u8");

    let mut cmd = Command::new(ffmpeg_path);
    cmd.arg("-y")
        .arg("-i")
        .arg(input)
        .args([
            "-filter_complex",
            "[0:v]split=2[v1][v2];[v1]scale=-2:480[v1out];[v2]scale=-2:720[v2out]",
            "-map", "[v1out]", "-c:v:0", "libx264", "-preset", "veryfast",
            "-b:v:0", "900k", "-maxrate:v:0", "963k", "-bufsize:v:0", "1350k",
            "-map", "[v2out]", "-c:v:1", "libx264", "-preset", "veryfast",
            "-b:v:1", "2500k", "-maxrate:v:1", "2675k", "-bufsize:v:1", "3750k",
            "-map", "a:0", "-c:a:0", "aac", "-b:a:0", "128k", "-ac", "2",
            "-map", "a:0", "-c:a:1", "aac", "-b:a:1", "128k", "-ac", "2",
            "-f", "hls",
            "-hls_time", "6",
            "-hls_playlist_type", "vod",
            "-hls_flags", "independent_segments",
            "-var_stream_map", "v:0,a:0,name:480p v:1,a:1,name:720p",
            "-master_pl_name", "master.m3u8",
        ])
        .arg("-hls_segment_filename")
        .arg(&segment_pattern)
        .arg(&stream_pattern);

    run_with_progress(cmd, total_duration_secs, on_progress).await?;

    Ok("master.m3u8".to_string())
}
