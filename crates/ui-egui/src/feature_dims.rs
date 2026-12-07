//! A feature's own values on the model while Edit Dimensions shows them (#6642), next to its
//! sketch's dimensions (`crate::browser::dims_overlay`).
//!
//! An extrude's Distance and Distance 2 are dimension lines along the extrude, beside its profile:
//! a point where the side starts, and a filled arrowhead at its end that is a handle. Dragging
//! the arrowhead changes the distance in steps of the dimension step (Preferences › Sketch), or
//! freely with Alt; letting go changes the feature's input, one undo step. The feature's other
//! values (a fillet's radius, a chamfer's distance, a taper angle) are listed by the feature's
//! face or edge. A click on a value or an arrowhead opens a box that takes a number, a unit, an
//! expression or a parameter name: Enter changes the value through `parameters.change`, one undo
//! step, and Escape leaves it as it was. A value that is an expression has no arrowhead to drag,
//! so a drag never replaces the parameter it reads.

use std::cell::RefCell;

use cad_values::Vec3;
use egui::{Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind;
use solidcraft_engine::doc::{Direction, FeatureKind};
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// How near the pointer must be to an arrowhead to take it (screen points).
const GRAB_PX: f32 = 9.0;
/// The arrowhead at a dimension's moving end, which is the handle (screen points).
const HANDLE_PX: f32 = 18.0;
/// A dimension line's width (screen points); its rim is wider by 3.
const LINE_PX: f32 = 3.0;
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
    /// The profile point the line stands off from, and the offset it stands off by.
    foot: Vec3,
    off: Vec3,
}

/// A value as drawn this frame.
#[derive(Clone, Debug)]
struct Shown {
    input: Input,
    line: Option<Line>,
    /// The arrowhead's tip and which way it points on screen.
    tip: Option<(Pos2, egui::Vec2)>,
    /// The value's box.
    text: Rect,
}

#[derive(Clone, Debug)]
struct Drag {
    feature: u64,
    name: String,
    line: Line,
    start: f64,
    /// Where along the line the pointer took the arrowhead (mm from `base`).
    press: f64,
    step: f64,
    live: f64,
}

