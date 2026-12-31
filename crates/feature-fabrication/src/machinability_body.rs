//! Milling machinability: the inside corners a round cutter leaves, the faces no setup reaches
//! and the walls too thin to hold, through `crate::ops::machinability` (the recipe) and the
//! kernel's `crate::machinability` (every direction, radius and extent). This crate
//! computes nothing of its own here: it guards the call and words the refusals.
//!
//! - [`analyse`]: a body's rounds, sharp corners, undercuts and thin walls against the setups
//!   (directions the cutter comes from).
//! - [`drill_point_walls`]: the wall behind the point of each pointed hole of a body.

pub use crate::ops::machinability::{Corner, Gap, MAX_SETUPS, Report, Round, ThinWall, Undercut, Unjudged};

use solidcraft_kernel::Body;
use solidcraft_kernel::api::TipWall;
use solidcraft_kernel::{KernelError, Result, guard};

/// The rounds, sharp corners, undercuts, thin walls and gaps of `body` against `setups` (directions
/// the cutter comes from, each made a unit vector), with walls thinner than `min_wall` mm and air
/// gaps up to `max_gap` mm reported (see `crate::ops::machinability::analyse`). A body with too
/// many planar faces to compare for thin walls or gaps is not refused: the pass is skipped
/// (`Report::thin_walls_checked` / `Report::gaps_checked` is false). A body with too many faces for
/// the shadow test, or a face a ray cannot be tested against, is judged by orientation alone
/// (`Report::shadows` is false), and no extra setup then clears a corner or a round. A face that is
/// not a plane or a cylinder is not judged for reach: it is listed in `Report::unjudged`.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, no setups or more than [`MAX_SETUPS`], a setup with
/// no direction, a wall or gap limit outside 0 to 10⁶ mm, or a body of more than 20000 faces;
/// [`KernelError::Failed`] for a body another kernel holds that needed solidcore's record of it
/// where none could be made; [`KernelError::Internal`] for a panic in the kernel.
pub fn analyse(body: &Body, setups: &[[f64; 3]], min_wall: f64, max_gap: f64) -> Result<Report> {
    body.brep_query("a machinability check", || {
        guard("machinability", || {
            crate::ops::machinability::analyse(body, setups, min_wall, max_gap).map_err(|e| KernelError::Invalid(format!("machinability: {e}")))
        })
    })
}

/// The tip of each pointed hole of `body`, with the wall behind it along the hole's axis
/// ([`Body::tip_walls`]), in face order; `None` where the kernel refuses the body. Which hole made
/// a cone, or whether a hole feature did, is not asked: the finished faces alone are read.
///
/// # Errors
/// [`KernelError::Stopped`] for a job that was stopped; [`KernelError::Internal`] for a panic in
/// the kernel.
pub fn drill_point_walls(body: &Body) -> Result<Option<Vec<TipWall>>> {
    match guard("drill point walls", || body.tip_walls()) {
        Ok(tips) => Ok(Some(tips)),
        Err(e @ (KernelError::Stopped(_) | KernelError::Internal(_))) => Err(e),
        Err(_) => Ok(None),
    }
}
