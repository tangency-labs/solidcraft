//! The router's validity checks ([`solidcraft_kernel_api::validation::BodyChecks`]): whether a
//! body's record holds together and the kernel's own check takes it. The build without solidcore
//! checks nothing, so it passes no body.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::validation::BodyChecks;

pub use solidcraft_kernel_api::validation::{Crossing, LooseEdge, Measured, NarrowFace, SmlibCheck, Validity};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Body, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// Runs every validity check this build has on `body`: the record's structure and geometry,
/// and the kernel's own check of it.
#[must_use]
pub fn validity(body: &Body) -> Validity {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.validity(body),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("validity", Validity { record: Err(NO_KERNEL.to_owned()), smlib: None }),
    }
}

/// The largest distance the record check measures between points of `body`'s record that should
/// coincide, in mm, past the record's tolerances or within them. `Ok(None)` for a record with
/// nothing to measure.
///
/// # Errors
/// The record cannot be made, or the check refuses it other than by a gap.
pub fn largest_gap(body: &Body) -> Result<Option<f64>, String> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.largest_gap(body),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(format!("largest_gap: {NO_KERNEL}")),
    }
}

/// The first edge of `body` that runs through the inside of one of its faces: two of its faces
/// cross ([`BodyChecks::crossing`]). Not part of [`validity`], the check a feature's result gets:
/// asked for on its own, by a check on request and a certified export. The build without
/// solidcore finds none.
///
/// # Errors
/// The record cannot be made, or the test could not run.
pub fn crossing(body: &Body) -> Result<Option<Crossing>, String> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.crossing(body),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("crossing", Ok(None)),
    }
}

/// The faces of `body` narrower than `limit` mm, by the largest circle that fits on each
/// ([`BodyChecks::narrow_faces`]). The build without solidcore measures nothing and says so.
///
/// # Errors
/// The record cannot be made, or the work was cancelled.
pub fn narrow_faces(body: &Body, limit: f64) -> Result<Measured<NarrowFace>, String> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.narrow_faces(body, limit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(format!("narrow_faces: {NO_KERNEL}")),
    }
}

/// The edges of `body` that lie further than `limit` mm from a face they bound, sampled along
/// each edge ([`BodyChecks::loose_edges`]). The build without solidcore measures nothing and says
/// so.
///
/// # Errors
/// The record cannot be made, or the work was cancelled.
pub fn loose_edges(body: &Body, limit: f64) -> Result<Measured<LooseEdge>, String> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loose_edges(body, limit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(format!("loose_edges: {NO_KERNEL}")),
    }
}
