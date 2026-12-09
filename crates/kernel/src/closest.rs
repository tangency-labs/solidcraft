//! The router's closest point on a body ([`point_closest`]): where a point comes nearest a body's
//! chosen faces or edges, by the kernel [`which`] names for queries. solidcore's measure is the one
//! implementation; the stub build keeps its stand-in (`stub::body::point_closest`).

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
