//! A feature's own values on the model while Edit Dimensions shows them (#6642), next to its
//! sketch's dimensions (`crate::browser::dims_overlay`).
//!
//! An extrude's Distance and Distance 2 are dimension lines along the extrude, beside its profile,
//! drawn as every dimension over the model is (the shared line, arrow, font and value box of
//! `crate::dim_view`); the arrow at the line's end is a handle. Its maths (where the line stands,
//! the handle, the grips) is `cad_geom::dimension`'s: this module only draws. Dragging
//! the arrow changes the distance in steps of the dimension step (Preferences › Sketch), or
//! freely with Ctrl/Cmd; letting go changes the feature's input, one undo step. The feature's other
//! values (a fillet's radius, a chamfer's distance, a taper angle) are listed by the feature's
//! face or edge. A click on a value or an arrowhead opens a box that takes a number, a unit, an
//! expression or a parameter name: Enter changes the value through `parameters.change`, one undo
//! step, and Escape leaves it as it was.
//!
//! A value that reads a parameter by its bare name (`depth`, or `depth` reading `base` that is a
//! number) drags that parameter: every feature that reads it follows. A value that is any other
//! expression has no handle to drag, so a drag never replaces what it reads.
//!
//! A hole's depth is a dimension line along the hole too. A picked face that a value moves (an
//! extrude's end face, a face of a hole) carries a 3D arrow square to it: pulling the arrow drags
//! that value, as its dimension's arrowhead does. The arrow, not the face, is the handle: a drag on
//! the face itself still starts an Extrude (`crate::drag_extrude`). The dimensions of the
//! feature's sketch that Edit Dimensions shows (`crate::browser::sketch_dims`) drag by their
//! arrowheads the same way ([`Grip`]): a length along what it measures, a radius or diameter
//! straight out, an angle about its vertex.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::thread::LocalKey;

use cad_values::Vec3;
use egui::{Align2, Color32, CursorIcon, Painter, Pos2, Rect, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind;
use solidcraft_engine::doc::{Direction, FeatureKind, ModelState};
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// How near the pointer must be to an arrowhead to take it (screen points).
const GRAB_PX: f32 = 9.0;
/// The arrowhead at a dimension's moving end, which is the handle: the shared dimension arrow
/// (`icons::markers::dimension_arrow`), this long (screen points).
const ARROW_PX: f32 = 9.0;
/// How far a dimension line stands off the profile, so it does not lie on the model's edge.
const STANDOFF_PX: f32 = 26.0;
/// The least a handle stands off where its distance starts, so a short one still has one to grab.
const STUB_PX: f32 = 30.0;
/// A face's 3D arrow: its shaft and head lengths and its head's radius (screen points).
const SHAFT_PX: f64 = 34.0;
const HEAD_PX: f64 = 16.0;
const HEAD_RADIUS_PX: f64 = 6.5;
/// How many sides the 3D arrow's head is drawn with.
const HEAD_SIDES: usize = 16;
/// The radius of an angle's arc (screen points).
const ARC_PX: f64 = 40.0;
/// The values without a dimension line: how far left of their face or edge the list ends (the
/// menu a selection opens sits to the right of the pointer), and the step between rows.
const LIST_PX: f32 = 22.0;
const ROW_PX: f32 = 18.0;
/// The least a drag gives a value that must stay above zero ([`above_zero`]) when nothing snaps it
/// to a step: millimetres, or degrees for an angle.
const LEAST_FREE: f64 = 0.01;
/// The widest the box to type a value in grows (screen points).
const EDIT_W: f32 = 220.0;

/// One of the feature's input values (`parameters.list`'s rows of source `feature`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Input {
    /// The parameter that holds it, which `parameters.change` takes.
    pub name: String,
    /// What the feature's window calls it ("Distance", "Radius").
    pub label: &'static str,
    pub expression: String,
    /// Millimetres for a length, degrees for an angle.
    pub value: f64,
    pub kind: Kind,
}

/// A value drawn as a dimension line: it starts at `from` and its moving end is `base + dir * t`
/// for `t = value / per`. `per` is 2 for a symmetric extrude's whole distance.
#[derive(Clone, Debug)]
struct Line {
    from: Vec3,
    base: Vec3,
    dir: Vec3,
    per: f64,
    /// How far the line stands off the profile.
    off: Vec3,
    /// It spans both sides of `base` (a symmetric extrude): its far end moves too.
    both: bool,
    /// A faint line along the model from its end back to where it starts (a chamfer's distance
    /// runs from the sharp corner the chamfer cut away, which no longer exists).
    trace: bool,
}

/// An angle drawn as an arc about `center`: from the unit `from` turned about the unit `axis` by
/// the value, `radius` from the centre.
#[derive(Clone, Debug)]
struct Arc {
    center: Vec3,
    from: Vec3,
    axis: Vec3,
    radius: f64,
}

/// How a dragged value follows the pointer.
#[derive(Clone, Debug)]
pub(crate) enum Way {
    /// Along the line through `base` in the unit direction `dir`; the value grows `per` times the
    /// millimetres the pointer moves.
    Along { base: Vec3, dir: Vec3, per: f64 },
    /// About the unit `axis` through `center`, in degrees; `sign` is 1 when a counter-clockwise
    /// turn (seen from the tip of `axis`) grows the value, -1 when it shrinks it.
    Turn { center: Vec3, axis: Vec3, sign: f64 },
}

/// An arrowhead of a sketch dimension shown over the model that drags its value
/// (`crate::browser::sketch_dims` makes them; `crate::dim_view::model_grips_at` keeps them, per model view).
#[derive(Clone, Debug)]
pub(crate) struct Grip {
    /// The dimension's parameter, and its expression.
    pub name: String,
    pub expression: String,
    /// Millimetres for a length, degrees for an angle.
    pub value: f64,
    pub kind: Kind,
    pub way: Way,
    /// The arrowhead's tip on the screen and which way it points.
    pub tip: Pos2,
    pub toward: egui::Vec2,
}

/// A face's 3D arrow, square to a face the value moves: pulling it drags the value.
#[derive(Clone, Debug)]
struct Pull {
    input: Input,
    /// The arrow's foot on the face and the unit direction that grows the value.
    at: Vec3,
    dir: Vec3,
    per: f64,
    /// Its foot and tip on the screen.
    foot: Pos2,
    tip: Pos2,
    /// It drags one of the sketch's dimensions (a side face): a click on it opens no box.
    sketch: bool,
    /// It stands off the face and points onto it, its tip at `at` (a fillet's round, whose arrow
    /// points in); else it stands on the face and points out from it.
    onto: bool,
}

impl Pull {
    /// The arrow's tail and tip in the model, `len` long.
    fn ends(&self, len: f64) -> (Vec3, Vec3) {
        if self.onto { (self.at - self.dir * len, self.at) } else { (self.at, self.at + self.dir * len) }
    }
}

/// A value as drawn this frame.
#[derive(Clone, Debug)]
struct Shown {
    input: Input,
    line: Option<Line>,
    arc: Option<Arc>,
    /// The arrowhead's tip and which way it points on screen.
    tip: Option<(Pos2, egui::Vec2)>,
    /// The value's box.
    text: Rect,
}

#[derive(Clone, Debug)]
struct Drag {
    /// The value shown moving (a feature's or a sketch dimension's parameter), and the parameter
    /// the drag changes: the same one, or the parameter it reads by name.
    shown: String,
    target: String,
    kind: Kind,
    way: Way,
    start: f64,
    /// [`Way::Along`]: where along the line the pointer took the handle (mm from its base).
    press: f64,
    /// [`Way::Turn`]: the unit direction from the centre to the pointer at the last move that had
    /// one; `None` after a move that had none (the pointer over the centre or off the plane).
    from: Option<Vec3>,
    /// [`Way::Turn`]: the turn added up move by move since the press (degrees), so a drag past a
    /// half turn goes on past it.
    turned: f64,
    step: f64,
    live: f64,
    /// The last move was free of the step (Ctrl/Cmd), so the value keeps its full precision.
    free: bool,
    /// The feature cannot have the value at zero or below ([`above_zero`]): the drag stops short.
    positive: bool,
}

/// The box a click opened to type a value in.
#[derive(Clone, Debug)]
struct Edit {
    feature: u64,
    input: Input,
    text: String,
    /// The text the box opened with: Enter on it unchanged changes nothing.
    opened: String,
    at: Pos2,
    focused: bool,
}

/// What one model view drew: each view (a tile of a split layout) keeps its own, so a click is
/// tested against the values of the view it landed in.
#[derive(Clone, Debug)]
struct Drawn {
    /// The view's rectangle on screen.
    view: Rect,
    /// The frame it was drawn in; older drawings (a view closed since) are dropped.
    frame: u64,
    shown: Vec<Shown>,
    pulls: Vec<Pull>,
}

/// What lies under the pointer.
#[derive(Clone, Debug)]
enum Hit {
    /// A feature value, and whether on its arrowhead.
    Value(Shown, bool),
    /// A face's 3D arrow.
    Pull(Pull),
    /// A sketch dimension's arrowhead.
    Sketch(Grip),
}

impl Hit {
    /// The parameter of the value under the pointer, and whether it is a handle to drag.
    fn name(&self) -> (String, bool) {
        match self {
            Hit::Value(s, arrow) => (s.input.name.clone(), *arrow),
            Hit::Pull(p) => (p.input.name.clone(), true),
            Hit::Sketch(g) => (g.name.clone(), true),
        }
    }
}

/// What was found in one built model, by key; dropped once another model is built.
type PerModel<K, V> = RefCell<(std::sync::Weak<ModelState>, BTreeMap<K, V>)>;

/// What `kept` holds for `key`, found in this same model `st`.
fn known<K: Ord, V: Clone>(kept: &'static LocalKey<PerModel<K, V>>, st: &std::sync::Arc<ModelState>, key: &K) -> Option<V> {
    kept.with(|c| {
        let c = c.borrow();
        if std::ptr::eq(c.0.as_ptr(), std::sync::Arc::as_ptr(st)) { c.1.get(key).cloned() } else { None }
    })
}

