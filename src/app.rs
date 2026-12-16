use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use crate::export::{ExportFormat, ExportProgress, Exporter, Mp4Quality};
use crate::fluid::LiquidSimSequence;
use crate::morph::{render_transition_frame, TransitionCoupling};
use crate::project::{EasingCurve, Project, RenderMode, WaveDirection};
use crate::timeline::{Timeline, TimelineState};

pub struct LiquidBookApp {
    project: Project,
    timeline: Timeline,
    couplings: HashMap<(usize, usize), TransitionCoupling>,
    liquid_sims: HashMap<(usize, usize), LiquidSimSequence>,
    current_time: f32,
    is_playing: bool,
    playback_speed: f32,
    last_frame_instant: Instant,
    active_texture: Option<TextureHandle>,
    thumbnail_textures: HashMap<u64, TextureHandle>,
    needs_cache_rebuild: bool,
    export_progress: Option<Arc<ExportProgress>>,
    export_thread: Option<std::thread::JoinHandle<anyhow::Result<()>>>,
    export_status_msg: Option<String>,
    mp4_quality: Mp4Quality,
    auto_resize_mismatched: bool,
}

impl Default for LiquidBookApp {
    fn default() -> Self {
        let mut project = Project::default();
        let _ = project.load_sample_comic_frames();
        let timeline = Timeline::build(&project);

        Self {
            project,
            timeline,
            couplings: HashMap::new(),
            liquid_sims: HashMap::new(),
            current_time: 0.0,
            is_playing: false,
            playback_speed: 1.0,
            last_frame_instant: Instant::now(),
            active_texture: None,
            thumbnail_textures: HashMap::new(),
            needs_cache_rebuild: true,
            export_progress: None,
            export_thread: None,
            export_status_msg: None,
            mp4_quality: Mp4Quality::Balanced,
            auto_resize_mismatched: true,
        }
    }
}

