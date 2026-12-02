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

/// Probe the height (in pixels) of a media file's first video stream.
pub async fn probe_video_height(ffprobe_path: &str, input: &Path) -> anyhow::Result<u32> {
    let output = Command::new(ffprobe_path)
        .kill_on_drop(true)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=height",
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
    let height: u32 = text.trim().lines().next().unwrap_or("").parse().unwrap_or(720);
    Ok(height.max(1))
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

/// Pick which renditions to encode for a given source height: the source's
/// own height uncapped (so a 1080p upload stays available at 1080p, not
/// capped down), plus up to two standard rungs below it for ABR. Never
/// upscales - a 480p source just gets a single 480p rendition.
fn build_quality_ladder(source_height: u32) -> Vec<u32> {
    let mut heights = vec![source_height];
    for h in [1080u32, 720, 480, 360] {
        if h < source_height && heights.len() < 3 {
            heights.push(h);
        }
    }
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    heights
}

/// Rough video bitrate/maxrate/bufsize for a given rendition height,
/// scaled relative to a 1080p/4500kbps baseline.
fn bitrate_for_height(height: u32) -> (String, String, String) {
    let kbps = ((height as f64 / 1080.0) * 4500.0).round().clamp(400.0, 4500.0) as u32;
    let maxrate = (kbps as f64 * 1.07).round() as u32;
    let bufsize = (kbps as f64 * 1.5).round() as u32;
    (format!("{kbps}k"), format!("{maxrate}k"), format!("{bufsize}k"))
}

/// Package an adaptive-bitrate HLS ladder with a master playlist, so
/// Video.js (via its built-in VHS engine, plus a quality-selector plugin)
/// can switch between renditions. The ladder always includes the source's
/// own resolution as its top rung - it never upscales past it.
/// Returns the file name of the master playlist inside `output_dir`.
pub async fn transcode_to_hls(
    ffmpeg_path: &str,
    input: &Path,
    output_dir: &Path,
    total_duration_secs: i32,
    source_height: u32,
    on_progress: impl FnMut(u8, Option<f32>),
) -> anyhow::Result<String> {
    tokio::fs::create_dir_all(output_dir).await?;

    let heights = build_quality_ladder(source_height);
    let n = heights.len();

    let mut filter = format!("[0:v]split={n}");
    for i in 0..n {
        filter.push_str(&format!("[v{i}]"));
    }
    filter.push(';');
    for (i, h) in heights.iter().enumerate() {
        if i > 0 {
            filter.push(';');
        }
        filter.push_str(&format!("[v{i}]scale=-2:{h}[v{i}out]"));
    }

    let mut cmd = Command::new(ffmpeg_path);
    cmd.arg("-y").arg("-i").arg(input);
    cmd.arg("-filter_complex").arg(&filter);

    for (i, h) in heights.iter().enumerate() {
        let (bitrate, maxrate, bufsize) = bitrate_for_height(*h);
        cmd.arg("-map").arg(format!("[v{i}out]"));
        cmd.arg(format!("-c:v:{i}")).arg("libx264");
        cmd.arg("-preset").arg("veryfast");
        cmd.arg(format!("-b:v:{i}")).arg(&bitrate);
        cmd.arg(format!("-maxrate:v:{i}")).arg(&maxrate);
        cmd.arg(format!("-bufsize:v:{i}")).arg(&bufsize);
    }
    for i in 0..n {
        cmd.arg("-map").arg("a:0");
        cmd.arg(format!("-c:a:{i}")).arg("aac");
        cmd.arg(format!("-b:a:{i}")).arg("128k");
        cmd.arg("-ac").arg("2");
    }

    let var_stream_map: Vec<String> = heights
        .iter()
        .enumerate()
        .map(|(i, h)| format!("v:{i},a:{i},name:{h}p"))
        .collect();

    cmd.args([
        "-f", "hls",
        "-hls_time", "6",
        "-hls_playlist_type", "vod",
        "-hls_flags", "independent_segments",
    ]);
    cmd.arg("-var_stream_map").arg(var_stream_map.join(" "));
    cmd.arg("-master_pl_name").arg("master.m3u8");
    cmd.arg("-hls_segment_filename").arg(output_dir.join("%v_%03d.ts"));
    cmd.arg(output_dir.join("%v.m3u8"));

    run_with_progress(cmd, total_duration_secs, on_progress).await?;

    Ok("master.m3u8".to_string())
}
