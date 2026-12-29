//! A weld bead's process texture (W73), baked once on the CPU into a picture that repeats along
//! the bead, and drawn over the bead's faces the way reference images and decals are
//! ([`super::GpuImage`] with `tiled`). No face shader knows about welds: the textures used to be
//! drawn by every face pipeline, and the shader they made was too big for Windows' D3D12
//! compiler (opening hung, 0.69.0).
//!
//! The pattern comes from the twelve numbers `Look::shader_numbers` gives
//! (crates/feature-weld/src/weld_process.rs): the pattern's kind and its own seven, then the
//! grain's and the swells' relief, the gloss, and half the face's width. The maths is the one the
//! face shader had, sampled on a grid: the relief is shaded as the light would show it on a face
//! seen square on, and the lines are inked over it. What it draws is colour only, never a shape.
//!
//! The picture covers [`BeadTile::length_mm`] along the bead and the whole face across it, and
//! repeats along it: its patterns are laid out to repeat in that length (their noise wraps
//! round it). A tack's puddles cover its whole length once. A pattern finer than the picture's
//! pixels fades out, and the GPU's mip levels fade the rest as the bead gets smaller on screen.

use std::sync::Arc;

/// A bead texture: straight RGBA8, laid over the bead at [`BeadTile::uv`].
#[derive(Clone, Debug, PartialEq)]
pub struct BeadTile {
    pub size: [u32; 2],
    pub rgba: Arc<Vec<u8>>,
    /// How far along the bead one copy of the picture reaches, in millimetres.
    pub length_mm: f32,
    /// The picture repeats along the bead; a tack's lies on it once.
    pub repeats: bool,
}

impl BeadTile {
    /// Where a point `along` the bead (mm) and `across` it (-1 to 1) lies on the picture, as a
    /// region corner's `[s, t]` ([`super::GpuImage::region`]): `s` counts copies along it, `t`
    /// goes from 0 at one side to 1 at the other.
    #[must_use]
    pub fn uv(&self, [along, across]: [f32; 2]) -> [f32; 2] {
        let mut s = along / self.length_mm;
        if !self.repeats {
            // from its first column's middle to its last's: the sampler, which repeats, would
            // blend one end into the other past them
            let w = self.size[0] as f32;
            s = (0.5 + s.clamp(0.0, 1.0) * (w - 1.0)) / w;
        }
        [s, 0.5 * (across.clamp(-1.0, 1.0) + 1.0)]
    }
}

/// Half the widest face one pass lays, mm (half `SINGLE_PASS_FACE_MM` in weld_process.rs), and how
/// fast the textures grow past it (its `WIDE_GROWTH`): for the noise sized by the face.
const PASS_HALF_WIDTH: f32 = 8.0;
const WIDE_GROWTH: f32 = 0.75;
/// How strongly a texture's lines are drawn at most.
const INK: f32 = 0.62;
/// How many times as deep as it is a texture's relief is shaded.
const BUMP: f32 = 3.0;
/// How much of the face's own colour temper bands cover: the rest is the lit face under them.
const BANDS: f32 = 0.8;
/// Pixels across the finest part of a pattern (a ripple's pitch).
const PIXELS_PER_PITCH: f32 = 16.0;
/// The most pixels along and across a picture.
const MOST_ALONG: u32 = 1024;
const MOST_ACROSS: u32 = 256;
const LEAST: u32 = 8;
/// A pattern fades out between these many pixels per line (the viewport's `BRUSH_MIN_PX`).
const MIN_PX: [f32; 2] = [1.0, 3.0];

/// The pattern twelve numbers describe (`strip_look` in the shader as it was). `kind`: 0 none,
/// 1 ripples bowed back at the sides, 2 ripples as arcs across the whole face, 3 overlapping drops
/// from side to side, 4 pyramid knurl, 5 lines along, 6 hooked waves, 7 colour bands, 8 rough
/// grain, 9 flutes across, 10 a tack's round puddles, 11 its teardrops, 12 its puddles with
/// ripples crowded to the front.
#[derive(Clone, Copy, Debug)]
struct Look {
    a: [f32; 4],
    b: [f32; 4],
    grain: f32,
    swells: f32,
    half_width: f32,
}

impl Look {
    fn of(n: &[f32; 12]) -> Look {
        Look { a: [n[0], n[1], n[2], n[3]], b: [n[4], n[5], n[6], n[7]], grain: n[8], swells: n[9], half_width: n[11].max(1e-3) }
    }

