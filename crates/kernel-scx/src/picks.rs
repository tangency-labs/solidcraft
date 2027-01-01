//! The faces, edges and corners a caller names by points: SolidCraft picks by a point near the thing,
//! and an operation finds it again on the body it is given, the first of its call.
//!
//! How near is near enough is solidcore's rule for each, so a pick saved on one kernel finds the same
//! thing on the other. A line that Split Face made keeps its two sides apart: a pick is not
//! widened over it, and it is no smooth join to pass over.

#![cfg_attr(not(test), expect(dead_code, reason = "for the operations that take picks"))]

use std::collections::BTreeSet;

use scx_bodyq::{BodyqError, BodyqRefusal, MAX_PICK_TOLERANCE, PickRule, PointPicks, Tie, pick_by_points, tight_body_box};
use scx_brep::{Brep, Document, EdgeId, Entity, EntityKind, FaceId, VertexId};
use scx_num::units::Length;
use scx_num::vector3d::Point3;
use scx_surface::same_surface;
use solidcraft_kernel_api::{BackendError, Place, PlaceOn, Vec3};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::frame::point;
use crate::refusal::{fault, sorted};

/// Faces that turn by less than this over an edge meet smoothly there: half a degree, radians.
pub(crate) const SMOOTH: f64 = std::f64::consts::PI / 360.0;

/// The edge nearest each of `points`, each edge once, in the order of the first point that picked
/// it. Of edges as near as each other, one where two faces meet at an angle goes before a seam or a
/// smooth join: at the end of a cylinder's seam the rim is meant.
///
/// # Errors
/// A point has no edge near it, or the work was cancelled.
pub(crate) fn edges(what: &str, body: &ScxBody, points: &[Vec3]) -> Result<Vec<EdgeId>, BackendError> {
    let mut seen = BTreeSet::new();
    let mut each = edge_of_each(what, body, points)?;
    each.retain(|&e| seen.insert(e));
    Ok(each)
}

/// [`edges`] point by point: the edge each of `points` picks, in their order, so that what the caller
/// gives with a point (its own radius, its setback) stays with that point's edge. Two points on one
/// edge give it twice.
///
/// # Errors
/// As [`edges`].
pub(crate) fn edge_of_each(what: &str, body: &ScxBody, points: &[Vec3]) -> Result<Vec<EdgeId>, BackendError> {
    let picked = pick(what, body, points, EntityKind::Edge, reach(what, body.brep())?, Some(SMOOTH))?;
    let edge = |i| if let Some(Entity::Edge(e)) = picked.entity_of(i) { Ok(e) } else { Err(fault(what, "a pick of an edge gave none")) };
    (0..points.len()).map(edge).collect()
}

/// The corner each of `points` picks, in their order: the nearest, as far off as an edge may be.
///
/// # Errors
/// A point has no corner near it, or the work was cancelled.
pub(crate) fn corner_of_each(what: &str, body: &ScxBody, points: &[Vec3]) -> Result<Vec<VertexId>, BackendError> {
    let picked = pick(what, body, points, EntityKind::Vertex, reach(what, body.brep())?, None)?;
    let corner = |i| if let Some(Entity::Vertex(v)) = picked.entity_of(i) { Ok(v) } else { Err(fault(what, "a pick of a corner gave none")) };
    (0..points.len()).map(corner).collect()
}

/// How far a pick may be from its edge or corner, mm.
fn reach(what: &str, body: &Brep) -> Result<f64, BackendError> {
    Ok(size(what, body)? * 0.05 + 1e-3)
}

/// The face nearest each of `points`, each face once, in the order of the first point that picked it.
///
/// # Errors
/// A point has no face near it, or the work was cancelled.
pub(crate) fn faces(what: &str, body: &ScxBody, points: &[Vec3]) -> Result<Vec<FaceId>, BackendError> {
    let reach = 2.0 * (size(what, body.brep())? * 1e-3 + 1e-6);
    let picked = pick(what, body, points, EntityKind::Face, reach, None)?;
    let face = |f| if let Entity::Face(f) = f { Ok(f) } else { Err(fault(what, format_args!("a pick of a face gave {f:?}"))) };
    picked.entities.into_iter().map(face).collect()
}