impl LiquidBookApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self::default()
    }

    fn rebuild_timeline_and_cache(&mut self) {
        self.timeline = Timeline::build(&self.project);
        self.couplings.clear();
        self.liquid_sims.clear();

        let pairs = Exporter::precompute_couplings(&self.project);
        if self.project.morph_settings.render_mode == RenderMode::LiquidSimulation {
            let sims = Exporter::precompute_liquid_sims(&self.project, &pairs);
            for (pair, sim) in sims {
                self.liquid_sims.insert(pair, sim);
            }
        }
        for (pair, coupling) in pairs {
            self.couplings.insert(pair, coupling);
        }

        self.needs_cache_rebuild = false;
    }

    fn handle_file_drop(&mut self, ctx: &egui::Context) {
        let dropped_files = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped_files {
            if let Some(path) = file.path {
                if let Err(e) = self.project.load_media_file(&path) {
                    self.export_status_msg = Some(format!("Error loading {}: {}", path.display(), e));
                } else {
                    self.needs_cache_rebuild = true;
                }
            }
        }
    }

    fn render_current_viewport_pixels(&self) -> (u32, u32, Vec<u8>) {
        let (w, h) = self.project.canvas_size.unwrap_or((480, 480));
        let total = (w * h) as usize;

        if self.project.frames.is_empty() {
            return (w, h, vec![240u8; total]);
        }

        let state = self.timeline.evaluate(self.current_time);
        let pixels = match state {
            TimelineState::Hold { frame_idx, .. } => {
                if frame_idx < self.project.frames.len() {
                    self.project.frames[frame_idx].grayscale.clone()
                } else {
                    vec![255u8; total]
                }
            }
            TimelineState::Transition { from_idx, to_idx, progress, .. } => {
                if self.project.morph_settings.render_mode == RenderMode::LiquidSimulation {
                    if let Some(sim) = self.liquid_sims.get(&(from_idx, to_idx)) {
                        sim.sample(progress)
                    } else if from_idx < self.project.frames.len() {
                        self.project.frames[from_idx].last_frame().to_vec()
                    } else {
                        vec![255u8; total]
                    }
                } else if let Some(coup) = self.couplings.get(&(from_idx, to_idx)) {
                    let mut effective_settings = self.project.morph_settings.clone();
                    if let Some(f) = self.project.frames.get(from_idx) {
                        if let Some(override_dir) = f.override_wave_direction {
                            effective_settings.wave_direction = override_dir;
                        }
                        if let Some(override_bands) = f.override_stroke_bands {
                            effective_settings.stroke_bands = override_bands;
                        }
                    }

                    render_transition_frame(
                        coup,
                        self.project.frames[from_idx].last_frame(),
                        self.project.frames[to_idx].first_frame(),
                        progress,
                        &effective_settings,
                    )
                } else if from_idx < self.project.frames.len() {
                    self.project.frames[from_idx].last_frame().to_vec()
                } else {
                    vec![255u8; total]
                }
            }
            TimelineState::Empty => vec![255u8; total],
        };

        (w, h, pixels)
    }

    fn update_active_texture(&mut self, ctx: &egui::Context) {
        let (w, h, gray_pixels) = self.render_current_viewport_pixels();
        let mut color_pixels = Vec::with_capacity((w * h) as usize);
        for &luma in &gray_pixels {
            color_pixels.push(Color32::from_gray(luma));
        }

        let image = ColorImage {
            size: [w as usize, h as usize],
            pixels: color_pixels,
        };

        if let Some(tex) = &mut self.active_texture {
            tex.set(image, TextureOptions::LINEAR);
        } else {
            self.active_texture = Some(ctx.load_texture("viewport", image, TextureOptions::LINEAR));
        }
    }

    fn get_thumbnail_id(&mut self, ctx: &egui::Context, frame_id: u64, w: u32, h: u32, grayscale: &[u8]) -> egui::TextureId {
        match self.thumbnail_textures.entry(frame_id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.get().id(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let mut color_pixels = Vec::with_capacity(grayscale.len());
                for &luma in grayscale {
                    color_pixels.push(Color32::from_gray(luma));
                }
                let image = ColorImage {
                    size: [w as usize, h as usize],
                    pixels: color_pixels,
                };
                let tex = ctx.load_texture(format!("thumb_{}", frame_id), image, TextureOptions::LINEAR);
                entry.insert(tex).id()
            }
        }
    }
}

