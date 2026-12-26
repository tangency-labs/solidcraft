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
    section_positions_in_parts(k, b, chain, leave, stations, &[WHOLE])?
        .into_iter()
        .next()
        .ok_or_else(|| SolidError::invalid_input(OP_POSITIONS, "a chain of no length"))
}

/// [`section_positions`] on each of the `parts` of the chain, a part running between two shares
/// of its length (0 its start, 1 its end), at the stations [`section_frames_in_parts`] puts there.
///
/// # Errors
/// Those of [`section_positions`]; `InvalidInput` for a part that is not in the chain or has no
/// length.
pub fn section_positions_in_parts(
    k: &Kernel,
    b: &crate::topology::Brep,
    chain: &[crate::topology::EdgeId],
    leave: Vec3,
    stations: usize,
    parts: &[[f64; 2]],
) -> Result<Vec<Vec<SectionFrame>>> {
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
    let held = |p| SectionFrame {
        p,
        leave,
        bend: Vec3::ZERO,
        bend_change: Vec3::ZERO,
    };
    let points = walk_chain(k, b, chain)?.station_points(k, stations, parts)?;
    Ok(points
        .into_iter()
        .map(|part| part.into_iter().map(held).collect())
        .collect())
}
