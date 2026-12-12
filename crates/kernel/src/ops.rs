//! The router's plain body edits whose dispatch moved up, as `solidcraft_kernel::ops`: joining
//! pieces ([`join_pieces`]) and the rigid transform ([`transform`], also at the crate root). The
//! rest of the module is solidcore's adapter's, re-exported under the path it always had.
//! solidcore's version stays the one implementation, and the stub build keeps its stand-ins
//! (`stub::body::ops`, `stub::body::transform`).

pub use solidcraft_kernel_solidcore::ops::*;

use solidcraft_kernel_api::record::Vec3;

use crate::{Body, Result};

/// Bodies apart from each other as one body of several pieces, their face sources carried: none
/// for no pieces, the one piece as it is.
///
/// # Errors
/// The kernel's refusal (records it cannot put side by side).
pub fn join_pieces(pieces: Vec<Body>) -> Result<Option<Body>> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Boolean);
    solidcraft_kernel_solidcore::ops::join_pieces(pieces)
}

/// `body` turned by `angle` radians about `axis` through `origin`, then moved by `translate`.
///
/// A body another kernel holds is moved in that kernel when it moves it exactly
/// ([`solidcraft_kernel_api::HeldBody::moved`]): solidcore's adapter asks the held body, as it
/// does for every rigid motion, so the router does not ask it again here.
///
/// # Errors
/// The kernel's refusal (a motion that is not finite, a zero rotation axis).
pub fn transform(body: &Body, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    solidcraft_kernel_solidcore::ops::transform(body, translate, origin, axis, angle)
}
