//! The kernel's multi-section blend with the frames of a section held by position, which reads a
//! body's chain and so sits above the kernel's geometry.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`section_positions`] | (none; a section held by position alone, at the chain's stations) |

pub use solidcore_kernel::sweep::section_blend::*;

use crate::math::Vec3;
use crate::{Kernel, Result, SolidError};

const OP_POSITIONS: &str = "sweep::section_blend::section_positions";

/// The frames of a cross-section held by position alone (an interior section, or an end at G0):
/// the chain `chain` of `b` at the stations [`section_frames`] puts on it (the same walk, the
/// same arc lengths), one frame at each, leaving along `leave` made a unit vector, with no bend.
/// No face is read, so `leave` may lie in none.
///
/// # Errors
/// `InvalidInput` for a station count outside [`MIN_STATIONS`] ..= [`MAX_STATIONS`], a `leave`
/// that is not finite or has no length, or a chain that is empty or does not join; those of the
/// chain's lengths and evaluations.
pub fn section_positions(
    k: &Kernel,
    b: &crate::topology::Brep,
    chain: &[crate::topology::EdgeId],
    leave: Vec3,
    stations: usize,
) -> Result<Vec<SectionFrame>> {
    let invalid = |reason| SolidError::invalid_input(OP_POSITIONS, reason);
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations) {
        return Err(invalid("a section's frames take 2 to 257 stations"));
    }
    if !(leave.x.is_finite() && leave.y.is_finite() && leave.z.is_finite()) {
        return Err(invalid("a leave direction that is not finite"));
    }
    let leave = leave
        .unitize()
        .map_err(|_| invalid("a leave direction of no length"))?;
    Ok(walk_chain(k, b, chain)?
        .station_points(k, stations)?
        .into_iter()
        .map(|p| SectionFrame {
            p,
            leave,
            bend: Vec3::ZERO,
            bend_change: Vec3::ZERO,
        })
        .collect())
}
