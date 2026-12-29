//! Scale's box and grips (#41269). While the Scale window is open, the box around the picked
//! bodies shows on the model at the factors in the window, with square grips that pull them: one
//! at the corner farthest from the base point for a uniform scale, one on each of the three faces
//! away from it for a factor per axis. The base point stays where it is, and the grip stays under
//! the pointer.
//!
//! A pull writes the window's factor, in steps of 0.05 or, with the free-drag key held, freely.
//! A factor that only names a parameter keeps the name: the pull changes the parameter, which the
//! window holds until OK sets it with the scale in one undo step ([`add_parameters`]) and Cancel
//! drops. A formula has no grip, as a pull could only replace it. Nor has a parameter that also
//! sizes or places something the Scale starts from ([`moves_the_box`]).
//!
//! The box, the grips and the factor a pull gives are worked out by [`cad_geom::scale_box`], in
//! the frame the engine scales the bodies in.

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::Proj;
use cad_geom::scale_box::{Grip, Pull, ScaleBox};
use egui::{Pos2, Stroke, vec2};
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::construct::GeoRef;
use solidcraft_engine::doc::expr::{Kind as ValueKind, is_bare_number};
use solidcraft_engine::doc::{
    BodyName, Document, FeatureKind, IDENTITY, Mat, ModelState, ParamUser, apply_point, apply_vector, mat_inverse, mat_mul,
};
use solidcraft_kernel::api::Vec3;
use solidcraft_theme::Tokens;
use std::sync::Weak;

/// Where the dialog keeps the parameters its grips changed: name to value. Not a parameter of the
/// Scale: OK sends them as their own command.
pub(crate) const PARAMETERS: &str = "scale_parameters";
/// What a pulled factor steps by.
const STEP: f64 = 0.05;
/// How far (radians) a grip's line may turn from the view and still count as seen end on: it shows
/// under a sixth of its length there, where a Move arrow turns to the screen's way too.
const END_ON: f64 = 0.167;
/// The side of a grip's square, and of the square about it a press takes it in (points).
const SIDE: f32 = 10.0;
const REACH: f32 = 24.0;

/// The grips' state in an open Scale dialog. UI state only, never saved or sent with a command.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScaleGrips {
    /// The box last worked out, kept while what it was worked out from stays the same.
    placed: Option<Placed>,
    /// Where a press takes a grip, from the last frame drawn: navigation leaves those alone.
    grips: Vec<egui::Rect>,
    drag: Option<Drag>,
    /// Whether each parameter asked about moves the box, while the design stays the same.
    movers: Option<(Weak<Document>, Vec<(String, bool)>)>,
}

/// A pull in progress.
#[derive(Clone, Debug)]
struct Drag {
    pull: Pull,
    /// The grip and its axes where it was taken: the pull goes along that line to its end, though
    /// the box may turn while it lasts, or its other sides move.
    grip: Grip,
    axes: Mat,
    /// Where it was pressed, and how far past the grip along its line that was: the grip follows
    /// the pointer from there instead of jumping onto it.
    press: Pos2,
    gap: f64,
    /// Seen end on, a pull along the line does not show: it goes by the pointer's way on screen, as
    /// a head-on Move arrow's does. How far along the line it began, and the mm of a pixel there.
    head_on: Option<(f64, f64)>,
    /// The pointer has left the place of the press: a press alone changes nothing.
    moved: bool,
    /// The dialog's values before the pull, which Escape puts back.
    before: Box<(Kind, Map<String, Value>)>,
    /// Escape ended it: the rest of the drag changes nothing.
    cancelled: bool,
}

#[derive(Clone, Debug)]
struct Placed {
    from: Source,
    stand: Option<Stand>,
}

/// What the box depends on.
#[derive(Clone, Debug)]
struct Source {
    model: Weak<ModelState>,
    world: Weak<ModelState>,
    bodies: Vec<String>,
    base: Option<Sel>,
    kept: [Option<Value>; 2],
    turn: Option<Mat>,
}

