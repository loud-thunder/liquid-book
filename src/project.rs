use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use anyhow::{Context, Result};
use image::{DynamicImage, GenericImageView, GrayImage, ImageReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderMode {
    CrispParticles,
    LiquidInk,
    LiquidSimulation,
}

impl Default for RenderMode {
    fn default() -> Self {
        Self::LiquidInk
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EasingCurve {
    Linear,
    Smoothstep,
    CubicInOut,
    SineInOut,
}

impl Default for EasingCurve {
    fn default() -> Self {
        Self::Smoothstep
    }
}

impl EasingCurve {
    pub fn apply(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Smoothstep => t * t * (3.0 - 2.0 * t),
            Self::CubicInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Self::SineInOut => -(std::f32::consts::PI * t).cos() / 2.0 + 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveDirection {
    Uniform,
    LeftToRight,
    RightToLeft,
    TopToBottom,
    BottomToTop,
    Diagonal,
    RadialOutward,
}

impl Default for WaveDirection {
    fn default() -> Self {
        Self::LeftToRight
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MorphSettings {
    pub render_mode: RenderMode,
    pub easing: EasingCurve,
    pub white_cutoff: u8,
    pub liquid_radius: f32,
    pub liquid_contrast: f32,
    pub arc_curvature: f32,
    pub loop_back_to_first: bool,
    pub wave_direction: WaveDirection,
    pub stroke_bands: u32,
    pub band_overlap: f32,
    #[serde(default = "default_sim_viscosity")]
    pub sim_viscosity: f32,
    #[serde(default = "default_sim_vorticity")]
    pub sim_vorticity: f32,
    #[serde(default = "default_sim_flip_ratio")]
    pub sim_flip_ratio: f32,
    #[serde(default = "default_sim_smoothing")]
    pub sim_smoothing: f32,
}

fn default_sim_viscosity() -> f32 { 0.35 }
fn default_sim_vorticity() -> f32 { 1.2 }
fn default_sim_flip_ratio() -> f32 { 0.85 }
fn default_sim_smoothing() -> f32 { 3.0 }

impl Default for MorphSettings {
    fn default() -> Self {
        Self {
            render_mode: RenderMode::LiquidInk,
            easing: EasingCurve::Smoothstep,
            white_cutoff: 252,
            liquid_radius: 2.5,
            liquid_contrast: 2.2,
            arc_curvature: 0.0,
            loop_back_to_first: true,
            wave_direction: WaveDirection::LeftToRight,
            stroke_bands: 6,
            band_overlap: 0.2,
            sim_viscosity: default_sim_viscosity(),
            sim_vorticity: default_sim_vorticity(),
            sim_flip_ratio: default_sim_flip_ratio(),
            sim_smoothing: default_sim_smoothing(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameEntry {
    pub id: u64,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    #[serde(skip)]
    pub grayscale: Vec<u8>,
    #[serde(skip)]
    pub last_grayscale: Option<Vec<u8>>,
    #[serde(default)]
    pub is_video: bool,
    pub hold_duration: f32,
    pub transition_duration: f32,
    pub override_wave_direction: Option<WaveDirection>,
    pub override_stroke_bands: Option<u32>,
}

impl FrameEntry {
    pub fn new(id: u64, name: String, source_path: Option<PathBuf>, width: u32, height: u32, grayscale: Vec<u8>, hold: f32, transition: f32) -> Self {
        Self {
            id,
            name,
            source_path,
            width,
            height,
            grayscale,
            last_grayscale: None,
            is_video: false,
            hold_duration: hold,
            transition_duration: transition,
            override_wave_direction: None,
            override_stroke_bands: None,
        }
    }

    /// Returns the first frame buffer (for images, the sole frame; for videos, frame 0).
    pub fn first_frame(&self) -> &[u8] {
        &self.grayscale
    }

    /// Returns the last frame buffer (for images, the sole frame; for videos, the final frame).
    pub fn last_frame(&self) -> &[u8] {
        self.last_grayscale.as_deref().unwrap_or(&self.grayscale)
    }

    pub fn active_ink_count(&self, white_cutoff: u8) -> usize {
        self.grayscale.iter().filter(|&&v| v < white_cutoff).count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfig {
    pub title: String,
    pub fps: u32,
    pub default_hold: f32,
    pub default_transition: f32,
    pub morph_settings: MorphSettings,
    pub canvas_size: Option<(u32, u32)>,
    pub frames_meta: Vec<FrameMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameMeta {
    pub id: u64,
    pub name: String,
    pub relative_path: Option<String>,
    #[serde(default)]
    pub is_video: bool,
    pub hold_duration: f32,
    pub transition_duration: f32,
    pub override_wave_direction: Option<WaveDirection>,
    pub override_stroke_bands: Option<u32>,
}

#[derive(Clone)]
pub struct Project {
    pub title: String,
    pub fps: u32,
    pub default_hold: f32,
    pub default_transition: f32,
    pub morph_settings: MorphSettings,
    pub canvas_size: Option<(u32, u32)>,
    pub frames: Vec<FrameEntry>,
    next_frame_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            title: "Untitled Comic".to_string(),
            fps: 30,
            default_hold: 1.5,
            default_transition: 1.0,
            morph_settings: MorphSettings::default(),
            canvas_size: None,
            frames: Vec::new(),
            next_frame_id: 1,
        }
    }
}

impl Project {
    pub fn add_frame_from_image(&mut self, name: String, path: Option<PathBuf>, img: DynamicImage) -> Result<u64> {
        let (orig_w, orig_h) = img.dimensions();
        let target_size = self.canvas_size.unwrap_or((orig_w, orig_h));

        let gray_img: GrayImage = if (orig_w, orig_h) == target_size {
            img.to_luma8()
        } else {
            img.resize_exact(target_size.0, target_size.1, image::imageops::FilterType::Lanczos3).to_luma8()
        };

        if self.canvas_size.is_none() {
            self.canvas_size = Some(target_size);
        }

        let id = self.next_frame_id;
        self.next_frame_id += 1;

        let frame = FrameEntry::new(
            id,
            name,
            path,
            target_size.0,
            target_size.1,
            gray_img.into_raw(),
            self.default_hold,
            self.default_transition,
        );

        self.frames.push(frame);
        Ok(id)
    }

    pub fn load_image_file(&mut self, path: &Path) -> Result<u64> {
        let img = ImageReader::open(path)
            .with_context(|| format!("Failed to open image file: {}", path.display()))?
            .decode()
            .with_context(|| format!("Failed to decode image: {}", path.display()))?;

        let name = path.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Frame".to_string());

        self.add_frame_from_image(name, Some(path.to_path_buf()), img)
    }

    /// Loads an MP4 video as a single storyboard item, extracting its first and last frames.
    pub fn load_video_file(&mut self, path: &Path) -> Result<u64> {
        let (orig_w, orig_h, duration) = crate::video::probe_video_info(path)?;
        let target_size = self.canvas_size.unwrap_or((orig_w, orig_h));
        let (first_gray, last_gray) = crate::video::extract_video_boundary_frames(path, target_size)?;

        if self.canvas_size.is_none() {
            self.canvas_size = Some(target_size);
        }

        let name = path.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Video".to_string());

        let id = self.next_frame_id;
        self.next_frame_id += 1;

        let mut frame = FrameEntry::new(
            id,
            name,
            Some(path.to_path_buf()),
            target_size.0,
            target_size.1,
            first_gray,
            duration.max(0.05),
            self.default_transition,
        );
        frame.is_video = true;
        frame.last_grayscale = Some(last_gray);

        self.frames.push(frame);
        Ok(id)
    }

    /// Dispatches to `load_video_file` for `.mp4` files or `load_image_file` for images.
    pub fn load_media_file(&mut self, path: &Path) -> Result<u64> {
        let is_mp4 = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("mp4"))
            .unwrap_or(false);

        if is_mp4 {
            self.load_video_file(path)
        } else {
            self.load_image_file(path)
        }
    }

    pub fn load_sample_comic_frames(&mut self) -> Result<()> {
        let w = 480;
        let h = 480;
        self.frames.clear();
        self.canvas_size = Some((w, h));

        // Generate 3 procedural high-contrast comic book frames:
        // Frame 1: Comic panel with speech bubble / eye shape
        let mut f1 = vec![255u8; (w * h) as usize];
        draw_filled_circle(&mut f1, w, h, w / 2, h / 2, 140, 20);
        draw_filled_circle(&mut f1, w, h, w / 2, h / 2, 110, 255);
        draw_filled_circle(&mut f1, w, h, w / 2, h / 2, 60, 0);
        draw_thick_line(&mut f1, w, h, 60, 420, 420, 420, 10, 0);

        // Frame 2: Comic hero mask / bat silhouette
        let mut f2 = vec![255u8; (w * h) as usize];
        draw_filled_rect(&mut f2, w, h, 100, 180, 280, 120, 10);
        draw_filled_triangle(&mut f2, w, h, 140, 180, 100, 100, 180, 180, 10);
        draw_filled_triangle(&mut f2, w, h, 340, 180, 380, 100, 300, 180, 10);
        draw_filled_circle(&mut f2, w, h, 190, 230, 25, 255);
        draw_filled_circle(&mut f2, w, h, 290, 230, 25, 255);

        // Frame 3: Comic burst / POW star
        let mut f3 = vec![255u8; (w * h) as usize];
        draw_star_burst(&mut f3, w, h, w / 2, h / 2, 12, 180.0, 70.0, 15);
        draw_filled_circle(&mut f3, w, h, w / 2, h / 2, 45, 255);
        draw_filled_circle(&mut f3, w, h, w / 2, h / 2, 25, 0);

        self.frames.push(FrameEntry::new(1, "Panel 1 - Eye of the Storm".to_string(), None, w, h, f1, 1.5, 1.2));
        self.frames.push(FrameEntry::new(2, "Panel 2 - Mask in the Shadows".to_string(), None, w, h, f2, 1.5, 1.2));
        self.frames.push(FrameEntry::new(3, "Panel 3 - Energy Burst".to_string(), None, w, h, f3, 1.5, 1.2));
        self.next_frame_id = 4;
        Ok(())
    }

    pub fn save_project_file(&self, path: &Path) -> Result<()> {
        let parent = path.parent().unwrap_or(Path::new("."));
        let mut frames_meta = Vec::new();

        for frame in &self.frames {
            let rel_path = if let Some(src) = &frame.source_path {
                src.to_string_lossy().to_string()
            } else {
                let img_filename = format!("frame_{:03}.png", frame.id);
                let img_path = parent.join(&img_filename);
                let gray = GrayImage::from_raw(frame.width, frame.height, frame.grayscale.clone())
                    .context("Invalid frame buffer for save")?;
                gray.save(&img_path)?;
                img_filename
            };

            frames_meta.push(FrameMeta {
                id: frame.id,
                name: frame.name.clone(),
                relative_path: Some(rel_path),
                is_video: frame.is_video,
                hold_duration: frame.hold_duration,
                transition_duration: frame.transition_duration,
                override_wave_direction: frame.override_wave_direction,
                override_stroke_bands: frame.override_stroke_bands,
            });
        }

        let config = ProjectConfig {
            title: self.title.clone(),
            fps: self.fps,
            default_hold: self.default_hold,
            default_transition: self.default_transition,
            morph_settings: self.morph_settings.clone(),
            canvas_size: self.canvas_size,
            frames_meta,
        };

        let json = serde_json::to_string_pretty(&config)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    pub fn load_project_file(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let config: ProjectConfig = serde_json::from_str(&content)?;
        let parent = path.parent().unwrap_or(Path::new("."));

        let mut project = Self {
            title: config.title,
            fps: config.fps,
            default_hold: config.default_hold,
            default_transition: config.default_transition,
            morph_settings: config.morph_settings,
            canvas_size: config.canvas_size,
            frames: Vec::new(),
            next_frame_id: 1,
        };

        for meta in config.frames_meta {
            if let Some(rel) = meta.relative_path {
                let full_path = parent.join(&rel);
                if full_path.exists() {
                    let is_video = meta.is_video
                        || full_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("mp4"))
                            .unwrap_or(false);

                    let mut entry = if is_video {
                        let (orig_w, orig_h, duration) = crate::video::probe_video_info(&full_path)?;
                        let target_size = project.canvas_size.unwrap_or((orig_w, orig_h));
                        let (first_gray, last_gray) =
                            crate::video::extract_video_boundary_frames(&full_path, target_size)?;
                        if project.canvas_size.is_none() {
                            project.canvas_size = Some(target_size);
                        }
                        let mut e = FrameEntry::new(
                            meta.id,
                            meta.name,
                            Some(full_path),
                            target_size.0,
                            target_size.1,
                            first_gray,
                            if meta.hold_duration > 0.0 { meta.hold_duration } else { duration },
                            meta.transition_duration,
                        );
                        e.is_video = true;
                        e.last_grayscale = Some(last_gray);
                        e
                    } else {
                        let img = ImageReader::open(&full_path)?.decode()?;
                        let (w, h) = img.dimensions();
                        let target_size = project.canvas_size.unwrap_or((w, h));
                        let gray_img = img
                            .resize_exact(target_size.0, target_size.1, image::imageops::FilterType::Lanczos3)
                            .to_luma8();
                        if project.canvas_size.is_none() {
                            project.canvas_size = Some(target_size);
                        }
                        FrameEntry::new(
                            meta.id,
                            meta.name,
                            Some(full_path),
                            target_size.0,
                            target_size.1,
                            gray_img.into_raw(),
                            meta.hold_duration,
                            meta.transition_duration,
                        )
                    };
                    entry.override_wave_direction = meta.override_wave_direction;
                    entry.override_stroke_bands = meta.override_stroke_bands;
                    project.frames.push(entry);
                    if meta.id >= project.next_frame_id {
                        project.next_frame_id = meta.id + 1;
                    }
                }
            }
        }

        Ok(project)
    }

    pub fn apply_bulk_durations(&mut self, hold: f32, transition: f32) {
        self.default_hold = hold;
        self.default_transition = transition;
        for frame in &mut self.frames {
            if !frame.is_video {
                frame.hold_duration = hold;
            }
            frame.transition_duration = transition;
        }
    }

    pub fn move_frame(&mut self, from: usize, to: usize) {
        if from < self.frames.len() && to < self.frames.len() && from != to {
            let f = self.frames.remove(from);
            self.frames.insert(to, f);
        }
    }

    pub fn remove_frame(&mut self, index: usize) {
        if index < self.frames.len() {
            self.frames.remove(index);
            if self.frames.is_empty() {
                self.canvas_size = None;
            }
        }
    }
}

// Procedural drawing helpers for demo sample frames
fn draw_filled_circle(buf: &mut [u8], w: u32, h: u32, cx: u32, cy: u32, r: u32, val: u8) {
    let r_sq = (r * r) as i64;
    let min_x = (cx as i64 - r as i64).max(0) as u32;
    let max_x = (cx as i64 + r as i64).min(w as i64 - 1) as u32;
    let min_y = (cy as i64 - r as i64).max(0) as u32;
    let max_y = (cy as i64 + r as i64).min(h as i64 - 1) as u32;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = x as i64 - cx as i64;
            let dy = y as i64 - cy as i64;
            if dx * dx + dy * dy <= r_sq {
                buf[(y * w + x) as usize] = val;
            }
        }
    }
}

fn draw_filled_rect(buf: &mut [u8], w: u32, h: u32, x: u32, y: u32, rw: u32, rh: u32, val: u8) {
    let max_x = (x + rw).min(w);
    let max_y = (y + rh).min(h);
    for cy in y..max_y {
        for cx in x..max_x {
            buf[(cy * w + cx) as usize] = val;
        }
    }
}

fn draw_thick_line(buf: &mut [u8], w: u32, h: u32, x0: u32, y0: u32, x1: u32, y1: u32, thickness: u32, val: u8) {
    let rad = (thickness / 2).max(1);
    let dx = x1 as i32 - x0 as i32;
    let dy = y1 as i32 - y0 as i32;
    let steps = (dx.abs().max(dy.abs())).max(1);
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let x = (x0 as f32 + t * dx as f32) as u32;
        let y = (y0 as f32 + t * dy as f32) as u32;
        draw_filled_circle(buf, w, h, x, y, rad, val);
    }
}

fn draw_filled_triangle(buf: &mut [u8], w: u32, h: u32, x0: u32, y0: u32, x1: u32, y1: u32, x2: u32, y2: u32, val: u8) {
    let min_x = x0.min(x1).min(x2);
    let max_x = x0.max(x1).max(x2).min(w - 1);
    let min_y = y0.min(y1).min(y2);
    let max_y = y0.max(y1).max(y2).min(h - 1);

    let sign = |p1x: f32, p1y: f32, p2x: f32, p2y: f32, p3x: f32, p3y: f32| -> f32 {
        (p1x - p3x) * (p2y - p3y) - (p2x - p3x) * (p1y - p3y)
    };

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32;
            let py = y as f32;
            let d1 = sign(px, py, x0 as f32, y0 as f32, x1 as f32, y1 as f32);
            let d2 = sign(px, py, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
            let d3 = sign(px, py, x2 as f32, y2 as f32, x0 as f32, y0 as f32);

            let has_neg = (d1 < 0.0) || (d2 < 0.0) || (d3 < 0.0);
            let has_pos = (d1 > 0.0) || (d2 > 0.0) || (d3 > 0.0);

            if !(has_neg && has_pos) {
                buf[(y * w + x) as usize] = val;
            }
        }
    }
}

fn draw_star_burst(buf: &mut [u8], w: u32, h: u32, cx: u32, cy: u32, points: usize, r_outer: f32, r_inner: f32, val: u8) {
    let mut poly_pts = Vec::new();
    let count = points * 2;
    for i in 0..count {
        let angle = i as f32 * std::f32::consts::PI / points as f32;
        let r = if i % 2 == 0 { r_outer } else { r_inner };
        let x = cx as f32 + r * angle.cos();
        let y = cy as f32 + r * angle.sin();
        poly_pts.push((x.clamp(0.0, w as f32 - 1.0) as u32, y.clamp(0.0, h as f32 - 1.0) as u32));
    }

    for i in 0..poly_pts.len() {
        let next = (i + 1) % poly_pts.len();
        draw_filled_triangle(buf, w, h, cx, cy, poly_pts[i].0, poly_pts[i].1, poly_pts[next].0, poly_pts[next].1, val);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frame_entry_boundary_frames_and_bulk_durations() {
        let mut proj = Project::default();
        let img_frame = FrameEntry::new(1, "img.png".to_string(), None, 2, 2, vec![10, 20, 30, 40], 1.5, 1.0);
        assert_eq!(img_frame.first_frame(), &[10, 20, 30, 40]);
        assert_eq!(img_frame.last_frame(), &[10, 20, 30, 40]);

        let mut vid_frame = FrameEntry::new(2, "clip.mp4".to_string(), None, 2, 2, vec![1, 2, 3, 4], 3.25, 1.0);
        vid_frame.is_video = true;
        vid_frame.last_grayscale = Some(vec![200, 210, 220, 230]);
        assert_eq!(vid_frame.first_frame(), &[1, 2, 3, 4]);
        assert_eq!(vid_frame.last_frame(), &[200, 210, 220, 230]);

        proj.frames.push(img_frame);
        proj.frames.push(vid_frame);
        proj.apply_bulk_durations(2.5, 0.8);

        assert!((proj.frames[0].hold_duration - 2.5).abs() < 1e-6);
        assert!((proj.frames[0].transition_duration - 0.8).abs() < 1e-6);
        assert!((proj.frames[1].hold_duration - 3.25).abs() < 1e-6);
        assert!((proj.frames[1].transition_duration - 0.8).abs() < 1e-6);
    }
}
