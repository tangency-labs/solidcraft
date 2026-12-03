//! The Endplate Connector editor's sketch, in its dialog: the member's section projected onto
//! the end face (construction look), the plate being edited with its holes and slots, the other
//! plate's outline dashed and its holes dotted, and the dimensions, each click-to-edit. Holes
//! and plate edges drag (1 mm snap), the Hole tool places holes, R turns every slot, F switches
//! plate, Delete removes the selected hole. Pan and zoom go through `navigation::handle`.
//!
//! A drag changes a copy of the parameters, drawn as it goes; the dialog's parameters change
//! once, when the drag ends, as for a typed dimension, a new hole or a deleted one: the preview
//! runs once per finished edit, not per mouse move.
use crate::{
    SolveApp,
    dialogs::Kind,
    dialogs_end_plate::{EndPlate, mm, set_field},
    ui_kit::{Button, StatusTone, button, segmented, status_line},
};
use egui::{FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::{DocError, expr};
use solidcraft_theme::Tokens;
use solidcraft_viewport::Camera;
use std::f64::consts::{FRAC_PI_2, PI};

/// Holes a type may have (the engine's cap).
const MAX_HOLES: usize = 64;
/// The smallest plate side an edge drag leaves, mm (the prototype's).
const MIN_SIDE: f64 = 10.0;
/// How near a plate edge counts as on it, points.
const EDGE_TOL: f32 = 6.0;
/// How far a dimension's line stands off the plate edge it measures, points.
const OFF: f32 = 22.0;
/// The keys the sketch takes while the pointer is over it.
const KEYS: [Key; 5] = [Key::R, Key::F, Key::H, Key::Delete, Key::Backspace];

/// Where plate millimetres land on screen: `scale` points a mm, `pan` the plate origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f32,
    pub pan: Vec2,
}

impl View {
    pub fn screen(&self, p: [f64; 2]) -> Pos2 {
        pos2(self.pan.x + p[0] as f32 * self.scale, self.pan.y - p[1] as f32 * self.scale)
    }

    pub fn plate(&self, at: Pos2) -> [f64; 2] {
        [f64::from((at.x - self.pan.x) / self.scale), f64::from((self.pan.y - at.y) / self.scale)]
    }

    fn of(cam: &Camera, rect: Rect) -> View {
        let scale = (f64::from(rect.height().max(1.0)) / (2.0 * cam.half_height().max(1e-9))) as f32;
        View { scale, pan: rect.center().to_vec2() + vec2(-cam.target.x as f32 * scale, cam.target.y as f32 * scale) }
    }
}

/// A plate edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    X0,
    X1,
    Y0,
    Y1,
}

/// What a point on the sketch is on.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Hole(usize),
    Edge(Side),
    Dim(String),
}

/// A dimension shown: its key, its value (mm) and the two points it measures between (plate
/// mm). Typing a value moves what the key names (see [`apply_dim`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Dim {
    pub key: String,
    pub value: f64,
    pub from: [f64; 2],
    pub to: [f64; 2],
}

/// The sketch's own state in the dialog; none of it is saved with the type.
#[derive(Clone, Debug, Default)]
pub struct Canvas {
    /// The sketch's camera, for the shared navigation; none until the sketch is fitted.
    cam: Option<Camera>,
    /// The selected hole.
    sel: Option<usize>,
    /// The Hole tool is on (else Select).
    hole_tool: bool,
    /// The slot direction new holes take while the type has none: what Slot Direction shows.
    pub vertical: bool,
    /// The hole or edge being dragged, with the parameters as dragged so far.
    drag: Option<(Hit, Value)>,
    /// The dimension being typed: its key, its text and whether its box has had the keyboard.
    edit: Option<(String, String, bool)>,
    /// Keys taken for the sketch before the app's shortcuts saw them.
    keys: Vec<Key>,
    /// Where the sketch was drawn last frame.
    rect: Option<Rect>,
    /// Why the last typed dimension was refused.
    error: Option<String>,
}

/// A length in mm: a number, or an expression without parameters.
// ponytail: an expression naming a design parameter reads as missing here, so its plate or hole
// isn't drawn; hand the document's values in if types start using parameters.
fn num(v: Option<&Value>) -> Option<f64> {
    let v = match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            expr::eval_with(s, &|n| Err(DocError::Expr(format!("unknown parameter `{n}`")))).and_then(|v| v.to_kind(expr::Kind::Length)).ok()
        }
        _ => None,
    }?;
    v.is_finite().then_some(v)
}

/// The params block of the plate being edited: the face plate's only while there is one.
fn plate_key(params: &Value, face: bool) -> &'static str {
    if face && params.get("face_plate").is_some() { "face_plate" } else { "plate" }
}

#[derive(Clone, Copy, Debug)]
struct Plate {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    corner: f64,
}

fn plate(params: &Value, face: bool) -> Option<Plate> {
    let p = params.get(plate_key(params, face))?;
    let corner = num(p.pointer("/chamfer/corner")).unwrap_or(0.0).max(0.0);
    Some(Plate { x0: num(p.get("x0"))?, x1: num(p.get("x1"))?, y0: num(p.get("y0"))?, y1: num(p.get("y1"))?, corner })
}