impl Source {
    fn same(&self, other: &Source) -> bool {
        Weak::ptr_eq(&self.model, &other.model)
            && Weak::ptr_eq(&self.world, &other.world)
            && self.bodies == other.bodies
            && self.base == other.base
            && self.kept == other.kept
            && self.turn == other.turn
    }
}

/// The box around the bodies before the scale, and where its axes stand in the world.
#[derive(Clone, Copy, Debug)]
struct Stand {
    axes: Mat,
    shape: ScaleBox,
}

/// Whether `d` is the dialog these grips belong to.
pub(crate) fn applies(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Scale { .. })
}

/// Whether a press at `p` belongs to a grip (drawn there in the last frame, or being pulled), so
/// navigation leaves it to them.
pub(crate) fn owns_pointer(d: &Dialog, p: Pos2) -> bool {
    applies(d) && (d.scale_grips.drag.is_some() || d.scale_grips.grips.iter().any(|r| r.contains(p)))
}

/// The grips on screen, which the floating value box keeps off.
pub(crate) fn obstacles(d: &Dialog) -> &[egui::Rect] {
    if applies(d) { &d.scale_grips.grips } else { &[] }
}

/// Escape during a pull: the factors go back to what they were when it began, and the press is
/// used up, however often the frame asks. False when no grip is being pulled, and Escape works as
/// before.
pub(crate) fn cancel_drag(d: &mut Dialog) -> bool {
    let Some(drag) = d.scale_grips.drag.as_mut() else { return false };
    if !std::mem::replace(&mut drag.cancelled, true) {
        let (kind, extra) = (*drag.before).clone();
        (d.kind, d.extra) = (kind, extra);
        crate::dialog_drag_undo::cancelled(d);
    }
    true
}

/// The factor fields the window shows, one for each grip, and whether there is one per axis.
fn texts(kind: &Kind) -> Option<(bool, [&str; 3])> {
    match kind {
        Kind::Scale { per_axis: true, factor_x, factor_y, factor_z, .. } => Some((true, [factor_x, factor_y, factor_z])),
        Kind::Scale { factor, .. } => Some((false, [factor; 3])),
        _ => None,
    }
}

/// The values the grips gave parameters, not in the design yet: those the window's factors still
/// name. The box is drawn with these and OK sends these, so both always show the same. A value
/// whose name was typed over, as by `p * 2`, counts no more.
fn pulled_parameters(d: &Dialog) -> Map<String, Value> {
    let Some((held, (_, names))) = d.extra.get(PARAMETERS).and_then(Value::as_object).zip(texts(&d.kind)) else { return Map::new() };
    names.iter().filter_map(|name| Some((name.trim().to_string(), held.get(name.trim())?.clone()))).collect()
}

/// The user parameter whose name is all of `text`, where it holds a plain number: what a pull may
/// set. A dimension's or feature's own parameter (`d1`) belongs to that dimension or feature.
fn parameter<'a>(doc: &'a Document, text: &str) -> Option<&'a str> {
    let p = doc.param(text.trim())?;
    (!p.model && p.kind() == ValueKind::Unitless && is_bare_number(&p.expr)).then_some(p.name.as_str())
}

