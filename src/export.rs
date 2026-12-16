use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use anyhow::{bail, Context, Result};
use image::GrayImage;
use crate::fluid::LiquidSimSequence;
use crate::morph::{render_transition_frame, TransitionCoupling};
use crate::project::{Project, RenderMode};
use crate::timeline::{Timeline, TimelineState};
use crate::video::VideoFrameStreamer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Mp4,
    Gif,
    PngSequence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mp4Quality {
    HighQuality,
    #[default]
    Balanced,
    SmallFile,
}

impl Mp4Quality {
    pub fn crf(self) -> &'static str {
        match self {
            Mp4Quality::HighQuality => "18",
            Mp4Quality::Balanced => "23",
            Mp4Quality::SmallFile => "28",
        }
    }

    pub fn preset(self) -> &'static str {
        match self {
            Mp4Quality::HighQuality => "slow",
            Mp4Quality::Balanced => "medium",
            Mp4Quality::SmallFile => "faster",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mp4Quality::HighQuality => "High Quality (CRF 18)",
            Mp4Quality::Balanced => "Balanced (CRF 23, Smaller)",
            Mp4Quality::SmallFile => "Small File (CRF 28, Compact)",
        }
    }

    pub const ALL: [Mp4Quality; 3] = [
        Mp4Quality::HighQuality,
        Mp4Quality::Balanced,
        Mp4Quality::SmallFile,
    ];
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
                    frames[from_idx].last_frame(),
                    frames[to_idx].first_frame(),
                    w,
                    h,
                    cutoff,
                );
                ((from_idx, to_idx), coupling)
            })
            .collect()
    }

    pub fn precompute_liquid_sims(
        project: &Project,
        couplings: &[((usize, usize), TransitionCoupling)],
    ) -> Vec<((usize, usize), LiquidSimSequence)> {
        use rayon::prelude::*;
        let fps = project.fps.max(1) as f32;
        couplings
            .par_iter()
            .filter_map(|((from_idx, to_idx), coupling)| {
                let from_frame = project.frames.get(*from_idx)?;
                let to_frame = project.frames.get(*to_idx)?;
                let mut effective_settings = project.morph_settings.clone();
                if let Some(override_dir) = from_frame.override_wave_direction {
                    effective_settings.wave_direction = override_dir;
                }
                if let Some(override_bands) = from_frame.override_stroke_bands {
                    effective_settings.stroke_bands = override_bands;
                }
                let num_frames = ((from_frame.transition_duration.max(0.01) * fps).ceil() as usize).clamp(2, 600);
                let seq = LiquidSimSequence::bake(
                    coupling,
                    from_frame.last_frame(),
                    to_frame.first_frame(),
                    num_frames,
                    &effective_settings,
                );
                Some(((*from_idx, *to_idx), seq))
            })
            .collect()
    }

    /// Streams rendered grayscale frames for the entire timeline, decoding full MP4 clips during Hold segments.
    fn render_timeline_frames<F>(
        project: &Project,
        progress: &ExportProgress,
        mut on_frame: F,
    ) -> Result<()>
    where
        F: FnMut(u32, Vec<u8>) -> Result<()>,
    {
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
        let liquid_sims = if project.morph_settings.render_mode == RenderMode::LiquidSimulation {
            Self::precompute_liquid_sims(project, &couplings)
        } else {
            Vec::new()
        };
        let find_liquid_sim = |from: usize, to: usize| -> Option<&LiquidSimSequence> {
            liquid_sims.iter().find(|((f, t), _)| *f == from && *t == to).map(|(_, s)| s)
        };

        let mut active_streamer: Option<(usize, VideoFrameStreamer)> = None;
        const TRANSITION_BATCH_SIZE: usize = 32;
        let mut frame_no = 0u32;

        while frame_no < total_frames {
            if progress.is_cancelled() {
                bail!("Export cancelled by user");
            }

            let t = frame_no as f32 / fps as f32;
            let state = timeline.evaluate(t);
            match state {
                TimelineState::Transition { .. } => {
                    active_streamer = None;
                    let mut batch = Vec::with_capacity(TRANSITION_BATCH_SIZE);
                    while frame_no < total_frames && batch.len() < TRANSITION_BATCH_SIZE {
                        let bt = frame_no as f32 / fps as f32;
                        if let TimelineState::Transition { from_idx, to_idx, progress: prog, .. } =
                            timeline.evaluate(bt)
                        {
                            batch.push((frame_no, from_idx, to_idx, prog));
                            frame_no += 1;
                        } else {
                            break;
                        }
                    }

                    use rayon::prelude::*;
                    let rendered: Vec<(u32, Vec<u8>)> = batch
                        .into_par_iter()
                        .map(|(fno, from_idx, to_idx, prog)| {
                            let bytes = if project.morph_settings.render_mode == RenderMode::LiquidSimulation {
                                if let Some(sim) = find_liquid_sim(from_idx, to_idx) {
                                    sim.sample(prog)
                                } else {
                                    project.frames[from_idx].last_frame().to_vec()
                                }
                            } else if let Some(coup) = find_coupling(from_idx, to_idx) {
                                let mut effective_settings = project.morph_settings.clone();
                                if let Some(override_dir) = project.frames[from_idx].override_wave_direction {
                                    effective_settings.wave_direction = override_dir;
                                }
                                if let Some(override_bands) = project.frames[from_idx].override_stroke_bands {
                                    effective_settings.stroke_bands = override_bands;
                                }

                                render_transition_frame(
                                    coup,
                                    project.frames[from_idx].last_frame(),
                                    project.frames[to_idx].first_frame(),
                                    prog,
                                    &effective_settings,
                                )
                            } else {
                                project.frames[from_idx].last_frame().to_vec()
                            };
                            (fno, bytes)
                        })
                        .collect();

                    for (fno, frame_bytes) in rendered {
                        if progress.is_cancelled() {
                            bail!("Export cancelled by user");
                        }
                        on_frame(fno, frame_bytes)?;
                        progress.current_frame.fetch_add(1, Ordering::Relaxed);
                    }
                }
                TimelineState::Hold { frame_idx, .. } => {
                    let frame = &project.frames[frame_idx];
                    let frame_bytes = if frame.is_video {
                        let need_new = active_streamer
                            .as_ref()
                            .map(|(idx, _)| *idx != frame_idx)
                            .unwrap_or(true);
                        if need_new {
                            active_streamer = None;
                            if let Some(src_path) = &frame.source_path {
                                let streamer = VideoFrameStreamer::open(src_path, (width, height), fps)?;
                                active_streamer = Some((frame_idx, streamer));
                            }
                        }
                        if let Some((_, streamer)) = &mut active_streamer {
                            streamer.next_frame().unwrap_or_else(|| frame.last_frame().to_vec())
                        } else {
                            frame.first_frame().to_vec()
                        }
                    } else {
                        active_streamer = None;
                        frame.first_frame().to_vec()
                    };

                    on_frame(frame_no, frame_bytes)?;
                    progress.current_frame.fetch_add(1, Ordering::Relaxed);
                    frame_no += 1;
                }
                TimelineState::Empty => {
                    active_streamer = None;
                    let frame_bytes = vec![255u8; (width * height) as usize];
                    on_frame(frame_no, frame_bytes)?;
                    progress.current_frame.fetch_add(1, Ordering::Relaxed);
                    frame_no += 1;
                }
            }
        }

        Ok(())
    }

    pub fn export_mp4(
        project: &Project,
        output_path: &Path,
        quality: Mp4Quality,
        progress: Arc<ExportProgress>,
    ) -> Result<()> {
        let (width, height) = project.canvas_size.context("Canvas size not initialized")?;
        let fps = project.fps.max(1);

        let mut child = Command::new("ffmpeg")
            .args([
                "-y",
                "-f", "rawvideo",
                "-pix_fmt", "gray",
                "-s", &format!("{}x{}", width, height),
                "-r", &fps.to_string(),
                "-i", "-",
                "-c:v", "libx264",
                "-preset", quality.preset(),
                "-crf", quality.crf(),
                "-pix_fmt", "yuv420p",
                "-movflags", "+faststart",
                output_path.to_str().context("Invalid path")?,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("Failed to spawn ffmpeg. Is ffmpeg installed and on PATH?")?;

        let stdin = child.stdin.take().context("Failed to open ffmpeg stdin")?;
        let mut writer = std::io::BufWriter::with_capacity(1024 * 1024, stdin);
        let render_res = Self::render_timeline_frames(project, &progress, |_frame_no, frame_bytes| {
            writer.write_all(&frame_bytes)?;
            Ok(())
        });

        let flush_res = writer.flush();
        drop(writer);
        if let Err(e) = render_res {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        flush_res?;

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

        Self::render_timeline_frames(project, &progress, |_frame_no, frame_bytes| {
            let mut gif_frame = gif::Frame::from_indexed_pixels(width as u16, height as u16, frame_bytes, None);
            gif_frame.palette = Some(palette.clone());
            gif_frame.delay = delay_10ms;
            encoder.write_frame(&gif_frame)?;
            Ok(())
        })
    }

    pub fn export_png_sequence(
        project: &Project,
        output_dir: &Path,
        progress: Arc<ExportProgress>,
    ) -> Result<()> {
        let (width, height) = project.canvas_size.context("Canvas size not initialized")?;
        std::fs::create_dir_all(output_dir)?;

        Self::render_timeline_frames(project, &progress, |frame_no, frame_bytes| {
            let img = GrayImage::from_raw(width, height, frame_bytes)
                .context("Failed to construct GrayImage")?;
            let filename = format!("frame_{:05}.png", frame_no);
            img.save(output_dir.join(filename))?;
            Ok(())
        })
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
