//! The arrow of a feature with one size that grows a wall (#41260): Shell's Thickness, Dome's
//! Height and Bounding Solid's Margin. It is the arrow every tool has for its main value
//! (`sc_manipulator`, with its value box); this only says where it stands and which way the size
//! grows, for a new feature and in Edit Feature alike:
//!
//! - Shell: at the rim of the opening, across the wall: inwards, outwards, or both ways from the
//!   old face, as Direction says. With no face opened, or a curved one picked first, on the
//!   largest flat face that stays.
//! - Dome: from the middle of the picked face, the way the dome rises.
//! - Bounding Solid: on the middle of the top of the box, outwards.
//!
//! All of it is read from the model before the feature, which Edit Feature shows too, never from
//! the camera: the arrow stays where it is while the view turns. One that points at the viewer
//! has nothing to pull along and is not drawn, and a formula, which a pull would replace, has
//! only its value box ([`crate::dialog_pulled_parameter`]).

use std::sync::{Arc, Weak};

use cad_values::Vec3;
use egui::Pos2;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{ModelBody, ModelState, apply_point, apply_vector};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::topology::TopoLoop;

use super::Wall;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::place_gizmo::primitive::sizes::Range;
use crate::viewport::Proj;

/// Where an arrow stands and the way it points.
type Stand = (Vec3, Vec3);

/// Whether the dialog's arrow is placed here.
pub(super) fn owns(kind: &Kind) -> bool {
    matches!(kind, Kind::Shell { .. } | Kind::Dome { .. } | Kind::Stock { .. })
}

/// Whether the wall grows to both sides of the arrow's base, half its thickness to each.
pub(super) fn both_ways(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Shell { .. }) && direction(d) == "both"
}

/// Which side of the old face a shell's wall is on, as the window's Direction row keeps it.
fn direction(d: &Dialog) -> &str {
    d.extra.get("direction").and_then(serde_json::Value::as_str).unwrap_or("inside")
}

/// Bounding Solid's arrow stands on the side of the box the margin moves, and a tight box is a
/// margin of 0, so its arrow is as long at any margin. The other sizes are what their arrow
/// spans.
pub(super) fn wall(kind: &Kind) -> Option<Wall> {
    matches!(kind, Kind::Stock { .. }).then_some(Wall { share: 1.0, range: Range::FROM_ZERO, runs: false, handle: "arrow" })
}

/// The base of the dialog's arrow and the way a growing value points: `None` for the direction
/// where only the value box stands, `None` for both where the dialog has no place in the model.
pub(super) fn anchor(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Option<Vec3>)> {
    let (stand, text) = match &d.kind {
        Kind::Shell { thickness } => (shell(app, d), thickness),
        Kind::Dome { height, reverse, .. } => (dome(app, d).map(|(at, n)| (at, if *reverse { -n } else { n })), height),
        Kind::Stock { margin } => (bounding_solid(app, d), margin),
        _ => return None,
    };
    let Some((at, dir)) = stand else { return picked_point(app, d).map(|at| (at, None)) };
    let pulls = !crate::dialogs::keeps_side_margins(d) && crate::dialog_pulled_parameter::may_pull(&app.session.doc, text);
    Some((at, pulls.then_some(dir)))
}

/// Whether an arrow from `base` (on screen `bs`) along `dir`, drawn at `scale`, can be pulled in this
/// view.
pub(super) fn faces_view(proj: &Proj, half_height: f64, base: Vec3, bs: Pos2, dir: Vec3, scale: f32) -> bool {
    let tip = proj.to_screen(base + dir * super::px_length(proj, half_height, super::ARROW_SHORTEST * scale));
    tip.is_some_and(|tip| (tip - bs).length() >= super::size_arrows::SHORTEST)
}

/// Whether the dot that marks the old face at `base` fits beside the head of an arrow that ends at
/// `tip`, drawn at `scale`: on a thin wall it would lie on the head and hide which way the arrow
/// points.
pub(super) fn shows_dot(base: Pos2, tip: Pos2, scale: f32) -> bool {
    /// The head's length at the arrows' usual size, and the dot's radius (logical points).
    const HEAD: f32 = 11.0;
    const DOT: f32 = 4.0;
    (tip - base).length() >= HEAD * scale + DOT
}

/// The dialog's arrow `arrow` has just been drawn and dragged, its value `before` that: Esc takes
/// the pull back while it lasts, and the pull of a parameter's name goes to the parameter.
pub(super) fn pulled(ctx: &egui::Context, doc: &solidcraft_engine::doc::Document, d: &mut Dialog, arrow: egui::Id, before: &str) {
    let moved = ctx.data(|m| m.get_temp::<bool>(arrow.with("stem moved"))).unwrap_or(false);
    if moved && !d.drag_undo.rests() && crate::motion::primary_dragging(ctx, arrow) {
        d.drag_undo.pulls();
    }
    crate::dialog_pulled_parameter::pulled(doc, d, before);
}

