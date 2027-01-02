//! Free Move can describe the placement of a chosen pivot, in a frame picked
//! independently. Only the resulting rigid move goes to the existing commands.
//! A change of reference re-expresses the current preview, never the geometry.
use super::*;
use crate::selection::{AXES, OCCURRENCES, PLANES};
use cad_geom::affine::{self, IDENTITY};
use cad_geom::polyline::{polyline_fraction_at, polyline_point_at};

const MODE: &str = "move_coordinates";
const PIVOT: &str = "move_anchor";
const HANDLES: &str = "move_handles";
const FOLLOW_PART: usize = 3;
const PART: &str = "move_part_frame";
const BASIS: &str = "move_basis";
const SOURCE: &str = "move_source";
const SELECTION: &str = "move_subject";
const PICKS: &str = "move_frame_picks";
const REVISION: &str = "move_model_revision";
const WAIT: &str = "move_wait_for_frame";
const DRAG: &str = "move_coordinate_drag";
const LAST: &str = "move_frame_display";
const DELTA: &str = "move_frame_delta";

const OFFSETS: usize = 0;
pub(super) const WORLD: usize = 1;
pub(super) const PARENT: usize = 2;
pub(super) const LOCAL: usize = 3;
pub(super) const REFERENCE: usize = 4;
pub(super) const ORIGIN_PIVOT: usize = 0;
pub(super) const MASS: usize = 1;
pub(super) const CUSTOM: usize = 2;

fn index(d: &Dialog, key: &str) -> usize {
    d.extra.get(key).and_then(Value::as_u64).unwrap_or_default() as usize
}

pub(super) fn active(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { mode: FREE, .. }) && index(d, MODE) != OFFSETS
}

fn read(d: &Dialog, key: &str) -> Option<Mat> {
    serde_json::from_value(d.extra.get(key)?.clone()).ok()
}

pub(super) fn clear(d: &mut Dialog) {
    for k in [MODE, PIVOT, HANDLES, PART, BASIS, SOURCE, SELECTION, PICKS, WAIT, DRAG, LAST, DELTA, REVISION] {
        d.extra.remove(k);
    }
}

fn object_frame(app: &SolveApp, pick: &Sel) -> Option<Mat> {
    let s = &app.session;
    match pick {
        Sel::Occurrence { path } => s.occurrence_placement(path).ok().map(|p| p.world),
        Sel::Body { name } => s.placed_document().body_frames(&s.model.state()).into_iter().find(|f| f.0 == *name).map(|f| f.3),
        _ => None,
    }
}

fn parent_frame(app: &SolveApp, sel: &Sel) -> Option<Mat> {
    let path = match sel {
        Sel::Occurrence { path } => return Some(app.session.occurrence_placement(path).ok()?.parent_world),
        Sel::Body { name } => crate::dialogs::body_placement_path(&app.session, name).unwrap_or_default(),
        _ => return None,
    };
    if path.is_empty() { Some(IDENTITY) } else { Some(app.session.occurrence_placement(&path).ok()?.world) }
}

/// Ask while the live dialog is still available to the viewport picker and from_shown.
/// The preview never writes a selection or changes the displayed placement.
pub(crate) fn hover_pivot(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    if d.active != 1 || !pick_active(d) || !pivot_input(d) || d.list_hover.is_some() {
        return None;
    }
    app.viewport.mouse?;
    let hit = app.viewport.hover.as_ref()?;
    let (_, sel) = crate::viewport::hover_candidate(app, std::slice::from_ref(hit))?;
    let pick = from_shown(app, sel.clone());
    let mut frame = resolve_frame(app, d, &pick, Some(&sel))?;
    // Match triad: earlier steps are already in the source frame. The current
    // motion places the pivot, while Pivot axes keep the source directions.
    frame[3] = affine::then(&frame, &motion(app, d).ok()?).ok()?[3];
    Some(frame)
}

/// Resolve the same occurrence the user picked. A bare vertex has no direction.
/// A straight edge supplies its tangent even when used at one of its ends.
pub(super) fn picked_frame(app: &SolveApp, d: &Dialog, pick: &Sel) -> Option<Mat> {
    resolve_frame(app, d, pick, None)
}

