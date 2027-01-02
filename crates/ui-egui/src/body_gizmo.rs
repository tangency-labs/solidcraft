//! The custom view gizmo: the body chosen in [`crate::view_gizmo`] drawn in place of the signed
//! axes, each face shaded by how squarely it meets the eye. Its texture is the theme's navigator
//! face and border colours, the hovered face in the hover colour and accent (themed), or the
//! body's own appearance with the view's edge colour, the hovered face lit as the view lights a
//! face under the pointer (modeled); orbit and roll arrows and a Home button go around it when
//! the `navigator_arrows` and `navigator_home` preferences say so. While the Custom View Navigator
//! panel is open it shows the panel's choices.
//! A click on a face looks straight at it; a drag orbits. While Shift is held over it the body is
//! drawn as if of glass, from the inside: the faces turned away from the eye show, light up and
//! take the click instead, so every face, edge strip and corner can be reached from any side.
//!
//! A concave body cannot be drawn back to front as a box's six faces are, so the faces go
//! through a small depth-buffered raster (drawn on the CPU, shown as a texture): hidden faces
//! stay hidden and each sample knows its triangle, so hover and click name the face actually
//! seen. Edges stay crisp vector lines, cut where the raster says something nearer covers them.
use super::*;
use crate::prefs::NavigatorTexture;
use crate::view_gizmo::Shape;
use cad_geom::det::DetMath;
use cad_geom::view_orientation::ViewSide;
use solidcraft_engine::geom::Mesh;
use std::sync::{Arc, Mutex};

/// The body's bounding sphere, in the navigator's design units: the navigator's own (half
/// side 40, so its corners lie 40√3 from the centre).
const RADIUS: f32 = 69.28;
/// Samples per pixel along each side: smooth silhouettes.
const SS: usize = 2;
/// Largest raster side in pixels (a guard against hostile UI scales).
const MAX_PIXELS: usize = 512;
/// No triangle.
const NONE: u32 = u32::MAX;

/// Centre, radius (points) of the disc the body fills, and the navigator's design scale.
fn disc(app: &SolveApp, rect: Rect) -> (Pos2, f32, f32) {
    let scale = axis_rect(app, rect).width() / navigator_controls::DESIGN_SIZE;
    (axis_center(app, rect), scale * RADIUS, scale)
}

/// A press anywhere on the body's disc orbits, as a press on the axes does.
pub(super) fn drag_origin(app: &SolveApp, rect: Rect, p: Pos2) -> bool {
    let (c, r, _) = disc(app, rect);
    c.distance(p) <= r
}

/// The orthographic view of a body along a camera, its bounding sphere filling `side` samples.
struct View {
    centre: Vec3,
    radius: f64,
    half: f64,
    k: f64,
    /// The picture's x and y (up).
    across: (Vec3, Vec3),
    /// Which side of the body is drawn.
    shown: ViewSide,
}

impl View {
    fn new(mesh: &Mesh, cam: &Camera, side: usize, far: bool) -> Option<View> {
        let bounds = mesh.bounds();
        if bounds.is_empty() || !cam.is_valid() {
            return None;
        }
        let radius = (bounds.diagonal() * 0.5).max(1e-9);
        let half = side as f64 * 0.5;
        let (right, up, back) = cam.basis();
        Some(View { centre: bounds.center(), radius, half, k: (half - 1.0).max(0.5) / radius, across: (right, up), shown: ViewSide::new(back, far) })
    }
    /// Sample x and y (y down) and depth toward the side drawn: the greater hides the less.
    fn project(&self, v: Vec3) -> (f64, f64, f64) {
        let (r, u) = self.across;
        let d = v - self.centre;
        (self.half + d.dot(r) * self.k, self.half - d.dot(u) * self.k, self.shown.depth(d))
    }
}

/// A visible piece of an edge: the edge's index and its ends, in samples.
type EdgePiece = (usize, [f64; 2], [f64; 2]);

/// The body seen along the camera: per sample, the nearest triangle, its depth and its shade;
/// and the visible pieces of the body's edges.
struct Raster {
    /// Samples per side.
    side: usize,
    depth: Vec<f64>,
    /// Triangle index per sample ([`NONE`]: empty).
    tri: Vec<u32>,
    shade: Vec<f32>,
    /// Visible edge pieces: the edge's index and its ends, in samples.
    edges: Vec<EdgePiece>,
}

impl Raster {
    /// The triangle seen at sample (`x`, `y`).
    fn at(&self, x: usize, y: usize) -> Option<usize> {
        if x >= self.side || y >= self.side {
            return None;
        }
        self.tri.get(y * self.side + x).filter(|t| **t != NONE).map(|t| *t as usize)
    }
    /// Nothing nearer than depth `z` at sample (`x`, `y`), within `bias`.
    fn clear(&self, x: f64, y: f64, z: f64, bias: f64) -> bool {
        let limit = (self.side - 1) as f64;
        let (x, y) = (x.floor().clamp(0.0, limit), y.floor().clamp(0.0, limit));
        self.depth.get(y as usize * self.side + x as usize).is_none_or(|d| z + bias >= *d)
    }
}

/// Orthographic view of `mesh` along `cam`, its bounding sphere filling `side` samples; with `far`
/// the side turned away from the eye, seen through the body.
fn raster(mesh: &Mesh, cam: &Camera, side: usize, far: bool) -> Raster {
    let side = side.clamp(1, MAX_PIXELS * SS);
    let n = side * side;
    let mut out = Raster { side, depth: vec![f64::NEG_INFINITY; n], tri: vec![NONE; n], shade: vec![0.0; n], edges: Vec::new() };
    let Some(view) = View::new(mesh, cam, side, far) else { return out };
    // The face shading: a face square to the eye is the full face colour, an edge-on one 72 %.
    let shade = |n: Vec3| 0.72 + 0.28 * view.shown.squareness(n) as f32;
    let limit = (side - 1) as f64;
    for (i, t) in mesh.triangles.iter().enumerate() {
        let Some(p) = mesh.tri(t) else { continue };
        let Some(normal) = (p[1] - p[0]).cross(p[2] - p[0]).normalized() else { continue };
        // A closed body shows only the triangles facing the eye (its far side only the others).
        if view.shown.squareness(normal) <= 0.0 {
            continue;
        }
        let lit: [f32; 3] = std::array::from_fn(|j| {
            shade(t.get(j).and_then(|v| mesh.normals.get(*v as usize)).copied().filter(|v| v.dot(normal) > 0.0).unwrap_or(normal))
        });
        let [a, b, c] = p.map(|v| view.project(v));
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if !area.is_finite() || area.abs() < 1e-12 {
            continue;
        }
        let x0 = a.0.min(b.0).min(c.0).floor().clamp(0.0, limit) as usize;
        let x1 = a.0.max(b.0).max(c.0).ceil().clamp(0.0, limit) as usize;
        let y0 = a.1.min(b.1).min(c.1).floor().clamp(0.0, limit) as usize;
        let y1 = a.1.max(b.1).max(c.1).ceil().clamp(0.0, limit) as usize;
        let edge = |p: (f64, f64, f64), q: (f64, f64, f64), x: f64, y: f64| ((q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0)) / area;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (sx, sy) = (x as f64 + 0.5, y as f64 + 0.5);
                let (w0, w1, w2) = (edge(b, c, sx, sy), edge(c, a, sx, sy), edge(a, b, sx, sy));
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a.2 + w1 * b.2 + w2 * c.2;
                let s = y * side + x;
                if out.depth.get(s).is_some_and(|d| z > *d) {
                    out.depth[s] = z;
                    out.tri[s] = u32::try_from(i).unwrap_or(NONE);
                    out.shade[s] = w0 as f32 * lit[0] + w1 as f32 * lit[1] + w2 as f32 * lit[2];
                }
            }
        }
    }
    out.edges = visible_edges(mesh, &view, &out);
    out
}

