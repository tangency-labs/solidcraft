//! World-axis controls for Sketch Move/Copy. The dialog holds the staged transform;
//! the shared sketch preview and OK run the same command on those parameters.

use egui::Pos2;
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::{Document, expr::Kind as ValueKind};
use solidcraft_engine::geom::{Aabb3, PlaneGeom};
use solidcraft_kernel::api::{Vec2, Vec3, curves::Curve};
use solidcraft_kernel::{affine, curves};
use solidcraft_ui_text::Msg;

use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::gizmo::{Change, Drag, Handle, Triad};
use crate::selection::SelInput;
use crate::sketch_modify_ui::{Mod, entity_ids, point_id};
use crate::tool_form::Field;
use crate::viewport::Proj;
use crate::{SolveApp, msg, tr};

pub(crate) const TRIAD_ID: &str = "sc_sketch_move_triad";
const DISTANCE: [Msg; 3] = [msg!("ui.sketch_move_tx"), msg!("ui.sketch_move_ty"), msg!("ui.sketch_move_tz")];
const ROTATION: [Msg; 3] = [msg!("ui.sketch_move_rx"), msg!("ui.sketch_move_ry"), msg!("ui.sketch_move_rz")];
const ANCHOR: [Msg; 3] = [msg!("ui.sketch_move_ax"), msg!("ui.sketch_move_ay"), msg!("ui.sketch_move_az")];

pub(crate) fn enabled(extra: &Map<String, Value>) -> bool {
    extra.get("spatial_mode").and_then(Value::as_bool) == Some(true)
}

pub(crate) fn anchor_mode(extra: &Map<String, Value>) -> bool {
    extra.get("spatial_anchor_mode").and_then(Value::as_bool) == Some(true)
}

/// Anchor placement consumes canvas picks without changing the selected entities.
pub(crate) fn placing_anchor(d: &Dialog) -> bool {
    matches!(d.kind, Kind::SketchModify(Mod::Move { .. })) && enabled(&d.extra) && anchor_mode(&d.extra)
}

/// The command takes a pivot and translation in world millimetres and rotation in degrees,
/// applied about world X, then Y, then Z.
#[derive(Clone, Copy)]
struct Pose {
    center: Vec3,
    translation: Vec3,
    angles: Vec3,
}

impl Pose {
    fn at(self) -> Vec3 {
        self.center + self.translation
    }

    fn turn(self) -> Option<affine::Matrix> {
        let center = self.center.into();
        let x = affine::rotation(center, Vec3::X.into(), self.angles.x.to_radians()).ok()?;
        let y = affine::rotation(center, Vec3::Y.into(), self.angles.y.to_radians()).ok()?;
        let z = affine::rotation(center, Vec3::Z.into(), self.angles.z.to_radians()).ok()?;
        affine::then(&affine::then(&x, &y).ok()?, &z).ok()
    }

    /// Use the preimage of the target under the old pose as the new pivot. The pivot
    /// and translation then change together, and the geometry stays where it was.
    fn with_anchor(self, target: Vec3) -> Option<Self> {
        let inverse = affine::inverse(&self.turn()?).ok()?;
        let center = Vec3::from(affine::apply_point(&inverse, (target - self.translation).into()));
        let translation = target - center;
        Some(Self { center, translation, ..self })
    }
}

fn field_text(extra: &Map<String, Value>, key: &str, index: usize, angle: bool) -> String {
    extra
        .get(key)
        .and_then(Value::as_array)
        .and_then(|fields| fields.get(index))
        .and_then(Value::as_str)
        .unwrap_or(if angle { "0 deg" } else { "0 mm" })
        .to_owned()
}

fn vector(doc: &Document, extra: &Map<String, Value>, key: &str, angle: bool) -> Result<Vec3, String> {
    let kind = if angle { ValueKind::Angle } else { ValueKind::Length };
    let labels = if angle {
        ROTATION
    } else if key == "spatial_anchor_fields" {
        ANCHOR
    } else {
        DISTANCE
    };
    let parse = |i: usize| {
        let text = field_text(extra, key, i, angle);
        let text = text.trim();
        if text.is_empty() {
            return Ok(0.0);
        }
        crate::length_input::no_definition(text, labels[i].tr())?;
        let value = crate::length_input::eval(doc, text, kind).map_err(|err| err.to_string())?;
        let value = if angle { value.to_degrees() } else { value };
        if value.is_finite() { Ok(value) } else { Err(tr!("ui.sketch_move_finite").to_owned()) }
    };
    Ok(Vec3::new(parse(0)?, parse(1)?, parse(2)?))
}

