//! The router's closest point on a body ([`point_closest`]): where a point comes nearest a body's
//! chosen faces or edges, by the kernel [`which`] names for queries. solidcore's measure is the one
//! implementation; the stub build keeps its stand-in (`stub::body::point_closest`). The farthest
//! point of a body ([`point_farthest`]) goes the same way.

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::Vec3;

use crate::{Body, BodyDistance, Members, Result, Which, which};

/// The closest points of `p` and the faces or edges `to` of `b`; `from` is `p`. `None` for a mesh
/// body.
///
/// # Errors
/// The kernel's refusal: a B-rep body it cannot take, no closest point found, a solve it refuses.
pub fn point_closest(p: Vec3, b: &Body, to: Members) -> Result<Option<BodyDistance>> {
    match which(OpKind::Query) {
        Which::Solidcore => solidcraft_kernel_solidcore::point_closest(p, b, to),
    }
}

/// [`point_closest`] of each of `points` against the faces `faces` of `b`, in order, in one kernel
/// call where the kernel has one. `None` for a mesh body.
///
/// # Errors
/// As [`point_closest`]'s, for any of the points.
pub fn points_closest(points: &[Vec3], b: &Body, faces: &[usize]) -> Result<Option<Vec<BodyDistance>>> {
    match which(OpKind::Query) {
        Which::Solidcore => solidcraft_kernel_solidcore::points_closest(points, b, faces),
    }
}

/// The point of `b` farthest from `p`, on its exact vertices, edges and trimmed faces; `from` is
/// `p`. `None` for a mesh body, and for a body with an edge or a face the kernel can't bound.
///
/// # Errors
/// The kernel's refusal: a B-rep body it cannot take, a search it refuses.
pub fn point_farthest(p: Vec3, b: &Body) -> Result<Option<BodyDistance>> {
    match which(OpKind::Query) {
        Which::Solidcore => solidcraft_kernel_solidcore::point_farthest(p, b),
    }
}
