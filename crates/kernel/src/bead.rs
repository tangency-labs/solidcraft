//! The router's weld beads, as `solidcraft_kernel::bead`: the functions that make a bead
//! ([`weld`], [`weld_among`], [`corner_between`]) are refused in work that runs on another kernel,
//! but for parts solidcore holds. The reads that place and size a bead, and the plain values, are
//! solidcore's adapter's, re-exported under the path they always had. No kernel is asked for a bead
//! yet; the stub build keeps its stand-ins (`stub::bead`).

pub use solidcraft_kernel_solidcore::bead::*;

use crate::held_kernel::only_solidcore;
use crate::{Body, Result};

const WHAT: &str = "weld bead";

/// [`solidcraft_kernel_solidcore::bead::weld`], refused on a body another kernel holds.
///
/// # Errors
/// The refusal, or solidcore's.
pub fn weld(
    body: &Body,
    runs: &[Run],
    face: BeadFace,
    spans: &[[f64; 2]],
    within: &[Option<Vec<[f64; 2]>>],
    ends: [End; 2],
    corner: &OutsideCorners,
) -> Result<(Body, Vec<CornerRead>)> {
    only_solidcore(&[body], WHAT)?;
    solidcraft_kernel_solidcore::bead::weld(body, runs, face, spans, within, ends, corner)
}

/// [`solidcraft_kernel_solidcore::bead::weld_among`], refused on parts another kernel holds.
///
/// # Errors
/// The refusal, or solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn weld_among(
    parts: &[&Body],
    joints: &[Placed],
    face: BeadFace,
    spans: &[[f64; 2]],
    ends: [End; 2],
    stops: &[Option<f64>],
    along: &[Option<Vec<[f64; 2]>>],
    corner: &OutsideCorners,
) -> Result<(Body, Vec<PlacedStop>, Vec<CornerRead>)> {
    only_solidcore(parts, WHAT)?;
    solidcraft_kernel_solidcore::bead::weld_among(parts, joints, face, spans, ends, stops, along, corner)
}

/// [`solidcraft_kernel_solidcore::bead::corner_between`], refused on parts another kernel holds.
///
/// # Errors
/// The refusal, or solidcore's.
pub fn corner_between(parts: &[&Body], beads: [(Placed, BeadFace); 2], round: Option<[usize; 2]>) -> Result<Body> {
    only_solidcore(parts, WHAT)?;
    solidcraft_kernel_solidcore::bead::corner_between(parts, beads, round)
}