/// The plate's outline with its corners chamfered (the prototype's `octo`).
fn outline(p: &Plate) -> Vec<[f64; 2]> {
    let c = p.corner.min((p.x1 - p.x0) / 2.0).min((p.y1 - p.y0) / 2.0).max(0.0);
    let Plate { x0, x1, y0, y1, .. } = *p;
    if c > 0.0 {
        vec![[x0 + c, y0], [x1 - c, y0], [x1, y0 + c], [x1, y1 - c], [x1 - c, y1], [x0 + c, y1], [x0, y1 - c], [x0, y0 + c]]
    } else {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }
}

/// The plate's hole radius and slot length (centre to centre), mm: the end plate's hole is the
/// bolt's + 2 unless given, the face plate's its own (else the same), each with its own slot.
fn hole_size(params: &Value, face: bool) -> (f64, f64) {
    let key = plate_key(params, face);
    let bolt = num(params.get("bolt")).unwrap_or(16.0);
    let d = num(params.get(key).and_then(|p| p.get("hole"))).unwrap_or(bolt + 2.0);
    let slot = if key == "face_plate" { params.pointer("/face_plate/slot") } else { params.get("slot") };
    ((d / 2.0).max(0.0), num(slot).unwrap_or(0.0).max(0.0))
}

#[derive(Clone, Copy, Debug)]
struct Hole {
    x: f64,
    y: f64,
    vertical: bool,
}

/// The type's holes, shared by both plates; one that doesn't read is none, so numbers stay.
fn holes(params: &Value) -> Vec<Option<Hole>> {
    let all = params.get("holes").and_then(Value::as_array).into_iter().flatten().take(MAX_HOLES);
    all.map(|h| Some(Hole { x: num(h.get("x"))?, y: num(h.get("y"))?, vertical: h.get("vertical").and_then(Value::as_bool).unwrap_or(false) }))
        .collect()
}

/// The slot direction Slot Direction shows: the holes' (they all turn together), or `fallback`
/// while there are none.
pub(crate) fn vertical(params: &Value, fallback: bool) -> bool {
    params.pointer("/holes/0").map_or(fallback, |h| h.get("vertical").and_then(Value::as_bool).unwrap_or(false))
}

/// The ends of a slot's centre segment (both the centre for a round hole).
fn slot_ends(h: &Hole, slot: f64) -> [[f64; 2]; 2] {
    let a = slot / 2.0;
    if h.vertical { [[h.x, h.y - a], [h.x, h.y + a]] } else { [[h.x - a, h.y], [h.x + a, h.y]] }
}

/// A hole's or slot's outline, mm.
fn slot_outline(h: &Hole, r: f64, slot: f64) -> Vec<[f64; 2]> {
    let [a, b] = slot_ends(h, slot);
    let turn = if h.vertical { FRAC_PI_2 } else { 0.0 };
    let mut pts = Vec::with_capacity(34);
    for (c, start) in [(b, turn - FRAC_PI_2), (a, turn + FRAC_PI_2)] {
        for k in 0..=16 {
            let t = start + PI * f64::from(k) / 16.0;
            pts.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
    }
    pts
}

/// The section's loops from an inspect reply (plate mm).
fn section(inspect: Option<&Value>) -> Vec<Vec<[f64; 2]>> {
    let loops = inspect.and_then(|i| i.get("section")).and_then(Value::as_array).into_iter().flatten();
    loops.map(|l| l.as_array().into_iter().flatten().filter_map(|q| Some([q.get(0)?.as_f64()?, q.get(1)?.as_f64()?])).collect()).collect()
}

fn bounds(points: impl Iterator<Item = [f64; 2]>) -> Option<([f64; 2], [f64; 2])> {
    let (lo, hi) = points
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])]));
    lo.iter().chain(&hi).all(|v| v.is_finite()).then_some((lo, hi))
}

/// The section edge nearest `at` across (an x, among the upright edges) or up and down (a y,
/// among the level ones), of those the line through the hole meets (`along` within their span).
fn nearest_edge(section: &[Vec<[f64; 2]>], across: bool, at: f64, along: f64) -> Option<f64> {
    let (i, j) = if across { (0, 1) } else { (1, 0) };
    let edges = section.iter().flat_map(|l| l.iter().zip(l.iter().cycle().skip(1)));
    edges
        .filter(|(a, b)| (a[i] - b[i]).abs() < 1e-4 && a[j].min(b[j]) <= along && along <= a[j].max(b[j]))
        .map(|(a, _)| a[i])
        .min_by(|e, f| (e - at).abs().total_cmp(&(f - at).abs()))
}

/// The hole a dimension key `hN.x` / `hN.y` is on (0-based) and whether it is the y.
fn hole_key(key: &str) -> Option<(usize, bool)> {
    let (n, axis) = key.strip_prefix('h')?.split_once('.')?;
    Some((n.parse::<usize>().ok()?.checked_sub(1)?, axis == "y"))
}