fn resolve_frame(app: &SolveApp, d: &Dialog, pick: &Sel, hovered: Option<&Sel>) -> Option<Mat> {
    let s = &app.session;
    // A reference on the moving part follows completed steps, including when
    // the Browser names its origin or a nested placement instead of a body.
    let follows = |path: &[u64]| placements(d).iter().any(|m| path.starts_with(m));
    let mut carried = chain(d).filter(|_| match pick {
        Sel::Occurrence { path } => items(d, 0).contains(pick) || follows(path),
        Sel::Body { name } => bodies_of(app, d).contains(name),
        Sel::ConstructionPoint { name, feature: None } | Sel::Axis { name, feature: None } | Sel::Plane { name, feature: None } => {
            solidcraft_engine::origins::datum(name).is_some_and(|o| follows(&o.path))
        }
        _ => on_moved(&bodies_of(app, d), pick),
    });
    let frame = match pick {
        Sel::Occurrence { .. } | Sel::Body { .. } => object_frame(app, pick)?,
        Sel::ConstructionPoint { name, feature: None } if s.origin_point(name).is_some() => {
            let (path, _) = solidcraft_engine::origins::item(name)?;
            s.occurrence_placement(&path).ok()?.world
        }
        Sel::JointOrigin { name } => {
            let origin = s.joint_origin_for_alignment(&json!(name)).ok()?;
            let path = crate::dialogs_assembly::origin_placement(s, &origin)?;
            carried = chain(d).filter(|_| follows(&path));
            s.placed_document().origin_world(&s.model.state(), &origin).ok()?
        }
        Sel::Plane { name, feature } => {
            let pl = crate::dialogs::plane_of_pick(s, name, *feature)?;
            joints::frame_of(pl.origin, pl.normal(), Some(pl.x))?
        }
        Sel::Axis { .. } | Sel::SketchCurve { .. } => {
            let (o, z) = crate::dialogs::picked_axis(app, pick)?;
            joints::frame_of(o, z, Some(Vec3::X))?
        }
        Sel::Edge { body, index, point } => {
            let world = crate::open_meshing::session_world(s);
            let edge = &world.body(body)?.body;
            if let Some(circle) = solidcraft_engine::kernel::edge_circle(edge, *index) {
                joints::frame_of(circle.center, circle.axis.vec(), Some(Vec3::X))?
            } else {
                let line = edge.edge_line(*index)?;
                // from_shown has removed the active move. Undo earlier steps
                // only for the endpoint comparison against the exact edge.
                let hit = match carried {
                    Some(c) => Vec3::from(affine::apply_point(&mat_inverse(&c)?, (*point).into())),
                    None => *point,
                };
                // A straight analytic edge is exactly one segment. Choose the
                // end zones here, leaving projection and interpolation to cad-geom.
                let segment = [line.start, line.end];
                let along = polyline_fraction_at(&segment, hit)?;
                let origin = if along < 0.15 {
                    line.start
                } else if along > 0.85 {
                    line.end
                } else {
                    polyline_point_at(&segment, 0.5)?
                };
                joints::frame_of(origin, line.direction, Some(Vec3::X))?
            }
        }
        Sel::Face { body, index, point } => {
            // Round walls choose the end nearest the hit in the original body's frame.
            let at = match carried {
                Some(c) => apply_point(&mat_inverse(&c)?, *point),
                None => *point,
            };
            let face = Sel::Face { body: body.clone(), index: *index, point: at };
            if let Some(snap) = crate::dialogs_assembly::picked_snap(app, &face) {
                joints::frame_of(snap.at, snap.z, Some(Vec3::X))?
            } else {
                // A curved face without an axial snap supplies its exact local normal.
                let world = crate::open_meshing::session_world(s);
                let geo = &world.body(body)?.body;
                let on = geo.point_lies_on_face(*index, at, geo.size() * 1e-3 + 1e-6).ok()??;
                let normal = geo.face_normal_at(*index, on).ok()??;
                joints::frame_of(on, normal, Some(Vec3::X))?
            }
        }
        Sel::Vertex { point, .. } => {
            // The point already includes earlier steps. A face marker can
            // also supply a direction, which is still in the design frame.
            let normal = match hovered {
                Some(sel) => Some(crate::snap_wake::move_marker_source(app, sel)?.1.normal?),
                None => d.inputs.iter().skip(1).flat_map(|i| &i.from_face).find(|(sel, ..)| sel == pick).and_then(|(_, _, from)| from.normal),
            };
            let z = normal.map_or(Vec3::Z, |n| carried.map_or(n, |c| apply_vector(&c, n)));
            return joints::frame_of(*point, z, Some(Vec3::X));
        }
        // A bare point keeps its marker without suggesting a direction.
        _ if hovered.is_some() => return None,
        _ => return joints::frame_of(sel_point(app, d, Some(pick))?, Vec3::Z, Some(Vec3::X)),
    };
    if let Some(c) = carried {
        return affine::then(&frame, &c).ok();
    }
    Some(frame)
}

