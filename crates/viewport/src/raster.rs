//! CPU rasterizer for headless snapshots: z-buffered, smooth-shaded triangles and depth-tested
//! lines, rendered at 2× and downsampled for anti-aliasing.

use std::ops::Range;

use crate::vec::Vec3Ops;
use cad_values::Vec3;

use crate::Camera;
use crate::scene::{Rgb, SECTION_CAP, Scene, png};

mod visibility;

use visibility::CoverageTile;
pub use visibility::{MeshVisibility, mesh_visibility};

/// RGBA pixels plus depth.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    depth: Vec<f32>,
}

const SS: usize = 2;
const MAX_DIM: usize = 8192;
/// The rounding the lines' depth test allows for, relative to the depth (a few steps of the
/// `f32` depth buffer).
const DEPTH_EPS: f64 = 4.0 * f32::EPSILON as f64;

impl Canvas {
    fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, rgba: vec![255; w * h * 4], depth: vec![f32::INFINITY; w * h] }
    }
    fn put(&mut self, x: usize, y: usize, c: [f64; 3], a: f64) {
        let i = (y * self.w + x) * 4;
        if let Some(px) = self.rgba.get_mut(i..i + 3) {
            for (k, v) in px.iter_mut().enumerate() {
                let old = *v as f64 / 255.0;
                *v = ((old * (1.0 - a) + c[k] * a).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

/// The order a scene's bodies are drawn in. Solid bodies come first and own the depth buffer;
/// the see-through ones are then blended over them, far sides before near sides, so a
/// translucent body reads like glass and whatever lies inside it shows through. This is the
/// order the GPU viewport draws its own glass in.
///
/// Splitting each see-through body by facing orders its own two layers, which is what a single
/// translucent body needs. Two see-through bodies that overlap on screen blend in the order the
/// scene lists them, where the GPU sorts its glass triangles back to front: the difference shows
/// only where translucent bodies lie in front of each other, which the CPU rasterizer (a
/// fallback for machines without a GPU) does not try to match.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Solid,
    GlassFar,
    GlassNear,
}

impl Pass {
    /// Does this pass draw the see-through bodies ([`SceneMesh::glass`])?
    fn glass(self) -> bool {
        self != Pass::Solid
    }

    /// Does it draw a triangle whose facing is `inside` (away from the eye)? A solid body draws
    /// both: its back faces show only where a section opens it.
    fn takes(self, inside: bool) -> bool {
        match self {
            Pass::Solid => true,
            Pass::GlassFar => inside,
            Pass::GlassNear => !inside,
        }
    }
}

/// The light of a view looking along `-view_dir`: a key light above and beside the eye, a fill
/// from the eye and a highlight. Its directions are worked out once, not for every pixel.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Light {
    view_dir: Vec3,
    key: Vec3,
    half: Vec3,
}

impl Light {
    pub(crate) fn new(view_dir: Vec3) -> Self {
        let key = (view_dir * 0.8 + Vec3::new(-0.3, 0.2, 0.6)).normalized().unwrap_or(view_dir);
        let half = (key + view_dir).normalized().unwrap_or(view_dir);
        Self { view_dir, key, half }
    }

    pub(crate) fn shade(&self, n: Vec3, base: [f64; 3]) -> [f64; 3] {
        let n = if n.dot(self.view_dir) < 0.0 { -n } else { n };
        let diff = n.dot(self.key).max(0.0);
        let fill = n.dot(self.view_dir).max(0.0);
        let spec = n.dot(self.half).max(0.0).powi(40) * 0.25;
        let k = 0.42 + 0.38 * diff + 0.25 * fill;
        [(base[0] * k + spec).min(1.0), (base[1] * k + spec).min(1.0), (base[2] * k + spec).min(1.0)]
    }
}

/// The CPU rasterizer's shading of colour `base` (linear 0..1) on a surface with normal `n` seen
/// along `view_dir`: the light every picture without a GPU is lit by.
pub fn shade(n: Vec3, view_dir: Vec3, base: [f64; 3]) -> [f64; 3] {
    Light::new(view_dir).shade(n, base)
}

/// Render a scene with the camera into an RGBA canvas of `w × h` pixels.
pub fn render(scene: &Scene, cam: &Camera, w: usize, h: usize) -> Canvas {
    let background = scene.background.unwrap_or((Rgb(236, 240, 245), Rgb(205, 212, 222)));
    render_full_canvas(scene, cam, w, h, background, scene.background_middle)
}

/// [`render`] over the `(top, bottom)` gradient, through `middle` if given, instead of the
/// scene's own background.
fn render_full_canvas(scene: &Scene, cam: &Camera, w: usize, h: usize, background: (Rgb, Rgb), middle: Option<Rgb>) -> Canvas {
    let (w, h) = (w.clamp(1, MAX_DIM), h.clamp(1, MAX_DIM));
    render_over::<true>(scene, cam, [w, h], 0..h, background, middle, None)
}

/// The same screen coverage, depth tests and section caps are used for shaded pictures and for
/// recording which meshes contribute pixels. Coverage only renders one strip at a time.
fn render_over<const DRAW: bool>(
    scene: &Scene,
    cam: &Camera,
    [w, h]: [usize; 2],
    rows: Range<usize>,
    (top, bot): (Rgb, Rgb),
    middle: Option<Rgb>,
    mut coverage: Option<&mut CoverageTile<'_>>,
) -> Canvas {
    let (sw, sh) = (w * SS, h * SS);
    let (first_row, end_row) = (rows.start * SS, rows.end * SS);
    let samples = sw * (end_row - first_row);
    let mut c =
        if DRAW { Canvas::new(sw, sh) } else { Canvas { w: sw, h: end_row - first_row, rgba: Vec::new(), depth: vec![f32::INFINITY; samples] } };
    for y in 0..if DRAW { sh } else { 0 } {
        let t = y as f64 / sh.max(1) as f64;
        // With a middle colour (#9230) two bands: top → middle, middle → bottom.
        let ((a, b), t) = match middle {
            Some(mid) if t < 0.5 => ((top.f(), mid.f()), t * 2.0),
            Some(mid) => ((mid.f(), bot.f()), t * 2.0 - 1.0),
            None => ((top.f(), bot.f()), t),
        };
        let col = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
        for x in 0..sw {
            c.put(x, y, col, 1.0);
        }
    }
    let vp = cam.view_proj(sw as f64 / sh as f64, scene.radius.max(1.0));
    let project = |p: Vec3| -> Option<[f64; 3]> {
        let q = vp.apply(p);
        if q[3] <= 1e-9 {
            return None;
        }
        Some([(q[0] / q[3] + 1.0) * 0.5 * sw as f64, (1.0 - q[1] / q[3]) * 0.5 * sh as f64, q[2] / q[3]])
    };
    let view_dir = cam.back();
    let light = Light::new(view_dir);
    // Where the section cap is the visible surface: the depth of the section plane on that
    // pixel's view ray. Written into the depth buffer once the solids are drawn, so the cut face
    // hides see-through faces and edges inside the body, while holes through the cut stay open
    // (as the viewport does with its stencil).
    // The section hides what lies on the positive side of any plane, so the cut is where the
    // ray comes into what every plane keeps.
    let radius = scene.radius.max(1.0);
    let slack = CLIP_SLACK * (1.0 + radius);
    let world_positions = DRAW || !scene.clip.is_empty();
    let perspective = cam.fov > 0.0;
    let ray = |at: Vec3| if perspective { at - cam.eye() } else { -view_dir };
    // The cut on the view ray through `at` when `at` lies past it: its screen depth and the
    // plane it lies on.
    let cut_at = |at: Vec3, skip: u8| -> Option<(Option<f32>, usize)> {
        let dir = ray(at);
        let s = kept_span(at, dir, &scene.clip, skip, 1e-3 * (1.0 + radius)).filter(|s| s.past_entry(perspective))?;
        Some((project(at + dir * s.lo).map(|q| q[2] as f32), s.by?))
    };
    let hatch: Vec<[f64; 2]> = scene
        .clip
        .iter()
        .enumerate()
        .map(|(k, (n, _))| crate::section_hatch(&vp, *n, scene.clip_hatch.get(k).copied().unwrap_or(k), w as f64, h as f64))
        .collect();
    let cap_slope =
        scene.clip.iter().filter_map(|(n, d)| cap_plane(cam, *n, *d, radius, &project)).map(|[a, b, _]| a.hypot(b) as f32).fold(0.0, f32::max);
    // With different cuts, each body has its own entry point on the ray. Resolve its cap at
    // that depth before drawing the next body. Visit only the samples the body touched.
    let scoped = !scene.clip.is_empty() && scene.mesh_clip_skip.iter().any(|&skip| skip != 0);
    let mut touched = Vec::new();
    let mut cap_depth = if scene.clip.is_empty() || scoped { Vec::new() } else { vec![f32::INFINITY; samples] };
    // As the viewport's stencil does: per pixel, how many bodies the point where its view ray
    // comes into what the section keeps is inside (back faces past it count up, front faces
    // down), and the nearest back face past it, kept or not: its depth, colour, plane and the
    // cap's depth. Where the count says the cut lies inside a body, that face's cap covers all
    // that was drawn there, as the viewport's `Cut::fill` reads its stencil: another body's face
    // may lie nearer than that back face (a body inside or overlapping the cut one), and a
    // see-through body has no front face drawn over it at all.
    let mut count = if scene.clip.is_empty() { Vec::new() } else { vec![0i32; samples] };
    let mut hole: Vec<Option<(f32, [f64; 3], usize, f32, ([f64; 3], bool))>> = if scene.clip.is_empty() { Vec::new() } else { vec![None; samples] };
    // The screen depth slope (per canvas pixel) of the surface each pixel shows, for the lines'
    // depth test.
    let mut slope = if DRAW { vec![0f32; samples] } else { Vec::new() };
    let cap_tint = scene.cap.unwrap_or(SECTION_CAP).f();
    // The cut's colour at canvas pixel (`x`, `y`) of a body `base`, on plane `k`, with its part's
    // hatch (`tint`, `turned`): the body's colour tinted toward the hatch colour, hatched at its
    // plane's angle, a quarter turn round for a turned part (as the viewport draws it); a plain
    // cap is the body's own colour.
    let cap_color = |x: usize, y: usize, base: [f64; 3], k: usize, (tint, turned): ([f64; 3], bool)| -> [f64; 3] {
        if scene.plain_cap {
            return base;
        }
        let tinted: [f64; 3] = std::array::from_fn(|c| base[c] + (tint[c] - base[c]) * 0.35);
        let s = hatch.get(k).copied().unwrap_or([1.0 / 9.0; 2]);
        let s = if turned { [-s[1], s[0]] } else { s };
        let phase = (x as f64 * s[0] + y as f64 * s[1]) / SS as f64;
        let shade = if phase.rem_euclid(1.0) < 2.0 / 9.0 { 0.6 } else { 1.0 };
        tinted.map(|v| v * shade)
    };
    // One line, clipped by the planes of `clip` that `skip` leaves and hidden by the depths drawn
    // so far.
    let stroke = |c: &mut Canvas, slope: &[f32], l: &crate::SceneLine, clip: &[(Vec3, f64)], skip: u8| {
        let col = l.color.f();
        // A line that is not opaque is blended with what is under it (the grid fading out).
        let alpha = f64::from(l.alpha).clamp(0.0, 1.0);
        let half = (l.width * SS as f64 * 0.5).max(0.5);
        for seg in l.points.windows(2) {
            let (Some(&p), Some(&q)) = (seg.first(), seg.get(1)) else { continue };
            // The section cuts the segment in 3D (screen space is not linear in depth in
            // perspective views).
            if let Some((p, q)) = clip_segment(p, q, active_planes(clip, skip).map(|(_, plane)| plane), slack) {
                let (Some(a), Some(b)) = (project(p), project(q)) else { continue };
                let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                let steps = (len.ceil() as usize).clamp(1, 20_000);
                for k in 0..=steps {
                    let t = k as f64 / steps as f64;
                    let (x, y, z) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t);
                    let r = half.ceil() as i64;
                    for dy in -r..=r {
                        for dx in -r..=r {
                            let (ix, iy) = (x.floor() as i64 + dx, y.floor() as i64 + dy);
                            if ix < 0 || iy < 0 || ix >= sw as i64 || iy >= sh as i64 {
                                continue;
                            }
                            let d = ((ix as f64 + 0.5 - x).powi(2) + (iy as f64 + 0.5 - y).powi(2)).sqrt();
                            let cov = (half + 0.5 - d).clamp(0.0, 1.0);
                            if cov <= 0.0 {
                                continue;
                            }
                            let i = iy as usize * sw + ix as usize;
                            // A line on a face lies at the face's depth, but the pixel holds the
                            // face's depth at its centre, `d` away: allow what the face's slope
                            // spans over that distance, and the rounding. (A fixed allowance in
                            // screen depth is a share of the scene's depth range, a millimetre or
                            // more on a large design: close views showed the far side of thin
                            // sheet, and parts just behind it, through it.)
                            let visible = l.on_top
                                || c.depth
                                    .get(i)
                                    .zip(slope.get(i))
                                    .is_some_and(|(dd, s)| z <= f64::from(*dd) + f64::from(*s) * d + z.abs() * DEPTH_EPS);
                            if visible {
                                c.put(ix as usize, iy as usize, col, cov * alpha);
                            }
                        }
                    }
                }
            }
        }
    };
    for pass in [Pass::Solid, Pass::GlassFar, Pass::GlassNear] {
        if !DRAW && pass == Pass::GlassNear {
            break;
        }
        // The closed solid bodies before the open ones, so the count is whole when an open body
        // asks it whether the cut there lies inside a body (as the viewport's `Cut::rest` reads
        // its stencil after `Cut::count`). Without a section, and for the glass (it blends), the
        // scene's order stays: it settles ties between coplanar faces. A closed see-through body
        // takes part in the solid pass too while a section is shown, for its cut face alone: the
        // cut is material, drawn opaque and hatched like any closed body's (#20870); its faces
        // are blended in the glass passes as without a section.
        let cut_glass = |m: &crate::SceneMesh| m.glass() && m.closed && !scene.clip.is_empty();
        let mut meshes: Vec<_> = scene
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| (DRAW || m.shown > 0.0) && (m.glass() == pass.glass() || (!pass.glass() && cut_glass(m))))
            .collect();
        if !pass.glass() && !scene.clip.is_empty() {
            meshes.sort_by_key(|(_, m)| !m.closed);
        }
        for (mesh_index, sm) in meshes {
            let skip = scene.mesh_clip_skip.get(mesh_index).copied().unwrap_or_default();
            let clipped = active_planes(&scene.clip, skip).next().is_some();
            if !pass.glass() && sm.glass() && !clipped {
                continue;
            }
            let alpha = sm.alpha();
            let m = &sm.mesh;
            let body = sm.color.f();
            // The hatch of its cut face: its own by part, else the cap's at 45 degrees.
            let (tint, turned) = match scene.part_hatch {
                Some(colours) => (colours.get(sm.hatch.colour()).map_or(cap_tint, |c| c.f()), sm.hatch.turned()),
                None => (cap_tint, false),
            };
            let pts: Vec<Option<[f64; 3]>> = m.positions.iter().map(|p| project(*p)).collect();
            // 1 / clip w per vertex, for perspective-correct interpolation of world positions (so
            // the section cuts along the plane, not a curve, in perspective views).
            let inv_w: Vec<f64> = if world_positions { m.positions.iter().map(|p| 1.0 / vp.apply(*p)[3].max(1e-9)).collect() } else { Vec::new() };
            for (ti, t) in m.triangles.iter().enumerate() {
                let face = m.tri_face.get(ti).copied();
                let base = sm.face_colors.iter().find(|(f, _, _)| Some(*f) == face).map_or(body, |(_, c, _)| c.f());
                let wp = t.map(|k| m.positions.get(k as usize).copied().unwrap_or_default());
                // Seen from inside: where a section cuts a solid body open, and the far side of
                // a see-through one (drawn in the pass before its near side).
                let to_eye = if cam.fov > 0.0 { cam.eye() - wp[0] } else { view_dir };
                let inside = (wp[1] - wp[0]).cross(wp[2] - wp[0]).dot(to_eye) < 0.0;
                if DRAW && !pass.takes(inside) {
                    continue;
                }
                let iw = t.map(|k| inv_w.get(k as usize).copied().unwrap_or(1.0));
                let (Some(Some(a)), Some(Some(b)), Some(Some(cc))) = (pts.get(t[0] as usize), pts.get(t[1] as usize), pts.get(t[2] as usize)) else {
                    continue;
                };
                let ns = t.map(|k| m.normals.get(k as usize).copied().unwrap_or(Vec3::Z));
                // A curved surface (its normals turn across the triangle) gets a silhouette line
                // where it turns away from the eye.
                let curved = ns.iter().any(|n| n.dist(ns[0]) > 1e-6);
                let (x0, x1) = (a[0].min(b[0]).min(cc[0]).floor().max(0.0), a[0].max(b[0]).max(cc[0]).ceil().min(sw as f64 - 1.0));
                let (y0, y1) = (a[1].min(b[1]).min(cc[1]).floor().max(first_row as f64), a[1].max(b[1]).max(cc[1]).ceil().min(end_row as f64 - 1.0));
                if !(x0 <= x1 && y0 <= y1) {
                    continue;
                }
                let area = (b[0] - a[0]) * (cc[1] - a[1]) - (b[1] - a[1]) * (cc[0] - a[0]);
                if area.abs() < 1e-12 {
                    continue;
                }
                let gx = ((b[2] - a[2]) * (cc[1] - a[1]) - (cc[2] - a[2]) * (b[1] - a[1])) / area;
                let gy = ((cc[2] - a[2]) * (b[0] - a[0]) - (b[2] - a[2]) * (cc[0] - a[0])) / area;
                let tri_slope = gx.hypot(gy) as f32;
                let edges = [(b, cc, a), (cc, a, b), (a, b, cc)].map(|(u, v, o)| Edge::new([u[0], u[1]], [v[0], v[1]], [o[0], o[1]]));
                for y in y0 as usize..=y1 as usize {
                    for x in x0 as usize..=x1 as usize {
                        let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                        if !edges.iter().all(|e| e.covers([px, py])) {
                            continue;
                        }
                        let w0 = ((b[0] - px) * (cc[1] - py) - (b[1] - py) * (cc[0] - px)) / area;
                        let w1 = ((cc[0] - px) * (a[1] - py) - (cc[1] - py) * (a[0] - px)) / area;
                        let w2 = 1.0 - w0 - w1;
                        let (p0, p1, p2, at) = if world_positions {
                            let (q0, q1, q2) = (w0 * iw[0], w1 * iw[1], w2 * iw[2]);
                            let qs = q0 + q1 + q2;
                            let (p0, p1, p2) = if qs > 1e-12 { (q0 / qs, q1 / qs, q2 / qs) } else { (w0, w1, w2) };
                            (p0, p1, p2, wp[0] * p0 + wp[1] * p1 + wp[2] * p2)
                        } else {
                            (w0, w1, w2, Vec3::ZERO)
                        };
                        let mut z = (w0 * a[2] + w1 * b[2] + w2 * cc[2]) as f32;
                        // The cut wins a tie: where a body stands on another, its bottom seen
                        // through the cut and the other's top are the same plane, a rounding
                        // apart (the viewport settles it without depth, by counting the faces
                        // behind the cut in the stencil: `Cut::count`).
                        if inside && clipped && !pass.glass() {
                            z -= z.abs() * DEPTH_EPS as f32;
                        }
                        let i = (y - first_row) * sw + x;
                        let hid = clipped && hidden(at, &scene.clip, skip, slack);
                        if !pass.glass()
                            && clipped
                            && sm.closed
                            && let Some(span) = kept_span(at, ray(at), &scene.clip, skip, slack).filter(|s| s.past_entry(perspective))
                        {
                            if let Some(n) = count.get_mut(i) {
                                if scoped && *n == 0 && hole.get(i).is_some_and(Option::is_none) {
                                    touched.push(i);
                                }
                                *n += if inside { 1 } else { -1 };
                            }
                            if let Some(h) = hole.get_mut(i).filter(|h| inside && h.is_none_or(|(d, ..)| z < d)) {
                                let cz = cut_at(at, skip).and_then(|(cz, _)| cz).map_or(z, |cz| cz.min(z));
                                *h = Some((z, base, span.by.unwrap_or(0), cz, (tint, turned)));
                                if !DRAW && let Some(tile) = coverage.as_deref_mut() {
                                    tile.cut(i, mesh_index);
                                }
                            }
                        }
                        if hid {
                            continue;
                        }
                        // A see-through body in the solid pass only counts and offers its cut
                        // face (above); the cap is drawn after the pass, where the count says so.
                        if !pass.glass() && (sm.glass() || (scoped && clipped && sm.closed && inside)) {
                            continue;
                        }
                        // Where the cut lies inside a body, the cap hides all the section keeps
                        // on that view ray: an open body there (a sheet inside a cut solid) is
                        // not drawn, from either side (#4258).
                        if !sm.closed && !pass.glass() && count.get(i).is_some_and(|n| *n > 0) {
                            continue;
                        }
                        if c.depth.get(i).is_some_and(|d| z < *d) {
                            // A see-through body is blended over what is already drawn and
                            // leaves the depth buffer alone, so bodies inside it stay visible
                            // and the lines' depth test still answers for the solids.
                            if !pass.glass() {
                                if let Some(d) = c.depth.get_mut(i) {
                                    *d = z;
                                }
                                if let Some(s) = slope.get_mut(i) {
                                    *s = tri_slope;
                                }
                            }
                            // The glass passes draw no cut face: a see-through body's was drawn
                            // in the solid pass. An open body has none: its back face is its
                            // other side, lit as it is without a section (the viewport's
                            // `fs_solid_open`).
                            let cut = !pass.glass() && sm.closed && clipped && inside;
                            let exit = if cut { cut_at(at, skip) } else { None };
                            if let Some(d) = cap_depth.get_mut(i).filter(|_| !pass.glass()) {
                                *d = exit.and_then(|(cz, _)| cz).map_or(f32::INFINITY, |c| c.min(z));
                            }
                            if !DRAW {
                                if let Some(tile) = coverage.as_deref_mut() {
                                    tile.sample(i, mesh_index, pass.glass());
                                }
                                continue;
                            }
                            let n = (ns[0] * p0 + ns[1] * p1 + ns[2] * p2).normalized().unwrap_or(Vec3::Z);
                            if cut {
                                c.put(x, y, cap_color(x, y, base, exit.map_or(0, |(_, k)| k), (tint, turned)), 1.0);
                                continue;
                            }
                            let mut col = light.shade(n, base);
                            let ndv = n.dot(view_dir).abs();
                            if curved && ndv < 0.14 {
                                let a = 1.0 - ndv / 0.14;
                                for (k, e) in col.iter_mut().zip([0.07, 0.08, 0.10]) {
                                    *k = *k * (1.0 - a) + e * a;
                                }
                            }
                            c.put(x, y, col, alpha);
                        }
                    }
                }
            }
            // A different body may lie in front of this cap, or between the cap and its back
            // face. Test the cut itself against the depth buffer and reset this body's count.
            for i in touched.drain(..) {
                let (Some(n), Some(h)) = (count.get_mut(i), hole.get_mut(i)) else { continue };
                let inside = std::mem::take(n) > 0;
                let Some((_, base, k, cz, part)) = h.take() else { continue };
                let Some(depth) = c.depth.get_mut(i).filter(|d| inside && cz < **d) else { continue };
                *depth = cz;
                if DRAW {
                    c.put(i % sw, i / sw, cap_color(i % sw, i / sw, base, k, part), 1.0);
                    if let Some(s) = slope.get_mut(i) {
                        *s = cap_slope;
                    }
                } else if let Some(tile) = coverage.as_deref_mut() {
                    tile.show_cut(i);
                }
            }
            if !DRAW
                && pass.glass()
                && let Some(tile) = coverage.as_deref_mut()
            {
                tile.finish_glass(mesh_index);
            }
        }
        if pass == Pass::Solid && !scoped {
            // The cap wherever the cut lies inside a body: it hides all the section keeps there.
            for (i, h) in hole.iter().enumerate() {
                let (Some((z, base, k, cz, part)), Some(n)) = (h, count.get(i)) else { continue };
                if *n <= 0 {
                    continue;
                }
                if DRAW {
                    let (x, y) = (i % sw, i / sw);
                    c.put(x, y, cap_color(x, y, *base, *k, *part), 1.0);
                }
                if !DRAW && let Some(tile) = coverage.as_deref_mut() {
                    tile.show_cut(i);
                }
                if let Some(d) = c.depth.get_mut(i) {
                    *d = *z;
                }
                if let Some(d) = cap_depth.get_mut(i) {
                    *d = *cz;
                }
            }
            for (i, (&cz, d)) in cap_depth.iter().zip(c.depth.iter_mut()).enumerate() {
                if cz.is_finite() {
                    *d = cz;
                    if let Some(s) = slope.get_mut(i) {
                        *s = s.max(cap_slope);
                    }
                }
            }
        }
        if pass == Pass::Solid {
            if !DRAW && let Some(tile) = coverage.as_deref_mut() {
                tile.finish_opaque();
            }
            // The grid lies under everything: over the solids' depths, and before the
            // see-through faces are blended over it.
            if DRAW {
                for l in &scene.grid {
                    stroke(&mut c, &slope, l, &[], 0);
                }
            }
        }
    }
    if !DRAW {
        return c;
    }
    // The section cuts the model's lines, not the grid (as in the viewport).
    for (i, l) in scene.lines.iter().enumerate() {
        stroke(&mut c, &slope, l, &scene.clip, scene.line_clip_skip.get(i).copied().unwrap_or_default());
    }
    // Downsample.
    let mut out = Canvas::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let i = ((y * SS + sy) * sw + x * SS + sx) * 4;
                    for (k, a) in acc.iter_mut().enumerate() {
                        *a += c.rgba.get(i + k).copied().unwrap_or(0) as u32;
                    }
                }
            }
            let o = (y * w + x) * 4;
            for (k, a) in acc.iter().enumerate() {
                if let Some(v) = out.rgba.get_mut(o + k) {
                    *v = (*a / (SS * SS) as u32) as u8;
                }
            }
        }
    }
    out
}

