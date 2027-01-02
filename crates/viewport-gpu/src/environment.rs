//! The studio the modeling viewport lights finished faces with: a soft grey room with a light
//! floor, a large softbox above on the left, a fill, a backdrop strip and a narrow side strip
//! ([`studio`]), drawn once on the CPU and
//! prefiltered for image-based lighting (split-sum): a specular map whose mip `k` is the studio
//! seen through a GGX lobe of perceptual roughness `k / (SPECULAR_LEVELS - 1)`, and a small diffuse
//! irradiance map (cosine-weighted), plus the GGX environment-BRDF table (`dfg`) the shader weights
//! them with. A face looking up gets about unit light, upright faces less, and a metal reflects
//! soft bright panels against a darker room, so a part reads by its shading (#19994).
//!
//! Both maps are equirectangular in the shader's frame, the view's (x right, y up, z toward the
//! eye): a direction `(x, y, z)` sits at `u = 0.5 + atan2(x, -z) / 2π`, `v = acos(y) / π`.

use std::f32::consts::PI;
use std::sync::{Arc, OnceLock};

/// The studio's map width, sampled 2 × 2 per texel: twice the specular map's, as `prefilter` reads.
const STUDIO_WIDTH: usize = 2 * SPECULAR_WIDTH;

/// The environment-BRDF table: `DFG_SIZE` × `DFG_SIZE` over (n·v, perceptual roughness), at
/// texel centres as the Khronos glTF-IBL-Sampler writes its `LUT`; the size is Filament's (`FILAMENT_DFG_LUT_SIZE`).
const DFG_SIZE: usize = 128;
/// Hammersley samples per table texel: the fewest (of 512, 1024, 2048) within 0.01 of Khronos's table.
const DFG_SAMPLES: u32 = 1024;

/// Mips of the specular map: 256 × 128 (a mirror) down to 8 × 4 (roughness 1).
pub const SPECULAR_LEVELS: u32 = 6;
const SPECULAR_WIDTH: usize = 256;
const IRRADIANCE_WIDTH: usize = 32;
/// GGX samples per texel of each rough level.
const SAMPLES: u32 = 128;