fn source(app: &mut SolveApp, d: &Dialog, anchor: usize) -> Option<Mat> {
    let first = items(d, 0).first()?;
    if anchor == CUSTOM {
        return picked_frame(app, d, items(d, 1).first()?);
    }
    if !matches!(anchor, ORIGIN_PIVOT | MASS) {
        return None;
    }
    let mut origin = object_frame(app, first)?;
    if anchor == MASS {
        let bodies: Vec<_> = bodies_of(app, d).into_iter().filter(|name| app.body_visible(name)).collect();
        if bodies.is_empty() {
            return None;
        }
        let answer = app.session.execute("inspect.center_of_mass", &json!({"bodies":bodies})).ok()?;
        let [x, y, z]: [f64; 3] = serde_json::from_value(answer.get("center")?.clone()).ok()?;
        origin[3] = [x, y, z, 1.0];
    }
    affine::then(&origin, &chain(d).unwrap_or(IDENTITY)).ok()
}

fn fields(app: &SolveApp, d: &Dialog) -> Result<Mat, String> {
    let Kind::Move { x, y, z, .. } = &d.kind else { return Err(tr!("move.frame_missing").into()) };
    let offset = [len(app, x)?, len(app, y)?, len(app, z)?];
    let angles = angles(app, d)?;
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let invalid = || tr!("move.frame_missing").to_string();
    // cad-geom composes in application order, with the innermost turn first.
    let mut pose = IDENTITY;
    for i in gizmo::ANGLE_ORDER.into_iter().rev() {
        let turn = affine::rotation([0.; 3], axes[i].into(), angles[i]).map_err(|_| invalid())?;
        pose = affine::concat(&pose, &turn);
    }
    affine::then(&pose, &affine::translation_of(offset)).map_err(|_| invalid())
}

fn display(app: &SolveApp, d: &mut Dialog, m: &Mat) {
    if let Kind::Move { x, y, z, rx, ry, rz, .. } = &mut d.kind {
        let (a, b, c) = euler_from_rows(rows_of(m));
        let distance = |v: f64| crate::length_input::model(&app.session.doc, if v.abs() < 1e-11 { 0.0 } else { v });
        let angle = |v: f64| format!("{} deg", (v.to_degrees() * 1e10).round() / 1e10 + 0.0);
        [*x, *y, *z] = [m[3][0], m[3][1], m[3][2]].map(distance);
        [*rx, *ry, *rz] = [a, b, c].map(angle);
    }
}

/// Each of these frames maps into world space. Work back from the requested
/// pivot placement to the rigid displacement of the selection.
pub(super) fn motion(app: &SolveApp, d: &Dialog) -> Result<Mat, String> {
    let missing = || tr!("move.frame_missing").to_string();
    if stale(app, d) {
        return Err(missing());
    }
    let base = read(d, BASIS).ok_or_else(missing)?;
    let inv = read(d, SOURCE).and_then(|m| mat_inverse(&m)).ok_or_else(missing)?;
    let values = fields(app, d)?;
    // Reproject from the unrounded motion when only the reference changed.
    // Repeated frame changes must never accumulate display rounding or add an Undo.
    if read(d, LAST) == Some(values)
        && let Some(delta) = read(d, DELTA)
    {
        return Ok(delta);
    }
    let target = affine::then(&values, &base).map_err(|_| missing())?;
    affine::then(&inv, &target).map_err(|_| missing())
}

pub(super) fn total(app: &SolveApp, d: &Dialog) -> Result<Mat, String> {
    let m = motion(app, d)?;
    affine::then(&chain(d).unwrap_or(IDENTITY), &m).map_err(|_| tr!("move.frame_missing").into())
}

pub(super) fn params(app: &SolveApp, d: &Dialog) -> Result<Value, String> {
    if d.extra.contains_key(WAIT) || d.extra.get(PICKS) != Some(&json!([items(d, 1), items(d, 2)])) {
        return Err(tr!("move.frame_missing").into());
    }
    check_no_inline_defs(d)?;
    let m = motion(app, d)?;
    Ok(with_motion(targets_json(app, d), &m))
}

