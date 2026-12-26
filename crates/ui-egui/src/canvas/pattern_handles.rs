//! The handles of Circular Pattern and Pattern on Path (#41262), for a new pattern and in Edit
//! Feature. Circular Pattern draws the arc its copies cover, through the original, and a grip at
//! the arc's end turns the total angle. Pattern on Path draws a mark on the path at the copy the
//! value places, the second one for Spacing and the last one for Distance, and a drag slides it
//! along the path. A handle and its field are one value: a pull writes the field, and typing moves
//! the handle.
//!
//! What a handle moves on comes from the engine, read as the pattern builds
//! ([`solidcraft_engine::Session::pattern_guide_for_edit`]), and is kept until something else in
//! the window changes, so a pull costs the same for 2 copies and for 200.
//!
//! A field that holds a parameter's name has its handle too, which changes the parameter: the field
//! reads `name = value`, and OK and the preview set the parameter first ([`parameter_change`]). A
//! formula is never replaced by a pull: its field has no handle.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use cad_geom::axis_geom::{Orbit, nearest_turn};
use cad_values::Vec3;
use egui::{Id, Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition, is_literal};
use solidcraft_engine::doc::{Document, PatternGuide, PatternRun, PatternTurn};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::Proj;

/// The names the handles are published under for scenarios and the control channel.
const ANGLE: &str = "pattern_angle";
const PATH: &str = "pattern_path";

/// The steps a pulled angle goes in, and the least one it leaves (degrees), and the least one it
/// leaves while the handles run free. At 0 every copy would lie on the original.
const ANGLE_STEP: f64 = 5.0;
const LEAST_FREE_ANGLE: f64 = 0.1;

/// The least length a pull leaves while the handles run free (mm).
const LEAST_FREE_LENGTH: f64 = 1e-3;

/// How many straight pieces the arc is drawn in.
const ARC_PIECES: u32 = 72;

/// An original nearer the axis on screen than this share of a turn ring's radius has no circle a
/// grip could be turned on: the arc then has the ring's radius.
const LEAST_ORBIT: f64 = 0.25;

fn handle_id(kind: &Kind) -> Option<Id> {
    match kind {
        // `rotation_handle`'s own id for this name.
        Kind::PatternCirc { .. } => Some(Id::unique(("sc_rotator", ANGLE))),
        Kind::PathPattern { .. } => Some(Id::unique("sc_pattern_path_handle")),
        _ => None,
    }
}

/// Whether `id` is the handle of the open pattern window `kind`.
pub(super) fn is_handle(kind: &Kind, id: Id) -> bool {
    handle_id(kind) == Some(id)
}

/// The text of the value the window's handle moves.
fn text(kind: &Kind) -> Option<&String> {
    match kind {
        Kind::PatternCirc { angle, .. } => Some(angle),
        Kind::PathPattern { spacing, .. } => Some(spacing),
        _ => None,
    }
}

fn text_mut(kind: &mut Kind) -> Option<&mut String> {
    match kind {
        Kind::PatternCirc { angle, .. } => Some(angle),
        Kind::PathPattern { spacing, .. } => Some(spacing),
        _ => None,
    }
}

/// How a pull writes its field.
enum Field {
    /// The value alone, in place of the number there.
    Number,
    /// `name = value`: the parameter the field names, or defines.
    Parameter {
        name: String,
        /// The parameter has no unit, so its value is written without one.
        bare: bool,
    },
}

impl Field {
    /// How a pull writes the field that reads `text`; `None` for one it must leave alone, a formula
    /// or the name of a parameter that is itself worked out from others.
    fn of(doc: &Document, text: &str, kind: ValueKind, pulled: Option<&str>) -> Option<Field> {
        let text = text.trim();
        if is_literal(text) {
            return Some(Field::Number);
        }
        let (name, value) = match definition(text) {
            Some((name, value)) => (name, Some(value)),
            None => (text.strip_prefix('#').unwrap_or(text), None),
        };
        let param = doc.param(name);
        let own = match (param, value) {
            // A parameter this field makes, or one the handle pulled before.
            (None, Some(value)) => value,
            (Some(_), Some(value)) if pulled == Some(name) => value,
            (Some(param), None) if !param.model => param.expr.trim(),
            _ => return None,
        };
        if !is_literal(own) {
            return None;
        }
        let bare = param.is_some_and(|param| param.kind() == ValueKind::Unitless);
        // A number without a unit has to mean the same in the field as in the parameter.
        let same = |a: &str, b: &str| {
            let read = |text| crate::length_input::eval(doc, text, kind).ok();
            read(a).zip(read(b)).is_some_and(|(a, b)| (a - b).abs() <= 1e-9 * a.abs().max(1.0))
        };
        let fits = match param {
            Some(param) if bare => same(name, param.expr.trim()),
            Some(param) => param.kind() == kind,
            None => true,
        };
        fits.then(|| Field::Parameter { name: name.to_owned(), bare })
    }

