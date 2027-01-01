//! Transform Face is authored in the selected body's world frame. Its default pivot is the
//! actual pick, so a name's representative point is not a substitute for the viewport hit.
use super::{Dialog, FACES, Kind, Sel, SelInput, Session, Value, ValueKind, Vec3, json, length_default, pt, shown_expr};
use crate::SolveApp;
use crate::gizmo::{self, Change};
use solidcraft_engine::doc::{Feature, FeatureKind, ModelState, apply_point, apply_vector, is_identity, map_point_expr, map_vector_expr, naming};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::affine;
use std::cell::RefCell;
use std::sync::{Arc, Weak};

const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

fn input() -> SelInput {
    SelInput::new("Faces", FACES, true)
}

/// Several faces move as one piece, which has no turn.
pub(super) fn several(d: &Dialog) -> bool {
    matches!(d.kind, Kind::TransformFace { .. }) && super::sels(d, 0).len() > 1
}

pub(super) const PICK_ON_FACE: &str = "ui.transform_face.pick_on_face";

/// Only the one-shot picker adds a second input. Its point never becomes a feature reference.
pub(crate) fn pivot_input(d: &Dialog) -> Option<&SelInput> {
    if matches!(d.kind, Kind::TransformFace { .. }) { d.inputs.get(1) } else { None }
}

pub(crate) fn pivot_face(d: &Dialog) -> Option<&Sel> {
    if d.active != 1 || pivot_input(d).is_none() {
        return None;
    }
    let [face @ Sel::Face { .. }] = super::sels(d, 0) else { return None };
    Some(face)
}

pub(super) fn set_pivot_mode(d: &mut Dialog, mode: usize) {
    let Kind::TransformFace { explicit_pivot, .. } = &mut d.kind else { return };
    d.inputs.truncate(1);
    *explicit_pivot = mode == 1;
    d.active = 0;
    d.awaiting_pick = mode == 2;
    d.face_drag = None;
    d.pick_refused = None;
    d.error = None;
    if mode == 2 {
        // With no target yet, take the face first ([`after_pick`]).
        d.active = usize::from(!super::sels(d, 0).is_empty());
        d.inputs.push(SelInput::new("Point", crate::selection::VERTICES | crate::selection::SNAP_POINTS, false).tip(PICK_ON_FACE));
    }
}

/// Several faces have no pivot, so one set for the first goes. After a pick of one face the one-shot
/// picker asks for its point.
pub(super) fn after_pick(d: &mut Dialog) {
    if several(d) {
        set_pivot_mode(d, 0);
    } else if d.active == 0 && pivot_input(d).is_some() && !super::sels(d, 0).is_empty() {
        d.advance();
    }
}

/// All pick routes, including the Browser, must supply a snap of this face, not just a vertex.
pub(super) fn take_pivot(s: &Session, d: &mut Dialog, sel: &Sel) -> bool {
    if d.active != 1 || pivot_input(d).is_none() {
        return false;
    }
    if let Sel::Vertex { point, .. } = sel
        && pivot_face(d).is_some_and(|face| crate::snap_wake::is_face_snap(s, face, sel))
        && let Kind::TransformFace { origin, .. } = &mut d.kind
    {
        let coords = [point.x, point.y, point.z];
        if coords.into_iter().all(valid_length) {
            // Explicit mm: a displayed inch value could round on the way back to millimetres.
            *origin = coords.map(|v| format!("{v} mm"));
            set_pivot_mode(d, 1);
            d.focus = true;
        } else {
            d.error = Some(tr!("ui.transform_face.length_range").into());
        }
    }
    true
}

pub(super) fn start(s: &Session) -> Dialog {
    let kind = Kind::TransformFace {
        translate: std::array::from_fn(|_| length_default(s, "0")),
        axis: 2,
        custom_axis: ["0".into(), "0".into(), "1".into()],
        angle: "0 deg".into(),
        explicit_pivot: false,
        origin: std::array::from_fn(|_| length_default(s, "0")),
    };
    Dialog::new(kind, vec![input()])
}

/// The picks of `world` asked about so far, each with its point.
struct CheckedPicks {
    world: Weak<ModelState>,
    picks: Vec<(Sel, Option<Vec3>)>,
}

