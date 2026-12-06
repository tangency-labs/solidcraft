//! The solid wall around a round hole, and the line helpers a fastener check asks of a hole's
//! axis: how far a hole's walls lie from the rest of the body's boundary (a fastener's edge
//! distance), and whether a part is coaxial with, or seated behind, a fastener's axis.
//!
//! The body gives this module what only its own faces can tell ([`HoleBody`]: each face's
//! cylinder or cone about an axis, a plane's normal, the nearest points between sets of faces,
//! a point's distance to a face, a face's outward normal, whether a point lies outside the
//! body); every decision and every number worked out from them is here.
//!
//! The hole is the internal cylinders and cones about one axis that run on from one another (a
//! bore, its countersink or counterbore, a drill point). The wall is measured from them to every
//! other face of the body except the planes square to the axis (the faces a through hole starts
//! and ends on, a counterbore's floor, the floor under a blind hole): it is the wall around the
//! hole, not the floor under a blind hole. The nearest other face is the outer boundary or
//! another hole. Every other face is measured, so a hole that breaks out of a side, or into a
//! cross hole, has a wall of 0, as has a hole entering a curved face about its own axis, met
//! along a circle (a dome, an external cone, a torus on the axis).
//!
//! A nearest pair is a wall only with material between its ends. The face's outward normal at
//! the far point must face away from the hole, and the point a little past it (1e-3 mm, at least
//! 1e-4 of the body's size, on from the hole) must be outside the body. A wall rising beside the
//! hole, a rib, a boss, the concave foot where one meets the plate (the plate runs on under it:
//! that point is on the boundary) cross open air, so that face is dropped and the wall measured
//! again, unless the distance is 0. A pair that cannot be told stands.
//!
//! Tolerances: a hole's axis is the fastener's when its direction agrees within 1e-6 (unit
//! vectors, about 1e-6 rad) and it lies within 1e-5 of the body's size (at least 1e-5 mm) of the
//! fastener's line; pieces of a hole join when they meet within 1e-4 of the body's size.
//!
//! Not upstream: SolidCraft's fastener checks (tangency-labs/solidcraft#24216, MIT OR
//! Apache-2.0), moved here from the application's kernel adapter.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeSet;

use super::vec::{v3, VecExt};
use crate::math::Vec3;

/// Most faces looked through to name the face the wall ends on.
pub const MAX_NAMED: usize = 2000;

/// Most faces dropped, one by one, for facing the hole instead of away from it.
pub const MAX_ROUNDS: usize = 64;

/// A hole's axis is a fastener's when the unit directions agree within this.
const AXIS_AGREES: f64 = 1e-6;
/// A hole's piece lies about the fastener's line within this fraction of the body's size.
const OFF_AXIS: f64 = 1e-5;
/// Pieces of a hole join when they meet within this fraction of the body's size.
const JOIN: f64 = 1e-4;
/// A plane is square to the axis within this (a STEP plane is a little imprecise).
const SQUARE: f64 = 1e-4;
/// The face the wall ends on is named when the far point is this near it, as a fraction of the
/// body's size.
const ON_FACE: f64 = 1e-7;
/// A wall nearer than this fraction of the body's size is a touch, never dropped.
const TOUCH: f64 = 1e-6;
/// How far past the far point the open-air probe goes, at least, in mm.
const PAST_MIN: f64 = 1e-3;
/// How far past the far point the open-air probe goes, at least, as a fraction of the body's size.
const PAST_FRACTION: f64 = 1e-4;

// ---- the line helpers ----------------------------------------------------------------------

/// Whether `direction` is `axis` or its opposite, each a unit vector, within `tol`.
#[must_use]
pub fn parallel(direction: [f64; 3], axis: [f64; 3], tol: f64) -> bool {
    let (direction, axis) = (v3(direction), v3(axis));
    (direction - axis).len() < tol || (direction + axis).len() < tol
}