/// The dimensions of the plate being edited: width `w`, height `h`, its edges to the section's
/// `x0`, `x1`, `y0`, `y1`, the corner chamfer `cor` (when there is one), and each hole's
/// position `hN.x` / `hN.y` from the nearest section edge its centre lines meet, else from the
/// nearest plate edge.
pub fn dims(params: &Value, face: bool, section: &[Vec<[f64; 2]>]) -> Vec<Dim> {
    let Some(p) = plate(params, face) else { return Vec::new() };
    let d = |key: &str, value: f64, from: [f64; 2], to: [f64; 2]| Dim { key: key.into(), value, from, to };
    let mut out = vec![d("w", p.x1 - p.x0, [p.x0, p.y0], [p.x1, p.y0]), d("h", p.y1 - p.y0, [p.x0, p.y0], [p.x0, p.y1])];
    if let Some((lo, hi)) = bounds(section.iter().flatten().copied()) {
        out.push(d("x0", lo[0] - p.x0, [p.x0, p.y1], [lo[0], p.y1]));
        out.push(d("x1", p.x1 - hi[0], [hi[0], p.y1], [p.x1, p.y1]));
        out.push(d("y0", lo[1] - p.y0, [p.x1, p.y0], [p.x1, lo[1]]));
        out.push(d("y1", p.y1 - hi[1], [p.x1, hi[1]], [p.x1, p.y1]));
    }
    let c = p.corner.min((p.x1 - p.x0) / 2.0).min((p.y1 - p.y0) / 2.0);
    if c > 0.0 {
        out.push(d("cor", p.corner, [p.x0 + c, p.y0], [p.x0, p.y0 + c]));
    }
    let nearer = |at: f64, a: f64, b: f64| if (at - a).abs() <= (b - at).abs() { a } else { b };
    for (n, h) in holes(params).iter().enumerate() {
        let Some(h) = h else { continue };
        let ex = nearest_edge(section, true, h.x, h.y).unwrap_or_else(|| nearer(h.x, p.x0, p.x1));
        let ey = nearest_edge(section, false, h.y, h.x).unwrap_or_else(|| nearer(h.y, p.y0, p.y1));
        out.push(d(&format!("h{}.x", n + 1), (h.x - ex).abs(), [ex, h.y], [h.x, h.y]));
        out.push(d(&format!("h{}.y", n + 1), (h.y - ey).abs(), [h.x, ey], [h.x, h.y]));
    }
    out
}

/// Set dimension `dim` to `value` (mm): `w` moves the right edge, `h` the bottom one (the top
/// stays, as in the prototype), `x0`… the plate edge it names, `cor` sets the corner chamfer and
/// a hole's moves that hole. A plate left under 1 mm, or a value out of range, is refused and
/// the parameters stay as they were.
pub fn apply_dim(params: &mut Value, face: bool, dim: &Dim, value: f64) -> Result<(), String> {
    let hole = hole_key(&dim.key);
    if !value.is_finite() || value.abs() > 1e6 {
        return Err(tr!("error.end_plate_dim_large").into());
    }
    if matches!(dim.key.as_str(), "w" | "h") && value <= 0.0 {
        return Err(tr!("error.end_plate_dim_positive").into());
    }
    if (hole.is_some() || dim.key == "cor") && value < 0.0 {
        return Err(tr!("error.end_plate_dim_negative").into());
    }
    let Some(p) = plate(params, face) else { return Err(tr!("error.end_plate_dim_positive").into()) };
    let d = value - dim.value;
    let key = plate_key(params, face);
    let mut out = params.clone();
    match (dim.key.as_str(), hole) {
        ("w", _) => put(&mut out, &format!("/{key}/x1"), p.x1 + d),
        ("h", _) => put(&mut out, &format!("/{key}/y0"), p.y0 - d),
        ("x0", _) => put(&mut out, &format!("/{key}/x0"), p.x0 - d),
        ("x1", _) => put(&mut out, &format!("/{key}/x1"), p.x1 + d),
        ("y0", _) => put(&mut out, &format!("/{key}/y0"), p.y0 - d),
        ("y1", _) => put(&mut out, &format!("/{key}/y1"), p.y1 + d),
        ("cor", _) => set_field(&mut out, face, "corner", json!(mm(value))),
        (_, Some((i, y))) => {
            let axis = usize::from(y);
            let away = if dim.to[axis] < dim.from[axis] { -1.0 } else { 1.0 };
            put(&mut out, &format!("/holes/{i}/{}", if y { "y" } else { "x" }), dim.from[axis] + away * value);
        }
        _ => return Err(tr!("error.end_plate_dim_large").into()),
    }
    if plate(&out, face).is_none_or(|q| q.x1 - q.x0 < 1.0 || q.y1 - q.y0 < 1.0) {
        return Err(tr!("error.end_plate_dim_positive").into());
    }
    *params = out;
    Ok(())
}

/// Where a dimension's value is written, and its line stands off what it measures.
fn offset(key: &str) -> Vec2 {
    match key {
        "w" => vec2(0.0, OFF),
        "h" => vec2(-OFF, 0.0),
        "x0" | "x1" => vec2(0.0, -OFF),
        "y0" | "y1" => vec2(OFF, 0.0),
        "cor" => vec2(-OFF, OFF),
        _ => Vec2::ZERO,
    }
}

fn label_rect(d: &Dim, view: &View) -> Rect {
    let at = view.screen(d.from).lerp(view.screen(d.to), 0.5) + offset(&d.key);
    Rect::from_center_size(at, vec2(46.0, 16.0))
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 { ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).distance(p)
}