/// Keep `value` for `key`, found in model `st`.
fn keep<K: Ord, V>(kept: &'static LocalKey<PerModel<K, V>>, st: &std::sync::Arc<ModelState>, key: K, value: V) {
    kept.with(|c| {
        let mut c = c.borrow_mut();
        if !std::ptr::eq(c.0.as_ptr(), std::sync::Arc::as_ptr(st)) {
            *c = (std::sync::Arc::downgrade(st), BTreeMap::new());
        }
        c.1.insert(key, value);
    });
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
    /// The value whose handle the pointer is over, lit in the accent colour, with the view the
    /// pointer is in and the frame it was seen there ([`remember_hover`]).
    static HOVER: RefCell<Option<(Rect, u64, String)>> = const { RefCell::new(None) };
    /// Which points of a sketch a dimension moves ([`moving_points`]), by sketch and parameter,
    /// for the model they were found in.
    static MOVES: PerModel<(u64, String), Option<Vec<bool>>> = const { RefCell::new((std::sync::Weak::new(), BTreeMap::new())) };
    /// Where each hole enters the model ([`hole_entry`]), for the model it was found in.
    static ENTRIES: PerModel<u64, Option<f64>> = const { RefCell::new((std::sync::Weak::new(), BTreeMap::new())) };
    /// The first flat face each chamfer made ([`chamfer_face`]): its body and number.
    static CHAMFERS: PerModel<u64, Option<(String, usize)>> = const { RefCell::new((std::sync::Weak::new(), BTreeMap::new())) };
    /// A click on a face or edge whose body's face names are not worked out yet, with the
    /// selection it made: its values show once they are ([`show_waiting`]).
    static WAITING: RefCell<Option<(solidcraft_engine::Sel, Vec<solidcraft_engine::Sel>)>> = const { RefCell::new(None) };
}

/// Keep what the view `view` drew in `frame` (none: it drew nothing), dropping drawings older
/// than the frame before.
fn remember(view: Rect, frame: u64, shown: Vec<Shown>, pulls: Vec<Pull>) {
    DRAWN.with(|d| {
        let mut d = d.borrow_mut();
        d.retain(|x| x.view != view && x.frame.saturating_add(1) >= frame);
        if !shown.is_empty() || !pulls.is_empty() {
            d.push(Drawn { view, frame, shown, pulls });
        }
    });
}

/// Keep which handle the pointer is over in the view `view` (none: it is over none there). Every
/// view of a split layout draws in turn, so one the pointer is not in leaves another's alone,
/// unless that one is gone: it was last seen before the frame before.
fn remember_hover(view: Rect, frame: u64, name: Option<String>) {
    HOVER.with(|h| {
        let mut h = h.borrow_mut();
        if let Some(name) = name {
            *h = Some((view, frame, name));
        } else if h.as_ref().is_some_and(|(v, seen, _)| *v == view || seen.saturating_add(1) < frame) {
            *h = None;
        }
    });
}

/// A model point or direction as `cad-geom` takes it.
fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A screen point or offset as `cad-geom` takes it, and back.
fn scr(v: egui::Vec2) -> [f64; 2] {
    [f64::from(v.x), f64::from(v.y)]
}
fn pos(p: [f64; 2]) -> Pos2 {
    egui::pos2(p[0] as f32, p[1] as f32)
}

/// Where along the line through `base` in direction `dir` (unit length) the pointer ray `(o, d)`
/// passes nearest, as the distance from `base`: the kernel's closest points of the two lines.
fn along(o: Vec3, d: Vec3, base: Vec3, dir: Vec3) -> Option<f64> {
    solidcraft_kernel::lines::line_line_closest(arr(o), arr(d), arr(base), arr(dir)).map(|(_, s)| s)
}

/// `value` on the dimension step, or as it is when `free` or the step is not a step.
fn snapped(value: f64, step: f64, free: bool) -> f64 {
    if free || !step.is_finite() || step <= 0.0 { value } else { (value / step).round() * step }
}

/// Does feature `id` refuse its values at zero and below: a fillet, a chamfer and a hole (whose
/// depth is all that shows, [`inputs`])? An extrude's Distance goes negative, to its other side.
fn above_zero(app: &SolveApp, id: u64) -> bool {
    let kind = app.session.doc.feature(id).map(|f| &f.kind);
    matches!(kind, Some(FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::Hole { .. }))
}

/// The least a drag gives a value that must stay above zero: one step, or [`LEAST_FREE`] when it
/// is free of the step.
fn least(step: f64, free: bool) -> f64 {
    if free || !step.is_finite() || step <= 0.0 { LEAST_FREE } else { step }
}

/// How many parameters a bare name may pass through before a drag gives up on finding a number.
const NAME_CHAIN: usize = 8;

/// The parameter a drag on value `own`, written `expression`, changes: `own` when it is a number;
/// else, when it is a bare parameter name, that parameter (or the one it names in turn) once one
/// is a number. `None` for any other expression: a drag never replaces what it reads.
pub(crate) fn drag_target(doc: &solidcraft_engine::doc::Document, own: &str, expression: &str) -> Option<String> {
    if solidcraft_engine::doc::expr::is_literal(expression) {
        return Some(own.to_string());
    }
    let mut name = expression.trim().to_string();
    for _ in 0..NAME_CHAIN {
        let (found, written) = named(doc, &name)?;
        if solidcraft_engine::doc::expr::is_literal(&written) {
            return Some(found);
        }
        name = written.trim().to_string();
    }
    None
}

/// The value `name` names and its expression: a parameter of the design, else a feature's value
/// someone can change (another extrude's Distance, read by its name), as `parameters.change`
/// takes either.
fn named(doc: &solidcraft_engine::doc::Document, name: &str) -> Option<(String, String)> {
    if let Some(p) = doc.param(name) {
        return Some((p.name.clone(), p.expr.clone()));
    }
    // Only a bare name can be one: an expression (`width * 2`) never is, and the feature rows are
    // built from the whole design, which a value drawn every frame must not pay for.
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return None;
    }
    doc.param_completion_rows_with(None)
        .into_iter()
        .find(|r| r.name == name && r.source == "feature" && !r.read_only && r.text.is_none())
        .map(|r| (r.name, r.expression))
}

/// A parameter written as a bare number with no unit: a feature reads it in the design's unit
/// (degrees for an angle), and it stays unitless, so a drag writes a bare number to it too.
fn unitless(doc: &solidcraft_engine::doc::Document, name: &str) -> bool {
    doc.param(name).is_some_and(|p| crate::ui_kit::parse_number(p.expr.trim()).is_some())
}

/// Is a window, a tool or a sketch open, so no value shows or drags?
fn busy(app: &SolveApp) -> bool {
    app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some()
}

/// The value of parameter `name` while a drag moves it, for the dimension that shows it.
pub(crate) fn live(name: &str) -> Option<f64> {
    DRAG.with(|d| d.borrow().as_ref().filter(|d| d.shown == name).map(|d| d.live))
}

/// Is the value of parameter `name` dragged, or its handle under the pointer? It is drawn lit.
pub(crate) fn lit(name: &str) -> bool {
    DRAG.with(|d| d.borrow().as_ref().map(|d| d.shown == name))
        .unwrap_or_else(|| HOVER.with(|h| h.borrow().as_ref().is_some_and(|(_, _, n)| n == name)))
}

/// Millimetres a screen point at model point `at`, for marks of a fixed size on the screen.
fn mm_per_px(proj: &Proj, at: Vec3, dir: Vec3) -> Option<f64> {
    let [_, y, z] = cad_geom::vector::unit_ortho_vectors(arr(dir), None).ok()?;
    let a = proj.to_screen(at)?;
    let longest = [y, z]
        .into_iter()
        .filter_map(|v| proj.to_screen(at + Vec3::new(v[0], v[1], v[2])))
        .map(|b| cad_geom::dimension::screen_distance(scr(a.to_vec2()), scr(b.to_vec2())))
        .fold(0.0_f64, f64::max);
    (longest > 1e-6).then(|| 1.0 / longest).filter(|v| v.is_finite())
}

/// The feature whose values Edit Dimensions shows: none while a dialog, a tool or a sketch is
/// open, or when it is suppressed or gone.
fn target(app: &SolveApp) -> Option<u64> {
    if busy(app) {
        return None;
    }
    let id = app.viewport.edit_feature?;
    app.session.doc.feature(id).filter(|f| !f.suppressed).map(|f| f.id)
}

/// The values of feature `id` someone can change: its number inputs, in the order its window
/// lists them. Text and read-only rows are left out.
pub(crate) fn inputs(app: &SolveApp, id: u64) -> Vec<Input> {
    let doc = &app.session.doc;
    let Some(f) = doc.feature(id) else { return Vec::new() };
    let live = app.session.model.state().driven_params();
    // By the feature's own parameter names: two features may share a display name.
    let own = |name: &str| f.param_names.iter().any(|n| !n.is_empty() && n == name);
    // A hole has many values (counterbore, countersink, thread, tip): only its depth shows, and
    // only when it has one (a through-all hole has none); its window edits the rest.
    let hole = matches!(f.kind, FeatureKind::Hole { .. });
    doc.param_completion_rows_with(Some(&live))
        .into_iter()
        .filter(|r| r.source == "feature" && !r.read_only && r.text.is_none() && own(&r.name))
        .filter(|r| !hole || r.input == Some("Depth"))
        .filter_map(|r| {
            let kind = match r.unit.as_str() {
                "deg" | "rad" | "°" => Kind::Angle,
                "" | "count" | "unitless" => Kind::Unitless,
                _ => Kind::Length,
            };
            Some(Input { name: r.name, label: r.input?, expression: r.expression, value: r.value?, kind })
        })
        .collect()
}