fn len_fields(doc: &Document, v: Vec3) -> [String; 3] {
    [v.x, v.y, v.z].map(|v| crate::length_input::model(doc, v))
}

fn vector_data(extras: &Map<String, Value>, key: &str) -> Option<Vec3> {
    let [x, y, z] = serde_json::from_value::<[f64; 3]>(extras.get(key)?.clone()).ok()?;
    Some(Vec3::new(x, y, z))
}

fn save_anchor(doc: &Document, extra: &mut Map<String, Value>, pose: Pose, target: Vec3) -> bool {
    let Some(next) = pose.with_anchor(target) else { return false };
    extra.insert("spatial_center".into(), json!([next.center.x, next.center.y, next.center.z]));
    extra.insert("spatial_translate".into(), json!(len_fields(doc, next.translation)));
    extra.insert("spatial_anchor_fields".into(), json!(len_fields(doc, target)));
    extra.insert("spatial_anchor_source".into(), json!([target.x, target.y, target.z]));
    true
}

fn vector_rows(host: &mut impl ToolBody, ids: [&str; 3], labels: [Msg; 3], values: &mut [String; 3]) -> bool {
    render(host, ids.into_iter().zip(labels).zip(values).map(|((id, label), value)| Field::expr(id, label.tr(), value, "")))
}

/// Render the optional world-axis controls. Return whether they are enabled and whether an
/// expression editor accepted Enter.
pub(crate) fn rows(host: &mut impl ToolBody, extra: &mut Map<String, Value>, doc: &Document) -> (bool, bool) {
    let mut spatial = enabled(extra);
    render(host, [Field::toggle("spatial", tr!("ui.sketch_move_3d"), &mut spatial).target("move:3d_toggle")]);
    extra.insert("spatial_mode".into(), json!(spatial));
    if !spatial {
        return (false, false);
    }

    let mut anchor = anchor_mode(extra);
    let was_anchor = anchor;
    render(host, [Field::toggle("spatial_anchor", tr!("ui.sketch_move_anchor"), &mut anchor).target("move:anchor_toggle")]);
    extra.insert("spatial_anchor_mode".into(), json!(anchor));
    if anchor && !was_anchor {
        extra.remove("spatial_anchor_source");
    }
    let mut enter = false;
    for (key, ids, labels, angle) in [
        ("spatial_translate", ["spatial_tx", "spatial_ty", "spatial_tz"], DISTANCE, false),
        ("spatial_rotation", ["spatial_rx", "spatial_ry", "spatial_rz"], ROTATION, true),
    ] {
        let mut fields = std::array::from_fn::<_, 3, _>(|i| field_text(extra, key, i, angle));
        enter |= vector_rows(host, ids, labels, &mut fields);
        extra.insert(key.into(), json!(fields));
    }
    if anchor
        && let Some(center) = vector_data(extra, "spatial_center")
        && let (Ok(translation), Ok(angles)) = (vector(doc, extra, "spatial_translate", false), vector(doc, extra, "spatial_rotation", true))
    {
        let pose = Pose { center, translation, angles };
        let at = pose.at();
        let source = json!([at.x, at.y, at.z]);
        if extra.get("spatial_anchor_source") != Some(&source) {
            extra.insert("spatial_anchor_fields".into(), json!(len_fields(doc, at)));
            extra.insert("spatial_anchor_source".into(), source);
        }
        let mut fields = std::array::from_fn::<_, 3, _>(|i| field_text(extra, "spatial_anchor_fields", i, false));
        let before = fields.clone();
        enter |= vector_rows(host, ["spatial_ax", "spatial_ay", "spatial_az"], ANCHOR, &mut fields);
        if fields != before {
            extra.insert("spatial_anchor_fields".into(), json!(fields));
            if let Ok(at) = vector(doc, extra, "spatial_anchor_fields", false) {
                save_anchor(doc, extra, pose, at);
                // Keep the user's expression while typing. The staged pivot is numerical.
                extra.insert("spatial_anchor_fields".into(), json!(fields));
                let actual_at = vector_data(extra, "spatial_center")
                    .zip(vector(doc, extra, "spatial_translate", false).ok())
                    .map(|(center, translation)| center + translation);
                if let Some(at) = actual_at {
                    extra.insert("spatial_anchor_source".into(), json!([at.x, at.y, at.z]));
                }
            }
        }
    }
    render(host, [Field::hint("spatial_note", tr!("ui.sketch_move_3d_note"))]);
    (true, enter)
}