/// The box a click opened to type a value in.
#[derive(Clone, Debug)]
struct Edit {
    feature: u64,
    input: Input,
    text: String,
    at: Pos2,
    focused: bool,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
    static DRAWN: RefCell<Vec<Shown>> = const { RefCell::new(Vec::new()) };
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn unit(v: Vec3) -> Option<Vec3> {
    let len = dot(v, v).sqrt();
    (len.is_finite() && len > 1e-12).then(|| v / len)
}

/// Where along the line through `base` in direction `dir` (unit length) the pointer ray `(o, d)`
/// passes nearest, as the distance from `base`. `None` when the ray runs along the line.
fn along(o: Vec3, d: Vec3, base: Vec3, dir: Vec3) -> Option<f64> {
    let w = o - base;
    let (a, b, c) = (dot(d, d), dot(d, dir), dot(dir, dir));
    let (dd, e) = (dot(d, w), dot(dir, w));
    let denom = a * c - b * b;
    if !denom.is_finite() || denom.abs() < 1e-12 * a * c {
        return None;
    }
    let t = (a * e - b * dd) / denom;
    t.is_finite().then_some(t)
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
    let doc = &app.session.doc;
    let Some(f) = doc.feature(id) else { return Vec::new() };
    let live = app.session.model.state().driven_params();
    doc.param_completion_rows_with(Some(&live))
        .into_iter()
        .filter(|r| r.source == "feature" && !r.read_only && r.text.is_none() && r.feature.as_deref() == Some(f.name.as_str()))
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
    let Some(n) = unit(ss.plane.normal()) else { return Vec::new() };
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
    let out = foot - middle;
    let out = unit(out - n * dot(out, n)).unwrap_or(Vec3::ZERO);
    let per_mm = proj.to_screen(foot).zip(proj.to_screen(foot + out)).map(|(a, b)| a.distance(b)).filter(|v| v.is_finite() && *v > 1e-4);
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
        lines.push(("Distance", Line { from: base - n * (d1 / per), base, dir: n, per, foot, off }));
    } else {
        lines.push(("Distance", Line { from: base, base, dir: n * side, per: 1.0, foot, off }));
        // The second side goes the other way from wherever the first side went.
        if value("Distance 2").is_some() && extent.to2.is_none() && !extent.through_all2 {
            let first = if side * d1 < 0.0 { -1.0 } else { 1.0 };
            lines.push(("Distance 2", Line { from: base, base, dir: n * -first, per: 1.0, foot, off }));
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
    let sketch = fields.get("sketch")?.as_u64()?;
    let st = crate::open_meshing::still_world(app);
    let ss = st.sketch(sketch)?;
    let points: Vec<_> = ss.profiles.iter().flat_map(|p| p.region.outer.polyline(1e-2)).collect();
    (!points.is_empty()).then(|| ss.plane.to_world(points.iter().fold(cad_values::Vec2::ZERO, |a, p| a + *p) * (1.0 / points.len() as f64)))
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
    let live = DRAG.with(|d| d.borrow().as_ref().filter(|d| d.feature == id).map(|d| (d.name.clone(), d.live)));
    for v in &mut values {
        if let Some((_, l)) = live.as_ref().filter(|(n, _)| *n == v.name) {
            v.value = *l;
        }
    }
    let lines = extrude_lines(app, proj, id, &values);
    let font = FontId::proportional(Tokens::get().font_caption * crate::prefs::dimension_text_scale(&app.preferences));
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
        let Some(toward) = along_screen.map(|d| d.normalized()).filter(|d| d.is_finite()) else { continue };
        let sign = if v.value < 0.0 { -1.0 } else { 1.0 };
        let toward = toward * sign;
        let tip = if a.distance(b) >= STUB_PX { b } else { a + toward * STUB_PX };
        let galley = painter.layout_no_wrap(shown_text(app, &v, v.value), font.clone(), Color32::PLACEHOLDER);
        let mid = a + (tip - a) * 0.5;
        let across = vec2(-toward.y, toward.x);
        let across = if across.x < 0.0 { -across } else { across };
        let text = Align2::LEFT_CENTER.anchor_size(mid + across * 8.0, galley.size()).expand(2.0);
        out.push(Shown { input: v, line: Some(line.clone()), tip: Some((tip, toward)), text });
    }
    if !listed.is_empty()
        && let Some(at) = list_anchor(app, id).and_then(|p| proj.to_screen(p))
    {
        for (row, v) in listed.into_iter().enumerate() {
            let words = format!("{} {}", solidcraft_ui_text::tr_label(v.label), shown_text(app, &v, v.value));
            let galley = painter.layout_no_wrap(words, font.clone(), Color32::PLACEHOLDER);
            let text = Align2::RIGHT_CENTER.anchor_size(at + vec2(-LIST_PX, row as f32 * ROW_PX), galley.size()).expand(2.0);
            out.push(Shown { input: v, line: None, tip: None, text });
        }
    }
    Some((id, out))
}

/// The middle of an arrowhead: where it is grabbed.
fn grip(tip: Pos2, toward: egui::Vec2) -> Pos2 {
    tip - toward * (HANDLE_PX * 0.5)
}

/// The value drawn last frame under `pos`, and whether it was its arrowhead.
fn hit(pos: Pos2) -> Option<(Shown, bool)> {
    DRAWN.with(|d| {
        let d = d.borrow();
        let arrow = d
            .iter()
            .filter_map(|s| s.tip.map(|(tip, toward)| (s, grip(tip, toward).distance(pos).min(tip.distance(pos)))))
            .filter(|(_, dist)| *dist <= GRAB_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(s, _)| (s.clone(), true));
        arrow.or_else(|| d.iter().rev().find(|s| s.text.expand(2.0).contains(pos)).map(|s| (s.clone(), false)))
    })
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
    let Some(line) = s.line.filter(|_| solidcraft_engine::doc::expr::is_literal(&s.input.expression)) else { return false };
    let (o, d) = proj.ray(press);
    let Some(t) = along(o, d, line.base + line.off, line.dir) else { return false };
    EDIT.with(|e| *e.borrow_mut() = None);
    let start = s.input.value;
    DRAG.with(|d| {
        *d.borrow_mut() = Some(Drag { feature, name: s.input.name, line, start, press: t, step: app.preferences.dimension_step_mm, live: start })
    });
    true
}

pub(crate) fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

/// Follow the pointer along the dimension line (shown at once; kept when the drag ends). Alt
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
            }
        }
    });
}