/// Whether the parameter `name` changes what the Scale starts from: a feature before it, or where
/// a body stands. The box is worked out from the design as it is, and to compute those features
/// again for each move of a pull would be far too slow, so such a parameter has no grip: a pull
/// would show a box that OK does not make.
fn moves_the_box(doc: &Document, edited: Option<u64>, name: &str) -> bool {
    let place = |id: u64| doc.features.iter().position(|f| f.id == id);
    // A new one goes where the history stands.
    let scale = edited.and_then(place).or(doc.marker).unwrap_or(doc.features.len());
    let before = |id: u64| place(id).is_some_and(|at| at < scale);
    let mut open = vec![name.to_string()];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(name) = open.pop() {
        for user in doc.param_readers(&name) {
            let moves = match user {
                // A feature's own named input, or a parameter that uses this one.
                ParamUser::Parameter { name } => {
                    let own = doc.features.iter().find(|f| f.param_names.contains(&name)).is_some_and(|f| before(f.id));
                    if seen.insert(name.clone()) {
                        open.push(name);
                    }
                    own
                }
                ParamUser::Feature { feature, .. } | ParamUser::Dimension { feature, .. } => before(feature),
                ParamUser::Joint { .. }
                | ParamUser::Occurrence { .. }
                | ParamUser::Mirror { .. }
                | ParamUser::Rule { .. }
                | ParamUser::Weld { .. } => true,
                ParamUser::Configuration { .. }
                | ParamUser::Quantity { .. }
                | ParamUser::PartNumber { .. }
                | ParamUser::Canvas { .. }
                | ParamUser::Section { .. } => false,
            };
            if moves {
                return true;
            }
        }
    }
    false
}

/// [`moves_the_box`], worked out once for each parameter while the design stays the same.
fn moves(app: &SolveApp, d: &mut Dialog, name: &str) -> bool {
    let doc = &app.session.doc;
    let design = std::sync::Arc::downgrade(doc);
    let edited = d.editing.map(|(id, _)| id);
    let (known, answers) = d.scale_grips.movers.get_or_insert_with(|| (design.clone(), Vec::new()));
    if !Weak::ptr_eq(known, &design) {
        (*known, *answers) = (design, Vec::new());
    }
    if let Some((_, answer)) = answers.iter().find(|(known, _)| known == name) {
        return *answer;
    }
    let answer = moves_the_box(doc, edited, name);
    answers.push((name.to_string(), answer));
    answer
}

/// The value of factor `text` with the parameters `pulled` ([`pulled_parameters`]). `None` where
/// the Scale would refuse it.
fn factor(doc: &Document, pulled: &Map<String, Value>, text: &str) -> Option<f64> {
    let text = text.trim();
    let value = match Some(pulled).filter(|changed| !changed.is_empty()) {
        _ if is_bare_number(text) => doc.eval(text, ValueKind::Unitless),
        Some(changed) if let Some(value) = changed.get(text).and_then(Value::as_str) => doc.eval(value, ValueKind::Unitless),
        // A formula may use a parameter that was pulled, through others too.
        Some(changed) => {
            let mut doc = doc.clone();
            for p in &mut doc.params {
                if let Some(value) = changed.get(&p.name).and_then(Value::as_str) {
                    p.expr = value.to_string();
                }
            }
            doc.eval(text, ValueKind::Unitless)
        }
        None => doc.eval(text, ValueKind::Unitless),
    };
    value.ok().filter(|f| *f > 1e-9 && *f < 1e6)
}

/// All three factors, the same one three times for a uniform scale.
pub(crate) fn factors(app: &SolveApp, d: &Dialog) -> Option<[f64; 3]> {
    let (_, [x, y, z]) = texts(&d.kind)?;
    let pulled = pulled_parameters(d);
    let read = |text| factor(&app.session.doc, &pulled, text);
    Some([read(x)?, read(y)?, read(z)?])
}

/// The parameters the grips changed that the window's factors still name, set after the Scale's
/// own command: OK runs both as one undo step, and the preview shows both.
pub(crate) fn add_parameters(d: &Dialog, commands: &mut Vec<(String, Value)>) {
    let changes = pulled_parameters(d);
    if !changes.is_empty() && !commands.is_empty() {
        commands.push(("parameters.change".into(), json!({"changes": changes})));
    }
}