/// An exact wire may have no authored fit points, as when a circle was lifted out of plane.
/// Its record still exposes a center or boundary coordinates, never its display samples.
fn add_wire_anchors(bounds: &mut Aabb3, wire: &solidcraft_engine::sketch::Wire) {
    if !wire.fit.is_empty() {
        bounds.extend(wire.fit.iter().copied());
        return;
    }
    for piece in &wire.exact {
        match &piece.curve {
            Curve::Line { start, end } => bounds.extend([Vec3::from(*start), Vec3::from(*end)]),
            Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => bounds.add(frame.origin.into()),
            _ => {
                if let Ok(sample) = curves::point_at_arc_length(&piece.curve, Some(piece.interval), false, 0.0) {
                    bounds.add(sample.point.into());
                }
            }
        }
    }
}

fn default_center(app: &SolveApp, inputs: &[SelInput], entities: &[String]) -> Option<Vec3> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(app.session.active_sketch?)?;
    if let Some(point) = inputs
        .get(1)
        .and_then(|input| input.items.first())
        .and_then(|sel| point_id(&app.session, sel))
        .and_then(|id| crate::canvas::sketch_point_at(app, &st, id))
    {
        return Some(point);
    }
    let mut bounds = Aabb3::EMPTY;
    for id in entities {
        if let Some(curve) = ss.sketch.curve_index(id).and_then(|i| ss.sketch.curves.get(i)) {
            bounds.extend(curve.kind.point_ids().into_iter().filter_map(|i| ss.sketch.point(i)).map(|point| ss.plane.to_world(point)));
        } else if let Some(wire) = ss.sketch.wires.iter().find(|wire| &wire.id == id) {
            add_wire_anchors(&mut bounds, wire);
        } else if let Some(at) = crate::canvas::sketch_point_at(app, &st, id) {
            bounds.add(at);
        }
    }
    (!bounds.is_empty()).then(|| bounds.center())
}

fn pose(app: &SolveApp, inputs: &[SelInput], extra: &Map<String, Value>, entities: &[String]) -> Result<Pose, String> {
    let doc = &app.session.doc;
    let center = vector_data(extra, "spatial_center")
        .or_else(|| default_center(app, inputs, entities))
        .ok_or_else(|| tr!("ui.sketch_move_select").to_owned())?;
    let translation = vector(doc, extra, "spatial_translate", false)?;
    let angles = vector(doc, extra, "spatial_rotation", true)?;
    let pose = Pose { center, translation, angles };
    // An invalid visible anchor input must not submit the previous hidden pivot.
    if anchor_mode(extra) && extra.contains_key("spatial_anchor_fields") {
        let target = vector(doc, extra, "spatial_anchor_fields", false)?;
        return pose.with_anchor(target).ok_or_else(|| tr!("ui.sketch_move_finite").to_owned());
    }
    Ok(pose)
}

