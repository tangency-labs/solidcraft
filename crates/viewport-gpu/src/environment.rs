//! The studio the modeling viewport lights finished faces with: a soft grey room with a light
//! floor, a large softbox above on the left, a fill, a backdrop strip and a narrow side strip
//! ([`studio`]), drawn once on the CPU and
//! prefiltered for image-based lighting (split-sum): a specular map whose mip `k` is the studio
//! seen through a GGX lobe of perceptual roughness `k / (SPECULAR_LEVELS - 1)`, and a small diffuse
//! irradiance map (cosine-weighted), plus the GGX environment-BRDF table (`dfg`) the shader weights
//! them with. A face looking up gets about unit light, upright faces less, and a metal reflects
//! soft bright panels against a darker room, so a part reads by its shading (#19994). The specular
//! map's alpha holds how much brighter the room is that an assigned metal reflects ([`metal_room`]).
//!
//! Both maps are equirectangular in the shader's frame, the view's (x right, y up, z toward the
//! eye): a direction `(x, y, z)` sits at `u = 0.5 + atan2(x, -z) / 2π`, `v = acos(y) / π`.

use std::f32::consts::PI;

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

/// An equirectangular image in linear RGB, `width` × `width / 2`. The fourth number is the extra
/// light of [`metal_room`], filtered as the colours are.
#[derive(Clone)]
pub(crate) struct Equirect {
    pub width: usize,
    pub rgba: Vec<[f32; 4]>,
}

impl Equirect {
    fn height(&self) -> usize {
        self.width / 2
    }

    fn at(&self, x: usize, y: usize) -> [f32; 4] {
        self.rgba.get(y.min(self.height() - 1) * self.width + x % self.width).copied().unwrap_or([0.0; 4])
    }

    /// Half the size, each texel the mean of four.
    fn halved(&self) -> Equirect {
        let width = (self.width / 2).max(2);
        let mut rgba = Vec::with_capacity(width * width / 2);
        for y in 0..width / 2 {
            for x in 0..width {
                let q = [self.at(2 * x, 2 * y), self.at(2 * x + 1, 2 * y), self.at(2 * x, 2 * y + 1), self.at(2 * x + 1, 2 * y + 1)];
                rgba.push(std::array::from_fn(|c| q.iter().map(|t| t[c]).sum::<f32>() / 4.0));
            }
        }
        Equirect { width, rgba }
    }

