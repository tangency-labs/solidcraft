//! Milling machinability: the inside corners a round cutter leaves, the faces no setup reaches
//! and the walls too thin to hold, through `solidcraft_features_fabrication::ops::machinability` (the recipe) and the
//! kernel's `solidcraft_features_fabrication::machinability` (every direction, radius and extent). This crate
//! computes nothing of its own here: it guards the call and words the refusals.
//!
//! - [`analyse`]: a body's rounds, sharp corners, undercuts and thin walls against the setups
//!   (directions the cutter comes from).

pub use solidcraft_features_fabrication::ops::machinability::{Corner, MAX_SETUPS, Report, Round, ThinWall, Undercut};

use crate::body::Body;
use crate::{KernelError, Result, guard};

/// The rounds, sharp corners, undercuts and thin walls of `body` against `setups` (directions the
/// cutter comes from, each made a unit vector), with walls thinner than `min_wall` mm reported
/// (see `solidcraft_features_fabrication::ops::machinability::analyse`). A body with too many planar faces to compare
/// for thin walls is not refused: the pass is skipped (`Report::thin_walls_checked` is false). A
/// body with too many faces for the shadow test, or a face a ray cannot be tested against, is
/// judged by orientation alone (`Report::shadows` is false), and no extra setup then clears a
/// corner or a round.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, no setups or more than [`MAX_SETUPS`], a setup with
/// no direction, a wall limit outside 0 to 10⁶ mm, or a body of more than 20000 faces;
/// [`KernelError::Internal`] for a panic in the kernel.
pub fn analyse(body: &Body, setups: &[[f64; 3]], min_wall: f64) -> Result<Report> {
    body.require_brep("a machinability check")?;
    guard("machinability", || {
        solidcraft_features_fabrication::ops::machinability::analyse(body.record(), setups, min_wall)
            .map_err(|e| KernelError::Invalid(format!("machinability: {e}")))
    })
}
