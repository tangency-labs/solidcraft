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
//! step, and Escape leaves it as it was. A value that is an expression has no arrowhead to drag,
//! so a drag never replaces the parameter it reads.

pub(crate) mod provider;

use std::cell::RefCell;
use std::sync::Arc;

use cad_values::Vec3;
use egui::{Align2, Color32, CursorIcon, Painter, Pos2, Rect, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind;
use solidcraft_engine::doc::{Direction, FeatureKind};
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::manipulation::selection::Emphasis;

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
/// The values without a dimension line: how far left of their face or edge the list ends (the
/// menu a selection opens sits to the right of the pointer), and the step between rows.
const LIST_PX: f32 = 22.0;
const ROW_PX: f32 = 18.0;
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
}

/// A hit belongs to the document and model revision that drew it. Keep
/// this identity through release, even if a replacement reuses the same
/// feature and parameter names.
#[derive(Debug)]
struct Snapshot {
    feature: u64,
    revision: u64,
    document: String,
}

impl Snapshot {
    fn current(&self, app: &SolveApp, feature: u64) -> bool {
        self.feature == feature && self.revision == app.session.model_revision() && self.document == app.session.document_id
    }
}

/// A value as drawn this frame.
#[derive(Clone, Debug)]
struct Shown {
    snapshot: Arc<Snapshot>,
    input: Input,
    line: Option<Line>,
    /// The arrowhead's tip and which way it points on screen.
    tip: Option<(Pos2, egui::Vec2)>,
    /// The value's box.
    text: Rect,
    leader: Option<Pos2>,
}

#[derive(Clone, Debug)]
struct Drag {
    snapshot: Arc<Snapshot>,
    name: String,
    line: Line,
    start: f64,
    /// Where along the line the pointer took the arrowhead (mm from `base`).
    press: f64,
    step: f64,
    live: f64,
    /// The last move was free of the step (Ctrl/Cmd), so the value keeps its full precision.
    free: bool,
}

enum Entry {
    Quantity(Box<solidcraft_ui_kit::manipulations::Editor>),
    // Counts and other non-spatial inputs retain their expression box.
    Other(String),
}

impl Entry {
    fn text(&mut self) -> &mut String {
        match self {
            Self::Quantity(editor) => &mut editor.text,
            Self::Other(text) => text,
        }
    }
}

/// The box a click opened to type a value in.
struct Edit {
    snapshot: Arc<Snapshot>,
    input: Input,
    entry: Entry,
    preview: Option<f64>,
    /// The text the box opened with: Enter on it unchanged changes nothing.
    opened: String,
    label: Rect,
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
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
}