/// The dimension lines of an extrude whose sides end at a distance (not To Object, From Object
/// or Through All), by its inputs' labels, with the profile point they stand beside.
fn extrude_lines(app: &SolveApp, proj: &Proj, id: u64, values: &[Input]) -> Vec<(&'static str, Line)> {
    let Some(f) = app.session.doc.feature(id) else { return Vec::new() };
    let FeatureKind::Extrude { sketch, extent, .. } = &f.kind else { return Vec::new() };
    if extent.from.is_some() || extent.to.is_some() || extent.through_all {
        return Vec::new();
    }
    let st = crate::open_meshing::still_world(app);
    let Some(ss) = st.sketch(sketch.0) else { return Vec::new() };
    let value = |label: &str| values.iter().find(|v| v.label == label).map(|v| v.value);
    let Some(n) = cad_geom::vector::unit(arr(ss.plane.normal())).map(|n| Vec3::new(n[0], n[1], n[2])) else { return Vec::new() };
    // The profile's points; the dimension stands beside the one furthest right on the screen,
    // out from the profile's middle, as a dimension on a drawing stands off the part.
    let points: Vec<Vec3> = ss.profiles.iter().flat_map(|p| p.region.outer.polyline(1e-2)).map(|p| ss.plane.to_world(p)).collect();
    if points.is_empty() {
        return Vec::new();
    }
    let middle = points.iter().fold(Vec3::ZERO, |a, p| a + *p) / points.len() as f64;
    let Some(foot) = points.iter().filter_map(|p| proj.to_screen(*p).map(|s| (*p, s.x))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(p, _)| p) else {
        return Vec::new();
    };
    let out = cad_geom::dimension::outward(arr(middle), arr(foot), arr(n)).map_or(Vec3::ZERO, |o| Vec3::new(o[0], o[1], o[2]));
    let per_mm = proj
        .to_screen(foot)
        .zip(proj.to_screen(foot + out))
        .map(|(a, b)| cad_geom::dimension::screen_distance(scr(a.to_vec2()), scr(b.to_vec2())) as f32)
        .filter(|v| v.is_finite() && *v > 1e-4);
    let off = out * f64::from(STANDOFF_PX / per_mm.unwrap_or(STANDOFF_PX));
    let start = value("Start offset").unwrap_or(0.0);
    let base = foot + n * start;
    let mut lines = Vec::new();
    let Some(d1) = value("Distance") else { return lines };
    let side = if extent.direction == Direction::Negative { -1.0 } else { 1.0 };
    if extent.direction == Direction::Symmetric {
        // The whole distance across both sides, or one side's (older designs): the line spans
        // both sides and its arrowhead moves on the positive one.
        let per = 1.0 / extent.convention.symmetric_half_distance(1.0);
        lines.push(("Distance", Line { from: base - n * (d1 / per), base, dir: n, per, off, both: true, trace: false }));
    } else {
        lines.push(("Distance", Line { from: base, base, dir: n * side, per: 1.0, off, both: false, trace: false }));
        // The second side's side, as the model puts it (`eval::second_side`): Direction fixes it,
        // and only older designs (`second_follows_first`) turn it over with the first's sign.
        if value("Distance 2").is_some() && extent.to2.is_none() && !extent.through_all2 {
            let negative = extent.direction == Direction::Negative;
            let along = if extent.second_follows_first { side * d1 < 0.0 } else { negative };
            let second = if along { 1.0 } else { -1.0 };
            lines.push(("Distance 2", Line { from: base, base, dir: n * second, per: 1.0, off, both: false, trace: false }));
        }
    }
    lines
}

/// Whether the face names of every body of `st` that can have them are worked out, so what is
/// found from them is the whole answer.
fn all_named(app: &SolveApp, st: &ModelState) -> bool {
    !st.bodies.iter().any(|b| !b.body.is_mesh() && crate::timeline::names_missing(app, b))
}

/// The bodies whose face names the values shown wait for: a hole's depth line and a chamfer's
/// dimensions are found from the faces the feature made, on any body, also when it was picked in
/// the timeline and no face is. [`crate::timeline::name_followed`] has them worked out.
pub(crate) fn unnamed_bodies(app: &SolveApp) -> Vec<String> {
    let Some((id, f)) = target(app).and_then(|id| Some((id, app.session.doc.feature(id)?))) else { return Vec::new() };
    let st = crate::open_meshing::still_world(app);
    let waits = match &f.kind {
        FeatureKind::Hole { depth: Some(_), points: None, from_position: false, .. } => known(&ENTRIES, &st, &id).is_none(),
        FeatureKind::Chamfer { .. } => known(&CHAMFERS, &st, &id).is_none(),
        _ => false,
    };
    if !waits {
        return Vec::new();
    }
    st.bodies.iter().filter(|b| !b.body.is_mesh() && crate::timeline::names_missing(app, b)).map(|b| b.name.clone()).collect()
}

/// How far along the axis through `p` in direction `dir` hole `id` enters the model, from `p`:
/// of the hole's mouths, the one furthest against `dir`. A mouth is a circle between a face the
/// hole made and a flat face it did not make that faces the drill; a hole into a slanted or a
/// curved face has none, and gives `None`. A hole's position is where it was placed, and the hole
/// starts on the face its axis enters, which a later change (a taller extrude under it) moves;
/// the built model shows where. Found once per built model, when its face names are known.
fn hole_entry(app: &SolveApp, id: u64, p: Vec3, dir: Vec3) -> Option<f64> {
    let st = crate::open_meshing::still_world(app);
    if let Some(found) = known(&ENTRIES, &st, &id) {
        return found;
    }
    if !all_named(app, &st) {
        return None;
    }
    let mut entry: Option<f64> = None;
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let q = solidcraft_engine::kernel::query::Query::of(&b.body);
        let made = |face: usize| crate::timeline::followed_face_feature(app, b, face) == Some(id);
        let faces_drill = |face: usize| b.body.planar_face(face).is_some_and(|pl| cad_geom::vector::dot(arr(pl.normal()), arr(dir)) < 0.0);
        for face in (0..b.body.face_count()).filter(|f| made(*f)) {
            for edge in solidcraft_engine::kernel::face_edge_indices(&b.body, face) {
                let Some(circle) = solidcraft_engine::kernel::edge_circle(&b.body, edge) else { continue };
                if !q.edge_faces(edge).into_iter().any(|g| !made(g) && faces_drill(g)) {
                    continue;
                }
                let at = cad_geom::vector::distance_along(arr(circle.center), arr(p), arr(dir));
                entry = Some(entry.map_or(at, |e| e.min(at)));
            }
        }
    }
    keep(&ENTRIES, &st, id, entry);
    entry
}

/// Where a hole drilled at one position of the design was placed; `None` for any other feature, a
/// hole at sketch points, one placed in a component's frame and any hole in an assembly, where a
/// component may have moved since.
fn hole_place(doc: &solidcraft_engine::doc::Document, kind: &FeatureKind) -> Option<Vec3> {
    let FeatureKind::Hole { position, at, points: None, position_in_component: false, .. } = kind else { return None };
    if solidcraft_engine::doc::drawing::template::is_assembly(doc) {
        return None;
    }
    match at {
        Some(at) => doc.eval_point(at).ok(),
        None => Some(position.0),
    }
}

/// A hole's depth as a dimension line along it, from where it starts down to its depth, standing
/// off to the side of the hole as the screen sees it. Only a hole drilled at one position of the
/// design's own bodies (not at sketch points, not in a component's frame, not through all).
fn hole_line(app: &SolveApp, proj: &Proj, id: u64, values: &[Input]) -> Option<(&'static str, Line)> {
    let doc = &app.session.doc;
    let f = doc.feature(id)?;
    let FeatureKind::Hole { direction, diameter, depth: Some(_), from_position, .. } = &f.kind else { return None };
    let placed = hole_place(doc, &f.kind)?;
    values.iter().find(|v| v.label == "Depth")?;
    let dir = cad_geom::vector::unit(arr(doc.eval_point(direction).ok()?))?;
    let dir = Vec3::new(dir[0], dir[1], dir[2]);
    // A hole measured from its position starts there, in the air or not; any other starts where
    // its axis enters the model.
    let start = if *from_position { placed } else { placed + dir * hole_entry(app, id, placed, dir)? };
    let px = mm_per_px(proj, start, dir)?;
    // The side square to the hole that runs most across the screen, to the right.
    let [_, y, z] = cad_geom::vector::unit_ortho_vectors(arr(dir), None).ok()?;
    let a = proj.to_screen(start)?;
    let side = [y, z]
        .into_iter()
        .map(|v| Vec3::new(v[0], v[1], v[2]))
        .filter_map(|v| proj.to_screen(start + v).map(|b| (v, (b - a).x)))
        .max_by(|p, q| p.1.abs().total_cmp(&q.1.abs()))
        .map(|(v, dx)| if dx < 0.0 { -v } else { v })?;
    let radius = solidcraft_engine::doc::Document::eval_as_features(&doc.evaluation_values(), diameter.as_str(), Kind::Length).ok()? * 0.5;
    let off = side * (radius.abs() + f64::from(STANDOFF_PX) * px);
    Some(("Depth", Line { from: start, base: start, dir, per: 1.0, off, both: false, trace: false }))
}