/// One edge of a screen triangle, for the coverage test: a sample lies inside the triangle when
/// it lies on the inner side of all three. A sample exactly on an edge two triangles share
/// counts for one of them alone (half-open, as a GPU's fill rule does): the side is worked out
/// from the edge's endpoints taken in a fixed order, so both triangles get the same value, and
/// the edge belongs to the triangle on a fixed side of it. Counted for both, the faces in front
/// of and behind a point of a closed body would not cancel in the section's count where they
/// are split along different diagonals, and the count would say the cut lies inside the body
/// (raised in review by CodeRabbit on #27708).
#[derive(Clone, Copy)]
struct Edge {
    p: [f64; 2],
    d: [f64; 2],
    /// +1 or -1: the sign of the inner side.
    inward: f64,
    /// A sample on the edge counts for this triangle.
    owns: bool,
}

impl Edge {
    /// The edge `u`–`v` of the triangle whose third corner is `o`.
    fn new(u: [f64; 2], v: [f64; 2], o: [f64; 2]) -> Edge {
        let (p, q) = if (u[0], u[1]) < (v[0], v[1]) { (u, v) } else { (v, u) };
        let d = [q[0] - p[0], q[1] - p[1]];
        let mut e = Edge { p, d, inward: 1.0, owns: false };
        e.inward = if e.side(o) < 0.0 { -1.0 } else { 1.0 };
        // The inner normal: the triangle on the other side of the edge has the opposite one,
        // so exactly one of the two owns it.
        let n = [-d[1] * e.inward, d[0] * e.inward];
        e.owns = n[0] > 0.0 || (n[0] == 0.0 && n[1] > 0.0);
        e
    }

