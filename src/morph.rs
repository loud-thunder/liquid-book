use std::f32::consts::PI;
use rayon::prelude::*;
use crate::project::{MorphSettings, RenderMode};

#[derive(Debug, Clone, Copy)]
pub struct InkPixel {
    pub x: f32,
    pub y: f32,
    pub mass: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct TransportParticle {
    pub src_x: f32,
    pub src_y: f32,
    pub dst_x: f32,
    pub dst_y: f32,
    pub src_mass: f32,
    pub dst_mass: f32,
}

#[derive(Debug, Clone)]
pub struct TransitionCoupling {
    pub width: u32,
    pub height: u32,
    pub particles: Vec<TransportParticle>,
}

impl TransitionCoupling {
    /// Computes Global Optimal Transport coupling between Frame A and Frame B.
    /// Handles Split & Merge and exact grayscale opacity/mass preservation.
    pub fn compute(
        frame_a: &[u8],
        frame_b: &[u8],
        width: u32,
        height: u32,
        white_cutoff: u8,
    ) -> Self {
        let pixels_a = extract_ink_pixels(frame_a, width, height, white_cutoff);
        let pixels_b = extract_ink_pixels(frame_b, width, height, white_cutoff);

        let total_mass_a: f32 = pixels_a.iter().map(|p| p.mass).sum();
        let total_mass_b: f32 = pixels_b.iter().map(|p| p.mass).sum();

        // Handle edge case where one or both frames are completely blank
        if total_mass_a <= 1e-6 && total_mass_b <= 1e-6 {
            return Self {
                width,
                height,
                particles: Vec::new(),
            };
        }

        if total_mass_a <= 1e-6 {
            // Frame A is blank: particles condense in from frame center
            let cx = width as f32 / 2.0;
            let cy = height as f32 / 2.0;
            let particles = pixels_b
                .into_iter()
                .map(|b| TransportParticle {
                    src_x: cx,
                    src_y: cy,
                    dst_x: b.x,
                    dst_y: b.y,
                    src_mass: 0.0,
                    dst_mass: b.mass,
                })
                .collect();
            return Self {
                width,
                height,
                particles,
            };
        }

        if total_mass_b <= 1e-6 {
            // Frame B is blank: particles dissolve into frame center
            let cx = width as f32 / 2.0;
            let cy = height as f32 / 2.0;
            let particles = pixels_a
                .into_iter()
                .map(|a| TransportParticle {
                    src_x: a.x,
                    src_y: a.y,
                    dst_x: cx,
                    dst_y: cy,
                    src_mass: a.mass,
                    dst_mass: 0.0,
                })
                .collect();
            return Self {
                width,
                height,
                particles,
            };
        }

        // Global Optimal Transport matching via mass-balanced KD spatial recursive decomposition
        let mut particles = Vec::new();
        match_distributions_kd(
            &pixels_a,
            &pixels_b,
            total_mass_a,
            total_mass_b,
            0,
            &mut particles,
        );

        Self {
            width,
            height,
            particles,
        }
    }
}

fn extract_ink_pixels(frame: &[u8], width: u32, height: u32, white_cutoff: u8) -> Vec<InkPixel> {
    let cutoff = white_cutoff as f32;
    let mut pixels = Vec::new();
    for y in 0..height {
        let row_start = (y * width) as usize;
        for x in 0..width {
            let luma = frame[row_start + x as usize];
            if luma < white_cutoff {
                let mass = (cutoff - luma as f32) / cutoff;
                pixels.push(InkPixel {
                    x: x as f32,
                    y: y as f32,
                    mass,
                });
            }
        }
    }
    pixels
}

/// Recursively bisects ink masses along dominant spatial dimensions to solve 2D global optimal transport.
fn match_distributions_kd(
    src: &[InkPixel],
    dst: &[InkPixel],
    src_total: f32,
    dst_total: f32,
    depth: usize,
    out_particles: &mut Vec<TransportParticle>,
) {
    if src.is_empty() || dst.is_empty() {
        return;
    }

    // Stop recursion if either set is small enough or depth is reached, then do 1D mass transport
    const LEAF_THRESHOLD: usize = 32;
    const MAX_DEPTH: usize = 14;

    if src.len() <= LEAF_THRESHOLD || dst.len() <= LEAF_THRESHOLD || depth >= MAX_DEPTH {
        couple_leaf_buckets(src, dst, src_total, dst_total, out_particles);
        return;
    }

    // Determine spatial bounding box and choose the axis with larger variance/spread
    let (min_x, max_x, min_y, max_y) = bounding_box(src);
    let (d_min_x, d_max_x, d_min_y, d_max_y) = bounding_box(dst);

    let spread_x = (max_x - min_x).max(d_max_x - d_min_x);
    let spread_y = (max_y - min_y).max(d_max_y - d_min_y);

    let split_axis_x = if (spread_x - spread_y).abs() < 1.0 {
        depth % 2 == 0
    } else {
        spread_x >= spread_y
    };

    // Sort clones along the chosen axis and split at cumulative 50% mass
    let mut src_sorted = src.to_vec();
    let mut dst_sorted = dst.to_vec();

    if split_axis_x {
        src_sorted.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        dst_sorted.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    } else {
        src_sorted.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal));
        dst_sorted.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal));
    }

    let (src_lo, src_hi, src_lo_mass, src_hi_mass) = split_by_mass(&src_sorted, src_total * 0.5);
    let (dst_lo, dst_hi, dst_lo_mass, dst_hi_mass) = split_by_mass(&dst_sorted, dst_total * 0.5);

    match_distributions_kd(
        &src_lo,
        &dst_lo,
        src_lo_mass,
        dst_lo_mass,
        depth + 1,
        out_particles,
    );
    match_distributions_kd(
        &src_hi,
        &dst_hi,
        src_hi_mass,
        dst_hi_mass,
        depth + 1,
        out_particles,
    );
}