/// The pieces of the body's edges nothing nearer covers, stepping one sample at a time. A piece
/// is kept only when the stretch of the edge seen with it (across the edge's segments) is at least
/// two samples long: shorter is a sliver where a hidden edge meets the silhouette.
fn visible_edges(mesh: &Mesh, view: &View, r: &Raster) -> Vec<EdgePiece> {
    let bias = view.radius * 0.02;
    let mut out = Vec::new();
    for (e, line) in mesh.edges.iter().enumerate() {
        // The stretch seen so far: its pieces and their length.
        let mut stretch: (Vec<EdgePiece>, f64) = (Vec::new(), 0.0);
        let mut end_stretch = |stretch: &mut (Vec<EdgePiece>, f64)| {
            let (pieces, length) = std::mem::take(stretch);
            if length >= 2.0 {
                out.extend(pieces);
            }
        };
        for w in line.windows(2) {
            let (p, q) = (view.project(w[0]), view.project(w[1]));
            let steps = (q.0 - p.0).abs().max((q.1 - p.1).abs()).ceil();
            if !steps.is_finite() {
                continue;
            }
            let steps = (steps as usize).clamp(1, 4 * r.side);
            let at = |s: usize| {
                let f = s as f64 / steps as f64;
                (p.0 + (q.0 - p.0) * f, p.1 + (q.1 - p.1) * f, p.2 + (q.2 - p.2) * f)
            };
            let mut run: Option<[f64; 2]> = None;
            let piece = |stretch: &mut (Vec<EdgePiece>, f64), start: [f64; 2], end: [f64; 2]| {
                stretch.1 += (end[0] - start[0]).det_hypot(end[1] - start[1]);
                stretch.0.push((e, start, end));
            };
            for s in 0..steps {
                // A step is seen when its middle is.
                let (a, b) = (at(s), at(s + 1));
                let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5, (a.2 + b.2) * 0.5);
                if r.clear(mid.0, mid.1, mid.2, bias) {
                    run.get_or_insert([a.0, a.1]);
                    // A stretch may go on into the next segment.
                    if s + 1 == steps
                        && let Some(start) = run.take()
                    {
                        piece(&mut stretch, start, [b.0, b.1]);
                    }
                } else {
                    if let Some(start) = run.take() {
                        piece(&mut stretch, start, [a.0, a.1]);
                    }
                    end_stretch(&mut stretch);
                }
            }
        }
        end_stretch(&mut stretch);
    }
    out
}

/// What the faces are painted with: the hovered face, the texture, and the colours used.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    hovered: Option<u32>,
    texture: NavigatorTexture,
    /// Face, hover and the theme's body colour.
    colours: [Color32; 3],
    /// How much lighter the view draws a face under the pointer (grey levels; modeled).
    lift: u8,
}

/// The hovered face's outline: the navigator's accent (themed), or the view's mouse-over edge colour
/// (modeled).
fn hover_outline(texture: NavigatorTexture, look: &Tokens, view: &Tokens) -> Color32 {
    match texture {
        NavigatorTexture::Themed => look.accent,
        NavigatorTexture::Modeled => view.hover_edge,
    }
}

/// A colour of the body's raster: the design's own appearance, or a token, shaded or lit.
fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// The colour face `face` is painted before shading.
fn face_colour(shape: &Shape, face: Option<u32>, look: &Look) -> Color32 {
    let [navigator_face, hover, body] = look.colours;
    let hovered = face.is_some() && face == look.hovered;
    match look.texture {
        // As on the axes, the hovered target is one flat colour.
        NavigatorTexture::Themed if hovered => hover,
        NavigatorTexture::Themed => navigator_face,
        NavigatorTexture::Modeled => {
            let own = shape.colour_of(face).map_or(body, |[r, g, b]| rgb(r, g, b));
            if hovered {
                // As the view shows a face under the pointer: its own colour, a little lighter.
                let k = look.lift;
                return rgb(own.r().saturating_add(k), own.g().saturating_add(k), own.b().saturating_add(k));
            }
            own
        }
    }
}

/// The raster's pixels: each face's colour shaded, the hovered face flat, nothing (transparent)
/// around the body.
fn compose(r: &Raster, shape: &Shape, look: &Look) -> egui::ColorImage {
    let mesh = &shape.mesh;
    let px = r.side / SS;
    let dim = |c: Color32, s: f32| rgb((f32::from(c.r()) * s) as u8, (f32::from(c.g()) * s) as u8, (f32::from(c.b()) * s) as u8);
    let mut colours: std::collections::HashMap<Option<u32>, Color32> = std::collections::HashMap::new();
    let mut pixels = Vec::with_capacity(px * px);
    for y in 0..px {
        for x in 0..px {
            let mut sum = [0.0_f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let i = (y * SS + sy) * r.side + x * SS + sx;
                    let Some(&tri) = r.tri.get(i).filter(|t| **t != NONE) else { continue };
                    let face = mesh.tri_face.get(tri as usize).copied();
                    let base = *colours.entry(face).or_insert_with(|| face_colour(shape, face, look));
                    let flat = face.is_some() && face == look.hovered && look.texture == NavigatorTexture::Themed;
                    let colour = if flat { base } else { dim(base, r.shade.get(i).copied().unwrap_or(1.0)) };
                    for (acc, v) in sum.iter_mut().zip([colour.r(), colour.g(), colour.b(), 255]) {
                        *acc += f32::from(v);
                    }
                }
            }
            let n = (SS * SS) as f32;
            // Premultiplied: the average of the covered samples, each fully opaque.
            pixels.push(Color32::from_rgba_premultiplied((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, (sum[3] / n) as u8));
        }
    }
    egui::ColorImage::new([px, px], pixels)
}