/// What `at` (screen) is on: a dimension's value, then a hole (the last drawn first), then a
/// plate edge.
pub fn hit(params: &Value, face: bool, view: &View, dims: &[Dim], at: Pos2) -> Option<Hit> {
    if let Some(d) = dims.iter().find(|d| label_rect(d, view).contains(at)) {
        return Some(Hit::Dim(d.key.clone()));
    }
    let (r, slot) = hole_size(params, face);
    let reach = (r as f32 * view.scale).max(6.0) + 3.0;
    for (i, h) in holes(params).iter().enumerate().rev() {
        if let Some(h) = h {
            let [a, b] = slot_ends(h, slot);
            if seg_dist(at, view.screen(a), view.screen(b)) < reach {
                return Some(Hit::Hole(i));
            }
        }
    }
    let p = plate(params, face)?;
    let (lo, hi) = (view.screen([p.x0, p.y0]), view.screen([p.x1, p.y1]));
    let in_y = at.y > hi.y - EDGE_TOL && at.y < lo.y + EDGE_TOL;
    let in_x = at.x > lo.x - EDGE_TOL && at.x < hi.x + EDGE_TOL;
    let sides = [(in_y, at.x - lo.x, Side::X0), (in_y, at.x - hi.x, Side::X1), (in_x, at.y - hi.y, Side::Y1), (in_x, at.y - lo.y, Side::Y0)];
    sides.into_iter().find(|(inside, d, _)| *inside && d.abs() < EDGE_TOL).map(|(.., s)| Hit::Edge(s))
}

/// Move what a drag holds to `at` (plate mm), snapped to whole mm. An edge keeps the plate
/// [`MIN_SIDE`] wide.
fn drag_to(work: &mut Value, face: bool, hit: &Hit, at: [f64; 2]) {
    let at = [at[0].round(), at[1].round()];
    match hit {
        Hit::Hole(i) => {
            put(work, &format!("/holes/{i}/x"), at[0]);
            put(work, &format!("/holes/{i}/y"), at[1]);
        }
        Hit::Edge(side) => {
            let Some(p) = plate(work, face) else { return };
            let (field, v) = match side {
                Side::X0 => ("x0", at[0].min(p.x1 - MIN_SIDE)),
                Side::X1 => ("x1", at[0].max(p.x0 + MIN_SIDE)),
                Side::Y0 => ("y0", at[1].min(p.y1 - MIN_SIDE)),
                Side::Y1 => ("y1", at[1].max(p.y0 + MIN_SIDE)),
            };
            let key = plate_key(work, face);
            put(work, &format!("/{key}/{field}"), v);
        }
        Hit::Dim(_) => {}
    }
}

/// Write `x` mm at `ptr`, where there is a value already.
fn put(v: &mut Value, ptr: &str, x: f64) {
    if let Some(slot) = v.pointer_mut(ptr) {
        *slot = json!(mm(x));
    }
}

/// Add a hole at `at` (plate mm, whole mm), slotted `vertical`: its index, none past the cap.
fn add_hole(params: &mut Value, at: [f64; 2], vertical: bool) -> Option<usize> {
    let m = params.as_object_mut()?;
    let holes = m.entry("holes").or_insert_with(|| json!([]));
    if !holes.is_array() {
        *holes = json!([]);
    }
    let holes = holes.as_array_mut()?;
    if holes.len() >= MAX_HOLES {
        return None;
    }
    holes.push(json!({"x": mm(at[0].round()), "y": mm(at[1].round()), "vertical": vertical}));
    Some(holes.len() - 1)
}

/// A key the sketch took.
fn act(k: &mut EndPlate, key: Key) {
    match key {
        Key::R => {
            let v = !vertical(&k.params, k.canvas.vertical);
            k.canvas.vertical = v;
            set_field(&mut k.params, k.face, "vertical", json!(v));
        }
        Key::F if k.params.get("face_plate").is_some() => {
            k.face = !k.face;
            k.canvas.edit = None;
        }
        Key::H => k.canvas.hole_tool = !k.canvas.hole_tool,
        Key::Delete | Key::Backspace => {
            if let Some(i) = k.canvas.sel.take()
                && let Some(holes) = k.params.get_mut("holes").and_then(Value::as_array_mut)
                && i < holes.len()
            {
                holes.remove(i);
            }
        }
        _ => {}
    }
}

/// Before the app's shortcuts: the sketch's keys while the pointer is over it and no text is being
/// typed, so R, F, H and Delete act on the sketch and not on the model. (S stays the app's
/// command search: H turns the Hole tool on and off.)
pub fn claim_keys(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(Kind::EndPlate(k)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return };
    let over = ctx.input(|i| i.pointer.hover_pos()).zip(k.canvas.rect).is_some_and(|(p, r)| r.contains(p));
    if !over || ctx.text_edit_focused() {
        return;
    }
    for key in KEYS {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
            k.canvas.keys.push(key);
        }
    }
}

