//! Move/Copy: the move types (Free Move, Translate, Rotate, Point to Point, Point to Position),
//! their rows and inputs, the triad on the canvas and the solid.move they make. Nothing
//! moves until a value is typed or the triad is dragged. Switching the type keeps the move made
//! so far, and the next type moves the bodies on from where it left them: one solid.move holds
//! the whole chain.
//!
//! The triad lies along the world's axes, and each ring turns the bodies about the world axis it
//! shows, on top of the turns already made. So the angles apply in the order they were dragged
//! (`order`): a drag on a ring changes its own angle alone and the angle reads what was dragged.
//! Where no sum of angles can make a turn, the turns so far go into the move made so far and the
//! angle starts over (`bake_turn`).

pub(crate) mod contact;
pub(crate) mod coordinates;

use crate::dialogs::tool_body::{ToolBody, render};
use crate::selection::SelectionExt as _;
use crate::tool_form::Field;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::joints::{self, JointKind};
use solidcraft_engine::doc::{Mat, apply_point, apply_vector, is_identity, mat_inverse, mat_mul, rigid};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::gizmo::{self, Change, Drag};
use crate::selection::{BODIES, CONSTRUCTION_POINTS, EDGES, EXTERNAL_POINTS, FACES, ORIGIN, SNAP_POINTS, SelInput, VERTICES};

pub const TYPES: [&str; 5] = ["Free Move", "Translate", "Rotate", "Point to Point", "Point to Position"];
pub const FREE: usize = 0;
pub const TRANSLATE: usize = 1;
pub const ROTATE: usize = 2;
pub const POINT_TO_POINT: usize = 3;
pub const POINT_TO_POSITION: usize = 4;
const POINTS: crate::selection::Accept = VERTICES | FACES | EDGES | ORIGIN | SNAP_POINTS;
/// The From, To and Point inputs also take sketch points (2D and 3D) and construction points (#14473).
pub(crate) const PLACEMENT_POINTS: crate::selection::Accept = POINTS | crate::selection::POINTS | EXTERNAL_POINTS | CONSTRUCTION_POINTS;

/// What Move/Copy moves, one kind at a time (the Object row). More kinds can follow these.
pub const OBJECTS: [&str; 3] = ["Components", "Bodies", "Faces"];
pub const OBJECT_COMPONENTS: usize = 0;
pub const OBJECT_BODIES: usize = 1;
/// Faces are moved by Transform Face: choosing them opens its dialog with the Object row kept on.
pub const OBJECT_FACES: usize = 2;
/// Marks a Transform Face dialog opened as Move/Copy's Faces object. Dialog state, never a
/// command parameter.
pub(crate) const FROM_MOVE: &str = "from_move";

/// A fresh Move dialog of a type (all values zero).
pub fn kind(mode: usize, doc: &solidcraft_engine::doc::Document) -> Kind {
    let z = || crate::length_input::default(doc, "0");
    let a = || "0 deg".to_string();
    Kind::Move { mode, x: z(), y: z(), z: z(), rx: a(), ry: a(), rz: a(), angle: a() }
}

/// The selection inputs of a move type (what moves first: bodies or components, see [`object`]).
pub fn inputs(mode: usize) -> Vec<SelInput> {
    let mut v = vec![SelInput::new("Selection", crate::selection::BODY_OR_FEATURE, true)];
    match mode {
        FREE => v.push(SelInput::new("Pivot", POINTS, false)),
        ROTATE => {
            v.push(SelInput::axis("Axis"));
            // Optional: the axis then runs through this point, as the axis of a circle runs
            // through its centre. Without it the axis stays where it was picked.
            v.push(SelInput::new("Pivot", PLACEMENT_POINTS, false));
        }
        POINT_TO_POINT => {
            v.push(SelInput::new("From", PLACEMENT_POINTS, false));
            // Several To points make a copy at each (#22900), several on one face too.
            v.push(SelInput::new("To", PLACEMENT_POINTS, true).places());
        }
        POINT_TO_POSITION => v.push(SelInput::new("Point", PLACEMENT_POINTS, false)),
        _ => {}
    }
    v
}

/// The Object row (above Selection). Object follows what is picked, and choosing it turns the
/// picks into that kind ([`switch_object`]). An edited Move feature moves bodies alone.
pub fn object_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if moving_faces(d) {
        let mut o = OBJECT_FACES;
        render(host, [Field::choice("move_object", "Object", &mut o, &OBJECTS)]);
        if o != OBJECT_FACES
            && let Some(mut next) = Dialog::for_command(app, "solid.move")
        {
            // Changing what moves starts over: the face picks do not carry to bodies.
            if let Some(input) = next.inputs.first_mut() {
                input.items.clear();
            }
            next.active = 0;
            switch_object(app, &mut next, o);
            *d = next;
        }
        return;
    }
    if !matches!(d.kind, Kind::Move { .. }) || d.editing.is_some() {
        return;
    }
    one_kind(app, d);
    let current = object(d);
    let mut o = current;
    render(host, [Field::choice("move_object", "Object", &mut o, &OBJECTS)]);
    if o == OBJECT_FACES {
        if let Some(next) = face_dialog(app, None) {
            *d = next;
        }
    } else if o != current {
        switch_object(app, d, o);
    }
}

/// Whether `d` is the Transform Face dialog opened as Move/Copy's Faces object.
pub(crate) fn moving_faces(d: &Dialog) -> bool {
    matches!(d.kind, Kind::TransformFace { .. }) && d.editing.is_none() && d.extra.contains_key(FROM_MOVE)
}

/// Transform Face as Move/Copy's Faces object, on `pick` or waiting for one. Its pivot is the
/// picked point, and it has no Create Copy: a face cannot be copied.
fn face_dialog(app: &SolveApp, pick: Option<Sel>) -> Option<Dialog> {
    let mut d = Dialog::for_command(app, "solid.transform_face")?;
    let input = d.inputs.first_mut()?;
    input.items = pick.into_iter().collect();
    d.active = 0;
    d.extra.insert(FROM_MOVE.into(), json!(true));
    Some(d)
}

/// The Move Type row (below Selection, above the type's own picks). Switching keeps the picks and
/// the move made so far (`chain`), and starts the new type's values at zero, except the X, Y
/// and Z Distance Translate and an unturned Free Move share, which stay as typed. Constrained
/// components lock Move Type to Free Move so joint-frame handles stay active.
pub fn type_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if stale_pivot(app, d) {
        // The captured transform and both points belonged to the previous selection.
        d.extra.remove("chain");
        switch_type(app, d, FREE);
        d.error = Some(tr!("move.from_pivot_invalid").into());
    }
    let move_constraint = constraint(app, d);
    if matches!(move_constraint, MoveConstraint::SingleJoint(_))
        && let Kind::Move { mode, .. } = d.kind
        && mode != FREE
    {
        switch_type(app, d, FREE);
    }
    let Kind::Move { mode, .. } = d.kind else { return };
    let enabled = matches!(move_constraint, MoveConstraint::Free);
    let mut m = contact::type_chosen(d).filter(|_| enabled).unwrap_or(mode);
    render(host, [Field::choice("move_type", "Move Type", &mut m, &TYPES).enabled(enabled)]);
    if !contact::type_after(app, d, m) && enabled && m != mode {
        switch_type(app, d, m);
        host.request_repaint();
    } else if enabled && mode == FREE && d.editing.is_none() && !bodies_empty(d) {
        let mut clicked = false;
        let ready = can_start_from_pivot(d);
        let tip = if ready { tr!("move.from_pivot_tip") } else { tr!("move.from_pivot_parameters") };
        host.show([Field::action(FROM_PIVOT, tr!("move.from_pivot"), ready, &mut clicked).with_help(tip)]);
        if clicked {
            if let Err(error) = start_from_pivot(app, d) {
                d.error = Some(error);
            } else {
                host.clear_focus();
            }
        }
    }
}

/// Directional destinations also accept planes and still snap to all placement points.
pub(crate) fn placement_input(accept: crate::selection::Accept) -> bool {
    accept & !crate::selection::PLANES == PLACEMENT_POINTS
}

const PICK_DIRECTION: usize = 4;

pub(crate) fn travel_mode(d: &Dialog) -> usize {
    if !matches!(d.kind, Kind::Move { mode: POINT_TO_POINT, .. }) {
        return 0;
    }
    d.extra.get("travel").and_then(Value::as_u64).unwrap_or(0) as usize
}

fn to_index(d: &Dialog) -> usize {
    if travel_mode(d) == PICK_DIRECTION { 3 } else { 2 }
}

/// Insert the optional direction between From and To, keeping the existing list of places.
fn set_travel(d: &mut Dialog, mode: usize) {
    if d.inputs.len() < 3 {
        return;
    }
    let Some(mut to) = d.inputs.pop() else { return };
    d.inputs.truncate(2);
    if mode == PICK_DIRECTION {
        d.inputs.push(SelInput::new("Axis", EDGES | crate::selection::AXES, false).tip("move.along_axis"));
    }
    if mode == 0 {
        d.extra.remove("travel");
        d.extra.remove("travel_preview");
        to.accept = PLACEMENT_POINTS;
        to.items.retain(|s| !matches!(s, Sel::Plane { .. }));
        to.tip = None;
    } else {
        d.extra.insert("travel".into(), json!(mode));
        to.accept = PLACEMENT_POINTS | crate::selection::PLANES;
        to.tip = Some("move.along_to");
    }
    d.inputs.push(to);
    if d.active >= 2 || !items(d, 1).is_empty() {
        d.active = 2;
        d.awaiting_pick = true;
        d.pick_refused = None;
    }
}

/// The next move after one that started from the pivot: From and To are picked again, in the direction
/// that was chosen.
pub(crate) fn fresh_points(d: &mut Dialog) {
    let mode = travel_mode(d);
    d.inputs = inputs(POINT_TO_POINT);
    if mode != 0 {
        set_travel(d, mode);
    }
}

fn travel_axis(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    match travel_mode(d) {
        1 => Some(Vec3::X),
        2 => Some(Vec3::Y),
        3 => Some(Vec3::Z),
        PICK_DIRECTION => match items(d, 2).first()? {
            sel @ (Sel::Axis { .. } | Sel::SketchCurve { .. }) => Some(crate::dialogs::picked_axis(app, sel)?.1),
            sel @ Sel::Edge { body, index, .. } => {
                let state = crate::open_meshing::session_world(&app.session);
                let dir = state.body(body)?.body.edge_line(*index)?.direction;
                Some(carried_direction(app, d, sel, dir))
            }
            _ => None,
        },
        _ => None,
    }
}

fn carried_direction(app: &SolveApp, d: &Dialog, sel: &Sel, dir: Vec3) -> Vec3 {
    match chain(d) {
        Some(c) if on_moved(&bodies_of(app, d), sel) => apply_vector(&c, dir),
        _ => dir,
    }
}

fn travel_point(app: &SolveApp, d: &Dialog, pick: Option<&Sel>) -> Option<Vec3> {
    let Some(sel @ Sel::Edge { body, index, point }) = pick else { return sel_point(app, d, pick) };
    let state = crate::open_meshing::session_world(&app.session);
    let b = state.body(body)?;
    if *index >= b.body.edge_count() {
        return None;
    }
    if let Some(circle) = solidcraft_engine::kernel::edge_circle(&b.body, *index) {
        return Some(carried(d, on_moved(&bodies_of(app, d), sel), circle.center));
    }
    // The picker already stored the midpoint, including on ellipses and splines.
    Some(*point)
}

fn travel_target(app: &SolveApp, d: &Dialog, from: Vec3, to: &Sel) -> Result<(Vec3, f64), &'static str> {
    let dir = travel_axis(app, d).ok_or("move.along_axis")?;
    let (point, normal) = match to {
        Sel::Face { body, index, .. } => {
            let state = crate::open_meshing::session_world(&app.session);
            let plane = state.body(body).and_then(|b| b.body.planar_face(*index)).ok_or("move.along_face")?;
            let origin = carried(d, on_moved(&bodies_of(app, d), to), plane.origin);
            (origin, Some(carried_direction(app, d, to, plane.normal())))
        }
        Sel::Plane { name, feature } => {
            let plane = crate::dialogs::plane_of_pick(&app.session, name, *feature).ok_or("move.along_face")?;
            (plane.origin, Some(plane.normal()))
        }
        _ => (travel_point(app, d, Some(to)).ok_or("move.along_to")?, None),
    };
    cad_geom::axis_geom::travel_along(from, dir, point, normal).ok_or(if normal.is_some() { "move.along_parallel" } else { "move.along_to" })
}

fn travel_results(app: &SolveApp, d: &Dialog) -> Result<Vec<(Vec3, f64)>, &'static str> {
    let from = travel_point(app, d, items(d, 1).first()).ok_or("move.along_from")?;
    let targets = items(d, to_index(d));
    if targets.is_empty() {
        return Err(if travel_axis(app, d).is_none() { "move.along_axis" } else { "move.along_to" });
    }
    targets.iter().map(|to| travel_target(app, d, from, to)).collect()
}

fn travel_scope(app: &SolveApp, d: &Dialog) -> Value {
    json!([app.session.model_revision(), items(d, 0), items(d, 1), d.extra.get("chain")])
}

/// A refused destination leaves the last valid preview visible. Only drawing and picking
/// use these positions. OK always resolves the actual picks again.
pub(crate) fn held_travel(app: &SolveApp, d: &Dialog) -> Option<Dialog> {
    let mode = travel_mode(d);
    if mode == 0 {
        return None;
    }
    // Keep the body at the same place as its snap points while picking. An incomplete
    // free step previews the chain alone. OK still checks the real directional picks.
    if items(d, 1).is_empty() || items(d, to_index(d)).is_empty() || (mode == PICK_DIRECTION && items(d, 2).is_empty()) {
        chain(d)?;
        let mut held = d.clone();
        set_travel(&mut held, 0);
        held.inputs.get_mut(2)?.items.clear();
        return Some(held);
    }
    let saved = d.extra.get("travel_preview")?;
    if travel_results(app, d).is_ok() || saved["scope"] != travel_scope(app, d) {
        return None;
    }
    let mut held = d.clone();
    set_travel(&mut held, 0);
    held.inputs.get_mut(2)?.items = serde_json::from_value(saved["points"].clone()).ok()?;
    held.extra.insert("copy".into(), saved["copy"].clone());
    Some(held)
}

pub(crate) fn travel_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if !matches!(d.kind, Kind::Move { mode: POINT_TO_POINT, .. }) {
        return;
    }
    let mut mode = travel_mode(d);
    let choices = ["move.along_free", "forms.prototype.x", "forms.prototype.y", "forms.prototype.z", "move.along_pick"];
    render(host, [Field::choice("travel", "Direction", &mut mode, &choices).with_help(solidcraft_ui_text::tr_by_id("move.along_help"))]);
    if mode != travel_mode(d) {
        set_travel(d, mode);
    }
    if mode == 0 {
        return;
    }
    match travel_results(app, d) {
        Err(id) => {
            host.show([Field::hint("travel_hint", solidcraft_ui_text::tr_by_id(id))]);
        }
        Ok(results) => {
            let points: Vec<_> = results.iter().map(|&(point, _)| Sel::Vertex { body: String::new(), point }).collect();
            let saved = json!({"scope": travel_scope(app, d), "points": points, "copy": copies(d) || several_destinations(d)});
            d.extra.insert("travel_preview".into(), saved);
            let show = |v| crate::length_input::shown(&app.session.doc, v);
            let lines: Vec<_> = results
                .into_iter()
                .map(|(p, distance)| {
                    solidcraft_ui_text::format(
                        "move.along_result",
                        &[("x", &show(p.x)), ("y", &show(p.y)), ("z", &show(p.z)), ("distance", &show(distance))],
                    )
                })
                .collect();
            host.show([Field::hint("travel_result", &lines.join("\n")).target("dialog:travel_result")]);
        }
    }
}

/// Translate's Direction choices: along the world's X, Y and Z, or along a picked direction.
const DIRECTIONS: [&str; 2] = ["move.translate_direction_world", "move.translate_direction_picked"];

/// Whether a Translate goes along a picked direction: it then has a direction input, and X holds the
/// one signed distance along it (Y and Z stay zero).
pub(crate) fn along_picked(k: &Kind, inputs: &[SelInput]) -> bool {
    matches!(k, Kind::Move { mode: TRANSLATE, .. }) && inputs.get(1).is_some_and(SelInput::is_axis)
}

/// Translate's Direction row, under Move Type.
pub(crate) fn direction_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if !matches!(d.kind, Kind::Move { mode: TRANSLATE, .. }) {
        return;
    }
    let enabled = matches!(constraint(app, d), MoveConstraint::Free);
    let current = usize::from(along_picked(&d.kind, &d.inputs));
    let mut choice = contact::direction_chosen(d).filter(|_| enabled).unwrap_or(current);
    let help = solidcraft_ui_text::tr_by_id("move.translate_direction_help");
    render(host, [Field::choice("move_direction", "Direction", &mut choice, &DIRECTIONS).enabled(enabled).with_help(help)]);
    if !contact::direction_after(app, d, choice, current) && enabled && choice != current {
        switch_direction(app, d, choice == 1);
        host.request_repaint();
    }
}

/// Translate along a picked direction, or along the world's axes again. As with a change of Move
/// Type, the move made so far is kept and the distances start over.
fn switch_direction(app: &SolveApp, d: &mut Dialog, picked: bool) {
    // Refused as in `switch_type`: a direction input would make X the distance along it.
    if parameter_after_zero(app, d) {
        return;
    }
    switch_type(app, d, TRANSLATE);
    if picked {
        d.inputs.push(SelInput::axis_or_face("move.translate_along").tip("move.translate_direction_needed"));
        d.active = usize::from(!bodies_empty(d));
        d.awaiting_pick = true;
    }
}

/// The unit direction a Translate along a picked direction goes, once one is picked: along an
/// axis, or square to a flat face, out of the material. A face of a moved body counts where the
/// earlier types' move puts it, as an axis does ([`axis_line`]).
fn picked_direction(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    if !along_picked(&d.kind, &d.inputs) {
        return None;
    }
    let picked = items(d, 1).first()?;
    let along = if let Some((_, axis)) = axis_line(app, d, picked) {
        axis
    } else {
        let Sel::Face { body, index, .. } = picked else { return None };
        let (_, out) = crate::dialogs::planar_face(&app.session, body, *index)?;
        match chain(d) {
            Some(c) if on_moved(&bodies_of(app, d), picked) => apply_vector(&c, out),
            _ => out,
        }
    };
    cad_geom::affine::directed_unit(along.into()).map(Vec3::from)
}

/// `distance` along the unit `direction` as X, Y and Z lengths. A parameter in it stays, so the
/// move still follows it; without one the lengths are exact millimetres.
fn along(app: &SolveApp, d: &Dialog, direction: Vec3, distance: &str) -> Result<Value, String> {
    // Written into three lengths, a definition (`w = 30`) would be made three times.
    crate::length_input::no_definition(distance, "Distance")?;
    let v = move_len(app, d, distance)?;
    // Rounding left by a tilted frame is no part of the direction.
    let direction = Vec3::from(<[f64; 3]>::from(direction).map(|c| if c.abs() < 1e-12 { 0.0 } else { c }));
    if solidcraft_engine::doc::expr::references(distance).is_empty() {
        return Ok(json!(cad_geom::vector::scaled(direction.into(), v).map(|c| format!("{} mm", c + 0.0))));
    }
    let mut onto = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, 0.0);
    onto[0] = [direction.x, direction.y, direction.z, 0.0];
    let mut lengths = [distance, "0", "0"].map(solidcraft_engine::doc::Expr::new);
    solidcraft_engine::doc::map_vector_expr(&onto, &mut lengths);
    Ok(json!(lengths.map(String::from)))
}

pub(crate) const FROM_PIVOT: &str = "move_from_pivot";

fn pivot_selection(app: &SolveApp, d: &Dialog) -> Value {
    json!([app.session.model_revision(), items(d, 0)])
}

fn stale_pivot(app: &SolveApp, d: &Dialog) -> bool {
    d.extra.get(FROM_PIVOT).is_some_and(|saved| *saved != pivot_selection(app, d))
}

// Switching types folds the current step into a numeric matrix. Never freeze a parameter this way.
fn can_start_from_pivot(d: &Dialog) -> bool {
    let Kind::Move { mode: FREE, x, y, z, rx, ry, rz, .. } = &d.kind else { return false };
    d.editing.is_none()
        && !bodies_empty(d)
        && !d.extra.contains_key("drag0")
        && [x, y, z, rx, ry, rz].into_iter().all(|s| {
            !s.contains('=') && solidcraft_engine::doc::expr::references(s).is_empty() && solidcraft_engine::doc::expr::point_members(s).is_empty()
        })
}