    fn side(&self, s: [f64; 2]) -> f64 {
        self.d[0] * (s[1] - self.p[1]) - self.d[1] * (s[0] - self.p[0])
    }

    fn covers(&self, s: [f64; 2]) -> bool {
        let e = self.side(s) * self.inward;
        e > 0.0 || (e == 0.0 && self.owns)
    }
}

/// How far past a plane (relative to the scene's radius) a point may lie and still be kept, so
/// a face lying on a plane stays whole (the viewport's `clip_slack`).
const CLIP_SLACK: f64 = 1e-6;

/// Keep the original index of each plane for its hatch, even when earlier planes are skipped.
fn active_planes(clip: &[(Vec3, f64)], skip: u8) -> impl Iterator<Item = (usize, &(Vec3, f64))> {
    clip.iter().enumerate().filter(move |&(k, _)| k >= u8::BITS as usize || skip & (1 << k) == 0)
}

/// Whether the section hides `p`: it lies on the positive side (normal·p > d) of any plane, by
/// more than `slack`.
fn hidden(p: Vec3, clip: &[(Vec3, f64)], skip: u8, slack: f64) -> bool {
    active_planes(clip, skip).any(|(_, (n, d))| n.dot(p) > d + slack)
}

/// The stretch `lo < t < hi` of the ray `at + dir·t` the section keeps (inside every plane,
/// each moved `margin` to its hidden side), and the plane it comes in through (`by`).
#[derive(Clone, Copy, Debug)]
struct Span {
    lo: f64,
    hi: f64,
    by: Option<usize>,
}

impl Span {
    /// `at` lies past where the ray comes into the kept stretch, that point ahead of the eye
    /// (`at - dir` in a perspective view).
    fn past_entry(&self, perspective: bool) -> bool {
        self.by.is_some() && self.lo < 0.0 && self.lo < self.hi && (!perspective || self.lo > -1.0)
    }
}

/// [`Span`] of the ray `at + dir·t`; None when the section has no planes or the ray runs
/// alongside a plane on its hidden side.
fn kept_span(at: Vec3, dir: Vec3, clip: &[(Vec3, f64)], skip: u8, margin: f64) -> Option<Span> {
    if clip.is_empty() {
        return None;
    }
    let mut s = Span { lo: f64::NEG_INFINITY, hi: f64::INFINITY, by: None };
    for (k, (n, d)) in active_planes(clip, skip) {
        // n·(at + dir·t) <= d + margin: t·dn <= r.
        let (dn, r) = (n.dot(dir), d + margin - n.dot(at));
        if dn.abs() < 1e-12 {
            if r < 0.0 {
                return None;
            }
        } else if dn > 0.0 {
            s.hi = s.hi.min(r / dn);
        } else if r / dn > s.lo {
            (s.lo, s.by) = (r / dn, Some(k));
        }
    }
    Some(s)
}

/// The part of segment `p`–`q` the section keeps: what lies inside every plane (within
/// `slack`), one piece at most.
fn clip_segment<'a>(p: Vec3, q: Vec3, clip: impl IntoIterator<Item = &'a (Vec3, f64)>, slack: f64) -> Option<(Vec3, Vec3)> {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for (n, d) in clip {
        let (dp, dq) = (n.dot(p) - d - slack, n.dot(q) - d - slack);
        match (dp > 0.0, dq > 0.0) {
            (false, false) => {}
            (true, true) => return None,
            (true, false) => lo = lo.max(dp / (dp - dq)),
            (false, true) => hi = hi.min(dp / (dp - dq)),
        }
    }
    let at = |s: f64| p + (q - p) * s;
    (lo < hi).then(|| (at(lo), at(hi)))
}

