//! The cubic spline fits Form calls. Form's own cage maths (primitives, extrusion, projection,
//! control offsets, ruled strips, pipes) lives in SolidCraft's `solidcraft-geom`
//! (`subdivision::cage`, `subdivision::pipe_cage`).

use solidcore::geom::spline_interpolation;
pub use solidcore::geom::spline_interpolation::curve as interpolate_curve;
use solidcore_convert::vec3;
use solidcore_record::Vec3;

/// Fit a V-fast square sample grid and return clamped knots and U-fast cubic controls.
pub fn fit_cubic_tensor(
    samples: &[Vec3],
    parameters: &[f64],
) -> solidcore::Result<spline_interpolation::Interpolated<3>> {
    if !(4..=65).contains(&parameters.len()) || samples.len() != parameters.len() * parameters.len()
    {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "a cubic tensor fit requires a complete bounded grid",
        });
    }
    let samples = samples.iter().copied().map(vec3).collect::<Vec<_>>();
    spline_interpolation::cubic_tensor(&samples, parameters)
}