impl eframe::App for LiquidBookApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame_instant).as_secs_f32();
        self.last_frame_instant = now;

        self.handle_file_drop(ctx);

        if self.needs_cache_rebuild {
            self.rebuild_timeline_and_cache();
        }

        // Advance timeline if playing
        if self.is_playing && self.timeline.total_duration > 0.0 {
            self.current_time += dt * self.playback_speed;
            if self.current_time >= self.timeline.total_duration {
                self.current_time = self.current_time.rem_euclid(self.timeline.total_duration);
            }
            ctx.request_repaint();
        }

        // Check background export status
        if let Some(thread) = self.export_thread.take() {
            if thread.is_finished() {
                match thread.join() {
                    Ok(Ok(())) => {
                        self.export_status_msg = Some("Export completed successfully!".to_string());
                    }
                    Ok(Err(e)) => {
                        self.export_status_msg = Some(format!("Export failed: {}", e));
                    }
                    Err(_) => {
                        self.export_status_msg = Some("Export thread panicked".to_string());
                    }
                }
                self.export_progress = None;
            } else {
                self.export_thread = Some(thread);
                ctx.request_repaint();
            }
        }

        // Top Toolbar
        egui::TopBottomPanel::top("top_panel").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Open Project (.lbook.json)...").clicked() {
                        ui.close_menu();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Liquid Book Project", &["json", "lbook.json"])
                            .pick_file()
                        {
                            match Project::load_project_file(&path) {
                                Ok(proj) => {
                                    self.project = proj;
                                    self.thumbnail_textures.clear();
                                    self.needs_cache_rebuild = true;
                                    self.current_time = 0.0;
                                }
                                Err(e) => {
                                    self.export_status_msg = Some(format!("Failed to open project: {}", e));
                                }
                            }
                        }
                    }

                    if ui.button("Save Project As...").clicked() {
                        ui.close_menu();
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("comic_project.lbook.json")
                            .save_file()
                        {
                            if let Err(e) = self.project.save_project_file(&path) {
                                self.export_status_msg = Some(format!("Failed to save: {}", e));
                            } else {
                                self.export_status_msg = Some(format!("Project saved to {}", path.display()));
                            }
                        }
                    }

                    ui.separator();

                    if ui.button("Load Sample Comic Panels").clicked() {
                        ui.close_menu();
                        let _ = self.project.load_sample_comic_frames();
                        self.thumbnail_textures.clear();
                        self.needs_cache_rebuild = true;
                        self.current_time = 0.0;
                    }
                });

                ui.menu_button("Export", |ui| {
                    ui.label("MP4 Quality (H.264):");
                    for q in Mp4Quality::ALL {
                        ui.radio_value(&mut self.mp4_quality, q, q.label());
                    }
                    ui.separator();

                    if ui.button("Export MP4 Video (via ffmpeg)...").clicked() {
                        ui.close_menu();
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("comic_morph.mp4")
                            .add_filter("MP4 Video", &["mp4"])
                            .save_file()
                        {
                            self.start_export(ExportFormat::Mp4, path);
                        }
                    }

                    if ui.button("Export Animated GIF...").clicked() {
                        ui.close_menu();
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("comic_morph.gif")
                            .add_filter("GIF Image", &["gif"])
                            .save_file()
                        {
                            self.start_export(ExportFormat::Gif, path);
                        }
                    }

                    if ui.button("Export PNG Sequence Folder...").clicked() {
                        ui.close_menu();
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.start_export(ExportFormat::PngSequence, dir);
                        }
                    }
                });

                ui.separator();
                if ui.button("Add Media...").clicked() {
                    if let Some(paths) = rfd::FileDialog::new()
                        .add_filter("Images & Videos", &["png", "jpg", "jpeg", "webp", "bmp", "mp4"])
                        .pick_files()
                    {
                        for path in paths {
                            if let Err(e) = self.project.load_media_file(&path) {
                                self.export_status_msg = Some(format!("Error loading {}: {}", path.display(), e));
                            }
                        }
                        self.needs_cache_rebuild = true;
                    }
                }

                ui.checkbox(&mut self.auto_resize_mismatched, "Auto-fit frame dimensions");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(msg) = &self.export_status_msg {
                        ui.label(egui::RichText::new(msg).small().color(Color32::from_rgb(200, 220, 255)));
                    }
                });
            });

            // Export progress bar if exporting
            if let Some(prog) = &self.export_progress {
                ui.horizontal(|ui| {
                    let ratio = prog.progress_ratio();
                    let cur = prog.current_frame.load(Ordering::Relaxed);
                    let tot = prog.total_frames.load(Ordering::Relaxed);
                    ui.add(egui::ProgressBar::new(ratio).show_percentage().text(format!("Exporting frame {}/{}", cur, tot)));
                    if ui.button("Cancel").clicked() {
                        prog.cancel();
                    }
                });
            }
        });

        // Left Panel — Frames & Timing
        egui::SidePanel::left("frames_panel").min_width(280.0).max_width(340.0).show(ctx, |ui| {
            ui.heading("Frames & Timing");
            ui.label(egui::RichText::new("Drag & drop images or MP4 videos here, or use 'Add Media...'").small().weak());

            ui.separator();

            // Bulk settings
            ui.collapsing("Bulk Duration Presets", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Hold (s):");
                    ui.add(egui::DragValue::new(&mut self.project.default_hold).speed(0.1).range(0.1..=30.0));
                });
                ui.horizontal(|ui| {
                    ui.label("Transition (s):");
                    ui.add(egui::DragValue::new(&mut self.project.default_transition).speed(0.1).range(0.1..=10.0));
                });
                if ui.button("Apply Defaults to All Frames").clicked() {
                    let h = self.project.default_hold;
                    let tr = self.project.default_transition;
                    self.project.apply_bulk_durations(h, tr);
                    self.needs_cache_rebuild = true;
                }
            });

            ui.separator();

            // Frame List
            let mut move_op = None;
            let mut delete_op = None;
            let mut changed_timing = false;
            let white_cutoff = self.project.morph_settings.white_cutoff;
            let num_frames = self.project.frames.len();

            egui::ScrollArea::vertical().show(ui, |ui| {
                for idx in 0..num_frames {
                    let (id, name, width, height, active_ink, gray_clone) = {
                        let f = &self.project.frames[idx];
                        (f.id, f.name.clone(), f.width, f.height, f.active_ink_count(white_cutoff), f.grayscale.clone())
                    };

                    let thumb_id = self.get_thumbnail_id(ctx, id, width, height, &gray_clone);

                    let frame = &mut self.project.frames[idx];
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.image(egui::load::SizedTexture::new(thumb_id, Vec2::new(54.0, 54.0)));

                            ui.vertical(|ui| {
                                if frame.is_video {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("[MP4]").small().strong().color(Color32::from_rgb(130, 200, 255)));
                                        ui.label(egui::RichText::new(&name).strong());
                                    });
                                } else {
                                    ui.label(egui::RichText::new(&name).strong());
                                }
                                ui.label(egui::RichText::new(format!("{}x{} | {} active ink", width, height, active_ink)).small().weak());

                                ui.horizontal(|ui| {
                                    if idx > 0 && ui.small_button("Up").clicked() {
                                        move_op = Some((idx, idx - 1));
                                    }
                                    if idx + 1 < num_frames && ui.small_button("Down").clicked() {
                                        move_op = Some((idx, idx + 1));
                                    }
                                    if ui.small_button("Delete").clicked() {
                                        delete_op = Some(idx);
                                    }
                                });
                            });
                        });

                        ui.horizontal(|ui| {
                            if frame.is_video {
                                ui.label(format!("Video: {:.2}s", frame.hold_duration));
                            } else {
                                ui.label("Hold (s):");
                                if ui.add(egui::DragValue::new(&mut frame.hold_duration).speed(0.05).range(0.05..=60.0)).changed() {
                                    changed_timing = true;
                                }
                            }
                            ui.label("Morph (s):");
                            if ui.add(egui::DragValue::new(&mut frame.transition_duration).speed(0.05).range(0.05..=30.0)).changed() {
                                changed_timing = true;
                            }
                        });

                        egui::CollapsingHeader::new("Transition Wave Override")
                            .id_salt(format!("wave_override_header_{}", id))
                            .show(ui, |ui| {
                                let mut has_override = frame.override_wave_direction.is_some();
                                if ui.checkbox(&mut has_override, "Custom Wave Direction").changed() {
                                    if has_override {
                                        frame.override_wave_direction = Some(WaveDirection::LeftToRight);
                                    } else {
                                        frame.override_wave_direction = None;
                                    }
                                }

                                if let Some(dir) = &mut frame.override_wave_direction {
                                    egui::ComboBox::from_id_salt(format!("override_wave_{}", id))
                                        .selected_text(format!("{:?}", dir))
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(dir, WaveDirection::LeftToRight, "Left To Right");
                                            ui.selectable_value(dir, WaveDirection::RightToLeft, "Right To Left");
                                            ui.selectable_value(dir, WaveDirection::TopToBottom, "Top To Bottom");
                                            ui.selectable_value(dir, WaveDirection::BottomToTop, "Bottom To Top");
                                            ui.selectable_value(dir, WaveDirection::Diagonal, "Diagonal");
                                            ui.selectable_value(dir, WaveDirection::RadialOutward, "Radial Outward");
                                            ui.selectable_value(dir, WaveDirection::Uniform, "Uniform (All at once)");
                                        });
                                }

                                let mut has_band_override = frame.override_stroke_bands.is_some();
                                if ui.checkbox(&mut has_band_override, "Custom Stroke Passes").changed() {
                                    if has_band_override {
                                        frame.override_stroke_bands = Some(6);
                                    } else {
                                        frame.override_stroke_bands = None;
                                    }
                                }

                                if let Some(bands) = &mut frame.override_stroke_bands {
                                    ui.horizontal(|ui| {
                                        ui.label("Bands:");
                                        ui.add(egui::Slider::new(bands, 1..=24));
                                    });
                                }
                            });
                    });
                }
            });

            if changed_timing {
                self.needs_cache_rebuild = true;
            }

            if let Some((from, to)) = move_op {
                self.project.move_frame(from, to);
                self.needs_cache_rebuild = true;
            }
            if let Some(del_idx) = delete_op {
                self.project.remove_frame(del_idx);
                self.needs_cache_rebuild = true;
            }
        });

        // Right Panel — Morph & Liquid Ink Controls
        egui::SidePanel::right("morph_panel").min_width(260.0).max_width(320.0).show(ctx, |ui| {
            ui.heading("Morph & Liquid Ink");
            ui.separator();

            ui.label(egui::RichText::new("Rendering Mode").strong());
            ui.horizontal(|ui| {
                if ui.selectable_value(&mut self.project.morph_settings.render_mode, RenderMode::LiquidInk, "Liquid Ink").changed() {
                    self.needs_cache_rebuild = true;
                }
                if ui.selectable_value(&mut self.project.morph_settings.render_mode, RenderMode::CrispParticles, "Crisp Particles").changed() {
                    self.needs_cache_rebuild = true;
                }
                if ui.selectable_value(&mut self.project.morph_settings.render_mode, RenderMode::LiquidSimulation, "Liquid Sim").changed() {
                    self.needs_cache_rebuild = true;
                }
            });

            ui.add_space(8.0);
            let is_liquid_sim = self.project.morph_settings.render_mode == RenderMode::LiquidSimulation;
            let mut sim_dirty = false;
            ui.label(egui::RichText::new("Drawing Wavefront & Stroke Passes").strong());
            ui.horizontal(|ui| {
                ui.label("Direction:");
                egui::ComboBox::from_id_salt("global_wave_dir")
                    .selected_text(format!("{:?}", self.project.morph_settings.wave_direction))
                    .show_ui(ui, |ui| {
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::LeftToRight, "Left To Right").changed();
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::RightToLeft, "Right To Left").changed();
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::TopToBottom, "Top To Bottom").changed();
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::BottomToTop, "Bottom To Top").changed();
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::Diagonal, "Diagonal").changed();
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::RadialOutward, "Radial Outward").changed();
                        sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.wave_direction, WaveDirection::Uniform, "Uniform (All at once)").changed();
                    });
            });

            ui.horizontal(|ui| {
                ui.label("Stroke Passes:");
                sim_dirty |= ui.add(egui::Slider::new(&mut self.project.morph_settings.stroke_bands, 1..=24)).drag_stopped();
            });

            ui.horizontal(|ui| {
                ui.label("Stroke Overlap:");
                sim_dirty |= ui.add(egui::Slider::new(&mut self.project.morph_settings.band_overlap, 0.0..=1.0)).drag_stopped();
            });

            ui.add_space(8.0);
            ui.label(egui::RichText::new("Easing Curve").strong());
            egui::ComboBox::from_id_salt("easing_combo")
                .selected_text(format!("{:?}", self.project.morph_settings.easing))
                .show_ui(ui, |ui| {
                    sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.easing, EasingCurve::Smoothstep, "Smoothstep").changed();
                    sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.easing, EasingCurve::CubicInOut, "CubicInOut").changed();
                    sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.easing, EasingCurve::SineInOut, "SineInOut").changed();
                    sim_dirty |= ui.selectable_value(&mut self.project.morph_settings.easing, EasingCurve::Linear, "Linear").changed();
                });

            ui.add_space(8.0);
            if self.project.morph_settings.render_mode == RenderMode::LiquidInk {
                ui.label(egui::RichText::new("Liquid Ink Parameters").strong());
                ui.horizontal(|ui| {
                    ui.label("Droplet Radius:");
                    ui.add(egui::Slider::new(&mut self.project.morph_settings.liquid_radius, 0.5..=10.0).text("px"));
                });
                ui.horizontal(|ui| {
                    ui.label("Metaball Contrast:");
                    ui.add(egui::Slider::new(&mut self.project.morph_settings.liquid_contrast, 1.0..=8.0));
                });
            } else if self.project.morph_settings.render_mode == RenderMode::LiquidSimulation {
                ui.label(egui::RichText::new("Liquid Simulation Physics").strong());
                let mut sim_changed = false;
                ui.horizontal(|ui| {
                    ui.label("Viscosity:");
                    sim_changed |= ui.add(egui::Slider::new(&mut self.project.morph_settings.sim_viscosity, 0.0..=1.0)).drag_stopped();
                });
                ui.horizontal(|ui| {
                    ui.label("Swirl (Vorticity):");
                    sim_changed |= ui.add(egui::Slider::new(&mut self.project.morph_settings.sim_vorticity, 0.0..=4.0)).drag_stopped();
                });
                ui.horizontal(|ui| {
                    ui.label("Fluidity (FLIP):");
                    sim_changed |= ui.add(egui::Slider::new(&mut self.project.morph_settings.sim_flip_ratio, 0.0..=1.0)).drag_stopped();
                });
                ui.horizontal(|ui| {
                    ui.label("Droplet Smoothing:");
                    sim_changed |= ui.add(egui::Slider::new(&mut self.project.morph_settings.sim_smoothing, 0.5..=8.0).text("px")).drag_stopped();
                });
                ui.horizontal(|ui| {
                    ui.label("Ink Contrast:");
                    sim_changed |= ui.add(egui::Slider::new(&mut self.project.morph_settings.liquid_contrast, 1.0..=8.0)).drag_stopped();
                });
                if sim_changed {
                    self.needs_cache_rebuild = true;
                }
            }

            ui.horizontal(|ui| {
                ui.label("Flight Arc:");
                sim_dirty |= ui.add(egui::Slider::new(&mut self.project.morph_settings.arc_curvature, -1.0..=1.0)).drag_stopped();
            });

            ui.horizontal(|ui| {
                ui.label("Paper Cutoff:");
                if ui.add(egui::Slider::new(&mut self.project.morph_settings.white_cutoff, 200..=255)).changed() {
                    self.needs_cache_rebuild = true;
                }
            });

            ui.separator();
            ui.label(egui::RichText::new("Animation Settings").strong());
            ui.horizontal(|ui| {
                ui.label("Project FPS:");
                sim_dirty |= ui.add(egui::DragValue::new(&mut self.project.fps).range(1..=120)).changed();
            });

            if is_liquid_sim && sim_dirty {
                self.needs_cache_rebuild = true;
            }

            if ui.checkbox(&mut self.project.morph_settings.loop_back_to_first, "Loop Last Frame -> First Frame").changed() {
                self.needs_cache_rebuild = true;
            }

            ui.separator();
            ui.label(egui::RichText::new("Optimal Transport Cache").strong());
            ui.label(format!("Cached Transitions: {}", self.couplings.len()));
            let total_particles: usize = self.couplings.values().map(|c| c.particles.len()).sum();
            ui.label(format!("Active Particles: {}", total_particles));

            if ui.button("Recompute Couplings").clicked() {
                self.rebuild_timeline_and_cache();
            }
        });

        // Bottom Panel — Playback & Timeline Scrubber
        egui::TopBottomPanel::bottom("timeline_panel").min_height(100.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let play_icon = if self.is_playing { "⏸ Pause" } else { "▶ Play" };
                if ui.button(play_icon).clicked() {
                    self.is_playing = !self.is_playing;
                }

                if ui.button("⏮ First").clicked() {
                    self.current_time = 0.0;
                }

                ui.label(format!("{:.2}s / {:.2}s", self.current_time, self.timeline.total_duration));

                ui.separator();
                ui.label("Speed:");
                ui.selectable_value(&mut self.playback_speed, 0.5, "0.5x");
                ui.selectable_value(&mut self.playback_speed, 1.0, "1x");
                ui.selectable_value(&mut self.playback_speed, 2.0, "2x");

                let state = self.timeline.evaluate(self.current_time);
                match state {
                    TimelineState::Hold { frame_idx, .. } => {
                        let name = self.project.frames.get(frame_idx).map(|f| f.name.as_str()).unwrap_or("?");
                        ui.label(egui::RichText::new(format!("Holding Frame {}: {}", frame_idx + 1, name)).color(Color32::from_rgb(140, 240, 140)));
                    }
                    TimelineState::Transition { from_idx, to_idx, progress, .. } => {
                        ui.label(egui::RichText::new(format!("Morphing {} -> {} ({:.0}%)", from_idx + 1, to_idx + 1, progress * 100.0)).color(Color32::from_rgb(255, 200, 100)));
                    }
                    TimelineState::Empty => {
                        ui.label("Timeline empty");
                    }
                }
            });

            // Interactive visual timeline bar
            let total_dur = self.timeline.total_duration.max(0.001);
            ui.add_space(4.0);

            let (response, painter) = ui.allocate_painter(
                Vec2::new(ui.available_width(), 32.0),
                egui::Sense::click_and_drag(),
            );

            let bar_rect = response.rect;

            // Paint segments
            for seg in &self.timeline.segments {
                let x_start = bar_rect.min.x + (seg.start_time / total_dur) * bar_rect.width();
                let x_end = bar_rect.min.x + (seg.end_time / total_dur) * bar_rect.width();
                let seg_rect = Rect::from_min_max(
                    egui::pos2(x_start, bar_rect.min.y + 4.0),
                    egui::pos2(x_end, bar_rect.max.y - 4.0),
                );

                let color = if seg.is_hold {
                    Color32::from_rgb(60, 120, 80)
                } else {
                    Color32::from_rgb(160, 100, 40)
                };

                painter.rect_filled(seg_rect, 2.0, color);
            }

            // Draw playhead cursor
            let playhead_x = bar_rect.min.x + (self.current_time / total_dur).clamp(0.0, 1.0) * bar_rect.width();
            painter.line_segment(
                [egui::pos2(playhead_x, bar_rect.min.y), egui::pos2(playhead_x, bar_rect.max.y)],
                egui::Stroke::new(2.5_f32, Color32::WHITE),
            );

            // Handle user scrub on timeline
            if response.clicked() || response.dragged() {
                if let Some(mouse_pos) = response.interact_pointer_pos() {
                    let fraction = ((mouse_pos.x - bar_rect.min.x) / bar_rect.width()).clamp(0.0, 1.0);
                    self.current_time = fraction * total_dur;
                }
            }
        });

        // Center Panel — Canvas Viewport
        egui::CentralPanel::default().show(ctx, |ui| {
            self.update_active_texture(ctx);

            if let Some(tex) = &self.active_texture {
                let avail = ui.available_size();
                let tex_aspect = tex.size()[0] as f32 / tex.size()[1] as f32;
                let avail_aspect = avail.x / avail.y;

                let display_size = if avail_aspect > tex_aspect {
                    Vec2::new(avail.y * tex_aspect, avail.y)
                } else {
                    Vec2::new(avail.x, avail.x / tex_aspect)
                };

                ui.vertical_centered(|ui| {
                    ui.image(egui::load::SizedTexture::new(tex.id(), display_size));
                });
            }
        });
    }
}

impl LiquidBookApp {
    fn start_export(&mut self, format: ExportFormat, path: PathBuf) {
        if self.export_progress.is_some() {
            return;
        }

        let progress = Arc::new(ExportProgress::new(1));
        self.export_progress = Some(progress.clone());
        self.export_status_msg = Some(format!("Exporting to {:?}...", path));

        let project_clone = self.project.clone();

        let mp4_quality = self.mp4_quality;

        let handle = std::thread::spawn(move || {
            match format {
                ExportFormat::Mp4 => Exporter::export_mp4(&project_clone, &path, mp4_quality, progress),
                ExportFormat::Gif => Exporter::export_gif(&project_clone, &path, progress),
                ExportFormat::PngSequence => Exporter::export_png_sequence(&project_clone, &path, progress),
            }
        });

        self.export_thread = Some(handle);
    }
}
