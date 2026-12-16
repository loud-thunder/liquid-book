use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use anyhow::{bail, Context, Result};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

/// Probes an MP4 video file using `ffprobe` to get `(width, height, duration_secs)`.
pub fn probe_video_info(path: &Path) -> Result<(u32, u32, f32)> {
    let output = Command::new("ffprobe")
        .args([
            "-v", "error",
            "-select_streams", "v:0",
            "-show_entries", "stream=width,height,duration",
            "-show_entries", "format=duration",
            "-of", "json",
            path.to_str().context("Invalid video path")?,
        ])
        .output()
        .context("Failed to run ffprobe. Is ffmpeg/ffprobe installed and on PATH?")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("ffprobe failed for {}: {}", path.display(), stderr.trim());
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout)
        .context("Failed to parse ffprobe JSON output")?;

    let stream = parsed
        .streams
        .into_iter()
        .next()
        .context("No video stream found in file")?;

    let width = stream.width.context("Video stream missing width")?;
    let height = stream.height.context("Video stream missing height")?;

    let duration_str = stream
        .duration
        .or_else(|| parsed.format.and_then(|f| f.duration))
        .unwrap_or_else(|| "1.0".to_string());

    let duration = duration_str.parse::<f32>().unwrap_or(1.0).max(0.05);
    Ok((width, height, duration))
}

/// Extracts the first and last grayscale frames of an MP4 video scaled to `target_size`.
pub fn extract_video_boundary_frames(path: &Path, target_size: (u32, u32)) -> Result<(Vec<u8>, Vec<u8>)> {
    let (w, h) = target_size;
    let frame_bytes = (w * h) as usize;
    let scale_filter = format!("scale={}:{}", w, h);
    let path_str = path.to_str().context("Invalid video path")?;

    // Extract first frame
    let first_out = Command::new("ffmpeg")
        .args([
            "-v", "error",
            "-i", path_str,
            "-an",
            "-vframes", "1",
            "-vf", &scale_filter,
            "-f", "rawvideo",
            "-pix_fmt", "gray",
            "-",
        ])
        .output()
        .context("Failed to run ffmpeg for first frame")?;

    if !first_out.status.success() || first_out.stdout.len() < frame_bytes {
        let stderr = String::from_utf8_lossy(&first_out.stderr);
        bail!("Failed to extract first frame from {}: {}", path.display(), stderr.trim());
    }
    let first_frame = first_out.stdout[..frame_bytes].to_vec();

    // Extract last frame using -sseof -1.0 for speed, falling back to full decode if needed
    let last_frame = extract_last_frame_with_sseof(path_str, &scale_filter, frame_bytes, true)
        .or_else(|_| extract_last_frame_with_sseof(path_str, &scale_filter, frame_bytes, false))
        .unwrap_or_else(|_| first_frame.clone());

    Ok((first_frame, last_frame))
}

fn extract_last_frame_with_sseof(
    path_str: &str,
    scale_filter: &str,
    frame_bytes: usize,
    use_sseof: bool,
) -> Result<Vec<u8>> {
    let mut args = vec!["-v", "error"];
    if use_sseof {
        args.extend(["-sseof", "-1.0"]);
    }
    args.extend([
        "-i", path_str,
        "-an",
        "-vf", scale_filter,
        "-f", "rawvideo",
        "-pix_fmt", "gray",
        "-",
    ]);

    let out = Command::new("ffmpeg")
        .args(&args)
        .output()
        .context("Failed to run ffmpeg for last frame")?;

    if !out.status.success() || out.stdout.len() < frame_bytes {
        bail!("No complete frames decoded for last frame");
    }

    let num_frames = out.stdout.len() / frame_bytes;
    let start = (num_frames - 1) * frame_bytes;
    Ok(out.stdout[start..start + frame_bytes].to_vec())
}

/// Streams decoded grayscale frames sequentially from an MP4 file at a target FPS and size.
pub struct VideoFrameStreamer {
    child: Child,
    reader: BufReader<std::process::ChildStdout>,
    frame_bytes: usize,
}