    /// The texel at column `x` (counted round the map) of row `y`, where the row past a pole (-1 or
    /// `height`) is the one beside it at the opposite longitude.
    fn across(&self, x: i64, y: i64) -> [f32; 4] {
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
            let Some(row) = self.rgba.get_mut(y * w..(y + 1) * w) else { continue };
            let mean: [f32; 4] = std::array::from_fn(|c| row.iter().map(|t| t[c]).sum::<f32>() / w as f32);
            let (near, far) = row.split_at_mut(w / 2);
            for (a, b) in near.iter_mut().zip(far) {
                for c in 0..4 {
                    let shift = mean[c] - (a[c] + b[c]) / 2.0;
                    a[c] += shift;
                    b[c] += shift;
                }
            }
        }
    }

    /// Bilinear radiance along the unit direction `d`, across the poles as the shader's `studio_light`.
    fn sample(&self, d: [f32; 3]) -> [f32; 4] {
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
fn uv(d: [f32; 3]) -> (f32, f32) {
    (0.5 + d[0].atan2(-d[2]) / (2.0 * PI), d[1].clamp(-1.0, 1.0).acos() / PI)
}

/// The direction at the centre of texel (`x`, `y`) of a `width` × `width / 2` map.
fn direction(x: usize, y: usize, width: usize) -> [f32; 3] {
    let phi = ((x as f32 + 0.5) / width as f32 - 0.5) * 2.0 * PI;
    let theta = (y as f32 + 0.5) / (width / 2) as f32 * PI;
    [theta.sin() * phi.sin(), theta.cos(), -theta.sin() * phi.cos()]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalized(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-12);
    a.map(|c| c / l)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The `i`-th of `n` points of the Hammersley set in the unit square.
fn hammersley(i: u32, n: u32) -> (f32, f32) {
    (i as f32 / n as f32, i.reverse_bits() as f32 * (1.0 / 4_294_967_296.0))
}

/// The environment `source` seen through a GGX lobe of roughness `rough` about each texel's
/// direction (the split-sum's prefiltered radiance, with n = v = r), at `width`.
fn prefiltered(source: &Equirect, rough: f32, width: usize) -> Equirect {
    let a = (rough * rough).max(1e-4);
    let mut rgba = Vec::with_capacity(width * width / 2);
    for y in 0..width / 2 {
        for x in 0..width {
            let n = direction(x, y, width);
            let helper = if n[1].abs() < 0.999 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
            let t = normalized(cross(helper, n));
            let b = cross(n, t);
            let (mut sum, mut weight) = ([0.0f32; 4], 0.0f32);
            for i in 0..SAMPLES {
                let (e1, e2) = hammersley(i, SAMPLES);
                let phi = 2.0 * PI * e1;
                let cos = ((1.0 - e2) / (1.0 + (a * a - 1.0) * e2)).sqrt();
                let sin = (1.0 - cos * cos).max(0.0).sqrt();
                let h: [f32; 3] = std::array::from_fn(|c| t[c] * sin * phi.cos() + b[c] * sin * phi.sin() + n[c] * cos);
                let nh = dot(n, h);
                let l: [f32; 3] = std::array::from_fn(|c| 2.0 * nh * h[c] - n[c]);
                let nl = dot(n, l);
                if nl > 0.0 {
                    let s = source.sample(l);
                    for c in 0..4 {
                        sum[c] += s[c] * nl;
                    }
                    weight += nl;
                }
            }
            rgba.push(sum.map(|s| s / weight.max(1e-6)));
        }
    }
    Equirect { width, rgba }
}

/// `source` read (bilinear) at each texel's direction of a `width` map: a mirror's view.
fn resampled(source: &Equirect, width: usize) -> Equirect {
    let rgba = (0..width / 2).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| source.sample(direction(x, y, width))).collect();
    Equirect { width, rgba }
}

/// Cosine-weighted irradiance over π (so a Lambertian face's radiance is albedo × this) at
/// each texel's direction, from `source` (summed over its texels with their solid angles).
fn irradiance(source: &Equirect, width: usize) -> Equirect {
    let sw = source.width;
    let texels: Vec<([f32; 3], f32)> = (0..sw / 2)
        .flat_map(|y| (0..sw).map(move |x| (x, y)))
        .map(|(x, y)| {
            let theta = (y as f32 + 0.5) / (sw / 2) as f32 * PI;
            (direction(x, y, sw), (2.0 * PI / sw as f32) * (PI / (sw / 2) as f32) * theta.sin())
        })
        .collect();
    let mut rgba = Vec::with_capacity(width * width / 2);
    for y in 0..width / 2 {
        for x in 0..width {
            let n = direction(x, y, width);
            let mut sum = [0.0f32; 4];
            for (k, (d, omega)) in texels.iter().enumerate() {
                let c = dot(n, *d);
                if c > 0.0 {
                    let l = source.at(k % sw, k / sw);
                    for i in 0..4 {
                        sum[i] += l[i] * c * omega;
                    }
                }
            }
            rgba.push(sum.map(|s| s / PI));
        }
    }
    Equirect { width, rgba }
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

/// The radiance the classic studio shows along the unit direction `d`.
fn classic_radiance(d: [f32; 3]) -> [f32; 3] {
    let inside = |t: f32, [lo, hi]: [f32; 2], soft: f32| {
        let ramp = |e: f32| (e / soft + 0.5).clamp(0.0, 1.0);
        ramp(t - lo) * ramp(hi - t)
    };
    let mut l = if d[1] < 0.0 { CLASSIC_FLOOR } else { CLASSIC_WALL };
    if d[1] > 1e-3 {
        let (x, z) = (d[0] / d[1], d[2] / d[1]);
        l += CLASSIC_SOFTBOX.2 * inside(x, CLASSIC_SOFTBOX.0, CLASSIC_SOFT * 4.0) * inside(z, CLASSIC_SOFTBOX.1, CLASSIC_SOFT * 4.0);
    }
    // The map runs once round from behind the part, so the angles follow from the place in it.
    let (u, v) = uv(d);
    let (azimuth, elevation) = (360.0 - 360.0 * u, 90.0 - 180.0 * v);
    for (centre, half, el, glow) in CLASSIC_PANELS {
        let off = (azimuth - centre + 540.0).rem_euclid(360.0) - 180.0;
        l += glow * inside(off, [-half, half], CLASSIC_SOFT * 60.0) * inside(elevation, el, CLASSIC_SOFT * 60.0);
    }
    [l; 3]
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
fn smoothstep(lo: f32, hi: f32, t: f32) -> f32 {
    let t = ((t - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl SoftBox {
    /// How much of its light is seen along the unit direction `d` (0 to 1).
    fn seen(&self, d: [f32; 3]) -> f32 {
        let centre = normalized(self.toward);
        let facing = dot(d, centre);
        if facing <= 1e-3 {
            return 0.0;
        }
        let across = normalized(cross([0.0, 1.0, 0.0], centre));
        let side = |axis: [f32; 3], half: f32| 1.0 - smoothstep(half - self.soft, half + self.soft, (dot(d, axis) / facing).abs());
        side(across, self.half[0]) * side(cross(centre, across), self.half[1])
    }
}

/// The studio's room along the unit direction `d`: the light of its wall and of its floor.
fn room(d: [f32; 3]) -> (f32, f32) {
    let wall = HORIZON + (CEILING - HORIZON) * d[1].max(0.0).powf(0.6);
    let floor = FLOOR_EDGE + (FLOOR_BELOW - FLOOR_EDGE) * (-d[1]).max(0.0).sqrt();
    (wall, floor)
}

/// The radiance the studio shows along the unit direction `d` (the view's frame, see the module).
fn studio_radiance(d: [f32; 3]) -> [f32; 3] {
    let (wall, floor) = room(d);
    let above = smoothstep(-0.06, 0.06, d[1]);
    let lights = SOFTBOXES.each_ref().map(|b| (b.radiance * b.seen(d), b.tint));
    std::array::from_fn(|c| {
        let room = above * wall * ROOM_TINT[c] + (1.0 - above) * floor * FLOOR_TINT[c];
        STUDIO_GAIN * (room + lights.iter().map(|(l, tint)| l * tint[c]).sum::<f32>())
    })
}

/// The room an assigned metal reflects: this bright at the horizon and this much straight down, with
/// the studio's own [`CEILING`] straight up. A metal has no diffuse light, so an upright face in the
/// iso view shows only the patch of floor about 35° down that it mirrors (#21976). The room stays
/// bright until high up: a brushed metal's flat top reflects about 55° up there, and is to stay
/// lighter than its sides.
const METAL_HORIZON: f32 = 1.0;
const METAL_BELOW: f32 = 0.3;

/// How much more light than [`studio_radiance`] an assigned metal's room shows along the unit
/// direction `d`: never less, and grey (the room's tints are within 4% of it). The shader adds it to
/// the metal of a face with a material of its own, so every other face keeps the studio's look.
fn metal_room(d: [f32; 3]) -> f32 {
    let (wall, floor) = room(d);
    let (up, down) = (d[1].max(0.0), (-d[1]).max(0.0));
    let metal_wall = METAL_HORIZON + (CEILING - METAL_HORIZON) * up.powi(2);
    let metal_floor = METAL_BELOW + (METAL_HORIZON - METAL_BELOW) * (1.0 - down).powi(2);
    let above = smoothstep(-0.06, 0.06, d[1]);
    STUDIO_GAIN * (above * (metal_wall - wall) + (1.0 - above) * (metal_floor - floor)).max(0.0)
}

/// The studio as an equirectangular map in the view's frame, each texel the mean of 2 × 2 samples,
/// with [`metal_room`] beside it (none in the classic look).
fn studio(light: Light) -> Equirect {
    let shown = |d: [f32; 3]| {
        let ([r, g, b], more) = match light {
            Light::Studio => (studio_radiance(d), metal_room(d)),
            Light::Classic => (classic_radiance(d), 0.0),
        };
        [r, g, b, more]
    };
    let fine = 2 * STUDIO_WIDTH;
    let mut rgba = Vec::with_capacity(STUDIO_WIDTH * STUDIO_WIDTH / 2);
    for y in 0..STUDIO_WIDTH / 2 {
        for x in 0..STUDIO_WIDTH {
            let seen = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| shown(direction(2 * x + i, 2 * y + j, fine)));
            rgba.push(std::array::from_fn(|c| seen.iter().map(|l| l[c]).sum::<f32>() / 4.0));
        }
    }
    Equirect { width: STUDIO_WIDTH, rgba }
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
    let source = |width: usize| {
        pyramid
            .iter()
            .rev()
            .find(|e| e.width >= 2 * width)
            .or(pyramid.first())
            .cloned()
            .unwrap_or_else(|| Equirect { width: 4, rgba: vec![[0.0; 4]; 8] })
    };
    let mut levels = Vec::new();
    for k in 0..SPECULAR_LEVELS {
        let width = (SPECULAR_WIDTH >> k).max(4);
        let level =
            if k == 0 { resampled(&source(width), width) } else { prefiltered(&source(width), k as f32 / (SPECULAR_LEVELS - 1) as f32, width) };
        levels.push(level);
    }
    let diffuse = irradiance(&source(IRRADIANCE_WIDTH / 2), IRRADIANCE_WIDTH);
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
fn dfg_at(nv: f32, roughness: f32, samples: u32) -> [f32; 2] {
    let v = [(1.0 - nv * nv).max(0.0).sqrt(), 0.0, nv];
    let alpha = roughness * roughness;
    let a2 = alpha * alpha;
    let (mut a, mut b) = (0.0f32, 0.0f32);
    for i in 0..samples {
        let (e1, e2) = hammersley(i, samples);
        let phi = 2.0 * PI * e1;
        let cos = ((1.0 - e2) / (1.0 + (a2 - 1.0) * e2)).sqrt();
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        let h = [sin * phi.cos(), sin * phi.sin(), cos];
        let vh = dot(v, h);
        let nl = (2.0 * vh * h[2] - v[2]).clamp(0.0, 1.0);
        if nl > 0.0 {
            let visibility = 0.5 / (nl * (nv * nv * (1.0 - a2) + a2).sqrt() + nv * (nl * nl * (1.0 - a2) + a2).sqrt());
            let v_pdf = visibility * vh.clamp(0.0, 1.0) * nl / cos.max(1e-6);
            let fc = (1.0 - vh.clamp(0.0, 1.0)).powi(5);
            a += (1.0 - fc) * v_pdf;
            b += fc * v_pdf;
        }
    }
    [4.0 * a / samples as f32, 4.0 * b / samples as f32]
}

/// The environment-BRDF table: row `y` at roughness `(y + ½) / DFG_SIZE`, column `x` at n·v
/// `(x + ½) / DFG_SIZE`, (A, B, 0, 1) per texel.
fn dfg() -> Vec<[f32; 4]> {
    let at = |i: usize| (i as f32 + 0.5) / DFG_SIZE as f32;
    (0..DFG_SIZE)
        .flat_map(|y| (0..DFG_SIZE).map(move |x| (x, y)))
        .map(|(x, y)| dfg_at(at(x), at(y), DFG_SAMPLES))
        .map(|[a, b]| [a, b, 0.0, 1.0])
        .collect()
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

/// The texels as RGBA half floats.
fn half_bytes(rgba: &[[f32; 4]]) -> Vec<u8> {
    rgba.iter().flatten().flat_map(|c| half(*c).to_le_bytes()).collect()
}

/// What the studio's textures hold: the specular mips, the irradiance map and the BRDF table.
pub(crate) struct Tables {
    light: Light,
    levels: Vec<Equirect>,
    diffuse: Equirect,
    dfg: Vec<[f32; 4]>,
}

/// Draw and prefilter the studio and build the environment-BRDF table: about 0.23 s of CPU (M-series,
/// release), so the renderer builds them beside its pipelines ([`Environment::set`]).
pub(crate) fn tables() -> Tables {
    let light = if CLASSIC_FIRST.load(std::sync::atomic::Ordering::Relaxed) { Light::Classic } else { Light::Studio };
    let (levels, diffuse) = maps(light);
    Tables { light, levels, diffuse, dfg: dfg() }
}

#[cfg(test)]
impl Tables {
    /// The maps without [`metal_room`].
    pub fn without_metal_room(mut self) -> Tables {
        self.levels.iter_mut().flat_map(|l| &mut l.rgba).for_each(|p| p[3] = 0.0);
        self
    }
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
        let (built, table) = match self.ready.lock().ok().and_then(|mut r| r.take()) {
            Some(t) => ((light == t.light).then_some((t.levels, t.diffuse)), Some(t.dfg)),
            None => (None, None),
        };
        let (levels, diffuse) = built.unwrap_or_else(|| maps(light));
        let write = |t: &wgpu::Texture, mip: u32, width: usize, height: usize, rgba: &[[f32; 4]]| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: t, mip_level: mip, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &half_bytes(rgba),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8 * width as u32), rows_per_image: Some(height as u32) },
                wgpu::Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
            );
        };
        for (k, level) in levels.iter().enumerate() {
            write(&self.specular_t, k as u32, level.width, level.height(), &level.rgba);
        }
        write(&self.diffuse_t, 0, diffuse.width, diffuse.height(), &diffuse.rgba);
        // The table is the same in every light.
        if before == 0 {
            write(&self.dfg_t, 0, DFG_SIZE, DFG_SIZE, &table.unwrap_or_else(dfg));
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
    fn spread(texels: impl IntoIterator<Item = [f32; 4]>) -> f32 {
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
            for (i, (a, b)) in map.rgba.iter().zip(&was.rgba).enumerate() {
                let moved = spread([*a, *b]);
                let y = i / map.width;
                assert!(if y == 0 || y == map.height() - 1 { moved < 0.03 } else { moved == 0.0 }, "map {k}, texel {i}: {b:?} to {a:?}");
            }
        }
        for (map, was) in every_map(Light::Classic).iter().zip(plain(Light::Classic)) {
            assert_eq!(map.rgba, was.rgba);
        }
    }

    #[test]
    fn a_furnace_comes_back_white_at_every_mip_and_in_the_irradiance() {
        let (levels, diffuse) = prefilter(Equirect { width: 64, rgba: vec![[1.0; 4]; 64 * 32] });
        assert_eq!(levels.len(), SPECULAR_LEVELS as usize);
        for (k, e) in levels.iter().chain([&diffuse]).enumerate() {
            for p in &e.rgba {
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
        let mirror = &levels[0].rgba;
        let (lo, hi) = mirror.iter().fold((f32::MAX, 0.0f32), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        let e = (-35f32).to_radians();
        let seen: f32 =
            (0..16).map(|k| k as f32 * PI / 8.0).map(|a| levels[0].sample([e.cos() * a.sin(), e.sin(), e.cos() * a.cos()])[0]).sum::<f32>() / 16.0;
        let top = levels[0].sample([0.0, (35f32).to_radians().sin(), -(35f32).to_radians().cos()])[0];
        eprintln!("mirror from {lo} to {hi}; at -35° {seen}; a flat top reflects {top}");
        assert!(hi > 20.0 * lo, "{lo} {hi}");
        assert!(seen > 0.05, "{seen}");
    }

    /// Metallic 1 on a box in the iso view (#21976). A side face is 45° off the eye and upright,
    /// and the eye is asin(1/√3) up, so the face mirrors the direction as far below the horizon.
    /// The metal's room shows a mirror 0.73 (0.3 + 0.7 (1 - 1/√3)²) = 0.310 there, and the softboxes
    /// only add light. A rough lobe about that direction sees no less: the floor is convex in the
    /// height below the horizon, and the lobe's mean height is at most the mirror's. The studio's
    /// own floor gives 0.73 (0.52 - 0.4 / 3^¼) = 0.158.
    #[test]
    fn an_upright_metal_face_in_the_iso_view_is_not_near_black() {
        let (levels, _) = prefilter(studio(Light::Studio));
        let down = 1.0 / 3.0f32.sqrt();
        let v = [0.0, down, (1.0 - down * down).sqrt()];
        for side in [-1.0f32, 1.0] {
            let n = normalized([side, 0.0, 1.0]);
            let nv = dot(n, v);
            let d: [f32; 3] = std::array::from_fn(|c| 2.0 * nv * n[c] - v[c]);
            assert!((d[1] + down).abs() < 1e-6, "{d:?}");
            for level in [0, 1, 2, 3] {
                let [_, green, _, more] = levels[level].sample(d);
                assert!(green + more > 0.305, "side {side} in mip {level}: {green} + {more}");
            }
        }
    }

    /// The metal's room is nowhere darker than the studio's, and the classic look has none.
    #[test]
    fn the_metal_room_only_adds_light() {
        for k in 0..=1000 {
            let y = k as f32 / 500.0 - 1.0;
            let d = [(1.0 - y * y).max(0.0).sqrt(), y, 0.0];
            let (wall, floor) = room(d);
            let (up, down) = (y.max(0.0), (-y).max(0.0));
            assert!(1.0 - 0.84 * up * up >= wall - 1e-6 && 0.3 + 0.7 * (1.0 - down).powi(2) >= floor - 1e-6, "height {y}");
            assert!(metal_room(d) >= 0.0);
        }
        assert!(studio(Light::Classic).rgba.iter().all(|p| p[3] == 0.0));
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
        assert!(dfg().iter().all(|p| p.iter().all(|c| c.is_finite() && *c >= 0.0) && p[0] + p[1] <= 1.001));
    }

    #[test]
    fn the_studio_prefilters_to_finite_levels() {
        let (levels, diffuse) = prefilter(studio(Light::Studio));
        assert_eq!(levels.first().map(|l| l.width), Some(SPECULAR_WIDTH));
        assert!(levels.iter().chain([&diffuse]).all(|l| l.rgba.iter().flatten().all(|c| c.is_finite() && *c >= 0.0)));
    }
}
