//! A procedural appearance: one parameterised pattern, the CPU twin of `pattern.wgsl` in the GPU
//! viewport crate. Keep the two in step: same hash, same constants, same order of operations.
//!
//! A field of rings, bands or noise, bent by layered noise, is coloured through stops; up to
//! three detail layers are laid over it, and a fibre relief shapes how light falls on it.
//! Wood, marble or brushed metal are parameter sets of it: nothing here knows a material.

/// What the pattern's base field is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Field {
    /// Smooth noise, stretched along the direction.
    #[default]
    Noise,
    /// Rings about the direction (the pattern's x axis).
    Rings,
    /// Flat bands stacked along the pattern's z axis.
    Bands,
}

/// A bend of the field: noise that moves each point across the direction.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Warp {
    /// How far a point moves, mm (0: none).
    pub amount_mm: f32,
    /// The size of one bend across the direction, mm.
    pub size_mm: f32,
    /// How many times longer a bend is along the direction.
    pub stretch: f32,
}

/// A colour of the field at a position through its period (0: start, 1: end).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Stop {
    pub srgb: [f32; 3],
    pub at: f32,
}

/// A detail layer: flecks of one colour laid over the field.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Layer {
    pub srgb: [f32; 3],
    /// How strongly the layer shows, 0..1 (0: off).
    pub strength: f32,
    /// The size of one fleck across the direction, mm.
    pub size_mm: f32,
    /// How many times longer a fleck is along the direction.
    pub stretch: f32,
    /// How much of the surface the layer covers, 0..1.
    pub cover: f32,
}

/// The pattern's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pattern {
    pub seed: u32,
    pub field: Field,
    /// The field's period (rings, bands) or feature size (noise), mm.
    pub period_mm: f32,
    /// 0: the field rises and falls evenly through a period; 1: it climbs late and drops at once.
    pub edge: f32,
    /// How many times longer the pattern's features are along its direction.
    pub stretch: f32,
    /// How uneven the periods are, 0..1.
    pub jitter: f32,
    /// The fibre relief's depth, mm (0: a smooth surface).
    pub relief_mm: f32,
    /// The size of one fibre across the direction, mm.
    pub fibre_mm: f32,
    pub warps: [Warp; 2],
    pub stops: [Stop; 4],
    pub layers: [Layer; 3],
    /// Roughness at the field's start and at its end.
    pub roughness: [f32; 2],
}

/// A pattern placed on a body: its parameters and the affine map from the coordinates a renderer
/// draws the body in (world, mm) to pattern space (rows: point = row · (p, 1)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatternShade {
    pub pattern: Pattern,
    pub to_pattern: [[f32; 4]; 3],
}

/// The pattern's id among the viewport's procedural appearances: the first value of its record.
pub const PROCEDURE: f32 = 2.0;

/// `vec4`s per pattern record on the GPU, after its id.
pub const TEXELS: usize = 18;

impl PatternShade {
    /// The shade as the GPU reads it (see `pattern.wgsl`).
    pub fn texels(&self) -> [[f32; 4]; TEXELS] {
        let p = &self.pattern;
        let [r0, r1, r2] = self.to_pattern;
        let field = match p.field {
            Field::Noise => 0.0,
            Field::Rings => 1.0,
            Field::Bands => 2.0,
        };
        let warp = |w: Warp| [w.amount_mm, w.size_mm, w.stretch, 0.0];
        let stop = |s: Stop| [s.srgb[0], s.srgb[1], s.srgb[2], s.at];
        let ink = |l: Layer| [l.srgb[0], l.srgb[1], l.srgb[2], l.strength];
        let form = |l: Layer| [l.size_mm, l.stretch, l.cover, 0.0];
        [
            r0,
            r1,
            r2,
            // The seed as an exact f32 (below 2^24).
            [(p.seed & 0x00ff_ffff) as f32, field, p.period_mm, p.edge],
            [p.stretch, p.jitter, p.relief_mm, p.fibre_mm],
            warp(p.warps[0]),
            warp(p.warps[1]),
            stop(p.stops[0]),
            stop(p.stops[1]),
            stop(p.stops[2]),
            stop(p.stops[3]),
            ink(p.layers[0]),
            form(p.layers[0]),
            ink(p.layers[1]),
            form(p.layers[1]),
            ink(p.layers[2]),
            form(p.layers[2]),
            [p.roughness[0], p.roughness[1], 0.0, 0.0],
        ]
    }