/// Per face seen, the sample nearest the middle of its samples: where automation finds it.
fn face_samples(r: &Raster, mesh: &Mesh) -> Vec<(u32, usize)> {
    use std::collections::BTreeMap;
    let face = |t: &u32| mesh.tri_face.get(*t as usize).copied();
    let xy = |i: usize| ((i % r.side) as f64, (i / r.side) as f64);
    let mut sums: BTreeMap<u32, (f64, f64, f64)> = BTreeMap::new();
    for (i, t) in r.tri.iter().enumerate() {
        if let Some(f) = face(t) {
            let (x, y) = xy(i);
            let e = sums.entry(f).or_default();
            *e = (e.0 + x, e.1 + y, e.2 + 1.0);
        }
    }
    let mut best: BTreeMap<u32, (f64, usize)> = BTreeMap::new();
    for (i, t) in r.tri.iter().enumerate() {
        let Some(f) = face(t) else { continue };
        let Some((sx, sy, n)) = sums.get(&f) else { continue };
        let (x, y) = xy(i);
        let d = (x - sx / n).det_powi(2) + (y - sy / n).det_powi(2);
        let e = best.entry(f).or_insert((f64::INFINITY, i));
        if d < e.0 {
            *e = (d, i);
        }
    }
    best.into_iter().map(|(f, (_, i))| (f, i)).collect()
}

/// The last raster and its texture, kept while the view, body and size stay the same.
struct Cache {
    shape: u64,
    basis: (Vec3, Vec3, Vec3),
    side: usize,
    /// The far side is shown.
    far: bool,
    raster: Raster,
    /// With the far side, the near side's edge pieces, drawn faintly over it.
    near_edges: Vec<EdgePiece>,
    faces: Vec<(u32, usize)>,
    look: Option<Look>,
    texture: Option<egui::TextureHandle>,
}

/// One cache per egui context, kept in its memory.
type Shared = Arc<Mutex<Option<Cache>>>;