pub(super) fn with_motion(mut p: Value, m: &Mat) -> Value {
    let (axis, angle) = solidcraft_engine::cmd::placement_axis_angle(m);
    p["translate"] = json!([m[3][0], m[3][1], m[3][2]].map(|v| format!("{v} mm")));
    if angle.abs() > 1e-12 {
        p["origin"] = json!(["0 mm", "0 mm", "0 mm"]);
        p["axis"] = json!([axis.x, axis.y, axis.z]);
        p["angle"] = json!(format!("{angle} rad"));
    }
    p
}

fn input(label: &'static str) -> SelInput {
    SelInput::new(label, PLACEMENT_POINTS | AXES | PLANES | BODIES | OCCURRENCES, false).tip("move.frame_pick")
}

pub(super) fn set(app: &mut SolveApp, d: &mut Dialog, mode: usize, anchor: usize) {
    let old = index(d, MODE);
    let was = index(d, PIVOT);
    let before = if active(d) { motion(app, d).ok() } else { made(app, d) };
    let Some(delta) = before else { return };
    if mode == OFFSETS && waiting(d) {
        reset(app, d);
        return;
    }
    if mode == OFFSETS {
        let picks = items(d, 0).to_vec();
        let total = chain(d).map_or(delta, |c| affine::concat(&c, &delta));
        d.extra.insert("chain".into(), json!(total));
        d.kind = kind(FREE, &app.session.doc);
        d.inputs = inputs(FREE);
        if let Some(row) = d.inputs.first_mut() {
            row.items = picks;
        }
        d.active = 0;
        clear(d);
        return;
    }
    if old == OFFSETS {
        d.extra.insert(REVISION.into(), json!(app.session.model_revision()));
        d.extra.insert(SELECTION.into(), json!(items(d, 0)));
        d.extra.remove("order");
        d.extra.insert(BASIS.into(), json!(IDENTITY));
        d.extra.insert(SOURCE.into(), json!(IDENTITY));
        display(app, d, &delta);
        let pivot = items(d, 1).to_vec();
        d.inputs.truncate(1);
        let mut i = input("Pivot");
        if anchor == CUSTOM {
            i.items = pivot;
        }
        d.inputs.push(i);
    }
    if mode == REFERENCE && old != REFERENCE {
        d.inputs.push(input("material.editor.reference"));
        d.active = 2;
    } else if mode != REFERENCE {
        d.inputs.truncate(2);
        if d.active == 2 {
            d.active = 0;
        }
    }
    if anchor == CUSTOM && was != CUSTOM && items(d, 1).is_empty() {
        d.active = 1;
    } else if anchor != CUSTOM {
        if let Some(i) = d.inputs.get_mut(1) {
            i.items.clear();
        }
        if d.active == 1 {
            d.active = 0;
        }
    }
    d.extra.insert(MODE.into(), json!(mode));
    d.extra.insert(PIVOT.into(), json!(anchor));
    let picks = json!([items(d, 1), items(d, 2)]);
    d.extra.insert(PICKS.into(), picks);
    let Some(origin) = source(app, d, anchor) else {
        d.extra.insert(WAIT.into(), json!(true));
        return;
    };
    let base = match mode {
        REFERENCE => items(d, 2).first().and_then(|s| picked_frame(app, d, s)),
        PARENT => items(d, 0).first().and_then(|s| parent_frame(app, s)),
        LOCAL => Some(origin),
        WORLD => Some(IDENTITY),
        _ => None,
    };
    let Some((frame, inv)) = base.and_then(|m| Some((m, mat_inverse(&m)?))) else {
        d.extra.insert(WAIT.into(), json!(true));
        return;
    };
    d.extra.remove(WAIT);
    // A picked pivot may belong to another part. Keep the moving part's
    // starting axes separate from the point it turns around.
    d.extra.remove(PART);
    if anchor == CUSTOM
        && let Some(part) = source(app, d, ORIGIN_PIVOT)
    {
        d.extra.insert(PART.into(), json!(part));
    }
    d.extra.insert(BASIS.into(), json!(frame));
    d.extra.insert(SOURCE.into(), json!(origin));
    show_delta(app, d, &origin, &inv, &delta);
}