fn live_point(app: &SolveApp, d: &Dialog, pick: &Sel) -> bool {
    let world = crate::open_meshing::session_world(&app.session);
    let valid = match pick {
        // It has no point of its own: `travel_target` finds where the direction meets it.
        Sel::Plane { .. } => return true,
        Sel::Vertex { body, .. } => body.is_empty() || world.body(body).is_some(),
        Sel::Face { body, index, .. } => world.body(body).is_some_and(|b| *index < b.body.face_count()),
        Sel::Edge { body, index, point } => point.is_finite() && world.body(body).is_some_and(|b| *index < b.body.edge_count()),
        _ => true,
    };
    valid && sel_point(app, d, Some(pick)).is_some_and(|p| p.is_finite())
}

fn start_from_pivot(app: &SolveApp, d: &mut Dialog) -> Result<(), String> {
    if !can_start_from_pivot(d) || !matches!(constraint(app, d), MoveConstraint::Free) {
        return Err(tr!("move.from_pivot_parameters").into());
    }
    // The triad tolerates incomplete input while typing. Only capture a fully evaluated preview.
    let world = crate::open_meshing::session_world(&app.session);
    let bodies = bodies_of(app, d);
    if bodies.is_empty()
        || bodies.iter().any(|name| world.body(name).is_none())
        || items(d, 1).iter().any(|pick| !live_point(app, d, pick))
        || made(app, d).is_none()
    {
        return Err(tr!("move.from_pivot_invalid").into());
    }
    let point = triad(app, d).map(|t| t.center).filter(|p| p.is_finite()).ok_or(tr!("move.from_pivot_invalid"))?;
    let selection = pivot_selection(app, d);
    switch_type(app, d, POINT_TO_POINT);
    // A bodyless snap point is already in the preview frame, even when the pivot is in empty space.
    if let [_, from, to] = d.inputs.as_mut_slice() {
        from.items = vec![Sel::Vertex { body: String::new(), point }];
        to.multi = false;
    }
    d.extra.insert(FROM_PIVOT.into(), selection);
    d.active = 2;
    d.focus = false;
    d.awaiting_pick = true;
    d.pick_refused = None;
    d.error = None;
    Ok(())
}

/// Change the Move Type to `m`, keeping the move made so far.
fn switch_type(app: &SolveApp, d: &mut Dialog, m: usize) {
    // A type switch would discard a refused increment along with its expression.
    if parameter_after_zero(app, d) && matches!(constraint(app, d), MoveConstraint::Free) {
        return;
    }
    // Free Move without a turn is a translation, as Translate is: its X, Y and Z go on as typed,
    // so a parameter they name still drives the move. Folded into `chain` they would be numbers.
    // Translate to Free Move the same: Free Move's X, Y and Z Distance are the same offset, so
    // they keep what was typed instead of going to zero (owner, 2026-12-17). A turn made after
    // goes about the bodies as they stood, then the offset, as in Free Move from the start.
    // A distance along a picked direction goes on the same way when it names a parameter, as X, Y
    // and Z lengths that still follow it.
    let carried = match (m, &d.kind) {
        // At contact keep the distance reached, not the distance typed.
        _ if coordinates::active(d) || contact::active(app, d) => None,
        (TRANSLATE | FREE, _) if along_picked(&d.kind, &d.inputs) => picked_translation(app, d),
        (TRANSLATE, _) => unturned_free_translation(app, d),
        (FREE, Kind::Move { mode: TRANSLATE, x, y, z, .. }) => Some([x.clone(), y.clone(), z.clone()]),
        _ => None,
    };
    // An edited move switched to Point to Point or Point to Position starts again from the
    // bodies' original place (#32161): its From point is picked where they stood before the move,
    // so the move made so far is dropped instead of kept. Every such switch does this, so a step
    // picked earlier in the same edit goes too. A new Move window keeps the move made so far.
    let restart = d.editing.is_some() && matches!(m, POINT_TO_POINT | POINT_TO_POSITION);
    if restart {
        d.extra.remove("chain");
    }
    // A type whose picks are missing or whose values don't evaluate adds nothing.
    let made = if contact::active(app, d) {
        contact::reached(app, d)
    } else if let Ok(Step::Made(p)) = step(app, d) {
        transform(app, d, &p).ok()
    } else {
        None
    };
    if carried.is_none()
        && !restart
        && validate_directions(app, d).is_ok()
        && let Some(made) = made
    {
        let total = chain(d).map_or(made, |c| mat_mul(&made, &c));
        d.extra.insert("chain".into(), json!(total));
    }
    let bodies = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    d.extra.remove("travel");
    d.extra.remove("travel_preview");
    coordinates::clear(d);
    contact::clear_chosen(d);
    if d.extra.remove(FROM_PIVOT).is_some() {
        d.awaiting_pick = false;
        d.pick_refused = None;
    }
    d.kind = kind(m, &app.session.doc);
    if let (Some([cx, cy, cz]), Kind::Move { x, y, z, .. }) = (carried, &mut d.kind) {
        (*x, *y, *z) = (cx, cy, cz);
    }
    clear_directions(d);
    d.inputs = inputs(m);
    if let Some(i) = d.inputs.first_mut() {
        i.items = bodies;
    }
    // A kept turn (`axis`, `angle`, `origin`) is in `chain` now; keeping it would turn twice.
    for key in ["pivot", "origin", "order", "axis", "angle", "about", "pivot_x", "pivot_y", "pivot_z", PIVOT_SAVED, FOLLOW_OFFSET, FOLLOW_POINT] {
        d.extra.remove(key);
    }
    d.active = if bodies_empty(d) { 0 } else { 1.min(d.inputs.len() - 1) };
}

/// The X, Y and Z lengths of a Translate along a picked direction whose distance names a parameter.
fn picked_translation(app: &SolveApp, d: &Dialog) -> Option<[String; 3]> {
    let Kind::Move { x, .. } = &d.kind else { return None };
    if solidcraft_engine::doc::expr::references(x).is_empty() {
        return None;
    }
    serde_json::from_value(along(app, d, picked_direction(app, d)?, x).ok()?).ok()
}

/// Refuses OK for a distance typed along a direction that is not picked yet. After an earlier
/// type's move, OK would make that move alone and drop the distance without a word.
fn check_direction_picked(app: &SolveApp, d: &Dialog) -> Result<(), String> {
    let Kind::Move { x, .. } = &d.kind else { return Ok(()) };
    let typed = !x.trim().is_empty() && !(solidcraft_engine::doc::expr::references(x).is_empty() && move_len(app, d, x).is_ok_and(|v| v == 0.0));
    if typed && along_picked(&d.kind, &d.inputs) && picked_direction(app, d).is_none() {
        return Err(solidcraft_ui_text::tr_by_id("move.translate_direction_needed").to_owned());
    }
    Ok(())
}

/// Free Move's X, Y and Z as typed, when it turns nothing: no angle that is or could become
/// (a parameter) other than zero, and no turn kept from an edited move.
fn unturned_free_translation(app: &SolveApp, d: &Dialog) -> Option<[String; 3]> {
    let Kind::Move { mode: FREE, x, y, z, rx, ry, rz, .. } = &d.kind else { return None };
    let still = |a: &String| solidcraft_engine::doc::expr::references(a).is_empty() && ang(app, a).is_ok_and(|v| v.abs() <= 1e-12);
    let kept_turn = ["axis", "angle"].iter().any(|k| d.extra.contains_key(*k));
    ([rx, ry, rz].into_iter().all(still) && !kept_turn).then(|| [x.clone(), y.clone(), z.clone()])
}

/// What the dialog moves ([`OBJECTS`]): an edited Move feature moves bodies.
pub(crate) fn object(d: &Dialog) -> usize {
    if d.editing.is_some() {
        return OBJECT_BODIES;
    }
    d.extra.get("object").and_then(Value::as_u64).map_or(OBJECT_BODIES, |o| (o as usize).min(OBJECTS.len() - 1))
}

fn set_object(d: &mut Dialog, o: usize) {
    d.extra.insert("object".into(), json!(o));
}

/// One kind moves at a time, and Object follows what is picked; with nothing picked yet it
/// starts from the view's pick mode. Opened on components and bodies together, the components
/// win: each body becomes the component it is in (so several bodies of one component are that
/// one component), and a body outside every component drops out. Once one kind is picked, the
/// other is refused ([`admit`]).
fn one_kind(app: &SolveApp, d: &mut Dialog) {
    let unset = !d.extra.contains_key("object");
    let picks = items(d, 0);
    let components = picks.iter().any(|s| matches!(s, Sel::Occurrence { .. }));
    let bodies = picks.iter().any(|s| matches!(s, Sel::Body { .. } | Sel::Feature { .. }));
    match (components, bodies) {
        (true, false) => set_object(d, OBJECT_COMPONENTS),
        (false, true) => set_object(d, OBJECT_BODIES),
        (true, true) if unset || object(d) == OBJECT_COMPONENTS => {
            to_components(&app.session, d);
            set_object(d, OBJECT_COMPONENTS);
        }
        (true, true) => {
            if let Some(input) = d.inputs.first_mut() {
                input.items.retain(|s| !matches!(s, Sel::Occurrence { .. }));
            }
        }
        (false, false) if unset => set_object(d, if app.picks_components() { OBJECT_COMPONENTS } else { OBJECT_BODIES }),
        (false, false) => {}
    }
}

/// What a pick into Selection becomes, or `None` when it is refused (it still lights on hover):
/// one kind moves at a time. With components picked, a body stands for the component it is in,
/// and a body outside every component is refused. With bodies picked, a component is refused,
/// unless it holds one of them: then the whole component moves, so the picks become components
/// and the ones inside it give way to it. Anything is taken while nothing is picked.
pub(crate) fn admit(s: &solidcraft_engine::Session, d: &mut Dialog, sel: Sel) -> Option<Sel> {
    if !matches!(d.kind, Kind::Move { .. }) || d.active != 0 || d.editing.is_some() {
        return Some(sel);
    }
    let picks = items(d, 0);
    if picks.is_empty() {
        return Some(sel);
    }
    let components = picks.iter().any(|p| matches!(p, Sel::Occurrence { .. }));
    match sel {
        Sel::Occurrence { path } if !components => {
            // The body's whole placement path: a pick of a nested component keeps only part of it.
            let holds_a_pick = picks.iter().any(|p| match p {
                Sel::Body { name } => crate::dialogs::body_placement_path(s, name).is_some_and(|owner| owner.starts_with(&path)),
                _ => false,
            });
            if !holds_a_pick {
                return None;
            }
            // The bodies it holds give way to it; the others become the components they are in.
            if let Some(input) = d.inputs.first_mut() {
                input.items.retain(|p| {
                    !matches!(p, Sel::Body { name } if crate::dialogs::body_placement_path(s, name).is_some_and(|owner| owner.starts_with(&path)))
                });
            }
            to_components(s, d);
            set_object(d, OBJECT_COMPONENTS);
            if let Some(input) = d.inputs.first_mut() {
                input.items.retain(|p| !matches!(p, Sel::Occurrence { path: inner } if inner.starts_with(&path)));
            }
            Some(Sel::Occurrence { path })
        }
        Sel::Body { name } if components => crate::dialogs::occurrence_path_of_body(s, &name).map(|path| Sel::Occurrence { path }),
        Sel::Feature { .. } if components => None,
        other => Some(other),
    }
}

/// Whether `s` is picked in the open Move/Copy dialog's Selection: the Browser shows it selected,
/// and a click on its row takes it out of the move.
pub(crate) fn picked(app: &SolveApp, s: &Sel) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Move { .. }) && items(d, 0).contains(s))
}

/// Object chosen in its row: the picks become that kind.
fn switch_object(app: &SolveApp, d: &mut Dialog, o: usize) {
    if o == OBJECT_COMPONENTS {
        to_components(&app.session, d);
    } else {
        to_bodies(app, d);
    }
    set_object(d, o);
    d.error = None;
}

/// The picks as components: a body stands for the component it is in, once for all its bodies,
/// and a component inside another picked one moves with it. A body outside every component drops
/// out.
fn to_components(session: &solidcraft_engine::Session, d: &mut Dialog) {
    let Some(input) = d.inputs.first_mut() else { return };
    let mut paths: Vec<Vec<u64>> = Vec::new();
    for s in &input.items {
        let path = match s {
            Sel::Occurrence { path } => Some(path.clone()),
            Sel::Body { name } => crate::dialogs::occurrence_path_of_body(session, name),
            _ => None,
        };
        if let Some(path) = path.filter(|p| !p.is_empty() && !paths.contains(p)) {
            paths.push(path);
        }
    }
    let outer: Vec<Vec<u64>> = paths.iter().filter(|p| !paths.iter().any(|q| q.len() < p.len() && p.starts_with(q))).cloned().collect();
    input.items = outer.into_iter().map(|path| Sel::Occurrence { path }).collect();
}

/// The picks as bodies: a component stands for the bodies it places.
fn to_bodies(app: &SolveApp, d: &mut Dialog) {
    let Some(input) = d.inputs.first_mut() else { return };
    let mut out: Vec<Sel> = Vec::new();
    for s in &input.items {
        if let Sel::Feature { id } = s {
            let feat = Sel::Feature { id: *id };
            if !out.contains(&feat) {
                out.push(feat);
            }
            continue;
        }
        let names = match s {
            Sel::Body { name } => vec![name.clone()],
            Sel::Occurrence { path } => app.session.occurrence_bodies(path, true).unwrap_or_default(),
            _ => Vec::new(),
        };
        for name in names {
            let body = Sel::Body { name };
            if !out.contains(&body) {
                out.push(body);
            }
        }
    }
    input.items = out;
}

fn bodies_empty(d: &Dialog) -> bool {
    d.inputs.first().is_none_or(|i| i.items.is_empty())
}

/// The move made under earlier types, which the current type moves the bodies on from.
fn chain(d: &Dialog) -> Option<Mat> {
    let m: Mat = serde_json::from_value(d.extra.get("chain")?.clone()).ok()?;
    (!is_identity(&m)).then_some(m)
}

/// The moved bodies and where the move so far puts them (the earlier types' move, then the
/// current type's as far as it is made), while a Move dialog moves any: the picker finds them,
/// and their highlights and centres show, where the preview draws them, also mid-drag.
pub(crate) fn chained(app: &SolveApp) -> Option<(Vec<String>, Mat)> {
    if let Some(d) = app.dialog.as_ref().filter(|d| d.align_matches.is_some()) {
        return crate::dialogs_align::cumulative::shown(app, d);
    }
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Move { .. }))?;
    if stale_pivot(app, d) {
        return None;
    }
    let m = match (made(app, d), chain(d)) {
        (Some(s), Some(c)) => mat_mul(&s, &c),
        (Some(s), None) => s,
        (None, c) => c?,
    };
    (!is_identity(&m)).then(|| (bodies_of(app, d), m))
}

/// Whether the preview draws the bodies a Move dialog moves as a layer the GPU moves
/// (`move_preview`), and shows it: the layer then draws them, in their own look and outlined as
/// picked, in place of the highlight, so a change of the move builds no triangles (#17804).
pub(crate) fn drawn_as_layer(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Move { .. }))
        && app.preview.active
        && !app.preview.rolled_back
        && app.preview.layer_shown().is_some()
}

/// Whether the triad is being dragged in a Move dialog (`drag` keeps the values it began from).
pub(crate) fn dragging(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Move { .. }) && under_way(d))
}

fn under_way(d: &Dialog) -> bool {
    d.extra.contains_key("drag0") || coordinates::dragging(d)
}

/// The current type's own move, when its picks and values make one. Stopped at contact, it is the
/// one the preview shows, which can be for inputs since changed.
fn made(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    if contact::active(app, d) {
        return contact::drawn(app, d);
    }
    if coordinates::active(d) {
        return coordinates::motion(app, d).ok();
    }
    let held = held_travel(app, d);
    match step(app, held.as_ref().unwrap_or(d)) {
        Ok(Step::Made(p)) => transform(app, d, &p).ok(),
        _ => None,
    }
}

/// Where a point a pick keeps on moved body `body` (see [`from_shown`]) shows: moved on by the
/// current type's own move.
pub(crate) fn shown_point(app: &SolveApp, body: &str, p: Vec3) -> Vec3 {
    current_move(app, body).map_or(p, |m| apply_point(&m, p))
}

fn current_move(app: &SolveApp, body: &str) -> Option<Mat> {
    let d = app.dialog.as_ref()?;
    if d.align_matches.is_some() {
        let (moved, pose) = crate::dialogs_align::cumulative::shown(app, d)?;
        return moved.iter().any(|n| n == body).then_some(pose);
    }
    if !matches!(d.kind, Kind::Move { .. }) || !bodies_of(app, d).iter().any(|n| n == body) {
        return None;
    }
    made(app, d)
}

/// A pick on a moved body is made where the move so far shows it; the current type measures
/// from where the earlier types leave the body, so the pick is taken back by the current type's
/// own move. Kept there, a pivot or From point picked mid-move doesn't move with the move it
/// sets.
pub(crate) fn from_shown(app: &SolveApp, sel: Sel) -> Sel {
    let (Sel::Edge { body, .. } | Sel::Face { body, .. } | Sel::Vertex { body, .. }) = &sel else { return sel };
    let Some(back) = current_move(app, body).and_then(|m| mat_inverse(&m)) else { return sel };
    match sel {
        Sel::Edge { body, index, point } => Sel::Edge { body, index, point: apply_point(&back, point) },
        Sel::Face { body, index, point } => Sel::Face { body, index, point: apply_point(&back, point) },
        Sel::Vertex { body, point } => Sel::Vertex { body, point: apply_point(&back, point) },
        other => other,
    }
}

/// Whether a pick is on one of the bodies being moved (`moved`, see [`bodies_of`]).
fn on_moved(moved: &[String], s: &Sel) -> bool {
    match s {
        Sel::Edge { body, .. } | Sel::Face { body, .. } | Sel::Vertex { body, .. } => moved.contains(body),
        _ => false,
    }
}

/// The bodies the picks stand for: the bodies picked, and the bodies of each picked component
/// (the bodies its placement shows, as a Browser row lists them).
fn bodies_of(app: &SolveApp, d: &Dialog) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let st = match d.editing {
        Some((eid, _)) => app.session.model.state_before(eid),
        None => crate::open_meshing::session_world(&app.session),
    };
    for sel in items(d, 0) {
        let names = match sel {
            Sel::Body { name } => vec![name.clone()],
            Sel::Feature { id } if app.session.doc.feature(*id).is_some_and(|f| !f.suppressed) => {
                st.feature_body_names(*id).into_iter().map(str::to_string).collect()
            }
            Sel::Occurrence { path } => app.session.occurrence_bodies(path, true).unwrap_or_default(),
            _ => Vec::new(),
        };
        for name in names {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Whether Create Copy is ticked. A move opened on a pasted component never copies it.
fn copies(d: &Dialog) -> bool {
    !pasted(d) && d.extra.get("copy").and_then(Value::as_bool).unwrap_or(false)
}

/// Whether Move/Copy was opened to place a component just pasted: Create Copy is not offered.
pub(crate) fn pasted(d: &Dialog) -> bool {
    d.extra.get("pasted").and_then(Value::as_bool).unwrap_or(false)
}

/// The bodies the open Move/Copy dialog moves (those picked, and those of the components
/// picked): they keep their own look, outlined as selected, throughout the move.
pub(crate) fn moved_bodies(app: &SolveApp) -> Vec<String> {
    app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Move { .. })).map(|d| bodies_of(app, d)).unwrap_or_default()
}

/// Whether a Move dialog takes the components picked (not their bodies) into its bodies input: a
/// click on a component in the Parts selection mode, or a Browser row. Not when it edits a move
/// that is already a feature (its picks stay bodies). Without Create Copy the components still
/// move their bodies (`targets`).
pub(crate) fn picks_components(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Move { .. }) && (d.active == 0 || coordinates::pick_active(d)) && d.editing.is_none())
}

/// What a click picks in a Move dialog: with Object on Components, the component a body
/// belongs to (copied as a component with Create Copy, see `targets`), otherwise the pick as it was.
pub(crate) fn component_pick(app: &SolveApp, hit: &crate::viewport::Hit, sel: Sel) -> Sel {
    let (crate::viewport::Hit::Face { body, .. }, Sel::Body { .. }) = (hit, &sel) else { return sel };
    if picks_components(app) && app.dialog.as_ref().is_some_and(|d| object(d) == OBJECT_COMPONENTS) {
        let occurrence = crate::viewport::component_selection(app, body);
        if matches!(occurrence, Sel::Occurrence { .. }) {
            return occurrence;
        }
    }
    sel
}

