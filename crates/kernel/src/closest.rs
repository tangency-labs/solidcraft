//! The router's closest point on a body ([`point_closest`]): where a point comes nearest a body's
//! chosen faces or edges, by the kernel [`which`] names for queries. solidcore's measure is the one
//! implementation; the stub build keeps its stand-in (`stub::body::point_closest`). The points of
//! a body farthest from a point ([`point_farthest`]) and an axis ([`axis_farthest`]) go the same way.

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

/// The point of `b` farthest from the axis through `on` along `axis` (any length but 0), so how
/// far out `b` reaches about it; `from` is the point of the axis level with it. `None` where
/// [`point_farthest`] is.
///
/// # Errors
/// An axis of no length, and [`point_farthest`]'s.
pub fn axis_farthest(on: Vec3, axis: Vec3, b: &Body) -> Result<Option<BodyDistance>> {
    match which(OpKind::Query) {
        Which::Solidcore => solidcraft_kernel_solidcore::axis_farthest(on, axis, b),
    }
}