/// Run `fill_row(y, row)` for every `row` of length `row_len` in `out`, parallelized on native
/// targets when `rows` is large enough to amortize spawning worker threads. Worker threads are
/// started fallibly via `Builder::spawn_scoped`; if the OS refuses to start helpers, the calling
/// thread drains all remaining row blocks without panicking.
fn fill_rows<T: Send>(out: &mut [T], row_len: usize, parallel_min_rows: usize, fill_row: impl Fn(usize, &mut [T]) + Sync) {
    if row_len == 0 {
        return;
    }
    let rows = out.len() / row_len;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(rows);
        if workers > 1 && rows >= parallel_min_rows {
            let chunk_rows = rows.div_ceil(workers * 4).max(1);
            let blocks: Vec<(usize, &mut [T])> = out.chunks_mut(chunk_rows * row_len).enumerate().map(|(i, chunk)| (i * chunk_rows, chunk)).collect();
            let queue = std::sync::Mutex::new(blocks.into_iter());
            let drain = || {
                loop {
                    let next = match queue.lock() {
                        Ok(mut q) => q.next(),
                        Err(poisoned) => poisoned.into_inner().next(),
                    };
                    let Some((y0, chunk)) = next else { break };
                    for (dy, row) in chunk.chunks_mut(row_len).enumerate() {
                        fill_row(y0 + dy, row);
                    }
                }
            };
            std::thread::scope(|scope| {
                for _ in 1..workers {
                    let _ = std::thread::Builder::new().name("viewport studio".into()).spawn_scoped(scope, drain);
                }
                drain();
            });
            return;
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = parallel_min_rows;
    for (y, row) in out.chunks_mut(row_len).enumerate() {
        fill_row(y, row);
    }
}

/// An equirectangular image in linear RGB, `width` × `width / 2`.
#[derive(Clone)]
pub(crate) struct Equirect {
    pub width: usize,
    pub rgb: Vec<[f32; 3]>,
}

impl Equirect {
    fn height(&self) -> usize {
        self.width / 2
    }

    /// Half the size, each texel the mean of four.
    fn halved(&self) -> Equirect {
        let width = (self.width / 2).max(2);
        let height = width / 2;
        let sw = self.width;
        let sh = self.height();
        let mut rgb = Vec::with_capacity(width * height);
        for y in 0..height {
            let y0 = (2 * y).min(sh - 1) * sw;
            let y1 = (2 * y + 1).min(sh - 1) * sw;
            for x in 0..width {
                let x0 = (2 * x) % sw;
                let x1 = (2 * x + 1) % sw;
                let a = self.rgb.get(y0 + x0).copied().unwrap_or([0.0; 3]);
                let b = self.rgb.get(y0 + x1).copied().unwrap_or([0.0; 3]);
                let c = self.rgb.get(y1 + x0).copied().unwrap_or([0.0; 3]);
                let d = self.rgb.get(y1 + x1).copied().unwrap_or([0.0; 3]);
                rgb.push([0.25 * (a[0] + b[0] + c[0] + d[0]), 0.25 * (a[1] + b[1] + c[1] + d[1]), 0.25 * (a[2] + b[2] + c[2] + d[2])]);
            }
        }
        Equirect { width, rgb }
    }

    #[inline]
    fn at(&self, x: usize, y: usize) -> [f32; 3] {
        self.rgb.get(y.min(self.height() - 1) * self.width + x % self.width).copied().unwrap_or([0.0; 3])
    }

    /// The texel at column `x` (counted round the map) of row `y`, where the row past a pole (-1 or
    /// `height`) is the one beside it at the opposite longitude.
    fn across(&self, x: i64, y: i64) -> [f32; 3] {
        let (w, h) = (self.width as i64, self.height() as i64);
        let (x, y) = if y < 0 {
            (x + w / 2, -1 - y)
        } else if y >= h {
            (x + w / 2, 2 * h - 1 - y)
        } else {
            (x, y)
        };
        self.at(x.rem_euclid(w.max(1)) as usize, y.max(0) as usize)
    }

    /// Make the rows beside the poles agree on the light at the pole. A pole is one direction, and
    /// what is read there is the mean of two opposite texels ([`Equirect::sample`], the shader's
    /// `studio_light`): each pair is shifted to the mean of its row, which keeps the slope across the
    /// pole. Without it the pairs differ by up to 5 % of the light, a faint fan of its own (#40301).
    fn level_poles(&mut self) {
        let (w, h) = (self.width, self.height());
        for y in [0, h.saturating_sub(1)] {
            let Some(row) = self.rgb.get_mut(y * w..(y + 1) * w) else { continue };
            let mean: [f32; 3] = std::array::from_fn(|c| row.iter().map(|t| t[c]).sum::<f32>() / w as f32);
            let (near, far) = row.split_at_mut(w / 2);
            for (a, b) in near.iter_mut().zip(far) {
                for c in 0..3 {
                    let shift = mean[c] - (a[c] + b[c]) / 2.0;
                    a[c] += shift;
                    b[c] += shift;
                }
            }
        }
    }

    /// Bilinear radiance along the unit direction `d`, across the poles as the shader's `studio_light`.
    fn sample(&self, d: [f32; 3]) -> [f32; 3] {
        let (u, v) = uv(d);
        let (fx, fy) = (u * self.width as f32 - 0.5, v * self.height() as f32 - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let (a, b, c, e) = (self.across(x0, y0), self.across(x0 + 1, y0), self.across(x0, y0 + 1), self.across(x0 + 1, y0 + 1));
        std::array::from_fn(|i| (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + e[i] * tx) * ty)
    }
}

/// Where the unit direction `d` lands on an equirectangular map, in 0..1 (see the module).
#[inline]
fn uv(d: [f32; 3]) -> (f32, f32) {
    const INV_2PI: f32 = 0.5 / PI;
    const INV_PI: f32 = 1.0 / PI;
    (0.5 + d[0].atan2(-d[2]) * INV_2PI, d[1].clamp(-1.0, 1.0).acos() * INV_PI)
}

/// The direction at the centre of texel (`x`, `y`) of a `width` × `width / 2` map.
#[cfg(test)]
fn direction(x: usize, y: usize, width: usize) -> [f32; 3] {
    let phi = ((x as f32 + 0.5) / width as f32 - 0.5) * 2.0 * PI;
    let theta = (y as f32 + 0.5) / (width / 2) as f32 * PI;
    let (sin_t, cos_t) = theta.sin_cos();
    let (sin_p, cos_p) = phi.sin_cos();
    [sin_t * sin_p, cos_t, -sin_t * cos_p]
}

/// Precomputed `(sin_phi, cos_phi)` and `(sin_theta, cos_theta)` tables for an equirectangular grid.
fn grid_trig(width: usize) -> (Vec<(f32, f32)>, Vec<(f32, f32)>) {
    let height = width / 2;
    let inv_w = 1.0 / width as f32;
    let inv_h = 1.0 / height as f32;
    let phi: Vec<(f32, f32)> = (0..width).map(|x| (((x as f32 + 0.5) * inv_w - 0.5) * 2.0 * PI).sin_cos()).collect();
    let theta: Vec<(f32, f32)> = (0..height).map(|y| ((y as f32 + 0.5) * inv_h * PI).sin_cos()).collect();
    (phi, theta)
}

#[inline]
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn normalized(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-12);
    a.map(|c| c / l)
}

#[inline]
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The `i`-th of `n` points of the Hammersley set in the unit square.
#[inline]
fn hammersley(i: u32, n: u32) -> (f32, f32) {
    (i as f32 / n as f32, i.reverse_bits() as f32 * (1.0 / 4_294_967_296.0))
}

/// The environment `source` seen through a GGX lobe of roughness `rough` about each texel's
/// direction (the split-sum's prefiltered radiance, with n = v = r), at `width`.
fn prefiltered(source: &Equirect, rough: f32, width: usize) -> Equirect {
    let a = (rough * rough).max(1e-4);
    let a2_m1 = a * a - 1.0;
    let height = width / 2;
    // Since `(t, b, n)` is orthonormal, `n·h = hz` and `l = 2*hz*h - n` has tangent-space
    // coordinates `(2*hz*hx, 2*hz*hy, 2*hz*hz - 1)` with `n·l = 2*hz*hz - 1`. Precompute those
    // once per mip level and drop samples with `n·l <= 0` up front.
    let lobe: Vec<[f32; 3]> = (0..SAMPLES)
        .filter_map(|i| {
            let (e1, e2) = hammersley(i, SAMPLES);
            let cos = ((1.0 - e2) / (1.0 + a2_m1 * e2)).sqrt();
            let nl = 2.0 * cos * cos - 1.0;
            if nl <= 0.0 {
                return None;
            }
            let (sin_p, cos_p) = (2.0 * PI * e1).sin_cos();
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            let two_cos_sin = 2.0 * cos * sin;
            Some([two_cos_sin * cos_p, two_cos_sin * sin_p, nl])
        })
        .collect();
    let inv_weight = 1.0 / lobe.iter().map(|s| s[2]).sum::<f32>().max(1e-6);
    let (phi, theta) = grid_trig(width);
    let mut rgb = vec![[0.0f32; 3]; width * height];
    fill_rows(&mut rgb, width, 8, |y, row| {
        let (sin_t, cos_t) = theta[y];
        for (x, out) in row.iter_mut().enumerate() {
            let (sin_p, cos_p) = phi[x];
            let n = [sin_t * sin_p, cos_t, -sin_t * cos_p];
            let helper = if n[1].abs() < 0.999 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
            let t = normalized(cross(helper, n));
            let b = cross(n, t);
            let (mut sum0, mut sum1, mut sum2) = (0.0f32, 0.0f32, 0.0f32);
            for &[lx, ly, nl] in &lobe {
                let l = [t[0] * lx + b[0] * ly + n[0] * nl, t[1] * lx + b[1] * ly + n[1] * nl, t[2] * lx + b[2] * ly + n[2] * nl];
                let s = source.sample(l);
                sum0 += s[0] * nl;
                sum1 += s[1] * nl;
                sum2 += s[2] * nl;
            }
            *out = [sum0 * inv_weight, sum1 * inv_weight, sum2 * inv_weight];
        }
    });
    Equirect { width, rgb }
}

/// `source` read (bilinear) at each texel's direction of a `width` map: a mirror's view.
fn resampled(source: &Equirect, width: usize) -> Equirect {
    let height = width / 2;
    let (phi, theta) = grid_trig(width);
    let mut rgb = vec![[0.0f32; 3]; width * height];
    fill_rows(&mut rgb, width, 32, |y, row| {
        let (sin_t, cos_t) = theta[y];
        for (x, out) in row.iter_mut().enumerate() {
            let (sin_p, cos_p) = phi[x];
            *out = source.sample([sin_t * sin_p, cos_t, -sin_t * cos_p]);
        }
    });
    Equirect { width, rgb }
}

/// Cosine-weighted irradiance over π (so a Lambertian face's radiance is albedo × this) at
/// each texel's direction, from `source` (summed over its texels with their solid angles).
fn irradiance(source: &Equirect, width: usize) -> Equirect {
    let sw = source.width;
    let sh = sw / 2;
    let (s_phi, s_theta) = grid_trig(sw);
    let d_omega_base = (2.0 * PI / sw as f32) * (PI / sh as f32);
    let mut texels = Vec::with_capacity(sw * sh);
    for (y, &(sin_t, cos_t)) in s_theta.iter().enumerate() {
        let omega = d_omega_base * sin_t;
        let row = y * sw;
        for (x, &(sin_p, cos_p)) in s_phi.iter().enumerate() {
            let l = source.rgb.get(row + x).copied().unwrap_or([0.0; 3]);
            texels.push(([sin_t * sin_p, cos_t, -sin_t * cos_p], [l[0] * omega, l[1] * omega, l[2] * omega]));
        }
    }
    let height = width / 2;
    let (phi, theta) = grid_trig(width);
    let inv_pi = 1.0 / PI;
    let mut rgb = vec![[0.0f32; 3]; width * height];
    fill_rows(&mut rgb, width, 8, |y, row| {
        let (sin_t, cos_t) = theta[y];
        for (x, out) in row.iter_mut().enumerate() {
            let (sin_p, cos_p) = phi[x];
            let n = [sin_t * sin_p, cos_t, -sin_t * cos_p];
            let (mut s0, mut s1, mut s2) = (0.0f32, 0.0f32, 0.0f32);
            for &(d, lw) in &texels {
                let c = dot(n, d);
                if c > 0.0 {
                    s0 += lw[0] * c;
                    s1 += lw[1] * c;
                    s2 += lw[2] * c;
                }
            }
            *out = [s0 * inv_pi, s1 * inv_pi, s2 * inv_pi];
        }
    });
    Equirect { width, rgb }
}

/// Which studio lights the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Light {
    /// The soft grey room with its softboxes.
    Studio = 1,
    /// The dark room of the classic look ([`classic_radiance`]).
    Classic = 2,
}