/// A Ctrl or Shift click (adding to the selection, as in the view) on a body once Point to
/// Point, Point to Position or Rotate has gone on to From, Point or Axis (#6170): the body joins
/// Bodies, or leaves it if picked already, and the window stays on the input it was on. So
/// several bodies are picked without clicking back into Bodies each time (#14205). With Shift
/// adding only (`allow_toggle` false, Preferences), a picked body stays picked. False when the
/// click is not such a pick, which then goes to the active input as usual, and while OK computes,
/// when the inputs hold.
pub(crate) fn add_body_click(app: &mut SolveApp, hits: &[crate::viewport::Hit], allow_toggle: bool) -> bool {
    if app.applying.is_some() {
        return false;
    }
    let Some(d) = app.dialog.as_mut() else { return false };
    let Kind::Move { mode, .. } = d.kind else { return false };
    let picks_more = matches!(mode, ROTATE | POINT_TO_POINT | POINT_TO_POSITION) || along_picked(&d.kind, &d.inputs);
    if !picks_more || d.active == 0 || d.inputs.first().is_none_or(|i| i.accept & BODIES == 0) {
        return false;
    }
    // What the click picks for Bodies, made as a click with Bodies active makes it.
    let on = std::mem::replace(&mut d.active, 0);
    let body = crate::viewport::candidate(app, hits).map(|(_, sel)| sel);
    let Some(mut d) = app.dialog.take() else { return false };
    if let Some(body) = body.clone().filter(|b| allow_toggle || d.inputs.first().is_none_or(|i| !i.items.contains(b))) {
        d.pick(&app.session, body);
    }
    d.active = on;
    app.dialog = Some(d);
    body.is_some()
}

/// Whether Capture All Positions is ticked (it is at first): OK captures every component move
/// still pending, these and any made before, as the Capture Position command does.
/// Point to Point with more than one To point, which copies the selection to each (#22900). An
/// edited Move feature is one move, and a pasted design is moved, not copied.
pub(crate) fn several_destinations(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { mode: POINT_TO_POINT, .. }) && d.editing.is_none() && !pasted(d) && items(d, to_index(d)).len() > 1
}

fn captures(d: &Dialog) -> bool {
    d.extra.get("capture").and_then(Value::as_bool).unwrap_or(true)
}

/// Whether the captured moves go into a Capture Position entry in the timeline. Without one the components keep
/// their new places all the same (#42112). The choice is remembered for the next move and for the question before a
/// save or a joint ([`crate::prefs::Prefs::capture_in_timeline`]).
fn in_timeline(app: &SolveApp, d: &Dialog) -> bool {
    d.extra.get("capture_in_timeline").and_then(Value::as_bool).unwrap_or(app.preferences.capture_in_timeline)
}

/// The Capture Position command that OK runs, with a timeline entry or without one.
pub(crate) fn capture_command(in_timeline: bool) -> (String, Value) {
    ("component.capture_position".to_string(), if in_timeline { json!({}) } else { json!({ "timeline": false }) })
}

/// The components picked without Create Copy, which move by their placement
/// (`occurrence.move`) rather than by a Move feature on their bodies, as their exact
/// placements. A component inside another picked one moves with it, so it is left out. An
/// edited Move feature moves bodies only.
pub(crate) fn placements(d: &Dialog) -> Vec<Vec<u64>> {
    placement_paths(items(d, 0), copies(d), d.editing.is_some())
}

/// [`placements`] from the Bodies picks, whether Create Copy is ticked, and whether a Move feature
/// is being edited. A shared child reached through two copies of its parent is one occurrence,
/// moved once: each `occurrence.move` would move it again.
pub(crate) fn placement_paths(picks: &[Sel], copy: bool, editing: bool) -> Vec<Vec<u64>> {
    if copy || editing {
        return Vec::new();
    }
    let paths: Vec<&Vec<u64>> = picks
        .iter()
        .filter_map(|s| match s {
            Sel::Occurrence { path } if !path.is_empty() => Some(path),
            _ => None,
        })
        .collect();
    let mut out: Vec<Vec<u64>> = Vec::new();
    for p in &paths {
        let inside_another = paths.iter().any(|q| q.len() < p.len() && p.starts_with(q));
        let same_occurrence = out.iter().any(|q| q.last() == p.last());
        if !inside_another && !same_occurrence {
            out.push((*p).clone());
        }
    }
    out
}

/// The row-major 3x4 matrix `occurrence.move` takes for the rigid move `m`.
pub(crate) fn matrix_rows(m: &Mat) -> Vec<f64> {
    (0..3).flat_map(|r| (0..4).map(move |c| m[c][r])).collect()
}

/// Whether a JSON string or array of strings references any user/model parameter.
fn has_param_ref(v: &Value) -> bool {
    match v {
        Value::String(s) => !solidcraft_engine::doc::expr::references(s).is_empty(),
        Value::Array(items) => items.iter().any(has_param_ref),
        _ => false,
    }
}

fn check_no_inline_defs(d: &Dialog) -> Result<(), String> {
    let Kind::Move { mode, x, y, z, rx, ry, rz, angle } = &d.kind else { return Ok(()) };
    let fields: &[(&str, &str)] = match *mode {
        FREE => &[("X Distance", x), ("Y Distance", y), ("Z Distance", z), ("X Angle", rx), ("Y Angle", ry), ("Z Angle", rz)],
        TRANSLATE if along_picked(&d.kind, &d.inputs) => &[("Distance", x)],
        TRANSLATE => &[("X Distance", x), ("Y Distance", y), ("Z Distance", z)],
        ROTATE => &[("Angle", angle)],
        POINT_TO_POSITION => &[("X", x), ("Y", y), ("Z", z)],
        _ => &[],
    };
    for (label, text) in fields {
        crate::length_input::no_definition(text, label)?;
    }
    Ok(())
}

/// Constraint data for a component constrained by a single joint directly to a fixed part.
#[derive(Clone, Debug)]
pub(crate) struct SingleJointConstraint {
    pub(crate) joint_id: u64,
    pub(crate) kind: JointKind,
    /// True when the picked occurrence is the joint's B side (positive delta adds to joint values).
    pub(crate) as_b: bool,
    /// World-space joint axes `[X, Y, Z]` (unit, right-handed).
    pub(crate) frame: [Vec3; 3],
    /// World-space rotation pivot (B's current joint origin in world coordinates).
    pub(crate) pivot: Vec3,
    /// Joint DOF index for each free translation axis `[X, Y, Z]` of `frame`.
    pub(crate) free_translate: [Option<usize>; 3],
    /// Joint DOF index for each free rotation axis `[X, Y, Z]` of `frame`.
    pub(crate) free_rotate: [Option<usize>; 3],
    /// Stored joint values (mm / rad) before this dialog's move.
    pub(crate) base_values: Vec<f64>,
    /// Optional `(min, max)` limits (mm / rad) per joint DOF.
    pub(crate) limits: Vec<Option<(f64, f64)>>,
    /// Human-readable explanation of which joint constrains the part and which directions are free.
    pub(crate) reason: String,
    /// The joint's name, which the panel shows under its "Constrained by joint" heading.
    pub(crate) joint_name: String,
}

/// How joints, grounding, or rigid groups constrain the picked components in Move/Copy.
#[derive(Clone, Debug)]
pub(crate) enum MoveConstraint {
    /// Free to translate and rotate in all 6 DOFs (or moving bodies / copying).
    Free,
    /// Fully constrained (0 DOF): cannot move at all.
    FullyConstrained { reason: String },
    /// Constrained by a single joint directly to a fixed part: moves only along that joint's free
    /// axes and updates the joint via `joint.drive` instead of `occurrence.move`.
    SingleJoint(Box<SingleJointConstraint>),
    /// Partially constrained by a multi-joint chain, closed loop, or multi-axis orientation joint.
    ComplexConstrained { reason: String },
}

#[derive(Clone)]
struct ConstraintCache {
    doc_ptr: usize,
    revision: u64,
    places: Vec<Vec<u64>>,
    result: MoveConstraint,
}

thread_local! {
    static CONSTRAINT_CACHE: std::cell::RefCell<Option<ConstraintCache>> = const { std::cell::RefCell::new(None) };
}

impl MoveConstraint {
    /// Notice shown in the Move/Copy dialog explaining why movement is restricted, if any.
    pub(crate) fn note(&self) -> Option<&str> {
        match self {
            MoveConstraint::Free => None,
            MoveConstraint::FullyConstrained { reason } | MoveConstraint::ComplexConstrained { reason } => Some(reason),
            MoveConstraint::SingleJoint(j) => Some(&j.reason),
        }
    }

    /// Whether the user can edit any move value (false when fully constrained or complex-constrained).
    pub(crate) fn allows_values(&self) -> bool {
        matches!(self, MoveConstraint::Free | MoveConstraint::SingleJoint(_))
    }
}

/// Clamp a delta along a single joint's DOF `dof_idx` to its stored limits (if any).
fn clamp_single_joint_delta(base_values: &[f64], limits: &[Option<(f64, f64)>], as_b: bool, dof_idx: usize, delta: f64) -> f64 {
    if let Some((lo, hi)) = limits.get(dof_idx).copied().flatten() {
        let sign = if as_b { 1.0 } else { -1.0 };
        let base = base_values.get(dof_idx).copied().unwrap_or(0.0);
        let target = (base + sign * delta).clamp(lo.min(hi), lo.max(hi));
        sign * (target - base)
    } else {
        delta
    }
}

/// How the picked components are constrained by grounding, rigid groups, or joints.
/// Cached per `(doc pointer, session revision, picked placements)` so `joints::solve` runs at
/// most once per edit/selection instead of multiple times per frame.
pub(crate) fn constraint(app: &SolveApp, d: &Dialog) -> MoveConstraint {
    constraint_of(app, placements(d))
}

/// What the joints leave free of the components placed at `places` (see [`constraint`]).
pub(crate) fn constraint_of(app: &SolveApp, places: Vec<Vec<u64>>) -> MoveConstraint {
    if places.is_empty() {
        return MoveConstraint::Free;
    }
    let doc_ptr = std::sync::Arc::as_ptr(&app.session.doc) as usize;
    let revision = app.session.revision;
    if let Some(cached) = CONSTRAINT_CACHE
        .with(|c| c.borrow().as_ref().filter(|e| e.doc_ptr == doc_ptr && e.revision == revision && e.places == places).map(|e| e.result.clone()))
    {
        return cached;
    }
    let result = compute_constraint(app, &places);
    CONSTRAINT_CACHE.with(|c| {
        *c.borrow_mut() = Some(ConstraintCache { doc_ptr, revision, places, result: result.clone() });
    });
    result
}

fn compute_constraint(app: &SolveApp, places: &[Vec<u64>]) -> MoveConstraint {
    let s = &app.session;
    let mut blocked: Vec<(&[u64], u64, String)> = Vec::new();
    for path in places {
        let Some(&occ_id) = path.last() else { continue };
        // Move/Copy places a component on purpose, so a grounded one moves and stays grounded
        // (`move_grounded`). Grounding stops drags and joints, not this dialog. A design's
        // first component is grounded when it is made, so without this it could never move here.
        if is_grounded(app, occ_id) && s.held_by_rigid_group(occ_id).is_none() {
            continue;
        }
        if let Err(err) = s.drag_group(path) {
            blocked.push((path.as_slice(), occ_id, err.to_string()));
        }
    }
    if blocked.is_empty() {
        return MoveConstraint::Free;
    }

    let doc = &s.doc;
    let st = s.model.state();

    // Grounded or held in a rigid group: always fully constrained (0 DOF).
    for &(_, occ_id, ref why) in &blocked {
        let grounded = doc.occurrences.iter().any(|o| o.id == occ_id && o.grounded);
        if grounded || s.held_by_rigid_group(occ_id).is_some() {
            return MoveConstraint::FullyConstrained {
                reason: solidcraft_ui_text::format("dialog.move_constraint_fixed", &[("reason", why.as_str())]),
            };
        }
    }

    let sol = joints::solve(doc, &st);
    for &(_, occ_id, ref why) in &blocked {
        let dof = sol.dof.get(&occ_id).copied().unwrap_or(6);
        if dof == 0 {
            return MoveConstraint::FullyConstrained {
                reason: solidcraft_ui_text::format("dialog.move_constraint_zero_dof", &[("reason", why.as_str())]),
            };
        }
    }

    // Single picked occurrence constrained directly by one joint to a fixed (0-DOF) occurrence:
    // map its free axes directly onto the triad and dialog fields.
    if places.len() == 1
        && let Some(&(_, occ_id, ref why)) = blocked.first()
        && let Some(single) = single_joint_constraint(doc, &st, &sol, occ_id, why)
    {
        return single;
    }

    let summary_occ = blocked.first().map(|&(_, id, _)| id).unwrap_or(0);
    let dof = sol.dof.get(&summary_occ).copied().unwrap_or(1);
    let joint_names: Vec<&str> = doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.suppressed && (j.a.occurrence == summary_occ || j.b.occurrence == summary_occ))
        .map(|j| j.name.as_str())
        .collect();
    let by = if joint_names.is_empty() {
        solidcraft_ui_text::tr_by_id("dialog.move_constraint_joints_fallback").to_string()
    } else {
        joint_names.join(", ")
    };
    let dof_str = dof.to_string();
    MoveConstraint::ComplexConstrained { reason: solidcraft_ui_text::format("dialog.move_constraint_complex", &[("dof", &dof_str), ("joints", &by)]) }
}

/// The axes Move may change for `occ_id` when one joint holds it to a fixed part, or `None` when
/// it is held some other way. `why` is the drag's refusal, the reason shown when every value the
/// joint frees follows a parameter expression and none is left for Move.
fn single_joint_constraint(
    doc: &solidcraft_engine::doc::Document,
    st: &solidcraft_engine::doc::ModelState,
    sol: &joints::Solution,
    occ_id: u64,
    why: &str,
) -> Option<MoveConstraint> {
    let active: Vec<&joints::Joint> =
        doc.assembly.joints.iter().filter(|j| !j.suppressed && (j.a.occurrence == occ_id || j.b.occurrence == occ_id)).collect();
    if active.len() != 1 {
        return None;
    }
    let j = *active.first()?;
    let (as_b, other) = if j.b.occurrence == occ_id { (true, j.a.occurrence) } else { (false, j.b.occurrence) };
    let other_fixed = other == 0 || sol.fixed.contains(&other) || sol.dof.get(&other) == Some(&0);
    if !other_fixed {
        return None;
    }
    // If a motion link drives any DOF of this joint, defer to Drive Joint / viewport drag.
    if doc.assembly.links.iter().any(|l| l.b == j.id) {
        return None;
    }
    if !as_b && !matches!(j.kind, JointKind::Slider | JointKind::Revolute | JointKind::Cylindrical) {
        return None;
    }
    let (free_translate, free_rotate, msg_key): ([Option<usize>; 3], [Option<usize>; 3], &str) = match j.kind {
        JointKind::Slider => ([None, None, Some(0)], [None, None, None], "dialog.move_constraint_slider"),
        JointKind::Revolute => ([None, None, None], [None, None, Some(0)], "dialog.move_constraint_revolute"),
        JointKind::Cylindrical => ([None, None, Some(1)], [None, None, Some(0)], "dialog.move_constraint_cylindrical"),
        JointKind::PinSlot => ([Some(1), None, None], [None, None, Some(0)], "dialog.move_constraint_pin_slot"),
        JointKind::Planar => ([Some(0), Some(1), None], [None, None, Some(2)], "dialog.move_constraint_planar"),
        JointKind::Parallel => ([Some(0), Some(1), Some(2)], [None, None, Some(3)], "dialog.move_constraint_parallel"),
        _ => return None,
    };
    // A value a parameter expression drives is not Move's to change: driving it would erase the
    // expression. The joint's motion handles leave it out for the same reason.
    // The pivot still sits where every slide the joint has puts it, a locked one too.
    let slides = free_translate;
    let unset = |slot: Option<usize>| slot.filter(|&i| j.exprs.value(i).is_none());
    let (free_translate, free_rotate) = (free_translate.map(unset), free_rotate.map(unset));
    if free_translate.iter().chain(&free_rotate).all(Option::is_none) {
        return Some(MoveConstraint::FullyConstrained { reason: solidcraft_ui_text::format("dialog.move_constraint_fixed", &[("reason", why)]) });
    }

    let fa_local = j.offset_frame_a(joints::resolve_origin(doc, st, &j.a).ok()?);
    let world_a = joints::occurrence_world(doc, j.a.occurrence);
    let fa_world = mat_mul(&world_a, &fa_local);
    let unit_col = |col: usize| -> Option<Vec3> {
        let v = Vec3::new(fa_world[col][0], fa_world[col][1], fa_world[col][2]);
        let l = v.len();
        (l > 1e-12).then(|| v * (1.0 / l))
    };
    let fx = unit_col(0)?;
    let fy = unit_col(1)?;
    let fz = unit_col(2)?;
    let origin_a = Vec3::new(fa_world[3][0], fa_world[3][1], fa_world[3][2]);

    let dof_count = j.kind.dofs().len();
    let mut base_values = j.values.clone();
    base_values.resize(dof_count, 0.0);
    let mut limits = j.limits.clone();
    limits.resize(dof_count, None);
    let base_t = Vec3::new(
        slides[0].and_then(|i| base_values.get(i).copied()).unwrap_or(0.0),
        slides[1].and_then(|i| base_values.get(i).copied()).unwrap_or(0.0),
        slides[2].and_then(|i| base_values.get(i).copied()).unwrap_or(0.0),
    );
    let pivot = origin_a + fx * base_t.x + fy * base_t.y + fz * base_t.z;
    let reason = solidcraft_ui_text::format(msg_key, &[("joint", j.name.as_str())]);

    Some(MoveConstraint::SingleJoint(Box::new(SingleJointConstraint {
        joint_id: j.id,
        kind: j.kind,
        as_b,
        frame: [fx, fy, fz],
        pivot,
        free_translate,
        free_rotate,
        base_values,
        limits,
        reason,
        joint_name: j.name.clone(),
    })))
}

/// Whether the open Move/Copy dialog allows editing values (used by the canvas value box).
pub(crate) fn can_edit_values(app: &SolveApp, d: &Dialog) -> bool {
    !coordinates::waiting(d) && constraint(app, d).allows_values()
}

/// Delta translation (mm, in joint frame) and rotation (rad, about joint axes) for a `SingleJoint`,
/// clamped to the joint's limits so preview and commands agree.
fn single_joint_deltas(app: &SolveApp, d: &Dialog, j: &SingleJointConstraint) -> Result<([f64; 3], [f64; 3]), String> {
    let Kind::Move { mode, x, y, z, rx, ry, rz, .. } = &d.kind else { return Err("not a move".into()) };
    if !matches!(*mode, FREE | TRANSLATE) {
        return Ok(([0.0; 3], [0.0; 3]));
    }
    let clamp_t = |i: usize, text: &str| -> Result<f64, String> {
        let Some(idx) = j.free_translate[i] else { return Ok(0.0) };
        Ok(clamp_single_joint_delta(&j.base_values, &j.limits, j.as_b, idx, move_len(app, d, text)?))
    };
    let clamp_r = |i: usize, text: &str| -> Result<f64, String> {
        let Some(idx) = j.free_rotate[i] else { return Ok(0.0) };
        Ok(clamp_single_joint_delta(&j.base_values, &j.limits, j.as_b, idx, ang(app, text)?))
    };
    let dt = [clamp_t(0, x)?, clamp_t(1, y)?, clamp_t(2, z)?];
    let dr = if *mode == FREE { [clamp_r(0, rx)?, clamp_r(1, ry)?, clamp_r(2, rz)?] } else { [0.0; 3] };
    Ok((dt, dr))
}

/// World rigid transform corresponding to the current dialog deltas for a `SingleJoint`.
fn single_joint_world_transform(app: &SolveApp, d: &Dialog, j: &SingleJointConstraint) -> Option<Mat> {
    let (dt, dr) = single_joint_deltas(app, d, j).ok()?;
    let world_t = j.frame[0] * dt[0] + j.frame[1] * dt[1] + j.frame[2] * dt[2];
    let angle = dr[2];
    Some(rigid(world_t, j.pivot, j.frame[2], angle))
}

/// What OK runs. Each component picked without Create Copy moves by its placement (or drives its
/// single constraining joint): when Capture All Positions is ticked, the moved occurrences and any
/// other pending moves or driven joints are captured into a single `CapturePosition` timeline
/// feature (and coalesced into one Undo step by `adopt_dialog`); when it is not ticked, the moves
/// stay pending until Capture Position. Fully constrained components produce no move. The bodies
/// picked (or, with Create Copy, the bodies and components) move by solid.move. Empty when only
/// components are picked, nothing moved them and nothing is left to capture: OK then just closes.
pub fn commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    commands_for(app, d, false)
}

// A filled angle can be edited by hand while the same references remain valid.
fn validate_directions(app: &SolveApp, d: &Dialog) -> Result<(), String> {
    if d.extra.contains_key(TURN_MODEL) {
        if d.extra.get(TURN_MODEL).and_then(Value::as_u64) != Some(app.session.model_revision()) {
            return Err(tr!("move.direction_stale").into());
        }
        if d.extra.get(TURN_PICKS) != Some(&direction_picks(d)) {
            direction_angle(app, d)?;
            return Err(tr!("move.direction_needed").into());
        }
    }
    Ok(())
}