/// The dimension lines of feature `id`'s values that have one: an extrude's distances, a
/// hole's depth, and `chamfer`'s lines ([`chamfer_marks`], found once a frame).
fn value_lines(app: &SolveApp, proj: &Proj, id: u64, values: &[Input], chamfer: Vec<(&'static str, Line)>) -> Vec<(&'static str, Line)> {
    let mut lines = extrude_lines(app, proj, id, values);
    lines.extend(hole_line(app, proj, id, values));
    lines.extend(chamfer);
    lines
}

/// A model point given as `[x, y, z]`.
fn vec3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// The first flat face chamfer `id` made in `st`, as its body and number. Found once per built
/// model, when its face names are known.
fn chamfer_face(app: &SolveApp, st: &std::sync::Arc<ModelState>, id: u64) -> Option<(String, usize)> {
    if let Some(found) = known(&CHAMFERS, st, &id) {
        return found;
    }
    if !all_named(app, st) {
        return None;
    }
    let found = st.bodies.iter().filter(|b| !b.body.is_mesh()).find_map(|b| {
        (0..b.body.face_count())
            .find(|f| crate::timeline::followed_face_feature(app, b, *f) == Some(id) && b.body.planar_face(*f).is_some())
            .map(|f| (b.name.clone(), f))
    });
    keep(&CHAMFERS, st, id, found.clone());
    found
}

/// A chamfer's values drawn as on a drawing, in the section square to the chamfered edge through
/// a face of the chamfer (the one picked, else the first it made): each distance runs along its
/// face from the sharp corner the chamfer cut away to where the chamfer starts, and an angle is
/// an arc at the chamfer's edge, from the face its distance runs along round to the chamfer. Which
/// face takes which distance is read from the model: the one whose length is nearer the value.
/// `values` are the values the model was built with (not a drag's), so the sides stay put while
/// a value is dragged. Only a flat chamfer between two flat faces.
fn chamfer_marks(app: &SolveApp, proj: &Proj, id: u64, values: &[Input]) -> (Vec<(&'static str, Line)>, Vec<(&'static str, Arc)>) {
    let none = (Vec::new(), Vec::new());
    let doc = &app.session.doc;
    if !doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Chamfer { .. })) {
        return none;
    }
    let st = crate::open_meshing::still_world(app);
    let picked = app.session.selection.iter().find_map(|s| match s {
        solidcraft_engine::Sel::Face { body, index, point } => {
            let b = st.body(body)?;
            (crate::timeline::followed_face_feature(app, b, *index) == Some(id)).then(|| (body.clone(), *index, *point))
        }
        _ => None,
    });
    let first = || chamfer_face(app, &st, id).map(|(b, f)| (b, f, None));
    let Some((body, face, at)) = picked.map(|(b, f, p)| (b, f, Some(p))).or_else(first) else { return none };
    let Some(b) = st.body(&body) else { return none };
    let Some(chamfer) = b.body.planar_face(face) else { return none };
    let q = solidcraft_engine::kernel::query::Query::of(&b.body);
    // Where the section runs: the picked point, else the middle of the chamfer face (the mean of
    // its edges' middles), so the dimensions stand at the chamfer and not off past its end.
    let middles: Vec<Vec3> = solidcraft_engine::kernel::face_edge_indices(&b.body, face)
        .into_iter()
        .filter_map(|e| {
            let [t0, t1] = q.edge_interval(e)?;
            q.edge_at(e, (t0 + t1) * 0.5).map(|(p, _)| p)
        })
        .collect();
    let middle = (!middles.is_empty()).then(|| middles.iter().fold(Vec3::ZERO, |a, p| a + *p) / middles.len() as f64);
    let Some(at) = at.or(middle) else { return none };
    // The flat faces beside the chamfer face, each once.
    let mut beside: Vec<(usize, Vec3, Vec3)> = Vec::new();
    for e in solidcraft_engine::kernel::face_edge_indices(&b.body, face) {
        for g in q.edge_faces(e) {
            if g != face
                && !beside.iter().any(|x| x.0 == g)
                && let Some(pl) = b.body.planar_face(g)
            {
                beside.push((g, pl.origin, pl.normal()));
            }
        }
    }
    let normals: Vec<[f64; 3]> = beside.iter().map(|x| arr(x.2)).collect();
    let Some((i, j, run)) = cad_geom::dimension::chamfer_sides(arr(chamfer.normal()), &normals) else { return none };
    let (Some(a), Some(bb)) = (beside.get(i), beside.get(j)) else { return none };
    let section = (arr(at), run);
    let plane = |x: &(usize, Vec3, Vec3)| (arr(x.1), arr(x.2));
    let cut = (arr(chamfer.origin), arr(chamfer.normal()));
    let (Some(corner), Some(on_a), Some(on_b)) = (
        cad_geom::dimension::three_planes(plane(a), plane(bb), section),
        cad_geom::dimension::three_planes(plane(a), cut, section),
        cad_geom::dimension::three_planes(plane(bb), cut, section),
    ) else {
        return none;
    };
    let (corner, on_a, on_b) = (vec3(corner), vec3(on_a), vec3(on_b));
    let value = |label: &str| values.iter().find(|v| v.label == label).map(|v| v.value);
    let Some(d1) = value("Distance") else { return none };
    let length = |p: Vec3| cad_geom::vector::length(arr(p - corner));
    // The first distance's face: the one whose length is nearer the value.
    let ((first, first_n), (other, other_n)) =
        if (length(on_a) - d1).abs() <= (length(on_b) - d1).abs() { ((on_a, a.2), (on_b, bb.2)) } else { ((on_b, bb.2), (on_a, a.2)) };
    let Some(px) = mm_per_px(proj, corner, vec3(run)) else { return none };
    // Out from a face, into the air the chamfer cut away: towards the corner from the other face.
    let away = |n: Vec3, from: Vec3| {
        let n = vec3(arr(n));
        if cad_geom::vector::dot(arr(corner - from), arr(n)) < 0.0 { -n } else { n }
    };
    let off = f64::from(STANDOFF_PX) * px;
    let mut lines = Vec::new();
    let line = |to: Vec3, n: Vec3, from: Vec3| {
        let dir = vec3(cad_geom::vector::unit(arr(to - corner))?);
        Some(Line { from: corner, base: corner, dir, per: 1.0, off: away(n, from) * off, both: false, trace: true })
    };
    lines.extend(line(first, first_n, other).map(|l| ("Distance", l)));
    if value("Distance 2").is_some() {
        lines.extend(line(other, other_n, first).map(|l| ("Distance 2", l)));
    }
    let mut arcs = Vec::new();
    if value("Angle").is_some()
        && let (Some(from), Some(toward)) = (cad_geom::vector::unit(arr(corner - first)), cad_geom::vector::unit(arr(other - first)))
        && let Some(axis) = cad_geom::vector::unit(cad_geom::vector::cross(from, toward))
    {
        arcs.push(("Angle", Arc { center: first, from: vec3(from), axis: vec3(axis), radius: ARC_PX * px }));
    }
    (lines, arcs)
}

/// The end of an angle's arc for `degrees`.
fn arc_end(arc: &Arc, degrees: f64) -> Vec3 {
    arc.center + vec3(cad_geom::dimension::turned(arr(arc.from), arr(arc.axis), degrees.to_radians())) * arc.radius
}

/// The 3D arrows on the picked faces of feature `id` that a value moves: an extrude's end face
/// (its Distance, or Distance 2 for the start face of a two-sided one) and, for a hole, its depth
/// at the bottom of the hole. Each stands where the face was picked (a hole's at its bottom),
/// square to the face, pointing the way that grows the value. `values` hold the dragged value
/// where the drag has it; the model still has the value it had when the drag started.
fn pulls(app: &SolveApp, proj: &Proj, id: u64, values: &[Input], lines: &[(&'static str, Line)], model: &[Input]) -> Vec<Pull> {
    let st = crate::open_meshing::still_world(app);
    let doc = &app.session.doc;
    let hole = doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Hole { .. }));
    let fillet = doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Fillet { .. }));
    // With a radius per edge the fillet's own radius rounds nothing, so there is no value to pull.
    let own_radii = doc.feature(id).is_some_and(|f| matches!(&f.kind, FeatureKind::Fillet { edge_radii, .. } if !edge_radii.is_empty()));
    if own_radii {
        return Vec::new();
    }
    let mut out = Vec::new();
    for s in &app.session.selection {
        let solidcraft_engine::Sel::Face { body, index, point } = s else { continue };
        let Some(b) = st.body(body) else { continue };
        if crate::timeline::followed_face_feature(app, b, *index) != Some(id) {
            continue;
        }
        let found = if hole {
            // Any face of the hole: the arrow stands at the bottom, on the hole's axis.
            lines.iter().find(|(label, _)| *label == "Depth").map(|(label, line)| (*label, line.base, line.dir, line.per))
        } else if fillet {
            // A round face: the arrow points in, towards the axis it rounds about. Pulled in, the
            // round grows; its radius is the fillet's first length.
            let radius = model.iter().find(|v| matches!(v.kind, Kind::Length)).map(|v| v.label);
            match (radius, solidcraft_engine::kernel::face_surface(&b.body, *index)) {
                (Some(label), Some(solidcraft_engine::kernel::FaceSurface::Cylinder { origin, axis, .. })) => {
                    cad_geom::dimension::outward(arr(origin), arr(*point), arr(*axis)).map(|o| (label, *point, -vec3(o), 1.0))
                }
                _ => None,
            }
        } else {
            // An end face: flat, square to the extrude, where the distance puts it now.
            let Some(plane) = b.body.planar_face(*index) else { continue };
            let normal = arr(plane.normal());
            lines.iter().find_map(|(label, line)| {
                let v = model.iter().find(|v| v.label == *label)?;
                let square = cad_geom::vector::directions_aligned(normal, arr(line.dir), 0.9999, true);
                let reach = cad_geom::vector::distance_along(arr(plane.origin), arr(line.base), arr(line.dir));
                let tol = 1e-6 * (1.0 + v.value.abs());
                // A symmetric extrude's other end face is as far the other way.
                let ends = if line.both { [v.value / line.per, -v.value / line.per] } else { [v.value, v.value] };
                let end = ends.iter().position(|e| (reach - e).abs() <= tol.max(1e-4))?;
                let dir = if end == 1 { -line.dir } else { line.dir };
                square.then_some((*label, *point, dir, line.per))
            })
        };
        let Some((label, at, dir, per)) = found else { continue };
        let (Some(v), Some(m)) = (values.iter().find(|v| v.label == label), model.iter().find(|v| v.label == label)) else { continue };
        // A hole's bottom is its depth along the axis; an end face moves on with the drag.
        let at = if hole { at + dir * v.value } else { at + dir * ((v.value - m.value) / per) };
        let Some(px) = mm_per_px(proj, at, dir) else { continue };
        if out.iter().any(|p: &Pull| p.input.name == v.name) {
            continue;
        }
        let mut pull = Pull { input: v.clone(), at, dir, per, foot: Pos2::ZERO, tip: Pos2::ZERO, sketch: false, onto: fillet };
        let (tail, head) = pull.ends((SHAFT_PX + HEAD_PX) * px);
        let (Some(foot), Some(tip)) = (proj.to_screen(tail), proj.to_screen(head)) else { continue };
        (pull.foot, pull.tip) = (foot, tip);
        out.push(pull);
    }
    if !hole && !fillet {
        out.extend(side_pulls(app, proj, id, &out));
    }
    out
}

/// Which points of sketch `sketch` move when its dimension of parameter `name` grows: the sketch
/// solved again with the value nudged, as a new value is solved (`solve_after_value_edit`). A
/// face whose points stay (the side a fixed point or the origin holds) does not move when the
/// value changes, so it carries no arrow. `None` when the sketch or the dimension is not found,
/// or the nudged sketch does not solve. Found once per built model and dimension.
fn moving_points(app: &SolveApp, sketch: u64, name: &str) -> Option<Vec<bool>> {
    let st = crate::open_meshing::still_world(app);
    let key = (sketch, name.to_string());
    if let Some(found) = known(&MOVES, &st, &key) {
        return found;
    }
    let found = (|| {
        let ss = st.sketch(sketch)?;
        let mut sk = ss.sketch.clone();
        let old = sk.driving_values();
        let c = sk.constraints.iter_mut().find(|c| c.param.as_deref() == Some(name))?;
        let value = c.kind.value()?;
        // A nudge the solver resolves but no face could miss: a thousandth of the value.
        c.kind.set_value(value + 1e-3 * (1.0 + value.abs()));
        let report = solidcraft_engine::sketch::solve_after_value_edit(&mut sk, &old);
        if !report.failing.is_empty() {
            return None;
        }
        let tol = 1e-7 * (1.0 + value.abs());
        Some(
            ss.sketch
                .points
                .iter()
                .zip(sk.points.iter())
                .map(|(a, b)| cad_geom::dimension::screen_distance([a.pos.x, a.pos.y], [b.pos.x, b.pos.y]) > tol)
                .collect(),
        )
    })();
    keep(&MOVES, &st, key, found.clone());
    found
}