impl Light {
    /// The light the switches of the shader's sky (`FrameCallback::sky`'s last number) ask for;
    /// `None` where no face is lit by a studio.
    pub fn of(switches: f32) -> Option<Light> {
        let bits = switches as u32;
        (bits & 2 != 0).then_some(if bits & 8 != 0 { Light::Classic } else { Light::Studio })
    }
}

/// The classic studio: dark walls (above the horizon) and a grey floor, lit by hard-edged panels.
const CLASSIC_WALL: f32 = 0.05;
const CLASSIC_FLOOR: f32 = 0.3;
/// Its softbox over the part, on the ceiling plane y = 1 (x right, z toward the eye): the ranges of
/// x and z, and its radiance.
const CLASSIC_SOFTBOX: ([f32; 2], [f32; 2], f32) = ([-0.8, 0.8], [-0.6, 0.9], 1.58);
/// Its upright panels: azimuth centre and half width (degrees from the eye's direction, + to the
/// right), elevation range (degrees) and radiance.
const CLASSIC_PANELS: [(f32, f32, [f32; 2], f32); 3] =
    [(-71.0, 9.0, [-5.0, 55.0], 2.1), (180.0, 70.0, [8.0, 60.0], 0.5), (-55.0, 30.0, [-60.0, -12.0], 0.3)];
/// Their edges fade over this much (in the panel's own measure) so the mirror map has no stair steps.
const CLASSIC_SOFT: f32 = 0.03;

#[inline]
fn classic_inside(t: f32, [lo, hi]: [f32; 2], inv_soft: f32) -> f32 {
    let a = ((t - lo) * inv_soft + 0.5).clamp(0.0, 1.0);
    let b = ((hi - t) * inv_soft + 0.5).clamp(0.0, 1.0);
    a * b
}

/// The room around the part: grey at the ceiling, brighter toward the horizon, a light floor that
/// darkens straight below. Walls and ceiling are a little cool, the floor a little warm.
const CEILING: f32 = 0.16;
const HORIZON: f32 = 0.75;
const FLOOR_EDGE: f32 = 0.52;
const FLOOR_BELOW: f32 = 0.12;
const ROOM_TINT: [f32; 3] = [0.96, 0.99, 1.04];
const FLOOR_TINT: [f32; 3] = [1.02, 1.0, 0.97];
/// Scales the whole studio so a face looking up at the eye's side gets about unit light
/// ([`irradiance`] of 0.97 at (0, 1, 0.15)), and shows its assigned colour.
const STUDIO_GAIN: f32 = 0.73;

/// A rectangular light facing the part.
struct SoftBox {
    /// The direction its centre is in.
    toward: [f32; 3],
    /// Half its width and height, as tangents of the angle from its centre.
    half: [f32; 2],
    /// Its edges fade over this much to either side, in the same measure, so a highlight is soft.
    soft: f32,
    radiance: f32,
    tint: [f32; 3],
}

const WARM: [f32; 3] = [1.03, 1.0, 0.95];
const COOL: [f32; 3] = [0.95, 0.99, 1.05];

/// The large key light above on the left, a cool fill on the right, a low strip behind the part,
/// which flat faces seen from above reflect, and a narrow strip on the left that gives upright
/// curves a light band.
const SOFTBOXES: [SoftBox; 4] = [
    SoftBox { toward: [-0.55, 0.9, 0.35], half: [0.62, 0.5], soft: 0.16, radiance: 3.6, tint: WARM },
    SoftBox { toward: [0.95, 0.35, 0.1], half: [0.22, 0.75], soft: 0.1, radiance: 1.5, tint: COOL },
    SoftBox { toward: [0.1, 0.5, -1.0], half: [1.1, 0.28], soft: 0.15, radiance: 1.1, tint: COOL },
    SoftBox { toward: [-1.0, 0.1, 0.5], half: [0.12, 0.7], soft: 0.06, radiance: 1.6, tint: WARM },
];