/// Screen depth of the section plane `n·p = d` as `z = a·x + b·y + k` in canvas pixels (a plane
/// stays a plane under projection), set a hair behind the plane so the cut's own outline stays
/// drawn. None when the plane is seen edge-on or lies behind the eye.
fn cap_plane(cam: &Camera, n: Vec3, d: f64, radius: f64, project: &dyn Fn(Vec3) -> Option<[f64; 3]>) -> Option<[f64; 3]> {
    let margin = 1e-3 * (1.0 + radius);
    let o = cam.target - n * (n.dot(cam.target) - d - margin);
    let (u, v) = (n.any_perp(), n.cross(n.any_perp()));
    let s = radius * 0.1;
    let (p0, p1, p2) = (project(o)?, project(o + u * s)?, project(o + v * s)?);
    let (ax, ay, az) = (p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]);
    let (bx, by, bz) = (p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]);
    let det = ax * by - ay * bx;
    if det.abs() < 1e-9 {
        return None;
    }
    let a = (az * by - ay * bz) / det;
    let b = (ax * bz - az * bx) / det;
    let k = p0[2] - a * p0[0] - b * p0[1];
    [a, b, k].iter().all(|x| x.is_finite()).then_some([a, b, k])
}

/// Render to PNG bytes.
pub fn render_png(scene: &Scene, cam: &Camera, w: usize, h: usize) -> Option<Vec<u8>> {
    let c = render(scene, cam, w, h);
    png(c.w, c.h, c.rgba)
}

/// Render on a transparent background: the scene drawn over black and over white, and the
/// alpha recovered from the difference (exact for the anti-aliased edges).
pub fn render_transparent(scene: &Scene, cam: &Camera, w: usize, h: usize) -> Canvas {
    let black = render_full_canvas(scene, cam, w, h, (Rgb(0, 0, 0), Rgb(0, 0, 0)), None);
    let mut out = render_full_canvas(scene, cam, w, h, (Rgb(255, 255, 255), Rgb(255, 255, 255)), None);
    unblend(&mut out.rgba, &black.rgba);
    out
}

/// One picture drawn over white (`over_white`, made straight RGBA in place) and over black, with
/// the alpha recovered from the difference (exact for the anti-aliased edges).
pub fn unblend(over_white: &mut [u8], over_black: &[u8]) {
    for (o, b) in over_white.as_chunks_mut::<4>().0.iter_mut().zip(over_black.as_chunks::<4>().0) {
        // white - black = 255 (1 - alpha) in every channel; average them.
        let d: u32 = (0..3).map(|k| u32::from(o[k].saturating_sub(b[k]))).sum();
        let a = 255.0 - d as f64 / 3.0;
        for k in 0..3 {
            o[k] = if a > 0.5 { (f64::from(b[k]) * 255.0 / a).round().clamp(0.0, 255.0) as u8 } else { 0 };
        }
        o[3] = a.round().clamp(0.0, 255.0) as u8;
    }
}