/// Initialize the anchor when the selection is available, then honor an explicit Center pick.
/// The anchor and its world fields stay frozen throughout asynchronous Apply.
pub(crate) fn refresh(app: &mut SolveApp) {
    if app.applying.is_some() {
        return;
    }
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::SketchModify(Mod::Move { .. })) && enabled(&d.extra)) else { return };
    let entities = entity_ids(app, &d.inputs, 0);
    if entities.is_empty() {
        return;
    }
    let picked = d.inputs.get(1).and_then(|input| input.items.first()).and_then(|sel| point_id(&app.session, sel));
    let key = json!(picked);
    let new_pick = picked.is_some() && d.extra.get("spatial_center_pick") != Some(&key);
    if d.extra.contains_key("spatial_center") && !new_pick {
        if d.extra.get("spatial_center_pick") != Some(&key)
            && let Some(d) = app.dialog.as_mut()
        {
            d.extra.insert("spatial_center_pick".into(), key);
        }
        return;
    }
    let Some(center) = default_center(app, &d.inputs, &entities) else { return };
    let previous = if new_pick {
        // Leave this pick pending while an expression is invalid. When it is corrected,
        // the picked pivot still has to be placed without moving the staged geometry.
        let Ok(previous) = pose(app, &d.inputs, &d.extra, &entities) else { return };
        Some(previous)
    } else {
        None
    };
    if let Some(d) = app.dialog.as_mut() {
        if let Some(previous) = previous {
            if !save_anchor(&app.session.doc, &mut d.extra, previous, center) {
                return;
            }
        } else if !d.extra.contains_key("spatial_center") {
            d.extra.insert("spatial_center".into(), json!([center.x, center.y, center.z]));
        }
        d.extra.insert("spatial_center_pick".into(), key);
    }
}

/// The only owner of the spatial handles is the existing Sketch Move/Copy canvas branch.
pub(crate) fn triad(app: &SolveApp, d: &Dialog) -> Option<Triad> {
    if app.applying.is_some() || !matches!(d.kind, Kind::SketchModify(Mod::Move { .. })) || !enabled(&d.extra) {
        return None;
    }
    let entities = entity_ids(app, &d.inputs, 0);
    if entities.is_empty() {
        return None;
    }
    let p = pose(app, &d.inputs, &d.extra, &entities).ok()?;
    Some(Triad::world(p.at(), true, !anchor_mode(&d.extra)))
}

/// The spatial command form shares the same entity IDs as the existing mode, including drawn
/// points. Dialog-only fields never become command parameters.
pub(crate) fn parameters(app: &SolveApp, inputs: &[SelInput], extra: &Map<String, Value>, copy: bool) -> Result<Value, String> {
    let entities = entity_ids(app, inputs, 0);
    if entities.is_empty() {
        return Err(tr!("ui.sketch_move_select").to_owned());
    }
    let Pose { center, translation, angles } = pose(app, inputs, extra, &entities)?;
    Ok(json!({
        "entities": entities,
        "copy": copy,
        "spatial": {
            "center": [center.x, center.y, center.z],
            "translate": [translation.x, translation.y, translation.z],
            "rotation": [angles.x, angles.y, angles.z],
        },
    }))
}

fn snap_enabled(app: &SolveApp) -> bool {
    let st = crate::open_meshing::session_world(&app.session);
    !crate::drag_snap::suppressed()
        && !crate::tool_modifiers::manipulator_free()
        && app.session.active_sketch.and_then(|id| st.sketch(id)).is_some_and(|ss| !ss.sketch.view.no_snap)
}

/// The step a moved sketch entity snaps to, or 0 when sketch snap is off.
pub(crate) fn grid_step(app: &SolveApp, ctx: solidcraft_engine::view::GridDrawContext) -> f64 {
    if snap_enabled(app) { arrow_step(app, ctx) } else { 0.0 }
}

/// The step the Move/Copy arrows of a sketch's entities take: the user's own (#2604), else the
/// lines on screen, the same step the other triads snap to.
pub(crate) fn arrow_step(app: &SolveApp, ctx: solidcraft_engine::view::GridDrawContext) -> f64 {
    crate::prefs::sketch_snap_step(&app.preferences).unwrap_or_else(|| crate::canvas::snap_step(app.cam.half_height(), ctx))
}