/// Write a pulled factor: into its field, or, where that names a parameter, into the values the
/// window holds for its parameters.
fn write(doc: &Document, d: &mut Dialog, pull: Pull, value: f64) {
    let text = value.to_string();
    let Kind::Scale { factor, factor_x, factor_y, factor_z, .. } = &mut d.kind else { return };
    let field = match pull {
        Pull::Corner => factor,
        Pull::Face(0) => factor_x,
        Pull::Face(1) => factor_y,
        Pull::Face(_) => factor_z,
    };
    match parameter(doc, field) {
        Some(name) => {
            let held = d.extra.entry(PARAMETERS).or_insert_with(|| json!({}));
            if let Some(held) = held.as_object_mut() {
                held.insert(name.to_string(), json!(text));
            }
        }
        None => *field = text,
    }
}

/// The box and where it stands at `factors`, worked out again when the picks, the base point, the
/// directions or the model changed.
fn stand(app: &SolveApp, d: &mut Dialog, factors: [f64; 3]) -> Option<Stand> {
    let model = match d.editing {
        Some((id, _)) => app.session.model.state_before(id),
        None => app.session.model.state(),
    };
    // An edited Scale by different factors keeps the directions it was made with. As in the engine
    // they count only while the factors differ: three that are the same are a uniform scale.
    let turn = match d.editing.and_then(|(id, _)| app.session.doc.feature(id)).map(|f| &f.kind) {
        Some(FeatureKind::Scale { turn, .. }) if factors != [factors[0]; 3] => *turn,
        _ => None,
    };
    let from = Source {
        model: std::sync::Arc::downgrade(&model),
        world: std::sync::Arc::downgrade(&crate::open_meshing::session_world(&app.session)),
        bodies: crate::dialogs_move::bodies_of(app, d),
        base: crate::selection::items(&d.inputs, 1).first().cloned(),
        kept: ["origin", "about"].map(|key| d.extra.get(key).cloned()),
        turn,
    };
    if let Some(placed) = d.scale_grips.placed.as_ref().filter(|placed| placed.from.same(&from)) {
        return placed.stand;
    }
    let stand = find_stand(app, d, &model, &from);
    d.scale_grips.placed = Some(Placed { from, stand });
    stand
}

/// The box around the bodies as they are before this Scale, in the frame the engine scales them
/// in. None for bodies of parts placed differently, which one Scale does not take.
fn find_stand(app: &SolveApp, d: &Dialog, model: &ModelState, from: &Source) -> Option<Stand> {
    let session = &app.session;
    let frames = session.placed_document().body_frames_with_source(model);
    let placed = |name: &String| frames.iter().find(|(world, ..)| world == name);
    let (.., frame) = placed(from.bodies.first()?)?;
    let bodies = from.bodies.iter().map(|name| placed(name).filter(|(.., m)| m == frame).map(|(_, source, ..)| BodyName(source.clone())));
    let bodies = bodies.collect::<Option<Vec<_>>>()?;
    let edited = d.editing.and_then(|(id, _)| session.doc.feature(id));
    let turn = from.turn;
    let bounds = solidcraft_engine::doc::bodies_box(model, &bodies, turn.as_ref()).ok()?;
    let axes = turn.map_or(*frame, |turn| mat_mul(frame, &turn));
    // A point of the bodies' own frame, and one of the world, along the box's axes.
    let own = |p: Vec3| Some(apply_point(&mat_inverse(&turn.unwrap_or(IDENTITY))?, p));
    let world = |p: Vec3| Some(apply_point(&mat_inverse(&axes)?, p));
    // As the Scale's command takes it: the pick, else what an edited Scale keeps, else the centre.
    let base = match (&from.base, &from.kept) {
        // A face stands for its centre, a hole's or shaft's for its round end's.
        (Some(face @ Sel::Face { .. }), _) => world(crate::dialogs_assembly::snap_of(session, face)?.at)?,
        (Some(pick), _) => world(crate::dialogs_move::sel_point(app, d, Some(pick))?)?,
        (None, [Some(origin), _]) if !origin.is_null() => own(Vec3::from(serde_json::from_value::<[f64; 3]>(origin.clone()).ok()?))?,
        (None, [_, Some(about)]) if about.is_object() => {
            let about: GeoRef = serde_json::from_value(about.clone()).ok()?;
            let component = edited.map_or(session.active_component, |f| f.component);
            own(solidcraft_engine::doc::construct::scale_base(&session.doc, model, component, &about).ok()?)?
        }
        _ => bounds.center(),
    };
    Some(Stand { axes, shape: ScaleBox::new(bounds, base)? })
}