fn bounding_box(pixels: &[InkPixel]) -> (f32, f32, f32, f32) {
    if pixels.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for p in pixels {
        if p.x < min_x { min_x = p.x; }
        if p.x > max_x { max_x = p.x; }
        if p.y < min_y { min_y = p.y; }
        if p.y > max_y { max_y = p.y; }
    }
    (min_x, max_x, min_y, max_y)
}

fn split_by_mass(pixels: &[InkPixel], target_mass: f32) -> (Vec<InkPixel>, Vec<InkPixel>, f32, f32) {
    let mut lo = Vec::with_capacity(pixels.len() / 2 + 1);
    let mut hi = Vec::with_capacity(pixels.len() / 2 + 1);
    let mut acc = 0.0;
    let mut lo_mass = 0.0;
    let mut hi_mass = 0.0;

    for &p in pixels {
        if acc + p.mass <= target_mass || lo.is_empty() {
            lo.push(p);
            acc += p.mass;
            lo_mass += p.mass;
        } else if acc < target_mass && acc + p.mass > target_mass {
            // Split the straddling pixel so both halves get exact proportions
            let take = target_mass - acc;
            let leave = p.mass - take;
            if take > 1e-6 {
                lo.push(InkPixel { x: p.x, y: p.y, mass: take });
                lo_mass += take;
            }
            if leave > 1e-6 {
                hi.push(InkPixel { x: p.x, y: p.y, mass: leave });
                hi_mass += leave;
            }
            acc += p.mass;
        } else {
            hi.push(p);
            hi_mass += p.mass;
        }
    }

    if hi.is_empty() && lo.len() > 1 {
        let last = lo.pop().unwrap();
        lo_mass -= last.mass;
        hi_mass += last.mass;
        hi.push(last);
    }

    (lo, hi, lo_mass, hi_mass)
}

/// Matches leaf buckets using 1D optimal transport cumulative mass intervals (split & merge).
fn couple_leaf_buckets(
    src: &[InkPixel],
    dst: &[InkPixel],
    src_total: f32,
    dst_total: f32,
    out_particles: &mut Vec<TransportParticle>,
) {
    if src_total <= 1e-6 || dst_total <= 1e-6 {
        return;
    }

    let mut i = 0;
    let mut j = 0;
    let mut src_rem = src[0].mass / src_total;
    let mut dst_rem = dst[0].mass / dst_total;

    while i < src.len() && j < dst.len() {
        let delta = src_rem.min(dst_rem);

        if delta > 1e-7 {
            // Calculate corresponding physical mass portions
            let cur_src_mass = delta * src_total;
            let cur_dst_mass = delta * dst_total;

            out_particles.push(TransportParticle {
                src_x: src[i].x,
                src_y: src[i].y,
                dst_x: dst[j].x,
                dst_y: dst[j].y,
                src_mass: cur_src_mass,
                dst_mass: cur_dst_mass,
            });
        }

        src_rem -= delta;
        dst_rem -= delta;

        if src_rem <= 1e-7 {
            i += 1;
            if i < src.len() {
                src_rem = src[i].mass / src_total;
            }
        }

        if dst_rem <= 1e-7 {
            j += 1;
            if j < dst.len() {
                dst_rem = dst[j].mass / dst_total;
            }
        }
    }
}