/// Find the exact line shown under the cursor. For a move the selected line is at the
/// staged pose; for a copy its source is still available as a separate snap target.
fn anchor_on_line(app: &SolveApp, d: &Dialog, proj: &Proj, pos: Pos2, pose: Pose, entities: &[String]) -> Option<Vec3> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(app.session.active_sketch?)?;
    let turn = pose.turn()?;
    let copy = matches!(d.kind, Kind::SketchModify(Mod::Move { copy: true, .. }));
    let mut best: Option<(f32, Vec3, Vec3)> = None;
    let mut line = |id: &str, a: Vec3, b: Vec3, endpoints: [bool; 2]| {
        let consider = |best: &mut Option<(f32, Vec3, Vec3)>, a, b| {
            if let Some((sa, sb)) = proj.to_screen(a).zip(proj.to_screen(b)) {
                let distance = crate::viewport::seg_dist(pos, sa, sb);
                if distance <= 10.0 && best.is_none_or(|(old, ..)| distance < old) {
                    *best = Some((distance, a, b));
                }
            }
        };
        let moved = |q: Vec3| Vec3::from(affine::apply_point(&turn, q.into())) + pose.translation;
        let selected = entities.iter().any(|e| e == id);
        let move_a = selected || endpoints[0];
        let move_b = selected || endpoints[1];
        if move_a || move_b {
            consider(&mut best, if move_a { moved(a) } else { a }, if move_b { moved(b) } else { b });
        }
        if copy || !(move_a || move_b) {
            consider(&mut best, a, b);
        }
    };
    for (index, c) in ss.sketch.curves.iter().enumerate() {
        if solidcraft_engine::view::sketch_curve_visible(&ss.sketch, index)
            && let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind
            && let Some((a, b)) = ss.sketch.point(a).zip(ss.sketch.point(b))
        {
            line(&c.id, ss.plane.to_world(a), ss.plane.to_world(b), [false; 2]);
        }
    }
    for w in &ss.sketch.wires {
        if w.arc.is_none()
            && w.control.is_none()
            && let [a, b] = w.fit.as_slice()
        {
            // A drawn endpoint can move on its own. The snap target follows the
            // edited line, with the other end still where it was drawn.
            let mut endpoints = [false; 2];
            if !copy && w.link.is_none() && w.exact.is_empty() {
                for point in entities {
                    if let Some((wire, index)) = point.split_once('@')
                        && wire == w.id
                        && let Some(moving) = index.parse::<usize>().ok().and_then(|i| endpoints.get_mut(i))
                    {
                        *moving = true;
                    }
                }
            }
            line(&w.id, *a, *b, endpoints);
        }
    }
    let (_, a, b) = best?;
    let (origin, direction) = proj.ray(pos);
    let at = crate::viewport::ray_segment_closest(origin, direction, a, b);
    let step = grid_step(app, crate::canvas::grid_draw_context(app, proj));
    if step <= 0.0 {
        return Some(at);
    }
    if let Some((_, point)) = [a, b, (a + b) * 0.5]
        .into_iter()
        .filter_map(|q| proj.to_screen(q).map(|s| ((s - pos).length_sq(), q)))
        .filter(|(distance, _)| *distance < 100.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))
    {
        return Some(point);
    }
    let curve = Curve::Line { start: a.into(), end: b.into() };
    let length = curves::arc_length(&curve, Some([0.0, 1.0])).ok()?;
    if length <= 0.0 {
        return Some(a);
    }
    let unit = (b - a) * (1.0 / length);
    let along = affine::distance_along(a.into(), unit.into(), at.into());
    let rounded = ((along / step).round() * step).clamp(0.0, length);
    Some(Vec3::from(curves::point_at_arc_length(&curve, Some([0.0, 1.0]), false, rounded).ok()?.point))
}

fn anchor_on_grid(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Vec3> {
    let plane = crate::canvas::profile_plane(app, app.session.active_sketch?)?;
    let (origin, direction) = proj.ray(pos);
    let at = plane.intersect_ray(origin, direction)?;
    let step = grid_step(app, crate::canvas::grid_draw_context(app, proj));
    if step <= 0.0 {
        return Some(at);
    }
    let q = plane.to_local(at);
    Some(plane.to_world(Vec2::new((q.x / step).round() * step, (q.y / step).round() * step)))
}

/// A canvas click in anchor mode places only the anchor, never changing the selected geometry.
pub(crate) fn anchor_click(app: &mut SolveApp, proj: &Proj, pos: Pos2) -> bool {
    let Some(d) = app.dialog.as_ref().filter(|d| placing_anchor(d)) else { return false };
    if app.applying.is_some() {
        return true;
    }
    let ids = entity_ids(app, &d.inputs, 0);
    let Ok(pose) = pose(app, &d.inputs, &d.extra, &ids) else { return true };
    if triad(app, d).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, pos)) {
        return true;
    }
    let at = anchor_on_line(app, d, proj, pos, pose, &ids).or_else(|| anchor_on_grid(app, proj, pos));
    if let Some(at) = at
        && let Some(d) = app.dialog.as_mut()
    {
        save_anchor(&app.session.doc, &mut d.extra, pose, at);
    }
    true
}