    fn kind(&self) -> u32 {
        (self.a[0] + 0.5).max(0.0) as u32
    }

    fn pitch(&self) -> f32 {
        self.a[1].max(1e-3)
    }
}

fn fract(x: f32) -> f32 {
    x - x.floor()
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn hash([x, y]: [f32; 2]) -> f32 {
    fract(((x * 12.9898 + y * 78.233).sin()) * 43_758.547)
}

/// How a picture's noise lies: wrapped round its length, or (a tack) laid once.
#[derive(Clone, Copy)]
struct Grid {
    /// The picture's length along the bead, mm; 0: the noise does not wrap.
    wrap_mm: f32,
}

impl Grid {
    /// Smooth value noise, -0.5..0.5, one random level per unit of `x_mm * per_mm + x0` along and
    /// `y` across. Wrapped, the noise's units along are stretched a little so a whole number of
    /// them fits the picture's length, and its levels repeat after them.
    fn noise(&self, x_mm: f32, per_mm: f32, x0: f32, y: f32) -> f32 {
        let (x, period) = if self.wrap_mm > 0.0 {
            let units = (self.wrap_mm * per_mm).round().max(1.0);
            (x_mm * units / self.wrap_mm + x0, Some(units))
        } else {
            (x_mm * per_mm + x0, None)
        };
        let k = [x.floor(), y.floor()];
        let f = [x - k[0], y - k[1]];
        let w = [f[0] * f[0] * (3.0 - 2.0 * f[0]), f[1] * f[1] * (3.0 - 2.0 * f[1])];
        // a lattice level, its place along taken round the period
        let level = |dx: f32, dy: f32| {
            let mut kx = k[0] + dx;
            if let Some(p) = period {
                kx = kx.rem_euclid(p);
            }
            hash([kx, k[1] + dy])
        };
        let low = mix(level(0.0, 0.0), level(1.0, 0.0), w[0]);
        let high = mix(level(0.0, 1.0), level(1.0, 1.0), w[0]);
        mix(low, high, w[1]) - 0.5
    }
}

/// How much of a pattern `pitch` mm long shows where a pixel covers `px` mm.
fn fade(pitch: f32, px: f32) -> f32 {
    smoothstep(MIN_PX[0], MIN_PX[1], pitch / px.max(1e-6))
}

/// Rough grain at `p` (mm), in cells `cell` mm across: that, one half as large and one twice.
fn grain(g: Grid, p: [f32; 2], cell: f32) -> f32 {
    let q = [p[0] / cell, p[1] / cell];
    0.35 * g.noise(p[0], 2.0 / cell, 3.5, q[1] * 2.0 + 3.5)
        + 0.5 * g.noise(p[0], 1.0 / cell, 7.0, q[1] + 7.0)
        + 0.45 * g.noise(p[0], 1.0 / (2.1 * cell), 14.7, q[1] / 2.1 + 14.7)
}

/// The relief (mm) and how dark it is at `p` of a texture that repeats (kinds 1, 2, 4, 5, 6, 9 and
/// the grain, 8).
fn pattern(g: Grid, look: &Look, p: [f32; 2]) -> [f32; 2] {
    let kind = look.kind();
    let pitch = look.pitch();
    let across = (p[1] / look.half_width).clamp(-1.0, 1.0);
    match kind {
        4 => {
            // pyramids, dark in the grooves between them
            let t = [(fract(p[0] / pitch) - 0.5).abs(), (fract(p[1] / pitch) - 0.5).abs()];
            let side = t[0].max(t[1]);
            return [0.5 * pitch * (0.5 - side), smoothstep(0.34, 0.48, side)];
        }
        5 => {
            let wave = (std::f32::consts::TAU * p[1] / pitch).sin();
            return [0.06 * pitch * wave, 0.85 * smoothstep(0.35, 0.95, -wave)];
        }
        8 => {
            let n = grain(g, p, pitch);
            return [look.a[2] * n, (look.a[3] * (-2.6 * n).clamp(0.0, 1.0).powf(1.5)).min(1.0)];
        }
        9 => {
            let t = p[0] / pitch + 0.5 * g.noise(p[0], 1.0 / (1.47 * pitch), 0.0, p[1] / (4.0 * pitch));
            let bow = (std::f32::consts::PI * t).sin().abs();
            return [look.a[2] * bow, 1.0 - smoothstep(0.0, 0.34, bow)];
        }
        _ => {}
    }
    // a shelf rises slowly and drops at its stop line
    let mut back = look.a[3] * across * across;
    let mut amp = look.a[2];
    let mut sharp = look.b[1];
    let mut lines = look.b[2].max(0.65);
    if kind == 2 {
        back = look.a[3] * look.half_width * (1.0 - (1.0 - across * across).max(0.0).sqrt());
    }
    if kind == 6 {
        amp = 0.12 * pitch;
        sharp = 1.6;
        lines = 0.9;
        back = 0.25 * pitch * (std::f32::consts::TAU * p[1] / (1.7 * pitch)).sin();
    }
    let mut at = (p[0] + back) / pitch;
    at += look.b[0] * 1.5 * g.noise(p[0] + back, 0.5 / pitch, 0.0, across);
    let f = fract(at);
    let h = amp * f.powf(sharp.max(0.5)) * (1.0 - smoothstep(0.9, 1.0, f));
    [h, lines * smoothstep(0.74, 0.89, f) * (1.0 - smoothstep(0.95, 1.0, f))]
}

/// The drops of a puddle rocking from side to side (kind 3): each pause leaves its rim, the newest
/// on top. The newest of each side that reaches `p`, and of those two the newer.
fn drops(look: &Look, p: [f32; 2]) -> [f32; 2] {
    let pitch = look.pitch();
    let width = 2.0 * look.half_width;
    let radius = (look.a[3] * width).max(1e-3);
    let mut made = [0.0, 0.0];
    let mut newest = -1e9_f32;
    for k in 0..2 {
        let y = p[1] - (k as f32 * 2.0 - 1.0) * look.a[2] * width;
        let reach = radius * radius - y * y;
        if reach <= 0.0 {
            continue;
        }
        // even rocks pause on one side, odd ones on the other
        let n = 2.0 * (((p[0] + 1.6 * reach.sqrt()) / pitch - k as f32) * 0.5).floor() + k as f32;
        let mut q = [p[0] - n * pitch, y];
        if q[0] < 0.0 {
            q[0] /= 1.6;
        }
        let d = (q[0] * q[0] + q[1] * q[1]).sqrt() / radius;
        if d < 1.0 && n > newest {
            newest = n;
            made = [look.b[0] * smoothstep(0.6, 0.93, d) * (1.0 - smoothstep(0.95, 1.0, d)), look.b[1] * smoothstep(0.84, 0.95, d)];
        }
    }
    made
}

/// A tack's puddles (kinds 10 to 12), `look.b[3]` of them along its `look.b[0]` mm, each over the
/// one before: rings in each, a dark rim where it lies on the last, and the crater, `look.b[1]` of
/// it wide, in the last one. `look.b[2]`: how dark the rings are.
fn puddles(g: Grid, look: &Look, p: [f32; 2], px: f32) -> [f32; 2] {
    let kind = look.kind();
    let tear = kind == 11;
    let leaning = kind == 12;
    let pitch = look.pitch();
    let whole = look.b[0].max(1e-3);
    let count = look.b[3].clamp(1.0, 24.0);
    // one fills the dome; more overlap by about as much whatever their number
    let long = if count < 1.5 { 0.5 * whole } else { (if tear { 1.3 } else { 1.1 }) * whole / (count + 1.0) };
    let step_on = (whole - 2.0 * long) / (count - 1.0).max(1.0);
    let wide = 1.05 * look.half_width;
    let radius = long.min(wide);
    let hw = look.half_width;
    let uneven = 0.35 * look.a[3] * g.noise(p[0], 1.0 / (0.9 * hw), 0.0, p[1] / (0.9 * hw));
    let ragged = 0.22 * look.a[3] * g.noise(p[0], 1.0 / (0.45 * hw), 5.0, p[1] / (0.45 * hw) + 5.0);
    let length = |v: [f32; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
    for k in (0..count as i32).rev() {
        let mut x = p[0] - long - k as f32 * step_on;
        let mut off = [x / long, p[1] / wide];
        if tear {
            // its widest place lies forward, and behind that it narrows to its tail
            x -= 0.36 * long;
            let u = x / ((if x > 0.0 { 0.64 } else { 1.36 }) * long);
            let back = u.clamp(-1.0, 0.0);
            off = [u, p[1] / (1.06 * wide * (1.0 - 0.72 * back * back))];
        }
        let d = (length(off) + ragged).max(0.0);
        // (the first takes what lies outside them all)
        if d >= 1.0 && k > 0 {
            continue;
        }
        let last = k == count as i32 - 1;
        let at = (d + uneven * smoothstep(0.1, 0.5, d) * (1.0 - smoothstep(0.8, 1.0, d))).max(0.0);
        let shown = fade(pitch, px);
        // (the middle of the ripples moves forward the smaller they are)
        let ring = if leaning { length([(x - 0.42 * long * (1.0 - d)) / long, p[1] / wide]) } else { at };
        let f = fract(ring * radius / pitch);
        let mut made = [
            look.a[2] * f * f * (1.0 - smoothstep(0.9, 1.0, f)) * shown,
            look.b[2] * smoothstep(0.72, 0.88, f) * (1.0 - smoothstep(0.95, 1.0, f)) * shown,
        ];
        // (round a drop the metal is plain)
        if tear && d >= 1.0 {
            made = [0.0, 0.0];
        }
        let c = look.b[1].clamp(0.05, 0.8);
        if leaning {
            let s = smoothstep(c - 0.08, c + 0.07, d);
            made = [made[0] * s, made[1] * s];
        }
        if count > 1.5 || tear || leaning {
            made[0] += 1.4 * look.a[2] * smoothstep(0.7, 0.92, d) * (1.0 - smoothstep(0.95, 1.0, d));
            made[1] = made[1].max(0.95 * smoothstep(0.86, 0.96, d) * (1.0 - if d >= 1.0 { 1.0 } else { 0.0 }));
        }
        if last && !leaning {
            if at < c {
                let in_it = at / c;
                made = [-2.2 * look.a[2] * (1.0 - in_it * in_it), 0.55 * (1.0 - smoothstep(0.0, 1.0, in_it))];
            }
            let rim = (at - c) / 0.05;
            made[1] = made[1].max(0.9 * (-rim * rim).exp());
        }
        return made;
    }
    [0.0, 0.0]
}

/// The relief (mm) at `p`, along and across the face in mm, and how dark its lines are there. A
/// face wider than one pass (`look.b[3]` of them, kinds 1 and 3) is that many passes side by side,
/// each round and with the whole texture, a dark line where two meet.
fn relief(g: Grid, look: &Look, p: [f32; 2], px: f32) -> [f32; 2] {
    let kind = look.kind();
    let runs = look.b[3];
    if (kind != 1 && kind != 3) || runs < 1.5 {
        return run(g, look, p, px);
    }
    let mut one = *look;
    one.half_width = look.half_width / runs;
    let width = 2.0 * one.half_width;
    let at = ((p[1] + look.half_width) / width).floor().clamp(0.0, runs - 1.0);
    let y = p[1] + look.half_width - (at + 0.5) * width;
    // (each starts somewhere else along the weld, or their ripples would line up)
    let mut made = run(g, &one, [p[0] + width * hash([at, 3.7]), y], px);
    let side = (y.abs() / one.half_width).clamp(0.0, 1.0);
    let shown = fade(width, px);
    made[0] += 0.22 * one.half_width * (1.0 - side * side) * shown;
    made[1] = made[1].max(smoothstep(0.9, 0.99, side) * shown);
    made
}

/// [`relief`] of one pass, `p` from its middle.
fn run(g: Grid, look: &Look, p: [f32; 2], px: f32) -> [f32; 2] {
    let kind = look.kind();
    let pitch = look.pitch();
    let mut made = match kind {
        3 => {
            let s = fade(2.0 * pitch, px);
            let d = drops(look, p);
            [d[0] * s, d[1] * s]
        }
        10.. => puddles(g, look, p, px),
        0 | 7 => [0.0, 0.0],
        _ => {
            let s = fade(8.0 * pitch, px);
            let d = pattern(g, look, p);
            [d[0] * s, d[1] * s]
        }
    };
    let size = look.half_width.min(PASS_HALF_WIDTH) * (look.half_width / PASS_HALF_WIDTH).max(1.0).powf(WIDE_GROWTH);
    let cell = 0.1 * size;
    made[0] += look.grain * fade(cell, px) * g.noise(p[0], 1.0 / cell, 0.0, p[1] / cell);
    let swell = 0.8 * size;
    made[0] += look.swells * g.noise(p[0], 1.0 / swell, 0.0, p[1] / swell);
    made
}

/// An sRGB colour packed in a number as 0xRRGGBB, as 0..1.
fn packed(v: f32) -> [f32; 3] {
    let c = (v + 0.5).max(0.0) as u32;
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

/// How long one copy of the picture of `look` is along the bead, mm, and whether it repeats:
/// whole repeats of what repeats along it, at least eight of its finest pitch and twice the face's
/// width. A tack's whole length, once.
fn tile_length(look: &Look) -> (f32, bool) {
    let kind = look.kind();
    if kind >= 10 {
        return (look.b[0].max(1e-3), false);
    }
    let pitch = look.pitch();
    // what repeats along it: ripples' noise counts in two pitches, a cup's rocks in two
    let unit = match kind {
        1 | 2 | 3 | 6 => 2.0 * pitch,
        4 | 9 => pitch,
        _ => 0.0,
    };
    let least = (4.0 * look.half_width).max(8.0 * finest(look));
    if unit <= 0.0 {
        return (least, true);
    }
    ((least / unit).ceil().max(1.0) * unit, true)
}

/// The finest part of `look`'s pattern that is drawn sharp, mm.
fn finest(look: &Look) -> f32 {
    match look.kind() {
        0 | 7 => 0.8 * look.half_width.min(PASS_HALF_WIDTH),
        _ => look.pitch(),
    }
}

/// The texture of the bead face the twelve `numbers` describe (`Look::shader_numbers`), on a face
/// of sRGB colour `face`: what the face shader drew over it, as a picture to lay over the face.
#[must_use]
pub fn bake(numbers: &[f32; 12], face: [u8; 3]) -> BeadTile {
    let look = Look::of(numbers);
    let (length, wraps) = tile_length(&look);
    let width = 2.0 * look.half_width;
    // pixels per mm: the finest pitch drawn sharp, within the most pixels either way
    let mut per_mm = PIXELS_PER_PITCH / finest(&look);
    per_mm = per_mm.min(MOST_ALONG as f32 / length).min(MOST_ACROSS as f32 / width);
    let w = ((length * per_mm).round() as u32).clamp(LEAST, MOST_ALONG);
    let h = ((width * per_mm).round() as u32).clamp(LEAST, MOST_ACROSS);
    let (dx, dy) = (length / w as f32, width / h as f32);
    let px = dx.max(dy);
    let g = Grid { wrap_mm: if wraps { length } else { 0.0 } };
    let kind = look.kind();
    let base = face.map(|c| f32::from(c) / 255.0);
    // dark lines, light ones on a colour too dark to show them
    let bright = |c: [f32; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    // the relief as the light shows it on a face seen square on, lit from a little above-left of
    // the eye as the viewport's key light is (`lit_color`)
    let light = {
        let l = [-0.3_f32, 0.2, 0.9];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        l.map(|v| v / n)
    };
    let e = (0.35 * px).max(0.004 * look.half_width);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for j in 0..h {
        // row 0 is the side at +1 across (a region's `t` 1: `image_vertices` turns it over)
        let across = 1.0 - 2.0 * (j as f32 + 0.5) / h as f32;
        let y = across * look.half_width;
        for i in 0..w {
            let x = (i as f32 + 0.5) * dx;
            // the colour under the lines: the face's own, or its temper band
            let mut under = base;
            let mut cover = 0.0;
            if kind == 7 {
                let at = across.abs().clamp(0.0, 1.0) * 6.0;
                let stops = [look.a[1], look.a[2], look.a[3], look.b[0], look.b[1], look.b[2], look.b[3]];
                let k = (at as usize).min(5);
                let (c0, c1) = (packed(stops[k]), packed(stops[k + 1]));
                let t = at - k as f32;
                under = [mix(c0[0], c1[0], t), mix(c0[1], c1[1], t), mix(c0[2], c1[2], t)];
                cover = BANDS;
            }
            let here = relief(g, &look, [x, y], px);
            let slope = [(relief(g, &look, [x + e, y], px)[0] - here[0]) / e, (relief(g, &look, [x, y + e], px)[0] - here[0]) / e];
            let mut tilt = [BUMP * slope[0], BUMP * slope[1]];
            let t = (tilt[0] * tilt[0] + tilt[1] * tilt[1]).sqrt();
            if t > 1.0 {
                tilt = [tilt[0] / t, tilt[1] / t];
            }
            // the tilted normal (-tilt, 1) against the flat one (0, 0, 1)
            let n = [-tilt[0], -tilt[1], 1.0];
            let lit = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
            let shade = (lit / light[2]).max(0.0);
            // the relief: black over the face where it is darker, white where lighter
            let (mut rgb, mut a) = if shade < 1.0 { ([0.0; 3], 1.0 - shade) } else { ([1.0; 3], (0.6 * (shade - 1.0)).min(1.0)) };
            // over the bands' colour (itself over the face): `rgb` over `under` as one layer
            if cover > 0.0 {
                let out = a + cover * (1.0 - a);
                rgb = [0, 1, 2].map(|k| (rgb[k] * a + under[k] * cover * (1.0 - a)) / out.max(1e-6));
                a = out;
            }
            // and the lines over that
            let ink_c = 0.5 * (1.0 - smoothstep(0.1, 0.28, bright(under)));
            let ink = INK * here[1].clamp(0.0, 1.0);
            let out = ink + a * (1.0 - ink);
            if out > 1e-6 {
                rgb = [0, 1, 2].map(|k| (ink_c * ink + rgb[k] * a * (1.0 - ink)) / out);
            }
            a = out;
            rgba.extend(rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
            rgba.push((a.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    BeadTile { size: [w, h], rgba: Arc::new(rgba), length_mm: length, repeats: wraps }
}

/// A key for the picture [`bake`] makes of `numbers` on `face`: an image id for it
/// ([`super::GpuImage::id`]), with its top bit set, so it never meets a reference image's.
#[must_use]
pub fn tile_key(numbers: &[f32; 12], face: [u8; 3]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    numbers.iter().for_each(|v| v.to_bits().hash(&mut h));
    face.hash(&mut h);
    h.finish() | 1 << 63
}

/// The mip level under a straight RGBA8 picture `w` wide and `h` high: half of it each way
/// (rounded down, at least one), averaged with each pixel's alpha, so a line fades to the colour
/// it is, not to black.
#[must_use]
pub fn mip_level_below([w, h]: [u32; 2], rgba: &[u8]) -> ([u32; 2], Vec<u8>) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut next = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0.0_f32; 4];
            // the 2 by 2 (or 1 by 2, 2 by 1) pixels under it
            for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let px = (2 * x + sx).min(w - 1) as usize;
                let py = (2 * y + sy).min(h - 1) as usize;
                let at = (py * w as usize + px) * 4;
                let a = f32::from(rgba[at + 3]) / 255.0;
                for k in 0..3 {
                    sum[k] += f32::from(rgba[at + k]) * a;
                }
                sum[3] += a;
            }
            let a = sum[3] / 4.0;
            for k in 0..3 {
                next.push(if sum[3] > 0.0 { (sum[k] / sum[3]).round().clamp(0.0, 255.0) as u8 } else { 0 });
            }
            next.push((a * 255.0).round() as u8);
        }
    }
    ([nw, nh], next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mip levels of a straight RGBA8 picture `size` wide and high that repeats along its width,
    /// each half the last ([`mip_level_below`]), down to one pixel. The first is `rgba` itself.
    fn mip_levels(size: [u32; 2], rgba: &[u8]) -> Vec<([u32; 2], Vec<u8>)> {
        let mut levels = vec![(size, rgba.to_vec())];
        while let Some(next) = levels.last().filter(|(s, _)| *s != [1, 1]).map(|(s, p)| mip_level_below(*s, p)) {
            levels.push(next);
        }
        levels
    }

    fn pixel(t: &BeadTile, i: u32, j: u32) -> [u8; 4] {
        let at = ((j * t.size[0] + i) * 4) as usize;
        [t.rgba[at], t.rgba[at + 1], t.rgba[at + 2], t.rgba[at + 3]]
    }

    /// The ripple of the old shader test: 20 mm pitch, amplitude 0, sharpness 3, lines 1, on a
    /// 20 mm face.
    const RIPPLE: [f32; 12] = [1.0, 20.0, 0.0, 0.0, 0.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.35, 10.0];

    /// A ripple's stop line is inked where the shader inked it: 0.74 to 0.95 of the way through
    /// each pitch (`smoothstep(0.74, 0.89, f) * (1 - smoothstep(0.95, 1, f))`), full at 0.92, and
    /// not at all at 0.5. With no amplitude there is no relief, so the line is all there is.
    #[test]
    fn a_ripple_is_inked_on_its_stop_line() {
        let t = bake(&RIPPLE, [47, 111, 191]);
        let mid = t.size[1] / 2;
        let at = |f: f32| {
            let i = ((f * 20.0) / t.length_mm * t.size[0] as f32) as u32;
            pixel(&t, i, mid)
        };
        let line = at(0.92);
        // lines 1 (at least 0.65): ink 0.62, black on a colour this bright (0.39)
        assert!((i32::from(line[3]) - 158).abs() <= 3, "the line covers 0.62 of the face: {line:?}");
        assert!(line[..3].iter().all(|c| *c <= 2), "in black: {line:?}");
        assert_eq!(at(0.5)[3], 0, "nothing between the lines: {:?}", at(0.5));
    }

    /// The picture repeats along the bead without a seam: its patterns repeat in its length, so
    /// its last column runs into its first as any column runs into the next.
    #[test]
    fn a_tile_repeats_without_a_seam() {
        for n in [
            [1.0, 1.6, 0.12, 0.6, 0.4, 2.0, 0.8, 0.0, 0.02, 0.05, 0.4, 4.0],
            [8.0, 0.9, 0.05, 0.6, 0.0, 0.0, 0.0, 0.0, 0.01, 0.03, 0.3, 5.0],
            [9.0, 1.2, 0.08, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.3, 3.0],
        ] {
            let t = bake(&n, [150, 150, 150]);
            let [w, h] = t.size;
            let step = |a: u32, b: u32| {
                (0..h).map(|j| (0..4).map(|k| (i32::from(pixel(&t, a, j)[k]) - i32::from(pixel(&t, b, j)[k])).abs()).sum::<i32>()).sum::<i32>()
            };
            let seam = step(w - 1, 0);
            let typical = (0..w - 1).map(|i| step(i, i + 1)).max().unwrap_or(0);
            assert!(seam <= typical + typical / 4 + 8 * h as i32, "kind {}: seam {seam} over the most between two columns {typical}", n[0]);
        }
    }

    /// Temper bands colour the face from the middle to the side, over most of it.
    #[test]
    fn bands_colour_the_middle() {
        let red = 0xE0_20_20 as f32;
        let t = bake(&[7.0, red, red, red, red, red, red, red, 0.0, 0.0, 0.35, 10.0], [47, 111, 191]);
        let p = pixel(&t, t.size[0] / 2, t.size[1] / 2);
        assert!(p[0] > 200 && p[2] < 60, "red: {p:?}");
        assert!((i32::from(p[3]) - (BANDS * 255.0) as i32).abs() <= 2, "over most of the face: {p:?}");
    }

    /// A tack is laid once along its whole length, not repeated.
    #[test]
    fn a_tack_covers_its_length() {
        let t = bake(&[10.0, 0.4, 0.05, 0.3, 9.0, 0.3, 0.6, 3.0, 0.0, 0.0, 0.3, 3.0], [150, 150, 150]);
        assert_eq!(t.length_mm, 9.0);
        // its ends lie in its first and last columns, not between the two
        let half = 0.5 / t.size[0] as f32;
        assert!((t.uv([0.0, 0.0])[0] - half).abs() < 1e-6 && (t.uv([9.0, 0.0])[0] - (1.0 - half)).abs() < 1e-6);
        assert!(t.size[0] <= MOST_ALONG && t.size[1] <= MOST_ACROSS);
    }

    /// Mip levels halve down to one pixel, and a half-covered pixel keeps its colour.
    #[test]
    fn mips_keep_the_colour_of_what_covers() {
        let mut rgba = Vec::new();
        for k in 0..4 {
            rgba.extend(if k % 2 == 0 { [200, 10, 10, 255] } else { [0, 0, 0, 0] });
        }
        let levels = mip_levels([2, 2], &rgba);
        assert_eq!(levels.len(), 2);
        assert_eq!(levels[1].0, [1, 1]);
        assert_eq!(levels[1].1, vec![200, 10, 10, 128]);
        assert_eq!(mip_levels([5, 3], &[0; 60]).iter().map(|l| l.0).collect::<Vec<_>>(), vec![[5, 3], [2, 1], [1, 1]]);
    }
}