/// Does flat face (`origin`, unit `normal`) move when sketch `sketch`'s dimension of parameter
/// `name` changes? Yes when a point of the sketch on the face's plane moves ([`moving_points`]);
/// yes too when that cannot be told, so the arrow shows as it did.
fn face_moves(app: &SolveApp, sketch: u64, name: &str, origin: [f64; 3], normal: [f64; 3]) -> bool {
    let Some(moved) = moving_points(app, sketch, name) else { return true };
    let st = crate::open_meshing::still_world(app);
    let Some(ss) = st.sketch(sketch) else { return true };
    ss.sketch
        .points
        .iter()
        .zip(moved)
        .any(|(p, m)| m && cad_geom::vector::distance_along(arr(ss.plane.to_world(p.pos)), origin, normal).abs() <= 1e-5)
}

/// The 3D arrows on the picked side faces of extrude `id`, the faces its sketch's curves made:
/// each drags the sketch dimension that fixes where the face is, as that dimension's arrowhead
/// does ([`Grip`], last drawn by `crate::browser::sketch_dims`). A flat face takes the length
/// dimension that measures square to it, from an arrowhead on the face; a round face the radius
/// or diameter of its circle. `taken` are the arrows already found, which a face does not repeat.
fn side_pulls(app: &SolveApp, proj: &Proj, id: u64, taken: &[Pull]) -> Vec<Pull> {
    let grips = crate::dim_view::model_grips_in(proj.rect);
    if grips.is_empty() {
        return Vec::new();
    }
    let st = crate::open_meshing::still_world(app);
    let mut out: Vec<Pull> = Vec::new();
    for s in &app.session.selection {
        let solidcraft_engine::Sel::Face { body, index, point } = s else { continue };
        let Some(b) = st.body(body) else { continue };
        if crate::timeline::followed_face_feature(app, b, *index) != Some(id) {
            continue;
        }
        let along = |g: &Grip| match g.way {
            Way::Along { base, dir, per } => Some((base, dir, per)),
            Way::Turn { .. } => None,
        };
        let found = if let Some(plane) = b.body.planar_face(*index) {
            // A flat face: an arrowhead on its plane that grows the dimension square to it.
            let normal = arr(plane.normal());
            grips.iter().find_map(|g| {
                let (base, dir, per) = along(g)?;
                let square = cad_geom::vector::directions_aligned(normal, arr(dir), 0.9999, true);
                let on = cad_geom::vector::distance_along(arr(base), arr(plane.origin), normal).abs() <= 1e-4 * (1.0 + g.value.abs());
                // Only the face the value moves: the side held in place has no arrow.
                let moves = || app.viewport.edit_dimensions.is_none_or(|sk| face_moves(app, sk, &g.name, arr(plane.origin), normal));
                (square && on && moves()).then_some((g, dir, per))
            })
        } else if let Some(solidcraft_engine::kernel::FaceSurface::Cylinder { origin, axis, radius }) =
            solidcraft_engine::kernel::face_surface(&b.body, *index)
        {
            // A round face: an arrowhead on its circle that grows the radius, straight out.
            let (origin, axis) = (arr(origin), arr(*axis));
            let out_at = cad_geom::dimension::outward(origin, arr(*point), axis);
            out_at.and_then(|out_at| {
                grips.iter().find_map(|g| {
                    let (base, dir, per) = along(g)?;
                    let out = cad_geom::dimension::outward(origin, arr(base), axis)?;
                    let reach = cad_geom::vector::distance_along(arr(base), origin, out);
                    let round = (reach - radius).abs() <= 1e-4 * (1.0 + radius) && cad_geom::vector::directions_aligned(out, arr(dir), 0.9999, false);
                    round.then(|| (g, Vec3::new(out_at[0], out_at[1], out_at[2]), per))
                })
            })
        } else {
            None
        };
        let Some((g, dir, per)) = found else { continue };
        if taken.iter().chain(out.iter()).any(|p| p.input.name == g.name) {
            continue;
        }
        // The face moves on with the drag.
        let at = *point + dir * ((live(&g.name).unwrap_or(g.value) - g.value) / per);
        let Some(px) = mm_per_px(proj, at, dir) else { continue };
        let (Some(foot), Some(tip)) = (proj.to_screen(at), proj.to_screen(at + dir * ((SHAFT_PX + HEAD_PX) * px))) else { continue };
        let input = Input { name: g.name.clone(), label: "", expression: g.expression.clone(), value: g.value, kind: g.kind };
        out.push(Pull { input, at, dir, per, foot, tip, sketch: true, onto: false });
    }
    out
}

/// Where the values without a line are listed: a face of the feature that is picked, else the
/// first face, edge or point the feature was given (a hole's position), else the middle of its
/// profile. Asked at every frame, it works out no face names: a picked face counts once they are
/// known ([`crate::timeline::name_followed`]).
fn list_anchor(app: &SolveApp, id: u64) -> Option<Vec3> {
    let picked = app.session.selection.iter().find_map(|s| match s {
        solidcraft_engine::Sel::Face { body, index, point } => {
            let st = crate::open_meshing::still_world(app);
            (crate::timeline::followed_face_feature(app, st.body(body)?, *index) == Some(id)).then_some(*point)
        }
        solidcraft_engine::Sel::Edge { body, index, point } => {
            let st = crate::open_meshing::still_world(app);
            (edge_feature(app, st.body(body)?, *index) == Some(id)).then_some(*point)
        }
        _ => None,
    });
    if picked.is_some() {
        return picked;
    }
    let feature = &app.session.doc.feature(id)?.kind;
    // A hole whose depth has no line ([`hole_entry`]) lists it where the hole was placed.
    if let Some(at) = hole_place(&app.session.doc, feature) {
        return Some(at);
    }
    let kind = serde_json::to_value(feature).ok()?;
    let point = |v: &Value| -> Option<Vec3> {
        let a = v.as_array()?;
        match a.as_slice() {
            [x, y, z] => Some(Vec3::new(x.as_f64()?, y.as_f64()?, z.as_f64()?)),
            _ => None,
        }
    };
    // A feature's fields sit beside its `type`.
    let fields = kind.as_object()?;
    let first = ["edges", "faces", "vertices", "points"]
        .iter()
        .find_map(|k| fields.get(*k)?.as_array()?.iter().find_map(|p| point(p).or_else(|| point(p.get("point")?))));
    if first.is_some() {
        return first;
    }
    let st = crate::open_meshing::still_world(app);
    let profile = fields.get("sketch").and_then(Value::as_u64).and_then(|sketch| {
        let ss = st.sketch(sketch)?;
        let points: Vec<_> = ss.profiles.iter().flat_map(|p| p.region.outer.polyline(1e-2)).collect();
        (!points.is_empty()).then(|| ss.plane.to_world(points.iter().fold(cad_values::Vec2::ZERO, |a, p| a + *p) * (1.0 / points.len() as f64)))
    });
    // A primitive (a box, a sphere, a torus) has no sketch: the middle of the body it made.
    profile.or_else(|| {
        let bounds = st.bodies.iter().find(|b| b.feature == id)?.body.exact_bounds().ok()?;
        let middle = (bounds.min + bounds.max) * 0.5;
        [middle.x, middle.y, middle.z].iter().all(|v| v.is_finite()).then_some(middle)
    })
}

/// The value as written beside its dimension, as a sketch dimension's is: the design's unit and
/// the length decimals for a length, degrees and the angle decimals for an angle.
fn shown_text(app: &SolveApp, input: &Input, value: f64) -> String {
    match input.kind {
        Kind::Length => {
            let units = &app.session.doc.units;
            format!("{} {units}", crate::prefs::length_number(value, units, app.preferences.length_decimals))
        }
        Kind::Angle => format!("{:.*}°", usize::from(app.preferences.angle_decimals.min(6)), value),
        _ => trimmed(value, 6),
    }
}

/// [`shown_text`] marked `fx:` when an expression sets the value, as a sketch dimension's is.
fn marked_text(app: &SolveApp, input: &Input, value: f64) -> String {
    let text = shown_text(app, input, value);
    if solidcraft_engine::doc::expr::is_literal(&input.expression) { text } else { format!("fx: {text}") }
}