/// Renders the transition frame at progress t in [0.0, 1.0].
pub fn render_transition_frame(
    coupling: &TransitionCoupling,
    frame_a: &[u8],
    frame_b: &[u8],
    progress: f32,
    settings: &MorphSettings,
) -> Vec<u8> {
    let width = coupling.width;
    let height = coupling.height;
    let total_pixels = (width * height) as usize;

    if progress <= 0.0 {
        return frame_a.to_vec();
    }
    if progress >= 1.0 {
        return frame_b.to_vec();
    }

    let alpha = settings.easing.apply(progress);
    let mut density_grid = vec![0.0f32; total_pixels];

    let arc = settings.arc_curvature * (alpha * (1.0 - alpha) * 4.0);

    for p in &coupling.particles {
        // Linear position interpolation with optional perpendicular trajectory arc
        let mut px = (1.0 - alpha) * p.src_x + alpha * p.dst_x;
        let mut py = (1.0 - alpha) * p.src_y + alpha * p.dst_y;

        if arc.abs() > 1e-4 {
            let dx = p.dst_x - p.src_x;
            let dy = p.dst_y - p.src_y;
            // Perpendicular unit vector (-dy, dx)
            let len = (dx * dx + dy * dy).sqrt();
            if len > 1.0 {
                px += (-dy / len) * arc * 20.0;
                py += (dx / len) * arc * 20.0;
            }
        }

        let mass = (1.0 - alpha) * p.src_mass + alpha * p.dst_mass;
        if mass <= 1e-6 {
            continue;
        }

        // Bilinear sub-pixel splatting
        let ix = px.floor() as i32;
        let iy = py.floor() as i32;
        let fx = px - ix as f32;
        let fy = py - iy as f32;

        let w00 = (1.0 - fx) * (1.0 - fy) * mass;
        let w10 = fx * (1.0 - fy) * mass;
        let w01 = (1.0 - fx) * fy * mass;
        let w11 = fx * fy * mass;

        splat_grid(&mut density_grid, width, height, ix, iy, w00);
        splat_grid(&mut density_grid, width, height, ix + 1, iy, w10);
        splat_grid(&mut density_grid, width, height, ix, iy + 1, w01);
        splat_grid(&mut density_grid, width, height, ix + 1, iy + 1, w11);
    }

    match settings.render_mode {
        RenderMode::CrispParticles => {
            let cutoff = settings.white_cutoff as f32;
            let mut out = vec![255u8; total_pixels];
            for i in 0..total_pixels {
                let d = density_grid[i].clamp(0.0, 1.0);
                let luma = (cutoff * (1.0 - d) + (255.0 - cutoff) * (1.0 - d)).clamp(0.0, 255.0);
                out[i] = luma as u8;
            }
            out
        }
        RenderMode::LiquidInk => {
            // Apply separable Gaussian blur weighted by sin(PI * alpha) so endpoints vanish cleanly to 0 blur
            let mid_factor = (alpha * PI).sin();
            let effective_sigma = settings.liquid_radius * mid_factor;

            let blurred = if effective_sigma > 0.1 {
                separable_blur(&density_grid, width, height, effective_sigma)
            } else {
                density_grid
            };

            let contrast = settings.liquid_contrast;
            let cutoff = settings.white_cutoff as f32;
            let mut out = vec![255u8; total_pixels];

            for i in 0..total_pixels {
                let val = blurred[i];
                // Smooth ink metaball thresholding
                let ink = if contrast > 1.0 {
                    let k = (val - 0.4) * contrast;
                    (1.0 / (1.0 + (-k).exp())).clamp(0.0, 1.0)
                } else {
                    val.clamp(0.0, 1.0)
                };

                let luma = (255.0 - ink * cutoff).clamp(0.0, 255.0);
                out[i] = luma as u8;
            }
            out
        }
    }
}