/// The camera that fits both plates and the section into `rect`, with room for dimensions.
fn fitted(rect: Rect, params: &Value, section: &[Vec<[f64; 2]>]) -> Camera {
    let mut cam = Camera::default();
    cam.set_view(solidcraft_viewport::StandardView::Top);
    cam.fov = 0.0;
    cam.up = solidcraft_viewport::UpAxis::Z;
    let plates = [plate(params, false), plate(params, true)].into_iter().flatten().flat_map(|p| [[p.x0, p.y0], [p.x1, p.y1]]);
    let (lo, hi) = bounds(section.iter().flatten().copied().chain(plates)).unwrap_or(([-100.0; 2], [100.0; 2]));
    let room = |side: f32| f64::from((side - 3.5 * OFF).max(20.0));
    let scale = (room(rect.width()) / (hi[0] - lo[0]).max(1.0)).min(room(rect.height()) / (hi[1] - lo[1]).max(1.0));
    cam.target.x = (lo[0] + hi[0]) / 2.0;
    cam.target.y = (lo[1] + hi[1]) / 2.0;
    cam.target.z = 0.0;
    cam.distance = f64::from(rect.height().max(1.0)) / (2.0 * scale) / 0.4;
    cam
}

/// The shared navigation, moving the sketch's camera: no orbit, nothing to pick. The dialog
/// this sketch is in covers the view, so the navigation is told nothing covers it meanwhile.
fn navigate(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, response: &egui::Response, cam: &mut Camera) {
    let design = std::mem::replace(&mut app.cam, *cam);
    let perspective = std::mem::replace(&mut app.ui.perspective, false);
    let animation = app.cam_anim.take();
    let pending = app.pending_fit.take();
    let request = app.session.camera.take();
    let free = app.viewport.orbit_free.take();
    let spin = std::mem::replace(&mut app.viewport.spin, false);
    let mouse = app.viewport.mouse;
    let dialog = app.viewport.dialog_rect.take();
    crate::navigation::handle(app, ui, rect, response, crate::navigation::NavCaps { orbit: false, pick: false });
    app.viewport.dialog_rect = dialog;
    app.viewport.mouse = mouse;
    *cam = std::mem::replace(&mut app.cam, design);
    app.ui.perspective = perspective;
    app.cam_anim = animation;
    app.pending_fit = pending;
    app.session.camera = request;
    app.viewport.orbit_free = free;
    app.viewport.spin = spin;
}

fn fmt(v: f64) -> String {
    format!("{}", (v * 10.0).round() / 10.0 + 0.0)
}

fn closed(mut pts: Vec<Pos2>) -> Vec<Pos2> {
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

fn paint_dim(painter: &egui::Painter, view: &View, d: &Dim, ink: egui::Color32, t: &Tokens) {
    let (a, b) = (view.screen(d.from), view.screen(d.to));
    let off = offset(&d.key);
    let label = label_rect(d, view);
    let thin = Stroke::new(1.0, ink);
    if d.key == "cor" {
        painter.line_segment([a.lerp(b, 0.5), label.right_top()], thin);
    } else {
        if off != Vec2::ZERO {
            painter.line_segment([a, a + off * 1.2], Stroke::new(0.6, ink));
            painter.line_segment([b, b + off * 1.2], Stroke::new(0.6, ink));
        }
        let (a, b) = (a + off, b + off);
        painter.line_segment([a, b], thin);
        let along = (b - a).normalized();
        if (b - a).length() > 12.0 {
            for (tip, dir) in [(a, -along), (b, along)] {
                let side = vec2(-dir.y, dir.x) * 2.5;
                painter.add(Shape::convex_polygon(vec![tip, tip - dir * 7.0 + side, tip - dir * 7.0 - side], ink, Stroke::NONE));
            }
        }
    }
    let text = if d.key == "cor" { format!("{} × 45°", fmt(d.value)) } else { fmt(d.value) };
    let galley = painter.layout_no_wrap(text, FontId::monospace(t.font_small), ink);
    let at = label.center() - galley.size() / 2.0;
    painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(2.0), 2.0, t.control_fill);
    painter.galley(at, galley, ink);
}

/// Draw the sketch of `params` (the plate `face`), the hole `sel` and its dimensions picked out.
fn paint(painter: &egui::Painter, view: &View, params: &Value, face: bool, section: &[Vec<[f64; 2]>], shown: &[Dim], sel: Option<usize>) {
    let t = Tokens::get();
    let screen = |pts: Vec<[f64; 2]>| pts.into_iter().map(|q| view.screen(q)).collect::<Vec<_>>();
    let all = holes(params);
    // The other plate under this one: its outline dashed, its holes dotted at its own size.
    if params.get("face_plate").is_some()
        && let Some(o) = plate(params, !face)
    {
        painter.extend(Shape::dashed_line(&closed(screen(outline(&o))), Stroke::new(1.2, t.accent), 7.0, 4.0));
        let (r, slot) = hole_size(params, !face);
        for h in all.iter().flatten() {
            painter.extend(Shape::dashed_line(&closed(screen(slot_outline(h, r, slot))), Stroke::new(1.2, t.text_dim), 2.0, 3.0));
        }
    }
    if let Some(p) = plate(params, face) {
        let fill = t.accent.gamma_multiply(if face { 0.1 } else { 0.2 });
        painter.add(Shape::convex_polygon(screen(outline(&p)), fill, Stroke::new(1.5, t.accent)));
    }
    for l in section {
        painter.extend(Shape::dashed_line(&closed(screen(l.clone())), Stroke::new(1.5, t.sketch_construction), 6.0, 3.0));
    }
    let (r, slot) = hole_size(params, face);
    for (i, h) in all.iter().enumerate() {
        let Some(h) = h else { continue };
        let on = sel == Some(i);
        let stroke = if on { Stroke::new(2.4, t.accent) } else { Stroke::new(1.4, t.text) };
        let pts = screen(slot_outline(h, r, slot));
        let top_right = pts.iter().fold(pos2(f32::MIN, f32::MAX), |m, q| pos2(m.x.max(q.x), m.y.min(q.y)));
        painter.add(Shape::convex_polygon(pts, t.control_fill, stroke));
        let e = (r as f32 * view.scale) + 4.0;
        for c in slot_ends(h, slot).map(|q| view.screen(q)) {
            painter.line_segment([c - vec2(e, 0.0), c + vec2(e, 0.0)], Stroke::new(0.8, t.text_dim));
            painter.line_segment([c - vec2(0.0, e), c + vec2(0.0, e)], Stroke::new(0.8, t.text_dim));
        }
        painter.text(top_right, egui::Align2::LEFT_BOTTOM, (i + 1).to_string(), FontId::proportional(t.font_micro), t.text_dim);
    }
    for d in shown {
        paint_dim(painter, view, d, if hole_key(&d.key).is_some() { t.accent } else { t.dimension }, &t);
    }
}

