use std::f32::consts::PI;
use crate::morph::{compute_particle_sigma, evaluate_local_progress, separable_blur, splat_grid, TransitionCoupling};
use crate::project::MorphSettings;

/// Pre-baked sequence of grayscale frames for a single transition rendered via PIC/FLIP liquid simulation.
#[derive(Debug, Clone)]
pub struct LiquidSimSequence {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Vec<u8>>,
}

struct SimParticle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    src_x: f32,
    src_y: f32,
    dst_x: f32,
    dst_y: f32,
    src_mass: f32,
    dst_mass: f32,
    sigma: f32,
}

struct FluidGrid {
    gw: usize,
    gh: usize,
    cell_size: f32,
    u: Vec<f32>,
    v: Vec<f32>,
    prev_u: Vec<f32>,
    prev_v: Vec<f32>,
    weight: Vec<f32>,
    div: Vec<f32>,
    pressure: Vec<f32>,
    vorticity: Vec<f32>,
}

impl FluidGrid {
    fn new(width: u32, height: u32) -> Self {
        let cell_size = (width.max(height) as f32 / 128.0).max(3.0);
        let gw = ((width as f32 / cell_size).ceil() as usize).max(4);
        let gh = ((height as f32 / cell_size).ceil() as usize).max(4);
        let len = gw * gh;

        Self {
            gw,
            gh,
            cell_size,
            u: vec![0.0; len],
            v: vec![0.0; len],
            prev_u: vec![0.0; len],
            prev_v: vec![0.0; len],
            weight: vec![0.0; len],
            div: vec![0.0; len],
            pressure: vec![0.0; len],
            vorticity: vec![0.0; len],
        }
    }

    #[inline(always)]
    fn idx(&self, x: usize, y: usize) -> usize {
        y * self.gw + x
    }

    fn splat_particle_velocity(&mut self, px: f32, py: f32, vx: f32, vy: f32, mass: f32) {
        let gx = (px / self.cell_size).clamp(0.0, (self.gw - 2) as f32);
        let gy = (py / self.cell_size).clamp(0.0, (self.gh - 2) as f32);
        let ix = gx.floor() as usize;
        let iy = gy.floor() as usize;
        let fx = gx - ix as f32;
        let fy = gy - iy as f32;

        let weights = [
            (ix, iy, (1.0 - fx) * (1.0 - fy) * mass),
            (ix + 1, iy, fx * (1.0 - fy) * mass),
            (ix, iy + 1, (1.0 - fx) * fy * mass),
            (ix + 1, iy + 1, fx * fy * mass),
        ];

        for (cx, cy, w) in weights {
            let idx = self.idx(cx, cy);
            self.u[idx] += vx * w;
            self.v[idx] += vy * w;
            self.weight[idx] += w;
        }
    }

    fn normalize_and_save_prev(&mut self) {
        for i in 0..self.u.len() {
            if self.weight[i] > 1e-5 {
                self.u[i] /= self.weight[i];
                self.v[i] /= self.weight[i];
            } else {
                self.u[i] = 0.0;
                self.v[i] = 0.0;
            }
        }
        self.prev_u.copy_from_slice(&self.u);
        self.prev_v.copy_from_slice(&self.v);
    }

    fn apply_vorticity_confinement(&mut self, strength: f32, dt: f32) {
        if strength <= 1e-4 || self.gw < 3 || self.gh < 3 {
            return;
        }

        self.vorticity.fill(0.0);
        for y in 1..self.gh - 1 {
            for x in 1..self.gw - 1 {
                let idx = self.idx(x, y);
                let dv_dx = 0.5 * (self.v[self.idx(x + 1, y)] - self.v[self.idx(x - 1, y)]);
                let du_dy = 0.5 * (self.u[self.idx(x, y + 1)] - self.u[self.idx(x, y - 1)]);
                self.vorticity[idx] = dv_dx - du_dy;
            }
        }

        let eps = strength * self.cell_size * 8.0 * dt;
        for y in 1..self.gh - 1 {
            for x in 1..self.gw - 1 {
                let dw_dx = 0.5 * (self.vorticity[self.idx(x + 1, y)].abs() - self.vorticity[self.idx(x - 1, y)].abs());
                let dw_dy = 0.5 * (self.vorticity[self.idx(x, y + 1)].abs() - self.vorticity[self.idx(x, y - 1)].abs());
                let len = (dw_dx * dw_dx + dw_dy * dw_dy).sqrt();
                if len > 1e-5 {
                    let nx = dw_dx / len;
                    let ny = dw_dy / len;
                    let w = self.vorticity[self.idx(x, y)];
                    let idx = self.idx(x, y);
                    self.u[idx] += eps * ny * w;
                    self.v[idx] -= eps * nx * w;
                }
            }
        }
    }