/// [`faces`], and after them every face joined to one of them on the same surface: both halves of a
/// hole's wall where one was picked. Not over a line a face was split along on purpose.
///
/// # Errors
/// As [`faces`].
pub(crate) fn whole_faces(what: &str, body: &ScxBody, points: &[Vec3]) -> Result<Vec<FaceId>, BackendError> {
    let mut chosen = faces(what, body, points)?;
    let doc = Document::default();
    let brep = body.brep();
    let over = with_cx(what, &doc, |cx| tight_body_box(brep, cx).map_err(|e| sorted(what, e.kind(), e)))?;
    let mut seen: BTreeSet<FaceId> = chosen.iter().copied().collect();
    let mut next = 0;
    while let Some(face) = chosen.get(next).and_then(|&f| brep.face(f)) {
        next += 1;
        for beside in
            face.uses().filter(|u| !body.split_lines().contains(&u.edge().id())).flat_map(|u| u.edge().fins().map(|fin| fin.face).collect::<Vec<_>>())
        {
            let Some(other) = brep.face(beside).filter(|_| !seen.contains(&beside)) else { continue };
            if same_surface(face.surface(), other.surface(), &over, doc.resolution()) {
                seen.insert(beside);
                chosen.push(beside);
            }
        }
    }
    Ok(chosen)
}

fn pick(what: &str, body: &ScxBody, points: &[Vec3], kind: EntityKind, reach: f64, smooth: Option<f64>) -> Result<PointPicks, BackendError> {
    if points.iter().any(|p| !p.is_finite()) {
        return Err(BackendError::Invalid(format!("scx {what}: a pick is no finite point")));
    }
    let at: Vec<Point3> = points.iter().map(|&p| point(p)).collect();
    let splits: Vec<EdgeId> = body.split_lines().iter().copied().collect();
    let rule = PickRule { tie: Tie::First, smooth, splits: &splits };
    let reach = Length::from_mm(reach.min(0.5 * MAX_PICK_TOLERANCE));
    with_cx(what, &Document::default(), |cx| {
        let mut budget = cx.budget();
        pick_by_points(body.brep(), &at, kind, reach, rule, &mut budget, cx.stop).map_err(|e| missed(what, &e, points))
    })
}

/// A pick that finds nothing says where it looked, in solidcore's words, which callers read, and as a
/// place on the call's first body.
fn missed(what: &str, e: &BodyqError, points: &[Vec3]) -> BackendError {
    if let BodyqError::Refused(BodyqRefusal::PickNone { kind, point }) = e
        && let Some(p) = points.get(*point)
    {
        let thing = match kind {
            EntityKind::Edge => "edge",
            EntityKind::Vertex => "corner",
            _ => "face",
        };
        let error = BackendError::Invalid(format!("no {thing} near the pick at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z));
        let at = Place { on: PlaceOn::Operand(0), point: Some(*p), edge: None, face: None };
        return BackendError::Located { error: Box::new(error), at: vec![at] };
    }
    sorted(what, e.kind(), e)
}

/// How large the body is: across its corners from end to end, or across all of it where they are in
/// one place (a ring has one).
fn size(what: &str, body: &Brep) -> Result<f64, BackendError> {
    let mut corners = body.vertices().map(|v| v.point());
    if let Some(first) = corners.next() {
        let grow = |(low, high): (Point3, Point3), p: Point3| {
            (Point3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z)), Point3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z)))
        };
        let (low, high) = corners.fold((first, first), grow);
        let across = (high - low).length();
        if across > 0.0 {
            return Ok(across);
        }
    }
    let all = with_cx(what, &Document::default(), |cx| tight_body_box(body, cx).map_err(|e| sorted(what, e.kind(), e)))?;
    Ok((all.max() - all.min()).length())
}