/// Draw the custom navigator as `shown` says (the panel's choices while it is open).
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, shown: crate::view_gizmo::Shown, focused_view: bool) {
    let Some(shape) = shown.shape else { return };
    let outer = axis_rect(app, rect);
    if !outer.is_positive() {
        app.viewport.axis_drag = None;
        crate::scenario::publish_count("axis_view_highlights", 0.0);
        return;
    }
    crate::scenario::publish_rect("axis_view:outer", outer);
    let (c, radius, scale) = disc(app, rect);
    // Held from the frame it is pressed to the frame it is let go, which has already cleared the drag.
    let was_held = app.viewport.axis_drag.is_some();
    let orbiting = axis_view_orbit(app, ui, rect, true);
    let held = was_held || app.viewport.axis_drag.is_some();
    let dragging = ui.ctx().dragged_id().is_some() || ui.ctx().drag_stopped_id().is_some();
    let active = held || (!dragging && ui.rect_contains_pointer(outer));
    // Only the controls around the body fade while idle. The body keeps its colours, so text on it
    // stays readable and it doesn't flash as the pointer comes and goes (#38820).
    let theme = Tokens::get();
    let t = theme.navigator(active);
    crate::scenario::publish_count("navigator:active", f64::from(u8::from(active)));
    let ppp = ui.ctx().pixels_per_point();
    let px = ((2.0 * radius * ppp).ceil().max(1.0) as usize).min(MAX_PIXELS);
    let side = px * SS;
    // Past the largest raster the picture is stretched, so the body keeps filling its disc.
    let image = Rect::from_center_size(c, egui::Vec2::splat((px as f32 / ppp).max(2.0 * radius)));
    let step = image.width() / side as f32;
    let hover = (!dragging)
        .then(|| ui.input(|i| i.pointer.hover_pos()))
        .flatten()
        .filter(|p| ui.is_enabled() && ui.rect_contains_pointer(rect) && !crate::shell::covered(app, *p));
    // Shift over the body reaches through it to its far side. A drag keeps Shift for its snapping.
    let far = !orbiting && ui.input(|i| i.modifiers.shift) && hover.is_some_and(|p| drag_origin(app, rect, p));
    crate::scenario::publish_count("body_gizmo:far", f64::from(u8::from(far)));
    let mesh = &shape.mesh;
    let key = (shape.id, app.cam.basis());
    let cam = app.cam;
    let texture = shown.texture;
    // The model's own look: its body colour and its edge colour, as the view draws them.
    let view = Tokens::view();
    let to_screen = |p: [f64; 2]| image.min + vec2(p[0] as f32 * step, p[1] as f32 * step);
    let painter = ui.painter_at(outer);
    let shared: Shared = ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Shared>(egui::Id::unique("body_gizmo_cache")).clone());
    let (hovered, handles) = shared
        .lock()
        .ok()
        .and_then(|mut cell| {
            if !cell.as_ref().is_some_and(|k| (k.shape, k.basis) == key && k.side == side && k.far == far) {
                let texture = cell.take().and_then(|k| k.texture);
                let raster_shown = raster(mesh, &cam, side, far);
                let near_edges = if far { raster(mesh, &cam, side, false).edges } else { Vec::new() };
                let faces = face_samples(&raster_shown, mesh);
                *cell = Some(Cache { shape: key.0, basis: key.1, side, far, raster: raster_shown, near_edges, faces, look: None, texture });
            }
            let cache = cell.as_mut()?;
            let tri = hover.filter(|_| !orbiting).and_then(|p| {
                let s = (p - image.min) / step;
                (s.x >= 0.0 && s.y >= 0.0).then(|| cache.raster.at(s.x as usize, s.y as usize)).flatten()
            });
            let face = tri.and_then(|t| mesh.tri_face.get(t).copied());
            let hover_outline = hover_outline(texture, &theme, &view);
            let look = Look { hovered: face, texture, colours: [theme.navigator_face, theme.navigator_hover, view.body], lift: view.hover_face_lift };
            if cache.look != Some(look) || cache.texture.is_none() {
                let img = compose(&cache.raster, &shape, &look);
                match cache.texture.as_mut() {
                    Some(tex) => tex.set(img, egui::TextureOptions::LINEAR),
                    None => cache.texture = Some(ui.ctx().load_texture("body_gizmo", img, egui::TextureOptions::LINEAR)),
                }
                cache.look = Some(look);
            }
            if let Some(tex) = &cache.texture {
                painter.image(tex.id(), image, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            // The body's edges in the navigator's border colour; the hovered face's in the accent, on top.
            let edge = match texture {
                NavigatorTexture::Themed => theme.navigator_border,
                NavigatorTexture::Modeled => view.body_edge,
            };
            for (_, a, b) in &cache.near_edges {
                painter.line_segment([to_screen(*a), to_screen(*b)], Stroke::new(1.0, edge.gamma_multiply(0.35)));
            }
            let of_hovered = |e: usize| face.is_some_and(|f| mesh.edge_faces.get(e).is_some_and(|fs| fs.contains(&f)));
            for lit in [false, true] {
                for (_, a, b) in cache.raster.edges.iter().filter(|(e, _, _)| of_hovered(*e) == lit) {
                    painter.line_segment([to_screen(*a), to_screen(*b)], Stroke::new(1.0, if lit { hover_outline } else { edge }));
                }
            }
            let w = cache.raster.side;
            let handles: Vec<(u32, Pos2)> = cache.faces.iter().map(|(f, i)| (*f, to_screen([(i % w) as f64 + 0.5, (i / w) as f64 + 0.5]))).collect();
            Some((tri, handles))
        })
        .unwrap_or((None, Vec::new()));
    for (face, at) in &handles {
        crate::scenario::publish_handle(&format!("body_gizmo:face:{face}"), *at);
    }
    crate::scenario::publish_count("body_gizmo:faces", handles.len() as f64);
    crate::scenario::publish_count("axis_view_highlights", f64::from(u8::from(hovered.is_some())));
    if let Some(tri) = hovered {
        crate::scenario::publish_count("body_gizmo:hovered", f64::from(mesh.tri_face.get(tri).copied().unwrap_or_default()));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if ui.input(|i| i.pointer.primary_clicked())
            && let Some(normal) = shape.face_normal(tri)
        {
            navigator_controls::navigate(app, None, Some(app.cam.to_frame(normal)), None, navigator_controls::custom_pivot(app));
        }
    }
    if shown.arrows {
        navigator_controls::arrows(app, ui, &painter, c, scale, active, t);
    }
    if shown.home {
        navigator_controls::home(app, ui, &painter, c, scale, active, t);
    }
    if focused_view && app.preferences.navigation.navigator_turn_around {
        navigator_controls::turn_around(app, ui, &painter, c, scale, active, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_viewport::{StandardView, UpAxis};

    fn boxed() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.frames(2);
        h
    }

    fn body_name(h: &crate::scenario::Harness) -> String {
        h.app.session.world_state().unwrap().bodies[0].name.clone()
    }

    fn custom(h: &mut crate::scenario::Harness) {
        h.call("ui.prefs", json!({"navigator_style": "custom"}));
        let name = body_name(h);
        h.app.run("view.navigator", json!({"body": name})).unwrap();
        h.frames(2);
    }

    #[test]
    fn raster_hides_back_faces_and_sees_the_top_from_above() {
        let h = boxed();
        let shape = Shape::of_body(&h.app.session, &body_name(&h)).unwrap();
        let mesh = &shape.mesh;
        for up in [UpAxis::Z, UpAxis::Y] {
            let mut cam = Camera { up, ..Default::default() };
            cam.set_view(StandardView::Top);
            let r = raster(mesh, &cam, 64, false);
            let tri = r.at(32, 32).expect("the box covers the middle");
            let p = mesh.tri(&mesh.triangles[tri]).unwrap();
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap();
            assert!(n.dot(cam.back()) > 0.99, "{up:?}: the face seen from above faces the eye: {n:?}");
            assert!(r.at(0, 0).is_none(), "the corner of the raster is empty");
        }
        // Isometric: three faces show, never more, and nine of the box's twelve edges.
        let r = raster(mesh, &Camera::default(), 128, false);
        let faces: std::collections::BTreeSet<u32> = r.tri.iter().filter_map(|t| mesh.tri_face.get(*t as usize).copied()).collect();
        assert_eq!(faces.len(), 3, "{faces:?}");
        let edges: std::collections::BTreeSet<usize> = r.edges.iter().map(|(e, _, _)| *e).collect();
        assert_eq!(edges.len(), 9, "the three hidden edges stay hidden: {edges:?}");
    }

    #[test]
    fn hostile_raster_sizes_and_cameras_never_panic() {
        let h = boxed();
        let shape = Shape::of_body(&h.app.session, &body_name(&h)).unwrap();
        let look = Look { hovered: Some(0), texture: NavigatorTexture::Modeled, colours: [Color32::WHITE; 3], lift: u8::MAX };
        for side in [0, 1, 2, 3, usize::MAX] {
            let r = raster(&shape.mesh, &Camera::default(), side, false);
            assert!(r.side >= 1 && r.side <= MAX_PIXELS * SS);
            let _ = compose(&r, &shape, &look);
        }
        let bad = Camera { distance: f64::NAN, ..Default::default() };
        assert!(raster(&shape.mesh, &bad, 16, false).tri.iter().all(|t| *t == NONE));
        let empty = raster(&Mesh::default(), &Camera::default(), 16, false);
        assert!(empty.tri.iter().all(|t| *t == NONE) && empty.edges.is_empty());
    }

    #[test]
    fn hovering_a_face_highlights_it_and_a_click_looks_straight_at_it() {
        let mut h = boxed();
        custom(&mut h);
        check_face_clicks(&mut h);
    }

    #[test]
    fn forms_viewport_navigator_looks_straight_at_box_faces() {
        let mut h = boxed();
        h.app.home.open = false;
        h.app.ui.layout = crate::ui_kit::LayoutMode::Floating;
        custom(&mut h);
        assert!(!h.app.shell.cards.is_empty());
        h.app.run("form.prototype.create", json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
        h.frames(3);
        check_face_clicks(&mut h);
    }

    fn check_face_clicks(h: &mut crate::scenario::Harness) {
        let design = h.app.session.doc.to_json();
        let mut seen = 0;
        for face in 0..6_u32 {
            h.call("ui.view", json!({"view": "iso"}));
            let Some(p) = crate::scenario::handle_at(&format!("body_gizmo:face:{face}")) else { continue };
            seen += 1;
            h.call("ui.move", json!({"x": p.x, "y": p.y}));
            assert_eq!(crate::scenario::count_of("axis_view_highlights"), Some(1.0));
            assert_eq!(crate::scenario::count_of("body_gizmo:hovered"), Some(f64::from(face)));
            h.call("ui.click", json!({"x": p.x, "y": p.y}));
            let (_, n) = crate::dialogs::planar_face(&h.app.session, &body_name(h), face as usize).expect("box faces are planar");
            let back = h.app.cam.back();
            assert!(back.dist(n) < 1e-6, "face {face}: the view looks along its normal {n:?}, not {back:?}");
        }
        assert_eq!(seen, 3, "three faces of the box show in the isometric view");
        assert_eq!(h.app.session.doc.to_json(), design, "looking at a face never edits the design");
        assert!(!h.app.session.has_selection());
    }

    /// #35161: with Shift held over the navigator the faces behind it show, light up and take the
    /// click, a bevelled body's back edge strips and corners too; without Shift, and while a drag
    /// turns the view, the near faces are there as before.
    #[test]
    fn shift_reaches_the_faces_behind_the_custom_navigator() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 50, "width": 50, "height": 50})).unwrap();
        let name = body_name(&h);
        let edges: Vec<serde_json::Value> = (0..12).map(|e| json!({"body": name, "index": e})).collect();
        h.app.run("solid.chamfer", json!({"edges": edges, "distance": 7.5})).unwrap();
        let tips: Vec<[f64; 3]> = (0..8).map(|i| [1, 2, 4].map(|bit| if i & bit == 0 { 3.75 } else { 46.25 })).collect();
        h.app.run("solid.vertex_chamfer", json!({"vertices": tips, "distance": 5})).unwrap();
        custom(&mut h);
        let shape = h.app.view_gizmo.shape.clone().unwrap();
        let normals: std::collections::BTreeMap<u32, Vec3> =
            shape.mesh.tri_face.iter().enumerate().map(|(tri, face)| (*face, shape.face_normal(tri).unwrap())).collect();
        assert_eq!(normals.len(), 26, "six sides, twelve strips and eight corners");
        let handles = || -> std::collections::BTreeMap<u32, Pos2> {
            normals.keys().filter_map(|f| Some((*f, crate::scenario::handle_at(&format!("body_gizmo:face:{f}"))?))).collect()
        };
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let iso = |h: &mut crate::scenario::Harness| {
            h.call("ui.view", json!({"view": "iso"}));
            let centre = crate::scenario::rect_of("axis_view:outer").unwrap().center();
            h.frame_with_modifiers(vec![egui::Event::PointerMoved(centre)], none);
            h.frame_with_modifiers(vec![], none);
            centre
        };
        let centre = iso(&mut h);
        let back = h.app.cam.back();
        let near = handles();
        assert!(near.keys().all(|f| normals[f].dot(back) > 0.0), "without Shift only near faces");
        h.frame_with_modifiers(vec![], shift);
        h.frame_with_modifiers(vec![], shift);
        assert_eq!(crate::scenario::count_of("body_gizmo:far"), Some(1.0));
        let far = handles();
        assert!(far.keys().all(|f| normals[f].dot(back) < 0.0 && !near.contains_key(f)), "with it only far ones");
        // The three strips that meet at the far corner lie behind the middles of the near sides.
        let strips = far
            .keys()
            .filter(|f| normals[*f].dot(back) < -0.5 && [normals[*f].x, normals[*f].y, normals[*f].z].iter().filter(|v| v.abs() > 0.1).count() == 2);
        assert_eq!(strips.count(), 3, "{far:?}");
        assert!(far.keys().any(|f| normals[f].dot(back) < -0.99), "and the far corner itself: {far:?}");
        for (face, at) in &far {
            iso(&mut h);
            h.frame_with_modifiers(vec![egui::Event::PointerMoved(*at)], shift);
            h.frame_with_modifiers(vec![], shift);
            assert_eq!(crate::scenario::count_of("body_gizmo:hovered"), Some(f64::from(*face)));
            for pressed in [true, false] {
                h.frame_with_modifiers(
                    vec![egui::Event::PointerButton { pos: *at, button: egui::PointerButton::Primary, pressed, modifiers: shift }],
                    shift,
                );
            }
            h.frame_with_modifiers(vec![], none);
            assert!(h.app.cam.back().dist(normals[face]) < 1e-6, "face {face}: the view looks straight at it");
        }
        // Shift during a drag still snaps the turn: the near side stays in the picture.
        iso(&mut h);
        h.frame_with_modifiers(
            vec![egui::Event::PointerButton { pos: centre, button: egui::PointerButton::Primary, pressed: true, modifiers: shift }],
            shift,
        );
        for k in 1..=4 {
            h.frame_with_modifiers(vec![egui::Event::PointerMoved(centre + vec2(6.0 * k as f32, 0.0))], shift);
        }
        assert_eq!(crate::scenario::count_of("body_gizmo:far"), Some(0.0), "turning");
        h.frame_with_modifiers(
            vec![egui::Event::PointerButton { pos: centre + vec2(24.0, 0.0), button: egui::PointerButton::Primary, pressed: false, modifiers: none }],
            none,
        );
    }

    #[test]
    fn the_rotation_arrows_and_home_follow_their_settings_and_turn_the_view() {
        let mut h = boxed();
        custom(&mut h);
        assert!(crate::scenario::handle_at("navigator:control:left").is_some(), "arrows by default");
        assert!(crate::scenario::handle_at("navigator:control:home").is_some(), "Home by default");
        h.app.run("view.navigator", json!({"arrows": false, "home": false})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("navigator:control:left").is_none(), "arrows off");
        assert!(crate::scenario::handle_at("navigator:control:home").is_none(), "Home off");
        h.app.run("view.navigator", json!({"arrows": true, "home": true})).unwrap();
        h.frames(2);
        let p = crate::scenario::handle_at("navigator:control:clockwise").expect("the roll arrows are there");
        let camera = h.app.cam;
        h.call("ui.click", json!({"x": p.x, "y": p.y}));
        assert!((h.app.cam.roll - camera.roll - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
        let p = crate::scenario::handle_at("navigator:control:home").expect("Home is there");
        h.call("ui.click", json!({"x": p.x, "y": p.y}));
        assert!(h.app.cam.back().dist(Camera::default().back()) < 1e-6, "Home turns to the home view");
        assert!(crate::scenario::handle_at("navigator:control:fit").is_none(), "Fit is not offered");
    }

    /// The custom navigator's Home goes to the design's own Home view, as the axis view's house
    /// does: right-click Home, "Set Current View as Home", orbit away, and Home returns to that
    /// view instead of the iso view, until Reset Home View (#25913, #19972).
    #[test]
    fn the_custom_navigator_s_home_returns_to_the_view_set_as_home() {
        let mut h = boxed();
        custom(&mut h);
        let home_button = || crate::scenario::handle_at("navigator:control:home").expect("Home is there");
        let to_home = |h: &mut crate::scenario::Harness| {
            let p = home_button();
            h.call("ui.click", json!({"x": p.x, "y": p.y}));
            h.frames(4);
            h.app.cam
        };
        let framed = to_home(&mut h);
        let set_as_home = |h: &mut crate::scenario::Harness, item: &str| {
            crate::context_menu::close(&mut h.app);
            let p = home_button();
            h.call("ui.click", json!({"x": p.x, "y": p.y, "button": "right"}));
            assert_eq!(h.call("ui.menuPick", json!({"item": item}))["ok"], true, "{item} is in the menu of the Home button");
        };
        // Any view of the person's choosing, kept with the design from the button's own menu.
        h.app.cam.yaw = 1.1;
        h.app.cam.pitch = -0.4;
        h.app.cam.distance = 333.0;
        let chosen = h.app.cam;
        set_as_home(&mut h, "Set Current View as Home");
        assert!(h.app.session.doc.home_view.is_some(), "kept with the design");
        h.app.cam.yaw = -2.0;
        let back = to_home(&mut h);
        assert_eq!(
            (back.yaw, back.pitch, back.distance),
            (chosen.yaw, chosen.pitch, chosen.distance),
            "Home goes to the view that was set, not the iso view"
        );
        set_as_home(&mut h, "Reset Home View");
        let again = to_home(&mut h);
        assert_eq!((again.yaw, again.pitch, again.distance), (framed.yaw, framed.pitch, framed.distance), "the iso view framing the model again");
    }

    #[test]
    fn modeled_texture_paints_the_body_in_its_own_colour_and_themed_in_the_theme_colours() {
        let mut h = boxed();
        let name = body_name(&h);
        let mut shape = Shape::of_body(&h.app.session, &name).unwrap();
        shape.colour = Some([200, 30, 40]);
        let r = raster(&shape.mesh, &Camera::default(), 64, false);
        let t = Tokens::light();
        let look = |texture| Look { hovered: None, texture, colours: [t.navigator_face, t.navigator_hover, t.body], lift: t.hover_face_lift };
        assert_ne!(t.body_edge, t.navigator_border, "the two textures' edges can be told apart");
        // A hovered face: the navigator's hover colours when themed, the view's mouse-over when modeled.
        assert_eq!(hover_outline(NavigatorTexture::Themed, &t, &t), t.accent);
        assert_eq!(hover_outline(NavigatorTexture::Modeled, &t, &t), t.hover_edge);
        assert!(t.hover_face_lift > 0);
        // The pixel over the middle of one face seen, hovered.
        let (face, sample) = face_samples(&r, &shape.mesh)[0];
        let at = (sample / r.side / SS) * (r.side / SS) + sample % r.side / SS;
        let modeled = look(NavigatorTexture::Modeled);
        let (plain, lit) = (compose(&r, &shape, &modeled).pixels()[at], compose(&r, &shape, &Look { hovered: Some(face), ..modeled }).pixels()[at]);
        assert!(
            lit.r() > plain.r() && lit.g() > plain.g() && lit.b() > plain.b(),
            "the hovered face is lifted as the view lifts it: {plain:?} → {lit:?}"
        );
        assert_ne!(lit, t.sel_face, "not the selection colour");
        let middle = |img: &egui::ColorImage| img.pixels()[img.resolution()[1] / 2 * img.resolution()[0] + img.resolution()[0] / 2];
        let red = middle(&compose(&r, &shape, &look(NavigatorTexture::Modeled)));
        assert!(red.r() > red.g() * 3 && red.r() > red.b() * 3, "the body's red: {red:?}");
        let themed = middle(&compose(&r, &shape, &look(NavigatorTexture::Themed)));
        let shade = f32::from(themed.r()) / f32::from(t.navigator_face.r().max(1));
        assert!((0.7..=1.01).contains(&shade), "the navigator's face colour, shaded: {themed:?}");
        // The gizmo draws without a frame failing in both textures.
        custom(&mut h);
        for texture in ["modeled", "themed"] {
            h.app.run("view.navigator", json!({"texture": texture})).unwrap();
            h.frames(2);
            assert!(crate::scenario::count_of("body_gizmo:faces").is_some_and(|n| n >= 3.0), "{texture}");
        }
    }

    /// The navigator keeps its active look from the press, through the orbit, to the frame the
    /// button is let go in, wherever the pointer went (#38820).
    #[test]
    fn a_drag_keeps_the_custom_navigator_active_until_it_is_let_go() {
        let mut h = boxed();
        custom(&mut h);
        let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
        let c = outer.center();
        let away = h.app.viewport.rect.unwrap().center();
        assert!(!outer.contains(away), "the middle of the view is clear of the navigator");
        let button = |pressed: bool, pos: Pos2| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let active = || crate::scenario::count_of("navigator:active");
        for end in [c + vec2(30.0, 12.0), away] {
            h.frame_with(vec![egui::Event::PointerMoved(c)]);
            h.frame();
            assert_eq!(active(), Some(1.0), "the pointer is over it");
            let camera = h.app.cam;
            h.frame_with(vec![button(true, c)]);
            assert_eq!(active(), Some(1.0), "pressed");
            h.frames(2);
            assert_eq!(active(), Some(1.0), "held still");
            for k in 1..=8 {
                h.frame_with(vec![egui::Event::PointerMoved(c + (end - c) * (k as f32 / 8.0))]);
                assert_eq!(active(), Some(1.0), "dragged, step {k} to {end:?}");
            }
            assert!(h.app.cam.back().dist(camera.back()) > 1e-2, "the drag turned the view");
            h.frame_with(vec![button(false, end)]);
            assert!(h.app.viewport.axis_drag.is_none(), "let go");
            assert_eq!(active(), Some(1.0), "the frame it is let go in at {end:?}");
            h.frames(2);
            assert_eq!(active(), Some(if outer.contains(end) { 1.0 } else { 0.0 }), "then only while the pointer is over it");
        }
    }

    /// The body is painted the same with the pointer away as with it beside the body in the
    /// navigator's box, so nothing flashes and text on it stays readable (#38820).
    #[test]
    fn an_idle_custom_navigator_keeps_the_colours_of_its_body() {
        let mut h = boxed();
        custom(&mut h);
        h.call("ui.view", json!({"view": "iso"}));
        let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
        let away = outer.left_center() - vec2(60.0, 0.0);
        for texture in ["modeled", "themed"] {
            h.app.run("view.navigator", json!({"texture": texture})).unwrap();
            let mut faces_with_pointer_at = |at: Pos2, active: f64| {
                h.call("ui.move", json!({"x": at.x, "y": at.y}));
                h.frames(2);
                assert_eq!(crate::scenario::count_of("navigator:active"), Some(active), "{texture}");
                assert_eq!(crate::scenario::count_of("axis_view_highlights"), Some(0.0), "{texture}: no face is under the pointer");
                let picture = h.picture();
                let scale = h.ctx.pixels_per_point();
                let pixel = |p: Pos2| picture.get_pixel((p.x * scale) as u32, (p.y * scale) as u32).0;
                let faces: Vec<_> = (0..6_u32).filter_map(|face| crate::scenario::handle_at(&format!("body_gizmo:face:{face}"))).map(pixel).collect();
                assert!(faces.iter().all(|face| *face != pixel(away)), "{texture}: the faces are painted over the view: {faces:?}");
                faces
            };
            let beside = faces_with_pointer_at(outer.min + vec2(3.0, 3.0), 1.0);
            let idle = faces_with_pointer_at(away, 0.0);
            assert_eq!(beside.len(), 3, "{texture}: three faces show");
            assert_eq!(idle, beside, "{texture}");
        }
    }

    #[test]
    fn custom_without_a_body_draws_the_signed_axes() {
        let mut h = boxed();
        h.call("ui.prefs", json!({"navigator_style": "custom"}));
        h.frames(2);
        assert!(crate::scenario::handle_at("axis_view:z").is_some());
        assert_eq!(crate::scenario::count_of("body_gizmo:faces"), None);
    }

    /// #26176: Home leaves `cam.target` offset from the model center so the model sits in the free
    /// viewport beside the Browser. Clicking the custom Navigator's arrows, roll arrows, and
    /// faces must pivot around the model's center (keeping it steady on screen) rather than the
    /// off-center camera target.
    #[test]
    fn custom_navigator_turns_and_face_clicks_orbit_around_model_center_without_wobble() {
        let mut h = boxed();
        h.app.ui.show_browser = true;
        h.settle();
        h.app.animate_view("home");
        h.settle();
        custom(&mut h);
        let rect = h.app.viewport.rect.unwrap();
        let center = crate::viewport::view_bounds(&h.app).center();
        assert!(h.app.cam.target.dist(center) > 1.0, "Home offsets cam.target from box center");
        let screen_pos = |h: &crate::scenario::Harness, p: Vec3| crate::viewport::projection(&h.app, rect).to_screen(p).unwrap();
        let before = screen_pos(&h, center);

        for control_id in ["navigator:control:left", "navigator:control:left", "navigator:control:up", "navigator:control:clockwise"] {
            let p = crate::scenario::handle_at(control_id).unwrap();
            h.call("ui.click", json!({"x": p.x, "y": p.y}));
            h.frames(2);
            let after = screen_pos(&h, center);
            assert!(after.distance(before) < 1.0, "{control_id}: center drifted from {before:?} to {after:?}");
        }

        // Clicking a face on the custom cube also pivots around the model's center.
        let face_pt = (0..6_u32).find_map(|f| crate::scenario::handle_at(&format!("body_gizmo:face:{f}")));
        let face_pt = face_pt.expect("a visible face on the custom cube");
        h.call("ui.click", json!({"x": face_pt.x, "y": face_pt.y}));
        h.frames(2);
        let after_face = screen_pos(&h, center);
        assert!(after_face.distance(before) < 1.0, "face click drifted from {before:?} to {after_face:?}");
    }

    /// #26176: Dragging on the custom Navigator orbits around the model's center by default
    /// (and around the origin when `Orbit around` is `Origin`), keeping the pivot fixed on screen.
    #[test]
    fn custom_navigator_drag_orbits_around_model_center_and_respects_origin() {
        let mut h = boxed();
        h.app.ui.show_browser = true;
        h.settle();
        h.app.animate_view("home");
        h.settle();
        custom(&mut h);
        let rect = h.app.viewport.rect.unwrap();
        let center = crate::viewport::view_bounds(&h.app).center();
        let screen_pos = |h: &crate::scenario::Harness, p: Vec3| crate::viewport::projection(&h.app, rect).to_screen(p).unwrap();
        let before = screen_pos(&h, center);
        let c = crate::scenario::rect_of("axis_view:outer").unwrap().center();
        let cam_before = h.app.cam;
        h.call("ui.drag", json!({"x0": c.x, "y0": c.y, "x1": c.x + 36.0, "y1": c.y + 18.0, "steps": 8}));
        assert!(h.app.cam.back().dist(cam_before.back()) > 1e-2, "drag orbited the view");
        let after = screen_pos(&h, center);
        assert!(after.distance(before) < 1.0, "drag drifted center from {before:?} to {after:?}");

        // With Orbit around = Origin, both dragging and arrow clicks keep the origin still.
        h.app.preferences.navigation.orbit_around = crate::prefs::OrbitAround::Origin;
        let origin_before = screen_pos(&h, Vec3::ZERO);
        h.call("ui.drag", json!({"x0": c.x, "y0": c.y, "x1": c.x - 30.0, "y1": c.y + 12.0, "steps": 8}));
        let origin_after = screen_pos(&h, Vec3::ZERO);
        assert!(origin_after.distance(origin_before) < 1.0, "origin drifted on drag: {origin_before:?} -> {origin_after:?}");
        let left = crate::scenario::handle_at("navigator:control:left").unwrap();
        h.call("ui.click", json!({"x": left.x, "y": left.y}));
        h.frames(2);
        let origin_after_arrow = screen_pos(&h, Vec3::ZERO);
        assert!(origin_after_arrow.distance(origin_before) < 1.0, "origin drifted on arrow: {origin_before:?} -> {origin_after_arrow:?}");
    }

    /// #26173 (a): Holding Shift while clicking any of the four orbit arrows or two curved roll
    /// arrows rotates by a finer 9° step (90° / 10) instead of 90°, keeping default clicks at 90°.
    #[test]
    fn custom_navigator_fine_rotation_modifier_rotates_arrows_and_roll_by_nine_degrees() {
        let mut h = boxed();
        h.app.ui.show_browser = true;
        h.settle();
        h.app.animate_view("home");
        h.settle();
        custom(&mut h);
        let rect = h.app.viewport.rect.unwrap();
        let center = crate::viewport::view_bounds(&h.app).center();
        let screen_pos = |h: &crate::scenario::Harness, p: Vec3| crate::viewport::projection(&h.app, rect).to_screen(p).unwrap();
        let before_screen = screen_pos(&h, center);
        let fine_rad = 9.0_f64.to_radians();

        for (control_id, dyaw, dpitch) in [
            ("navigator:control:left", fine_rad, 0.0),
            ("navigator:control:right", -fine_rad, 0.0),
            ("navigator:control:up", 0.0, fine_rad),
            ("navigator:control:down", 0.0, -fine_rad),
        ] {
            let before = h.app.cam;
            let p = crate::scenario::handle_at(control_id).unwrap();
            h.call("ui.click", json!({"x": p.x, "y": p.y, "shift": true}));
            h.frames(2);
            let yaw_diff = (h.app.cam.yaw - before.yaw - dyaw + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            assert!(yaw_diff.abs() < 1e-6, "{control_id}: expected yaw delta {dyaw}, got {}", h.app.cam.yaw - before.yaw);
            assert!((h.app.cam.pitch - before.pitch - dpitch).abs() < 1e-6, "{control_id}: expected pitch delta {dpitch}");
            assert!(screen_pos(&h, center).distance(before_screen) < 1.0, "{control_id}: model center stayed put");
        }

        for (control_id, sign) in [("navigator:control:clockwise", 1.0), ("navigator:control:counterclockwise", -1.0)] {
            let before = h.app.cam;
            let p = crate::scenario::handle_at(control_id).unwrap();
            h.call("ui.click", json!({"x": p.x, "y": p.y, "shift": true}));
            h.frames(2);
            let diff =
                (h.app.cam.roll - before.roll - sign * fine_rad + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            assert!(diff.abs() < 1e-6, "{control_id}: expected 9° roll, diff={diff}");
            assert!(screen_pos(&h, center).distance(before_screen) < 1.0, "{control_id}: model center stayed put");
        }

        // Plain click without Shift still turns 90°.
        let before = h.app.cam;
        let cw = crate::scenario::handle_at("navigator:control:clockwise").unwrap();
        h.call("ui.click", json!({"x": cw.x, "y": cw.y}));
        h.frames(2);
        let diff = (h.app.cam.roll - before.roll - std::f64::consts::FRAC_PI_2 + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        assert!(diff.abs() < 1e-6, "plain click still rolls 90°, diff={diff}");
    }

    /// #26173 (b): The custom Navigator shows a Turn Around button that flips the view 180°
    /// around screen-up to the opposite side, keeps the model center fixed, and respects
    /// `navigator_turn_around`.
    #[test]
    fn custom_navigator_turn_around_flips_view_and_follows_preference() {
        let mut h = boxed();
        h.app.ui.show_browser = true;
        h.settle();
        h.app.animate_view("home");
        h.settle();
        custom(&mut h);
        let rect = h.app.viewport.rect.unwrap();
        let center = crate::viewport::view_bounds(&h.app).center();
        let screen_pos = |h: &crate::scenario::Harness, p: Vec3| crate::viewport::projection(&h.app, rect).to_screen(p).unwrap();

        let outer = crate::scenario::rect_of("axis_view:outer").unwrap();
        let home = crate::scenario::rect_of("axis_view:home").unwrap();
        let turn = crate::scenario::rect_of("axis_view:turn_around").expect("Turn Around button on custom cube");
        assert!(outer.contains_rect(turn) && !turn.intersects(home), "clear of Home and inside outer box");

        let before = h.app.cam;
        let before_screen = screen_pos(&h, center);
        h.call("ui.click", json!({"x": turn.center().x, "y": turn.center().y}));
        h.frames(2);
        assert!(h.app.cam.back().dist(-before.back()) < 1e-6, "flipped to opposite side");
        assert!(h.app.cam.basis().1.dist(before.basis().1) < 1e-6, "kept same side up");
        assert!(screen_pos(&h, center).distance(before_screen) < 1.0, "model center stayed in place");

        // Second click flips back.
        h.call("ui.click", json!({"x": turn.center().x, "y": turn.center().y}));
        h.frames(2);
        assert!(h.app.cam.back().dist(before.back()) < 1e-6, "second click returns");

        // Turning off the preference hides the button without affecting Home.
        h.call("ui.prefs", json!({"navigator_turn_around": false}));
        h.frames(2);
        assert!(crate::scenario::rect_of("axis_view:turn_around").is_none());
        assert_eq!(crate::scenario::rect_of("axis_view:home"), Some(home));
    }

    /// #27674: with the view panned so the camera looks past the model, Turn Around on the custom
    /// Navigator turns the model in place: its middle stays where it is on screen in every frame
    /// of the animated turn. It used to swing to one side and back.
    #[test]
    fn custom_navigator_turn_around_keeps_the_model_in_place_while_the_view_turns() {
        let mut h = boxed();
        h.app.animate_view("home");
        h.settle();
        custom(&mut h);
        h.call("ui.prefs", json!({"navigator_fit": false, "look_at_anim": true}));
        // The camera looks at a point beside and behind the box.
        let (right, _, back) = h.app.cam.basis();
        h.app.cam.target = h.app.cam.target + right * 30.0 - back * 60.0;
        h.frames(2);
        let rect = h.app.viewport.rect.unwrap();
        let pivot = crate::viewport::navigator_controls::custom_pivot(&h.app).unwrap();
        let screen_pos = |h: &crate::scenario::Harness| crate::viewport::projection(&h.app, rect).to_screen(pivot).unwrap();
        let (before, before_screen) = (h.app.cam, screen_pos(&h));
        let at = crate::scenario::rect_of("axis_view:turn_around").unwrap().center();
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(at, pressed));
        }
        let mut frames = 0;
        while h.app.cam_anim.is_some() {
            h.frame();
            frames += 1;
            assert!(frames < 2000, "the turn ends");
            let moved = screen_pos(&h).distance(before_screen);
            assert!(moved < 1.0, "frame {frames}: the model's middle moved {moved} px on screen");
        }
        assert!(frames > 3, "the turn was animated: {frames} frames");
        assert!(h.app.cam.back().dist(-before.back()) < 1e-6 && h.app.cam.basis().1.dist(before.basis().1) < 1e-6);
    }
}
