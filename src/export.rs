use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use anyhow::{bail, Context, Result};
use image::GrayImage;
use crate::morph::{render_transition_frame, TransitionCoupling};
use crate::project::Project;
use crate::timeline::{Timeline, TimelineState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Mp4,
    Gif,
    PngSequence,
}

#[derive(Clone)]
pub struct ExportProgress {
    pub current_frame: Arc<AtomicU32>,
    pub total_frames: Arc<AtomicU32>,
    pub cancelled: Arc<AtomicBool>,
}

impl ExportProgress {
    pub fn new(total: u32) -> Self {
        Self {
            current_frame: Arc::new(AtomicU32::new(0)),
            total_frames: Arc::new(AtomicU32::new(total)),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn progress_ratio(&self) -> f32 {
        let cur = self.current_frame.load(Ordering::Relaxed) as f32;
        let tot = self.total_frames.load(Ordering::Relaxed) as f32;
        if tot <= 0.0 { 0.0 } else { (cur / tot).clamp(0.0, 1.0) }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

pub struct Exporter;

impl Exporter {
    /// Precomputes all transition couplings for project frames so export is fast.
    pub fn precompute_couplings(project: &Project) -> Vec<((usize, usize), TransitionCoupling)> {
        let frames = &project.frames;
        let count = frames.len();
        if count < 2 {
            return Vec::new();
        }

        let loop_back = project.morph_settings.loop_back_to_first;
        let num_transitions = if loop_back { count } else { count - 1 };
        let mut pairs = Vec::with_capacity(num_transitions);

        for i in 0..num_transitions {
            let next_i = (i + 1) % count;
            pairs.push((i, next_i));
        }

        let (w, h) = project.canvas_size.unwrap_or((480, 480));
        let cutoff = project.morph_settings.white_cutoff;

        // Compute couplings in parallel using rayon
        use rayon::prelude::*;
        pairs
            .into_par_iter()
            .map(|(from_idx, to_idx)| {
                let coupling = TransitionCoupling::compute(
                    &frames[from_idx].grayscale,
                    &frames[to_idx].grayscale,
                    w,
                    h,
                    cutoff,
                );
                ((from_idx, to_idx), coupling)
            })
            .collect()
    }

    pub fn export_mp4(
        project: &Project,
        output_path: &Path,
        progress: Arc<ExportProgress>,
    ) -> Result<()> {
        let (width, height) = project.canvas_size.context("Canvas size not initialized")?;
        let fps = project.fps.max(1);
        let timeline = Timeline::build(project);
        let total_frames = (timeline.total_duration * fps as f32).ceil() as u32;
        progress.total_frames.store(total_frames, Ordering::Relaxed);

        if total_frames == 0 {
            bail!("Timeline is empty");
        }

        let couplings = Self::precompute_couplings(project);
        let find_coupling = |from: usize, to: usize| -> Option<&TransitionCoupling> {
            couplings.iter().find(|((f, t), _)| *f == from && *t == to).map(|(_, c)| c)
        };

        // Spawn ffmpeg
        let mut child = Command::new("ffmpeg")
            .args([
                "-y",
                "-f", "rawvideo",
                "-pix_fmt", "gray",
                "-s", &format!("{}x{}", width, height),
                "-r", &fps.to_string(),
                "-i", "-",
                "-c:v", "libx264",
                "-pix_fmt", "yuv420p",
                "-crf", "18",
                output_path.to_str().context("Invalid path")?,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("Failed to spawn ffmpeg. Is ffmpeg installed and on PATH?")?;

        let mut stdin = child.stdin.take().context("Failed to open ffmpeg stdin")?;

        for frame_no in 0..total_frames {
            if progress.is_cancelled() {
                let _ = child.kill();
                bail!("Export cancelled by user");
            }

            let t = frame_no as f32 / fps as f32;
            let state = timeline.evaluate(t);
            let frame_bytes = match state {
                TimelineState::Hold { frame_idx, .. } => project.frames[frame_idx].grayscale.clone(),
                TimelineState::Transition { from_idx, to_idx, progress: prog, .. } => {
                    if let Some(coup) = find_coupling(from_idx, to_idx) {
                        let mut effective_settings = project.morph_settings.clone();
                        if let Some(override_dir) = project.frames[from_idx].override_wave_direction {
                            effective_settings.wave_direction = override_dir;
                        }
                        if let Some(override_bands) = project.frames[from_idx].override_stroke_bands {
                            effective_settings.stroke_bands = override_bands;
                        }

                        render_transition_frame(
                            coup,
                            &project.frames[from_idx].grayscale,
                            &project.frames[to_idx].grayscale,
                            prog,
                            &effective_settings,
                        )
                    } else {
                        project.frames[from_idx].grayscale.clone()
                    }
                }
                TimelineState::Empty => vec![255u8; (width * height) as usize],
            };

            stdin.write_all(&frame_bytes)?;
            progress.current_frame.fetch_add(1, Ordering::Relaxed);
        }

        drop(stdin);
        let status = child.wait()?;
        if !status.success() {
            bail!("ffmpeg exited with error status: {:?}", status.code());
        }

        Ok(())
    }

    pub fn export_gif(
        project: &Project,
        output_path: &Path,
        progress: Arc<ExportProgress>,
    ) -> Result<()> {
        let (width, height) = project.canvas_size.context("Canvas size not initialized")?;
        let fps = project.fps.max(1);
        let timeline = Timeline::build(project);
        let total_frames = (timeline.total_duration * fps as f32).ceil() as u32;
        progress.total_frames.store(total_frames, Ordering::Relaxed);

        if total_frames == 0 {
            bail!("Timeline is empty");
        }

        let couplings = Self::precompute_couplings(project);
        let find_coupling = |from: usize, to: usize| -> Option<&TransitionCoupling> {
            couplings.iter().find(|((f, t), _)| *f == from && *t == to).map(|(_, c)| c)
        };

        let file = std::fs::File::create(output_path)?;
        let mut encoder = gif::Encoder::new(file, width as u16, height as u16, &[])?;
        encoder.set_repeat(gif::Repeat::Infinite)?;

        // Standard 256 grayscale palette [R0, G0, B0, R1, G1, B1, ...]
        let mut palette = Vec::with_capacity(256 * 3);
        for i in 0..=255u8 {
            palette.push(i);
            palette.push(i);
            palette.push(i);
        }

        // Delay in units of 10ms (1/100 sec)
        let delay_10ms = ((100.0 / fps as f32).round() as u16).max(1);

        for frame_no in 0..total_frames {
            if progress.is_cancelled() {
                bail!("Export cancelled by user");
            }

            let t = frame_no as f32 / fps as f32;
            let state = timeline.evaluate(t);
            let frame_bytes = match state {
                TimelineState::Hold { frame_idx, .. } => project.frames[frame_idx].grayscale.clone(),
                TimelineState::Transition { from_idx, to_idx, progress: prog, .. } => {
                    if let Some(coup) = find_coupling(from_idx, to_idx) {
                        let mut effective_settings = project.morph_settings.clone();
                        if let Some(override_dir) = project.frames[from_idx].override_wave_direction {
                            effective_settings.wave_direction = override_dir;
                        }
                        if let Some(override_bands) = project.frames[from_idx].override_stroke_bands {
                            effective_settings.stroke_bands = override_bands;
                        }

                        render_transition_frame(
                            coup,
                            &project.frames[from_idx].grayscale,
                            &project.frames[to_idx].grayscale,
                            prog,
                            &effective_settings,
                        )
                    } else {
                        project.frames[from_idx].grayscale.clone()
                    }
                }
                TimelineState::Empty => vec![255u8; (width * height) as usize],
            };

            let mut gif_frame = gif::Frame::from_indexed_pixels(width as u16, height as u16, frame_bytes, None);
            gif_frame.palette = Some(palette.clone());
            gif_frame.delay = delay_10ms;
            encoder.write_frame(&gif_frame)?;

            progress.current_frame.fetch_add(1, Ordering::Relaxed);
        }

        Ok(())
    }

    pub fn export_png_sequence(
        project: &Project,
        output_dir: &Path,
        progress: Arc<ExportProgress>,
    ) -> Result<()> {
        let (width, height) = project.canvas_size.context("Canvas size not initialized")?;
        let fps = project.fps.max(1);
        let timeline = Timeline::build(project);
        let total_frames = (timeline.total_duration * fps as f32).ceil() as u32;
        progress.total_frames.store(total_frames, Ordering::Relaxed);

        if total_frames == 0 {
            bail!("Timeline is empty");
        }

        std::fs::create_dir_all(output_dir)?;
        let couplings = Self::precompute_couplings(project);
        let find_coupling = |from: usize, to: usize| -> Option<&TransitionCoupling> {
            couplings.iter().find(|((f, t), _)| *f == from && *t == to).map(|(_, c)| c)
        };

        for frame_no in 0..total_frames {
            if progress.is_cancelled() {
                bail!("Export cancelled by user");
            }

            let t = frame_no as f32 / fps as f32;
            let state = timeline.evaluate(t);
            let frame_bytes = match state {
                TimelineState::Hold { frame_idx, .. } => project.frames[frame_idx].grayscale.clone(),
                TimelineState::Transition { from_idx, to_idx, progress: prog, .. } => {
                    if let Some(coup) = find_coupling(from_idx, to_idx) {
                        let mut effective_settings = project.morph_settings.clone();
                        if let Some(override_dir) = project.frames[from_idx].override_wave_direction {
                            effective_settings.wave_direction = override_dir;
                        }
                        if let Some(override_bands) = project.frames[from_idx].override_stroke_bands {
                            effective_settings.stroke_bands = override_bands;
                        }

                        render_transition_frame(
                            coup,
                            &project.frames[from_idx].grayscale,
                            &project.frames[to_idx].grayscale,
                            prog,
                            &effective_settings,
                        )
                    } else {
                        project.frames[from_idx].grayscale.clone()
                    }
                }
                TimelineState::Empty => vec![255u8; (width * height) as usize],
            };

            let img = GrayImage::from_raw(width, height, frame_bytes)
                .context("Failed to construct GrayImage")?;
            let filename = format!("frame_{:05}.png", frame_no);
            img.save(output_dir.join(filename))?;

            progress.current_frame.fetch_add(1, Ordering::Relaxed);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_gif_and_png_export() {
        let mut proj = Project::default();
        proj.load_sample_comic_frames().unwrap();
        // Set short durations for fast test
        proj.apply_bulk_durations(0.1, 0.1);
        proj.fps = 10;
        proj.morph_settings.loop_back_to_first = false;

        let temp = tempdir().unwrap();

        // Test GIF export
        let gif_path = temp.path().join("test.gif");
        let prog = Arc::new(ExportProgress::new(1));
        Exporter::export_gif(&proj, &gif_path, prog).unwrap();
        assert!(gif_path.exists(), "GIF file should be created");
        assert!(std::fs::metadata(&gif_path).unwrap().len() > 100);

        // Test PNG sequence export
        let png_dir = temp.path().join("frames");
        let prog2 = Arc::new(ExportProgress::new(1));
        Exporter::export_png_sequence(&proj, &png_dir, prog2).unwrap();
        assert!(png_dir.exists(), "PNG directory should exist");
        assert!(png_dir.join("frame_00000.png").exists());
    }
}
