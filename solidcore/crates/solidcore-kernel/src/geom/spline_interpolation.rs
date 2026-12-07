//! Clamped global interpolation using averaged knots and a pivoted linear solve: the neutral
//! `cad-nurbs`' (moved there unchanged), with its refusal as this kernel's `SolidError`.
//! The NURBS Book, algorithm A9.1.

use crate::{Result, SolidError, Vec3};

pub use cad_nurbs::interpolation::Interpolated;

fn invalid(error: cad_nurbs::interpolation::Invalid) -> SolidError {
    SolidError::InvalidInput {
        operation: "spline interpolation",
        reason: error.reason(),
    }
}

/// Interpolate finite samples at strictly increasing parameters. The dense
/// solve is limited to 1,024 stations and at most 4,096 values per station.
pub fn curve<const N: usize>(
    parameters: &[f64],
    points: &[[f64; N]],
    degree: usize,
) -> Result<Interpolated<N>> {
    cad_nurbs::interpolation::curve(parameters, points, degree).map_err(invalid)
}

/// Cubic interpolation of a complete square grid with the same knots on both
/// axes. Samples are V-fast; the returned controls are U-fast.
pub fn cubic_tensor(samples: &[Vec3], parameters: &[f64]) -> Result<Interpolated<3>> {
    cad_nurbs::interpolation::cubic_tensor(samples, parameters, |s| s.to_array()).map_err(invalid)
}