    /// The pattern-space point of `p` (the coordinates a renderer draws the body in, mm).
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        self.to_pattern.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3])
    }

    /// The pattern-space step of the step `v` (a direction: the map without its offset).
    pub fn step(&self, v: [f32; 3]) -> [f32; 3] {
        self.to_pattern.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
    }

    /// The pattern's colour (sRGB) and roughness at `p`, seen by a pixel whose steps on the
    /// surface are `dx` and `dy` (mm; zero: a point sample), as the GPU's `pat_color`.
    pub fn seen(&self, p: [f32; 3], dx: [f32; 3], dy: [f32; 3]) -> ([f32; 3], f32) {
        let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        sample(&self.pattern, self.point(p), len(self.step(dx)).max(len(self.step(dy))))
    }
}

// Integer hash → [0, 1). Kept bit for bit equal to the WGSL `pat_hash`.
fn hash(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f) ^ seed;
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 / 16_777_216.0
}

fn mixf(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn noise(p: [f32; 3], seed: u32) -> f32 {
    let i = p.map(f32::floor);
    let f = [p[0] - i[0], p[1] - i[1], p[2] - i[2]];
    let u = f.map(|v| v * v * (3.0 - 2.0 * v));
    let [x, y, z] = i.map(|v| v as i32);
    // A point past the integers' end wraps, as the GPU's integers do.
    let (x1, y1, z1) = (x.wrapping_add(1), y.wrapping_add(1), z.wrapping_add(1));
    let x00 = mixf(hash(x, y, z, seed), hash(x1, y, z, seed), u[0]);
    let x10 = mixf(hash(x, y1, z, seed), hash(x1, y1, z, seed), u[0]);
    let x01 = mixf(hash(x, y, z1, seed), hash(x1, y, z1, seed), u[0]);
    let x11 = mixf(hash(x, y1, z1, seed), hash(x1, y1, z1, seed), u[0]);
    mixf(mixf(x00, x10, u[1]), mixf(x01, x11, u[1]), u[2])
}

fn scaled(q: [f32; 3], size: f32, stretch: f32) -> [f32; 3] {
    let s = size.max(1e-4);
    [q[0] / (s * stretch.max(1e-4)), q[1] / s, q[2] / s]
}

fn seen(fp: f32, size: f32) -> f32 {
    (1.6 - 2.0 * fp / size.max(1e-4)).clamp(0.0, 1.0)
}

/// The fibre relief's height (0..1) at the pattern point `q`, seen by a pixel `fp` mm across.
pub fn height(p: &Pattern, q: [f32; 3], fp: f32) -> f32 {
    let (size, stretch) = (p.fibre_mm, p.stretch);
    0.45 * seen(fp, size * 3.3) * noise(scaled(q, size * 3.3, stretch), p.seed ^ 0x51)
        + 0.30 * seen(fp, size * 1.25) * noise(scaled(q, size * 1.25, stretch), p.seed ^ 0x52)
        + 0.25 * seen(fp, size * 0.45) * noise(scaled(q, size * 0.45, stretch), p.seed ^ 0x53)
}

/// The pattern's colour (sRGB) and roughness at the pattern point `q`, seen by a pixel `fp` mm
/// across (0: a point sample).
pub fn sample(p: &Pattern, q: [f32; 3], fp: f32) -> ([f32; 3], f32) {
    let seed = p.seed & 0x00ff_ffff;
    let period = p.period_mm.max(1e-3);
    let mut w = q;
    for (k, warp) in p.warps.iter().enumerate() {
        if warp.amount_mm > 0.0 {
            let at = scaled(q, warp.size_mm, warp.stretch);
            w[1] += warp.amount_mm * 2.0 * (noise(at, seed ^ (0x11 + k as u32)) - 0.5);
            w[2] += warp.amount_mm * 2.0 * (noise([at[0] + 17.3, at[1] + 5.1, at[2] + 9.7], seed ^ (0x21 + k as u32)) - 0.5);
        }
    }
    let v = match p.field {
        Field::Noise => mixf(0.5, noise(scaled(w, period, p.stretch), seed ^ 0x31), seen(fp, period)),
        Field::Rings | Field::Bands => {
            let mut t = if p.field == Field::Rings { (w[1] * w[1] + w[2] * w[2]).sqrt() / period } else { w[2] / period };
            t += p.jitter * 1.5 * (noise([t * 0.31, 0.5, 0.5], seed ^ 0x32) - 0.5);
            let phase = t - t.floor();
            let soft = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
            // Sharp: the value climbs late in each period and drops at its end, over a pixel.
            let start = 0.85 * p.edge;
            let wrap = (fp / period).clamp(0.02, 0.5);
            let saw = smooth(start, 0.95, phase) * (1.0 - smooth(1.0 - wrap, 1.0, phase));
            let mean = 0.5 * (1.0 - start);
            mixf(mean, mixf(soft, saw, p.edge), seen(fp, period))
        }
    };
    let mut c = p.stops[0].srgb;
    for k in 1..4 {
        let (a, b) = (p.stops[k - 1], p.stops[k]);
        let t = ((v - a.at) / (b.at - a.at).max(1e-4)).clamp(0.0, 1.0);
        c = [mixf(c[0], b.srgb[0], t), mixf(c[1], b.srgb[1], t), mixf(c[2], b.srgb[2], t)];
    }
    for (k, layer) in p.layers.iter().enumerate() {
        if layer.strength > 0.0 {
            let n = noise(scaled(w, layer.size_mm, layer.stretch), seed ^ (0x41 + k as u32));
            // Smooth noise gathers about its middle: the threshold runs from 0.85 (bare) to 0.15 (full).
            let low = mixf(0.85, 0.15, layer.cover);
            let m = smooth(low, low + 0.12, n) * layer.strength * seen(fp, layer.size_mm);
            c = [mixf(c[0], layer.srgb[0], m), mixf(c[1], layer.srgb[1], m), mixf(c[2], layer.srgb[2], m)];
        }
    }
    (c.map(|x| x.clamp(0.0, 1.0)), mixf(p.roughness[0], p.roughness[1], v))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever numbers a pattern holds and wherever it is sampled, the colour is a colour and
    /// nothing panics: the parameters come from a file.
    #[test]
    fn a_hostile_pattern_never_panics_and_gives_a_colour() {
        let wild = [0.0, -0.0, 1.0, -1.0, 1e-30, 1e30, -1e30, f32::MAX, f32::MIN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
        for field in [Field::Noise, Field::Rings, Field::Bands] {
            for (i, a) in wild.iter().enumerate() {
                let b = wild[(i + 5) % wild.len()];
                let pattern = Pattern {
                    seed: u32::MAX,
                    field,
                    period_mm: *a,
                    edge: b,
                    stretch: *a,
                    jitter: b,
                    relief_mm: *a,
                    fibre_mm: b,
                    warps: [Warp { amount_mm: b.abs(), size_mm: *a, stretch: b }; 2],
                    stops: [Stop { srgb: [*a, b, *a], at: b }; 4],
                    layers: [Layer { srgb: [b, *a, b], strength: 1.0, size_mm: *a, stretch: b, cover: *a }; 3],
                    roughness: [*a, b],
                };
                for q in [[0.0; 3], [*a, b, *a], [1e9, -1e9, 3.5], [f32::NAN; 3]] {
                    for fp in [0.0, *a, b] {
                        let (colour, _) = sample(&pattern, q, fp);
                        assert!(colour.iter().all(|c| c.is_nan() || (0.0..=1.0).contains(c)), "{pattern:?} {q:?} {fp}");
                        let _ = height(&pattern, q, fp);
                        let shade = PatternShade { pattern, to_pattern: [[*a, b, *a, b]; 3] };
                        let _ = shade.seen(q, q, q);
                        let _ = shade.texels();
                    }
                }
            }
        }
    }

    /// A pattern is the same everywhere it is asked for: the same point gives the same colour,
    /// and a pixel far wider than the pattern sees its features blended away.
    #[test]
    fn a_pattern_is_repeatable_and_blends_out_when_far() {
        let pattern = Pattern {
            seed: 9,
            field: Field::Rings,
            period_mm: 4.0,
            edge: 0.8,
            stretch: 10.0,
            fibre_mm: 1.0,
            stops: [
                Stop { srgb: [0.9, 0.8, 0.6], at: 0.0 },
                Stop { srgb: [0.3, 0.2, 0.1], at: 1.0 },
                Stop { srgb: [0.3, 0.2, 0.1], at: 1.0 },
                Stop { srgb: [0.3, 0.2, 0.1], at: 1.0 },
            ],
            roughness: [0.5, 0.5],
            ..Default::default()
        };
        let near: Vec<[f32; 3]> = (0..40).map(|k| sample(&pattern, [0.0, k as f32 * 0.37, 1.0], 0.0).0).collect();
        assert_eq!(near, (0..40).map(|k| sample(&pattern, [0.0, k as f32 * 0.37, 1.0], 0.0).0).collect::<Vec<_>>());
        let spread = |colours: &[[f32; 3]]| {
            let reds = colours.iter().map(|c| c[0]);
            reds.clone().fold(f32::MIN, f32::max) - reds.fold(f32::MAX, f32::min)
        };
        assert!(spread(&near) > 0.3, "the rings show up close");
        let far: Vec<[f32; 3]> = (0..40).map(|k| sample(&pattern, [0.0, k as f32 * 0.37, 1.0], 40.0).0).collect();
        assert!(spread(&far) < 1e-4, "one flat colour from afar: {}", spread(&far));
    }
}