pub(crate) fn commands_for(app: &SolveApp, d: &Dialog, preview: bool) -> Result<Vec<(String, Value)>, String> {
    // Keep showing the last angle while picking.
    if !preview {
        validate_directions(app, d)?;
        check_direction_picked(app, d)?;
    }
    if d.extra.contains_key(FROM_PIVOT) {
        if stale_pivot(app, d) || items(d, 1).len() > 1 || items(d, to_index(d)).len() > 1 {
            return Err(tr!("move.from_pivot_invalid").into());
        }
        // Only the preview may fall back to the previous chain while a point is missing.
        if items(d, 1).is_empty() || items(d, to_index(d)).is_empty() {
            if !preview {
                return Err(tr!("move.from_pivot_missing").into());
            }
            if chain(d).is_none() {
                return Ok(Vec::new());
            }
        }
    }
    if several_destinations(d) {
        // One copy at each To point, each moved from From to it; the original stays (#22900).
        let mut out = Vec::new();
        for to in items(d, to_index(d)) {
            let mut one = d.clone();
            one.extra.insert("copy".into(), json!(true));
            if let Some(input) = one.inputs.get_mut(to_index(d)) {
                input.items = vec![to.clone()];
            }
            out.extend(commands(app, &one)?);
        }
        return Ok(out);
    }
    let places = placements(d);
    let (bodies, components) = targets(app, d);
    if !places.is_empty() || (bodies.is_empty() && !components.is_empty()) {
        check_no_inline_defs(d)?;
    }
    let move_constraint = constraint(app, d);
    match &move_constraint {
        MoveConstraint::FullyConstrained { .. } | MoveConstraint::ComplexConstrained { .. } => {
            return Ok(Vec::new());
        }
        MoveConstraint::SingleJoint(j) => {
            let (dt, dr) = single_joint_deltas(app, d, j)?;
            let sign = if j.as_b { 1.0 } else { -1.0 };
            // Each value Move changed is driven on its own (`index`): `values` would also give the
            // ones left alone, and a given value drops the expression it followed. The drives of
            // one OK are one Undo step (`adopt_dialog`).
            let mut out = Vec::new();
            for (slot, delta) in j.free_translate.iter().zip(dt).chain(j.free_rotate.iter().zip(dr)) {
                if let Some(idx) = *slot
                    && delta.abs() > 1e-12
                    && let Some(base) = j.base_values.get(idx)
                {
                    let value = base + sign * delta;
                    let value = if j.kind.is_angle(idx) { value.to_degrees() } else { value };
                    out.push(("joint.drive".to_string(), json!({ "joint": j.joint_id, "index": idx, "value": value })));
                }
            }
            let changed = !out.is_empty();
            if captures(d) && (changed || !app.session.pending_moves.is_empty()) {
                out.push(capture_command(in_timeline(app, d)));
            }
            let bodies = items(d, 0).body_names();
            if !bodies.is_empty()
                && let Some(m) = single_joint_world_transform(app, d, j)
                && !is_identity(&m)
            {
                out.push(("solid.move".to_string(), with_transform(json!({ "bodies": bodies }), &m)));
            }
            return Ok(out);
        }
        MoveConstraint::Free => {}
    }

    let p = params(app, d)?;
    if contact::active(app, d) {
        return contact::commands(app, d, &p);
    }
    let mut out = Vec::new();
    if !places.is_empty() {
        let m = if coordinates::active(d) { coordinates::total(app, d)? } else { transform(app, d, &p)? };
        let capture = captures(d);
        let chained = chain(d).is_some();
        let has_expr = ["translate", "origin", "angle"].into_iter().filter_map(|k| p.get(k)).any(has_param_ref);
        let turns = p.get("angle").is_some_and(has_param_ref);
        let mut moved = Vec::new();
        if !is_identity(&m) || has_expr {
            // A matrix is numbers alone: lengths that follow a parameter go as they are.
            let matrix = (chained && !has_expr).then(|| matrix_rows(&m));
            let mut expanded = app.session.without_carried_copies(expanded_placements(app, &places));
            if coordinates::active(d) {
                // A joint may add a child before its selected ancestor. Set the
                // parent first so the child receives its final world target once.
                expanded.sort_by_key(Vec::len);
            }
            for path in &expanded {
                let Some(&occurrence) = path.last() else { continue };
                moved.push(occurrence);
                let mut cmd_params = json!({
                    "occurrence": occurrence,
                    "path": path,
                    "space": "world",
                    // Without an entry to hold it, a move that follows a parameter is kept by the placement. It keeps
                    // lengths alone: a turn that follows one stays pending, for an entry to hold.
                    "capture": capture && has_expr && !turns && !in_timeline(app, d),
                });
                if is_grounded(app, occurrence) {
                    cmd_params["move_grounded"] = json!(true);
                }
                if coordinates::active(d) {
                    // Absolute placements include the parent frame and any pending drag.
                    let start = app.session.occurrence_placement(path).map_err(|e| e.to_string())?.world;
                    cmd_params["to_matrix"] = json!(matrix_rows(&cad_geom::affine::concat(&start, &m)));
                } else if let Some(ref matrix) = matrix {
                    cmd_params["matrix"] = json!(matrix);
                    cmd_params["tolerance"] = json!(1e-6);
                } else if let Some(obj) = cmd_params.as_object_mut() {
                    // MoveKeys uses #[schemars(deny_unknown_fields)]: never forward solid.move-only keys
                    // ("about", "bodies", "occurrences", "copy").
                    for k in ["translate", "origin", "axis", "angle"] {
                        if let Some(v) = p.get(k) {
                            obj.insert(k.to_string(), v.clone());
                        }
                    }
                }
                out.push(("occurrence.move".to_string(), cmd_params));
            }
        }
        // Capture All Positions: record moved components and any pre-existing pending moves/joints
        // into one editable CapturePosition timeline feature.
        if capture && (!moved.is_empty() || !app.session.uncaptured_moves().is_empty() || app.session.uncaptured_joint_count() > 0) {
            out.push(capture_command(in_timeline(app, d)));
        }
    }
    let moves_bodies = p.get("bodies").and_then(Value::as_array).is_some_and(|b| !b.is_empty()) || p.get("occurrences").is_some();
    if moves_bodies || places.is_empty() {
        let mut p = p;
        if places.is_empty() && p.get("occurrences").is_none() && p.get("angle").is_some() && turns_about_bodies(app, d) {
            p["follow_bodies"] = json!(true);
        }
        out.push(("solid.move".to_string(), p));
    }
    Ok(out)
}

/// Whether the occurrence `id` is grounded.
fn is_grounded(app: &SolveApp, id: u64) -> bool {
    app.session.doc.occurrences.iter().any(|o| o.id == id && o.grounded)
}

/// Expand floating joint chains so moving or previewing any member carries its free connected group.
/// A grounded component carries the parts joined to it the same way (`carried_group`), so the
/// preview and a move left for Capture Position take them along, not only the captured result.
fn expanded_placements(app: &SolveApp, places: &[Vec<u64>]) -> Vec<Vec<u64>> {
    let mut expanded: Vec<Vec<u64>> = Vec::new();
    for path in places {
        let group = app.session.carried_group(path).unwrap_or_else(|_| vec![path.clone()]);
        for member in group {
            if let Some(&occ) = member.last()
                && !expanded.iter().any(|p| p.last() == Some(&occ))
            {
                expanded.push(member);
            }
        }
    }
    expanded
}

/// What the preview draws. The components that move by their placement are drawn as their
/// bodies moved, which is where the placement move will put them: one solid.move of every moved
/// body, which the fast move preview draws (`move_preview`) without evaluating the design. What
/// is hidden is left out of the preview (it still moves on OK), so hiding a body or a component
/// while it moves hides it; with everything hidden there is nothing to preview.
pub(crate) fn preview(app: &SolveApp, d: &Dialog, cmds: &mut Vec<(String, Value)>) {
    if contact::active(app, d) {
        // The command itself, on the preview's worker: only it knows where the component stops.
        cmds.retain(|(id, _)| id == "occurrence.move");
        return;
    }
    let places = placements(d);
    if !places.is_empty() {
        match constraint(app, d) {
            MoveConstraint::FullyConstrained { .. } | MoveConstraint::ComplexConstrained { .. } => {
                cmds.clear();
                return;
            }
            MoveConstraint::SingleJoint(j) => {
                let Some(m) = single_joint_world_transform(app, d, &j) else {
                    cmds.clear();
                    return;
                };
                if is_identity(&m) {
                    cmds.clear();
                    return;
                }
                *cmds = vec![("solid.move".to_string(), with_transform(json!({ "bodies": bodies_of(app, d) }), &m))];
            }
            MoveConstraint::Free => {
                let m = if coordinates::active(d) {
                    coordinates::total(app, d).ok()
                } else {
                    params(app, d).ok().and_then(|p| transform(app, d, &p).ok())
                };
                let Some(m) = m else { return };
                let mut bodies = bodies_of(app, d);
                for path in expanded_placements(app, &places) {
                    for name in app.session.occurrence_bodies(&path, true).unwrap_or_default() {
                        if !bodies.contains(&name) {
                            bodies.push(name);
                        }
                    }
                }
                let p = json!({"bodies":bodies});
                let p = if coordinates::active(d) { coordinates::with_motion(p, &m) } else { with_transform(p, &m) };
                *cmds = vec![("solid.move".to_string(), p)];
            }
        }
    }
    for (id, p) in cmds.iter_mut() {
        if id != "solid.move" {
            continue;
        }
        if let Some(bodies) = p.get_mut("bodies").and_then(Value::as_array_mut) {
            bodies.retain(|b| b.as_str().is_some_and(|name| app.body_visible(name)));
        }
        if let Some(paths) = p.get_mut("occurrences").and_then(Value::as_array_mut) {
            paths.retain(|path| {
                let path: Vec<u64> = path.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
                app.session.occurrence_visible(&path)
            });
        }
    }
    cmds.retain(|(id, p)| {
        id != "solid.move"
            || p.get("bodies").and_then(Value::as_array).is_some_and(|b| !b.is_empty())
            || p.get("occurrences").and_then(Value::as_array).is_some_and(|o| !o.is_empty())
    });
}

/// The picked components whose positions are pending (moved, not captured yet): Revert Position
/// puts just these back.
pub(crate) fn revertible(app: &SolveApp, d: &Dialog) -> Vec<u64> {
    let uncaptured = app.session.uncaptured_moves();
    placements(d).iter().filter_map(|path| path.last().copied()).filter(|id| uncaptured.contains_key(id)).collect()
}

/// Whether OK has nothing to run (see [`commands`]).
pub(crate) fn nothing_to_run(app: &SolveApp, d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { .. }) && commands(app, d).is_ok_and(|c| c.is_empty())
}

/// Move/Copy opened on a single placement, including a newly pasted design.
pub(crate) fn open_on_occurrence(app: &mut SolveApp, path: Vec<u64>, pasted: bool) {
    open_on_occurrences(app, vec![path], pasted);
}

/// Open Move/Copy on the specified placements. The dialog owns their selection while it is open.
pub(crate) fn open_on_occurrences(app: &mut SolveApp, paths: Vec<Vec<u64>>, pasted: bool) {
    if paths.is_empty() || paths.iter().any(Vec::is_empty) {
        return;
    }
    crate::dialogs::cancel(app);
    app.tool = None;
    let Some(mut d) = crate::dialogs::Dialog::for_command(app, "solid.move") else { return };
    if let Some(input) = d.inputs.first_mut() {
        input.items = paths.into_iter().map(|path| Sel::Occurrence { path }).collect();
    }
    d.active = 0;
    if pasted {
        d.extra.insert("pasted".into(), json!(true));
        d.extra.remove("copy");
        let _ = app.session.execute("select.clear", &json!({}));
    } else {
        d.take_preselection(&mut app.session);
    }
    set_object(&mut d, OBJECT_COMPONENTS);
    app.dialog = Some(d);
}

/// The panel's mark that its Joint Handles button was pressed, for [`take_handles_request`].
const HANDLES_ASKED: &str = "joint_handles";

/// Whether the panel offers its Joint Handles button: it moves one component, and joints hold it
/// (one joint, or a mechanism). A free part has no joint to move along, and a fully constrained
/// one has nothing left to move.
pub(crate) fn offers_handles(d: &Dialog, move_constraint: &MoveConstraint) -> bool {
    matches!(move_constraint, MoveConstraint::SingleJoint(_) | MoveConstraint::ComplexConstrained { .. }) && placements(d).len() == 1
}

/// The Joint Handles button was pressed. The panel is drawn out of `app.dialog`, so it only leaves
/// the request; `joint_handles::sync` closes the panel and opens the handles on the next frame.
pub(crate) fn ask_handles(d: &mut Dialog) {
    d.extra.insert(HANDLES_ASKED.into(), json!(true));
}

/// The placement the open Move/Copy panel asked the joint handles for, with the panel's picks
/// (a face keeps the point the handles sit at), once: the request is removed, so a part the
/// handles can't move doesn't ask again every frame.
pub(crate) fn take_handles_request(app: &mut SolveApp) -> Option<(Vec<u64>, Vec<Sel>)> {
    let d = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::Move { .. }))?;
    d.extra.remove(HANDLES_ASKED)?;
    let mut places = placements(d);
    let picks = d.extra.get(HANDLES_PICK).and_then(|v| serde_json::from_value::<Vec<Sel>>(v.clone()).ok());
    (places.len() == 1).then(|| (places.remove(0), picks.unwrap_or_else(|| items(d, 0).to_vec())))
}

/// The panel's copy of what was selected when Move opened it, for [`remember_pick`].
const HANDLES_PICK: &str = "joint_handles_pick";

/// Keeps what was selected when Move opened the panel (a face keeps the point it was picked at),
/// so the Joint Handles button puts the handles there and not at the part's centre. The panel
/// itself only lists the component. The handles check that the pick still names the part the
/// panel moves and fall back to the component when it doesn't.
pub(crate) fn remember_pick(d: &mut Dialog, picks: &[Sel]) {
    if let Ok(value) = serde_json::to_value(picks) {
        d.extra.insert(HANDLES_PICK.into(), value);
    }
}

/// The component placement the open Move/Copy dialog moves, if it moves one.
#[cfg(test)]
pub(crate) fn moving(app: &SolveApp) -> Option<Vec<u64>> {
    app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Move { .. })).and_then(|d| placements(d).into_iter().next())
}

/// The exact placement of an occurrence when the caller names none: its first one.
pub(crate) fn first_path(app: &SolveApp, occurrence: u64) -> Vec<u64> {
    let doc = &app.session.doc;
    let Some(o) = doc.occurrences.iter().find(|o| o.id == occurrence) else { return Vec::new() };
    let mut path = doc.first_path(o.parent);
    path.push(occurrence);
    path
}

/// Whether a component that moves by its placement is a shared child: its definition is placed
/// in more than one copy of its parent, so the move applies to every copy.
pub(crate) fn moves_shared(app: &SolveApp, d: &Dialog) -> bool {
    placements(d).iter().any(|path| path.len() > 1 && app.session.occurrence_scope_count(path).is_ok_and(|n| n > 1))
}