    fn apply_viscosity(&mut self, viscosity: f32) {
        if viscosity <= 1e-4 || self.gw < 3 || self.gh < 3 {
            return;
        }
        let alpha = (viscosity * 0.22).clamp(0.0, 0.24);
        let inv = 1.0 / (1.0 + 4.0 * alpha);
        for _ in 0..3 {
            for y in 1..self.gh - 1 {
                for x in 1..self.gw - 1 {
                    let idx = self.idx(x, y);
                    let u_sum = self.u[self.idx(x - 1, y)]
                        + self.u[self.idx(x + 1, y)]
                        + self.u[self.idx(x, y - 1)]
                        + self.u[self.idx(x, y + 1)];
                    let v_sum = self.v[self.idx(x - 1, y)]
                        + self.v[self.idx(x + 1, y)]
                        + self.v[self.idx(x, y - 1)]
                        + self.v[self.idx(x, y + 1)];
                    self.u[idx] = (self.u[idx] + alpha * u_sum) * inv;
                    self.v[idx] = (self.v[idx] + alpha * v_sum) * inv;
                }
            }
        }
    }

    fn project_incompressible(&mut self) {
        if self.gw < 3 || self.gh < 3 {
            return;
        }

        // Zero boundary velocities so ink remains contained
        for x in 0..self.gw {
            let top = self.idx(x, 0);
            let bot = self.idx(x, self.gh - 1);
            self.u[top] = 0.0;
            self.v[top] = 0.0;
            self.u[bot] = 0.0;
            self.v[bot] = 0.0;
        }
        for y in 0..self.gh {
            let left = self.idx(0, y);
            let right = self.idx(self.gw - 1, y);
            self.u[left] = 0.0;
            self.v[left] = 0.0;
            self.u[right] = 0.0;
            self.v[right] = 0.0;
        }

        self.div.fill(0.0);
        self.pressure.fill(0.0);

        for y in 1..self.gh - 1 {
            for x in 1..self.gw - 1 {
                let idx = self.idx(x, y);
                self.div[idx] = -0.5
                    * ((self.u[self.idx(x + 1, y)] - self.u[self.idx(x - 1, y)])
                        + (self.v[self.idx(x, y + 1)] - self.v[self.idx(x, y - 1)]));
            }
        }

        for _ in 0..16 {
            for y in 1..self.gh - 1 {
                for x in 1..self.gw - 1 {
                    let idx = self.idx(x, y);
                    let p_sum = self.pressure[self.idx(x - 1, y)]
                        + self.pressure[self.idx(x + 1, y)]
                        + self.pressure[self.idx(x, y - 1)]
                        + self.pressure[self.idx(x, y + 1)];
                    self.pressure[idx] = 0.25 * (self.div[idx] + p_sum);
                }
            }
        }

        for y in 1..self.gh - 1 {
            for x in 1..self.gw - 1 {
                let idx = self.idx(x, y);
                self.u[idx] -= 0.5 * (self.pressure[self.idx(x + 1, y)] - self.pressure[self.idx(x - 1, y)]);
                self.v[idx] -= 0.5 * (self.pressure[self.idx(x, y + 1)] - self.pressure[self.idx(x, y - 1)]);
            }
        }
    }