/// A drag, like a frame switch, keeps its exact motion until a field is
/// edited. The next press must start there, even after display rounding.
fn show_delta(app: &SolveApp, d: &mut Dialog, origin: &Mat, inv: &Mat, delta: &Mat) {
    display(app, d, &affine::concat(&affine::concat(origin, delta), inv));
    if let Ok(values) = fields(app, d) {
        d.extra.insert(LAST.into(), json!(values));
        d.extra.insert(DELTA.into(), json!(delta));
    }
}

pub(crate) fn pivot_input(d: &Dialog) -> bool {
    !active(d) || index(d, PIVOT) == CUSTOM
}

pub(crate) fn pick_active(d: &Dialog) -> bool {
    active(d) && d.active > 0 && d.active_input().is_some_and(|i| i.accept & OCCURRENCES != 0)
}

fn stale(app: &SolveApp, d: &Dialog) -> bool {
    d.extra.get(REVISION).and_then(Value::as_u64) != Some(app.session.model_revision()) || d.extra.get(SELECTION) != Some(&json!(items(d, 0)))
}

/// Never reinterpret absolute coordinates as offsets after Apply, history
/// navigation or a selection change. Ordinary offsets keep their repeat behaviour.
pub(crate) fn reset(app: &SolveApp, d: &mut Dialog) {
    if !active(d) {
        return;
    }
    let selection = items(d, 0).to_vec();
    d.kind = kind(FREE, &app.session.doc);
    d.inputs = inputs(FREE);
    if let Some(row) = d.inputs.first_mut() {
        row.items = selection;
    }
    d.active = 0;
    d.extra.remove("chain");
    clear(d);
}

pub(crate) fn options(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if active(d) && (stale(app, d) || !matches!(constraint(app, d), MoveConstraint::Free)) {
        reset(app, d);
    }
    if !matches!(d.kind, Kind::Move { mode: FREE, .. })
        || d.editing.is_some()
        || items(d, 0).is_empty()
        || !items(d, 0).iter().all(|p| matches!(p, Sel::Occurrence { .. } | Sel::Body { .. }))
        || !matches!(constraint(app, d), MoveConstraint::Free)
    {
        return;
    }
    let old = index(d, MODE);
    // Offsets can retain parameter references in the feature. An absolute
    // placement is numeric, so do not silently flatten a linked offset.
    let linked = old == OFFSETS
        && matches!(&d.kind, Kind::Move{x,y,z,rx,ry,rz,..}
        if [x,y,z,rx,ry,rz].iter().any(|v| !solidcraft_engine::doc::expr::references(v).is_empty() || solidcraft_engine::doc::expr::definition(v).is_some()));
    let mut next = old;
    let mut anchor = index(d, PIVOT);
    let labels = [tr!("move.offsets"), tr!("move.world_xyz"), tr!("Parent"), tr!("move.local_uvw"), tr!("move.reference_xyz")];
    render(
        host,
        [Field::choice("move_coordinates", tr!("move.coordinates"), &mut next, &labels).enabled(!linked).with_help(if linked {
            tr!("move.linked_offset")
        } else {
            tr!("move.coordinates_help")
        })],
    );
    if old == OFFSETS && next != OFFSETS && !items(d, 1).is_empty() {
        anchor = CUSTOM;
    }
    if next != OFFSETS {
        let options = [tr!("ui.origin"), tr!("cmd.inspect_center_of_mass"), tr!("move.picked")];
        render(host, [Field::choice("move_anchor", tr!("Pivot"), &mut anchor, &options).with_help(tr!("move.anchor_help"))]);
    }
    if next != old || (next != OFFSETS && (index(d, PIVOT) != anchor || d.extra.get(PICKS) != Some(&json!([items(d, 1), items(d, 2)])))) {
        set(app, d, next, anchor);
    }
    if !active(d) {
        return;
    }
    let mut handles = index(d, HANDLES);
    let choices = [tr!("move.coordinates"), tr!("move.pivot_axes"), tr!("render.environment.world"), tr!("move.follow_part")];
    render(host, [Field::choice("move_handles", tr!("move.handles"), &mut handles, &choices).with_help(tr!("move.handles_help"))]);
    if handles != index(d, HANDLES) {
        d.extra.insert(HANDLES.into(), json!(handles));
    }
    if d.extra.contains_key(WAIT) {
        let msg = if anchor == MASS && index(d, MODE) != REFERENCE { "move.mass_missing" } else { "move.frame_pick" };
        render(host, [Field::hint("move_frame_help", solidcraft_ui_text::tr_by_id(msg))]);
    }
}

