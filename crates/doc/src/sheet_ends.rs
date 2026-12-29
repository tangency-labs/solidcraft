//! Which part of its sweep each free edge of a swept sheet is (#43236).
//!
//! All free edges of a sheet's wall lie between the wall and nothing, so they have one name and
//! are told apart by a number (`F2:side:c1~2`). A number given by where they lie changes hands
//! when the sheet turns or its direction is reversed, and with it the faces Thicken names after
//! them (`F3:blend(F2:side:c1~2)`): a sketch on one end moved to the other. Numbered by what they
//! are in the sweep, they keep their numbers.

use std::sync::Arc;

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Body;

/// An edge of a wall whose start isn't found: numbered by where it lies among the wall's others.
pub(crate) const BY_PLACE: u8 = 0;
/// The end of the sweep on the profile's side: a one-sided sweep starts there.
const START: u8 = 1;
/// The other end.
const END: u8 = 2;
/// The line the first point of an open chain of curves leaves.
const FIRST: u8 = 3;
/// The line its last point leaves.
const LAST: u8 = 4;
/// Any other line that leaves the profile: the seam of a closed curve's wall.
const SEAM: u8 = 5;
/// Any other edge: one a later feature cut.
pub(crate) const OTHER: u8 = u8::MAX;

/// Whether `end` says what an edge is in the sweep. A wall none of whose edges has such a number
/// (along a later piece of a path, trimmed or not) has them numbered by where they lie.
pub(crate) fn in_sweep(end: u8) -> bool {
    end != BY_PLACE && end != OTHER
}

/// How near the profile a point of an edge must lie to be on it (mm).
const NEAR: f64 = 1e-5;

/// Takes a point of one end of a sweep back to where the profile was drawn.
pub(crate) type Back<'a> = Box<dyn Fn(Vec3) -> Vec3 + 'a>;

/// One chain of curves a sheet was swept from.
pub(crate) struct Swept<'a> {
    pub chain: &'a [Seg2],
    pub start: Back<'a>,
    /// `None` where the feature doesn't say where the sweep ends (a taper, a path).
    pub end: Option<Back<'a>>,
}

/// What each edge of the sheet `body`, swept from `chains` drawn on `plane`, is in the sweep: an
/// order for the edges of one wall ([`crate::naming`]). A wall that doesn't start at the profile
/// (along the second piece of a path, round the corner of a tapered sheet) has its edges
/// [`BY_PLACE`]; `None` when that is every wall.
pub(crate) fn of(body: &Body, plane: &Plane, chains: &[Swept]) -> Option<Arc<Vec<u8>>> {
    let edges = body.edge_faces_and_points();
    let mut started = vec![false; body.face_count()];
    let mut ends = Vec::with_capacity(edges.len());
    // Where the end isn't known, it is what is left.
    let left = if chains.iter().all(|c| c.end.is_none()) { END } else { OTHER };
    for (faces, points) in &edges {
        let end = chains.iter().find_map(|c| c.end_of(plane, points));
        let end = end.unwrap_or_else(|| if chains.iter().any(|c| c.leaves_profile(plane, points)) { SEAM } else { left });
        for face in faces.iter().filter(|_| end == START) {
            if let Some(s) = started.get_mut(*face as usize) {
                *s = true;
            }
        }
        ends.push(end);
    }
    for ((faces, _), end) in edges.iter().zip(&mut ends) {
        if !faces.iter().all(|face| started.get(*face as usize).is_some_and(|s| *s)) {
            *end = BY_PLACE;
        }
    }
    started.contains(&true).then(|| Arc::new(ends))
}

impl Swept<'_> {
    /// What the edge along `points` is of this chain's sweep, `None` when that isn't found.
    fn end_of(&self, plane: &Plane, points: &[Vec3]) -> Option<u8> {
        let (Some(first), Some(middle), Some(last)) = (points.first(), points.get(points.len() / 2), points.last()) else { return None };
        let along = |back: &Back| [first, middle, last].into_iter().all(|p| self.on_profile(plane, back(*p)));
        if along(&self.start) {
            return Some(START);
        }
        if self.end.as_ref().is_some_and(along) {
            return Some(END);
        }
        let (from, to) = (self.chain.first()?.start(), self.chain.last()?.end());
        let leaves = |q: Vec2| [first, last].into_iter().any(|p| (self.start)(*p).dist(plane.to_world(q)) <= NEAR);
        match (from.dist(to) > NEAR, leaves(from), leaves(to)) {
            (true, true, false) => Some(FIRST),
            (true, false, true) => Some(LAST),
            _ => None,
        }
    }

    /// Whether the edge along `points` begins or ends on the chain at the start of the sweep.
    fn leaves_profile(&self, plane: &Plane, points: &[Vec3]) -> bool {
        [points.first(), points.last()].into_iter().flatten().any(|p| self.on_profile(plane, (self.start)(*p)))
    }

    /// Whether `p` lies on the chain as drawn on `plane`.
    fn on_profile(&self, plane: &Plane, p: Vec3) -> bool {
        // The plane first, then each curve's box: a curve's nearest point costs far more.
        if plane.height(p).abs() > NEAR {
            return false;
        }
        let q = plane.to_local(p);
        let on = |s: &Seg2| s.bounds().distance_to(q) <= NEAR && plane.to_world(s.point_at(s.closest_param(q))).dist(p) <= NEAR;
        self.chain.iter().any(on)
    }
}