/// Keep what the view `view` drew in `frame` (none: it drew nothing), dropping drawings older
/// than the frame before.
fn remember(view: Rect, frame: u64, shown: Vec<Shown>) {
    DRAWN.with(|d| {
        let mut d = d.borrow_mut();
        d.retain(|x| x.view != view && x.frame.saturating_add(1) >= frame);
        if !shown.is_empty() {
            d.push(Drawn { view, frame, shown });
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

/// The feature whose values Edit Dimensions shows: none while a dialog, a tool or a sketch is
/// open, or when it is suppressed or gone.
fn target(app: &SolveApp) -> Option<u64> {
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        return None;
    }
    let id = app.viewport.edit_feature?;
    app.session.doc.feature(id).filter(|f| !f.suppressed).map(|f| f.id)
}

/// The values of feature `id` someone can change: its number inputs, in the order its window
/// lists them. Text and read-only rows are left out.
pub(crate) fn inputs(app: &SolveApp, id: u64) -> Vec<Input> {
    let live = app.session.model.state().driven_params();
    let rows = app.session.doc.param_completion_rows_with(Some(&live));
    feature_inputs(app, id, &rows)
}

fn feature_inputs<'a>(app: &SolveApp, id: u64, rows: impl IntoIterator<Item = &'a solidcraft_engine::doc::ParamRow>) -> Vec<Input> {
    let Some(f) = app.session.doc.feature(id) else { return Vec::new() };
    // By the feature's own parameter names: two features may share a display name.
    let own = |name: &str| f.param_names.iter().any(|n| !n.is_empty() && n == name);
    // A hole has many values (counterbore, countersink, thread, tip): only its depth shows, and
    // only when it has one (a through-all hole has none); its window edits the rest.
    let hole = matches!(f.kind, FeatureKind::Hole { .. });
    rows.into_iter()
        .filter(|r| r.source == "feature" && !r.read_only && r.text.is_none() && own(&r.name))
        .filter(|r| !hole || r.input == Some("Depth"))
        .filter_map(|r| {
            let kind = match r.unit.as_str() {
                "deg" | "rad" | "°" => Kind::Angle,
                "" | "count" | "unitless" => Kind::Unitless,
                _ => Kind::Length,
            };
            Some(Input { name: r.name.clone(), label: r.input?, expression: r.expression.clone(), value: r.value?, kind })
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
        lines.push(("Distance", Line { from: base - n * (d1 / per), base, dir: n, per, off }));
    } else {
        lines.push(("Distance", Line { from: base, base, dir: n * side, per: 1.0, off }));
        // The second side's side, as the model puts it (`eval::second_side`): Direction fixes it,
        // and only older designs (`second_follows_first`) turn it over with the first's sign.
        if value("Distance 2").is_some() && extent.to2.is_none() && !extent.through_all2 {
            let negative = extent.direction == Direction::Negative;
            let along = if extent.second_follows_first { side * d1 < 0.0 } else { negative };
            let second = if along { 1.0 } else { -1.0 };
            lines.push(("Distance 2", Line { from: base, base, dir: n * second, per: 1.0, off }));
        }
    }
    lines
}

/// Where the values without a line are listed: a face of the feature that is picked, else the
/// first face, edge or point the feature was given, else the middle of its profile.
fn list_anchor(app: &SolveApp, id: u64) -> Option<Vec3> {
    let picked = app.session.selection.iter().find_map(|s| match s {
        solidcraft_engine::Sel::Face { body, index, point } => {
            let st = crate::open_meshing::still_world(app);
            (crate::context_menu::face_feature(app, st.body(body)?, *index) == Some(id)).then_some(*point)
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
    let kind = serde_json::to_value(&app.session.doc.feature(id)?.kind).ok()?;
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

fn trimmed(v: f64, decimals: u8) -> String {
    let text = format!("{:.*}", usize::from(decimals.min(8)), v);
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

/// The feature's values as they are drawn, a dragged one where the drag has it.
fn layout(app: &SolveApp, painter: &Painter, proj: &Proj) -> Option<(u64, Vec<Shown>)> {
    let id = target(app)?;
    let mut values = inputs(app, id);
    if values.is_empty() {
        return Some((id, Vec::new()));
    }
    let snapshot = Arc::new(Snapshot { feature: id, revision: app.session.model_revision(), document: app.session.document_id.clone() });
    let live = DRAG.with(|d| d.borrow().as_ref().filter(|d| d.snapshot.current(app, id)).map(|d| (d.name.clone(), d.live))).or_else(|| {
        EDIT.with(|e| {
            let edit = e.borrow();
            let e = edit.as_ref().filter(|e| e.snapshot.current(app, id))?;
            Some((e.input.name.clone(), e.preview?))
        })
    });
    for v in &mut values {
        if let Some((_, l)) = live.as_ref().filter(|(n, _)| *n == v.name) {
            v.value = *l;
        }
    }
    let lines = extrude_lines(app, proj, id, &values);
    let font = crate::dim_view::model_value_font(app);
    let mut out = Vec::new();
    let mut listed = Vec::new();
    for v in values {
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
        let galley = painter.layout_no_wrap(shown_text(app, &v, v.value), font.clone(), Color32::PLACEHOLDER);
        let mid = a + (tip - a) * 0.5;
        let across = vec2(-toward.y, toward.x);
        let across = if across.x < 0.0 { -across } else { across };
        let text = Align2::LEFT_CENTER.anchor_size(mid + across * 8.0, crate::dim_view::model_value_size(&galley));
        out.push(Shown { snapshot: snapshot.clone(), input: v, line: Some(line.clone()), tip: Some((tip, toward)), text, leader: None });
    }
    if !listed.is_empty()
        && let Some(at) = list_anchor(app, id).and_then(|p| proj.to_screen(p))
    {
        for (row, v) in listed.into_iter().enumerate() {
            let words = format!("{} {}", solidcraft_ui_text::tr_label(v.label), shown_text(app, &v, v.value));
            let galley = painter.layout_no_wrap(words, font.clone(), Color32::PLACEHOLDER);
            let text = Align2::RIGHT_CENTER.anchor_size(at + vec2(-LIST_PX, row as f32 * ROW_PX), crate::dim_view::model_value_size(&galley));
            out.push(Shown { snapshot: snapshot.clone(), input: v, line: None, tip: None, text, leader: None });
        }
    }
    for s in &mut out {
        let offset = provider::offset(app, true, id, &s.input.name);
        if offset != egui::Vec2::ZERO {
            s.leader = Some(s.text.center());
            s.text = provider::place(painter.clip_rect(), s.text, offset);
        }
    }
    Some((id, out))
}

/// The middle of an arrowhead: where it is grabbed.
fn grip(tip: Pos2, toward: egui::Vec2) -> Pos2 {
    pos(cad_geom::dimension::behind(scr(tip.to_vec2()), scr(toward), f64::from(ARROW_PX * 0.5)))
}

/// The value drawn last frame under `pos`, and whether it was its arrowhead.
fn hit(pos: Pos2) -> Option<(Shown, bool)> {
    DRAWN.with(|d| {
        let d = d.borrow();
        // The values of the view under the pointer, the newest drawing if two overlap.
        let d = &d.iter().filter(|x| x.view.contains(pos)).max_by_key(|x| x.frame)?.shown;
        // Each arrowhead is grabbed at its middle or its tip, whichever the pointer is nearer.
        let arrows: Vec<&Shown> = d.iter().filter(|s| s.tip.is_some()).collect();
        let grips = arrows.iter().filter_map(|s| s.tip).flat_map(|(tip, toward)| [scr(grip(tip, toward).to_vec2()), scr(tip.to_vec2())]);
        let arrow = cad_geom::dimension::nearest_within(grips, scr(pos.to_vec2()), f64::from(GRAB_PX))
            .and_then(|i| arrows.get(i / 2))
            .map(|s| ((*s).clone(), true));
        arrow.or_else(|| d.iter().rev().find(|s| s.text.expand(2.0).contains(pos)).map(|s| (s.clone(), false)))
    })
}

/// The feature value under `pos` (its parameter) and whether it is its arrowhead: what lights
/// up there, which a pointer move must redraw when it changes.
pub(crate) fn under(pos: Pos2) -> Option<(String, bool)> {
    hit(pos).map(|(s, arrow)| (s.input.name, arrow))
}

/// Is a feature value or its arrowhead under `pos`?
pub(crate) fn at(pos: Pos2) -> bool {
    hit(pos).is_some()
}

/// A drag starting on an arrowhead (true: it took the drag). A value that is an expression has
/// no arrowhead to drag.
pub(crate) fn drag_start(app: &SolveApp, proj: &Proj, press: Pos2) -> bool {
    let Some(feature) = target(app) else { return false };
    let Some((s, true)) = hit(press) else { return false };
    if !s.snapshot.current(app, feature) {
        return false;
    }
    let Some(line) = s.line.filter(|_| solidcraft_engine::doc::expr::is_literal(&s.input.expression)) else { return false };
    let (o, d) = proj.ray(press);
    let Some(t) = along(o, d, line.base + line.off, line.dir) else { return false };
    EDIT.with(|e| *e.borrow_mut() = None);
    let start = s.input.value;
    DRAG.with(|d| {
        *d.borrow_mut() = Some(Drag {
            snapshot: s.snapshot,
            name: s.input.name,
            line,
            start,
            press: t,
            step: app.preferences.dimension_step_mm,
            live: start,
            free: false,
        })
    });
    true
}

pub(crate) fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

/// Follow the pointer along the dimension line (shown at once; kept when the drag ends). Ctrl/Cmd
/// drags free of the dimension step.
pub(crate) fn drag_to(proj: &Proj, pos: Pos2, free: bool) {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let Some(d) = d.as_mut() else { return };
        let (o, dir) = proj.ray(pos);
        if let Some(t) = along(o, dir, d.line.base + d.line.off, d.line.dir) {
            let v = snapped(d.start + (t - d.press) * d.line.per, d.step, free);
            if v.is_finite() {
                d.live = v;
                d.free = free;
            }
        }
    });
}

/// The drag is over: the feature takes the dragged value, as one undo step.
pub(crate) fn drag_end(app: &mut SolveApp) {
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return };
    if d.live != d.start && target(app).is_some_and(|id| d.snapshot.current(app, id)) {
        // A snapped value is written to the step's decimals; a free (Ctrl/Cmd) one in full, so letting
        // go never moves the model from where the drag showed it.
        let text = if d.free {
            crate::length_input::model(&app.session.doc, d.live)
        } else {
            crate::length_input::model_drag(&app.session.doc, d.live, d.step, app.preferences.length_decimals)
        };
        if let Err(e) = app.run("parameters.change", json!({"name": d.name, "expression": text})) {
            app.set_status(e.to_string(), true);
        }
    }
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
pub(crate) fn clicked(app: &mut SolveApp, sel: Option<&solidcraft_engine::Sel>, sketch: Option<u64>) {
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
    let shown = match sel {
        Some(solidcraft_engine::Sel::Face { body, index, .. }) => {
            let st = crate::open_meshing::still_world(app);
            let feature = st
                .body(body)
                .filter(|b| !assembly || doc.model_body_component(b) == active)
                .and_then(|b| crate::context_menu::face_feature(app, b, *index));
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
/// one latest in the history, since that one cut the edge. `None` for an unnamed edge.
fn edge_feature(app: &SolveApp, body: &solidcraft_engine::doc::ModelBody, index: usize) -> Option<u64> {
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
    if let Some(feature) = target(app)
        && let Some((s, _)) = hit(pos)
        && s.snapshot.current(app, feature)
    {
        return open(app, s);
    }
    app.viewport.edit_dimensions.is_some() && crate::dim_view::model_text_at(pos) && crate::dim_view::model_double_click(app, pos)
}

fn open(app: &mut SolveApp, s: Shown) -> bool {
    let feature = s.snapshot.feature;
    // A bare stored length is millimetres: it opens with its unit, so it still reads as
    // millimetres when the design's unit is another (`length_input::stored`).
    let text = match s.input.kind {
        Kind::Length => crate::length_input::stored(&app.session.doc, &s.input.expression),
        _ => s.input.expression.clone(),
    };
    let entry = if matches!(s.input.kind, Kind::Length | Kind::Angle) {
        match provider::activate(app, true, feature, &s.input.name) {
            Some(provider::Route::Edit(mut editor)) => {
                editor.text.clone_from(&text);
                Entry::Quantity(editor)
            }
            Some(provider::Route::Revealed | provider::Route::Unavailable | provider::Route::ReadOnly | provider::Route::Sketch) => {
                EDIT.with(|e| e.borrow_mut().take());
                return true;
            }
            None => return false,
        }
    } else {
        Entry::Other(text.clone())
    };
    EDIT.with(|e| {
        *e.borrow_mut() = Some(Edit { snapshot: s.snapshot, input: s.input, entry, preview: None, opened: text, label: s.text, focused: false })
    });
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
            *e.entry.text() = text.to_string();
        }
    });
}

/// The feature's values, their dimension lines and arrowheads, and the box a click opened.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &Painter, proj: &Proj, hover: Option<Pos2>) {
    use crate::dim_view::labels::{Batch, Label, Owner};
    use solidcraft_ui_kit::manipulations::Priority;
    let (view, frame) = (painter.clip_rect(), ui.ctx().cumulative_frame_nr());
    let mut batch = Batch::new(view.intersect(ui.clip_rect()));
    crate::browser::dims_overlay(app, painter, proj, &mut batch);
    let Some((feature, mut shown)) = layout(app, painter, proj) else {
        cancel();
        remember(view, frame, Vec::new());
        batch.finish(app, ui, painter, proj, |_, _, _| {});
        return;
    };
    if let Some(editor) = ui.ctx().memory(|m| m.area_rect(egui::Id::unique("feature_value_edit"))).filter(|_| EDIT.with(|e| e.borrow().is_some())) {
        batch.reserve(editor);
    }
    let tk = Tokens::get();
    let drag = DRAG.with(|d| d.borrow().as_ref().map(|d| d.name.clone()));
    let under = hover.and_then(hit);
    for (index, s) in shown.iter().enumerate() {
        let lit =
            drag.as_deref() == Some(s.input.name.as_str()) || (drag.is_none() && under.as_ref().is_some_and(|(u, _)| u.input.name == s.input.name));
        // The sketch dimensions' colour (the theme's, or the one Preferences sets), the accent
        // while hovered or dragged; no rim round the lines and marks.
        let emphasis = provider::emphasis(app, true, feature, &s.input.name);
        let passive = !lit && emphasis == Emphasis::Passive;
        let colour = if lit || emphasis == Emphasis::Chosen {
            tk.accent
        } else {
            crate::prefs::dimension_colour(&app.preferences, false).gamma_multiply(if passive { 0.65 } else { 1.0 })
        };
        if let (Some(line), Some((tip, toward))) = (&s.line, s.tip) {
            let end = line.base + line.dir * (s.input.value / line.per);
            // Thin extension lines from the profile out to the dimension line, at both ends.
            let ext = |p: Vec3| proj.to_screen(p).zip(proj.to_screen(p + line.off * 1.25));
            for p in [line.from, end] {
                if let Some((a, b)) = ext(p) {
                    let stroke = Stroke::new(crate::dim_view::MODEL_LINE_PX, colour);
                    if passive {
                        painter.extend(crate::ui_kit::dashed_line(&[a, b], painter.clip_rect(), stroke, 1.0, 3.0));
                    } else {
                        painter.line_segment([a, b], stroke);
                    }
                }
            }
            // The line and the arrow of every dimension over the model (`browser::sketch_dims`).
            if let Some(start) = proj.to_screen(line.from + line.off)
                && cad_geom::dimension::screen_distance(scr(start.to_vec2()), scr(tip.to_vec2())) > 0.5
            {
                painter.line_segment([start, tip], Stroke::new(crate::dim_view::MODEL_LINE_PX, colour));
            }
            let back = pos(cad_geom::dimension::behind(scr(tip.to_vec2()), scr(toward), f64::from(ARROW_PX)));
            crate::icons::markers::dimension_arrow(painter, tip, back, colour);
            // Hit testing checks both regions before text, even when
            // clicking the arrow reveals a driver instead of dragging it.
            let handle = grip(tip, toward);
            for at in [tip, handle] {
                batch.reserve(Rect::from_center_size(at, vec2(GRAB_PX, GRAB_PX) * 2.0));
            }
            if solidcraft_engine::doc::expr::is_literal(&s.input.expression) {
                solidcraft_ui_registry::publish_handle(&format!("feature_value:{}", s.input.name), handle);
            }
        }
        let words = if s.line.is_some() {
            shown_text(app, &s.input, s.input.value)
        } else {
            format!("{} {}", solidcraft_ui_text::tr_label(s.input.label), shown_text(app, &s.input, s.input.value))
        };
        let galley = painter.layout_no_wrap(words, crate::dim_view::model_value_font(app), colour);
        let angle = if !app.viewport.align_dimension_text || app.viewport.screen_dimensions {
            0.0
        } else {
            s.tip.and_then(|(_, toward)| cad_geom::dimension::baseline([0.0; 2], scr(toward))).unwrap_or_default() as f32
        };
        let priority = if emphasis == Emphasis::Chosen || drag.as_deref() == Some(s.input.name.as_str()) {
            Priority::Focused
        } else if s.leader.is_some() {
            Priority::Placed
        } else {
            Priority::Normal
        };
        // Keep the second click over the same label when opening the
        // editor promotes it ahead of neighbouring dimensions.
        let anchor = EDIT.with(|edit| {
            edit.borrow()
                .as_ref()
                .filter(|e| e.snapshot.current(app, feature) && e.input.name == s.input.name && view.contains(e.label.center()))
                .map_or(s.text.center(), |e| e.label.center())
        });
        batch.add(
            egui::Id::unique(("feature_dimension", feature, &s.input.name)),
            anchor,
            priority,
            Label {
                owner: Owner::Feature(index, s.input.name.clone()),
                galley,
                angle,
                colour,
                fade: if passive { 0.55 } else { 1.0 },
                basic: false,
                leader: s.leader,
            },
        );
    }
    let mut open_row = None;
    batch.finish(app, ui, painter, proj, |index, rect, clicked| {
        let Some(s) = shown.get_mut(index) else { return };
        if clicked {
            open_row = Some(s.clone());
        }
        s.text = rect;
        if rect.is_positive() {
            solidcraft_ui_registry::publish_handle(&format!("feature_value_text:{}", s.input.name), rect.center());
        }
    });
    if let Some(s) = open_row {
        open(app, s);
    }
    remember(view, frame, shown);
    if drag.is_some() || under.as_ref().is_some_and(|(s, arrow)| *arrow && s.line.is_some()) {
        ui.ctx().set_cursor_icon(if drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }
    edit_box(app, ui, feature);
}

/// The box a click opened: Enter changes the value, Escape or a click elsewhere closes it.
fn edit_box(app: &mut SolveApp, ui: &egui::Ui, feature: u64) {
    let Some(mut edit) = EDIT.with(|e| e.borrow_mut().take()) else { return };
    if !edit.snapshot.current(app, feature) {
        return;
    }
    let mut apply = false;
    let mut close = false;
    let ctx = ui.ctx().clone();
    crate::ui_kit::Container::new(&ctx, crate::ui_kit::Surface::Canvas)
        .area(egui::Id::unique("feature_value_edit"))
        .fixed_pos(edit.label.left_bottom() + vec2(0., Tokens::get().space_8))
        .order(egui::Order::Foreground)
        .show(&ctx, |ui| {
            crate::ui_kit::Container::show_backing(ui, crate::ui_kit::Container::popup_frame(ui.style()), |ui| {
                // A small box at the value, not one across the view.
                ui.set_max_width(EDIT_W);
                ui.horizontal(|ui| {
                    crate::ui_kit::text(ui, solidcraft_ui_text::tr_label(edit.input.label), crate::ui_kit::Text::Inline);
                    let r = match &mut edit.entry {
                        Entry::Quantity(editor) => editor.show(ui),
                        Entry::Other(text) => crate::ui_kit::cell_editor(ui, egui::Id::unique("feature_value_edit_text"), text, "", false),
                    };
                    if r.changed() {
                        let value = crate::length_input::eval(&app.session.doc, edit.entry.text(), edit.input.kind).ok().filter(|v| v.is_finite());
                        edit.preview = value.map(|v| if edit.input.kind == Kind::Angle { v.to_degrees() } else { v });
                        ctx.request_repaint();
                    }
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
    if !close {
        EDIT.with(|e| *e.borrow_mut() = Some(edit));
        return;
    }
    app.esc_handled = true;
    if apply && edit.entry.text().trim() != edit.opened.trim() {
        let text = typed(app, &edit.input, edit.entry.text());
        if let Err(e) = app.run("parameters.change", json!({"name": edit.input.name, "expression": text})) {
            app.set_status(e.to_string(), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