/// The sketch in the editor: its tool row, the canvas and its hint. Every finished edit changes
/// `k.params` once.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui, k: &mut EndPlate) {
    let t = Tokens::get();
    let section = section(k.inspect.as_ref());
    let mut tool = usize::from(k.canvas.hole_tool);
    segmented(ui, &mut tool, &[tr!(app, "ui.select"), tr!(app, "ui.hole")], Default::default());
    k.canvas.hole_tool = tool == 1;
    ui.horizontal(|ui| {
        if button(ui, tr!(app, "ui.fit"), Button::Small).clicked() {
            k.canvas.cam = None;
        }
        if k.canvas.sel.is_some() && button(ui, tr!(app, "ui.delete"), Button::Small).clicked() {
            act(k, Key::Delete);
        }
    });
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, width.clamp(240.0, 420.0)), Sense::click_and_drag());
    k.canvas.rect = Some(rect);
    for key in std::mem::take(&mut k.canvas.keys) {
        act(k, key);
    }
    let count = holes(&k.params).len();
    k.canvas.sel = k.canvas.sel.filter(|&i| i < count);
    let shown = |params: &Value, face: bool, sel: Option<usize>| -> Vec<Dim> {
        dims(params, face, &section).into_iter().filter(|d| hole_key(&d.key).is_none_or(|(i, _)| Some(i) == sel)).collect()
    };
    let mut cam = k.canvas.cam.unwrap_or_else(|| fitted(rect, &k.params, &section));
    let mut view = View::of(&cam, rect);
    let before = shown(&k.params, k.face, k.canvas.sel);
    // A drag on a hole or an edge is the sketch's; any other goes to the navigation.
    if response.drag_started_by(PointerButton::Primary)
        && let Some(at) = ui.input(|i| i.pointer.press_origin())
        && let Some(h @ (Hit::Hole(_) | Hit::Edge(_))) = hit(&k.params, k.face, &view, &before, at)
    {
        if let Hit::Hole(i) = h {
            k.canvas.sel = Some(i);
        }
        k.canvas.drag = Some((h, k.params.clone()));
    }
    if k.canvas.drag.is_none() {
        navigate(app, ui, rect, &response, &mut cam);
        view = View::of(&cam, rect);
    }
    k.canvas.cam = Some(cam);
    let pointer = response.interact_pointer_pos();
    if let (Some((h, work)), Some(at)) = (&mut k.canvas.drag, pointer)
        && response.dragged()
    {
        drag_to(work, k.face, h, view.plate(at));
    }
    if !response.dragged()
        && let Some((_, work)) = k.canvas.drag.take()
        && work != k.params
    {
        k.params = work;
    }
    let edit_id = ui.scope_id().with("end_plate_dim");
    if response.clicked()
        && let Some(at) = pointer
    {
        k.canvas.error = None;
        match hit(&k.params, k.face, &view, &before, at) {
            Some(Hit::Dim(key)) => {
                let value = before.iter().find(|d| d.key == key).map_or(0.0, |d| d.value);
                k.canvas.edit = Some((key, fmt(value), false));
            }
            Some(Hit::Hole(i)) => k.canvas.sel = Some(i),
            Some(Hit::Edge(_)) => {}
            None if k.canvas.hole_tool => {
                let v = vertical(&k.params, k.canvas.vertical);
                k.canvas.sel = add_hole(&mut k.params, view.plate(at), v).or(k.canvas.sel);
            }
            None => k.canvas.sel = None,
        }
    }
    let drawn = k.canvas.drag.as_ref().map_or(&k.params, |(_, w)| w);
    let dims_now = shown(drawn, k.face, k.canvas.sel);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, t.radius_sm, t.control_fill);
    paint(&painter, &view, drawn, k.face, &section, &dims_now, k.canvas.sel);
    if k.canvas.hole_tool
        && k.canvas.drag.is_none()
        && let Some(at) = response.hover_pos()
    {
        let [x, y] = view.plate(at);
        let ghost = Hole { x: x.round(), y: y.round(), vertical: vertical(&k.params, k.canvas.vertical) };
        let (r, slot) = hole_size(&k.params, k.face);
        let pts = closed(slot_outline(&ghost, r, slot).into_iter().map(|q| view.screen(q)).collect());
        painter.extend(Shape::dashed_line(&pts, Stroke::new(1.2, t.accent), 4.0, 3.0));
    }
    // The dimension being typed, over its value. Enter and Esc are its own while it is open:
    // they don't also run OK or Cancel. Clicking elsewhere takes the value too.
    if let Some((key, mut text, had_focus)) = k.canvas.edit.take()
        && let Some(d) = dims_now.iter().find(|d| d.key == key)
    {
        let (enter, escape) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::Enter), i.consume_key(egui::Modifiers::NONE, Key::Escape)));
        let field = ui.place(
            label_rect(d, &view).expand2(vec2(14.0, 3.0)),
            egui::TextEdit::singleline(&mut text).id(edit_id).font(FontId::monospace(t.font_small)),
        );
        // The box takes the keyboard once it is there to take it.
        if !had_focus {
            field.request_focus();
        }
        if !(escape || enter || field.lost_focus()) {
            k.canvas.edit = Some((key, text, had_focus || field.has_focus()));
        } else {
            ui.memory_mut(|m| m.surrender_focus(edit_id));
            if !escape {
                let applied =
                    app.session.doc.eval(&text, expr::Kind::Length).map_err(|e| e.to_string()).and_then(|v| apply_dim(&mut k.params, k.face, d, v));
                k.canvas.error = applied.err();
            }
        }
    }
    crate::ui_kit::text(ui, tr!(app, "ui.end_plate.canvas_hint"), crate::ui_kit::Text::Hint("end_plate_canvas"));
    if let Some(e) = &k.canvas.error {
        status_line(ui, e, StatusTone::Warning);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An IPE 120's section, plate mm: 120 deep, 64 wide, 6.3 flanges, 4.4 web.
    fn ibeam() -> Vec<Vec<[f64; 2]>> {
        let (b, h, tf, tw) = (32.0, 60.0, 6.3, 2.2);
        vec![vec![
            [-b, -h],
            [b, -h],
            [b, -h + tf],
            [tw, -h + tf],
            [tw, h - tf],
            [b, h - tf],
            [b, h],
            [-b, h],
            [-b, h - tf],
            [-tw, h - tf],
            [-tw, -h + tf],
            [-b, -h + tf],
        ]]
    }

    fn params() -> Value {
        json!({
            "plate": {"x0": "-60 mm", "x1": "60 mm", "y0": "-80 mm", "y1": "80 mm", "thickness": "10 mm"},
            "holes": [{"x": "0 mm", "y": "72 mm"}],
            "bolt": "16 mm",
            "slot": "0 mm",
        })
    }

    fn dim(params: &Value, section: &[Vec<[f64; 2]>], key: &str) -> Dim {
        dims(params, false, section).into_iter().find(|d| d.key == key).unwrap_or_else(|| panic!("no dimension {key}"))
    }

    #[test]
    fn width_dimension_moves_the_right_edge() {
        let mut p = params();
        let w = dim(&p, &[], "w");
        assert_eq!(w.value, 120.0);
        apply_dim(&mut p, false, &w, 180.0).unwrap();
        assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-60 mm"), Some("120 mm")));
        // A width of nothing is refused, and the plate is left as it was.
        let w = dim(&p, &[], "w");
        assert!(apply_dim(&mut p, false, &w, 0.0).is_err());
        assert_eq!(p["plate"]["x1"], "120 mm");
    }

    #[test]
    fn hole_dimension_to_the_section_edge() {
        let mut p = params();
        // The hole above the top flange: measured from the flange's outer edge (y 60), not from
        // the web's line or the plate's top edge.
        let d = dim(&p, &ibeam(), "h1.y");
        assert!((d.value - 12.0).abs() < 1e-9, "{d:?}");
        assert_eq!((d.from, d.to), ([0.0, 60.0], [0.0, 72.0]));
        apply_dim(&mut p, false, &d, 20.0).unwrap();
        assert_eq!(p["holes"][0]["y"], "80 mm");
        // Across, no section edge meets the hole's line: the nearest plate edge.
        let d = dim(&p, &ibeam(), "h1.x");
        assert_eq!((d.value, d.from, d.to), (60.0, [-60.0, 80.0], [0.0, 80.0]));
    }

    #[test]
    fn hit_finds_a_hole_before_the_plate_edge() {
        let mut p = params();
        p["holes"] = json!([{"x": "-57 mm", "y": "0 mm"}]);
        let view = View { scale: 1.0, pan: egui::vec2(200.0, 200.0) };
        // The plate's left edge is at x 140 on screen, the hole's centre 3 px in from it.
        assert_eq!(hit(&p, false, &view, &[], egui::pos2(141.0, 200.0)), Some(Hit::Hole(0)));
        assert_eq!(hit(&p, false, &view, &[], egui::pos2(140.0, 150.0)), Some(Hit::Edge(Side::X0)));
        assert_eq!(hit(&p, false, &view, &[], egui::pos2(200.0, 120.0)), Some(Hit::Edge(Side::Y1)));
        assert_eq!(hit(&p, false, &view, &[], egui::pos2(200.0, 200.0)), None);
    }

    /// The sketch in the open editor, as a hand drives it: a click on the width opens its value,
    /// typing sets it, a drag moves the right edge, H and a click add a hole, and the wheel
    /// zooms the sketch (not the model) although the dialog covers the view.
    #[test]
    fn end_plate_sketch_takes_clicks_typing_drags_keys_and_the_wheel() {
        let mut h = crate::scenario::Harness::new();
        for (c, p) in [
            ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
            ("sketch.options", json!({"sketch_3d": true})),
            ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
            ("sketch.finish", json!({})),
            (
                "frame.member",
                json!({"sketch": "Post path", "body_name": "Post", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}),
            ),
            ("select.set", json!({"items": [{"type": "face", "body": "Post", "point": [18.5, 0, 300]}]})),
        ] {
            let r = h.call("engine.execute", json!({"command": c, "params": p}));
            assert_eq!(r["ok"], true, "{c}: {r}");
        }
        let r = h.call("ui.start", json!({"command": "frame.end_plate"}));
        assert!(h.app.dialog.is_some(), "{r}");
        h.frames_after_preview(30);
        assert!(h.app.dialog.is_some(), "{:?}", h.app.status);
        let canvas = |h: &crate::scenario::Harness, at: &str| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::EndPlate(k)) => (k.params.clone(), k.canvas.clone(), section(k.inspect.as_ref())),
            k => panic!("{at}: {k:?} {:?}", h.app.status),
        };
        let (p, c, s) = canvas(&h, "step 1");
        assert_eq!(p["plate"]["x1"], "40 mm", "{p}");
        let (rect, cam) = (c.rect.unwrap(), c.cam.unwrap());
        let view = View::of(&cam, rect);
        let w = dims(&p, false, &s).into_iter().find(|d| d.key == "w").unwrap();
        let at = label_rect(&w, &view).center();
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(3);
        assert!(canvas(&h, "step 2").1.edit.is_some(), "the click opens the width's value");
        h.step(&json!({"key": "A", "ctrl": true})).unwrap();
        h.step(&json!({"text": "100"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames_after_preview(5);
        let (p, ..) = canvas(&h, "step 3");
        assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-40 mm"), Some("60 mm")), "{p}");
        assert!(h.app.dialog.is_some(), "Enter in the value doesn't also run OK");
        // Drag the right edge 10 mm further out.
        let (from, to) = (view.screen([60.0, 0.0]), view.screen([70.0, 0.0]));
        h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]]})).unwrap();
        h.frames_after_preview(5);
        assert_eq!(canvas(&h, "step 4").0["plate"]["x1"], "70 mm");
        // H, then a click on the plate: a hole there.
        let spot = view.screen([-30.0, 30.0]);
        h.step(&json!({"move": [spot.x, spot.y]})).unwrap();
        h.step(&json!({"key": "H"})).unwrap();
        h.step(&json!({"click": [spot.x, spot.y]})).unwrap();
        h.frames(3);
        assert_eq!(canvas(&h, "step 5").0["holes"], json!([{"x": "-30 mm", "y": "30 mm", "vertical": false}]));
        // The wheel zooms the sketch and leaves the model's camera.
        let model = h.app.cam;
        h.call("ui.scroll", json!({"x": spot.x, "y": spot.y, "delta": 120}));
        h.frames(5);
        assert_ne!(canvas(&h, "step 6").1.cam.unwrap().distance, cam.distance, "the wheel zooms the sketch");
        assert_eq!(h.app.cam, model);
    }

    #[test]
    fn end_plate_keys_turn_the_slots_switch_plate_and_delete_the_hole() {
        let mut k = EndPlate { params: params(), ..EndPlate::default() };
        // F does nothing without a face plate.
        act(&mut k, Key::F);
        assert!(!k.face);
        crate::dialogs_end_plate::set_face_plate(&mut k.params, true);
        act(&mut k, Key::F);
        assert!(k.face);
        act(&mut k, Key::R);
        assert_eq!(k.params["holes"][0]["vertical"], true);
        act(&mut k, Key::R);
        assert_eq!(k.params["holes"][0]["vertical"], false);
        k.canvas.sel = Some(0);
        act(&mut k, Key::Delete);
        assert_eq!(k.params["holes"], json!([]));
        // With no holes, R turns the direction new holes take.
        act(&mut k, Key::R);
        assert!(k.canvas.vertical);
    }

    #[test]
    fn end_plate_drags_snap_to_whole_mm_and_new_holes_take_the_shown_direction() {
        let mut p = params();
        drag_to(&mut p, false, &Hit::Hole(0), [10.4, -20.6]);
        assert_eq!((&p["holes"][0]["x"], &p["holes"][0]["y"]), (&json!("10 mm"), &json!("-21 mm")));
        // An edge stops 10 mm short of the opposite one.
        drag_to(&mut p, false, &Hit::Edge(Side::X1), [-100.0, 0.0]);
        assert_eq!(p["plate"]["x1"], "-50 mm");
        // With no holes, a new hole takes the direction kept for it; after that, the holes'.
        p["holes"] = json!([]);
        assert!(vertical(&p, true));
        assert_eq!(add_hole(&mut p, [5.2, 7.0], true), Some(0));
        assert_eq!(p["holes"][0], json!({"x": "5 mm", "y": "7 mm", "vertical": true}));
        assert!(vertical(&p, false));
    }
}