    /// Write `value`, a number with its unit.
    fn write(&self, app: &SolveApp, d: &mut Dialog, value: String) {
        let text = match self {
            Field::Number => value,
            Field::Parameter { name, bare } => {
                let number = value.split_once(' ').map_or(value.as_str(), |(number, _)| number);
                if app.session.doc.param(name).is_some() {
                    d.pulled_parameter = Some(name.clone());
                }
                format!("{name} = {}", if *bare { number } else { &value })
            }
        };
        if let Some(field) = text_mut(&mut d.kind) {
            *field = text;
        }
    }
}

/// The parameter the window's handle pulled and the value its field gives it, while the field still
/// reads so.
fn pulled(app: &SolveApp, d: &Dialog) -> Option<(String, String)> {
    let pulled = d.pulled_parameter.as_deref()?;
    let (name, value) = definition(text(&d.kind)?)?;
    let known = app.session.doc.param(name).is_some_and(|param| !param.model);
    (name == pulled && known && !value.is_empty()).then(|| (name.to_owned(), value.to_owned()))
}

/// The dialog with `text` in the field, and no parameter pulled.
fn with_text(d: &Dialog, text: String) -> Option<Dialog> {
    let mut d = d.clone();
    d.pulled_parameter = None;
    *text_mut(&mut d.kind)? = text;
    Some(d)
}

/// A pull that set a parameter, as commands: the dialog with the parameter's name in its field, and
/// the command that gives the parameter its value, to run first.
pub(crate) fn parameter_change(app: &SolveApp, d: &Dialog) -> Option<(Dialog, (String, Value))> {
    let (name, value) = pulled(app, d)?;
    let unit = app.session.doc.param(&name).map(|param| param.unit.clone())?;
    let change = json!({"name": name, "expression": crate::dim_view::window::in_unit(&value, &unit)});
    Some((with_text(d, name)?, ("parameters.change".into(), change)))
}

/// The dialog with a pulled parameter's new value itself in the field, for what is worked out
/// before OK sets the parameter; `None` when none was pulled.
pub(crate) fn with_pulled_value(app: &SolveApp, d: &Dialog) -> Option<Dialog> {
    with_text(d, pulled(app, d)?.1)
}

/// What a guide was read for: everything in the window but the value the handle moves.
#[derive(Clone, PartialEq)]
struct Key {
    session: u64,
    revision: u64,
    editing: Option<u64>,
    component: u64,
    frame: solidcraft_engine::doc::Mat,
    command: &'static str,
    params: Value,
}

#[derive(Clone)]
struct Kept {
    key: Key,
    guide: Option<Arc<PatternGuide>>,
}