/// 0 below `lo`, 1 above `hi`, smooth between (WGSL's `smoothstep`).
#[inline]
fn smoothstep(lo: f32, hi: f32, t: f32) -> f32 {
    let t = ((t - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

struct PreparedSoftBox {
    centre: [f32; 3],
    across: [f32; 3],
    up: [f32; 3],
    half: [f32; 2],
    soft: f32,
    radiance_tint: [f32; 3],
}

impl PreparedSoftBox {
    fn from(b: &SoftBox) -> Self {
        let centre = normalized(b.toward);
        let across = normalized(cross([0.0, 1.0, 0.0], centre));
        let up = cross(centre, across);
        Self {
            centre,
            across,
            up,
            half: b.half,
            soft: b.soft,
            radiance_tint: [b.radiance * b.tint[0], b.radiance * b.tint[1], b.radiance * b.tint[2]],
        }
    }

    #[inline]
    fn seen(&self, d: [f32; 3]) -> f32 {
        let facing = dot(d, self.centre);
        if facing <= 1e-3 {
            return 0.0;
        }
        let inv_f = 1.0 / facing;
        let sx = 1.0 - smoothstep(self.half[0] - self.soft, self.half[0] + self.soft, (dot(d, self.across) * inv_f).abs());
        if sx == 0.0 {
            return 0.0;
        }
        let sy = 1.0 - smoothstep(self.half[1] - self.soft, self.half[1] + self.soft, (dot(d, self.up) * inv_f).abs());
        sx * sy
    }
}

/// The studio as an equirectangular map in the view's frame, each texel the mean of 2 × 2 samples.
fn studio(light: Light) -> Equirect {
    let fine = 2 * STUDIO_WIDTH;
    let (phi, theta) = grid_trig(fine);
    let height = STUDIO_WIDTH / 2;
    let mut rgb = vec![[0.0f32; 3]; STUDIO_WIDTH * height];
    match light {
        Light::Studio => {
            let boxes = SOFTBOXES.each_ref().map(PreparedSoftBox::from);
            // Room radiance depends only on elevation (`d[1] = cos_theta[fy]`), so compute it once per fine row.
            let room_row: Vec<[f32; 3]> = theta
                .iter()
                .map(|&(_, d1)| {
                    let wall = HORIZON + (CEILING - HORIZON) * d1.max(0.0).powf(0.6);
                    let floor = FLOOR_EDGE + (FLOOR_BELOW - FLOOR_EDGE) * (-d1).max(0.0).sqrt();
                    let above = smoothstep(-0.06, 0.06, d1);
                    let below = 1.0 - above;
                    [
                        above * wall * ROOM_TINT[0] + below * floor * FLOOR_TINT[0],
                        above * wall * ROOM_TINT[1] + below * floor * FLOOR_TINT[1],
                        above * wall * ROOM_TINT[2] + below * floor * FLOOR_TINT[2],
                    ]
                })
                .collect();
            fill_rows(&mut rgb, STUDIO_WIDTH, 16, |y, row| {
                let fy0 = 2 * y;
                let fy1 = fy0 + 1;
                let (st0, ct0) = theta[fy0];
                let (st1, ct1) = theta[fy1];
                let r0 = room_row[fy0];
                let r1 = room_row[fy1];
                let scale = 0.25 * STUDIO_GAIN;
                for (x, out) in row.iter_mut().enumerate() {
                    let fx0 = 2 * x;
                    let fx1 = fx0 + 1;
                    let (sp0, cp0) = phi[fx0];
                    let (sp1, cp1) = phi[fx1];
                    let dirs = [
                        ([st0 * sp0, ct0, -st0 * cp0], r0),
                        ([st0 * sp1, ct0, -st0 * cp1], r0),
                        ([st1 * sp0, ct1, -st1 * cp0], r1),
                        ([st1 * sp1, ct1, -st1 * cp1], r1),
                    ];
                    let (mut c0, mut c1, mut c2) = (0.0f32, 0.0f32, 0.0f32);
                    for (d, room) in dirs {
                        let (mut l0, mut l1, mut l2) = (room[0], room[1], room[2]);
                        for b in &boxes {
                            let s = b.seen(d);
                            if s > 0.0 {
                                l0 += s * b.radiance_tint[0];
                                l1 += s * b.radiance_tint[1];
                                l2 += s * b.radiance_tint[2];
                            }
                        }
                        c0 += l0;
                        c1 += l1;
                        c2 += l2;
                    }
                    *out = [c0 * scale, c1 * scale, c2 * scale];
                }
            });
        }
        Light::Classic => {
            const INV_SOFT_BOX: f32 = 1.0 / (CLASSIC_SOFT * 4.0);
            const INV_SOFT_PANEL: f32 = 1.0 / (CLASSIC_SOFT * 60.0);
            // Precompute panel azimuth factor per fine column and elevation factor per fine row.
            let inv_fine = 1.0 / fine as f32;
            let az_terms: Vec<[f32; 3]> = (0..fine)
                .map(|fx| {
                    let u = (fx as f32 + 0.5) * inv_fine;
                    let azimuth = 360.0 - 360.0 * u;
                    std::array::from_fn(|p| {
                        let (centre, half, _, glow) = CLASSIC_PANELS[p];
                        let off = (azimuth - centre + 540.0).rem_euclid(360.0) - 180.0;
                        glow * classic_inside(off, [-half, half], INV_SOFT_PANEL)
                    })
                })
                .collect();
            let el_terms: Vec<[f32; 3]> = (0..fine / 2)
                .map(|fy| {
                    let v = (fy as f32 + 0.5) / (fine / 2) as f32;
                    let elevation = 90.0 - 180.0 * v;
                    std::array::from_fn(|p| classic_inside(elevation, CLASSIC_PANELS[p].2, INV_SOFT_PANEL))
                })
                .collect();
            fill_rows(&mut rgb, STUDIO_WIDTH, 16, |y, row| {
                let fy0 = 2 * y;
                let fy1 = fy0 + 1;
                let (st0, ct0) = theta[fy0];
                let (st1, ct1) = theta[fy1];
                let el0 = el_terms[fy0];
                let el1 = el_terms[fy1];
                let sample_one = |st: f32, ct: f32, sp: f32, cp: f32, az: [f32; 3], el: [f32; 3]| -> f32 {
                    let mut l = if ct < 0.0 { CLASSIC_FLOOR } else { CLASSIC_WALL };
                    if ct > 1e-3 {
                        let inv_y = st / ct;
                        let (px, pz) = (sp * inv_y, -cp * inv_y);
                        l += CLASSIC_SOFTBOX.2
                            * classic_inside(px, CLASSIC_SOFTBOX.0, INV_SOFT_BOX)
                            * classic_inside(pz, CLASSIC_SOFTBOX.1, INV_SOFT_BOX);
                    }
                    l + az[0] * el[0] + az[1] * el[1] + az[2] * el[2]
                };
                for (x, out) in row.iter_mut().enumerate() {
                    let fx0 = 2 * x;
                    let fx1 = fx0 + 1;
                    let (sp0, cp0) = phi[fx0];
                    let (sp1, cp1) = phi[fx1];
                    let az0 = az_terms[fx0];
                    let az1 = az_terms[fx1];
                    let l = 0.25
                        * (sample_one(st0, ct0, sp0, cp0, az0, el0)
                            + sample_one(st0, ct0, sp1, cp1, az1, el0)
                            + sample_one(st1, ct1, sp0, cp0, az0, el1)
                            + sample_one(st1, ct1, sp1, cp1, az1, el1));
                    *out = [l; 3];
                }
            });
        }
    }
    Equirect { width: STUDIO_WIDTH, rgb }
}

/// The specular mips (`SPECULAR_LEVELS`, mip 0 at `SPECULAR_WIDTH`) and the irradiance map of
/// `studio`.
pub(crate) fn prefilter(studio: Equirect) -> (Vec<Equirect>, Equirect) {
    let mut pyramid = vec![studio];
    while pyramid.last().is_some_and(|e| e.width > IRRADIANCE_WIDTH) {
        if let Some(next) = pyramid.last().map(Equirect::halved) {
            pyramid.push(next);
        }
    }
    // The source a level reads: twice its width where there is one, so a lobe narrower than
    // a texel of the level still averages several.
    let source = |width: usize| -> &Equirect { pyramid.iter().rev().find(|e| e.width >= 2 * width).or(pyramid.first()).unwrap_or(&pyramid[0]) };
    let mut levels = Vec::with_capacity(SPECULAR_LEVELS as usize);
    for k in 0..SPECULAR_LEVELS {
        let width = (SPECULAR_WIDTH >> k).max(4);
        let level = if k == 0 { resampled(source(width), width) } else { prefiltered(source(width), k as f32 / (SPECULAR_LEVELS - 1) as f32, width) };
        levels.push(level);
    }
    let diffuse = irradiance(source(IRRADIANCE_WIDTH / 2), IRRADIANCE_WIDTH);
    (levels, diffuse)
}

/// The maps the shader reads in `light`: [`prefilter`]'s, their poles levelled
/// ([`Equirect::level_poles`]) except in the classic look, which keeps its light as it was.
fn maps(light: Light) -> (Vec<Equirect>, Equirect) {
    let (mut levels, mut diffuse) = prefilter(studio(light));
    if light != Light::Classic {
        levels.iter_mut().chain([&mut diffuse]).for_each(Equirect::level_poles);
    }
    (levels, diffuse)
}

/// The split-sum environment BRDF at (`nv`, perceptual `roughness`): the scale A and bias B on
/// F0 (Khronos glTF-IBL-Sampler `LUT`, GGX with height-correlated Smith visibility), `samples`
/// Hammersley GGX half vectors.
#[cfg(test)]
fn dfg_at(nv: f32, roughness: f32, samples: u32) -> [f32; 2] {
    let vx = (1.0 - nv * nv).max(0.0).sqrt();
    let alpha = roughness * roughness;
    let a2 = alpha * alpha;
    let one_minus_a2 = 1.0 - a2;
    let a2_m1 = a2 - 1.0;
    let nv_sqrt = (nv * nv * one_minus_a2 + a2).sqrt();
    let (mut a, mut b) = (0.0f32, 0.0f32);
    for i in 0..samples {
        let (e1, e2) = hammersley(i, samples);
        let cos = ((1.0 - e2) / (1.0 + a2_m1 * e2)).sqrt();
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        let hx = sin * (2.0 * PI * e1).cos();
        let vh = vx * hx + nv * cos;
        let nl = (2.0 * vh * cos - nv).clamp(0.0, 1.0);
        if nl > 0.0 {
            let vh_c = vh.clamp(0.0, 1.0);
            let visibility = 0.5 / (nl * nv_sqrt + nv * (nl * nl * one_minus_a2 + a2).sqrt());
            let v_pdf = visibility * vh_c * nl / cos.max(1e-6);
            let u = 1.0 - vh_c;
            let u2 = u * u;
            let fc = u2 * u2 * u;
            a += (1.0 - fc) * v_pdf;
            b += fc * v_pdf;
        }
    }
    let scale = 4.0 / samples as f32;
    [scale * a, scale * b]
}

/// The environment-BRDF table: row `y` at roughness `(y + ½) / DFG_SIZE`, column `x` at n·v
/// `(x + ½) / DFG_SIZE`, (A, B, 0) per texel.
fn dfg() -> Vec<[f32; 3]> {
    let at = |i: usize| (i as f32 + 0.5) / DFG_SIZE as f32;
    let nvs: Vec<(f32, f32)> = (0..DFG_SIZE)
        .map(|x| {
            let nv = at(x);
            (nv, (1.0 - nv * nv).max(0.0).sqrt())
        })
        .collect();
    // Precompute sample azimuth cosines and van der Corput `e2` once across all 16,384 texels.
    let samples_pre: Vec<(f32, f32)> = (0..DFG_SAMPLES)
        .map(|i| {
            let (e1, e2) = hammersley(i, DFG_SAMPLES);
            ((2.0 * PI * e1).cos(), e2)
        })
        .collect();
    let scale = 4.0 / DFG_SAMPLES as f32;
    let mut out = vec![[0.0f32; 3]; DFG_SIZE * DFG_SIZE];
    fill_rows(&mut out, DFG_SIZE, 8, |y, row| {
        let roughness = at(y);
        let alpha = roughness * roughness;
        let a2 = alpha * alpha;
        let one_minus_a2 = 1.0 - a2;
        let a2_m1 = a2 - 1.0;
        // Precompute the GGX half-vector `(hx, hz, 0.5 / hz.max(1e-6))` once per roughness row
        // in structure-of-arrays form so the branchless inner loop auto-vectorizes cleanly.
        let mut hxs = [0.0f32; DFG_SAMPLES as usize];
        let mut hzs = [0.0f32; DFG_SAMPLES as usize];
        let mut half_inv_cos = [0.0f32; DFG_SAMPLES as usize];
        for (i, &(cos_phi, e2)) in samples_pre.iter().enumerate() {
            let cos = ((1.0 - e2) / (1.0 + a2_m1 * e2)).sqrt();
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            hxs[i] = sin * cos_phi;
            hzs[i] = cos;
            half_inv_cos[i] = 0.5 / cos.max(1e-6);
        }
        for (x, texel) in row.iter_mut().enumerate() {
            let (nv, vx) = nvs[x];
            let nv_sqrt = (nv * nv * one_minus_a2 + a2).sqrt();
            let (mut a, mut b) = (0.0f32, 0.0f32);
            for i in 0..DFG_SAMPLES as usize {
                let vh = vx * hxs[i] + nv * hzs[i];
                let nl = (2.0 * vh * hzs[i] - nv).clamp(0.0, 1.0);
                let vh_c = vh.clamp(0.0, 1.0);
                let denom = nl * nv_sqrt + nv * (nl * nl * one_minus_a2 + a2).sqrt();
                let v_pdf = half_inv_cos[i] * vh_c * nl / denom;
                let u = 1.0 - vh_c;
                let u2 = u * u;
                let fc = u2 * u2 * u;
                a += (1.0 - fc) * v_pdf;
                b += fc * v_pdf;
            }
            *texel = [scale * a, scale * b, 0.0];
        }
    });
    out
}

/// The IEEE half-float bits nearest `f` (non-negative radiance; past the largest half, the
/// largest; below the normal range, zero).
fn half(f: f32) -> u16 {
    let f = f.clamp(0.0, 65504.0);
    let bits = f.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    let mantissa = (bits >> 13) & 0x3ff;
    let round = (bits >> 12) & 1;
    ((exp as u32) << 10 | mantissa).saturating_add(round).min(0x7bff) as u16
}

/// The texels as RGBA half floats (alpha 1).
fn half_bytes(rgb: &[[f32; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() * 8);
    let one = half(1.0).to_le_bytes();
    for p in rgb {
        out.extend_from_slice(&half(p[0]).to_le_bytes());
        out.extend_from_slice(&half(p[1]).to_le_bytes());
        out.extend_from_slice(&half(p[2]).to_le_bytes());
        out.extend_from_slice(&one);
    }
    out
}

/// Cached studio maps per light (constant for the lifetime of the process).
fn cached_light(light: Light) -> Arc<(Vec<Equirect>, Equirect)> {
    static STUDIO: OnceLock<Arc<(Vec<Equirect>, Equirect)>> = OnceLock::new();
    static CLASSIC: OnceLock<Arc<(Vec<Equirect>, Equirect)>> = OnceLock::new();
    let slot = match light {
        Light::Studio => &STUDIO,
        Light::Classic => &CLASSIC,
    };
    Arc::clone(slot.get_or_init(|| Arc::new(maps(light))))
}

/// Cached environment-BRDF table (constant for the lifetime of the process).
fn cached_dfg() -> Arc<Vec<[f32; 3]>> {
    static DFG: OnceLock<Arc<Vec<[f32; 3]>>> = OnceLock::new();
    Arc::clone(DFG.get_or_init(|| Arc::new(dfg())))
}

/// What the studio's textures hold: the specular mips, the irradiance map and the BRDF table.
pub(crate) struct Tables {
    light: Light,
    maps: Arc<(Vec<Equirect>, Equirect)>,
    dfg: Arc<Vec<[f32; 3]>>,
}

/// Draw and prefilter the studio and build the environment-BRDF table, cached per process after
/// the first build so subsequent renderers reuse them without recomputing.
pub(crate) fn tables() -> Tables {
    let light = if CLASSIC_FIRST.load(std::sync::atomic::Ordering::Relaxed) { Light::Classic } else { Light::Studio };
    let maps = cached_light(light);
    let dfg = cached_dfg();
    Tables { light, maps, dfg }
}

/// Whether [`tables`] builds the classic light ([`expect_classic`]).
static CLASSIC_FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The look the next renderer is expected to draw first, so its light is built beside its pipelines
/// and not in its first frame. Only a hint: a frame in the other look builds that light itself.
pub fn expect_classic(classic: bool) {
    CLASSIC_FIRST.store(classic, std::sync::atomic::Ordering::Relaxed);
}

/// The prefiltered studio and the environment-BRDF table on the GPU, with the sampler that
/// reads them. The textures are made with the viewport (zero until written) and filled the first
/// time a queue is at hand and when the light changes ([`Environment::upload`]).
#[derive(Clone)]
pub(crate) struct Environment {
    specular_t: wgpu::Texture,
    diffuse_t: wgpu::Texture,
    dfg_t: wgpu::Texture,
    pub specular: wgpu::TextureView,
    pub diffuse: wgpu::TextureView,
    pub dfg: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    /// The [`Light`] in the maps, 0 before the first upload.
    lit: std::sync::Arc<std::sync::atomic::AtomicU8>,
    ready: std::sync::Arc<std::sync::Mutex<Option<Tables>>>,
}

impl Environment {
    pub fn new(device: &wgpu::Device) -> Environment {
        let texture = |label, width: usize, height: usize, mips: u32| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let specular_t = texture("sc_studio_specular", SPECULAR_WIDTH, SPECULAR_WIDTH / 2, SPECULAR_LEVELS);
        let diffuse_t = texture("sc_studio_diffuse", IRRADIANCE_WIDTH, IRRADIANCE_WIDTH / 2, 1);
        let dfg_t = texture("sc_studio_dfg", DFG_SIZE, DFG_SIZE, 1);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sc_studio"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Environment {
            specular: specular_t.create_view(&Default::default()),
            diffuse: diffuse_t.create_view(&Default::default()),
            dfg: dfg_t.create_view(&Default::default()),
            specular_t,
            diffuse_t,
            dfg_t,
            sampler,
            lit: Default::default(),
            ready: Default::default(),
        }
    }

    /// Hand over the tables built ahead ([`tables`]), for [`Environment::upload`] to write.
    pub fn set(&self, tables: Tables) {
        if let Ok(mut ready) = self.ready.lock() {
            *ready = Some(tables);
        }
    }

    /// Write the maps of `light`, once (calls with the light they hold return at once): the tables
    /// [`Environment::set`] handed over, else built now, as when the look is changed.
    pub fn upload(&self, queue: &wgpu::Queue, light: Light) {
        let before = self.lit.swap(light as u8, std::sync::atomic::Ordering::Relaxed);
        if before == light as u8 {
            return;
        }
        let (maps, table) = match self.ready.lock().ok().and_then(|mut r| r.take()) {
            Some(t) => ((light == t.light).then_some(t.maps), Some(t.dfg)),
            None => (None, None),
        };
        let maps = maps.unwrap_or_else(|| cached_light(light));
        let (levels, diffuse) = &*maps;
        let write = |t: &wgpu::Texture, mip: u32, width: usize, height: usize, rgb: &[[f32; 3]]| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: t, mip_level: mip, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &half_bytes(rgb),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8 * width as u32), rows_per_image: Some(height as u32) },
                wgpu::Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
            );
        };
        for (k, level) in levels.iter().enumerate() {
            write(&self.specular_t, k as u32, level.width, level.height(), &level.rgb);
        }
        write(&self.diffuse_t, 0, diffuse.width, diffuse.height(), &diffuse.rgb);
        // The table is the same in every light.
        if before == 0 {
            let dfg_table = table.unwrap_or_else(cached_dfg);
            write(&self.dfg_t, 0, DFG_SIZE, DFG_SIZE, &dfg_table);
        }
    }

    /// The group-0 layout entries for the studio (bindings 3 to 6).
    pub fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 4] {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        [
            texture(3),
            texture(4),
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            texture(6),
        ]
    }

    /// The group-0 entries for the studio, matching [`Environment::layout_entries`].
    pub fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 4] {
        [
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.specular) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.diffuse) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&self.dfg) },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uv_and_direction_agree() {
        for (x, y) in [(0, 0), (17, 9), (63, 31), (32, 16)] {
            let (u, v) = uv(direction(x, y, 64));
            assert!((u * 64.0 - (x as f32 + 0.5)).abs() < 1e-3 && (v * 32.0 - (y as f32 + 0.5)).abs() < 1e-3, "{x},{y}: {u},{v}");
        }
    }

    #[test]
    fn the_view_frame_sits_where_the_module_says() {
        // Toward the eye on the seam, straight ahead in the middle, right of ahead past it, up on top.
        let close = |(u, v): (f32, f32), want: (f32, f32)| (u.rem_euclid(1.0) - want.0).abs() < 1e-4 && (v - want.1).abs() < 1e-4;
        assert!(close(uv([0.0, 0.0, 1.0]), (0.0, 0.5)));
        assert!(close(uv([0.0, 0.0, -1.0]), (0.5, 0.5)));
        assert!(close(uv([1.0, 0.0, 0.0]), (0.75, 0.5)));
        assert!(uv([0.0, 1.0, 0.0]).1.abs() < 1e-4);
    }

    #[test]
    fn the_shader_knows_the_specular_mip_count() {
        assert!(crate::view::SHADER.contains(&format!("const STUDIO_MIPS: f32 = {SPECULAR_LEVELS}.0;")));
    }

    #[test]
    fn the_shader_knows_a_model_edge_by_its_width() {
        let width = format!("{:?}", crate::view::EDGE_WIDTH);
        assert!(crate::view::SHADER.contains(&format!("const MODEL_EDGE: f32 = {width};")));
        assert!(include_str!("view/edges.rs").contains(&format!("bitcast<u32>({width})")), "the instanced edges'");
    }

    #[test]
    fn the_switches_name_the_light() {
        assert_eq!([0.0, 1.0, 8.0, 9.0].map(Light::of), [None; 4], "no face is lit by a studio");
        assert_eq!([2.0, 3.0, 6.0].map(Light::of), [Some(Light::Studio); 3]);
        assert_eq!([10.0, 11.0].map(Light::of), [Some(Light::Classic); 2]);
    }

    /// The light this studio had when it was the only one: the values its test pinned.
    #[test]
    fn the_classic_studio_keeps_its_light() {
        let (_, diffuse) = prefilter(studio(Light::Classic));
        let at = |d: [f32; 3]| diffuse.sample(normalized(d))[0];
        let up = at([0.0, 1.0, 0.0]);
        let sides = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]].map(at);
        assert!((0.9..1.1).contains(&up), "{up}");
        assert!(sides.iter().all(|s| (0.25..0.6).contains(s)), "{sides:?}");
        assert!(at([0.0, -1.0, 0.0]) < 0.4);
    }

    #[test]
    fn half_floats_round_trip_typical_radiance() {
        for (f, bits) in [(0.0f32, 0u16), (1.0, 0x3c00), (0.5, 0x3800), (2.0, 0x4000), (1e9, 0x7bff)] {
            assert_eq!(half(f), bits, "{f}");
        }
    }

    /// Every map of the studio as the shader reads it: the specular mips, then the irradiance.
    fn every_map(light: Light) -> Vec<Equirect> {
        let (mut levels, diffuse) = maps(light);
        levels.push(diffuse);
        levels
    }

    /// The direction `theta` from the pole `up` (1 or -1) at the longitude `phi`.
    fn beside_pole(up: f32, theta: f32, phi: f32) -> [f32; 3] {
        [theta.sin() * phi.sin(), up * theta.cos(), -theta.sin() * phi.cos()]
    }

    /// The largest difference among `texels`, over their channels.
    fn spread(texels: impl IntoIterator<Item = [f32; 3]>) -> f32 {
        let ends = texels
            .into_iter()
            .fold([[f32::MAX; 3], [f32::MIN; 3]], |[lo, hi], t| [std::array::from_fn(|c| lo[c].min(t[c])), std::array::from_fn(|c| hi[c].max(t[c]))]);
        (0..3).map(|c| ends[1][c] - ends[0][c]).fold(0.0, f32::max)
    }

    /// The light meets at the poles from every longitude (#40301: held at the first row, it fanned
    /// out from the middle of the view on a flat face seen from the top). A tenth of the way from
    /// the pole to the first row's centres it differs by a tenth of what that row does, on every map.
    #[test]
    fn the_light_meets_at_the_poles_from_every_longitude() {
        for (k, map) in every_map(Light::Studio).iter().enumerate() {
            let (w, h) = (map.width, map.height());
            let half_texel = PI / (2 * h) as f32;
            for (up, y) in [(1.0, 0), (-1.0, h - 1)] {
                let row = spread((0..w).map(|x| map.at(x, y)));
                let ring = |theta: f32| spread((0..2 * w).map(|i| map.sample(beside_pole(up, theta, i as f32 * PI / w as f32))));
                for part in [0.1, 0.5] {
                    let got = ring(part * half_texel);
                    assert!(got <= 1.05 * part * row + 1e-4, "map {k}, pole {up}, {part} of the way: {got}, the row {row}");
                }
            }
        }
    }

    /// Where the blend across the pole ends, half a texel from it, the light is the row's own and
    /// goes on without a step, on every map.
    #[test]
    fn the_light_has_no_step_where_the_blend_across_a_pole_ends() {
        for (k, map) in every_map(Light::Studio).iter().enumerate() {
            let (w, h) = (map.width, map.height());
            let half_texel = PI / (2 * h) as f32;
            for (up, rows) in [(1.0, [0, 1]), (-1.0, [h - 1, h - 2])] {
                let near = spread(rows.into_iter().flat_map(|y| (0..w).map(move |x| map.at(x, y))));
                for x in 0..w {
                    let phi = ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0 * PI;
                    let at = |part: f32| map.sample(beside_pole(up, part * half_texel, phi));
                    let (inside, edge, outside) = (at(0.99), at(1.0), at(1.01));
                    assert!(spread([inside, edge, outside]) <= 0.02 * near + 1e-4, "map {k}, pole {up}, column {x}: {inside:?} {edge:?} {outside:?}");
                    assert!(spread([edge, map.at(x, rows[0])]) <= 2e-3 * near + 1e-4, "map {k}, pole {up}, column {x}: {edge:?}");
                }
            }
        }
    }

    /// Levelling the poles moves the rows beside them by a few hundredths of the light and no other
    /// texel, and the classic look keeps its maps as they were.
    #[test]
    fn levelling_the_poles_leaves_the_rest_of_the_light_alone() {
        let plain = |light| {
            let (mut levels, diffuse) = prefilter(studio(light));
            levels.push(diffuse);
            levels
        };
        for (k, (map, was)) in every_map(Light::Studio).iter().zip(plain(Light::Studio)).enumerate() {
            for (i, (a, b)) in map.rgb.iter().zip(&was.rgb).enumerate() {
                let moved = spread([*a, *b]);
                let y = i / map.width;
                assert!(if y == 0 || y == map.height() - 1 { moved < 0.03 } else { moved == 0.0 }, "map {k}, texel {i}: {b:?} to {a:?}");
            }
        }
        for (map, was) in every_map(Light::Classic).iter().zip(plain(Light::Classic)) {
            assert_eq!(map.rgb, was.rgb);
        }
    }

    #[test]
    fn a_furnace_comes_back_white_at_every_mip_and_in_the_irradiance() {
        let (levels, diffuse) = prefilter(Equirect { width: 64, rgb: vec![[1.0; 3]; 64 * 32] });
        assert_eq!(levels.len(), SPECULAR_LEVELS as usize);
        for (k, e) in levels.iter().chain([&diffuse]).enumerate() {
            for p in &e.rgb {
                assert!(p.iter().all(|c| (c - 1.0).abs() < 0.01), "map {k}: {p:?}");
            }
        }
    }

    #[test]
    fn the_studio_lights_a_part_from_above_and_leaves_its_sides_darker() {
        // A face looking up gets about unit light, so PBR Neutral shows it in its assigned colour;
        // upright faces get at least a fifth less, the bottom least (#19994: the first room lit
        // every side alike, 0.92 to 0.98, and parts looked flat and self-lit). The key light is on
        // the left, so a box's two visible sides differ too: the left gets half as much again.
        let (_, diffuse) = prefilter(studio(Light::Studio));
        let at = |d: [f32; 3]| diffuse.sample(normalized(d))[0];
        let up = at([0.0, 1.0, 0.0]);
        let sides = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]].map(at);
        let down = at([0.0, -1.0, 0.0]);
        eprintln!("STUDIO up {up} sides {sides:?} down {down}");
        assert!((0.9..1.1).contains(&up), "{up}");
        assert!(sides.iter().all(|s| (0.25..0.8 * up).contains(s)), "{sides:?}");
        let [_, right, left] = sides;
        assert!(left > 1.5 * right, "{sides:?}");
        assert!(down < 0.4, "{down}");
    }

    #[test]
    fn a_mirror_sees_bright_panels_on_dark_walls() {
        // Metals look like metal when what they reflect has contrast: panels many times the walls.
        // An upright mirror in the iso view looks about 35° below the horizon, at the floor, which
        // stays above black so its edges still read.
        let (levels, _) = prefilter(studio(Light::Studio));
        let mirror = &levels[0].rgb;
        let (lo, hi) = mirror.iter().fold((f32::MAX, 0.0f32), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        let e = (-35f32).to_radians();
        let seen: f32 =
            (0..16).map(|k| k as f32 * PI / 8.0).map(|a| levels[0].sample([e.cos() * a.sin(), e.sin(), e.cos() * a.cos()])[0]).sum::<f32>() / 16.0;
        let top = levels[0].sample([0.0, (35f32).to_radians().sin(), -(35f32).to_radians().cos()])[0];
        eprintln!("mirror from {lo} to {hi}; at -35° {seen}; a flat top reflects {top}");
        assert!(hi > 20.0 * lo, "{lo} {hi}");
        assert!(seen > 0.05, "{seen}");
    }

    #[test]
    fn the_brdf_table_matches_known_values() {
        // Mirror: Schlick's Fresnel exactly, A + B = 1.
        for nv in [0.1f32, 0.25, 0.5, 1.0] {
            let [a, b] = dfg_at(nv, 0.0, 64);
            assert!((a + b - 1.0).abs() < 1e-3 && (b - (1.0 - nv).powi(5)).abs() < 1e-3, "{nv}: {a} {b}");
        }
        // Roughness 1: A + B = 1 - n·v ln((1 + n·v) / n·v), height-correlated Smith's closed form.
        for nv in [0.25f32, 0.5, 1.0] {
            let [a, b] = dfg_at(nv, 1.0, DFG_SAMPLES);
            let want = 1.0 - nv * ((1.0 + nv) / nv).ln();
            assert!((a + b - want).abs() < 0.01, "{nv}: {} want {want}", a + b);
        }
        // Khronos glTF Sample Renderer v1.0.8 assets/images/lut_ggx.png (8-bit, its texel centres).
        for (nv, r, want) in [
            (0.5f32, 0.5f32, [0.835f32, 0.024]),
            (1.0, 0.5, [0.914, 0.0]),
            (0.5, 1.0, [0.447, 0.004]),
            (1.0, 1.0, [0.306, 0.0]),
            (0.0625, 0.75, [0.827, 0.063]),
        ] {
            let got = dfg_at(nv, r, DFG_SAMPLES);
            assert!((got[0] - want[0]).abs() < 0.01 && (got[1] - want[1]).abs() < 0.01, "({nv}, {r}): {got:?} want {want:?}");
        }
        let table = dfg();
        assert_eq!(table.len(), DFG_SIZE * DFG_SIZE);
        for y in 0..DFG_SIZE {
            let r = (y as f32 + 0.5) / DFG_SIZE as f32;
            for x in 0..DFG_SIZE {
                let nv = (x as f32 + 0.5) / DFG_SIZE as f32;
                let got = table[y * DFG_SIZE + x];
                assert!(got.iter().all(|c| c.is_finite() && *c >= 0.0) && got[0] + got[1] <= 1.001 && got[2] == 0.0, "({x}, {y}): {got:?}");
                let want = dfg_at(nv, r, DFG_SAMPLES);
                assert!(
                    (got[0] - want[0]).abs() < 1e-4 && (got[1] - want[1]).abs() < 1e-4,
                    "dfg vs dfg_at at ({x}, {y}) nv={nv} r={r}: got {got:?}, want {want:?}"
                );
            }
        }
    }

    #[test]
    fn the_studio_prefilters_to_finite_levels() {
        let (levels, diffuse) = prefilter(studio(Light::Studio));
        assert_eq!(levels.first().map(|l| l.width), Some(SPECULAR_WIDTH));
        assert!(levels.iter().chain([&diffuse]).all(|l| l.rgb.iter().flatten().all(|c| c.is_finite() && *c >= 0.0)));
    }
}