thread_local! {
    static CHECKED_PICKS: RefCell<CheckedPicks> = const { RefCell::new(CheckedPicks { world: Weak::new(), picks: Vec::new() }) };
}

/// A curved face's display triangle can be off its exact surface. Project only onto the face
/// picked, and never let a point on a shared boundary silently choose the other face. The OK
/// button and the preview both ask on every frame; a pick needs only one exact query pass.
pub(crate) fn pick_point(s: &Session, pick: &Sel) -> Option<Vec3> {
    let Sel::Face { body, index, point } = pick else { return None };
    let world = crate::open_meshing::session_world(s);
    CHECKED_PICKS.with_borrow_mut(|checked| {
        if checked.world.as_ptr() != Arc::as_ptr(&world) {
            *checked = CheckedPicks { world: Arc::downgrade(&world), picks: Vec::new() };
        }
        if let Some((_, at)) = checked.picks.iter().find(|(checked, _)| checked == pick) {
            return *at;
        }
        let at = world.body(body).and_then(|b| {
            if *index >= b.body.face_count() || b.body.is_mesh() || !point.is_finite() {
                return None;
            }
            if b.body.face_at_point(*point).ok()? == Some(*index) {
                return Some(*point);
            }
            let reach = crate::viewport::pick_slack(b.body.size());
            let q = b.body.point_lies_on_face(*index, *point, reach).ok()??;
            (b.body.face_at_point(q).ok()? == Some(*index)).then_some(q)
        });
        checked.picks.push((pick.clone(), at));
        at
    })
}

fn direction(axis: usize, custom: &[String; 3]) -> Option<Vec3> {
    if axis != 3 {
        return AXES.get(axis).copied();
    }
    let [x, y, z] = custom.each_ref().map(|s| crate::ui_kit::parse_number(s));
    affine::directed_unit([x?, y?, z?]).map(Vec3::from)
}

fn valid_length(v: f64) -> bool {
    v.abs() < 1e9
}

fn motion(
    s: &Session,
    translate: &[String; 3],
    axis: usize,
    custom: &[String; 3],
    angle: &str,
    origin: Option<&[String; 3]>,
) -> Result<Value, String> {
    // Hidden pivot fields neither enter the command nor prevent a picked-pivot edit from being
    // accepted.
    lengths_checked(s, translate.iter().chain(origin.into_iter().flatten()))?;
    s.doc.eval(angle, ValueKind::Angle).map_err(|err| err.to_string())?;
    let dir = direction(axis, custom).ok_or_else(|| tr!("ui.transform_face.invalid_axis").to_owned())?;
    let mut p = json!({"translate": translate, "axis": pt(dir), "angle": angle});
    if let Some(origin) = origin {
        p["origin"] = json!(origin);
    }
    Ok(p)
}

/// The point contract accepts lengths of magnitude less than 1e9 mm.
fn lengths_checked<'a>(s: &Session, fields: impl IntoIterator<Item = &'a String>) -> Result<(), String> {
    for e in fields {
        if !valid_length(s.doc.eval(e, ValueKind::Length).map_err(|err| err.to_string())?) {
            return Err(tr!("ui.transform_face.length_range").to_owned());
        }
    }
    Ok(())
}

/// Resolve editable fields with the same design-unit defaults that Apply will use.
fn lengths(s: &Session, fields: &[String; 3]) -> Option<Vec3> {
    let [x, y, z] = fields.each_ref().map(|v| crate::length_input::eval(&s.doc, v, ValueKind::Length).ok().filter(|v| valid_length(*v)));
    Some(Vec3::new(x?, y?, z?))
}

pub(crate) fn triad(app: &SolveApp, d: &Dialog) -> Option<gizmo::Triad> {
    let Kind::TransformFace { translate, explicit_pivot, origin, .. } = &d.kind else { return None };
    if pivot_input(d).is_some() {
        return None;
    }
    let at = pick_point(&app.session, super::sels(d, 0).first()?)?;
    let pivot = if *explicit_pivot { lengths(&app.session, origin)? } else { at };
    let at = affine::translated_point(pivot.into(), lengths(&app.session, translate)?.into());
    Some(gizmo::Triad::world(at.into(), true, !several(d)))
}