#[cfg(test)]
thread_local! {
    static GUIDES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread has read a guide from the engine.
#[cfg(test)]
pub(crate) fn guides_read() -> usize {
    GUIDES_READ.with(std::cell::Cell::get)
}

/// What the window's handle moves on. `None` where its value places no copy by itself, and while
/// the pattern still misses a pick or can't be read.
fn guide(app: &SolveApp, ctx: &egui::Context, d: &Dialog) -> Option<Arc<PatternGuide>> {
    let any = if matches!(d.kind, Kind::PatternCirc { .. }) { "360 deg" } else { "1 mm" };
    let (command, params) = crate::dialogs::pattern_skip_params(app, &with_text(d, any.into())?)?;
    let session = &app.session;
    let editing = d.editing.map(|(id, _)| id);
    let component = editing.and_then(|id| session.doc.feature(id)).map_or(session.active_component, |feature| feature.component);
    let frame = crate::dialogs::feature_frame(session, component);
    let key = Key { session: session.uid, revision: session.revision, editing, component, frame, command, params };
    let slot = Id::unique("sc_pattern_guide");
    if let Some(kept) = ctx.data(|m| m.get_temp::<Kept>(slot))
        && kept.key == key
    {
        return kept.guide;
    }
    #[cfg(test)]
    GUIDES_READ.with(|read| read.set(read.get() + 1));
    let mut scratch = session.scratch();
    if component != scratch.active_component {
        scratch.active_component = component;
        scratch.active_occurrence_path = None;
    }
    let guide = scratch.pattern_guide_for_edit(command, &key.params, editing).ok().flatten().map(Arc::new);
    ctx.data_mut(|m| m.insert_temp(slot, Kept { key, guide: guide.clone() }));
    guide
}

/// A pull under way.
#[derive(Clone, Copy, Debug)]
struct Pull {
    /// The window it is in ([`Dialog::opened`]).
    opened: u64,
    /// Where the pointer has taken the value, on past where it stops.
    reached: f64,
}

fn pull_slot() -> Id {
    Id::unique("sc_pattern_pull")
}

fn pull_under_way(ctx: &egui::Context, d: &Dialog) -> Option<Pull> {
    ctx.data(|m| m.get_temp::<Pull>(pull_slot())).filter(|pull| pull.opened == d.opened)
}

/// Where the drag of the handle `id` has taken its value, from `now`: `pointed` is the value under
/// the pointer, which comes round again every `lap`, and is read as the one nearest the last. So a
/// pointer that goes on past the end of a full turn, or of a closed path, stays past it. `None`
/// while the handle is not pulled.
fn follow(ctx: &egui::Context, d: &mut Dialog, id: Id, now: f64, pointed: Option<f64>, lap: Option<f64>) -> Option<f64> {
    if !crate::motion::primary_dragging(ctx, id) {
        ctx.data_mut(|m| m.remove::<Pull>(pull_slot()));
        return None;
    }
    // A drag of the handle, not a click: its release picks nothing and it is one undo step. A pull
    // Esc took back stays the handle's until the button comes up.
    let under_way = pull_under_way(ctx, d);
    let moves = ctx.input(|i| i.pointer.is_decidedly_dragging() && i.pointer.total_drag_delta().is_some_and(|delta| delta != egui::Vec2::ZERO));
    if d.drag_undo.rests() || under_way.is_some() || moves {
        crate::tool_modifiers::set_manipulator_dragging(true);
    }
    if d.drag_undo.rests() || (under_way.is_none() && !moves) {
        return None;
    }
    let pointed = pointed?;
    let last = under_way.map_or(now, |pull| pull.reached);
    let reached = lap.map_or(pointed, |lap| nearest_turn(pointed, last, lap));
    ctx.data_mut(|m| m.insert_temp(pull_slot(), Pull { opened: d.opened, reached }));
    d.drag_undo.pulls();
    Some(reached)
}

/// Draw the open pattern window's handle, take its drag, and show its value beside it. False where
/// it has none and the value box stands as every tool's does: at the original at `base`.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, base: Vec3, focus: bool) -> bool {
    if handle_id(&d.kind).is_none() || d.primary().is_none() {
        return false;
    }
    let ctx = ui.ctx().clone();
    let pulled_before = pull_under_way(&ctx, d).is_some();
    let before = text(&d.kind).cloned();
    let handle = match guide(app, &ctx, d).as_deref() {
        Some(PatternGuide::Turn(turn)) => turn_angle(app, ui, painter, proj, d, turn, base),
        Some(PatternGuide::Run(run)) => slide(app, ui, painter, proj, d, run),
        None => None,
    };
    if text(&d.kind) != before.as_ref() {
        // The handle was drawn for the value before.
        ctx.request_repaint();
    }
    let pulls = pull_under_way(&ctx, d).is_some();
    super::box_takes_keyboard(&ctx, d, pulls, pulled_before && !pulls);
    d.handle_grip = handle.map(|at| egui::Rect::from_center_size(at, egui::vec2(20.0, 20.0)));
    let value = Id::unique("sc_canvas_value");
    // While what is typed has no handle (half a number, a formula), the box stays where the handle
    // last was, so it keeps the keyboard.
    let typing = ctx.memory(|m| m.has_focus(value) || m.had_focus_last_frame(value));
    d.handle_box = handle.or(d.handle_box.filter(|_| typing));
    let Some(at) = d.handle_box else { return false };
    if let Some((label, _, value)) = d.primary() {
        super::box_beside(app, ui, proj, label, value, at, handle, focus || pulls);
    }
    true
}