/// What the move moves and copies, as solid.move takes them: the bodies, and with Create Copy the
/// components picked (copied as components, see `occurrences`). Without Create Copy a picked
/// component moves by its placement instead ([`placements`]), except in an edited Move feature,
/// which moves its bodies.
fn targets(app: &SolveApp, d: &Dialog) -> (Vec<String>, Vec<Vec<u64>>) {
    if !copies(d) {
        if d.editing.is_none() {
            return (items(d, 0).body_names(), Vec::new());
        }
        // Keep explicit `Sel::Body` picks and expand `Sel::Occurrence` (if any), without expanding
        // `Sel::Feature` into static body names — dynamic features stay in `body_features`.
        let mut out = items(d, 0).body_names();
        for sel in items(d, 0) {
            if let Sel::Occurrence { path } = sel {
                for name in app.session.occurrence_bodies(path, true).unwrap_or_default() {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
        return (out, Vec::new());
    }
    let components = items(d, 0)
        .iter()
        .filter_map(|s| match s {
            Sel::Occurrence { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    (items(d, 0).body_names(), components)
}

/// The solid.move parameters that name what the move moves (`bodies`, `body_features`, and
/// `occurrences` when there are components to copy).
fn targets_json(app: &SolveApp, d: &Dialog) -> Value {
    let (bodies, components) = targets(app, d);
    let body_features = crate::dialogs::sel_feature_ids(items(d, 0));
    let mut p = json!({ "bodies": bodies });
    if !body_features.is_empty() {
        p["body_features"] = json!(body_features);
    }
    if !components.is_empty() {
        p["occurrences"] = json!(components);
    }
    p
}

/// A point of the model before this move where the earlier types' move puts it: on a moved body
/// (`moved`) or, for the bodies' centre, always.
fn carried(d: &Dialog, moved: bool, p: Vec3) -> Vec3 {
    match chain(d) {
        Some(c) if moved => apply_point(&c, p),
        _ => p,
    }
}

/// The value rows after the inputs; true when Enter was pressed in one.
/// Constrained dimensions are shown disabled with a notice explaining why. With `handles`, the
/// Joint Handles button sits right under that notice, where it is seen without scrolling; it is
/// set when the button was pressed.
pub(crate) fn rows(host: &mut impl ToolBody, d: &mut Dialog, move_constraint: &MoveConstraint, handles: Option<&mut bool>) -> bool {
    let labels = coordinates::labels(d).unwrap_or(["X Distance", "Y Distance", "Z Distance", "X Angle", "Y Angle", "Z Angle"]);
    let ready = !coordinates::waiting(d);
    let along_picked = along_picked(&d.kind, &d.inputs);
    let Kind::Move { mode, x, y, z, rx, ry, rz, angle } = &mut d.kind else { return false };
    // One joint holds the part: say which, plainly. The rows below show what it lets move.
    if let MoveConstraint::SingleJoint(j) = move_constraint {
        let heading = solidcraft_ui_text::tr_by_id("move.constrained_by_joint");
        host.show([
            Field::content("move_constraint_heading", crate::tool_form::Content::Heading(heading)),
            Field::content("move_constraint", crate::tool_form::Content::Caption(&j.joint_name)),
        ]);
    } else if let Some(note) = move_constraint.note() {
        host.show([Field::content("move_constraint", crate::tool_form::Content::Note(note))]);
    }
    // Move along the joint with its handles in the view instead, for this move only (nothing is
    // remembered, so Move opens this panel next time).
    if let Some(pressed) = handles {
        host.show([Field::action("joint_handles", solidcraft_ui_text::tr_by_id("move.joint_handles"), true, pressed)
            .with_help(solidcraft_ui_text::tr_by_id("move.joint_handles_hint"))
            .target("dialog:joint_handles")]);
    }
    let (t_on, r_on, all_on) = match move_constraint {
        MoveConstraint::Free => ([true; 3], [true; 3], true),
        MoveConstraint::SingleJoint(j) => (j.free_translate.map(|o| o.is_some()), j.free_rotate.map(|o| o.is_some()), true),
        MoveConstraint::FullyConstrained { .. } | MoveConstraint::ComplexConstrained { .. } => ([false; 3], [false; 3], false),
    };
    let mut enter = false;
    let mut gated_row = |enabled: bool, id: &str, label: &str, value: &mut String| {
        if render(host, [Field::expr(id, label, value, "").enabled(ready && enabled)]) && enabled {
            enter = true;
        }
    };
    match *mode {
        TRANSLATE if along_picked => gated_row(all_on, "distance", "Distance", x),
        FREE | TRANSLATE => {
            gated_row(t_on[0], "x_distance", labels[0], x);
            gated_row(t_on[1], "y_distance", labels[1], y);
            gated_row(t_on[2], "z_distance", labels[2], z);
            if *mode == FREE {
                gated_row(r_on[0], "x_angle", labels[3], rx);
                gated_row(r_on[1], "y_angle", labels[4], ry);
                gated_row(r_on[2], "z_angle", labels[5], rz);
            }
        }
        ROTATE => gated_row(all_on && r_on.iter().any(|&b| b), "angle", "Angle", angle),
        POINT_TO_POSITION => {
            gated_row(t_on[0], "x", "X", x);
            gated_row(t_on[1], "y", "Y", y);
            gated_row(t_on[2], "z", "Z", z);
        }
        _ => {}
    }
    enter
}

/// Where a point pick is: a round edge stands for its centre, where the model is before this
/// move, in the world (a body of a placed component where its occurrence puts it, as it was
/// picked); any other pick is where it was picked.
pub(crate) fn sel_point(app: &SolveApp, d: &Dialog, s: Option<&Sel>) -> Option<Vec3> {
    let s = s?;
    match s {
        Sel::Edge { body, index, point } => {
            // As every pick reads the placed model: one that cannot be placed has no bodies here.
            let st = match d.editing {
                Some((id, _)) => std::sync::Arc::new(
                    solidcraft_engine::doc::world_state(&app.session.doc, &app.session.model.state_before(id)).unwrap_or_default(),
                ),
                None => crate::open_meshing::session_world(&app.session),
            };
            // The centre is found where the body was modelled; the picked point is where it stands.
            Some(crate::dialogs::edge_circle_in(&st, body, *index).map_or(*point, |(c, ..)| carried(d, on_moved(&bodies_of(app, d), s), c)))
        }
        Sel::Vertex { point, .. } | Sel::Face { point, .. } => Some(*point),
        // A sketch point on another copy of its part, where that copy stands.
        Sel::PlacedSketchPoint { sketch, id, path } => {
            crate::open_meshing::session_world(&app.session).placed_sketch_point(*sketch, path, id).map(|(at, _)| at)
        }
        Sel::SketchPoint { .. } | Sel::ExternalSketchPoint { .. } => {
            let (sketch, point) = match s {
                Sel::ExternalSketchPoint { sketch, id } => (*sketch, id.as_str()),
                Sel::SketchPoint { id } => {
                    let (sketch, point) = id.split_once(':')?;
                    (sketch.parse().ok()?, point)
                }
                _ => return None,
            };
            let state = crate::open_meshing::session_world(&app.session);
            solidcraft_engine::doc::construct::sketch_point_position(&state, sketch, point)
        }
        // A component's origin is no construction feature: its key names the placement (#32392).
        // The origin of a component being moved goes with the move made so far.
        Sel::ConstructionPoint { name, feature: None } if app.session.origin_point(name).is_some() => {
            let moved = solidcraft_engine::origins::datum(name).is_some_and(|o| placements(d).iter().any(|m| o.path.starts_with(m)));
            app.session.origin_point(name).map(|p| carried(d, moved, p))
        }
        Sel::ConstructionPoint { name, feature } => solidcraft_engine::view::construction_points(&app.session)
            .into_iter()
            .find_map(|(f, candidate, point)| feature.map_or(candidate == *name, |id| f == id).then_some(point)),
        _ => None,
    }
}

fn items(d: &Dialog, i: usize) -> &[Sel] {
    crate::selection::items(&d.inputs, i)
}

/// The box around the picked bodies (see [`bodies_of`]) in the world, where they are before this move.
fn bodies_bounds(app: &SolveApp, d: &Dialog) -> Aabb3 {
    let names = bodies_of(app, d);
    let mut bb = Aabb3::EMPTY;
    let Some((id, _)) = d.editing else {
        let st = crate::open_meshing::session_world(&app.session);
        for b in names.iter().filter_map(|n| st.body(n)) {
            bb = bb.union(&b.mesh().bounds());
        }
        return bb;
    };
    // This runs every frame: place the box rather than every body of the earlier model.
    let st = app.session.model.state_before(id);
    for (name, source, _, _, m) in app.session.doc.body_frames_with_source(&st) {
        if !names.contains(&name) {
            continue;
        }
        let Some(x) = st.body(&source).map(|b| b.mesh().bounds()) else { continue };
        for corner in 0..8 {
            let pick = |bit: u8, lo: f64, hi: f64| if corner >> bit & 1 == 0 { lo } else { hi };
            bb.add(apply_point(&m, Vec3::new(pick(0, x.min.x, x.max.x), pick(1, x.min.y, x.max.y), pick(2, x.min.z, x.max.z))));
        }
    }
    bb
}

/// The centre of the picked bodies where they are before this move (after the earlier types').
fn bodies_center(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    let bb = bodies_bounds(app, d);
    (!bb.is_empty()).then(|| carried(d, true, bb.center()))
}

/// What a Free Move turns about: the picked pivot, else the kept one (editing: the stored
/// origin, in the world), else the bodies' centre.
fn pivot(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    if let Some(p) = sel_point(app, d, items(d, 1).first()) {
        return Some(p);
    }
    if let Ok(Some((p, _))) = rotate_pivot(app, d) {
        return Some(p);
    }
    if saved_pivot_cleared(d) {
        return bodies_center(app, d);
    }
    if let Some(a) = d.extra.get("pivot").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()) {
        return Some(Vec3::new(a[0], a[1], a[2]));
    }
    // An edited turn that follows its bodies keeps its place relative to their centre: for the
    // bodies it was saved with, the point the step itself turns about.
    if chain(d).is_none()
        && let Some((at, bodies)) = d.extra.get(FOLLOW_POINT).and_then(|v| serde_json::from_value::<([f64; 3], Vec<String>)>(v.clone()).ok())
        && same_bodies(&bodies, &bodies_of(app, d))
    {
        return Some(Vec3::from(at));
    }
    let off = d.extra.get(FOLLOW_OFFSET).and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok());
    bodies_center(app, d).map(|c| c + off.map_or(Vec3::ZERO, Vec3::from))
}

fn same_bodies(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|n| b.contains(n))
}

/// Whether Pivot X, Y or Z no longer read as an edit filled them.
fn pivot_typed_over(d: &Dialog) -> bool {
    d.extra.get(PIVOT_SAVED).is_some_and(|saved| *saved != json!(typed_pivot(&d.extra)))
}

/// Whether the turn is about the bodies themselves, no point picked, typed or kept: the move then
/// saves that, and follows them when an earlier step moves them. Welded parts a move takes along
/// are not in the centre shown, so their turn stays where it is shown.
fn turns_about_bodies(app: &SolveApp, d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { mode: FREE, .. })
        && items(d, 1).is_empty()
        && chain(d).is_none()
        && (saved_pivot_cleared(d) || !(d.extra.contains_key("origin") || d.extra.contains_key("pivot") || pivot_typed_over(d)))
        && (copies(d) || app.session.doc.welded_to(&bodies_of(app, d)).is_empty())
}

/// A Move/Copy opened from the model's own right-click menu starts with its pivot on the point
/// under the cursor, when that point is on one of the picked bodies. Where the cursor was is not a
/// pick the user made in the dialog, so the Pivot row shows it as a picked point and the move
/// treats it as one: the triad sits there, a turn is about it and OK saves it as the move's origin.
pub(crate) fn start_at_menu_point(app: &mut SolveApp) {
    if app.menu.target != crate::context_menu::Target::Viewport {
        return;
    }
    let (Some(at), Some(body)) = (app.menu.move_point.or(app.menu.note_at), app.menu.note_body.clone()) else { return };
    if !at.iter().all(|c| c.is_finite()) {
        return;
    }
    let Some(d) = app.dialog.as_ref() else { return };
    let Kind::Move { mode: FREE, .. } = d.kind else { return };
    if d.editing.is_some() || !items(d, 1).is_empty() || !bodies_of(app, d).contains(&body) {
        return;
    }
    let point = Vec3::new(at[0], at[1], at[2]);
    if let Some(pivot) = app.dialog.as_mut().and_then(|d| d.inputs.get_mut(1)) {
        pivot.items = vec![Sel::Vertex { body: String::new(), point }];
    }
}

/// Move/Copy from the right-click list of a selected face moves that face: it opens with Faces as
/// its object, the face picked and the pivot on the clicked point. `false`, and the body move
/// stays, for picks of other bodies and for a face Transform Face cannot take (a mesh's). What
/// was selected is the caller's to ask: starting Move/Copy took the selection.
pub(crate) fn start_on_face(app: &mut SolveApp) -> bool {
    if app.menu.target != crate::context_menu::Target::Viewport {
        return false;
    }
    let Some(face) = app.menu.face.clone() else { return false };
    let Sel::Face { body, .. } = &face else { return false };
    let Some(d) = app.dialog.as_ref() else { return false };
    if !matches!(d.kind, Kind::Move { .. }) || d.editing.is_some() || bodies_of(app, d).iter().any(|b| b != body) {
        return false;
    }
    if crate::dialogs::transform_face::pick_point(&app.session, &face).is_none() {
        return false;
    }
    let Some(mut next) = face_dialog(app, Some(face)) else { return false };
    if let Some(at) = app.menu.move_point.filter(|at| at.iter().all(|c| c.is_finite())) {
        set_face_pivot(&mut next, Vec3::new(at[0], at[1], at[2]));
    }
    app.dialog = Some(next);
    true
}

/// What a click on the model found in a Move/Copy dialog before it was taken: the row it went
/// to and what Selection (or Face) held. See [`after_model_pick`].
pub(crate) struct BeforePick {
    active: usize,
    picks: Vec<Sel>,
}

pub(crate) fn before_model_pick(app: &SolveApp) -> Option<BeforePick> {
    let d = app.dialog.as_ref()?;
    let free = matches!(d.kind, Kind::Move { mode: FREE, .. }) && d.editing.is_none();
    (free || moving_faces(d)).then(|| BeforePick { active: d.active, picks: items(d, 0).to_vec() })
}

/// The points of the face under the pointer that a pivot snaps to, nearest kind first:
/// corners, then edge middles, then centres.
fn snap_candidates(app: &SolveApp, hit: &crate::viewport::Hit) -> Vec<(u8, Vec3)> {
    use crate::viewport::Hit;
    use solidcraft_engine::snap::SnapKind;
    let item = match hit {
        Hit::Face { body, index, point } => Sel::Face { body: body.clone(), index: *index, point: *point },
        Hit::Edge { body, index, mid, .. } => Sel::Edge { body: body.clone(), index: *index, point: *mid },
        _ => return Vec::new(),
    };
    solidcraft_engine::snap::snap_points(&app.session, &item)
        .into_iter()
        .map(|p| {
            let rank = match p.kind {
                SnapKind::Vertex | SnapKind::End => 0,
                SnapKind::Middle | SnapKind::AxisMiddle => 1,
                SnapKind::Centre | SnapKind::FaceCentre => 2,
            };
            (rank, p.at)
        })
        .collect()
}

/// Where a click at `pos` puts the pivot: the snap point within reach on screen, a corner before
/// an edge's middle before a centre, else the model point under the pointer.
pub(crate) fn snapped_point(app: &SolveApp, hit: &crate::viewport::Hit, proj: &crate::viewport::Proj, pos: egui::Pos2) -> Option<Vec3> {
    use crate::viewport::Hit;
    let under = match hit {
        Hit::Face { point, .. } | Hit::Edge { point, .. } | Hit::Vertex { point, .. } if point.is_finite() => *point,
        _ => return None,
    };
    if matches!(hit, Hit::Vertex { .. }) {
        return Some(under);
    }
    let near = snap_candidates(app, hit)
        .into_iter()
        .filter_map(|(rank, at)| proj.to_screen(at).map(|s| (rank, solidcraft_kernel::form_maths::pixel_distance(s.into(), pos.into()), at)))
        .filter(|(_, d, _)| *d <= crate::snap_wake::REACH)
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    Some(near.map_or(under, |n| n.2))
}

/// Before anything is picked, the triad follows the pointer over the model, with the points it
/// snaps to marked. It is only drawn: the click picks, and puts the pivot where it was shown.
pub(crate) fn paint_preview(app: &SolveApp, d: &Dialog, painter: &egui::Painter, proj: &crate::viewport::Proj, pos: egui::Pos2) {
    let free = matches!(d.kind, Kind::Move { mode: FREE, .. }) && d.editing.is_none();
    if !(free || moving_faces(d)) || d.active != 0 || !items(d, 0).is_empty() || !proj.rect.contains(pos) {
        return;
    }
    let Some(hit) = app.viewport.hover.as_ref() else { return };
    let Some(at) = snapped_point(app, hit, proj, pos) else { return };
    let tk = solidcraft_theme::Tokens::get();
    for (_, p) in snap_candidates(app, hit) {
        if let Some(s) = proj.to_screen(p) {
            painter.circle_stroke(s, 3.5, egui::Stroke::new(1.5, tk.accent));
        }
    }
    crate::gizmo::paint_preview(painter, proj, &gizmo::Triad::world(at, true, true));
}

/// A pivot coordinate as its box shows it: millimetres to six decimals, so a snap point's
/// rounding noise does not fill the box.
fn pivot_mm(v: f64) -> String {
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{} mm", if text == "-0" { "0" } else { text })
}

/// A face's pivot away from the picked point is a custom one, in exact millimetres.
fn set_face_pivot(d: &mut Dialog, at: Vec3) {
    let picked = matches!(items(d, 0), [Sel::Face { point, .. }] if (*point - at).len() < 1e-9);
    if let Kind::TransformFace { explicit_pivot, origin, .. } = &mut d.kind {
        if picked {
            // A new face picked at its own point: the last face's custom pivot is not this one's.
            *explicit_pivot = false;
        } else {
            *origin = [at.x, at.y, at.z].map(pivot_mm);
            *explicit_pivot = true;
        }
    }
}

/// A click that picks what to move also says where: the first pick's point is the pivot, later
/// picks leave it there, and it goes once nothing is picked. A pick made for the Pivot row goes
/// back to Selection. A second click on the picked face takes it out, as it does a body.
pub(crate) fn after_model_pick(app: &mut SolveApp, point: Option<Vec3>, before: Option<BeforePick>) {
    // While OK computes the inputs are frozen: a click then changes nothing.
    if app.applying.is_some() {
        return;
    }
    let Some(before) = before else { return };
    let Some(d) = app.dialog.as_mut() else { return };
    if moving_faces(d) {
        if before.active != 0 {
            return;
        }
        if let ([Sel::Face { body, index, .. }], [Sel::Face { body: now, index: at, .. }]) = (before.picks.as_slice(), items(d, 0))
            && body == now
            && index == at
        {
            if let Some(input) = d.inputs.first_mut() {
                input.items.clear();
            }
            if let Kind::TransformFace { explicit_pivot, .. } = &mut d.kind {
                *explicit_pivot = false;
            }
        } else if let Some(point) = point {
            set_face_pivot(d, point);
        }
        return;
    }
    if !matches!(d.kind, Kind::Move { mode: FREE, .. }) {
        return;
    }
    if before.active == 1 {
        if !items(d, 1).is_empty() {
            d.active = 0;
        }
        return;
    }
    let first = before.picks.is_empty() && !items(d, 0).is_empty();
    let none = items(d, 0).is_empty();
    let Some(pivot) = d.inputs.get_mut(1) else { return };
    if first {
        pivot.items = point.map(|point| Sel::Vertex { body: String::new(), point }).into_iter().collect();
    } else if none {
        pivot.items.clear();
    }
}

/// Whether the move turns about the origin an edited move stored: its stored values, expressions
/// included, mean that. The triad still sits on the bodies, as that origin can be far from them.
fn kept_turn(d: &Dialog) -> bool {
    d.extra.contains_key("pivot") && items(d, 1).is_empty()
}

/// Where the bodies' centre is after the move as it stands.
fn moved_centre(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    Some(apply_point(&made(app, d)?, bodies_center(app, d)?))
}

/// Turn the same move about the bodies' centre instead of the kept point: the angles stay, the
/// distances become how far that centre goes. A ring needs this, as it turns about the triad.
fn turn_on_centre(app: &SolveApp, d: &mut Dialog) {
    // A kept turn that does not evaluate lives in `axis` and `angle`, about the kept point.
    if !kept_turn(d) || d.extra.contains_key("angle") {
        return;
    }
    let (Some(at), Some(centre)) = (moved_centre(app, d), bodies_center(app, d)) else { return };
    let t = at - centre;
    for key in ["pivot", "origin", "pivot_x", "pivot_y", "pivot_z", PIVOT_SAVED] {
        d.extra.remove(key);
    }
    if let Kind::Move { x, y, z, .. } = &mut d.kind {
        (*x, *y, *z) = (length(app, t.x), length(app, t.y), length(app, t.z));
    }
}

/// The turn part of a placement, as rows.
pub(crate) fn rows_of(m: &Mat) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|r| [m[0][r], m[1][r], m[2][r]])
}

/// A distance worked out from a turn, without its rounding noise.
fn length(app: &SolveApp, v: f64) -> String {
    clean_length(&app.session.doc, v)
}

fn clean_length(doc: &solidcraft_engine::doc::Document, v: f64) -> String {
    crate::length_input::model(doc, (v * 1e6).round() / 1e6 + 0.0)
}

fn len(app: &SolveApp, s: &str) -> Result<f64, String> {
    crate::length_input::eval_or_zero(&app.session.doc, s, ValueKind::Length)
        .map_err(|e| e.to_string())
        .and_then(|v| if v.is_finite() { Ok(v) } else { Err("not a number".into()) })
}

/// A distance of the move in mm, read as what makes the move reads it, so that the part is shown
/// where OK puts it: a Move feature as every feature does ([`len`]), a move of whole components as
/// [`components_read`] says.
fn move_len(app: &SolveApp, d: &Dialog, s: &str) -> Result<f64, String> {
    let as_feature = len(app, s);
    if s.trim().is_empty() {
        return as_feature;
    }
    let doc = &app.session.doc;
    // Most texts read the same either way, and then nobody needs to know what moves.
    if crate::length_input::eval_bare_mm(doc, s, ValueKind::Length).ok() == as_feature.as_ref().ok().copied() {
        return as_feature;
    }
    let Some(read) = components_read(app, d) else { return as_feature };
    read(doc, s, ValueKind::Length).map_err(|e| e.to_string()).and_then(|v| if v.is_finite() { Ok(v) } else { Err("not a number".into()) })
}

/// How the distances are read where whole components are moved or copied, not a Move feature made:
/// as the joints' for components picked, unless a Move feature is edited, and with a bare number in mm
/// for one part's bodies picked in two places ([`one_part_twice`]), which `solid.move` works out itself.
fn components_read(app: &SolveApp, d: &Dialog) -> Option<crate::length_input::Read> {
    let picks = items(d, 0);
    let (copy, new) = (copies(d), d.editing.is_none());
    if picks.iter().any(|s| matches!(s, Sel::Occurrence { .. })) {
        return if copy || new { Some(crate::length_input::eval_joint) } else { None };
    }
    let twice = new && !copy && crate::dialogs::sel_feature_ids(picks).is_empty() && one_part_twice(&app.session, &picks.body_names());
    if twice { Some(crate::length_input::eval_bare_mm) } else { None }
}

/// The bodies [`one_part_twice`] was last asked about, in which design, and its answer.
struct PartTwice {
    doc: std::sync::Weak<solidcraft_engine::doc::Document>,
    revision: u64,
    bodies: Vec<String>,
    twice: bool,
}

thread_local! {
    static PART_TWICE: std::cell::RefCell<Option<PartTwice>> = const { std::cell::RefCell::new(None) };
}

/// Whether `bodies` name one part's body in two places: the move of such a list moves the
/// components placed there, since a Move feature in the part would move it twice. Found once per
/// design revision and picks: a window asks for each of its distances, on every frame.
pub(crate) fn one_part_twice(s: &solidcraft_engine::Session, bodies: &[String]) -> bool {
    if bodies.len() < 2 || s.doc.occurrences.is_empty() {
        return false;
    }
    let known = PART_TWICE.with_borrow(|last| {
        let last = last.as_ref()?;
        let same = std::ptr::eq(last.doc.as_ptr(), std::sync::Arc::as_ptr(&s.doc)) && last.revision == s.revision && last.bodies == bodies;
        same.then_some(last.twice)
    });
    if let Some(twice) = known {
        return twice;
    }
    let mut parts = std::collections::HashMap::new();
    let twice = s
        .placed_document()
        .body_frames_with_source(&s.model.state())
        .into_iter()
        .filter(|(name, ..)| bodies.contains(name))
        .any(|(_, source, component, path, _)| *parts.entry((source, component)).or_insert_with(|| path.clone()) != path);
    PART_TWICE.set(Some(PartTwice { doc: std::sync::Arc::downgrade(&s.doc), revision: s.revision, bodies: bodies.to_vec(), twice }));
    twice
}

fn ang(app: &SolveApp, s: &str) -> Result<f64, String> {
    crate::length_input::eval_or_zero(&app.session.doc, s, ValueKind::Angle)
        .map_err(|e| e.to_string())
        .and_then(|v| if v.is_finite() { Ok(v) } else { Err("not a number".into()) })
}

fn mm(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{} mm", if s == "-0" || s.is_empty() { "0" } else { s })
}

/// The three angles of a Free Move.
fn angles(app: &SolveApp, d: &Dialog) -> Result<[f64; 3], String> {
    let Kind::Move { rx, ry, rz, .. } = &d.kind else { return Err("not a move".into()) };
    Ok([ang(app, rx)?, ang(app, ry)?, ang(app, rz)?])
}

/// The order the angles apply in (see [`gizmo::turn_of`]).
fn order(d: &Dialog) -> [usize; 3] {
    d.extra.get("order").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(gizmo::ANGLE_ORDER)
}

/// Put the current turn into the move made so far (`chain`) and start the angles from zero; the
/// distances stay. Nothing moves.
fn bake_turn(app: &SolveApp, d: &mut Dialog) {
    let (Some(m), Kind::Move { x, y, z, .. }) = (made(app, d), &d.kind) else { return };
    let (Ok(tx), Ok(ty), Ok(tz)) = (move_len(app, d, x), move_len(app, d, y), move_len(app, d, z)) else { return };
    let keep = mat_mul(&rigid(Vec3::new(-tx, -ty, -tz), Vec3::ZERO, Vec3::Z, 0.0), &m);
    let total = chain(d).map_or(keep, |c| mat_mul(&keep, &c));
    d.extra.insert("chain".into(), json!(total));
    d.extra.remove("order");
    if let Kind::Move { rx, ry, rz, .. } = &mut d.kind {
        for a in [rx, ry, rz] {
            *a = "0 deg".into();
        }
    }
}

/// An angle in radians as the text a dialog field shows: degrees to four decimals, trailing
/// zeros dropped, so a snapped ring turn reads "30 deg" rather than "29.999999999999996 deg".
pub(crate) fn deg(v: f64) -> String {
    let s = format!("{:.4}", v.to_degrees());
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{} deg", if s == "-0" || s.is_empty() { "0" } else { s })
}