fn trimmed(v: f64, decimals: u8) -> String {
    let text = format!("{:.*}", usize::from(decimals.min(8)), v);
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

/// The feature's values as they are drawn, a dragged one where the drag has it.
fn layout(app: &SolveApp, painter: &Painter, proj: &Proj) -> Option<(u64, Vec<Shown>, Vec<Pull>)> {
    let id = target(app)?;
    let model = inputs(app, id);
    if model.is_empty() {
        return Some((id, Vec::new(), Vec::new()));
    }
    let mut values = model.clone();
    for v in &mut values {
        if let Some(l) = live(&v.name) {
            v.value = l;
        }
    }
    // A chamfer's marks stand where its committed values put them: a drag only moves their ends
    // (`Line` and `Arc` are drawn from the value), so the faces they run along never swap.
    let (chamfer, arcs) = chamfer_marks(app, proj, id, &model);
    let lines = value_lines(app, proj, id, &values, chamfer);
    // A face's arrow shows only for a value a drag can change, and only one that shows is hit.
    let doc = &app.session.doc;
    let pulls: Vec<Pull> = pulls(app, proj, id, &values, &lines, &model)
        .into_iter()
        .filter(|p| drag_target(doc, &p.input.name, &p.input.expression).is_some())
        .collect();
    let font = crate::dim_view::model_value_font(app);
    let mut out = Vec::new();
    let mut listed = Vec::new();
    for v in values {
        if let Some((_, arc)) = arcs.iter().find(|(label, _)| *label == v.label) {
            // The arrowhead at the arc's end, pointing on round it.
            let (Some(tip), Some(ahead)) = (proj.to_screen(arc_end(arc, v.value)), proj.to_screen(arc_end(arc, v.value + 1.0))) else { continue };
            let Some(toward) = cad_geom::dimension::screen_unit(scr(ahead - tip)).map(|u| vec2(u[0] as f32, u[1] as f32)) else { continue };
            let Some(mid) = proj.to_screen(arc.center + (arc_end(arc, v.value * 0.5) - arc.center) * 1.35) else { continue };
            let galley = painter.layout_no_wrap(marked_text(app, &v, v.value), font.clone(), Color32::PLACEHOLDER);
            let text = Align2::CENTER_CENTER.anchor_size(mid, crate::dim_view::model_value_size(&galley));
            out.push(Shown { input: v, line: None, arc: Some(arc.clone()), tip: Some((tip, toward)), text });
            continue;
        }
        let Some((_, line)) = lines.iter().find(|(label, _)| *label == v.label) else {
            listed.push(v);
            continue;
        };
        let end = line.base + line.dir * (v.value / line.per);
        let (Some(a), Some(b)) = (proj.to_screen(line.from + line.off), proj.to_screen(end + line.off)) else { continue };
        // A handle never sits closer to where the line starts than STUB_PX.
        let along_screen = proj.to_screen(line.base + line.off + line.dir).zip(proj.to_screen(line.base + line.off)).map(|(p, q)| p - q);
        let Some(toward) = along_screen.and_then(|d| cad_geom::dimension::screen_unit(scr(d))).map(|u| vec2(u[0] as f32, u[1] as f32)) else {
            continue;
        };
        let sign = if v.value < 0.0 { -1.0 } else { 1.0 };
        let toward = toward * sign;
        let tip = pos(cad_geom::dimension::handle_end(scr(a.to_vec2()), scr(b.to_vec2()), scr(toward), f64::from(STUB_PX)));
        let galley = painter.layout_no_wrap(marked_text(app, &v, v.value), font.clone(), Color32::PLACEHOLDER);
        let mid = a + (tip - a) * 0.5;
        let across = vec2(-toward.y, toward.x);
        let across = if across.x < 0.0 { -across } else { across };
        let text = Align2::LEFT_CENTER.anchor_size(mid + across * 8.0, crate::dim_view::model_value_size(&galley));
        out.push(Shown { input: v, line: Some(line.clone()), arc: None, tip: Some((tip, toward)), text });
    }
    if !listed.is_empty()
        && let Some(at) = list_anchor(app, id).and_then(|p| proj.to_screen(p))
    {
        for (row, v) in listed.into_iter().enumerate() {
            let words = format!("{} {}", solidcraft_ui_text::tr_label(v.label), marked_text(app, &v, v.value));
            let galley = painter.layout_no_wrap(words, font.clone(), Color32::PLACEHOLDER);
            let text = Align2::RIGHT_CENTER.anchor_size(at + vec2(-LIST_PX, row as f32 * ROW_PX), crate::dim_view::model_value_size(&galley));
            out.push(Shown { input: v, line: None, arc: None, tip: None, text });
        }
    }
    Some((id, out, pulls))
}

/// The middle of an arrowhead: where it is grabbed.
fn grip(tip: Pos2, toward: egui::Vec2) -> Pos2 {
    pos(cad_geom::dimension::behind(scr(tip.to_vec2()), scr(toward), f64::from(ARROW_PX * 0.5)))
}

/// What was drawn last frame under `pos`: a feature value (and whether its arrowhead), a face's
/// 3D arrow, or a shown sketch dimension's arrowhead.
fn hit(pos: Pos2) -> Option<Hit> {
    let own = DRAWN.with(|d| {
        let d = d.borrow();
        // The values of the view under the pointer, the newest drawing if two overlap.
        let d = d.iter().filter(|x| x.view.contains(pos)).max_by_key(|x| x.frame)?;
        // Each arrowhead is grabbed at its middle or its tip, whichever the pointer is nearer.
        let arrows: Vec<&Shown> = d.shown.iter().filter(|s| s.tip.is_some()).collect();
        let grips = arrows.iter().filter_map(|s| s.tip).flat_map(|(tip, toward)| [scr(grip(tip, toward).to_vec2()), scr(tip.to_vec2())]);
        let arrow = cad_geom::dimension::nearest_within(grips, scr(pos.to_vec2()), f64::from(GRAB_PX))
            .and_then(|i| arrows.get(i / 2))
            .map(|s| Hit::Value((*s).clone(), true));
        // A face's arrow is grabbed anywhere along it.
        let pull = || {
            d.pulls
                .iter()
                .find(|p| {
                    cad_geom::dimension::segment_distance(scr(pos.to_vec2()), scr(p.foot.to_vec2()), scr(p.tip.to_vec2())) <= f64::from(GRAB_PX)
                })
                .map(|p| Hit::Pull(p.clone()))
        };
        arrow.or_else(pull).or_else(|| d.shown.iter().rev().find(|s| s.text.expand(2.0).contains(pos)).map(|s| Hit::Value(s.clone(), false)))
    });
    own.or_else(|| {
        let grips = crate::dim_view::model_grips_at(pos);
        let at = grips.iter().flat_map(|g| [scr(grip(g.tip, g.toward).to_vec2()), scr(g.tip.to_vec2())]);
        cad_geom::dimension::nearest_within(at, scr(pos.to_vec2()), f64::from(GRAB_PX)).and_then(|i| grips.get(i / 2)).map(|g| Hit::Sketch(g.clone()))
    })
}

/// The value under `pos` (its parameter) and whether it is a handle to drag: what lights up
/// there, which a pointer move must redraw when it changes.
pub(crate) fn under(pos: Pos2) -> Option<(String, bool)> {
    hit(pos).map(|h| h.name())
}

/// Is a feature value, a handle or a shown sketch dimension's handle under `pos`?
pub(crate) fn at(pos: Pos2) -> bool {
    hit(pos).is_some()
}

/// A drag starting on a handle (true: it took the drag): a feature value's arrowhead, a face's
/// 3D arrow or a shown sketch dimension's arrowhead. A value that is an expression, other than a
/// bare parameter name, has no handle to drag ([`drag_target`]).
pub(crate) fn drag_start(app: &SolveApp, proj: &Proj, press: Pos2) -> bool {
    if busy(app) || (target(app).is_none() && app.viewport.edit_dimensions.is_none()) {
        return false;
    }
    let under = hit(press);
    // A sketch dimension keeps its own rules, also when a side face's arrow drags it.
    let own = matches!(&under, Some(Hit::Value(..))) || matches!(&under, Some(Hit::Pull(p)) if !p.sketch);
    let positive = own && target(app).is_some_and(|id| above_zero(app, id));
    let (shown, expression, value, kind, way) = match under {
        Some(Hit::Value(s, true)) => {
            let way = match (&s.line, &s.arc) {
                (Some(line), _) => Way::Along { base: line.base + line.off, dir: line.dir, per: line.per },
                (None, Some(arc)) => Way::Turn { center: arc.center, axis: arc.axis, sign: 1.0 },
                (None, None) => return false,
            };
            (s.input.name, s.input.expression, s.input.value, s.input.kind, way)
        }
        Some(Hit::Pull(p)) => (p.input.name, p.input.expression, p.input.value, p.input.kind, Way::Along { base: p.at, dir: p.dir, per: p.per }),
        Some(Hit::Sketch(g)) => (g.name, g.expression, g.value, g.kind, g.way),
        _ => return false,
    };
    let Some(target) = drag_target(&app.session.doc, &shown, &expression) else { return false };
    let (o, d) = proj.ray(press);
    let (press, from) = match &way {
        Way::Along { base, dir, .. } => match along(o, d, *base, *dir) {
            Some(t) => (t, None),
            None => return false,
        },
        Way::Turn { center, axis, .. } => match cad_geom::dimension::turn_direction(arr(o), arr(d), arr(*center), arr(*axis)) {
            Some(v) => (0.0, Some(Vec3::new(v[0], v[1], v[2]))),
            None => return false,
        },
    };
    let step = if matches!(kind, Kind::Angle) { app.preferences.dimension_step_deg } else { app.preferences.dimension_step_mm };
    EDIT.with(|e| *e.borrow_mut() = None);
    DRAG.with(|d| {
        *d.borrow_mut() = Some(Drag { shown, target, kind, way, start: value, press, from, turned: 0.0, step, live: value, free: false, positive })
    });
    true
}

pub(crate) fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

/// Follow the pointer along the dimension line, or round its vertex (shown at once; kept when the
/// drag ends). Ctrl/Cmd drags free of the dimension step. A value the feature cannot have at zero
/// stops short of it ([`least`]), so the round, chamfer or hole never drops out of the part.
pub(crate) fn drag_to(proj: &Proj, pos: Pos2, free: bool) {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let Some(d) = d.as_mut() else { return };
        let (o, dir) = proj.ray(pos);
        let moved = match d.way.clone() {
            Way::Along { base, dir: along_dir, per } => along(o, dir, base, along_dir).map(|t| (t - d.press) * per),
            Way::Turn { center, axis, sign } => {
                // The turn since the last move, added to the turn so far: each step is well under
                // a half turn, so the sum goes on past one where a turn from the press would wrap.
                // A move with no direction (over the centre, off the plane) starts the count again
                // from the next one that has, rather than measuring a jump across the gap, which
                // could read as the long way round.
                let now = cad_geom::dimension::turn_direction(arr(o), arr(dir), arr(center), arr(axis));
                if let Some(step) = d.from.zip(now).and_then(|(from, now)| cad_geom::dimension::turn_between(arr(axis), arr(from), now)) {
                    d.turned += step.to_degrees();
                }
                d.from = now.map(vec3);
                Some(d.turned * sign)
            }
        };
        if let Some(moved) = moved {
            let v = snapped(d.start + moved, d.step, free);
            let v = if d.positive { v.max(least(d.step, free)) } else { v };
            if v.is_finite() {
                d.live = v;
                d.free = free;
            }
        }
    });
}

/// The drag is over: the parameter takes the dragged value, as one undo step.
pub(crate) fn drag_end(app: &mut SolveApp) {
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return };
    if d.live != d.start {
        // A snapped value is written to the step's decimals; a free (Ctrl/Cmd) one in full, so letting
        // go never moves the model from where the drag showed it.
        let doc = &app.session.doc;
        let angle = matches!(d.kind, Kind::Angle);
        let text = if unitless(doc, &d.target) {
            // A unitless parameter stays unitless: the number in the design's unit (degrees for
            // an angle), as the feature reading it takes a bare number.
            let per_mm = if angle { 1.0 } else { solidcraft_engine::doc::display_units::unit_scale(&doc.units).0 };
            let decimals = if angle { app.preferences.angle_decimals } else { app.preferences.length_decimals };
            trimmed(d.live * per_mm, if d.free { 8 } else { decimals.max(step_decimals(d.step * per_mm)) })
        } else if angle {
            format!("{} deg", trimmed(d.live, if d.free { 8 } else { app.preferences.angle_decimals.max(step_decimals(d.step)) }))
        } else if d.free {
            crate::length_input::model(doc, d.live)
        } else {
            crate::length_input::model_drag(doc, d.live, d.step, app.preferences.length_decimals)
        };
        if let Err(e) = app.run("parameters.change", json!({"name": d.target, "expression": text})) {
            app.set_status(e.to_string(), true);
        }
    }
}