/// How far along `grip`'s line, placed by `axes`, the pointer at `p` is. None looking along it.
fn pointer(proj: &Proj, axes: &Mat, grip: &Grip, p: Pos2) -> Option<f64> {
    crate::canvas::along(proj, p, apply_point(axes, grip.from), apply_vector(axes, grip.along)).filter(|t| t.is_finite())
}

/// Whether `grip`'s line, placed by `axes`, is seen nearly end on: a pull along it would hardly
/// show. With the mm of a pixel there.
fn head_on(proj: &Proj, axes: &Mat, grip: &Grip) -> Option<f64> {
    let at = apply_point(axes, grip.at);
    let (_, view) = proj.ray(proj.to_screen(at)?);
    let end_on = cad_geom::affine::directions_parallel(apply_vector(axes, grip.along).into(), view.into(), END_ON);
    end_on.then(|| crate::gizmo::mm_per_px(proj, at)).flatten()
}

/// Draw the box and its grips, and take their pulls.
pub(crate) fn show(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    d.scale_grips.grips.clear();
    let shown = texts(&d.kind).map(|(per_axis, fields)| (per_axis, fields.map(|text| text.trim().to_string()))).and_then(|(per_axis, fields)| {
        let before = factors(app, d)?;
        Some((per_axis, fields, stand(app, d, before)?, before))
    });
    let Some((per_axis, fields, Stand { axes, shape }, before)) = shown else {
        d.scale_grips.drag = None;
        return;
    };
    let pulls: &[(Pull, usize, &str)] = if per_axis {
        &[(Pull::Face(0), 0, "scale:x"), (Pull::Face(1), 1, "scale:y"), (Pull::Face(2), 2, "scale:z")]
    } else {
        &[(Pull::Corner, 0, "scale:corner")]
    };
    let fields = fields.map(|text| {
        let named = parameter(&app.session.doc, &text).map(str::to_string);
        let pulls = named.as_ref().map_or_else(|| is_bare_number(&text), |name| !moves(app, d, name));
        (named, pulls)
    });
    // The grips a press can take, at the factors the window has.
    let grips: Vec<_> = pulls
        .iter()
        .filter_map(|&(pull, field, name)| {
            let (named, pulls) = fields.get(field)?.clone();
            if !pulls {
                return None;
            }
            let grip = shape.grip(pull, before)?;
            let rect = egui::Rect::from_center_size(proj.to_screen(apply_point(&axes, grip.at))?, vec2(REACH, REACH));
            Some((pull, field, name, named, grip, rect))
        })
        .collect();
    let mut held = None;
    for (pull, field, name, _, grip, rect) in &grips {
        d.scale_grips.grips.push(*rect);
        let r = crate::motion::handle(ui, *rect, egui::Id::unique(*name), egui::Sense::drag());
        let pressed = ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| rect.contains(p));
        let r = crate::canvas::take_press(ui, r, pressed).on_hover_and_drag_cursor(if d.scale_grips.drag.is_some() {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::Grab
        });
        if r.drag_started() {
            let press = ui.input(|i| i.pointer.press_origin()).or_else(|| r.interact_pointer_pos());
            d.scale_grips.drag = press.and_then(|press| {
                let start = grip.reach * before[*field];
                let head_on = head_on(proj, &axes, grip).map(|mm| (start, mm));
                let gap = if head_on.is_some() { 0.0 } else { pointer(proj, &axes, grip, press)? - start };
                let before = Box::new((d.kind.clone(), d.extra.clone()));
                Some(Drag { pull: *pull, grip: *grip, axes, press, gap, head_on, moved: false, before, cancelled: false })
            });
        }
        if !(r.dragged() || r.drag_stopped()) {
            continue;
        }
        held = Some(r.drag_stopped());
        crate::tool_modifiers::set_manipulator_dragging(true);
        // The frame a pull ends in can hold movement from after the release: the grip stays where
        // the button came up.
        let released = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(*pos),
                _ => None,
            })
        });
        let at = released.filter(|_| r.drag_stopped()).or_else(|| ui.input(|i| i.pointer.latest_pos()));
        let Some((drag, at)) = d.scale_grips.drag.as_mut().filter(|drag| drag.pull == *pull && !drag.cancelled).zip(at) else { continue };
        drag.moved |= at != drag.press;
        if !drag.moved {
            continue;
        }
        let (grip, axes) = (drag.grip, drag.axes);
        let distance = match drag.head_on {
            Some((start, mm)) => {
                let pixels = solidcraft_kernel::form_maths::pixel_component((at - drag.press).into(), crate::gizmo::HEAD_ON.into());
                Some(start + f64::from(pixels) * mm)
            }
            None => pointer(proj, &axes, &grip, at).map(|t| t - drag.gap),
        };
        if let Some(distance) = distance {
            let step = (!crate::tool_modifiers::manipulator_free()).then_some(STEP);
            write(&app.session.doc, d, *pull, grip.factor(distance, step));
        }
    }
    let pulled = d.scale_grips.drag.as_ref().filter(|drag| !drag.cancelled).map(|drag| drag.pull);
    // egui ends a drag as Escape is pressed: the window, which may read the key only after this,
    // still finds the pull to take back.
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if held.is_none_or(|stopped| stopped) && !escape {
        d.scale_grips.drag = None;
    }

    // Drawn at the factors the pull just gave.
    let now = factors(app, d).unwrap_or(before);
    let Stand { axes, shape } = stand(app, d, now).unwrap_or(Stand { axes, shape });
    let pulled_to = pulled_parameters(d);
    let t = Tokens::get();
    let line = Stroke::new(1.0, t.accent);
    for [a, b] in shape.edges(now).into_iter().flatten() {
        if let (Some(a), Some(b)) = (proj.to_screen(apply_point(&axes, a)), proj.to_screen(apply_point(&axes, b))) {
            painter.line_segment([a, b], line);
        }
    }
    let hover = ui.input(|i| i.pointer.hover_pos());
    for (pull, field, name, named, _, rect) in &grips {
        let Some(at) = shape.grip(*pull, now).and_then(|grip| proj.to_screen(apply_point(&axes, grip.at))) else { continue };
        let lit = pulled == Some(*pull) || pulled.is_none() && hover.is_some_and(|p| rect.contains(p));
        let square = egui::Rect::from_center_size(at, vec2(SIDE, SIDE));
        painter.rect(square, 1.0, if lit { t.accent } else { t.panel }, Stroke::new(1.5, t.accent), egui::StrokeKind::Middle);
        crate::scenario::publish_handle(name, at);
        // The factor beside the grip while it is pulled. A parameter's stays: the window shows
        // only its name, which says nothing of a value that is not in the design yet.
        let changed = named.as_deref().filter(|name| pulled_to.contains_key(*name));
        if pulled == Some(*pull) || changed.is_some() {
            let factor = now[*field];
            let words = named.as_ref().map_or_else(|| factor.to_string(), |name| format!("{name} = {factor}"));
            let galley = painter.layout_no_wrap(words, egui::FontId::monospace(t.font_small), t.text);
            let back = egui::Rect::from_min_size(at + vec2(SIDE + t.space_4, SIDE), galley.size()).expand(t.space_4);
            painter.rect_filled(back, t.space_4, t.panel);
            painter.galley(back.min + vec2(t.space_4, t.space_4), galley, t.text);
        }
    }
}