/// The field is also the command input. Keep 15 significant digits even for
/// small steps, without showing conversion noise such as 29.999999999999996.
pub(crate) fn step_degrees(v: f64) -> String {
    let degrees = v.to_degrees();
    if degrees == 0.0 {
        return "0 deg".into();
    }
    let places = (14 - degrees.abs().det_log10().floor() as i32).clamp(1, 18) as usize;
    let s = format!("{degrees:.places$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{} deg", if s == "-0" || s.is_empty() { "0" } else { s })
}

/// A composed turn's angle in radians as the text a move saves: the degrees in full, so the
/// body turns by exactly the turns entered (#35635). [`deg`]'s four decimals fall short by up to
/// 0.00005 deg, more than the modelling tolerance at a body's corners. A value that four decimals
/// already hold to within 1e-9 deg (round-off of a whole turn like 90 deg) keeps that short form.
pub(crate) fn saved_deg(v: f64) -> String {
    let d = v.to_degrees();
    if (d - (d * 1e4).round() / 1e4).abs() < 1e-9 {
        return deg(v);
    }
    format!("{d} deg")
}

/// The solid.move parameters (bodies, translate, axis, angle): the current type's move after
/// the earlier types' (`chain`), which alone is made while the current type's picks are missing.
pub fn params(app: &SolveApp, d: &Dialog) -> Result<Value, String> {
    let mut p = match (step(app, d)?, chain(d)) {
        (Step::Made(p), None) => p,
        (Step::Needs(e), None) => return Err(e),
        (Step::Made(_), Some(_)) if coordinates::active(d) => coordinates::with_motion(targets_json(app, d), &coordinates::total(app, d)?),
        (Step::Made(p), Some(c)) => {
            let made = transform(app, d, &p)?;
            let total = mat_mul(&made, &c);
            let lengths = p.get("angle").is_none().then(|| moved_on(app, d, &c, p.get("translate")?)).flatten();
            let mut result = with_transform(p, &total);
            if let Some(lengths) = lengths {
                result["translate"] = lengths;
            } else if d.extra.contains_key(FROM_PIVOT) {
                // Keep picked coordinates at the same precision as an unchained point move.
                result["translate"] = json!([0, 1, 2].map(|i| format!("{} mm", total[3][i])));
            }
            result
        }
        (Step::Needs(_), Some(c)) => with_transform(targets_json(app, d), &c),
    };
    if d.extra.get("copy").and_then(Value::as_bool).unwrap_or(false) {
        p["copy"] = json!(true);
    } else {
        let keep = keeps_axes(app, d);
        let bodies = names(&p);
        let body_features = feature_ids(&p);
        // An edited Move keeps the lists it was saved with while its bodies are unchanged: the
        // constructions it leaves behind whatever the option says, and those it carries while
        // the option stays as it was, so confirming it as it is replays the same constructions.
        let saved = d.extra.get("saved_axes").filter(|s| {
            s.get("bodies").is_some_and(|b| *b == json!(bodies))
                && s.get("body_features").map_or(body_features.is_empty(), |bf| *bf == json!(body_features))
        });
        let list = |key: &str| saved.and_then(|s| s.get(key)).filter(|l| l.as_array().is_some_and(|a| !a.is_empty())).cloned();
        if let Some(leave) = list("leave") {
            p["leave"] = leave;
        }
        let same_option = saved.is_some_and(|s| s.get("keep").and_then(Value::as_bool) == Some(keep));
        if same_option {
            if let Some(carry) = list("carry") {
                p["carry"] = carry;
            }
        } else if keep {
            let all_bodies = bodies_of(app, d);
            let through = axes_through(app, d.editing.map(|(id, _)| id), &all_bodies);
            if !through.is_empty() {
                p["carry"] = json!(through);
            }
        }
    }
    Ok(p)
}

/// The body names a solid.move parameter set lists.
fn names(p: &Value) -> Vec<String> {
    p.get("bodies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// The feature ids a solid.move parameter set lists.
fn feature_ids(p: &Value) -> Vec<u64> {
    p.get("body_features").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect()
}

/// Whether Keep Axes With Body is ticked. It starts unticked, so an ordinary Move moves what it
/// always did.
pub(crate) fn keeps_axes(_app: &SolveApp, d: &Dialog) -> bool {
    d.extra.get("keep_axes").and_then(Value::as_bool).unwrap_or(false)
}

/// The construction axes held only by fixed points (a Center Pole) whose line runs through one
/// of `bodies`, by feature id: Keep Axes With Body takes them along. Axes built on the bodies go
/// with them anyway (#10127), and one that also reads a body, a plane or a sketch stays. Tested
/// where the placed model puts the bodies before this Move: for an edited Move, the model
/// before it, so a pole the bodies are moved away from is still found.
pub(crate) fn axes_through(app: &SolveApp, editing: Option<u64>, bodies: &[String]) -> Vec<u64> {
    let world = match editing {
        Some(id) => {
            std::sync::Arc::new(solidcraft_engine::doc::world_state(&app.session.doc, &app.session.model.state_before(id)).unwrap_or_default())
        }
        None => crate::open_meshing::session_world(&app.session),
    };
    let boxes: Vec<_> = bodies.iter().filter_map(|n| world.body(n).map(|b| b.mesh().bounds())).collect();
    let mut through = Vec::new();
    for c in &world.construct {
        let solidcraft_engine::doc::construct::ConstructGeom::Axis { origin, dir } = c.geom else { continue };
        if fixed_points_axis(app, c.feature)
            && !through.contains(&c.feature)
            && boxes.iter().any(|b| solidcraft_kernel::line_meets_box(b, origin, dir))
        {
            through.push(c.feature);
        }
    }
    through
}

/// Whether the construction axis `feature` is drawn through two fixed points (or the origin), so
/// nothing a Move does takes it along unless it is carried.
fn fixed_points_axis(app: &SolveApp, feature: u64) -> bool {
    use solidcraft_engine::doc::construct::{AxisDef, GeoRef};
    let fixed = |g: &GeoRef| matches!(g, GeoRef::Point { .. } | GeoRef::Origin);
    app.session.doc.feature(feature).is_some_and(
        |f| matches!(&f.kind, solidcraft_engine::doc::FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints { a, b }, .. } if fixed(a) && fixed(b)),
    )
}

/// The current type's move, or what it still needs picked.
enum Step {
    Made(Value),
    Needs(String),
}

/// The rigid transform of `d`'s solid.move parameters `p`: the turn about the supplied origin, then
/// the translation.
fn transform(app: &SolveApp, d: &Dialog, p: &Value) -> Result<Mat, String> {
    let value = |v: &Value, f: &dyn Fn(&str) -> Result<f64, String>| match v {
        Value::String(e) => f(e),
        Value::Number(n) => n.as_f64().ok_or_else(|| "not a number".to_string()),
        _ => Err("not a number".into()),
    };
    let len = &|e: &str| move_len(app, d, e);
    let t = match p.get("translate").and_then(Value::as_array) {
        Some(a) if a.len() == 3 => Vec3::new(value(&a[0], len)?, value(&a[1], len)?, value(&a[2], len)?),
        _ => Vec3::ZERO,
    };
    let Some(angle) = p.get("angle") else { return Ok(rigid(t, Vec3::ZERO, Vec3::Z, 0.0)) };
    let origin = match p.get("origin").and_then(Value::as_array) {
        Some(a) if a.len() == 3 => Vec3::new(value(&a[0], len)?, value(&a[1], len)?, value(&a[2], len)?),
        _ => Vec3::ZERO,
    };
    let axis = match p.get("axis").and_then(Value::as_array) {
        Some(a) if a.len() == 3 => Vec3::new(value(&a[0], len)?, value(&a[1], len)?, value(&a[2], len)?),
        _ => Vec3::Z,
    };
    Ok(rigid(t, origin, axis, value(angle, &|e: &str| ang(app, e))?))
}

/// `p` with its translation and turn replaced by `m`'s. `m` turns about the world origin, so a
/// turn names that origin: an omitted one would be the moved body's own frame's origin.
fn with_transform(mut p: Value, m: &Mat) -> Value {
    let (axis, th) = gizmo::axis_angle(&rows_of(m));
    p["translate"] = json!([mm(m[3][0]), mm(m[3][1]), mm(m[3][2])]);
    if let Some(o) = p.as_object_mut() {
        o.remove("axis");
        o.remove("angle");
        o.remove("origin");
        o.remove("about");
    }
    if th.abs() > 1e-12 {
        p["origin"] = json!([mm(0.0), mm(0.0), mm(0.0)]);
        p["axis"] = json!([axis.x, axis.y, axis.z]);
        p["angle"] = json!(saved_deg(th));
    }
    p
}

/// The lengths of a translation made after the earlier types' move `c`, `c`'s own translation
/// included, when one names a parameter: the whole move then still follows it.
fn moved_on(app: &SolveApp, d: &Dialog, c: &Mat, translate: &Value) -> Option<Value> {
    if !has_param_ref(translate) {
        return None;
    }
    let typed: [String; 3] = serde_json::from_value(translate.clone()).ok()?;
    let mut lengths = [const { String::new() }; 3].map(solidcraft_engine::doc::Expr::new);
    for (length, text) in lengths.iter_mut().zip(&typed) {
        // Added to another length, a definition (`w = 30`) could not be read.
        crate::length_input::no_definition(text, "Distance").ok()?;
        let follows = !solidcraft_engine::doc::expr::references(text).is_empty();
        // A number alone counts as millimetres here.
        *length = solidcraft_engine::doc::Expr::new(if follows { text.clone() } else { move_len(app, d, text).ok()?.to_string() });
    }
    let shift = rigid(Vec3::new(c[3][0], c[3][1], c[3][2]), Vec3::ZERO, Vec3::Z, 0.0);
    solidcraft_engine::doc::map_point_expr(&shift, &mut lengths);
    Some(json!(lengths.map(String::from)))
}

/// The current type's own move, from where the earlier types leave the bodies.
fn step(app: &SolveApp, d: &Dialog) -> Result<Step, String> {
    if parameter_after_zero(app, d) && chain(d).is_some() {
        return Err(solidcraft_ui_text::tr_by_id("move.zero_fields_parameter").to_string());
    }
    let Kind::Move { mode, x, y, z, rx, ry, rz, angle } = &d.kind else { return Err("not a move".into()) };
    let (bodies, components) = targets(app, d);
    if bodies.is_empty() && components.is_empty() && placements(d).is_empty() && crate::dialogs::sel_feature_ids(items(d, 0)).is_empty() {
        return Err("select bodies first".into());
    }
    if coordinates::active(d) {
        return coordinates::params(app, d).map(Step::Made);
    }
    let need_point = |i: usize, what: &str| sel_point(app, d, items(d, i).first()).ok_or(format!("select {what} first"));
    let num = |t: Vec3| json!([mm(t.x), mm(t.y), mm(t.z)]);
    // Picked points already use millimetres. Keep their precision and tell the dialog's
    // parameter conversion which unit these distances use.
    let point_delta = |t: Vec3| json!(<[f64; 3]>::from(t).map(|distance| format!("{distance} mm")));
    let mut p = targets_json(app, d);
    let axis_len = |s: &str| crate::length_input::or_zero(&app.session.doc, s, ValueKind::Length);
    let axis_ang = |s: &str| crate::length_input::or_zero(&app.session.doc, s, ValueKind::Angle);
    match *mode {
        TRANSLATE if along_picked(&d.kind, &d.inputs) => {
            let Some(direction) = picked_direction(app, d) else {
                return Ok(Step::Needs(solidcraft_ui_text::tr_by_id("move.translate_direction_needed").to_owned()));
            };
            p["translate"] = along(app, d, direction, x)?;
        }
        TRANSLATE => p["translate"] = json!([axis_len(x), axis_len(y), axis_len(z)]),
        FREE => {
            let a = [ang(app, rx)?, ang(app, ry)?, ang(app, rz)?];
            let turned: Vec<usize> = (0..3).filter(|i| a[*i].abs() > 1e-12).collect();
            let zero_param: Vec<usize> =
                (0..3).filter(|i| a[*i].abs() <= 1e-12 && !solidcraft_engine::doc::expr::references([rx, ry, rz][*i]).is_empty()).collect();
            if turned.is_empty() && zero_param.is_empty() {
                p["translate"] = json!([axis_len(x), axis_len(y), axis_len(z)]);
                // A rotation kept from an edited move about another axis.
                for k in ["axis", "angle", "origin"] {
                    if let Some(v) = d.extra.get(k) {
                        p[k] = v.clone();
                    }
                }
            } else if !zero_param.is_empty() && turned.len() + zero_param.len() > 1 {
                return Err(if turned.is_empty() {
                    "cannot combine multiple zero-valued angle expressions into a single axis-angle move".into()
                } else {
                    "cannot combine a non-zero angle with a zero-valued angle expression into a single axis-angle move".into()
                });
            } else {
                let piv = pivot(app, d).ok_or("select bodies first")?;
                let r = gizmo::turn_of(a, order(d));
                let (axis, th) = gizmo::axis_angle(&r);
                p["origin"] = if items(d, 1).is_empty() && !saved_pivot_cleared(d) {
                    rotate_pivot(app, d)?.map(|(_, origin)| origin).or_else(|| d.extra.get("origin").cloned()).unwrap_or_else(|| num(piv))
                } else {
                    num(piv)
                };
                p["translate"] = json!([axis_len(x), axis_len(y), axis_len(z)]);
                let single = match turned.as_slice() {
                    [i] => Some(*i),
                    [] => zero_param.first().copied(),
                    _ => None,
                };
                match single {
                    // A single turn keeps its angle expression and pivot independently.
                    Some(i) => {
                        p["axis"] = json!([[1, 0, 0], [0, 1, 0], [0, 0, 1]][i]);
                        p["angle"] = json!(axis_ang([rx, ry, rz][i]));
                    }
                    None => {
                        p["axis"] = json!([axis.x, axis.y, axis.z]);
                        p["angle"] = json!(saved_deg(th));
                    }
                }
            }
        }
        ROTATE => {
            if let Some((axis, origin)) = kept_axis(&d.inputs, &d.extra) {
                // An edited turn's own axis and pivot, as stored (#17560).
                p["origin"] = origin.clone();
                p["axis"] = axis.clone();
                // And the edge or face it was picked on, so the turn still follows it (#17974).
                if let Some(about) = d.extra.get("about") {
                    p["about"] = about.clone();
                }
            } else {
                let Some((o, a)) = items(d, 1).first().and_then(|s| axis_line(app, d, s)) else {
                    return Ok(Step::Needs("select an axis, a straight or circular edge, or a cylinder, cone or torus face first".into()));
                };
                p["origin"] = num(o);
                p["axis"] = json!([a.x, a.y, a.z]);
            }
            ang(app, angle)?;
            p["angle"] = json!(axis_ang(angle));
            // A body's edge or round face is kept as a reference, so the turn follows it when an
            // earlier step moves the body (#17974).
            if let Some(about) = items(d, 1).first().and_then(turn_about) {
                p["about"] = about;
            }
            // A pivot sends the same direction through that point. The edge or face reference
            // would work the origin out again, so it goes.
            if let Some((_, origin)) = rotate_pivot(app, d)? {
                p["origin"] = origin;
                if let Some(o) = p.as_object_mut() {
                    o.remove("about");
                }
            }
        }
        POINT_TO_POINT => {
            if d.extra.contains_key(FROM_PIVOT)
                && (stale_pivot(app, d) || items(d, 1).iter().chain(items(d, to_index(d))).any(|pick| !live_point(app, d, pick)))
            {
                return Err(tr!("move.from_pivot_invalid").into());
            }
            let (from, to) = if travel_mode(d) == 0 {
                match (need_point(1, "the point to move from"), need_point(2, "the point to move to")) {
                    (Ok(from), Ok(to)) => (from, to),
                    (Err(e), _) | (_, Err(e)) => return Ok(Step::Needs(e)),
                }
            } else {
                // Step::Needs would allow an earlier move to be applied on its own.
                let message = |id: &str| solidcraft_ui_text::tr_by_id(id).to_owned();
                let from = travel_point(app, d, items(d, 1).first()).ok_or_else(|| message("move.along_from"))?;
                let pick = items(d, to_index(d)).first().ok_or_else(|| message("move.along_to"))?;
                (from, travel_target(app, d, from, pick).map_err(message)?.0)
            };
            p["translate"] = point_delta(to - from);
        }
        _ => {
            let from = match need_point(1, "the point to move") {
                Ok(from) => from,
                Err(e) => return Ok(Step::Needs(e)),
            };
            let at = Vec3::new(move_len(app, d, x)?, move_len(app, d, y)?, move_len(app, d, z)?);
            p["translate"] = point_delta(at - from);
        }
    }
    Ok(Step::Made(p))
}

/// The point the turn goes through when one is given: in Rotate the picked Pivot, else the typed
/// Pivot X, Y and Z (a blank one is 0, all blank is none). An edited turn's Pivot X, Y and Z show
/// its saved point, in Free Move too. The point and the origin to send, typed expressions kept
/// as typed, a bare number read in the design's unit.
fn rotate_pivot(app: &SolveApp, d: &Dialog) -> Result<Option<(Vec3, Value)>, String> {
    let Kind::Move { mode, .. } = d.kind else { return Ok(None) };
    let saved = d.extra.get(PIVOT_SAVED);
    match mode {
        ROTATE => {
            if let Some(p) = sel_point(app, d, items(d, 2).first()) {
                return Ok(Some((p, json!([mm(p.x), mm(p.y), mm(p.z)]))));
            }
            // Another axis runs where it is, not through the point the edit filled in.
            if saved_pivot_dropped(&d.inputs, &d.extra) {
                return Ok(None);
            }
        }
        // A following turn's fields left as filled are no typed point: they stand for the bodies'
        // centre and the offset from it, whatever the fields round or convert.
        FREE if d.extra.contains_key(FOLLOW_OFFSET) && !pivot_typed_over(d) => return Ok(None),
        // Free Move has its own Pivot pick, which comes first.
        FREE if saved.is_some() && items(d, 1).is_empty() => {}
        _ => return Ok(None),
    }
    let typed = typed_pivot(&d.extra);
    if typed.iter().all(String::is_empty) {
        return Ok(None);
    }
    // Fields left as the edit filled them send the stored origin itself.
    if saved == Some(&json!(typed))
        && let Some(origin) = d.extra.get("origin")
        && let Ok([x, y, z]) = serde_json::from_value::<[String; 3]>(origin.clone())
    {
        let at = |e: &str| app.session.doc.eval_in_design_unit(e, ValueKind::Length).map_err(|e| e.to_string());
        return Ok(Some((Vec3::new(at(&x)?, at(&y)?, at(&z)?), origin.clone())));
    }
    let text = typed.map(|t| crate::length_input::expression(&app.session.doc, if t.is_empty() { "0 mm" } else { &t }, ValueKind::Length));
    let p = Vec3::new(move_len(app, d, &text[0])?, move_len(app, d, &text[1])?, move_len(app, d, &text[2])?);
    Ok(Some((p, json!(text))))
}

fn typed_pivot(extra: &serde_json::Map<String, Value>) -> [String; 3] {
    PIVOT_KEYS.map(|k| extra.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string())
}

/// Whether an axis was picked over an edited turn's own while Pivot X, Y and Z still show what
/// the edit filled in, which then says nothing about the new axis.
fn saved_pivot_dropped(inputs: &[SelInput], extra: &serde_json::Map<String, Value>) -> bool {
    !crate::selection::items(inputs, 1).is_empty() && extra.get(PIVOT_SAVED) == Some(&json!(typed_pivot(extra)))
}

/// Whether an edited Free Move turn's Pivot X, Y and Z were all cleared: it then turns about the
/// bodies' centre.
fn saved_pivot_cleared(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { mode: FREE, .. })
        && items(d, 1).is_empty()
        && d.extra.contains_key(PIVOT_SAVED)
        && typed_pivot(&d.extra).iter().all(String::is_empty)
}

/// Whether a Pivot other than the saved one is given: picked, or typed over what an edit filled in.
fn pivot_changed(inputs: &[SelInput], extra: &serde_json::Map<String, Value>) -> bool {
    let typed = typed_pivot(extra);
    !crate::selection::items(inputs, 2).is_empty() || (typed.iter().any(|t| !t.is_empty()) && extra.get(PIVOT_SAVED) != Some(&json!(typed)))
}

/// Puts an edited turn's saved point into Pivot X, Y and Z. A turn about an edge or face has no
/// point of its own, and Rotate leaves a turn about the origin blank, so that another axis
/// picked then runs where it is.
fn show_saved_pivot(doc: &solidcraft_engine::doc::Document, d: &mut Dialog, origin: [String; 3], mode: usize) {
    let texts = origin.map(|e| crate::length_input::stored(doc, &e));
    if mode == ROTATE && texts.iter().all(|t| doc.eval_in_design_unit(t, ValueKind::Length).is_ok_and(|v| v.abs() < 1e-12)) {
        return;
    }
    for (key, text) in PIVOT_KEYS.into_iter().zip(&texts) {
        d.extra.insert(key.into(), json!(text));
    }
    d.extra.insert(PIVOT_SAVED.into(), json!(texts));
}