pub(crate) fn labels(d: &Dialog) -> Option<[&'static str; 6]> {
    if !active(d) {
        return None;
    }
    Some(match index(d, MODE) {
        LOCAL => ["U", "V", "W", tr!("move.angle_u"), tr!("move.angle_v"), tr!("move.angle_w")],
        REFERENCE => ["X′", "Y′", "Z′", tr!("move.angle_xp"), tr!("move.angle_yp"), tr!("move.angle_zp")],
        _ => ["X", "Y", "Z", "X Angle", "Y Angle", "Z Angle"],
    })
}

/// Let the preview and the picker keep the last valid placement while the
/// next frame is incomplete. Only the preview may use this copy. Apply stays
/// disabled on the real dialog until the frame is complete.
pub(crate) fn held_preview(d: &Dialog) -> Option<Dialog> {
    if !waiting(d) {
        return None;
    }
    let mut held = d.clone();
    held.extra.remove(WAIT);
    Some(held)
}

pub(super) fn dragging(d: &Dialog) -> bool {
    d.extra.contains_key(DRAG)
}

pub(super) fn end_drag(d: &mut Dialog) {
    d.extra.remove(DRAG);
}

pub(super) fn waiting(d: &Dialog) -> bool {
    active(d) && d.extra.contains_key(WAIT)
}

fn handles(d: &Dialog, motion: impl FnOnce() -> Option<Mat>) -> Option<Mat> {
    match index(d, HANDLES) {
        1 => read(d, SOURCE),
        2 => Some(IDENTITY),
        FOLLOW_PART => {
            let part = read(d, if index(d, PIVOT) == CUSTOM { PART } else { SOURCE })?;
            affine::then(&part, &motion()?).ok()
        }
        _ => read(d, BASIS),
    }
}

/// Only focus a single coordinate when a handle is parallel to its axis.
/// With independently oriented handles an oblique drag can change several.
pub(super) fn handle_axis(app: &SolveApp, d: &Dialog, axis: usize) -> Option<usize> {
    if !active(d) || index(d, HANDLES) == 0 {
        return Some(axis);
    }
    let direction = row(*handles(d, || motion(app, d).ok())?.get(axis)?);
    read(d, BASIS)?[..3].iter().position(|&v| affine::directions_parallel(direction.into(), row(v).into(), 1e-8))
}

/// A placement stores the three directions followed by the origin.
fn row([x, y, z, _]: [f64; 4]) -> Vec3 {
    Vec3::new(x, y, z)
}

pub(super) fn triad(app: &SolveApp, d: &Dialog) -> Option<gizmo::Triad> {
    if waiting(d) {
        return None;
    }
    let delta = motion(app, d).ok()?;
    let pose = affine::then(&read(d, SOURCE)?, &delta).ok()?;
    let mut t = gizmo::Triad::world(row(pose[3]), true, true);
    let [u, v, w, _] = handles(d, || Some(delta))?;
    t.frame = [u, v, w].map(row);
    Some(t)
}

/// Drag values are total travel since press. Rotate around the pivot in world
/// space, then express the result back in the coordinate fields.
pub(super) fn drag(app: &SolveApp, d: &mut Dialog, g: Drag) {
    if waiting(d) {
        return;
    }
    let (Some(basis), Some(origin)) = (read(d, BASIS), read(d, SOURCE)) else { return };
    let Some(inv) = mat_inverse(&basis) else { return };
    if g.started || !d.extra.contains_key(DRAG) {
        let Ok(start) = motion(app, d) else { return };
        d.extra.insert(DRAG.into(), json!(start));
    }
    let Some(start) = read(d, DRAG) else { return };
    let Ok(world) = affine::then(&origin, &start) else { return };
    let change = match g.change {
        Change::Translate(t) => affine::translation(t.into()).ok(),
        Change::Rotate { axis, angle } => {
            // A ring reports the whole turn since press, in the frame at press.
            let Some(axes) = handles(d, || Some(start)) else { return };
            let Some(&v) = axes[..3].get(axis) else { return };
            affine::rotation(row(world[3]).into(), row(v).into(), angle).ok()
        }
    };
    if let Some(change) = change
        && let Ok(next) = affine::then(&start, &change)
    {
        show_delta(app, d, &origin, &inv, &next);
    }
    if g.done {
        end_drag(d);
    }
}