/// Where the value box of a dialog without an arrow stands: at the first pick.
fn picked_point(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    match d.inputs.first()?.items.first()? {
        Sel::Face { point, .. } => Some(*point),
        Sel::Body { name } => Some(crate::open_meshing::session_world(&app.session).body(name)?.mesh_bounds().center()),
        Sel::Feature { id } => Some(crate::viewport::feature_bounds(app, *id)?.center()),
        _ => None,
    }
}

/// The middle of the face the dome stands on, and the way out of the part.
fn dome(app: &SolveApp, d: &Dialog) -> Option<Stand> {
    let Sel::Face { body, index, .. } = d.inputs.first()?.items.first()? else { return None };
    let (_, normal) = crate::dialogs::planar_face(&app.session, body, *index)?;
    let middle = super::face_middle(&crate::open_meshing::session_world(&app.session), body, *index)?;
    Some((middle, normal))
}

/// The middle of the top of the box round the bodies, at no margin. The box is made in the frame
/// of its component, round the bodies' display meshes, as the feature makes it.
fn bounding_solid(app: &SolveApp, d: &Dialog) -> Option<Stand> {
    // The box round a component's contents is not one round bodies.
    if d.extra.contains_key("component") {
        return None;
    }
    let s = &app.session;
    let picks = d.inputs.first().map(|input| input.items.as_slice()).unwrap_or_default();
    let world = crate::open_meshing::session_world(s);
    let picked = crate::dialogs::resolve_sel_body_names(&s.doc, &world, picks);
    let names: Vec<&str> = picked.iter().filter_map(|name| Some(world.body(name)?.definition_name())).collect();
    if names.is_empty() && !picks.is_empty() {
        return None;
    }
    let model = s.model.state();
    let bodies = model.bodies.iter().filter(|b| picks.is_empty() || names.contains(&b.name.as_str()));
    // A body whose mesh cannot be made keeps no box, and the feature leaves it out.
    let boxes = bodies.map(|b| (b.mesh_bounds(), b)).filter(|(_, b)| b.mesh_bounds_made());
    let bounds = boxes.fold(solidcraft_engine::geom::Aabb3::EMPTY, |all, (bounds, _)| all.union(&bounds));
    if bounds.is_empty() {
        return None;
    }
    let top = Vec3 { z: bounds.max.z, ..bounds.center() };
    let component = d.editing.and_then(|(id, _)| s.doc.feature(id)).map_or(s.active_component, |f| f.component);
    if component == 0 || !solidcraft_engine::frames::placed(s) {
        return Some((top, Vec3::Z));
    }
    let frame = crate::dialogs::feature_frame(s, component);
    Some((apply_point(&frame, top), apply_vector(&frame, Vec3::Z)))
}

/// Where the wall a shell makes can be seen, and the way it grows.
fn shell(app: &SolveApp, d: &Dialog) -> Option<Stand> {
    let world = crate::open_meshing::session_world(&app.session);
    let (at, out) = kept_shell_wall(app, d, &world)?;
    Some((at, if direction(d) == "inside" { -out } else { out }))
}

/// A shell's wall, kept for the frames that draw the same picks on the same model again.
struct KeptWall {
    model: Weak<ModelState>,
    picks: Vec<Sel>,
    opened: Vec<Sel>,
    wall: Option<Stand>,
}

thread_local! {
    static SHELL_WALL: std::cell::RefCell<Option<KeptWall>> = const { std::cell::RefCell::new(None) };
}

/// [`shell_wall`] of the dialog's picks. The faces it opens are the picked ones, with the ones
/// Tangent Chain adds.
fn kept_shell_wall(app: &SolveApp, d: &Dialog, world: &Arc<ModelState>) -> Option<Stand> {
    let picks = &d.inputs.first()?.items;
    let chain = d.shell_faces(&app.session);
    let opened = chain.as_deref().unwrap_or(picks);
    let known = SHELL_WALL.with(|kept| {
        let kept = kept.borrow();
        let same =
            kept.as_ref().filter(|k| k.model.upgrade().is_some_and(|model| Arc::ptr_eq(&model, world)) && k.picks == *picks && k.opened == opened);
        same.map(|k| k.wall)
    });
    if let Some(wall) = known {
        return wall;
    }
    let wall = shell_wall(app, world, picks, opened);
    SHELL_WALL.with(|kept| {
        *kept.borrow_mut() = Some(KeptWall { model: Arc::downgrade(world), picks: picks.clone(), opened: opened.to_vec(), wall });
    });
    wall
}