/// `extra` keys of the typed pivot.
const PIVOT_KEYS: [&str; 3] = ["pivot_x", "pivot_y", "pivot_z"];
/// `extra` key of what an edit filled Pivot X, Y and Z with.
const PIVOT_SAVED: &str = "pivot_saved";
/// Where an edited turn that follows its bodies goes through, from their centre.
const FOLLOW_OFFSET: &str = "follow_offset";
/// Where such a turn goes as the edit opens, in the world, and the bodies that point is for.
const FOLLOW_POINT: &str = "follow_point";

/// Rotate's typed Pivot X, Y and Z, under its Angle (empty: no pivot typed), and an edited Free
/// Move turn's, one that follows its bodies included. Returns true when Enter was pressed in one.
pub fn pivot_rows(host: &mut impl ToolBody, k: &Kind, inputs: &[SelInput], extra: &mut serde_json::Map<String, Value>) -> bool {
    let shown = match k {
        Kind::Move { mode: ROTATE, .. } => true,
        Kind::Move { mode: FREE, .. } => extra.contains_key(PIVOT_SAVED),
        _ => false,
    };
    if !shown {
        return false;
    }
    // The filled-in point goes with the axis it belonged to.
    if matches!(k, Kind::Move { mode: ROTATE, .. }) && saved_pivot_dropped(inputs, extra) {
        for key in PIVOT_KEYS.into_iter().chain([PIVOT_SAVED]) {
            extra.remove(key);
        }
    }
    let mut enter = false;
    for (key, label) in PIVOT_KEYS.into_iter().zip(["Pivot X", "Pivot Y", "Pivot Z"]) {
        let mut text = extra.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        if render(host, [Field::expr(key, label, &mut text, "").with_quantity(solidcraft_ui_intent::form::Quantity::Length)]) {
            enter = true;
        }
        if extra.get(key).and_then(Value::as_str).unwrap_or("") != text {
            if text.is_empty() {
                extra.remove(key);
            } else {
                extra.insert(key.into(), json!(text));
            }
        }
    }
    enter
}

const TURN_PICKS: &str = "move_turn_picks";
const TURN_REVERSE: &str = "move_turn_reverse";
const TURN_MODEL: &str = "move_turn_model";

fn begin_directions(app: &SolveApp, d: &mut Dialog) {
    d.inputs.push(SelInput::new("move.direction_from", EDGES, false).tip("move.direction_from_tip"));
    d.inputs.push(SelInput::new("move.direction_to", EDGES, false).tip("move.direction_to_tip"));
    d.extra.insert(TURN_MODEL.into(), json!(app.session.model_revision()));
    d.extra.insert(TURN_REVERSE.into(), json!(false));
    d.active = 3;
    d.awaiting_pick = true;
    d.focus = false;
    d.pick_refused = None;
    d.error = None;
}

pub(crate) fn clear_directions(d: &mut Dialog) {
    if d.extra.remove(TURN_MODEL).is_some() {
        d.inputs.truncate(3);
        d.extra.remove(TURN_PICKS);
        d.extra.remove(TURN_REVERSE);
        if d.active >= 3 {
            d.active = 1;
        }
        d.awaiting_pick = false;
        d.pick_refused = None;
    }
}

fn direction_picks(d: &Dialog) -> Value {
    json!([items(d, 0), items(d, 1), items(d, 3), items(d, 4), d.extra.get(TURN_REVERSE)])
}

// Read the exact lines in the placed model, carrying only the earlier steps of this move.
// The angle currently being edited must not feed back into its own measurement.
fn direction_angle(app: &SolveApp, d: &Dialog) -> Result<f64, &'static str> {
    if d.extra.get(TURN_MODEL).and_then(Value::as_u64) != Some(app.session.model_revision()) {
        return Err(tr!("move.direction_stale"));
    }
    let (_, axis) = items(d, 1).first().and_then(|s| axis_line(app, d, s)).ok_or(tr!("move.direction_axis"))?;
    let world = crate::open_meshing::session_world(&app.session);
    let direction = |slot: usize| {
        let [pick @ Sel::Edge { body, index, .. }] = items(d, slot) else {
            return Err(tr!("move.direction_needed"));
        };
        let b = world.body(body).ok_or(tr!("move.direction_stale"))?;
        if *index >= b.body.edge_count() {
            return Err(tr!("move.direction_stale"));
        }
        let (_, v) = solidcraft_kernel::datum::edge_line(&b.body, *index).map_err(|_| tr!("move.direction_straight"))?;
        Ok(match chain(d) {
            Some(m) if on_moved(&bodies_of(app, d), pick) => apply_vector(&m, v),
            _ => v,
        })
    };
    let reverse = d.extra.get(TURN_REVERSE).and_then(Value::as_bool).unwrap_or(false);
    cad_geom::axis_geom::projected_turn(axis, direction(3)?, direction(4)?, reverse).ok_or(tr!("move.direction_parallel"))
}

fn fill_direction_angle(app: &SolveApp, d: &mut Dialog) -> Result<(), &'static str> {
    let picks = direction_picks(d);
    if d.extra.get(TURN_PICKS) == Some(&picks) && d.extra.get(TURN_MODEL).and_then(Value::as_u64) == Some(app.session.model_revision()) {
        return Ok(());
    }
    d.extra.remove(TURN_PICKS);
    let turn = direction_angle(app, d)?;
    if let Kind::Move { angle, .. } = &mut d.kind {
        *angle = saved_deg(turn);
    }
    // A later ring drag or typed correction wins until a reference or the target sense changes.
    d.extra.insert(TURN_PICKS.into(), picks);
    d.error = None;
    Ok(())
}

pub(crate) fn direction_rows(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    if d.editing.is_some() || !matches!(d.kind, Kind::Move { mode: ROTATE, .. }) {
        return;
    }
    let mut clicked = false;
    if !d.extra.contains_key(TURN_MODEL) {
        let enabled = !bodies_empty(d) && !items(d, 1).is_empty() && can_edit_values(app, d);
        host.show([
            Field::action("angle_from_edges", tr!("move.angle_from_edges"), enabled, &mut clicked).with_help(tr!("move.angle_from_edges_tip"))
        ]);
        if clicked {
            begin_directions(app, d);
            host.clear_focus();
        }
        return;
    }
    let mut reverse = d.extra.get(TURN_REVERSE).and_then(Value::as_bool).unwrap_or(false);
    host.show([
        Field::toggle(TURN_REVERSE, "move.reverse_target", &mut reverse).with_help(tr!("move.reverse_target_tip")),
        Field::action("angle_only", tr!("move.angle_only"), true, &mut clicked).with_help(tr!("move.angle_only_tip")),
    ]);
    if clicked {
        clear_directions(d);
        d.error = None;
        return;
    }
    d.extra.insert(TURN_REVERSE.into(), json!(reverse));
    if let Err(message) = fill_direction_angle(app, d) {
        host.show([Field::hint("move_direction_hint", message)]);
    }
}

/// Rotate's Pivot pick (input `index`) is optional: after the axis the Axis stays active, and a
/// right-click runs OK, as without it.
pub(crate) fn optional_pivot(k: &Kind, index: usize) -> bool {
    index == 2 && matches!(k, Kind::Move { mode: ROTATE, .. })
}

/// An axis line: origin axes and sketch lines, a straight or circular body edge, or a cylinder,
/// cone or torus face (`dialogs::picked_axis`), or a straight edge of a body where it was modelled;
/// on a moved body, or of a moved component's origin, where the earlier types' move puts it.
fn axis_line(app: &SolveApp, d: &Dialog, s: &Sel) -> Option<(Vec3, Vec3)> {
    let (o, a) = modelled_axis(app, s)?;
    match chain(d) {
        Some(c) if on_moved(&bodies_of(app, d), s) || of_moved_origin(app, d, s) => Some((apply_point(&c, o), apply_vector(&c, a))),
        _ => Some((o, a)),
    }
}

/// Whether `s` is an axis of the origin of a component being moved, which goes with the move made
/// so far as its origin point does ([`sel_point`]).
fn of_moved_origin(app: &SolveApp, d: &Dialog, s: &Sel) -> bool {
    let Sel::Axis { name, feature: None } = s else { return false };
    app.session.doc.find_feature(name).is_none()
        && solidcraft_engine::origins::datum(name).is_some_and(|o| placements(d).iter().any(|m| o.path.starts_with(m)))
}

/// A picked body edge or face as the reference a Rotate's `about` keeps (#17974).
fn turn_about(s: &Sel) -> Option<Value> {
    match s {
        Sel::Edge { body, point, .. } if !body.is_empty() => Some(json!({"edge": [point.x, point.y, point.z], "body": body})),
        Sel::Face { body, point, .. } if !body.is_empty() => Some(json!({"face": [point.x, point.y, point.z], "body": body})),
        _ => None,
    }
}

fn modelled_axis(app: &SolveApp, s: &Sel) -> Option<(Vec3, Vec3)> {
    if let Some(a) = crate::dialogs::picked_axis(app, s) {
        return Some(a);
    }
    let Sel::Edge { body, index, .. } = s else { return None };
    let st = app.session.model.state();
    let m = st.body(body)?.mesh();
    let e = m.edges.get(*index)?;
    let (a, b) = (*e.first()?, *e.last()?);
    let dir = (b - a).normalized()?;
    // Straight: every point on the chord.
    e.iter().all(|p| (*p - a).cross(dir).len() < 1e-6 * (1.0 + (b - a).len())).then_some((a, dir))
}

/// The axis an edited Rotate keeps while no other is picked (#17560): its direction and its
/// pivot as stored, the pivot's expressions included.
fn kept_axis<'a>(inputs: &[SelInput], extra: &'a serde_json::Map<String, Value>) -> Option<(&'a Value, &'a Value)> {
    if !crate::selection::items(inputs, 1).is_empty() || inputs.get(1).is_none_or(|i| !i.is_axis()) {
        return None;
    }
    Some((extra.get("axis")?, extra.get("origin")?))
}

/// [`kept_axis`] as a line in the world: a point on it and its direction.
fn kept_axis_line(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    let (axis, origin) = kept_axis(&d.inputs, &d.extra)?;
    let [ax, ay, az]: [f64; 3] = serde_json::from_value(axis.clone()).ok()?;
    let [ox, oy, oz]: [String; 3] = serde_json::from_value(origin.clone()).ok()?;
    Some((Vec3::new(len(app, &ox).ok()?, len(app, &oy).ok()?, len(app, &oz).ok()?), Vec3::new(ax, ay, az)))
}

/// What an edited turn keeping its own axis says: with another Pivot it no longer runs where it
/// was, nor follows its edge or face.
fn kept_axis_message(inputs: &[SelInput], extra: &serde_json::Map<String, Value>) -> Option<&'static str> {
    kept_axis(inputs, extra)?;
    Some(if pivot_changed(inputs, extra) {
        "dialog.move_kept_direction"
    } else if extra.contains_key("about") {
        "dialog.move_kept_edge"
    } else {
        "dialog.move_kept_axis"
    })
}

/// Under Rotate's Angle row, while an edited turn keeps its own axis: says so (#17560).
/// The parts welded to the bodies moved, which move with them as one (#24180, `solid.move`
/// takes them along), as a note naming them; none for a copy or where nothing is welded to them.
pub fn welded_note(host: &mut impl ToolBody, app: &SolveApp, d: &Dialog) {
    if app.session.doc.welds.is_empty() || copies(d) {
        return;
    }
    let world = crate::open_meshing::session_world(&app.session);
    let welded: Vec<String> =
        app.session.doc.welded_to(&bodies_of(app, d)).into_iter().filter(|(b, _)| world.body(b).is_some()).map(|(b, _)| b).collect();
    if !welded.is_empty() {
        let text = solidcraft_ui_text::format("dialog.move_welded", &[("parts", &welded.join(", "))]);
        render(host, [crate::tool_form::Field::hint("move_welded", &text)]);
    }
}

pub fn kept_axis_note(host: &mut impl ToolBody, inputs: &[SelInput], extra: &serde_json::Map<String, Value>) {
    if let Some(key) = kept_axis_message(inputs, extra) {
        let text = solidcraft_ui_text::tr_by_id(key);
        render(host, [crate::tool_form::Field::hint("kept_axis", text)]);
    }
}

/// Where the triad sits: the pivot carried by the move so far, on the bodies for an edited
/// move's kept turn (Free Move and Translate only). Constrained components hide locked handles
/// (or the entire triad when fully constrained) and align to their joint's axes.
pub fn triad(app: &SolveApp, d: &Dialog) -> Option<gizmo::Triad> {
    let Kind::Move { mode, x, y, z, .. } = &d.kind else { return None };
    if !matches!(*mode, FREE | TRANSLATE) || bodies_empty(d) {
        return None;
    }
    match constraint(app, d) {
        MoveConstraint::FullyConstrained { .. } | MoveConstraint::ComplexConstrained { .. } => None,
        MoveConstraint::SingleJoint(j) => {
            let axes = j.free_translate.map(|o| o.is_some());
            let rings = j.free_rotate.map(|o| o.is_some());
            let translate = axes.iter().any(|&b| b);
            let rotate = *mode == FREE && rings.iter().any(|&b| b);
            if !translate && !rotate {
                return None;
            }
            let clamp_t = |i: usize, text: &str| {
                j.free_translate[i]
                    .map(|idx| clamp_single_joint_delta(&j.base_values, &j.limits, j.as_b, idx, move_len(app, d, text).unwrap_or(0.0)))
                    .unwrap_or(0.0)
            };
            let dt = [clamp_t(0, x), clamp_t(1, y), clamp_t(2, z)];
            let world_t = j.frame[0] * dt[0] + j.frame[1] * dt[1] + j.frame[2] * dt[2];
            let base = if !translate {
                // Pure rotation: put the ring on the joint axis, level with the bodies' centre.
                let c = bodies_center(app, d).unwrap_or(j.pivot);
                let delta = c - j.pivot;
                let along = delta.x * j.frame[2].x + delta.y * j.frame[2].y + delta.z * j.frame[2].z;
                j.pivot + j.frame[2] * along
            } else {
                pivot(app, d).unwrap_or(j.pivot)
            };
            Some(gizmo::Triad { center: base + world_t, translate, rotate, frame: j.frame, axes, rings })
        }
        MoveConstraint::Free if coordinates::active(d) => coordinates::triad(app, d),
        // One arrow along the picked direction; none until it is picked.
        MoveConstraint::Free if along_picked(&d.kind, &d.inputs) => {
            let direction = picked_direction(app, d)?;
            let [side, across, _] = cad_geom::frame::z_frame(direction.into(), None).ok()?.map(Vec3::from);
            let offset = cad_geom::vector::scaled(direction.into(), move_len(app, d, x).unwrap_or(0.0));
            Some(gizmo::Triad {
                center: cad_geom::affine::translated_point(bodies_center(app, d)?.into(), offset).into(),
                translate: true,
                rotate: false,
                frame: [direction, side, across],
                axes: [true, false, false],
                rings: [false; 3],
            })
        }
        MoveConstraint::Free => {
            let t = Vec3::from([x, y, z].map(|v| move_len(app, d, v).unwrap_or(0.0)));
            let on_body = if kept_turn(d) { moved_centre(app, d) } else { None };
            let center = match on_body {
                Some(at) => at,
                None => pivot(app, d)? + t,
            };
            Some(gizmo::Triad::world(center, true, *mode == FREE))
        }
    }
}

/// Rotate's ring lies on the selected axis, level with the picked bodies' centre.
pub(crate) fn rotation_axis(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    if !matches!(d.kind, Kind::Move { mode: ROTATE, .. }) {
        return None;
    }
    let centre = bodies_center(app, d)?;
    let (origin, axis) = match items(d, 1).first() {
        Some(s) => axis_line(app, d, s)?,
        None => kept_axis_line(app, d)?,
    };
    let origin = rotate_pivot(app, d).ok().flatten().map_or(origin, |(p, _)| p);
    let axis = axis.normalized()?;
    Some((origin + axis * (centre - origin).dot(axis), axis))
}

/// Apply a triad drag to the dialog's values (added to the values when the drag began).
/// Which value the canvas box shows and types into, for the types that translate: X, Y or Z
/// (0 to 2), or the angle about X, Y or Z (3 to 5). Kept in `extra` as `value_field`; X at
/// first. Move/Copy of sketch geometry uses it too: X, Y, Z in a 3D sketch, and its Angle,
/// which turns about the sketch's normal (5).
pub fn value_field(d: &Dialog) -> usize {
    let fields = fields(d);
    let f = d.extra.get("value_field").and_then(Value::as_u64).map_or(0, |f| f as usize);
    if fields.contains(&f) { f } else { fields[0] }
}

/// The values the box can show, in Tab order (see [`value_field`]).
fn fields(d: &Dialog) -> &'static [usize] {
    match &d.kind {
        Kind::Move { mode: FREE, .. } => &[0, 1, 2, 3, 4, 5],
        k if along_picked(k, &d.inputs) => &[0],
        Kind::Move { mode: TRANSLATE | POINT_TO_POSITION, .. } => &[0, 1, 2],
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }) if crate::sketch_move_ui::enabled(&d.extra) => &[0, 1, 2, 3, 4, 5],
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { three_d: true, .. }) => &[0, 1, 2, 5],
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }) => &[0, 1, 5],
        _ => &[0],
    }
}

/// Which of the form's `editors` value fields, in the order they are drawn, holds the value a move's
/// box shows: its rows stand in the box's Tab order. None where a joint holds some of them, as those
/// take no text and are not counted, and for any other command.
pub(crate) fn value_editor(d: &Dialog, editors: usize) -> Option<usize> {
    let fields = fields(d);
    if fields.len() < 2 || editors < fields.len() {
        return None;
    }
    fields.iter().position(|f| *f == value_field(d))
}

/// Show the next (`step` 1) or previous (`step` -1) value in the box, round the type's values.
pub fn step_value_field(d: &mut Dialog, step: i64) {
    let fields = fields(d);
    let at = fields.iter().position(|f| *f == value_field(d)).unwrap_or(0) as i64;
    let next = fields[(at + step).rem_euclid(fields.len() as i64) as usize];
    d.extra.insert("value_field".into(), json!(next));
}

/// Show the value `handle` drives in the box: the distance along an arrow, the angle of a ring
/// (#4776). A plane square or the ball moves along two or three axes and leaves it as it is.
/// Whether the box now shows the handle's value.
pub fn show_handle_value(app: &SolveApp, d: &mut Dialog, handle: crate::gizmo::Handle) -> bool {
    let Some(field) = handle_value_field(app, d, handle) else { return false };
    d.extra.insert("value_field".into(), json!(field));
    true
}

/// The value `handle` drives on its own, as [`value_field`] numbers them, if the type has it: the
/// distance along an arrow, the angle of a ring. A plane square or the ball drives none.
pub fn handle_value_field(app: &SolveApp, d: &Dialog, handle: crate::gizmo::Handle) -> Option<usize> {
    let field = match handle {
        crate::gizmo::Handle::Axis(i) => coordinates::handle_axis(app, d, i.min(2))?,
        crate::gizmo::Handle::Ring(i) => 3 + coordinates::handle_axis(app, d, i.min(2))?,
        _ => return None,
    };
    fields(d).contains(&field).then_some(field)
}

/// A tool-local choice. Other manipulators and the next Move keep their normal steps.
/// A zero step asks the existing handle for continuous travel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Increments {
    Automatic,
    Continuous,
    Fixed { distance: f64, angle: f64 },
}

impl Increments {
    pub(crate) fn travel(self, automatic: f64) -> f64 {
        match self {
            Self::Automatic => automatic,
            Self::Continuous => 0.0,
            Self::Fixed { distance, .. } => distance,
        }
    }

    pub(crate) fn rotation(self) -> f64 {
        match self {
            Self::Automatic => 5f64.to_radians(),
            Self::Continuous => 0.0,
            Self::Fixed { angle, .. } => angle,
        }
    }
}

fn chosen_steps(d: &Dialog) -> usize {
    d.extra.get("move_steps").and_then(Value::as_u64).unwrap_or_default().min(2) as usize
}

/// Invalid text never reaches the snap calculation. A step also has to survive
/// the precision of the Move fields. The panel explains the temporary fallback.
fn read_steps(app: &SolveApp, d: &Dialog) -> Option<Increments> {
    let Kind::Move { mode, .. } = d.kind else { return Some(Increments::Automatic) };
    match chosen_steps(d) {
        1 => Some(Increments::Continuous),
        2 => {
            let distance = if mode == ROTATE { 1.0 } else { len(app, d.extra.get("move_step_distance")?.as_str()?).ok()? };
            let angle = if mode == TRANSLATE { 5f64.to_radians() } else { ang(app, d.extra.get("move_step_angle")?.as_str()?).ok()? };
            ((1e-9..=1e9).contains(&distance) && (0.0001f64.to_radians()..=std::f64::consts::TAU).contains(&angle))
                .then_some(Increments::Fixed { distance, angle })
        }
        _ => Some(Increments::Automatic),
    }
}