/// The decimals a step needs to be written exactly (0.5 needs one), at most 6.
fn step_decimals(step: f64) -> u8 {
    let text = trimmed(step, 6);
    text.split_once('.').map_or(0, |(_, fraction)| u8::try_from(fraction.len()).unwrap_or(6))
}

/// A drag given up: the value stays as it was.
pub(crate) fn cancel() {
    DRAG.with(|d| *d.borrow_mut() = None);
    EDIT.with(|e| *e.borrow_mut() = None);
}

/// A plain click picked `sel` in the view: a face shows the values of the feature that made it
/// and the dimensions of that feature's sketch, as Edit Dimensions does (#6642); a finished
/// sketch's curve, point or profile (`sketch`, the sketch the hit was on), or the sketch itself,
/// shows that sketch's dimensions; a feature picked whole shows what a click on its face does;
/// anything else hides them. Nothing shows while a window, a
/// tool or a sketch is open. In an assembly (two or more components, `template::is_assembly`) a
/// click on a component picks it to move and join, so only a face, an edge or a sketch of the
/// active level shows them (the design's own bodies while no component is active); Edit
/// Dimensions in a face's menu still shows any.
///
/// The window does not wait for the face names of the body clicked: where they are not worked out
/// yet nothing shows at first, and the click is answered once they are ([`show_waiting`]).
pub(crate) fn clicked(app: &mut SolveApp, sel: Option<&solidcraft_engine::Sel>, sketch: Option<u64>) {
    WAITING.with(|w| *w.borrow_mut() = None);
    if !app.preferences.dimensions_on_face_click || app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        return;
    }
    let doc = &app.session.doc;
    let assembly = solidcraft_engine::doc::drawing::template::is_assembly(doc);
    let active = app.session.active_component;
    // A finished sketch: its own dimensions, with no feature's values.
    let picked_sketch = sketch.or(match sel {
        Some(solidcraft_engine::Sel::Profile { sketch, .. }) => Some(*sketch),
        Some(solidcraft_engine::Sel::Feature { id }) => Some(*id),
        _ => None,
    });
    if let Some(s) =
        picked_sketch.filter(|s| doc.sketch(*s).is_ok() && doc.feature(*s).is_some_and(|f| !f.suppressed && (!assembly || f.component == active)))
    {
        cancel();
        app.viewport.edit_feature = None;
        app.viewport.edit_dimensions = Some(s);
        return;
    }
    if let Some(pick @ (solidcraft_engine::Sel::Face { body, .. } | solidcraft_engine::Sel::Edge { body, .. })) = sel
        && crate::open_meshing::still_world(app)
            .body(body)
            .is_some_and(|b| (!assembly || doc.model_body_component(b) == active) && crate::timeline::names_missing(app, b))
    {
        WAITING.with(|w| *w.borrow_mut() = Some((pick.clone(), app.session.selection.clone())));
    }
    let shown = match sel {
        Some(solidcraft_engine::Sel::Face { body, index, .. }) => {
            let st = crate::open_meshing::still_world(app);
            let feature = st
                .body(body)
                .filter(|b| !assembly || doc.model_body_component(b) == active)
                .and_then(|b| crate::timeline::followed_face_feature(app, b, *index));
            match crate::context_menu::feature_and_sketch(app, feature) {
                (Some(f), sketch) if sketch.is_some() || !inputs(app, f).is_empty() => Some((f, sketch)),
                _ => None,
            }
        }
        // An edge: the feature that made it, the later of its two faces' features (a hole's
        // rim is the hole's, a chamfer's edge the chamfer's).
        Some(solidcraft_engine::Sel::Edge { body, index, .. }) => {
            let st = crate::open_meshing::still_world(app);
            let feature = st.body(body).filter(|b| !assembly || doc.model_body_component(b) == active).and_then(|b| edge_feature(app, b, *index));
            match crate::context_menu::feature_and_sketch(app, feature) {
                (Some(f), sketch) if sketch.is_some() || !inputs(app, f).is_empty() => Some((f, sketch)),
                _ => None,
            }
        }
        // A feature picked whole (its Browser or history row, or the Features selection mode):
        // its values and its sketch's dimensions, as a click on one of its faces shows.
        Some(solidcraft_engine::Sel::Feature { id }) => {
            let feature = doc.feature(*id).filter(|f| !f.suppressed && (!assembly || f.component == active)).map(|f| f.id);
            match crate::context_menu::feature_and_sketch(app, feature) {
                (Some(f), sketch) if sketch.is_some() || !inputs(app, f).is_empty() => Some((f, sketch)),
                _ => None,
            }
        }
        _ => None,
    };
    let (feature, sketch) = shown.map_or((None, None), |(f, s)| (Some(f), s));
    if app.viewport.edit_feature != feature {
        cancel();
    }
    app.viewport.edit_feature = feature;
    app.viewport.edit_dimensions = sketch;
}

/// The body whose face names a click waits for ([`clicked`]).
pub(crate) fn waiting_body() -> Option<String> {
    WAITING.with(|w| match w.borrow().as_ref() {
        Some((solidcraft_engine::Sel::Face { body, .. } | solidcraft_engine::Sel::Edge { body, .. }, _)) => Some(body.clone()),
        _ => None,
    })
}

/// Answers the click that waited for face names ([`clicked`]), once they are worked out and while
/// what it selected is still what is selected.
pub(crate) fn show_waiting(app: &mut SolveApp) {
    let Some(body) = waiting_body() else { return };
    if crate::open_meshing::still_world(app).body(&body).is_some_and(|b| crate::timeline::names_missing(app, b)) {
        return;
    }
    if let Some((pick, selected)) = WAITING.with(|w| w.borrow_mut().take())
        && app.session.selection == selected
    {
        clicked(app, Some(&pick), None);
    }
}