/// How far `point` stands from `origin` along `axis`: the dot product of `point - origin` with
/// `axis`, which is the distance for a unit `axis`; negative behind `origin`.
#[must_use]
pub fn distance_along(origin: [f64; 3], axis: [f64; 3], point: [f64; 3]) -> f64 {
    v3(point).distance_along(v3(origin), v3(axis))
}

/// Whether `point` lies within `tol` mm of the line through `origin` along the unit `axis`.
#[must_use]
pub fn on_line(origin: [f64; 3], axis: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    let (origin, axis, point) = (v3(origin), v3(axis), v3(point));
    let along = point.distance_along(origin, axis);
    (point - origin - axis * along).len() < tol
}

/// Whether a part seated at `point`, its own axis `direction`, is coaxial with the line through
/// `origin` along `axis`: `direction` is `axis` either way round within `axis_tol`
/// ([`parallel`]) and `point` is within `line_tol` mm of the line ([`on_line`]).
#[must_use]
pub fn coaxial(
    origin: [f64; 3],
    axis: [f64; 3],
    point: [f64; 3],
    direction: [f64; 3],
    axis_tol: f64,
    line_tol: f64,
) -> bool {
    parallel(direction, axis, axis_tol) && on_line(origin, axis, point, line_tol)
}

/// Whether `point` is at or behind `origin` along `axis`, to within `tol` mm: not in front of
/// it, the way the tool along `axis` goes.
#[must_use]
pub fn behind(origin: [f64; 3], axis: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    distance_along(origin, axis, point) <= tol
}

// ---- the body the wall is measured in -------------------------------------------------------

/// One face of a body read as a piece of a round hole: a cylinder, or a cone, about an axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// A point on the face's axis.
    pub axis_point: [f64; 3],
    /// The face's unit axis.
    pub axis: [f64; 3],
    /// The radius (a cone's larger end).
    pub radius: f64,
    /// Where the face starts along its axis, from `axis_point`.
    pub start: f64,
    /// Where the face ends along its axis, from `axis_point`.
    pub end: f64,
    /// Whether the material lies outside the face (it is a hole, not a post).
    pub internal: bool,
    /// A cylinder (a cone is `false`).
    pub cylinder: bool,
}

/// The closest points between the hole's faces and the body's other faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near {
    /// The distance, in mm.
    pub distance: f64,
    /// On the hole's faces.
    pub from: [f64; 3],
    /// On the other faces.
    pub to: [f64; 3],
}

/// What a body tells of itself for [`hole_ligament`]: the faces' shapes and the exact distances.
/// Faces are indices in the body's face order.
pub trait HoleBody {
    /// Why a measurement failed.
    type Error;

    /// How many faces the body has.
    fn face_count(&self) -> usize;

    /// The face as a cylinder or cone about an axis, bounded by circular rims square to it;
    /// `None` for any other face.
    fn piece(&self, face: usize) -> Option<Piece>;

    /// The face's unit normal when it lies on a plane.
    fn plane_normal(&self, face: usize) -> Option<[f64; 3]>;

    /// The closest points between the `hole` faces and the `others`, on the exact faces; `None`
    /// when there are none to give.
    ///
    /// # Errors
    /// When the body cannot give the distance.
    fn closest(&self, hole: &[usize], others: &[usize]) -> Result<Option<Near>, Self::Error>;

    /// How far `at` is from the face; `None` when that cannot be told.
    fn distance_to_face(&self, at: [f64; 3], face: usize) -> Option<f64>;

    /// The face's outward normal at `at`, a point of it; `None` when that cannot be told.
    fn outward(&self, face: usize, at: [f64; 3]) -> Option<[f64; 3]>;

    /// Whether `at` is outside the body; `true` when that cannot be told.
    fn is_outside(&self, at: [f64; 3]) -> bool;
}