    fn sample_velocity(&self, px: f32, py: f32) -> (f32, f32, f32, f32) {
        let gx = (px / self.cell_size).clamp(0.0, (self.gw - 2) as f32);
        let gy = (py / self.cell_size).clamp(0.0, (self.gh - 2) as f32);
        let ix = gx.floor() as usize;
        let iy = gy.floor() as usize;
        let fx = gx - ix as f32;
        let fy = gy - iy as f32;

        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;

        let i00 = self.idx(ix, iy);
        let i10 = self.idx(ix + 1, iy);
        let i01 = self.idx(ix, iy + 1);
        let i11 = self.idx(ix + 1, iy + 1);

        let u_new = w00 * self.u[i00] + w10 * self.u[i10] + w01 * self.u[i01] + w11 * self.u[i11];
        let v_new = w00 * self.v[i00] + w10 * self.v[i10] + w01 * self.v[i01] + w11 * self.v[i11];
        let u_old = w00 * self.prev_u[i00] + w10 * self.prev_u[i10] + w01 * self.prev_u[i01] + w11 * self.prev_u[i11];
        let v_old = w00 * self.prev_v[i00] + w10 * self.prev_v[i10] + w01 * self.prev_v[i01] + w11 * self.prev_v[i11];

        (u_new, v_new, u_old, v_old)
    }
}