/// A handle reports the total motion since the press, not the change since the last frame.
/// Save the expressions as well as their evaluated values so dragging back restores them.
#[derive(Debug)]
pub(super) enum DragStart {
    Translate { fields: [String; 3], mm: Vec3 },
    Turn { axis: usize, custom: [String; 3], angle: String, direction: Vec3, radians: f64 },
}

impl DragStart {
    fn capture(s: &Session, kind: &Kind, change: Change) -> Option<Self> {
        let Kind::TransformFace { translate, axis, custom_axis, angle, .. } = kind else { return None };
        Some(match change {
            Change::Translate(_) => Self::Translate { mm: lengths(s, translate)?, fields: translate.clone() },
            Change::Rotate { .. } => Self::Turn {
                direction: direction(*axis, custom_axis)?,
                radians: s.doc.eval(angle, ValueKind::Angle).ok().filter(|v| v.is_finite())?,
                axis: *axis,
                custom: custom_axis.clone(),
                angle: angle.clone(),
            },
        })
    }

    fn apply(&self, app: &SolveApp, kind: &mut Kind, change: Change, grid_ctx: solidcraft_engine::view::GridDrawContext) {
        let Kind::TransformFace { translate, axis, custom_axis, angle, .. } = kind else { return };
        match (self, change) {
            (Self::Translate { fields, mm }, Change::Translate(delta)) => {
                let values = affine::translated_point((*mm).into(), delta.into());
                if !values.into_iter().all(valid_length) {
                    return;
                }
                let deltas = [delta.x, delta.y, delta.z];
                // Only an arrow moves along one axis alone.
                let arrow = deltas.iter().filter(|d| **d != 0.0).count() == 1;
                for ((((field, original), value), delta), from) in translate.iter_mut().zip(fields).zip(values).zip(deltas).zip([mm.x, mm.y, mm.z]) {
                    if delta == 0.0 {
                        if field != original {
                            field.clone_from(original);
                        }
                    } else if crate::tool_modifiers::manipulator_free() {
                        *field = crate::length_input::model(&app.session.doc, value);
                    } else {
                        let step = crate::canvas::snap_step(app.cam.half_height(), grid_ctx);
                        let decimals = app.preferences.length_decimals;
                        let candidate = if arrow {
                            crate::canvas::format_len_arrow_drag(&app.session.doc, from, value, step, decimals)
                        } else {
                            crate::canvas::format_len_triad_drag(&app.session.doc, value, step, decimals)
                        };
                        *field = if app.session.doc.eval(&candidate, ValueKind::Length).ok().is_some_and(valid_length) {
                            candidate
                        } else {
                            crate::length_input::model(&app.session.doc, value)
                        };
                    }
                }
            }
            (Self::Turn { axis: start_axis, custom, angle: start_angle, direction, radians }, Change::Rotate { axis: ring, angle: turn }) => {
                let Some(&world) = AXES.get(ring) else { return };
                if !turn.is_finite() {
                    return;
                }
                if turn % std::f64::consts::TAU == 0.0 {
                    *axis = *start_axis;
                    if custom_axis != custom {
                        custom_axis.clone_from(custom);
                    }
                    angle.clone_from(start_angle);
                    return;
                }
                let Some((dir, result)) = affine::compose_turn((*direction).into(), *radians, world.into(), turn) else { return };
                if *direction != world && *direction != -world {
                    if *radians == 0.0 {
                        *axis = ring;
                    } else {
                        *axis = 3;
                        *custom_axis = dir.map(|v| v.to_string());
                    }
                }
                *angle = if result.to_degrees().is_finite() { crate::dialogs_move::deg(result) } else { format!("{result} rad") };
            }
            _ => {}
        }
    }
}

pub(crate) fn drag(app: &SolveApp, d: &mut Dialog, g: gizmo::Drag, grid_ctx: solidcraft_engine::view::GridDrawContext) {
    if pivot_input(d).is_some() {
        return;
    }
    if g.started {
        d.face_drag = DragStart::capture(&app.session, &d.kind, g.change).map(Into::into);
    }
    if let Some(start) = &d.face_drag {
        start.apply(app, &mut d.kind, g.change, grid_ctx);
    }
    if g.done {
        d.face_drag = None;
    }
}