/// The two face names an edge name joins (`<face A>|<face B>`): split at the `|` outside any
/// piece qualifier's brackets, after the edge's own piece number (`~k`) is taken off.
fn edge_faces(name: &str) -> Vec<String> {
    let name = solidcraft_engine::doc::naming::strip_edge_piece(name);
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, c) in name.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => {
                parts.push(name[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(name[start..].to_string());
    parts.into_iter().filter(|p| !p.is_empty()).collect()
}

/// The feature that made edge `index` of `body`: of the features that made its two faces, the
/// one latest in the history, since that one cut the edge. `None` for an unnamed edge, and while
/// the body's face names, which an edge's name joins, are not worked out.
fn edge_feature(app: &SolveApp, body: &solidcraft_engine::doc::ModelBody, index: usize) -> Option<u64> {
    crate::timeline::followed_names(body)?;
    let names = solidcraft_engine::doc::naming::edge_names(body);
    let doc = &app.session.doc;
    edge_faces(names.get(index)?)
        .iter()
        .filter_map(|face| solidcraft_engine::doc::persistent_name::made_by(face))
        .filter_map(|id| doc.features.iter().position(|f| f.id == id).map(|at| (at, id)))
        .max()
        .map(|(_, id)| id)
}

/// A click while Edit Dimensions shows values (true: it took the click). On a feature value or
/// its arrowhead it opens the box to type the value in; on one of the sketch's dimensions it
/// opens that dimension's value, as a double-click does.
pub(crate) fn click(app: &mut SolveApp, pos: Pos2) -> bool {
    let (input, at) = match hit(pos) {
        Some(Hit::Value(s, _)) => (s.input, s.text.left_center()),
        // A side face's arrow drags a sketch dimension: its own value box opens on a click there.
        Some(Hit::Pull(p)) if p.sketch => return true,
        Some(Hit::Pull(p)) => (p.input, p.tip),
        // A shown sketch dimension's arrowhead is for dragging: a click there leaves the
        // selection as it is.
        Some(Hit::Sketch(_)) => return true,
        None => {
            return app.viewport.edit_dimensions.is_some() && crate::dim_view::model_text_at(pos) && crate::dim_view::model_double_click(app, pos);
        }
    };
    let Some(feature) = target(app) else { return false };
    // A bare stored length is millimetres: it opens with its unit, so it still reads as
    // millimetres when the design's unit is another (`length_input::stored`).
    let text = match input.kind {
        Kind::Length => crate::length_input::stored(&app.session.doc, &input.expression),
        _ => input.expression.clone(),
    };
    EDIT.with(|e| *e.borrow_mut() = Some(Edit { feature, opened: text.clone(), text, input, at, focused: false }));
    true
}

/// What a typed value is sent as: a bare number is in the design's unit for a length and in
/// degrees for an angle, as the feature's window reads it.
fn typed(app: &SolveApp, input: &Input, text: &str) -> String {
    crate::length_input::expression(&app.session.doc, text, input.kind)
}

/// Is the box to type a value in open?
#[cfg(test)]
pub(crate) fn editing() -> bool {
    EDIT.with(|e| e.borrow().is_some())
}

/// Type `text` into the open box, for tests.
#[cfg(test)]
pub(crate) fn set_text(text: &str) {
    EDIT.with(|e| {
        if let Some(e) = e.borrow_mut().as_mut() {
            e.text = text.to_string();
        }
    });
}

/// The feature's values, their dimension lines and arrowheads, the 3D arrows on its picked
/// faces, and the box a click opened.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &Painter, proj: &Proj, hover: Option<Pos2>) {
    let (view, frame) = (painter.clip_rect(), ui.ctx().cumulative_frame_nr());
    let under = hover.and_then(hit);
    remember_hover(view, frame, under.as_ref().map(Hit::name).filter(|(_, handle)| *handle).map(|(name, _)| name));
    // A shown sketch dimension's handle takes the pointer even with no feature picked.
    let handle = under.as_ref().is_some_and(|u| u.name().1);
    let Some((feature, shown, pulls)) = layout(app, painter, proj) else {
        if !dragging() || busy(app) || app.viewport.edit_dimensions.is_none() {
            DRAG.with(|d| *d.borrow_mut() = None);
            EDIT.with(|e| *e.borrow_mut() = None);
        }
        remember(view, frame, Vec::new(), Vec::new());
        if dragging() || handle {
            ui.ctx().set_cursor_icon(if dragging() { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        return;
    };
    remember(view, frame, shown.clone(), pulls.clone());
    let doc = &app.session.doc;
    for s in &shown {
        // The sketch dimensions' colour (the theme's, or the one Preferences sets), the accent
        // while hovered or dragged; no rim round the lines and marks.
        let colour = if lit(&s.input.name) { Tokens::get().accent } else { crate::prefs::dimension_colour(&app.preferences, false) };
        if let (Some(line), Some((tip, toward))) = (&s.line, s.tip) {
            let end = line.base + line.dir * (s.input.value / line.per);
            // Thin extension lines from the profile out to the dimension line, at both ends.
            let ext = |p: Vec3| proj.to_screen(p).zip(proj.to_screen(p + line.off * 1.25));
            for p in [line.from, end] {
                if let Some((a, b)) = ext(p) {
                    painter.line_segment([a, b], Stroke::new(crate::dim_view::MODEL_LINE_PX, colour));
                }
            }
            if line.trace
                && let (Some(a), Some(b)) = (proj.to_screen(end), proj.to_screen(line.from))
            {
                painter.line_segment([a, b], Stroke::new(crate::dim_view::MODEL_LINE_PX, colour.gamma_multiply(0.5)));
            }
            // The line and the arrow of every dimension over the model (`browser::sketch_dims`).
            if let Some(start) = proj.to_screen(line.from + line.off)
                && cad_geom::dimension::screen_distance(scr(start.to_vec2()), scr(tip.to_vec2())) > 0.5
            {
                painter.line_segment([start, tip], Stroke::new(crate::dim_view::MODEL_LINE_PX, colour));
            }
            let back = pos(cad_geom::dimension::behind(scr(tip.to_vec2()), scr(toward), f64::from(ARROW_PX)));
            crate::icons::markers::dimension_arrow(painter, tip, back, colour);
            // A value that is another expression has no handle to drag: its arrow only marks its end.
            if drag_target(doc, &s.input.name, &s.input.expression).is_some() {
                solidcraft_ui_registry::publish_handle(&format!("feature_value:{}", s.input.name), grip(tip, toward));
            }
        }
        if let (Some(arc), Some((tip, toward))) = (&s.arc, s.tip) {
            // The arc in steps of a degree at most, then its arrowhead.
            let steps = (s.input.value.abs().ceil() as usize).clamp(2, 360);
            let points: Vec<Pos2> = (0..=steps).filter_map(|k| proj.to_screen(arc_end(arc, s.input.value * k as f64 / steps as f64))).collect();
            painter.add(egui::Shape::line(points, Stroke::new(crate::dim_view::MODEL_LINE_PX, colour)));
            let back = pos(cad_geom::dimension::behind(scr(tip.to_vec2()), scr(toward), f64::from(ARROW_PX)));
            crate::icons::markers::dimension_arrow(painter, tip, back, colour);
            if drag_target(doc, &s.input.name, &s.input.expression).is_some() {
                solidcraft_ui_registry::publish_handle(&format!("feature_value:{}", s.input.name), grip(tip, toward));
            }
        }
        // The value in the box every dimension has over the model (`dim_view::paint_model_value`).
        let words = if s.line.is_some() || s.arc.is_some() {
            marked_text(app, &s.input, s.input.value)
        } else {
            format!("{} {}", solidcraft_ui_text::tr_label(s.input.label), marked_text(app, &s.input, s.input.value))
        };
        let galley = painter.layout_no_wrap(words, crate::dim_view::model_value_font(app), colour);
        crate::dim_view::paint_model_value(painter, s.text, galley, colour, 1.0);
        solidcraft_ui_registry::publish_handle(&format!("feature_value_text:{}", s.input.name), s.text.center());
    }
    for p in &pulls {
        let colour = if lit(&p.input.name) { Tokens::get().accent } else { crate::prefs::dimension_colour(&app.preferences, false) };
        pull_arrow(painter, proj, p, colour);
        solidcraft_ui_registry::publish_handle(&format!("feature_pull:{}", p.input.name), p.foot + (p.tip - p.foot) * 0.5);
    }
    if dragging() || handle {
        ui.ctx().set_cursor_icon(if dragging() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }
    edit_box(app, ui, feature);
}

/// A face's 3D arrow: a shaft from the face and a cone for its head, the cone's sides shaded by
/// how squarely they face the viewer, its hidden sides left out.
fn pull_arrow(painter: &Painter, proj: &Proj, p: &Pull, colour: Color32) {
    let Some(px) = mm_per_px(proj, p.at, p.dir) else { return };
    let (tail, tip) = p.ends((SHAFT_PX + HEAD_PX) * px);
    let Some((base, ring)) = cad_geom::dimension::cone(arr(tip), arr(p.dir), HEAD_PX * px, HEAD_RADIUS_PX * px, HEAD_SIDES) else { return };
    let base = Vec3::new(base[0], base[1], base[2]);
    if let (Some(a), Some(b)) = (proj.to_screen(tail), proj.to_screen(base)) {
        painter.line_segment([a, b], Stroke::new(2.5, colour));
    }
    let view = proj.ray(p.tip).1;
    // Inside the cone, for which way each side faces.
    let inside = arr(base + (tip - base) * 0.25);
    // A side facing away is blended towards the view's background, a theme token, so the cone
    // reads round in either theme without a colour of its own.
    let background = Tokens::get().viewport_top;
    let shade = |cos: f64| colour.lerp_to_gamma(background, (0.45 * (1.0 - cos.clamp(0.0, 1.0))) as f32);
    // One mesh for the whole head, so the sides meet without the soft rims separate shapes get
    // at their edges, which read as lines across the cone.
    let mut mesh = egui::epaint::Mesh::default();
    let mut triangle = |points: [Pos2; 3], colour: Color32| {
        let at = mesh.vertices.len() as u32;
        for p in points {
            mesh.colored_vertex(p, colour);
        }
        mesh.add_triangle(at, at + 1, at + 2);
    };
    // The base, when it faces the viewer: a fan from its centre.
    if let (Some(r0), Some(r1), Some(r2)) = (ring.first(), ring.get(1), ring.get(2))
        && let Some(cos) = cad_geom::dimension::facing(*r0, *r1, *r2, inside, arr(view)).filter(|c| *c > 0.0)
        && let Some(centre) = proj.to_screen(base)
    {
        for i in 0..ring.len() {
            if let (Some(a), Some(b)) =
                (ring.get(i).and_then(|q| proj.on_screen_at(*q)), ring.get((i + 1) % ring.len()).and_then(|q| proj.on_screen_at(*q)))
            {
                triangle([centre, a, b], shade(cos));
            }
        }
    }
    let Some(apex) = proj.to_screen(tip) else { return };
    for i in 0..ring.len() {
        let (Some(r0), Some(r1)) = (ring.get(i), ring.get((i + 1) % ring.len())) else { continue };
        let Some(cos) = cad_geom::dimension::facing(arr(tip), *r0, *r1, inside, arr(view)).filter(|c| *c > 0.0) else { continue };
        let (Some(a), Some(b)) = (proj.on_screen_at(*r0), proj.on_screen_at(*r1)) else { continue };
        triangle([apex, a, b], shade(cos));
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The box a click opened: Enter changes the value, Escape or a click elsewhere closes it.
fn edit_box(app: &mut SolveApp, ui: &egui::Ui, feature: u64) {
    let Some(mut edit) = EDIT.with(|e| e.borrow().clone()) else { return };
    if edit.feature != feature {
        EDIT.with(|e| *e.borrow_mut() = None);
        return;
    }
    let mut apply = false;
    let mut close = false;
    let ctx = ui.ctx().clone();
    crate::ui_kit::Container::new(&ctx, crate::ui_kit::Surface::Canvas)
        .area(egui::Id::unique("feature_value_edit"))
        .fixed_pos(edit.at)
        .order(egui::Order::Foreground)
        .show(&ctx, |ui| {
            crate::ui_kit::Container::show_backing(ui, crate::ui_kit::Container::popup_frame(ui.style()), |ui| {
                // A small box at the value, not one across the view.
                ui.set_max_width(EDIT_W);
                ui.horizontal(|ui| {
                    crate::ui_kit::text(ui, solidcraft_ui_text::tr_label(edit.input.label), crate::ui_kit::Text::Inline);
                    let r = crate::ui_kit::cell_editor(ui, egui::Id::unique("feature_value_edit_text"), &mut edit.text, "", false);
                    solidcraft_ui_registry::publish_handle("feature_value_edit", r.rect.center());
                    if !edit.focused {
                        r.request_focus();
                        edit.focused = true;
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    } else if r.lost_focus() {
                        // Enter applies; focus going elsewhere (a click outside) leaves it as it was.
                        apply = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        close = true;
                    }
                });
            });
        });
    if close {
        app.esc_handled = true;
        EDIT.with(|e| *e.borrow_mut() = None);
    } else {
        EDIT.with(|e| *e.borrow_mut() = Some(edit.clone()));
    }
    if apply && edit.text.trim() != edit.opened.trim() {
        let text = typed(app, &edit.input, &edit.text);
        if let Err(e) = app.run("parameters.change", json!({"name": edit.input.name, "expression": text})) {
            app.set_status(e.to_string(), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every view of a split layout draws in turn: one the pointer is not in leaves the handle
    /// lit in another alone; its own view, or its view being gone, puts it out.
    #[test]
    fn a_view_the_pointer_is_not_in_keeps_the_lit_handle() {
        let left = Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0));
        let right = left.translate(vec2(10.0, 0.0));
        remember_hover(left, 1, Some("d1".into()));
        remember_hover(right, 1, None);
        assert!(lit("d1"), "the other view leaves it lit");
        remember_hover(left, 2, None);
        assert!(!lit("d1"), "the pointer left it");
        remember_hover(left, 3, Some("d1".into()));
        remember_hover(right, 4, None);
        assert!(lit("d1"));
        remember_hover(right, 5, None);
        assert!(!lit("d1"), "its view is gone");
    }

    #[test]
    fn a_drag_snaps_to_the_step_unless_free() {
        assert_eq!(snapped(12.34, 1.0, false), 12.0);
        assert_eq!(snapped(12.34, 0.5, false), 12.5);
        assert_eq!(snapped(12.34, 1.0, true), 12.34);
        assert_eq!(snapped(12.34, 0.0, false), 12.34, "no step: as dragged");
    }

    #[test]
    fn an_edge_name_splits_into_its_two_faces() {
        assert_eq!(edge_faces("F2:top|F4:side"), ["F2:top", "F4:side"]);
        // A face's piece qualifier (`#[…]`, even with a bar in it) goes with the edge's pieces.
        assert_eq!(edge_faces("F2:top#[F4:a|b]|F5:wall"), ["F2:top", "F5:wall"]);
        assert!(edge_faces("").is_empty());
    }

    #[test]
    fn the_pointer_ray_finds_its_place_along_the_line() {
        let t = along(Vec3::new(7.0, 0.0, 50.0), Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0));
        assert!(t.is_some_and(|t| (t - 7.0).abs() < 1e-9), "{t:?}");
        assert_eq!(along(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)), None);
    }
}