/// A picture as the GPU draws it: [`render`], or for a scene with no backdrop
/// ([`Scene::transparent`]) [`render_transparent`] with its colours premultiplied by their alpha,
/// as a GPU picture drawn over transparent black comes back.
pub fn render_picture(scene: &Scene, cam: &Camera, w: usize, h: usize) -> Canvas {
    if !scene.transparent {
        return render(scene, cam, w, h);
    }
    let mut canvas = render_transparent(scene, cam, w, h);
    for px in canvas.rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        for v in &mut px[..3] {
            *v = ((u32::from(*v) * a + 127) / 255) as u8;
        }
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StandardView;
    use crate::scene::{MAX_SECTION_PLANES, SECTION_HATCH_ANGLES, SceneLine, SceneMesh};
    use cad_mesh::Mesh;
    use std::sync::Arc;

    /// Lines are cut by the section in 3D: the kept piece ends on the plane.
    #[test]
    fn section_clips_lines_at_the_plane() {
        let clip = [(Vec3::X, 2.0)];
        let Some((p, q)) = clip_segment(Vec3::ZERO, Vec3::new(10.0, 4.0, 0.0), &clip, 0.0) else { panic!("one piece") };
        assert_eq!(p, Vec3::ZERO);
        assert!((q.x - 2.0).abs() < 1e-5 && (q.y - 0.8).abs() < 1e-5, "{q:?}");
        assert_eq!(clip_segment(Vec3::new(3.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), &clip, 0.0), None);
        assert!(clip_segment(Vec3::new(3.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), &[], 0.0).is_some());
        // Each plane hides its own side (x > 2 and x < -6 here): what is left is between them.
        let both = [(Vec3::X, 2.0), (-Vec3::X, 6.0)];
        let Some((a, b)) = clip_segment(Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 4.0, 0.0), &both, 0.0) else { panic!("one piece") };
        assert!((a.x + 6.0).abs() < 1e-9 && (b.x - 2.0).abs() < 1e-9, "{a:?} {b:?}");
        // A segment one plane hides whole is gone, whatever the other keeps.
        assert_eq!(clip_segment(Vec3::new(3.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0), &both, 0.0), None);
        // A segment lying on a plane stays, within the slack.
        let on = clip_segment(Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 5.0, 0.0), &both, 1e-9);
        assert_eq!(on, Some((Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 5.0, 0.0))));
    }

    #[test]
    fn renders_a_triangle() {
        let mesh = Mesh {
            positions: vec![Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 0.0, -10.0), Vec3::new(0.0, 0.0, 10.0)],
            normals: vec![Vec3::new(0.0, -1.0, 0.0); 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            edges: vec![],
            display_only_edges: false,
            seams: vec![],
            smooth_edges: vec![],
            tangent_edges: vec![],
            sharp_edges: vec![],
            edge_faces: vec![],
        };
        let scene = Scene {
            meshes: vec![SceneMesh::solid(Arc::new(mesh), Rgb(200, 30, 30))],
            lines: vec![],
            background: None,
            radius: 20.0,
            clip: Vec::new(),
            cap: None,
            ..Default::default()
        };
        let mut cam = Camera { distance: 50.0, ..Default::default() };
        cam.set_view(StandardView::Front);
        let c = render(&scene, &cam, 64, 64);
        let i = (32 * 64 + 32) * 4;
        assert!(c.rgba[i] > c.rgba[i + 1] + 50, "centre pixel is red: {:?}", &c.rgba[i..i + 4]);
        assert!(render_png(&scene, &cam, 16, 16).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
        // Hostile sizes are clamped.
        assert_eq!(render(&scene, &cam, 0, usize::MAX).w, 1);
        // With no backdrop: clear around the triangle, opaque on it.
        let t = render_transparent(&scene, &cam, 64, 64);
        assert_eq!(t.rgba[3], 0, "a corner is clear");
        assert_eq!(t.rgba[i + 3], 255, "the centre is opaque");
        assert!(t.rgba[i] > t.rgba[i + 1] + 50, "and red: {:?}", &t.rgba[i..i + 4]);
        // As a picture: the same, premultiplied (clear pixels are all zero); with a backdrop, `render`.
        let mut clear = scene;
        clear.transparent = true;
        let p = render_picture(&clear, &cam, 64, 64);
        assert_eq!(&p.rgba[..4], &[0, 0, 0, 0], "a clear corner is transparent black");
        assert_eq!(&p.rgba[i..i + 4], &t.rgba[i..i + 4], "an opaque pixel is unchanged");
        clear.transparent = false;
        assert_eq!(render_picture(&clear, &cam, 64, 64).rgba, render(&clear, &cam, 64, 64).rgba);
    }

    /// A middle colour (#9230) makes the background two bands: top → middle → bottom, the middle
    /// colour itself halfway down. A transparent picture has no background, middle colour or not.
    #[test]
    fn the_background_passes_through_its_middle_colour() {
        let (top, middle, bottom) = (Rgb(240, 0, 0), Rgb(0, 240, 0), Rgb(0, 0, 240));
        let scene = Scene { background: Some((top, bottom)), background_middle: Some(middle), radius: 10.0, ..Default::default() };
        let cam = Camera::default();
        let c = render(&scene, &cam, 4, 64);
        let px = |row: usize| -> [i32; 3] { std::array::from_fn(|k| i32::from(c.rgba[(row * 4 + 2) * 4 + k])) };
        let near = |row: usize, want: [i32; 3]| {
            let got = px(row);
            assert!((0..3).all(|k| (got[k] - want[k]).abs() <= 12), "row {row}: {got:?}, want about {want:?}");
        };
        near(0, [240, 0, 0]);
        near(16, [120, 120, 0]);
        near(32, [0, 240, 0]);
        near(48, [0, 120, 120]);
        near(63, [0, 0, 240]);

        let t = render_transparent(&scene, &cam, 4, 64);
        assert!(t.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 0), "no band shows through a transparent picture");
    }

    /// A square panel facing the front camera (which looks along +Y), 20 × 20 about the origin
    /// at `y`: nearer the eye the smaller `y` is.
    fn panel(y: f64) -> Mesh {
        let c = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)].map(|(x, z)| Vec3::new(x, y, z));
        Mesh {
            positions: c.to_vec(),
            normals: vec![Vec3::new(0.0, -1.0, 0.0); 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            tri_face: vec![0, 0],
            ..Default::default()
        }
    }

    /// A front panel over a back one, with a line between them, seen from the front.
    fn two_panels(front_opacity: f32) -> (Scene, Camera) {
        let glass = SceneMesh {
            mesh: Arc::new(panel(-5.0)),
            color: Rgb(255, 0, 0),
            face_colors: Vec::new(),
            finish: None,
            turns: Vec::new(),
            opacity: front_opacity,
            shown: 1.0,
            closed: true,
            hatch: Default::default(),
            values: None,
            motion_slot: 0,
        };
        let scene = Scene {
            meshes: vec![SceneMesh::solid(Arc::new(panel(5.0)), Rgb(0, 255, 0)), glass],
            lines: vec![SceneLine {
                points: vec![Vec3::new(-8.0, 2.0, 0.0), Vec3::new(8.0, 2.0, 0.0)],
                color: Rgb(0, 0, 255),
                alpha: 1.0,
                width: 1.4,
                on_top: false,
                motion_slot: 0,
                sides: None,
            }],
            radius: 40.0,
            ..Default::default()
        };
        let mut cam = Camera { distance: 60.0, ..Default::default() };
        cam.set_view(StandardView::Front);
        (scene, cam)
    }

    /// The grid lies under the model: a see-through face in front of a grid line is blended over
    /// it. The line was drawn last, at full strength on top of the glass.
    #[test]
    fn the_grid_shows_through_a_see_through_face_not_over_it() {
        let (mut scene, cam) = two_panels(0.4);
        scene.meshes.remove(0);
        scene.grid = std::mem::take(&mut scene.lines);
        for line in &mut scene.grid {
            line.width = 6.0;
        }
        let with_glass = render(&scene, &cam, 96, 96);
        let p = Vec3::new(0.0, 2.0, 0.0);
        let [r, _, b] = pixel_at(&with_glass, &cam, p);
        assert!(r > 60 && b > 60 && b < 220, "red glass over a blue line: {r}, {b}");
    }

    /// The section cuts the model's lines but not the grid, as the viewport draws them.
    #[test]
    fn a_section_leaves_the_grid_whole() {
        let line = |y: f64| SceneLine {
            points: vec![Vec3::new(-8.0, y, 4.0), Vec3::new(8.0, y, 4.0)],
            color: Rgb(0, 0, 255),
            alpha: 1.0,
            width: 1.4,
            on_top: false,
            motion_slot: 0,
            sides: None,
        };
        let mut cam = Camera { distance: 50.0, ..Default::default() };
        cam.set_view(StandardView::Front);
        let blue = |sc: &Scene| render(sc, &cam, 64, 64).rgba.chunks(4).filter(|p| p[2] > 200 && p[0] < 100).count();
        let clip = vec![(Vec3::Z, 0.0)];
        let grid = Scene { grid: vec![line(0.0)], radius: 30.0, clip: clip.clone(), ..Default::default() };
        let lines = Scene { lines: vec![line(0.0)], radius: 30.0, clip, ..Default::default() };
        assert!(blue(&grid) > 20, "the grid is cut");
        assert_eq!(blue(&lines), 0, "a model line past the plane is drawn");
    }

    /// A body the design draws see-through lets what is behind it show: the colour of the body
    /// behind it comes through, and so does a line between the two, which a solid body in front
    /// hides. This is what makes a picture of a cut's tool inside a translucent target readable.
    #[test]
    fn a_see_through_body_shows_what_is_inside_it() {
        let middle = |opacity: f32| {
            let (scene, cam) = two_panels(opacity);
            let c = render(&scene, &cam, 64, 64);
            // Inside both panels and clear of the line across the middle, so this pixel is
            // the two panels alone.
            let i = (24 * 64 + 24) * 4;
            [c.rgba[i], c.rgba[i + 1], c.rgba[i + 2]]
        };
        let behind = |opacity: f32| {
            let (scene, cam) = two_panels(opacity);
            render(&scene, &cam, 64, 64).rgba.chunks(4).filter(|p| p[2] > 150 && p[0] < 120 && p[1] < 120).count()
        };

        let solid = middle(1.0);
        assert!(solid[0] > 150 && solid[1] < 60, "a solid panel hides the one behind it: {solid:?}");
        assert_eq!(behind(1.0), 0, "a solid panel hides the line behind it");

        let glass = middle(0.35);
        assert!(glass[1] > solid[1] + 60, "the panel behind shows through: {glass:?} vs {solid:?}");
        assert!(glass[0] < solid[0], "the see-through panel itself is dimmer: {glass:?} vs {solid:?}");
        assert!(behind(0.35) > 20, "the line between the panels shows through the see-through one");

        // Opacity 0 still leaves a trace of the body rather than an invisible one, and the
        // picture changes all the way down.
        let faint = middle(0.0);
        assert!(faint[0] > 0 && faint[0] < glass[0], "opacity 0 is a trace, not nothing and not glass: {faint:?} vs {glass:?}");
    }

    #[test]
    fn mesh_visibility_counts_glass_and_what_shows_through_it() {
        let (mut scene, cam) = two_panels(1.0);
        let mut off_screen = panel(0.0);
        for p in &mut off_screen.positions {
            p.x += 1000.0;
        }
        scene.meshes.push(SceneMesh::sheet(Arc::new(off_screen), Rgb(0, 0, 0)));
        let solid = mesh_visibility(&scene, &cam, 64, 64).unwrap();
        assert_eq!(solid[0], MeshVisibility::default());
        assert!(solid[1].pixels > 100);
        assert_eq!(solid[1].anchor, Some([32, 32]));
        assert_eq!(solid[2], MeshVisibility::default());

        scene.meshes[1].opacity = 0.4;
        let glass = mesh_visibility(&scene, &cam, 64, 64).unwrap();
        assert_eq!(glass, [solid[1], solid[1], MeshVisibility::default()]);

        scene.meshes[1].shown = 0.0;
        let hidden = mesh_visibility(&scene, &cam, 64, 64).unwrap();
        assert_eq!(hidden, [solid[1], MeshVisibility::default(), MeshVisibility::default()]);
    }

    /// A sheet facing the front camera, turned back by `tilt` about X: the plane y = z·tan(tilt)
    /// over x in ±15, z in ±`h`.
    fn sheet(tilt: f64, h: f64) -> Mesh {
        let t = tilt.tan();
        let c = [(-15.0, -h), (15.0, -h), (15.0, h), (-15.0, h)].map(|(x, z)| Vec3::new(x, z * t, z));
        Mesh {
            positions: c.to_vec(),
            normals: vec![Vec3::new(0.0, -tilt.cos(), tilt.sin()); 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            tri_face: vec![0, 0],
            ..Default::default()
        }
    }

    /// A close front view: 40 mm high on 64 px (128 canvas px, 0.3125 mm each), of a design of
    /// radius `radius`.
    fn close_view(mesh: Mesh, lines: Vec<SceneLine>, radius: f64, fov: f64) -> (Scene, Camera) {
        let scene = Scene { meshes: vec![SceneMesh::solid(Arc::new(mesh), Rgb(160, 165, 175))], lines, radius, ..Default::default() };
        let mut cam = Camera { distance: if fov > 0.0 { 20.0 / (fov * 0.5).tan() } else { 50.0 }, fov, ..Default::default() };
        cam.set_view(StandardView::Front);
        (scene, cam)
    }

    fn red_pixels(scene: &Scene, cam: &Camera) -> usize {
        render(scene, cam, 64, 64).rgba.chunks(4).filter(|p| p[0] > 150 && p[1] < 100 && p[2] < 100).count()
    }

    /// #4214: a line that is not opaque is blended with what is under it: the grid fades out
    /// with the distance, and the fade reaches the picture.
    #[test]
    fn a_line_that_is_not_opaque_is_blended_with_what_is_under_it() {
        let line = |alpha: f32| SceneLine {
            points: vec![Vec3::new(-8.0, 2.0, 0.0), Vec3::new(8.0, 2.0, 0.0)],
            color: Rgb(0, 0, 255),
            alpha,
            width: 1.4,
            on_top: false,
            motion_slot: 0,
            sides: None,
        };
        let cam = Camera { distance: 50.0, fov: 0.0, ..Default::default() };
        // The blue of the line over the white background, at full strength and at half.
        let blue = |alpha: f32| {
            let scene = Scene { lines: vec![line(alpha)], radius: 30.0, ..Default::default() };
            let img = render(&scene, &cam, 64, 64);
            img.rgba.chunks(4).map(|p| p[2] as i32).max().unwrap_or(0)
        };
        let solid = blue(1.0);
        let half = blue(0.5);
        assert!(solid > 200, "the opaque line is blue: {solid}");
        assert!(half < solid && half > 100, "the half-opaque line is between the background and the line: {half} against {solid}");
    }

    /// An edge 1 mm behind a sheet is hidden in a close view of a large design. The old test
    /// allowed 2e-4 of the depth range, 2e-4 · (8 · 1200 + 2) = 1.92 mm here (orthographic; far
    /// more in perspective), so it was drawn on the sheet. Now the allowance is what the sheet's
    /// slope spans across the line's width: none facing the camera; tilted 45°, the edge lies
    /// 1 / cos 45° = 1.414 mm behind along the view, and the sheet's depth changes 0.3125 mm
    /// per pixel, at most 2 · 1.7 · 0.3125 = 1.06 mm over a 1.2 px line (1.7 px from its centre
    /// line to the edge of its anti-aliasing).
    #[test]
    fn edges_behind_a_thin_sheet_stay_hidden_in_close_views() {
        for fov in [0.0, 0.6] {
            for tilt in [0.0, 45f64.to_radians()] {
                // 1 mm behind the sheet, along its normal, across the middle.
                let back = Vec3::new(0.0, tilt.cos(), -tilt.sin());
                let edge = SceneLine {
                    points: vec![Vec3::new(-10.0, 0.0, 0.0) + back, Vec3::new(10.0, 0.0, 0.0) + back],
                    color: Rgb(255, 0, 0),
                    alpha: 1.0,
                    width: 1.2,
                    on_top: false,
                    motion_slot: 0,
                    sides: None,
                };
                let (mut scene, cam) = close_view(sheet(tilt, 12.0), vec![edge], 1200.0, fov);
                assert_eq!(red_pixels(&scene, &cam), 0, "fov {fov}, tilt {tilt}: the edge behind the sheet shows through it");
                scene.lines[0].on_top = true;
                assert!(red_pixels(&scene, &cam) > 20, "fov {fov}, tilt {tilt}: the edge is in the picture");
            }
        }
    }

    /// Edges lying on a face are drawn whole, however steep the face and whatever the design's
    /// size: the outline of a sheet turned 70° away from the camera (its depth changes
    /// tan 70° · 0.3125 = 0.86 mm per pixel) and a line across it draw exactly as they do
    /// drawn over everything.
    #[test]
    fn edges_on_a_steep_face_draw_whole() {
        let tilt = 70f64.to_radians();
        let on = |x: f64, z: f64| Vec3::new(x, z * tilt.tan(), z);
        let line =
            |points: Vec<Vec3>| SceneLine { points, color: Rgb(255, 0, 0), alpha: 1.0, width: 1.2, on_top: false, motion_slot: 0, sides: None };
        for fov in [0.0, 0.6] {
            for radius in [30.0, 1200.0] {
                let lines = vec![
                    line(vec![on(-15.0, -5.0), on(15.0, -5.0), on(15.0, 5.0), on(-15.0, 5.0), on(-15.0, -5.0)]),
                    line(vec![on(-10.0, 1.5), on(10.0, 1.5)]),
                ];
                let (mut scene, cam) = close_view(sheet(tilt, 5.0), lines, radius, fov);
                let drawn = red_pixels(&scene, &cam);
                for l in &mut scene.lines {
                    l.on_top = true;
                }
                let whole = red_pixels(&scene, &cam);
                assert!(whole > 100, "fov {fov}, radius {radius}: {whole} line pixels");
                assert_eq!(drawn, whole, "fov {fov}, radius {radius}: parts of the lines on the face are hidden");
            }
        }
    }

    /// A closed block from `lo` to `hi`, its faces wound outward.
    fn block(lo: Vec3, hi: Vec3) -> Mesh {
        let d = hi - lo;
        // Each face: a corner and two edges whose cross product points out.
        let faces = [
            (lo, Vec3::Z * d.z, Vec3::Y * d.y),
            (Vec3::new(hi.x, lo.y, lo.z), Vec3::Y * d.y, Vec3::Z * d.z),
            (lo, Vec3::X * d.x, Vec3::Z * d.z),
            (Vec3::new(lo.x, hi.y, lo.z), Vec3::Z * d.z, Vec3::X * d.x),
            (lo, Vec3::Y * d.y, Vec3::X * d.x),
            (Vec3::new(lo.x, lo.y, hi.z), Vec3::X * d.x, Vec3::Y * d.y),
        ];
        let mut m = Mesh::default();
        for (f, (o, a, b)) in faces.into_iter().enumerate() {
            let n = a.cross(b).normalized().unwrap_or(Vec3::Z);
            let k = m.positions.len() as u32;
            m.positions.extend([o, o + a, o + a + b, o + b]);
            m.normals.extend([n; 4]);
            m.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
            m.tri_face.extend([f as u32; 2]);
        }
        m
    }

    /// The screen angle (degrees from +x, counterclockwise, 0..180) the stripes of the
    /// `half`-pixel square about (`cx`, `cy`) of a `w`-wide picture run at: the direction along
    /// which the pixels keep their shade.
    fn hatch_angle(rgba: &[u8], w: usize, (cx, cy): (usize, usize), half: usize) -> f64 {
        let lum = |x: usize, y: usize| rgba.get((y * w + x) * 4..(y * w + x) * 4 + 3).map_or(0, |p| p.iter().map(|c| u32::from(*c)).sum::<u32>());
        let window = || (cy - half..cy + half).flat_map(move |y| (cx - half..cx + half).map(move |x| (x, y)));
        let (lo, hi) = window().map(|(x, y)| lum(x, y)).fold((u32::MAX, 0), |(a, b), l| (a.min(l), b.max(l)));
        let dark = |x: usize, y: usize| lum(x, y) * 2 < lo + hi;
        // Every step up to half the window, so a step that skips whole stripes does not pass.
        let mismatches = |deg: f64| {
            let (c, s) = (deg.to_radians().cos(), -deg.to_radians().sin());
            (1..=half / 2)
                .map(|r| {
                    let (dx, dy) = (c * r as f64, s * r as f64);
                    window()
                        .filter(|&(x, y)| {
                            let (u, v) = ((x as f64 + dx).round() as usize, (y as f64 + dy).round() as usize);
                            dark(x, y) != dark(u, v)
                        })
                        .count()
                })
                .sum::<usize>()
        };
        (0..180).map(f64::from).min_by_key(|d| mismatches(*d)).unwrap_or(f64::NAN)
    }

    /// Lines at `a` and `b` degrees run the same way, give or take `tol`.
    fn same_way(a: f64, b: f64, tol: f64) -> bool {
        let d = (a - b).rem_euclid(180.0);
        d.min(180.0 - d) <= tol
    }

    /// Each plane's cut faces are hatched at the angle for its place in the section, measured
    /// in the plane's own frame: a horizontal cut seen from above, as the first plane and then
    /// after other planes (which cut nothing away themselves) up to the last, shows its stripes
    /// at 45, 135, 30, 60, 120 and 150 degrees on screen, in an orthographic view and a
    /// perspective one. Given its hatch (`clip_hatch`), the plane alone keeps that angle.
    #[test]
    fn each_plane_of_a_section_hatches_at_its_own_angle() {
        for fov in [0.0f64, 0.5] {
            for (k, want) in SECTION_HATCH_ANGLES.iter().enumerate() {
                let mut clip = vec![(Vec3::X, 1e4); k];
                clip.push((Vec3::Z, 10.0));
                let body = SceneMesh::solid(Arc::new(block(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0))), Rgb(150, 160, 175));
                let scene = Scene { meshes: vec![body], radius: 40.0, clip, ..Default::default() };
                let mut cam = Camera { distance: if fov > 0.0 { 25.0 / (fov * 0.5).tan() } else { 50.0 }, fov, ..Default::default() };
                cam.set_view(StandardView::Top);
                let c = render(&scene, &cam, 160, 160);
                let got = hatch_angle(&c.rgba, c.w, (80, 80), 24);
                assert!(same_way(got, *want, 2.0), "fov {fov}, plane {k}: hatched at {got} degrees, not {want}");
                let alone = Scene { meshes: scene.meshes, radius: 40.0, clip: vec![(Vec3::Z, 10.0)], clip_hatch: vec![k], ..Default::default() };
                let c = render(&alone, &cam, 160, 160);
                let got = hatch_angle(&c.rgba, c.w, (80, 80), 24);
                assert!(same_way(got, *want, 2.0), "fov {fov}, hatch {k} alone: hatched at {got} degrees, not {want}");
            }
        }
    }

    /// The block of [`block`] 40 × 40 × 20 about the origin's column, standing on z = 0.
    fn cut_block(clip: Vec<(Vec3, f64)>) -> Scene {
        let body = SceneMesh::solid(Arc::new(block(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0))), Rgb(150, 160, 175));
        Scene { meshes: vec![body], radius: 40.0, clip, ..Default::default() }
    }

    #[test]
    fn scoped_sections_keep_the_hatch_of_the_remaining_plane() {
        let mut cam = Camera { distance: 120.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let mut scoped = cut_block(vec![(Vec3::X, 0.0), (Vec3::Z, 10.0)]);
        scoped.mesh_clip_skip = vec![1];
        let mut alone = cut_block(vec![(Vec3::Z, 10.0)]);
        alone.clip_hatch = vec![1];
        for fov in [0.0, 0.5] {
            cam.fov = fov;
            let a = render(&scoped, &cam, 120, 120);
            let b = render(&alone, &cam, 120, 120);
            assert!(a.rgba == b.rgba, "the second plane keeps its full cap and its hatch at fov {fov}");
        }
    }

    #[test]
    fn scoped_sections_compare_cap_depths_and_leave_foreground_details_whole() {
        let mut cam = Camera { distance: 120.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let blue = Rgb(20, 40, 240);
        // The large block's back face is nearer, but the small block's cut is nearer.
        let mut scene = cut_block(vec![(Vec3::Z, 10.0), (Vec3::Z, 15.0)]);
        scene.meshes.push(SceneMesh::solid(Arc::new(block(Vec3::new(-8.0, -8.0, -5.0), Vec3::new(8.0, 8.0, 20.0))), blue));
        scene.mesh_clip_skip = vec![2, 1];
        scene.plain_cap = true;
        for _ in 0..2 {
            let image = render(&scene, &cam, 120, 120);
            assert_eq!(pixel_at(&image, &cam, Vec3::ZERO), [20, 40, 240]);
            assert_eq!(pixel_at(&image, &cam, Vec3::new(12.0, 0.0, 0.0)), [150, 160, 175]);
            scene.meshes.reverse();
            scene.mesh_clip_skip.reverse();
        }
        // A whole sheet and its edge are both in front of the cap.
        let mut sheet = panel(0.0);
        for p in &mut sheet.positions {
            *p = Vec3::new(p.x, p.z, 18.0);
        }
        scene.meshes.push(SceneMesh::sheet(Arc::new(sheet), Rgb(0, 230, 0)));
        scene.mesh_clip_skip.push(3);
        scene.lines.push(SceneLine {
            points: vec![Vec3::new(-10.0, 0.0, 18.0), Vec3::new(10.0, 0.0, 18.0)],
            color: Rgb(255, 0, 0),
            alpha: 1.0,
            width: 3.0,
            on_top: false,
            motion_slot: 0,
            sides: None,
        });
        scene.line_clip_skip.push(3);
        let image = render(&scene, &cam, 120, 120);
        assert_eq!(pixel_at(&image, &cam, Vec3::ZERO), [255, 0, 0]);
        let [r, g, b] = pixel_at(&image, &cam, Vec3::new(0.0, 5.0, 0.0));
        assert!(g > r && g > b);
        let coverage = mesh_visibility(&scene, &cam, 120, 120).unwrap();
        assert_eq!(coverage[1].pixels, 0);
        assert!(coverage[2].pixels > 0);
    }

    #[test]
    fn mesh_visibility_covers_section_caps_across_tiles() {
        let mut cam = Camera { distance: 120.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let mut scene = cut_block(vec![(Vec3::Z, 10.0)]);
        // The only visible surface is the cap of the glass body. The small body above the cut
        // plane must have no coverage. 400 × 400 requires multiple section tiles.
        scene.meshes[0].opacity = 0.4;
        scene.meshes.push(SceneMesh::solid(Arc::new(block(Vec3::new(-5.0, -5.0, 12.0), Vec3::new(5.0, 5.0, 16.0))), Rgb(0, 0, 0)));
        let result = mesh_visibility(&scene, &cam, 400, 400).unwrap();
        let rendered = render(&scene, &cam, 400, 400);
        let empty = render(&Scene::default(), &cam, 400, 400);
        let colored = rendered.rgba.as_chunks::<4>().0.iter().zip(empty.rgba.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
        assert_eq!(result[0].pixels, colored);
        assert!(colored > 100);
        assert_eq!(result[0].anchor, Some([200, 200]));
        assert_eq!(result[1], MeshVisibility::default());
    }

    #[test]
    fn a_section_cap_hides_glass_between_the_cut_and_the_back_face() {
        let mut cam = Camera { distance: 100.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let mut scene = cut_block(vec![(Vec3::Z, 10.0)]);
        let without_glass = render(&scene, &cam, 96, 96);
        let glass = Mesh {
            positions: [(-5.0, -5.0), (5.0, -5.0), (5.0, 5.0), (-5.0, 5.0)].map(|(x, y)| Vec3::new(x, y, 5.0)).to_vec(),
            normals: vec![Vec3::Z; 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            tri_face: vec![0, 0],
            ..Default::default()
        };
        scene.meshes.push(SceneMesh { opacity: 0.66, ..SceneMesh::sheet(Arc::new(glass), Rgb(15, 45, 240)) });

        let with_glass = render(&scene, &cam, 96, 96);
        assert_eq!(with_glass.rgba, without_glass.rgba);
        let visibility = mesh_visibility(&scene, &cam, 96, 96).unwrap();
        assert!(visibility[0].pixels > 0);
        assert_eq!(visibility[1], MeshVisibility::default());
    }

    /// A body inside the cut one, or overlapping it, lies behind the cut face: its faces showed
    /// through, being nearer than the cut body's far wall.
    #[test]
    fn a_section_cap_hides_a_body_inside_the_cut_one() {
        let mut cam = Camera { distance: 100.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let mut scene = cut_block(vec![(Vec3::Z, 10.0)]);
        // Plain caps are the body's own colour exactly; a lit face is not.
        scene.plain_cap = true;
        let inner = block(Vec3::new(-5.0, -5.0, 4.0), Vec3::new(5.0, 5.0, 8.0));
        scene.meshes.push(SceneMesh::solid(Arc::new(inner), Rgb(220, 40, 40)));
        let c = render(&scene, &cam, 96, 96);
        // The nearest far wall seen through the cut colours it, as in the viewport.
        assert_eq!(pixel_at(&c, &cam, Vec3::new(0.0, 0.0, 10.0)), [220, 40, 40], "over the inner body");
        assert_eq!(pixel_at(&c, &cam, Vec3::new(12.0, 12.0, 10.0)), [150, 160, 175], "beside it");
    }

    /// The pixel of `c` (`w` wide, rendered by `cam` for a scene of radius 40) showing `p`.
    fn pixel_at(c: &Canvas, cam: &Camera, p: Vec3) -> [u8; 3] {
        let Some((x, y, _)) = cam.to_screen(p, c.w as f64, c.h as f64, 40.0) else { return [0; 3] };
        let i = (y as usize * c.w + x as usize) * 4;
        c.rgba.get(i..i + 3).map_or([0; 3], |p| [p[0], p[1], p[2]])
    }

    /// The cap's warm tint (red over blue), unlike the grey-blue body and background, in its
    /// light and dark stripes alike.
    fn warm(p: [u8; 3]) -> bool {
        f64::from(p[0]) > f64::from(p[2]) * 1.1
    }

    /// Each plane cuts its own side away: two square planes leave one quarter of the block, three
    /// an eighth (its top cut by the third). Seen from above, only that quarter shows, under
    /// three planes in the cap colour.
    #[test]
    fn each_plane_of_a_section_cuts_its_own_side_away() {
        let mut cam = Camera { distance: 120.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let empty = render(&Scene { radius: 40.0, ..Default::default() }, &cam, 160, 160);
        let two = vec![(Vec3::X, 0.0), (-Vec3::Y, 0.0)];
        let mut three = two.clone();
        three.push((Vec3::Z, 10.0));
        for (clip, kept_top) in [(two, false), (three, true)] {
            let c = render(&cut_block(clip.clone()), &cam, 160, 160);
            for (x, y) in [(10.0, 10.0), (10.0, -10.0), (-10.0, -10.0)] {
                let p = Vec3::new(x, y, 20.0);
                assert_eq!(pixel_at(&c, &cam, p), pixel_at(&empty, &cam, p), "{clip:?}: ({x}, {y}) is cut away");
            }
            let kept = pixel_at(&c, &cam, Vec3::new(-10.0, 10.0, 20.0));
            assert_ne!(kept, pixel_at(&empty, &cam, Vec3::new(-10.0, 10.0, 20.0)), "{clip:?}: the kept quarter shows");
            assert_eq!(warm(kept), kept_top, "{clip:?}: the kept quarter's top {kept:?}");
        }
    }

    /// A cut face is whole where the material behind it reaches past another plane before its
    /// far wall (the view ray comes in through one plane and leaves through the other inside the
    /// body): every point of the first plane's cut shows the cap, with two planes and with three,
    /// orthographic and in perspective.
    #[test]
    fn a_cut_reaching_past_another_plane_is_capped_whole() {
        for fov in [0.0f64, 0.5] {
            let mut cam = Camera { distance: if fov > 0.0 { 60.0 / (fov * 0.5).tan() } else { 120.0 }, fov, ..Default::default() };
            cam = cam.looking_from(Vec3::new(1.0, 0.5, 0.7));
            let two = vec![(Vec3::X, 0.0), (-Vec3::Y, 0.0)];
            let mut three = two.clone();
            three.push((Vec3::Z, 14.0));
            for clip in [two, three] {
                let top = clip.get(2).map_or(20.0, |(_, d)| *d);
                let c = render(&cut_block(clip.clone()), &cam, 240, 240);
                for y in (2..19).step_by(2) {
                    for z in (2..top as i32 - 1).step_by(2) {
                        let p = Vec3::new(0.0, f64::from(y), f64::from(z));
                        assert!(warm(pixel_at(&c, &cam, p)), "fov {fov}, {} planes: no cap at {p:?}: {:?}", clip.len(), pixel_at(&c, &cam, p));
                    }
                }
                let above = Vec3::new(0.0, 10.0, top + 26.0);
                assert!(!warm(pixel_at(&c, &cam, above)), "fov {fov}, {} planes: a cap above the block", clip.len());
            }
        }
    }

    /// #20870: a see-through body's cut face is material, capped and hatched as a solid body's
    /// is: every point of the cut shows the cap, orthographic and in perspective, a horizontal
    /// cut seen from above shows its stripes at 45 degrees, and the walls the section keeps stay
    /// see-through (the background shows through them).
    #[test]
    fn a_see_through_body_is_capped_and_hatched_like_a_solid_one() {
        let body = |opacity: f32, clip: Vec<(Vec3, f64)>| Scene {
            meshes: vec![SceneMesh {
                opacity,
                ..SceneMesh::solid(Arc::new(block(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0))), Rgb(150, 160, 175))
            }],
            radius: 40.0,
            clip,
            ..Default::default()
        };
        for opacity in [0.66f32, 0.2] {
            for fov in [0.0f64, 0.5] {
                let mut cam = Camera { distance: if fov > 0.0 { 60.0 / (fov * 0.5).tan() } else { 120.0 }, fov, ..Default::default() };
                cam = cam.looking_from(Vec3::new(1.0, 0.5, 0.7));
                let c = render(&body(opacity, vec![(Vec3::X, 0.0)]), &cam, 240, 240);
                for y in (-18..19).step_by(4) {
                    for z in (2..19).step_by(4) {
                        let p = Vec3::new(0.0, f64::from(y), f64::from(z));
                        assert!(warm(pixel_at(&c, &cam, p)), "opacity {opacity}, fov {fov}: no cap at {p:?}: {:?}", pixel_at(&c, &cam, p));
                    }
                }
                // The kept top face, past the cut: blended over the background, so unlike the
                // same pixel of the solid body, and no cap shows through it (the view ray comes
                // into the body through the top, so the cut does not lie inside it there): it is
                // the uncut body's pixel.
                let solid = render(&body(1.0, vec![(Vec3::X, 0.0)]), &cam, 240, 240);
                let uncut = render(&body(opacity, Vec::new()), &cam, 240, 240);
                let top = Vec3::new(-10.0, 0.0, 20.0);
                assert_ne!(pixel_at(&c, &cam, top), pixel_at(&solid, &cam, top), "opacity {opacity}, fov {fov}: the kept top is see-through");
                assert_eq!(pixel_at(&c, &cam, top), pixel_at(&uncut, &cam, top), "opacity {opacity}, fov {fov}: a cap shows through the kept top");
            }
            let mut cam = Camera { distance: 50.0, ..Default::default() };
            cam.set_view(StandardView::Top);
            let c = render(&body(opacity, vec![(Vec3::Z, 10.0)]), &cam, 160, 160);
            let got = hatch_angle(&c.rgba, c.w, (80, 80), 24);
            assert!(same_way(got, 45.0, 2.0), "opacity {opacity}: hatched at {got} degrees, not 45");
        }
    }

    /// A see-through body a section does not cut (its planes all miss it) draws exactly as with
    /// no section: no cap behind its walls, orthographic and in perspective, with one plane and
    /// with two.
    #[test]
    fn a_see_through_body_the_section_misses_shows_no_cap() {
        let body = |clip: Vec<(Vec3, f64)>| Scene {
            meshes: vec![SceneMesh {
                opacity: 0.66,
                ..SceneMesh::solid(Arc::new(block(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0))), Rgb(150, 160, 175))
            }],
            radius: 40.0,
            clip,
            ..Default::default()
        };
        for fov in [0.0f64, 0.5] {
            let mut cam = Camera { distance: if fov > 0.0 { 60.0 / (fov * 0.5).tan() } else { 120.0 }, fov, ..Default::default() };
            cam = cam.looking_from(Vec3::new(1.0, 0.5, 0.7));
            let want = render(&body(Vec::new()), &cam, 240, 240);
            for clip in [vec![(Vec3::X, 1000.0)], vec![(Vec3::X, 1000.0), (Vec3::X, 10000.0)]] {
                let c = render(&body(clip.clone()), &cam, 240, 240);
                let differ = c.rgba.chunks(4).zip(want.rgba.chunks(4)).filter(|(a, b)| a != b).count();
                assert_eq!(differ, 0, "fov {fov}, {clip:?}: {differ} pixels differ from the body without a section");
            }
        }
    }

    /// A section that keeps a whole body changes nothing even where the faces in front of and
    /// behind a pixel are split along different diagonals (raised in review by CodeRabbit on
    /// #27708). Seen from the front, the box's front face is split along one diagonal and its
    /// back face along the other, both through sample centres: a sample on a diagonal lies on
    /// the edge two triangles share, and must count once in the section's count, or the count
    /// says the cut lies inside the body there. That painted a false cap along the diagonal of a
    /// see-through body, and on a solid one let it show through an open sheet in front of it,
    /// which the count takes to be inside the cap.
    #[test]
    fn a_body_the_section_keeps_whole_shows_no_cap_along_its_diagonals() {
        let mut m = block(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0));
        // The back face (the fourth, corners 12..16) split along its other diagonal.
        let k = 12;
        m.triangles[6] = [k + 1, k + 2, k + 3];
        m.triangles[7] = [k + 1, k + 3, k];
        let body = Arc::new(m);
        let mut sheet = Mesh::default();
        sheet.positions.extend([(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0), (-15.0, 15.0)].map(|(x, z)| Vec3::new(x, -15.0, z)));
        sheet.normals.extend([-Vec3::Y; 4]);
        sheet.triangles.extend([[0, 1, 2], [0, 2, 3]]);
        sheet.tri_face.extend([0u32; 2]);
        let sheet = Arc::new(sheet);
        // Orthographic, 20 mm across half the view: the box spans sample columns and rows 32 to
        // 96 of 128, so its diagonals pass through sample centres.
        let mut cam = Camera { distance: 50.0, ..Default::default() };
        cam.set_view(StandardView::Front);
        for opacity in [1.0f32, 0.66] {
            for with_sheet in [false, true] {
                let scene = |clip: Vec<(Vec3, f64)>| {
                    let mut meshes = vec![SceneMesh { opacity, ..SceneMesh::solid(body.clone(), Rgb(150, 160, 175)) }];
                    meshes.extend(with_sheet.then(|| SceneMesh::sheet(sheet.clone(), Rgb(40, 200, 60))));
                    Scene { meshes, radius: 20.0, clip, ..Default::default() }
                };
                let want = render(&scene(Vec::new()), &cam, 64, 64);
                let c = render(&scene(vec![(-Vec3::Y, 20.0)]), &cam, 64, 64);
                let differ = c.rgba.chunks(4).zip(want.rgba.chunks(4)).filter(|(a, b)| a != b).count();
                assert_eq!(differ, 0, "opacity {opacity}, sheet {with_sheet}: {differ} pixels differ from the body without a section");
            }
        }
    }

    /// An open sheet the section hides has no inside, so it shows no cap: alone, facing either
    /// way, and in front of a hidden block (whose far wall it would otherwise paint), with two
    /// planes, orthographic and in perspective. The picture is the one without the sheet.
    #[test]
    fn a_hidden_open_sheet_shows_no_cap() {
        let quad = |flip: bool| {
            let mut m = Mesh::default();
            m.positions.extend([
                Vec3::new(-30.0, -5.0, 0.0),
                Vec3::new(-12.0, -5.0, 0.0),
                Vec3::new(-12.0, -5.0, 20.0),
                Vec3::new(-30.0, -5.0, 20.0),
            ]);
            m.normals.extend([if flip { Vec3::Y } else { -Vec3::Y }; 4]);
            m.triangles.extend(if flip { [[0, 2, 1], [0, 3, 2]] } else { [[0, 1, 2], [0, 2, 3]] });
            m.tri_face.extend([0u32; 2]);
            m
        };
        let behind = || SceneMesh::solid(Arc::new(block(Vec3::new(-40.0, -30.0, 0.0), Vec3::new(-25.0, -20.0, 20.0))), Rgb(150, 160, 175));
        let clip = vec![(Vec3::X, 0.0), (-Vec3::Y, 0.0)];
        for fov in [0.0f64, 0.5] {
            let mut cam = Camera { distance: if fov > 0.0 { 60.0 / (fov * 0.5).tan() } else { 120.0 }, fov, ..Default::default() };
            cam = cam.looking_from(Vec3::new(1.0, 0.5, 0.7));
            for with_block in [false, true] {
                let without =
                    Scene { meshes: if with_block { vec![behind()] } else { Vec::new() }, radius: 40.0, clip: clip.clone(), ..Default::default() };
                let want = render(&without, &cam, 240, 240);
                for flip in [false, true] {
                    let mut meshes = vec![SceneMesh::sheet(Arc::new(quad(flip)), Rgb(150, 160, 175))];
                    meshes.extend(with_block.then(behind));
                    let c = render(&Scene { meshes, radius: 40.0, clip: clip.clone(), ..Default::default() }, &cam, 240, 240);
                    let differ = c.rgba.chunks(4).zip(want.rgba.chunks(4)).filter(|(a, b)| a != b).count();
                    assert_eq!(differ, 0, "fov {fov}, flipped {flip}, block {with_block}: the hidden sheet changes {differ} pixels");
                }
            }
        }
    }

    /// #4258: a sheet inside a cut solid is hidden by the cap from either side, as the cap is
    /// opaque; it used to paint the cap in its own colour where its back faced the eye. A kept
    /// sheet alone is lit from either side, never hatched: it has no inside to cut.
    #[test]
    fn a_sheet_inside_a_cut_solid_hides_under_the_cap() {
        let sheet = |flip: bool| {
            let mut m = Mesh::default();
            m.positions.extend([Vec3::new(-15.0, 0.0, 5.0), Vec3::new(15.0, 0.0, 5.0), Vec3::new(15.0, 0.0, 15.0), Vec3::new(-15.0, 0.0, 15.0)]);
            m.normals.extend([if flip { Vec3::Y } else { -Vec3::Y }; 4]);
            m.triangles.extend(if flip { [[0, 2, 1], [0, 3, 2]] } else { [[0, 1, 2], [0, 2, 3]] });
            m.tri_face.extend([0u32; 2]);
            SceneMesh::sheet(Arc::new(m), Rgb(40, 200, 60))
        };
        let solid = || SceneMesh::solid(Arc::new(block(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0))), Rgb(150, 160, 175));
        let clip = vec![(Vec3::X, 0.0)];
        let green = |c: &Canvas| c.rgba.chunks(4).filter(|p| p[1] > p[0].saturating_add(40) && p[1] > p[2].saturating_add(40)).count();
        let hatched = |c: &Canvas| c.rgba.chunks(4).filter(|p| warm([p[0], p[1], p[2]])).count();
        for fov in [0.0f64, 0.5] {
            // From both sides of the sheet, looking at the cut face.
            for from in [Vec3::new(1.0, 0.5, 0.7), Vec3::new(1.0, -0.5, 0.7)] {
                let mut cam = Camera { distance: if fov > 0.0 { 60.0 / (fov * 0.5).tan() } else { 120.0 }, fov, ..Default::default() };
                cam = cam.looking_from(from);
                let want = render(&Scene { meshes: vec![solid()], radius: 40.0, clip: clip.clone(), ..Default::default() }, &cam, 240, 240);
                // The sheet's kept half, 15 x 10 mm facing Y, as the picture shows it: 355 pixels
                // orthographic, 227 in perspective (measured at the target, within a tenth).
                let px_per_mm = 120.0 / cam.half_height();
                let kept = 15.0 * 10.0 * cam.back().y.abs() * px_per_mm * px_per_mm;
                for flip in [false, true] {
                    let scene = Scene { meshes: vec![sheet(flip), solid()], radius: 40.0, clip: clip.clone(), ..Default::default() };
                    let c = render(&scene, &cam, 240, 240);
                    let differ = c.rgba.chunks(4).zip(want.rgba.chunks(4)).filter(|(a, b)| a != b).count();
                    assert_eq!(differ, 0, "fov {fov}, from {from:?}, flipped {flip}: the sheet shows through the cap in {differ} pixels");
                    let alone = render(&Scene { meshes: vec![sheet(flip)], radius: 40.0, clip: clip.clone(), ..Default::default() }, &cam, 240, 240);
                    let (lit, cap) = (green(&alone), hatched(&alone));
                    assert!(
                        (lit as f64 - kept).abs() < 0.1 * kept && cap == 0,
                        "fov {fov}, from {from:?}, flipped {flip}: the kept sheet alone: {lit} of {kept:.0} lit, {cap} hatched pixels"
                    );
                }
            }
        }
    }

    /// A single plane hatches as it always has: seen face on, the stripes `(x + y) / 9` of old,
    /// at 45 degrees, and the hatch on hostile planes stays finite.
    #[test]
    fn a_single_plane_hatches_at_45_degrees_as_before() {
        let mut cam = Camera { distance: 50.0, ..Default::default() };
        cam.set_view(StandardView::Top);
        let vp = cam.view_proj(1.5, 40.0);
        let s = crate::section_hatch(&vp, Vec3::Z, 0, 300.0, 200.0);
        assert!((s[0] - 1.0 / 9.0).abs() < 1e-6 && (s[1] - 1.0 / 9.0).abs() < 1e-6, "{s:?}");
        cam.set_view(StandardView::Front);
        let vp = cam.view_proj(1.5, 40.0);
        let s = crate::section_hatch(&vp, -Vec3::Y, 0, 300.0, 200.0);
        assert!((s[0] - 1.0 / 9.0).abs() < 1e-6 && (s[1] - 1.0 / 9.0).abs() < 1e-6, "a front cut: {s:?}");
        for n in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0), Vec3::new(1e300, -1e300, 0.0), cam.back()] {
            let s = crate::section_hatch(&vp, n, 7, 300.0, 200.0);
            assert!(s.iter().all(|c| c.is_finite()), "{n:?}: {s:?}");
        }
    }

    /// A plane's frame depends on the plane alone: square, in the plane, upright on a wall and
    /// along X on a floor, so the hatch keeps its direction on the cut as the camera moves.
    #[test]
    fn a_section_plane_has_its_own_upright_frame() {
        for n in [Vec3::X, -Vec3::Y, Vec3::new(1.0, 1.0, 0.5), Vec3::Z, -Vec3::Z, Vec3::new(0.1, 0.2, 0.97)] {
            let n = n.normalized().unwrap_or(Vec3::Z);
            let (u, v) = crate::section_plane_frame(n);
            assert!(u.dot(n).abs() < 1e-12 && v.dot(n).abs() < 1e-12 && u.dot(v).abs() < 1e-12, "{n:?}: {u:?} {v:?}");
            assert!((u.len() - 1.0).abs() < 1e-12 && (v.len() - 1.0).abs() < 1e-12 && (u.cross(v) - n).len() < 1e-12, "{n:?}");
            for k in 0..MAX_SECTION_PLANES {
                assert!(crate::section_hatch_line(n, k).dot(n).abs() < 1e-12, "{n:?} {k}: the hatch lies in the plane");
            }
        }
        let (u, v) = crate::section_plane_frame(Vec3::X);
        assert!((u - Vec3::Y).len() < 1e-12 && (v - Vec3::Z).len() < 1e-12, "a wall's frame: {u:?} {v:?}");
        let (u, v) = crate::section_plane_frame(Vec3::Z);
        assert!((u - Vec3::X).len() < 1e-12 && (v - Vec3::Y).len() < 1e-12, "a floor's frame: {u:?} {v:?}");
    }
}