#[inline(always)]
fn splat_grid(grid: &mut [f32], w: u32, h: u32, x: i32, y: i32, weight: f32) {
    if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
        grid[(y as u32 * w + x as u32) as usize] += weight;
    }
}

fn separable_blur(grid: &[f32], width: u32, height: u32, sigma: f32) -> Vec<f32> {
    let radius = (sigma * 2.5).ceil() as i32;
    if radius <= 0 {
        return grid.to_vec();
    }

    let mut kernel = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.0f32;
    for r in -radius..=radius {
        let weight = (-((r * r) as f32) / (2.0 * sigma * sigma)).exp();
        kernel.push(weight);
        sum += weight;
    }
    for w in &mut kernel {
        *w /= sum;
    }

    let mut temp = vec![0.0f32; (width * height) as usize];
    let mut out = vec![0.0f32; (width * height) as usize];

    // Horizontal pass (parallelized across rows)
    temp.par_chunks_exact_mut(width as usize)
        .enumerate()
        .for_each(|(y, out_row)| {
            let in_offset = y * width as usize;
            for x in 0..width as i32 {
                let mut acc = 0.0;
                for (k_idx, r) in (-radius..=radius).enumerate() {
                    let sample_x = (x + r).clamp(0, width as i32 - 1) as usize;
                    acc += grid[in_offset + sample_x] * kernel[k_idx];
                }
                out_row[x as usize] = acc;
            }
        });

    // Vertical pass
    out.par_chunks_exact_mut(width as usize)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..width as usize {
                let mut acc = 0.0;
                for (k_idx, r) in (-radius..=radius).enumerate() {
                    let sample_y = (y as i32 + r).clamp(0, height as i32 - 1) as usize;
                    acc += temp[sample_y * width as usize + x] * kernel[k_idx];
                }
                out_row[x] = acc;
            }
        });

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exact_endpoints() {
        let w = 64;
        let h = 64;
        let mut f1 = vec![255u8; (w * h) as usize];
        let mut f2 = vec![255u8; (w * h) as usize];

        // Draw black square in f1
        for y in 10..30 {
            for x in 10..30 {
                f1[(y * w + x) as usize] = 0;
            }
        }

        // Draw black circle in f2
        for y in 30..50 {
            for x in 30..50 {
                f2[(y * w + x) as usize] = 50; // Grayscale
            }
        }

        let coupling = TransitionCoupling::compute(&f1, &f2, w, h, 252);
        assert!(!coupling.particles.is_empty(), "Should generate transport particles");

        let settings = MorphSettings::default();

        let at_0 = render_transition_frame(&coupling, &f1, &f2, 0.0, &settings);
        assert_eq!(at_0, f1, "At t=0.0, output should exactly equal frame A");

        let at_1 = render_transition_frame(&coupling, &f1, &f2, 1.0, &settings);
        assert_eq!(at_1, f2, "At t=1.0, output should exactly equal frame B");
    }

    #[test]
    fn test_mass_conservation_and_split_merge() {
        let w = 40;
        let h = 40;
        let mut f1 = vec![255u8; (w * h) as usize];
        let mut f2 = vec![255u8; (w * h) as usize];

        // f1 has 20 black pixels
        for i in 0..20 {
            f1[i] = 0;
        }

        // f2 has 200 gray pixels (split & merge test)
        for i in 0..200 {
            f2[(w * 10) as usize + i] = 128;
        }

        let coupling = TransitionCoupling::compute(&f1, &f2, w, h, 252);
        assert!(coupling.particles.len() >= 20, "Should generate particles for all mass");

        let sum_src: f32 = coupling.particles.iter().map(|p| p.src_mass).sum();
        let sum_dst: f32 = coupling.particles.iter().map(|p| p.dst_mass).sum();

        let expected_src = 20.0;
        let expected_dst = 200.0 * ((252.0 - 128.0) / 252.0);

        assert!((sum_src - expected_src).abs() < 0.1, "Source mass conserved: {} vs {}", sum_src, expected_src);
        assert!((sum_dst - expected_dst).abs() < 0.1, "Target mass conserved: {} vs {}", sum_dst, expected_dst);
    }
}