/// The command for what is picked: one face with its turn and pivot, or all of them as one piece.
pub(super) fn params(s: &Session, d: &Dialog) -> Result<Value, String> {
    let Kind::TransformFace { translate, axis, custom_axis, angle, explicit_pivot, origin } = &d.kind else { return Err(String::new()) };
    let picks = super::sels(d, 0);
    let [Sel::Face { body, .. }, ..] = picks else { return Err("select a face first".into()) };
    if let Some(input) = pivot_input(d) {
        return Err(super::pick_first(input));
    }
    super::on_one_body(picks)?;
    if super::is_mesh_body(s, body) {
        return Err(tr!("ui.transform_face.mesh_body", body = body));
    }
    let at = |pick| pick_point(s, pick).map(pt).ok_or_else(|| tr!("ui.transform_face.pick_interior").to_owned());
    let mut p = if let [pick] = picks {
        let mut p = motion(s, translate, *axis, custom_axis, angle, explicit_pivot.then_some(origin))?;
        p["face"] = at(pick)?;
        p
    } else {
        lengths_checked(s, translate)?;
        json!({"faces": picks.iter().map(at).collect::<Result<Vec<_>, _>>()?, "translate": translate})
    };
    p["body"] = json!(body);
    Ok(p)
}

/// The edited feature stores the faces, distances, axis and pivot in its input body's definition.
/// Show all four through that same body's placement, including any body offset. Where a named face is
/// missing or split the picker is empty for repair: nothing attaches to a nearby face, and OK can't
/// drop one of several faces.
pub(super) fn reopen(s: &Session, feature: &Feature) -> Option<Dialog> {
    let FeatureKind::TransformFace { body, translate, rotate_axis, origin, angle, .. } = &feature.kind else { return None };
    let local = s.model.state();
    let owner = local.body(body)?;
    let placed = s.placed_document();
    let component = placed.model_body_component(owner);
    let path = s.active_occurrence_path.as_deref().filter(|_| s.active_component == component);
    let first_path = path.is_none().then(|| placed.first_path(component));
    let path = path.or(first_path.as_deref())?;
    let frame = placed.body_frame_at(owner, path).ok()?;
    let world_name = placed.world_body_name(&local, &owner.name, component, path);
    let resolved = |(at, name): (Vec3, Option<&String>)| {
        let original_face = owner.body.face_at_point(at).ok().flatten();
        match name.filter(|n| !n.is_empty()) {
            Some(name) => naming::locate_face_on_body(&local, Some(body), name, at)
                .filter(|hit| local.bodies.get(hit.body).is_some_and(|b| b.name == owner.name))
                .map(|hit| (hit.face, if original_face == Some(hit.face) { at } else { hit.pick_point(&local, at) })),
            None => original_face.map(|index| (index, at)),
        }
    };
    let names = feature.face_names.iter().map(Some).chain(std::iter::repeat(None));
    let picks: Option<Vec<_>> = feature.kind.face_points().into_iter().zip(names).map(resolved).collect();
    let picks = picks.unwrap_or_default().into_iter();
    let mut input = input();
    input.items = picks.map(|(index, p)| Sel::Face { body: world_name.clone(), index, point: apply_point(&frame, p) }).collect();
    let mut translate = translate.clone();
    let mut origin = origin.clone();
    let mut dir = rotate_axis.0;
    if !is_identity(&frame) {
        map_vector_expr(&frame, &mut translate);
        if let Some(p) = &mut origin {
            map_point_expr(&frame, p);
        }
        dir = apply_vector(&frame, dir);
    }
    let kind = Kind::TransformFace {
        translate: translate.map(|e| shown_expr(&e, ValueKind::Length)),
        axis: AXES.iter().position(|a| dir == *a || (!is_identity(&frame) && dir.dist(*a) <= 8.0 * f64::EPSILON)).unwrap_or(3),
        custom_axis: [dir.x, dir.y, dir.z].map(|v| v.to_string()),
        angle: angle.as_ref().map_or_else(|| "0 deg".into(), |e| shown_expr(e, ValueKind::Angle)),
        explicit_pivot: origin.is_some() && input.items.len() < 2,
        origin: origin.map_or_else(|| std::array::from_fn(|_| length_default(s, "0")), |o| o.map(|e| shown_expr(&e, ValueKind::Length))),
    };
    Some(Dialog::new(kind, vec![input]))
}

#[cfg(test)]
#[path = "dialogs_transform_face_tests.rs"]
mod tests;