#[inline(always)]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl LiquidSimSequence {
    /// Pre-bakes a temporally coherent PIC/FLIP fluid simulation for a transition.
    pub fn bake(
        coupling: &TransitionCoupling,
        frame_a: &[u8],
        frame_b: &[u8],
        num_frames: usize,
        settings: &MorphSettings,
    ) -> Self {
        let width = coupling.width;
        let height = coupling.height;
        let num_frames = num_frames.max(2);

        if coupling.particles.is_empty() {
            let mut frames = Vec::with_capacity(num_frames);
            frames.push(frame_a.to_vec());
            for _ in 1..num_frames - 1 {
                frames.push(frame_a.to_vec());
            }
            frames.push(frame_b.to_vec());
            return Self { width, height, frames };
        }

        let direction = settings.wave_direction;
        let bands = settings.stroke_bands;
        let overlap = settings.band_overlap;
        let arc_param = settings.arc_curvature;
        let flip_ratio = settings.sim_flip_ratio.clamp(0.0, 1.0);

        let mut particles: Vec<SimParticle> = coupling
            .particles
            .iter()
            .map(|p| SimParticle {
                x: p.src_x,
                y: p.src_y,
                vx: 0.0,
                vy: 0.0,
                src_x: p.src_x,
                src_y: p.src_y,
                dst_x: p.dst_x,
                dst_y: p.dst_y,
                src_mass: p.src_mass,
                dst_mass: p.dst_mass,
                sigma: compute_particle_sigma(p.src_x, p.src_y, width, height, direction),
            })
            .collect();

        let mut grid = FluidGrid::new(width, height);
        let total_pixels = (width * height) as usize;
        let mut frames = Vec::with_capacity(num_frames);
        frames.push(frame_a.to_vec());

        let dt = 1.0 / (num_frames - 1) as f32;
        let max_speed = width.max(height) as f32 * 4.0;
        let max_x = (width.saturating_sub(1)) as f32;
        let max_y = (height.saturating_sub(1)) as f32;

        for step in 1..num_frames - 1 {
            let progress = step as f32 * dt;

            // 1. Particle-to-Grid (P2G)
            grid.u.fill(0.0);
            grid.v.fill(0.0);
            grid.weight.fill(0.0);

            for p in &particles {
                let tau = evaluate_local_progress(progress, p.sigma, bands, overlap, direction);
                if tau > 0.0 && tau < 1.0 {
                    let mass = ((1.0 - tau) * p.src_mass + tau * p.dst_mass).max(0.01);
                    grid.splat_particle_velocity(p.x, p.y, p.vx, p.vy, mass);
                }
            }
            grid.normalize_and_save_prev();

            // 2. Vorticity confinement, viscosity, and incompressible projection
            grid.apply_vorticity_confinement(settings.sim_vorticity, dt);
            grid.apply_viscosity(settings.sim_viscosity);
            grid.project_incompressible();

            // 3. Grid-to-Particle (G2P) + target-guided advection + density splatting
            let mut density_grid = vec![0.0f32; total_pixels];
            let mut active_motion_mass = 0.0f32;
            let mut total_ink_mass = 0.0f32;

            for p in &mut particles {
                let tau = evaluate_local_progress(progress, p.sigma, bands, overlap, direction);
                let alpha = settings.easing.apply(tau);

                if alpha <= 0.0 {
                    p.x = p.src_x;
                    p.y = p.src_y;
                    p.vx = 0.0;
                    p.vy = 0.0;
                } else if alpha >= 1.0 {
                    p.x = p.dst_x;
                    p.y = p.dst_y;
                    p.vx = 0.0;
                    p.vy = 0.0;
                } else {
                    let mut tx = (1.0 - alpha) * p.src_x + alpha * p.dst_x;
                    let mut ty = (1.0 - alpha) * p.src_y + alpha * p.dst_y;

                    if arc_param.abs() > 1e-4 {
                        let arc = arc_param * (alpha * (1.0 - alpha) * 4.0);
                        let dx = p.dst_x - p.src_x;
                        let dy = p.dst_y - p.src_y;
                        let len = (dx * dx + dy * dy).sqrt();
                        if len > 1.0 {
                            tx += (-dy / len) * arc * 20.0;
                            ty += (dx / len) * arc * 20.0;
                        }
                    }

                    let (u_new, v_new, u_old, v_old) = grid.sample_velocity(p.x, p.y);
                    let vx_pic = u_new;
                    let vy_pic = v_new;
                    let vx_flip = p.vx + (u_new - u_old);
                    let vy_flip = p.vy + (v_new - v_old);

                    let vx_fluid = (1.0 - flip_ratio) * vx_pic + flip_ratio * vx_flip;
                    let vy_fluid = (1.0 - flip_ratio) * vy_pic + flip_ratio * vy_flip;

                    let vx_guide = ((tx - p.x) / dt).clamp(-max_speed, max_speed);
                    let vy_guide = ((ty - p.y) / dt).clamp(-max_speed, max_speed);

                    // Soft guidance early/mid-flight for fluid curl, strong convergence near landing
                    let guidance = 0.22 + 0.78 * smoothstep(0.45, 0.96, alpha);
                    p.vx = ((1.0 - guidance) * vx_fluid + guidance * vx_guide).clamp(-max_speed, max_speed);
                    p.vy = ((1.0 - guidance) * vy_fluid + guidance * vy_guide).clamp(-max_speed, max_speed);

                    p.x = (p.x + p.vx * dt).clamp(0.0, max_x);
                    p.y = (p.y + p.vy * dt).clamp(0.0, max_y);
                }

                let mass = (1.0 - alpha) * p.src_mass + alpha * p.dst_mass;
                if mass <= 1e-6 {
                    continue;
                }

                total_ink_mass += mass;
                if alpha > 0.0 && alpha < 1.0 {
                    active_motion_mass += mass * (alpha * PI).sin();
                }

                let ix = p.x.floor() as i32;
                let iy = p.y.floor() as i32;
                let fx = p.x - ix as f32;
                let fy = p.y - iy as f32;

                splat_grid(&mut density_grid, width, height, ix, iy, (1.0 - fx) * (1.0 - fy) * mass);
                splat_grid(&mut density_grid, width, height, ix + 1, iy, fx * (1.0 - fy) * mass);
                splat_grid(&mut density_grid, width, height, ix, iy + 1, (1.0 - fx) * fy * mass);
                splat_grid(&mut density_grid, width, height, ix + 1, iy + 1, fx * fy * mass);
            }

            let flight_ratio = if total_ink_mass > 1e-4 {
                (active_motion_mass / total_ink_mass).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let effective_sigma = settings.sim_smoothing * flight_ratio.sqrt();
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
                let ink = if val <= 1e-4 {
                    0.0
                } else if contrast > 1.0 && flight_ratio > 0.05 {
                    let eff_contrast = contrast * 2.0;
                    let mid = 0.26;
                    let raw = 1.0 / (1.0 + (-(val - mid) * eff_contrast).exp());
                    let zero_floor = 1.0 / (1.0 + (mid * eff_contrast).exp());
                    let one_ceil = 1.0 / (1.0 + (-(1.0 - mid) * eff_contrast).exp());
                    let shaped = ((raw - zero_floor) / (one_ceil - zero_floor).max(1e-5)).clamp(0.0, 1.0);
                    let blend = smoothstep(0.05, 0.20, flight_ratio);
                    val.clamp(0.0, 1.0) * (1.0 - blend) + shaped * blend
                } else {
                    val.clamp(0.0, 1.0)
                };
                out[i] = (255.0 - ink * cutoff).clamp(0.0, 255.0) as u8;
            }
            frames.push(out);
        }

        frames.push(frame_b.to_vec());
        Self { width, height, frames }
    }

    /// Samples the pre-baked simulation at progress in [0.0, 1.0], blending adjacent frames smoothly.
    pub fn sample(&self, progress: f32) -> Vec<u8> {
        if self.frames.is_empty() {
            return vec![255u8; (self.width * self.height) as usize];
        }
        if self.frames.len() == 1 || progress <= 0.0 {
            return self.frames[0].clone();
        }
        if progress >= 1.0 {
            return self.frames[self.frames.len() - 1].clone();
        }

        let scaled = progress.clamp(0.0, 1.0) * (self.frames.len() - 1) as f32;
        let idx0 = scaled.floor() as usize;
        let idx1 = (idx0 + 1).min(self.frames.len() - 1);
        let frac = scaled - idx0 as f32;

        if frac <= 1e-4 || idx0 == idx1 {
            return self.frames[idx0].clone();
        }

        let f0 = &self.frames[idx0];
        let f1 = &self.frames[idx1];
        let inv = 1.0 - frac;
        f0.iter()
            .zip(f1.iter())
            .map(|(&a, &b)| (a as f32 * inv + b as f32 * frac).round().clamp(0.0, 255.0) as u8)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::RenderMode;

    #[test]
    fn test_liquid_sim_exact_endpoints() {
        let w = 64;
        let h = 64;
        let mut f1 = vec![255u8; (w * h) as usize];
        let mut f2 = vec![255u8; (w * h) as usize];

        for y in 10..26 {
            for x in 10..26 {
                f1[(y * w + x) as usize] = 0;
            }
        }
        for y in 36..52 {
            for x in 36..52 {
                f2[(y * w + x) as usize] = 30;
            }
        }

        let coupling = TransitionCoupling::compute(&f1, &f2, w, h, 252);
        let settings = MorphSettings {
            render_mode: RenderMode::LiquidSimulation,
            ..Default::default()
        };

        let seq = LiquidSimSequence::bake(&coupling, &f1, &f2, 24, &settings);
        assert_eq!(seq.frames.len(), 24);
        assert_eq!(seq.sample(0.0), f1);
        assert_eq!(seq.sample(1.0), f2);
    }

    #[test]
    fn test_liquid_sim_temporal_smoothness() {
        let w = 64;
        let h = 64;
        let mut f1 = vec![255u8; (w * h) as usize];
        let mut f2 = vec![255u8; (w * h) as usize];

        for y in 12..28 {
            for x in 12..28 {
                f1[(y * w + x) as usize] = 0;
            }
        }
        for y in 32..48 {
            for x in 32..48 {
                f2[(y * w + x) as usize] = 0;
            }
        }

        let coupling = TransitionCoupling::compute(&f1, &f2, w, h, 252);
        let settings = MorphSettings {
            render_mode: RenderMode::LiquidSimulation,
            ..Default::default()
        };

        let seq = LiquidSimSequence::bake(&coupling, &f1, &f2, 30, &settings);
        let total = (w * h) as f32;

        // Verify mid-flight frames contain ink and transition smoothly without abrupt jumps
        for (i, pair) in seq.frames.windows(2).enumerate() {
            let diff: f32 = pair[0]
                .iter()
                .zip(pair[1].iter())
                .map(|(&a, &b)| (a as f32 - b as f32).abs())
                .sum::<f32>()
                / total;
            assert!(diff < 25.0, "Frame {} -> {} jump too large: {}", i, i + 1, diff);
        }

        let mid = seq.sample(0.5);
        let has_ink = mid.iter().any(|&v| v < 200);
        assert!(has_ink, "Mid-transition frame should contain visible ink");
    }

    #[test]
    fn test_liquid_sim_blank_frame() {
        let w = 32;
        let h = 32;
        let f1 = vec![255u8; (w * h) as usize];
        let f2 = vec![255u8; (w * h) as usize];

        let coupling = TransitionCoupling::compute(&f1, &f2, w, h, 252);
        let settings = MorphSettings {
            render_mode: RenderMode::LiquidSimulation,
            ..Default::default()
        };

        let seq = LiquidSimSequence::bake(&coupling, &f1, &f2, 12, &settings);
        assert_eq!(seq.sample(0.5), f1);
    }
}