impl VideoFrameStreamer {
    pub fn open(path: &Path, target_size: (u32, u32), fps: u32) -> Result<Self> {
        let (w, h) = target_size;
        let filter = format!("fps={},scale={}:{}", fps.max(1), w, h);
        let path_str = path.to_str().context("Invalid video path")?;

        let mut child = Command::new("ffmpeg")
            .args([
                "-v", "error",
                "-i", path_str,
                "-an",
                "-vf", &filter,
                "-f", "rawvideo",
                "-pix_fmt", "gray",
                "-",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn ffmpeg video streamer")?;

        let stdout = child.stdout.take().context("Failed to open ffmpeg stdout")?;
        Ok(Self {
            child,
            reader: BufReader::new(stdout),
            frame_bytes: (w * h) as usize,
        })
    }

    /// Reads the next complete grayscale frame, or `None` on EOF.
    pub fn next_frame(&mut self) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; self.frame_bytes];
        match self.reader.read_exact(&mut buf) {
            Ok(()) => Some(buf),
            Err(_) => None,
        }
    }
}

impl Drop for VideoFrameStreamer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::Arc;
    use tempfile::tempdir;
    use crate::export::{ExportProgress, Exporter};
    use crate::project::Project;

    fn write_synthetic_mp4(path: &Path, w: u32, h: u32, fps: u32, frames: &[Vec<u8>]) {
        let mut child = Command::new("ffmpeg")
            .args([
                "-y",
                "-f", "rawvideo",
                "-pix_fmt", "gray",
                "-s", &format!("{}x{}", w, h),
                "-r", &fps.to_string(),
                "-i", "-",
                "-c:v", "libx264",
                "-pix_fmt", "yuv420p",
                path.to_str().unwrap(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("ffmpeg should be installed for video tests");

        let mut stdin = child.stdin.take().unwrap();
        for f in frames {
            stdin.write_all(f).unwrap();
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn test_mp4_probe_extract_and_export() {
        let temp = tempdir().unwrap();
        let w = 64u32;
        let h = 64u32;
        let fps = 10u32;

        // Video 1: transitions from dark-left (0) to dark-right (0)
        let mut v1_f0 = vec![255u8; (w * h) as usize];
        let mut v1_f_last = vec![255u8; (w * h) as usize];
        for y in 16..48 {
            for x in 4..20 {
                v1_f0[(y * w + x) as usize] = 0;
            }
            for x in 44..60 {
                v1_f_last[(y * w + x) as usize] = 0;
            }
        }
        let v1_frames = vec![v1_f0.clone(), v1_f0.clone(), v1_f_last.clone(), v1_f_last.clone()];
        let v1_path = temp.path().join("video1.mp4");
        write_synthetic_mp4(&v1_path, w, h, fps, &v1_frames);

        // Video 2: transitions from dark-top to dark-bottom
        let mut v2_f0 = vec![255u8; (w * h) as usize];
        let mut v2_f_last = vec![255u8; (w * h) as usize];
        for y in 4..20 {
            for x in 16..48 {
                v2_f0[(y * w + x) as usize] = 0;
            }
        }
        for y in 44..60 {
            for x in 16..48 {
                v2_f_last[(y * w + x) as usize] = 0;
            }
        }
        let v2_frames = vec![v2_f0.clone(), v2_f0.clone(), v2_f_last.clone(), v2_f_last.clone()];
        let v2_path = temp.path().join("video2.mp4");
        write_synthetic_mp4(&v2_path, w, h, fps, &v2_frames);

        let mut proj = Project::default();
        proj.fps = fps;
        proj.default_transition = 0.2;
        proj.morph_settings.loop_back_to_first = false;

        proj.load_media_file(&v1_path).unwrap();
        proj.load_media_file(&v2_path).unwrap();

        assert_eq!(proj.frames.len(), 2);
        assert!(proj.frames[0].is_video);
        assert!(proj.frames[1].is_video);
        assert_ne!(proj.frames[0].first_frame(), proj.frames[0].last_frame());

        // Verify coupling is computed between video1's last frame and video2's first frame
        let couplings = Exporter::precompute_couplings(&proj);
        assert_eq!(couplings.len(), 1);
        assert_eq!(couplings[0].0, (0, 1));
        assert!(!couplings[0].1.particles.is_empty());

        // Verify MP4 and GIF export succeed
        let out_mp4 = temp.path().join("out.mp4");
        let prog_mp4 = Arc::new(ExportProgress::new(1));
        Exporter::export_mp4(&proj, &out_mp4, crate::export::Mp4Quality::Balanced, prog_mp4).unwrap();
        assert!(out_mp4.exists());
        assert!(std::fs::metadata(&out_mp4).unwrap().len() > 100);

        let out_gif = temp.path().join("out.gif");
        let prog_gif = Arc::new(ExportProgress::new(1));
        Exporter::export_gif(&proj, &out_gif, prog_gif).unwrap();
        assert!(out_gif.exists());
        assert!(std::fs::metadata(&out_gif).unwrap().len() > 100);
    }
}