/// A point on the old face the wall grows from, and the way out of the part there: at the rim of
/// the first face picked, or on the largest flat face that stays.
fn shell_wall(app: &SolveApp, world: &ModelState, picks: &[Sel], opened: &[Sel]) -> Option<Stand> {
    let first = picks.iter().find(|pick| matches!(pick, Sel::Face { .. })).or(picks.first())?;
    let (Sel::Face { body: name, .. } | Sel::Body { name }) = first else { return None };
    let body = world.body(name)?;
    if body.body.is_mesh() {
        return None;
    }
    let opened: Vec<usize> = opened
        .iter()
        .filter_map(|face| match face {
            Sel::Face { body, index, .. } if body == name => Some(*index),
            _ => None,
        })
        .collect();
    let at_rim = match first {
        Sel::Face { index, point, .. } => {
            crate::dialogs::planar_face(&app.session, name, *index).and_then(|(_, normal)| rim(body, *index, *point, normal, &opened))
        }
        _ => None,
    };
    at_rim.or_else(|| largest_flat_face(body, &opened))
}

/// How nearly (cosine) a face may run on from the opening before its wall has no width there.
const RUNS_ON: f64 = 0.999;

/// The middle of the opening's edge nearest the point picked (`at`), and the way out of the part
/// on the face that stays there.
fn rim(body: &ModelBody, face: usize, at: Vec3, normal: Vec3, opened: &[usize]) -> Option<Stand> {
    let query = solidcraft_kernel::query::Query::of(&body.body);
    let sag = (body.body.size() * 1e-3).max(1e-4);
    let mut nearest: Option<(f64, Stand)> = None;
    for round in query.face_loops(face)? {
        let TopoLoop::Edges(edges) = round else { continue };
        for (edge, _) in edges {
            let edge = edge as usize;
            // A seam has the opening on both sides, and an edge between two opened faces no wall.
            let Some(stays) = query.edge_faces(edge).into_iter().find(|f| *f != face && !opened.contains(f)) else { continue };
            let Some(far) = query.edge_distance(edge, at, sag) else { continue };
            if nearest.is_some_and(|(least, _)| far >= least) {
                continue;
            }
            let Some(middle) = edge_middle(&query, edge, sag) else { continue };
            let Ok(Some(out)) = body.body.face_normal_at(stays, middle) else { continue };
            if solidcraft_kernel::direction_cosine(out.into(), normal.into()).is_none_or(|cos| cos.abs() > RUNS_ON) {
                continue;
            }
            nearest = Some((far, (middle, out)));
        }
    }
    nearest.map(|(_, stand)| stand)
}

/// The point halfway along edge `edge`'s curve.
fn edge_middle(query: &solidcraft_kernel::query::Query<'_>, edge: usize, sag: f64) -> Option<Vec3> {
    let on_curve = query.edge_interval(edge).and_then(|[start, end]| query.edge_at(edge, start + (end - start) * 0.5));
    if let Some((point, _)) = on_curve {
        return Some(point);
    }
    let points = query.edge_points(edge, sag)?;
    points.get(points.len() / 2).map(|(_, point)| *point)
}

/// The middle of the largest flat face not opened, and the way out of the part there. Of faces as
/// large as each other the one that looks up most is taken, as the one a user sees first.
fn largest_flat_face(body: &ModelBody, opened: &[usize]) -> Option<Stand> {
    let mut largest: Option<(f64, usize, Vec3, Vec3)> = None;
    for face in (0..body.body.face_count()).filter(|face| !opened.contains(face)) {
        let Some(normal) = body.body.planar_face(face).map(|plane| plane.normal()) else { continue };
        let Ok(Some((area, middle))) = body.body.face_centroid(face) else { continue };
        let better = largest.is_none_or(|(most, _, _, up)| {
            let same = (area - most).abs() <= most * 1e-6;
            if same { normal.z > up.z + 1e-6 } else { area > most }
        });
        if better {
            largest = Some((area, face, middle, normal));
        }
    }
    let (_, face, middle, normal) = largest?;
    let on_face = body.body.point_lies_on_face(face, middle, (body.body.size() * 1e-9).max(1e-9)).ok().flatten();
    // The middle of a face with a hole, or one bent round a corner, can lie off it.
    let at = on_face.or_else(|| body.body.point_inside_face(face).ok())?;
    Some((at, normal))
}