/// The drag is over: the feature takes the dragged value, as one undo step.
pub(crate) fn drag_end(app: &mut SolveApp) {
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return };
    if d.live != d.start {
        let text = crate::length_input::model_drag(&app.session.doc, d.live, d.step, app.preferences.length_decimals);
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
/// and the dimensions of that feature's sketch, as Edit Dimensions does (#6642); anything else
/// hides them. Nothing shows while a window, a tool or a sketch is open. In an assembly (two or
/// more components, `template::is_assembly`) a click on a component picks it to move and join,
/// so only a face of the active component shows them; Edit Dimensions in a face's menu still
/// shows any.
pub(crate) fn face_clicked(app: &mut SolveApp, sel: Option<&solidcraft_engine::Sel>) {
    if !app.preferences.dimensions_on_face_click || app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        return;
    }
    let doc = &app.session.doc;
    let assembly = solidcraft_engine::doc::drawing::template::is_assembly(doc);
    let active = app.session.active_component;
    let shown = match sel {
        Some(solidcraft_engine::Sel::Face { body, index, .. }) => {
            let st = crate::open_meshing::still_world(app);
            let feature = st
                .body(body)
                .filter(|b| !assembly || (active != 0 && doc.model_body_component(b) == active))
                .and_then(|b| crate::context_menu::face_feature(app, b, *index));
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

/// A click while Edit Dimensions shows values (true: it took the click). On a feature value or
/// its arrowhead it opens the box to type the value in; on one of the sketch's dimensions it
/// opens that dimension's value, as a double-click does.
pub(crate) fn click(app: &mut SolveApp, pos: Pos2) -> bool {
    if let Some(feature) = target(app)
        && let Some((s, _)) = hit(pos)
    {
        let at = s.text.left_center();
        EDIT.with(|e| *e.borrow_mut() = Some(Edit { feature, text: s.input.expression.clone(), input: s.input, at, focused: false }));
        return true;
    }
    app.viewport.edit_dimensions.is_some() && crate::dim_view::model_text_at(pos) && crate::dim_view::model_double_click(app, pos)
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

/// The feature's values, their dimension lines and arrowheads, and the box a click opened.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &Painter, proj: &Proj, hover: Option<Pos2>) {
    let Some((feature, shown)) = layout(app, painter, proj) else {
        cancel();
        DRAWN.with(|d| d.borrow_mut().clear());
        return;
    };
    DRAWN.with(|d| *d.borrow_mut() = shown.clone());
    let tk = Tokens::get();
    let drag = DRAG.with(|d| d.borrow().as_ref().map(|d| d.name.clone()));
    let under = hover.and_then(hit);
    let rim = tk.sketch_halo;
    for s in &shown {
        let lit =
            drag.as_deref() == Some(s.input.name.as_str()) || (drag.is_none() && under.as_ref().is_some_and(|(u, _)| u.input.name == s.input.name));
        // The sketch dimensions' colour (the theme's, or the one Preferences sets), the accent
        // while hovered or dragged, each line and mark over a rim in the theme's halo colour so
        // it reads on any face.
        let colour = if lit { tk.accent } else { crate::prefs::dimension_colour(&app.preferences, false) };
        if let (Some(line), Some((tip, toward))) = (&s.line, s.tip) {
            let end = line.base + line.dir * (s.input.value / line.per);
            // Thin extension lines from the profile out to the dimension line, at both ends.
            let ext = |p: Vec3| proj.to_screen(p).zip(proj.to_screen(p + line.off * 1.25));
            for p in [line.foot + (line.from - line.base), line.foot + (end - line.base)] {
                if let Some((a, b)) = ext(p) {
                    painter.line_segment([a, b], Stroke::new(1.0, colour));
                }
            }
            if let Some(start) = proj.to_screen(line.from + line.off) {
                let run = [start, tip];
                if start.distance(tip) > 0.5 {
                    crate::icons::markers::rounded_rim_line(painter, &run, LINE_PX + 3.0, rim);
                    painter.line_segment(run, Stroke::new(LINE_PX, colour));
                }
                if start.distance(tip) > HANDLE_PX {
                    painter.circle(start, LINE_PX + 1.5, colour, Stroke::new(1.5, rim));
                }
            }
            // An expression's value has no handle to drag: a plain arrowhead marks its end.
            let handle = solidcraft_engine::doc::expr::is_literal(&s.input.expression);
            let len = if handle { HANDLE_PX } else { HANDLE_PX * 0.6 };
            arrowhead(painter, tip, toward, len, colour, Stroke::new(1.5, rim));
            if handle {
                solidcraft_ui_registry::publish_handle(&format!("feature_value:{}", s.input.name), grip(tip, toward));
            }
        }
        // A small value on a light backing, so it hides as little of the model as it can.
        let words = if s.line.is_some() {
            shown_text(app, &s.input, s.input.value)
        } else {
            format!("{} {}", solidcraft_ui_text::tr_label(s.input.label), shown_text(app, &s.input, s.input.value))
        };
        let galley =
            painter.layout_no_wrap(words, FontId::proportional(tk.font_caption * crate::prefs::dimension_text_scale(&app.preferences)), colour);
        painter.rect_filled(s.text, 2.0, tk.panel.gamma_multiply(if lit { 0.9 } else { 0.6 }));
        painter.galley(s.text.min + vec2(2.0, 2.0), galley, Color32::PLACEHOLDER);
        solidcraft_ui_registry::publish_handle(&format!("feature_value_text:{}", s.input.name), s.text.center());
    }
    if drag.is_some() || under.as_ref().is_some_and(|(s, arrow)| *arrow && s.line.is_some()) {
        ui.ctx().set_cursor_icon(if drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }
    edit_box(app, ui, feature);
}

/// A filled arrowhead `len` long with its tip at `tip`, pointing along `dir` (screen points),
/// with `rim` round it.
fn arrowhead(painter: &Painter, tip: Pos2, dir: egui::Vec2, len: f32, colour: Color32, rim: Stroke) {
    let d = dir.normalized();
    if !d.is_finite() || d.length() < 0.5 {
        return;
    }
    let back = tip - d * len;
    let side = vec2(-d.y, d.x) * (len * 0.42);
    painter.add(egui::Shape::convex_polygon(vec![tip, back + side, back - side], colour, rim));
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
    if apply && edit.text.trim() != edit.input.expression {
        let text = typed(app, &edit.input, &edit.text);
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
    fn the_pointer_ray_finds_its_place_along_the_line() {
        let t = along(Vec3::new(7.0, 0.0, 50.0), Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0));
        assert!(t.is_some_and(|t| (t - 7.0).abs() < 1e-9), "{t:?}");
        assert_eq!(along(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)), None);
    }
}