/// A hole in a body, and the wall around it.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleLigament {
    /// The hole's faces (indices in the body's face order): its cylinders and cones.
    pub faces: Vec<usize>,
    /// The radius of the hole's narrowest cylinder (0 for a hole with only cones).
    pub radius: f64,
    /// How far along the axis the hole lies from `origin` (0 when `origin` is within it).
    pub gap: f64,
    /// The nearest other face with material behind it; `None` when the body has no face to
    /// measure to, or every face looked at had open air behind it (`dropped` says how many).
    pub nearest: Option<Ligament>,
    /// How many faces were set aside for having no material between them and the hole.
    pub dropped: usize,
}

/// The shortest distance from a hole's faces to the body's other faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ligament {
    /// The wall's thickness, in mm.
    pub distance: f64,
    /// On the hole's faces.
    pub from: [f64; 3],
    /// On the other face.
    pub to: [f64; 3],
    /// The other face, when it could be named (its index in the body's face order).
    pub face: Option<usize>,
}

/// Faces that meet along the axis: one hole.
struct Run {
    /// Where it starts along the axis.
    lo: f64,
    /// Where it ends along the axis.
    hi: f64,
    /// Its faces.
    faces: Vec<usize>,
    /// Its narrowest cylinder's radius (infinite with only cones).
    radius: f64,
}

/// One face about the axis: its face, its stretch along the axis, its radius.
struct Stretch {
    face: usize,
    lo: f64,
    hi: f64,
    radius: f64,
}

