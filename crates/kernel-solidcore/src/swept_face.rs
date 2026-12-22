//! A flat face moved along its normal through other faces of its body (#36367).
//!
//! The kernel's local operation moves the face and extends or trims the faces beside it to meet
//! it. It looks at no other face, so a pocket's floor moved out through the underside of a block
//! leaves a pocket that hangs below the block, and a floor moved past a bore leaves the bore
//! whole inside the pocket. The volume then counts all the space the face swept as material taken
//! away (or added), though part of it was none. [`trimmed`] finds that, and makes the body with a
//! boolean of the swept space instead, which every other face of the body trims.

use std::collections::BTreeSet;

use solidcore_record::{Plane, Vec3};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::{EdgeOrigin, FaceOrigin, faces_of};
use crate::{BoolOp, KernelError, PointClass, Result};

/// How closely two volumes agree, as a share of the swept space's and of the body's.
const SWEPT_SHARE: f64 = 1e-7;
const BODY_SHARE: f64 = 1e-11;
/// The least cosine between the normals of two planes that lie on each other.
const SAME_WAY: f64 = 1.0 - 1e-12;

/// Whether the caller's stop flag is set: an error of a step then is the stop, not an answer.
fn stopped() -> bool {
    solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// `None` for an error that is no stop: the caller keeps the kernel's own result.
fn unless_stopped<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(t) => Ok(Some(t)),
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The body that `moved` should be, `None` where `moved` is right as it is: [`trimmed`] for a flat
/// face that is not turned (`along`, how far it moved along its outward normal), and for one it
/// cannot tell, or a turned one, `moved` as long as the face came to lie where it can.
///
/// # Errors
/// The face ran through another face of `body` and the space it swept cannot be trimmed, or a
/// stop.
pub(crate) fn settled(op: &str, body: &Body, face: usize, along: Option<f64>, moved: &Body) -> Result<Option<Body>> {
    let Some(plane) = body.planar_face(face) else { return Ok(None) };
    if !meets_another(body, face, moved) {
        return Ok(None);
    }
    if let Some(along) = along {
        match trimmed(op, body, face, &plane, along, moved)? {
            Swept::Right => return Ok(None),
            Swept::Trimmed(body) => return Ok(Some(*body)),
            Swept::Untold => {}
        }
    }
    if ran_through(body, face, &plane, moved)? {
        return Err(KernelError::Invalid(format!("{op}: the face would pass through another face of the body; try a smaller distance or angle")));
    }
    Ok(None)
}

/// What [`trimmed`] finds.
enum Swept {
    /// The kernel's result is the body the move means.
    Right,
    /// It is not: this is.
    Trimmed(Box<Body>),
    /// The space the face swept is not the face's own shape carried along, or a step failed.
    Untold,
}

/// The body that `moved` should be, where `moved` is `body` with its flat face `face` moved by
/// `along` its outward normal and the face ran through, or onto, faces of `body` it is not
/// beside. Untold where the face's neighbours do not run square to it (a drafted pocket).
///
/// # Errors
/// The move cuts the body into more pieces than it had, or a stop.
fn trimmed(op: &str, body: &Body, face: usize, plane: &Plane, along: f64, moved: &Body) -> Result<Swept> {
    let Some(sheet) = unless_stopped(crate::surfaces::face_sheet(body, face))? else { return Ok(Swept::Untold) };
    let Some(swept) = unless_stopped(crate::offset_backend::thicken(&sheet, along, false))? else { return Ok(Swept::Untold) };
    let (Some(before), Some(space), Some(after)) =
        (unless_stopped(body.measured_volume())?, unless_stopped(swept.measured_volume())?, unless_stopped(moved.measured_volume())?)
    else {
        return Ok(Swept::Untold);
    };
    let same = |a: f64, b: f64| (a - b).abs() <= SWEPT_SHARE * space + BODY_SHARE * before;
    if !same(after, before + space.copysign(along)) {
        return Ok(Swept::Untold);
    }
    let how = if along < 0.0 { BoolOp::Cut } else { BoolOp::Union };
    let Some(Some(made)) = unless_stopped(crate::boolean(body, &swept, how))? else { return Ok(Swept::Untold) };
    let Some(volume) = unless_stopped(made.measured_volume())? else { return Ok(Swept::Untold) };
    if same(volume, after) && !lands_on_another(body, face, &plane.offset(along)) {
        return Ok(Swept::Right);
    }
    if made.material_region_count() > body.material_region_count() {
        return Err(KernelError::Invalid(format!("{op}: the face would cut the body into separate pieces; try a smaller distance")));
    }
    let named = crate::delete_face::on_neighbours(body, made, |g| source(body, face, &sheet, &swept, g))?;
    let Some(named) = named else { return Ok(Swept::Untold) };
    let history = named.history().cloned();
    Ok(Swept::Trimmed(Box::new(crate::offset_backend::moved_faces(named, history, body, &[face]))))
}

/// The faces of `moved` that the history says are pieces of `face`.
fn pieces(moved: &Body, face: usize) -> Vec<usize> {
    let Some(history) = moved.history() else { return Vec::new() };
    let is_face = |o: &FaceOrigin| matches!(o, FaceOrigin::Face { operand: 0, face: f } if *f == face);
    history.faces.iter().enumerate().filter(|(_, f)| f.origins.iter().any(is_face)).map(|(i, _)| i).collect()
}

/// Whether the box from `face` to where it moved meets the box of a face of `body` that is not
/// beside it. A body whose faces have no boxes is taken to.
fn meets_another(body: &Body, face: usize, moved: &Body) -> bool {
    let (Some(boxes), Some(after)) = (body.face_boxes(), moved.face_boxes()) else { return true };
    let Some(at) = boxes.get(face) else { return true };
    let mut swept = *at;
    for to in pieces(moved, face).into_iter().filter_map(|f| after.get(f)) {
        swept.add(to.min);
        swept.add(to.max);
    }
    let beside: BTreeSet<usize> = body.record().edges.iter().map(faces_of).filter(|f| f.contains(&face)).flatten().collect();
    let tol = body.tolerance();
    let apart = |b: &Aabb3| {
        [(b.min.x, b.max.x, swept.min.x, swept.max.x), (b.min.y, b.max.y, swept.min.y, swept.max.y), (b.min.z, b.max.z, swept.min.z, swept.max.z)]
            .iter()
            .any(|&(lo, hi, from, to)| lo > to + tol || from > hi + tol)
    };
    boxes.iter().enumerate().any(|(f, b)| f != face && !beside.contains(&f) && !apart(b))
}

/// Whether the moved face came to lie where it cannot. Where it moved into the body it takes
/// material away, so all of it lies in the body it was cut from; where it moved out it adds
/// material, so none of it lies inside. Asked at each corner, each edge's middle and a point
/// inside the face; a point within reach of the body's own faces counts as on them.
fn ran_through(body: &Body, face: usize, plane: &Plane, moved: &Body) -> Result<bool> {
    let reach = 10.0 * body.tolerance().max(moved.tolerance());
    let record = moved.record();
    let mut points = Vec::new();
    for f in pieces(moved, face) {
        points.extend(unless_stopped(moved.point_inside_face(f))?);
        for (i, edge) in record.edges.iter().enumerate().filter(|(_, e)| faces_of(e).contains(&f)) {
            points.extend(unless_stopped(crate::curvature_comb::edge_middle(moved, i))?.flatten());
            points.extend(edge.vertices.iter().filter_map(|&v| record.vertices.get(v as usize)).map(|v| Vec3::from(v.point)));
        }
    }
    for p in points {
        let out = plane.height(p);
        let wrong = if out > reach {
            PointClass::Inside
        } else if out < -reach {
            PointClass::Outside
        } else {
            continue;
        };
        if unless_stopped(body.classify_point(p))? == Some(wrong) && unless_stopped(body.face_within(p, reach))? == Some(None) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a flat face of `body` that faces the other way lies on the plane `face` moved to: a
/// pocket's floor that comes to lie on the underside leaves no material between the two.
fn lands_on_another(body: &Body, face: usize, moved_to: &Plane) -> bool {
    let facing = moved_to.flipped(false);
    let tol = body.tolerance();
    (0..body.face_count())
        .filter(|&f| f != face)
        .filter_map(|f| body.planar_face(f))
        .any(|p| facing.matches_oriented_face(p.origin, p.normal(), SAME_WAY, tol))
}

/// The face of `body` that face `g` of the swept space is a piece of: the moved face itself, or
/// the face beside it that the space's side runs on.
fn source(body: &Body, face: usize, sheet: &Body, swept: &Body, g: usize) -> Option<usize> {
    let origins = &swept.history()?.faces.get(g)?.origins;
    if origins.iter().any(|o| matches!(o, FaceOrigin::Offset { .. } | FaceOrigin::Face { .. })) {
        return Some(face);
    }
    let edge = origins.iter().find_map(|o| if let FaceOrigin::Edge { edge, .. } = o { Some(*edge) } else { None })?;
    let from =
        sheet.history()?.edges.get(edge)?.origins.iter().find_map(|o| if let EdgeOrigin::Edge { edge, .. } = o { Some(*edge) } else { None })?;
    faces_of(body.record().edges.get(from)?).into_iter().find(|&f| f != face)
}