/// Circular Pattern: the arc of the total angle and the grip at its end. Where the grip is, when it
/// is in the view.
fn turn_angle(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    turn: &PatternTurn,
    base: Vec3,
) -> Option<Pos2> {
    let doc = &app.session.doc;
    let typed = text(&d.kind)?.clone();
    let field = Field::of(doc, &typed, ValueKind::Angle, d.pulled_parameter.as_deref())?;
    let total = crate::length_input::eval(doc, &typed, ValueKind::Angle).ok().filter(|total| total.abs() <= TAU + 1e-9)?;
    let arc = turn.arc(total)?;
    let ring = crate::gizmo::ring_radius(proj, base);
    let orbit = Orbit::of(base, turn.origin, turn.axis)
        .filter(|orbit| ring.is_none_or(|ring| orbit.radius >= ring * LEAST_ORBIT))
        .or_else(|| Orbit::round(base, turn.axis, ring?))?;
    let on_arc = |k: u32| orbit.at(arc.start + (arc.end - arc.start) * f64::from(k) / f64::from(ARC_PIECES));
    let line: Vec<Pos2> = (0..=ARC_PIECES).filter_map(|k| proj.to_screen(on_arc(k))).collect();
    painter.add(egui::Shape::line(line, Stroke::new(2.0, Tokens::get().manipulator)));
    let mut pointed = String::new();
    let (scale, Orbit { centre, x, y, radius }) = (arc.per_end, orbit);
    // Half a turn either way of the grip: `follow` counts the whole ones.
    let range = ((arc.end - PI) * scale, (arc.end + PI) * scale);
    let end = super::rotation_handle(ui, painter, proj, centre, x, y, turn.axis, radius, arc.end, scale, 0.0, range, ANGLE, &mut pointed)?;
    let pointed = pointed.strip_suffix(" deg").and_then(|degrees| degrees.parse().ok());
    let lap = 360.0 * scale.abs();
    if let Some(reached) = follow(ui.ctx(), d, Id::unique(("sc_rotator", ANGLE)), total.to_degrees(), pointed, Some(lap)) {
        // An angle against the axis stays so: past nothing at all it would jump to a full turn.
        let way = if total < 0.0 { -1.0 } else { 1.0 };
        let (degrees, least) = if crate::tool_modifiers::manipulator_free() {
            (reached * way, LEAST_FREE_ANGLE)
        } else {
            ((reached * way / ANGLE_STEP).round() * ANGLE_STEP, ANGLE_STEP)
        };
        let number = format!("{:.1}", degrees.clamp(least, 360.0) * way);
        field.write(app, d, format!("{} deg", number.trim_end_matches('0').trim_end_matches('.')));
    }
    proj.rect.contains(end).then_some(end)
}

/// Pattern on Path: the mark on the path at the copy the value places. Where it is.
fn slide(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, run: &PatternRun) -> Option<Pos2> {
    let doc = &app.session.doc;
    let typed = text(&d.kind)?.clone();
    let field = Field::of(doc, &typed, ValueKind::Length, d.pulled_parameter.as_deref())?;
    let (low, high) = (run.points.first()?.0, run.points.last()?.0);
    // A length typed to a few places may lie past the end by a hair, and still builds.
    let hair = 1e-5 * (high - low);
    let now = crate::length_input::eval(doc, &typed, ValueKind::Length).ok().filter(|v| (low - hair..=high + hair).contains(v))?;
    let screen = super::path_on_screen(proj, &run.points);
    let id = handle_id(&d.kind)?;
    let mark = super::path_mark(ui, painter, proj, &screen, now.clamp(low, high), id, PATH)?;
    if let Some(reached) = follow(ui.ctx(), d, id, now, mark.moved, run.lap) {
        let free = crate::tool_modifiers::manipulator_free();
        let step = super::snap_step(app.cam.half_height(), super::grid_draw_context(app, proj));
        let least = if free { LEAST_FREE_LENGTH } else { step };
        let mut length = if free { reached } else { (reached / step).round() * step };
        if length.abs() < least * 0.5 {
            // At 0 every copy would lie on the original.
            length = if reached < 0.0 || high <= 0.0 { -least } else { least };
        }
        // Where the pull stops: at the last step short of a whole loop, which would put the copy
        // back on the original, or exactly at an end of the path.
        let end = if let Some(lap) = run.lap {
            let last = if free { lap - least } else { ((lap / step - 0.5).floor() * step).max(least.min(lap * 0.5)) };
            (reached.abs() >= lap || length.abs() > last).then(|| last.copysign(reached))
        } else if low < 0.0 && (reached <= low || length < low) {
            Some(low)
        } else if high > 0.0 && (reached >= high || length > high) {
            Some(high)
        } else {
            None
        };
        let length = end.unwrap_or(length);
        // A length whose mark would leave the view is not written, so the mark stays to carry on
        // the drag.
        if super::path_point_in_view(proj, &screen, length).is_some() {
            let value = if free || (end.is_some() && run.lap.is_none()) {
                super::format_len(doc, length)
            } else {
                super::format_len_triad_drag(doc, length, step, app.preferences.length_decimals)
            };
            field.write(app, d, value);
        }
    }
    Some(mark.at)
}