/// The hole of a body of `size` (the diagonal of its bounding box, in mm) about the line
/// through `origin` along the unit `axis` whose nearest end lies within `reach` mm of `origin`
/// along the axis, and the wall around it. Only cylinders and cones up to `max_radius` count as
/// the hole (a larger bore on the same axis, such as the inside of a cup the fastener goes
/// through the floor of, is not the fastener's hole and is measured to like any other face).
/// `None` when no such hole is about that line.
///
/// A hole entering an inclined face is not found at all: a piece of the hole needs two circular
/// rims square to the axis, so the body's [`HoleBody::piece`] gives none. A counterbore entering
/// an inclined face is no piece of the hole either, so only the bore is read.
///
/// # Errors
/// What the body's [`HoleBody::closest`] gives.
pub fn hole_ligament<B: HoleBody>(
    body: &B,
    size: f64,
    origin: [f64; 3],
    axis: [f64; 3],
    reach: f64,
    max_radius: f64,
) -> Result<Option<HoleLigament>, B::Error> {
    let scale = size.max(1.0);
    let (origin, axis) = (v3(origin), v3(axis));
    let along = |p: Vec3| p.distance_along(origin, axis);
    let off_axis = |p: Vec3| (p - origin - axis * along(p)).len();
    // +1 when `v` runs along the axis, -1 against it, none when it is not about the axis.
    let sense = |v: Vec3| -> Option<f64> {
        if (v - axis).len() < AXIS_AGREES {
            Some(1.0)
        } else if (v + axis).len() < AXIS_AGREES {
            Some(-1.0)
        } else {
            None
        }
    };
    // Each internal cylinder or cone about the axis.
    let mut pieces: Vec<Stretch> = Vec::new();
    for face in 0..body.face_count() {
        let Some(c) = body.piece(face) else { continue };
        let axis_point = v3(c.axis_point);
        if !c.internal || c.radius > max_radius || off_axis(axis_point) > OFF_AXIS * scale {
            continue;
        }
        let Some(sign) = sense(v3(c.axis)) else {
            continue;
        };
        let base = along(axis_point);
        let (a, b) = (base + sign * c.start, base + sign * c.end);
        let radius = if c.cylinder { c.radius } else { f64::INFINITY };
        pieces.push(Stretch {
            face,
            lo: a.min(b),
            hi: a.max(b),
            radius,
        });
    }
    // Pieces that meet along the axis are one hole.
    pieces.sort_by(|x, y| x.lo.total_cmp(&y.lo));
    let join = JOIN * scale;
    let mut holes: Vec<Run> = Vec::new();
    for Stretch {
        face,
        lo,
        hi,
        radius,
    } in pieces
    {
        let meets = holes.last().is_some_and(|hole| lo <= hole.hi + join);
        match holes.last_mut() {
            Some(hole) if meets => {
                hole.hi = hole.hi.max(hi);
                hole.faces.push(face);
                hole.radius = hole.radius.min(radius);
            }
            _ => holes.push(Run {
                lo,
                hi,
                faces: vec![face],
                radius,
            }),
        }
    }
    let gap_to = |lo: f64, hi: f64| {
        if lo > 0.0 {
            lo
        } else if hi < 0.0 {
            -hi
        } else {
            0.0
        }
    };
    let Some((gap, Run { faces, radius, .. })) = holes
        .into_iter()
        .map(|hole| (gap_to(hole.lo, hole.hi), hole))
        .filter(|(gap, _)| *gap <= reach)
        .min_by(|x, y| x.0.total_cmp(&y.0))
    else {
        return Ok(None);
    };
    let radius = if radius.is_finite() { radius } else { 0.0 };
    // The wall is measured to every face but the hole's own and the planes square to the axis.
    let skip: BTreeSet<usize> = faces.iter().copied().collect();
    let square = |face: usize| {
        body.plane_normal(face).is_some_and(|normal| {
            let normal = v3(normal);
            (normal - axis).len() < SQUARE || (normal + axis).len() < SQUARE
        })
    };
    let mut others: Vec<usize> = (0..body.face_count())
        .filter(|face| !skip.contains(face) && !square(*face))
        .collect();
    let none = |dropped: usize| HoleLigament {
        faces: faces.clone(),
        radius,
        gap,
        nearest: None,
        dropped,
    };
    let mut dropped = 0;
    for _ in 0..MAX_ROUNDS {
        if others.is_empty() {
            return Ok(Some(none(dropped)));
        }
        let Some(near) = body.closest(&faces, &others)? else {
            return Ok(Some(none(dropped)));
        };
        // The face the wall ends on: the one the far point lies on.
        let mut face = None;
        let mut best = f64::INFINITY;
        for &other in others.iter().take(MAX_NAMED) {
            let Some(distance) = body.distance_to_face(near.to, other) else {
                continue;
            };
            if distance < best {
                best = distance;
                face = Some(other);
            }
            if best <= ON_FACE * scale {
                break;
            }
        }
        // Material lies between the hole and the far point when the face looks away from the hole
        // and the point just past it is outside the body: otherwise (a wall rising beside the
        // hole, or the concave foot of one) the pair crosses open air and the face is dropped. A
        // touch (distance 0), and a face or point that cannot tell, stand.
        let (from, to) = (v3(near.from), v3(near.to));
        let across = face
            .and_then(|f| body.outward(f, near.to))
            .map(|normal| to.distance_along(from, v3(normal)));
        let faces_away = across.is_none_or(|d| d > 0.0);
        let past_is_outside = || {
            let step = (to - from) * (1.0 / near.distance);
            let past = to + step * PAST_MIN.max(PAST_FRACTION * scale);
            body.is_outside([past.x, past.y, past.z])
        };
        match face {
            Some(f) if near.distance > TOUCH * scale && !(faces_away && past_is_outside()) => {
                others.retain(|o| *o != f);
                dropped += 1;
            }
            _ => {
                let nearest = Ligament {
                    distance: near.distance,
                    from: near.from,
                    to: near.to,
                    face,
                };
                return Ok(Some(HoleLigament {
                    faces,
                    radius,
                    gap,
                    nearest: Some(nearest),
                    dropped,
                }));
            }
        }
    }
    Ok(Some(none(dropped)))
}

#[cfg(test)]
#[path = "hole_ligament_tests.rs"]
mod tests;