pub(crate) fn increments(app: &SolveApp, d: &Dialog) -> Increments {
    read_steps(app, d).unwrap_or(Increments::Automatic)
}

pub(crate) fn increment_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let Kind::Move { mode, .. } = d.kind else { return };
    if !matches!(mode, FREE | TRANSLATE | ROTATE) {
        return;
    }
    let current = chosen_steps(d);
    let mut choice = current;
    let options = [tr!("move.steps_auto"), tr!("move.steps_free"), tr!("move.steps_fixed")];
    render(host, [Field::choice("move_steps", tr!("move.drag_steps"), &mut choice, &options).with_help(tr!("move.steps_help"))]);
    if current != choice {
        d.extra.insert("move_steps".into(), json!(choice));
    }
    if choice != 2 {
        return;
    }
    for (id, label, default) in [
        ("move_step_distance", tr!("move.linear_step"), crate::length_input::default(&app.session.doc, "1")),
        ("move_step_angle", tr!("move.angular_step"), "5 deg".into()),
    ] {
        if (mode == ROTATE && id == "move_step_distance") || (mode == TRANSLATE && id == "move_step_angle") {
            continue;
        }
        let mut text = d.extra.get(id).and_then(Value::as_str).map(str::to_owned).unwrap_or(default);
        render(host, [Field::positive(id, label, &mut text, "")]);
        if d.extra.get(id).and_then(Value::as_str) != Some(&text) {
            d.extra.insert(id.into(), Value::String(text));
        }
    }
    if read_steps(app, d).is_none() {
        render(host, [Field::warning("move_step_error", tr!("move.steps_invalid"))]);
    }
}

pub fn drag(app: &SolveApp, d: &mut Dialog, g: Drag, grid_ctx: solidcraft_engine::view::GridDrawContext) {
    let move_constraint = constraint(app, d);
    if !move_constraint.allows_values() {
        return;
    }
    // With no start, this is the rest of a drag that began in a dialog since closed.
    if !g.started && !under_way(d) {
        return;
    }
    show_handle_value(app, d, g.handle);
    if coordinates::active(d) {
        coordinates::drag(app, d, g);
        return;
    }
    let snapshot = |d: &mut Dialog| {
        let Kind::Move { x, y, z, rx, ry, rz, .. } = &d.kind else { return };
        let v = [move_len(app, d, x), move_len(app, d, y), move_len(app, d, z), ang(app, rx), ang(app, ry), ang(app, rz)].map(|r| r.unwrap_or(0.0));
        d.extra.insert("drag0".into(), json!(v));
        d.extra.insert("drag0_fields".into(), json!([x, y, z]));
    };
    if g.started {
        snapshot(d);
        d.extra.remove("ring_set");
    }
    // Once a ring turns, not on the press: a click on a ring changes nothing.
    if let Change::Rotate { axis, angle } = g.change
        && angle != 0.0
        && !d.extra.contains_key("ring_set")
    {
        if matches!(move_constraint, MoveConstraint::Free) {
            turn_on_centre(app, d);
            settle_ring(app, d, axis);
        }
        d.extra.insert("ring_set".into(), json!(true));
        snapshot(d);
    }
    // Once the ring has turned, a drag back to where it started is a real zero.
    let turning = d.extra.contains_key("ring_set");
    let v0: [f64; 6] = d.extra.get("drag0").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let f0: Option<[String; 3]> = d.extra.get("drag0_fields").and_then(|v| serde_json::from_value(v.clone()).ok());
    let steps = increments(app, d);
    let angle_text = if steps == Increments::Automatic { deg } else { step_degrees };
    let along_direction = along_picked(&d.kind, &d.inputs).then(|| picked_direction(app, d));
    // The distance an arrow drag adds to; the picked direction's one distance is the first.
    let arrow_from = match g.handle {
        crate::gizmo::Handle::Axis(_) if along_direction.is_some() => Some(v0[0]),
        crate::gizmo::Handle::Axis(axis) => v0.get(axis).copied(),
        _ => None,
    };
    let fmt_drag = |mm: f64| {
        if steps != Increments::Automatic || crate::tool_modifiers::manipulator_free() {
            return crate::length_input::model(&app.session.doc, mm);
        }
        let step = crate::canvas::snap_step(app.cam.half_height(), grid_ctx);
        match arrow_from {
            Some(from) => crate::canvas::format_len_arrow_drag(&app.session.doc, from, mm, step, app.preferences.length_decimals),
            None => crate::canvas::format_len_triad_drag(&app.session.doc, mm, step, app.preferences.length_decimals),
        }
    };
    let Kind::Move { x, y, z, rx, ry, rz, .. } = &mut d.kind else { return };
    match (g.change, &move_constraint) {
        (Change::Translate(t), MoveConstraint::Free) if along_direction.is_some() => {
            let delta =
                along_direction.flatten().map_or(0.0, |direction| cad_geom::affine::distance_along(Vec3::ZERO.into(), direction.into(), t.into()));
            if delta != 0.0 {
                *x = fmt_drag(v0[0] + delta);
            } else if let Some([typed, ..]) = &f0 {
                x.clone_from(typed);
            }
        }
        (Change::Translate(t), MoveConstraint::SingleJoint(j)) => {
            let proj = |axis: Vec3| t.x * axis.x + t.y * axis.y + t.z * axis.z;
            for (i, (slot, free)) in [x, y, z].into_iter().zip(j.free_translate).enumerate() {
                let Some(idx) = free else { continue };
                let delta = proj(j.frame[i]);
                if !crate::canvas::handle_moves_axis(g.handle, i) || delta == 0.0 {
                    if let Some(orig) = f0.as_ref().map(|f| &f[i])
                        && slot != orig
                    {
                        slot.clone_from(orig);
                    }
                    continue;
                }
                let requested = v0[i] + delta;
                let clamped = clamp_single_joint_delta(&j.base_values, &j.limits, j.as_b, idx, requested);
                *slot = if clamped != requested { crate::length_input::model(&app.session.doc, clamped) } else { fmt_drag(clamped) };
            }
        }
        (Change::Rotate { axis, angle }, MoveConstraint::SingleJoint(j)) => {
            let i = axis.min(2);
            if let Some(idx) = j.free_rotate[i]
                && let Some(slot) = [rx, ry, rz].into_iter().nth(i)
                && turning
            {
                let d_val = clamp_single_joint_delta(&j.base_values, &j.limits, j.as_b, idx, gizmo::within_turn(v0[3 + i] + angle));
                *slot = angle_text(d_val);
            }
        }
        (Change::Translate(t), _) => {
            for (i, (slot, delta)) in [x, y, z].into_iter().zip([t.x, t.y, t.z]).enumerate() {
                if !crate::canvas::handle_moves_axis(g.handle, i) || delta == 0.0 {
                    if let Some(orig) = f0.as_ref().map(|f| &f[i])
                        && slot != orig
                    {
                        slot.clone_from(orig);
                    }
                } else {
                    *slot = fmt_drag(v0[i] + delta);
                }
            }
        }
        (Change::Rotate { axis, angle }, _) => {
            let i = axis.min(2);
            if let Some(slot) = [rx, ry, rz].into_iter().nth(i)
                && turning
            {
                *slot = angle_text(gizmo::within_turn(v0[3 + i] + angle));
            }
        }
    }
    if g.done {
        end_drag(d);
    }
}

/// End the triad drag in progress where it is: on its release, or when the handles are gone and
/// the release never comes.
pub(crate) fn end_drag(d: &mut Dialog) {
    coordinates::end_drag(d);
    for key in ["drag0", "drag0_fields", HANDLES_OFF, "ring_set"] {
        d.extra.remove(key);
    }
}

/// How far from the pivot a drag took hold of the handles (see [`handles`]).
const HANDLES_OFF: &str = "drag0_handles";

/// Keep the handles as far from the pivot as they are drawn, as long as the drag lasts.
pub(crate) fn hold_handles(app: &SolveApp, d: &mut Dialog, drawn: &gizmo::Triad) {
    if let Some(t) = triad(app, d) {
        let off = drawn.center - t.center;
        d.extra.insert(HANDLES_OFF.into(), json!([off.x, off.y, off.z]));
    }
}

/// The [`triad`] as it is drawn. Close up, the pivot can be far outside the view: the arrows then
/// show at the view's edge nearest to it, so the bodies can still be moved (#15113). The rings
/// stay away there: they turn about the pivot, which can't be seen.
pub(crate) fn handles(app: &SolveApp, d: &Dialog, proj: &crate::viewport::Proj) -> Option<gizmo::Triad> {
    let mut t = triad(app, d)?;
    let off = if d.extra.contains_key("drag0") {
        d.extra.get(HANDLES_OFF).and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map_or(Vec3::ZERO, Vec3::from)
    } else {
        let free = app.viewport.layout.as_ref().map(|l| l.drawable.intersect(proj.rect)).filter(|r| r.is_finite() && r.is_positive());
        gizmo::way_into_view(proj, t.center, free.unwrap_or(proj.rect))
    };
    if t.translate && off != Vec3::ZERO {
        t.center += off;
        t.rotate = false;
    }
    Some(t)
}

/// Before a ring's first turn: let its angle add, or start it over on the turns so far.
fn settle_ring(app: &SolveApp, d: &mut Dialog, ring: usize) {
    let Ok(a) = angles(app, d) else { return };
    match gizmo::ring_order(a, order(d), ring) {
        Some(o) => {
            d.extra.insert("order".into(), json!(o));
        }
        None => bake_turn(app, d),
    }
}

/// The Free Move angles (X, Y, Z) that make the same turn as a turn of `angle` about `axis`,
/// in the dialog's default order (Z applied last, then Y, then X: [`gizmo::ANGLE_ORDER`]),
/// so an edited move shows angles that re-make the turn the feature stored.
pub(crate) fn euler_from_axis_angle(axis: Vec3, angle: f64) -> (f64, f64, f64) {
    let axis = axis.normalized().unwrap_or(Vec3::Z);
    euler_from_rows(gizmo::rotation(axis, angle))
}

fn euler_from_rows(m: [[f64; 3]; 3]) -> (f64, f64, f64) {
    // R = Rz(rz) * Ry(ry) * Rx(rx): row 2 is (-sin ry, cos ry sin rx, cos ry cos rx).
    let ry = (-m[2][0]).clamp(-1.0, 1.0).det_asin();
    if m[2][1].abs() + m[2][2].abs() < 1e-9 {
        // Half a turn about X or Y: only rx + rz shows; keep rz at zero.
        ((-m[1][2]).det_atan2(m[1][1]), ry, 0.0)
    } else {
        (m[2][1].det_atan2(m[2][2]), ry, m[1][0].det_atan2(m[0][0]))
    }
}

/// Reopen a translation in Translate and a turn about an origin axis in Rotate.
/// Free Move keeps combined moves and world-axis turns through a user-set pivot.
pub fn for_feature(
    doc: &solidcraft_engine::doc::Document,
    d: &mut Dialog,
    feature: &solidcraft_engine::doc::FeatureKind,
    frame: &solidcraft_engine::doc::Mat,
    followed: Option<(Vec3, Vec<solidcraft_engine::doc::BodyName>)>,
) {
    let solidcraft_engine::doc::FeatureKind::Move {
        bodies,
        body_features,
        translate,
        rotate_axis,
        rotate_about,
        origin,
        angle,
        copy,
        carry,
        leave,
        follows_bodies,
        ..
    } = feature
    else {
        return;
    };
    let mut translate = translate.clone();
    let mut origin = origin.clone();
    let mut axis = rotate_axis.map(Vec3::from).unwrap_or(Vec3::Z);
    if !solidcraft_engine::doc::is_identity(frame) {
        solidcraft_engine::doc::map_vector_expr(frame, &mut translate);
        if angle.is_some() || origin.is_some() {
            let pivot = origin.get_or_insert_with(|| solidcraft_engine::doc::point_expr(Vec3::ZERO));
            solidcraft_engine::doc::map_point_expr(frame, pivot);
        }
        axis = solidcraft_engine::doc::apply_vector(frame, axis);
    }
    let world = [Vec3::X, Vec3::Y, Vec3::Z].iter().position(|w| axis.cross(*w).len() < 1e-9 && axis.dot(*w) > 0.0);
    // A turn about the bodies' own centre opens as a new one does, about where they are now; its
    // stored point is where they were. One whose angle cannot be shown keeps the stored values.
    let follows =
        follows_bodies.filter(|_| angle.as_ref().is_some_and(|a| world.is_some() || doc.eval(a, ValueKind::Angle).is_ok_and(f64::is_finite)));
    if follows.is_some() {
        origin = None;
    }
    // Rotate drops translation and leaves the origin's pivot fields blank. A parameter
    // could move either one away from zero later.
    let fixed_zero = |e: &solidcraft_engine::doc::Expr| {
        solidcraft_engine::doc::expr::references(e).is_empty() && doc.eval(e, ValueKind::Length).is_ok_and(|v| v.abs() < 1e-12)
    };
    let still = translate.iter().all(fixed_zero);
    let at_origin = origin.as_ref().is_none_or(|p| p.iter().all(fixed_zero));
    // The edge or face a turn was picked about (#17974), kept as saved. In a placed component the
    // dialog shows the pivot and axis in world space while the reference stays as saved: the
    // command finds it in the component's own frame, as it saved it.
    let about = rotate_about.as_ref().and_then(|g| serde_json::to_value(g).ok());
    // The point an edited turn goes through, for Pivot X, Y and Z.
    // A following turn has no stored point to show: it is the one it turns about now.
    let followed = followed.filter(|_| follows.is_some()).map(|(at, bodies)| (apply_point(frame, at), bodies));
    let saved_pivot = match &followed {
        Some((at, _)) => Some([at.x, at.y, at.z].map(|v| clean_length(doc, v))),
        None => origin.clone().filter(|_| angle.is_some() && about.is_none()).map(|o| o.map(String::from)),
    };
    // A move that only translates reopens in Translate, whichever type made it: the move keeps no
    // type, and Free Move would show the same values beside angles it doesn't have.
    let mode = if follows.is_some() {
        FREE
    } else if angle.is_some() && still && (world.is_none() || about.is_some() || at_origin) {
        ROTATE
    } else if angle.is_none() && origin.is_none() {
        TRANSLATE
    } else {
        FREE
    };
    let [x, y, z] = translate.map(String::from);
    let mut k = kind(mode, doc);
    if let (Some(a), Kind::Move { angle: ka, .. }) = (angle, &mut k)
        && mode == ROTATE
    {
        // Rotate keeps the angle as typed and the stored axis, pivot and reference until
        // another axis is picked (#17560). This includes the three origin axes (#41684).
        *ka = a.to_string();
        d.extra.insert("axis".into(), json!([axis.x, axis.y, axis.z]));
        d.extra.insert("origin".into(), json!(origin.unwrap_or_else(|| solidcraft_engine::doc::point_expr(Vec3::ZERO))));
        if let Some(about) = about {
            d.extra.insert("about".into(), about);
        }
    } else if let Kind::Move { x: kx, y: ky, z: kz, rx, ry, rz, .. } = &mut k {
        (*kx, *ky, *kz) = (x, y, z);
        if let Some(a) = angle {
            let dir = axis;
            match world {
                Some(0) => *rx = a.to_string(),
                Some(1) => *ry = a.to_string(),
                Some(_) => *rz = a.to_string(),
                None => match doc.eval(a, ValueKind::Angle) {
                    Ok(th) if th.is_finite() => {
                        let (ax, ay, az) = euler_from_axis_angle(dir, th);
                        (*rx, *ry, *rz) = (deg(ax), deg(ay), deg(az));
                    }
                    _ => {
                        d.extra.insert("axis".into(), json!([dir.x, dir.y, dir.z]));
                        d.extra.insert("angle".into(), json!(a));
                    }
                },
            }
        }
        if let Some(off) = follows {
            let off = solidcraft_engine::doc::apply_vector(frame, Vec3::from(off));
            d.extra.insert(FOLLOW_OFFSET.into(), json!(<[f64; 3]>::from(off)));
            if let Some((at, bodies)) = followed {
                let bodies: Vec<String> = bodies.iter().map(ToString::to_string).collect();
                d.extra.insert(FOLLOW_POINT.into(), json!((<[f64; 3]>::from(at), bodies)));
            }
        } else if angle.is_some() || origin.is_some() {
            let origin = origin.unwrap_or_else(|| solidcraft_engine::doc::point_expr(Vec3::ZERO));
            let pivot = origin.iter().map(|e| doc.eval_in_design_unit(e, ValueKind::Length)).collect::<Result<Vec<_>, _>>();
            if let Ok(pivot) = pivot {
                d.extra.insert("pivot".into(), json!(pivot));
            }
            d.extra.insert("origin".into(), json!(origin));
        }
    }
    d.kind = k;
    d.inputs = inputs(mode);
    if let Some(origin) = saved_pivot {
        show_saved_pivot(doc, d, origin, mode);
    }
    if let Some(inp) = d.inputs.first_mut() {
        inp.items = crate::dialogs::body_and_feature_sels(bodies, body_features);
    }
    if *copy {
        d.extra.insert("copy".into(), json!(true));
    }
    // The lists it was saved with, kept until the bodies or the option change.
    d.extra.insert("keep_axes".into(), json!(!carry.is_empty()));
    d.extra.insert(
        "saved_axes".into(),
        json!({
            "keep": !carry.is_empty(),
            "bodies": bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>(),
            "body_features": body_features.iter().map(|id| id.0).collect::<Vec<_>>(),
            "carry": carry,
            "leave": leave,
        }),
    );
}

/// A type switch folds the current step into a matrix even if earlier increments cancel.
/// Check the expressions before that loses their links, including zero-valued parameters.
fn parameter_after_zero(app: &SolveApp, d: &Dialog) -> bool {
    use solidcraft_engine::doc::expr;
    if !d.extra.contains_key("zeroed") {
        return false;
    }
    let Kind::Move { mode, x, y, z, rx, ry, rz, angle } = &d.kind else { return false };
    let linked = |s: &str| expr::definition(s).is_some() || !expr::references(s).is_empty();
    match *mode {
        FREE => [x, y, z, rx, ry, rz].into_iter().any(|s| linked(s)),
        TRANSLATE | POINT_TO_POSITION => [x, y, z].into_iter().any(|s| linked(s)),
        ROTATE => {
            // Only Rotate has pivot fields on a new move. A resolved pick wins as in rotate_pivot.
            let picked = sel_point(app, d, items(d, 2).first()).is_some();
            linked(angle) || (!picked && typed_pivot(&d.extra).iter().any(|s| linked(s)))
        }
        _ => false,
    }
}

/// Only a new Free Move has six relative offsets. Use the same step and transform as the
/// preview, without committing a command or rebuilding the selection (#41464).
fn numeric_increment(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    let Kind::Move { mode: FREE, x, y, z, rx, ry, rz, .. } = &d.kind else { return None };
    if bodies_empty(d) || ![x, y, z, rx, ry, rz].iter().all(|v| v.trim().is_empty() || solidcraft_engine::doc::expr::is_literal(v)) {
        return None;
    }
    let m = made(app, d)?;
    if is_identity(&m) {
        return None;
    }
    let total = chain(d).map_or(m, |c| mat_mul(&m, &c));
    total.iter().flatten().all(|v| v.is_finite()).then_some(total)
}

pub(crate) fn zero_fields_row(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog, constraint: &MoveConstraint) {
    if d.editing.is_some()
        || d.align_matches.is_some()
        || !matches!(d.kind, Kind::Move { mode: FREE, .. })
        || !matches!(constraint, MoveConstraint::Free)
        // with coordinates on the fields hold a place, not an offset: 0 would move the part there
        || coordinates::active(d)
    {
        return;
    }
    let total = numeric_increment(app, d);
    let mut clicked = false;
    host.show([Field::action("zero_fields", solidcraft_ui_text::tr_by_id("move.zero_fields"), total.is_some(), &mut clicked)
        .with_help(solidcraft_ui_text::tr_by_id("move.zero_fields_hint"))]);
    if clicked && let Some(total) = total {
        keep_increment(app, d, total);
        host.request_repaint();
    }
}

fn keep_increment(app: &SolveApp, d: &mut Dialog, total: Mat) {
    // The automatic centre follows the chain. A picked point can be in world coordinates
    // or already follow its body. Keep the displayed point exactly once in either case.
    let center = if items(d, 1).is_empty() {
        None
    } else {
        let Some(t) = triad(app, d) else { return };
        Some(t.center)
    };
    d.extra.insert("chain".into(), json!(total));
    d.extra.insert("zeroed".into(), json!(true));
    d.extra.remove("order");
    d.kind = kind(FREE, &app.session.doc);
    if let Some(point) = center
        && pivot(app, d) != Some(point)
        && let Some(input) = d.inputs.get_mut(1)
    {
        input.items = vec![Sel::Vertex { body: String::new(), point }];
    }
}

#[cfg(test)]
#[path = "dialogs_move_tests.rs"]
mod tests;