/// Compose a world-ring drag with the turn so far, then reuse Body Move's fixed XYZ
/// conversion to fill the fields with an equivalent set of angles.
fn rotated_angles(angles: Vec3, ring: usize, angle: f64) -> Vec3 {
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let turn = crate::gizmo::turn_of([angles.x.to_radians(), angles.y.to_radians(), angles.z.to_radians()], crate::gizmo::ANGLE_ORDER);
    let delta = crate::gizmo::rotation(axes[ring.min(2)], angle);
    let (axis, angle) = crate::gizmo::axis_angle(&crate::gizmo::mul(&delta, &turn));
    let (x, y, z) = crate::dialogs_move::euler_from_axis_angle(axis, angle);
    Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees())
}

/// Consume one drag from the shared triad. Its change is always relative to the pose at press.
pub(crate) fn drag(app: &SolveApp, d: &mut Dialog, proj: &Proj, position: Option<Pos2>, g: Drag) {
    let ids = entity_ids(app, &d.inputs, 0);
    if g.started || !d.extra.contains_key("spatial_drag_start") {
        let Ok(p) = pose(app, &d.inputs, &d.extra, &ids) else { return };
        d.extra.insert(
            "spatial_drag_start".into(),
            json!([p.center.x, p.center.y, p.center.z, p.translation.x, p.translation.y, p.translation.z, p.angles.x, p.angles.y, p.angles.z]),
        );
    }
    let start = d.extra.get("spatial_drag_start").and_then(|v| serde_json::from_value::<[f64; 9]>(v.clone()).ok());
    if let Some([cx, cy, cz, tx, ty, tz, rx, ry, rz]) = start {
        let pose = Pose { center: Vec3::new(cx, cy, cz), translation: Vec3::new(tx, ty, tz), angles: Vec3::new(rx, ry, rz) };
        let doc = &app.session.doc;
        match g.change {
            Change::Translate(delta) if anchor_mode(&d.extra) => {
                let on_line =
                    (!matches!(g.handle, Handle::Axis(_))).then_some(position).flatten().and_then(|at| anchor_on_line(app, d, proj, at, pose, &ids));
                save_anchor(doc, &mut d.extra, pose, on_line.unwrap_or_else(|| pose.at() + delta));
            }
            Change::Translate(delta) => {
                d.extra.insert("spatial_translate".into(), json!(len_fields(doc, pose.translation + delta)));
            }
            Change::Rotate { axis, angle } => {
                let r = rotated_angles(pose.angles, axis, angle);
                d.extra.insert("spatial_rotation".into(), json!([r.x, r.y, r.z].map(|a| format!("{a:.12} deg"))));
            }
        }
    }
    if g.done {
        d.extra.remove("spatial_drag_start");
    }
}

pub(crate) fn canvas_field(extra: &Map<String, Value>, field: usize) -> (&'static str, String) {
    let angle = field >= 3;
    let (key, labels) = if angle { ("spatial_rotation", ROTATION) } else { ("spatial_translate", DISTANCE) };
    let index = field % 3;
    (labels[index].tr(), field_text(extra, key, index, angle))
}

pub(crate) fn write_canvas_field(extra: &mut Map<String, Value>, field: usize, text: String) {
    let angle = field >= 3;
    let key = if angle { "spatial_rotation" } else { "spatial_translate" };
    let mut fields = std::array::from_fn::<_, 3, _>(|i| field_text(extra, key, i, angle));
    fields[field % 3] = text;
    extra.insert(key.into(), json!(fields));
}
