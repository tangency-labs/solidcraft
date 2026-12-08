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

/// Derivatives of the cubic interpolant of `points` at its two ends, each with
/// respect to a parameter that grows from that end into the curve. The ends are
/// at the first and last of `parameters`.
pub fn cubic_end_tangents(parameters: &[f64], points: &[Vec3]) -> Result<[Vec3; 2]> {
    let points = points.iter().map(|p| p.to_array()).collect::<Vec<_>>();
    cad_nurbs::interpolation::cubic_end_tangents(parameters, &points)
        .map(|ends| ends.map(Vec3::from))
        .map_err(invalid)
}

/// [`cubic_tensor`] with prescribed end tangents of the boundary curves at chosen
/// corners: see [`cad_nurbs::interpolation::cubic_tensor_with_end_tangents`].
pub fn cubic_tensor_with_end_tangents(
    samples: &[Vec3],
    parameters: &[f64],
    tangents: &[[Option<Vec3>; 2]; 4],
) -> Result<Interpolated<3>> {
    let samples = samples.iter().map(|p| p.to_array()).collect::<Vec<_>>();
    let tangents = tangents.map(|pair| pair.map(|t| t.map(|t| t.to_array())));
    cad_nurbs::interpolation::cubic_tensor_with_end_tangents(&samples, parameters, &tangents)
        .map_err(invalid)
}
