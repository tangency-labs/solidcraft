//! The record-coordinate cage a Form pipe returns, and the cubic spline fits Form calls. Form's
//! own cage maths (primitives, extrusion, projection, control offsets, ruled strips) lives in
//! SolidCraft's `solidcraft-geom` (`subdivision::cage`).

use solidcore::geom::form_pipe as kernel;
use solidcore::geom::spline_interpolation;
pub use solidcore::geom::spline_interpolation::closed_curve as interpolate_closed_curve;
pub use solidcore::geom::spline_interpolation::curve as interpolate_curve;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::Vec3;

/// Coordinates and oriented quad faces of a generated control cage.
pub struct CageGeometry {
    /// Control coordinates in millimetres.
    pub points: Vec<Vec3>,
    /// Faces indexing the controls, in source order.
    pub faces: Vec<Vec<usize>>,
}

pub(crate) fn record_cage(cage: kernel::CageGeometry) -> CageGeometry {
    CageGeometry {
        points: cage.points.into_iter().map(record_vec3).collect(),
        faces: cage.faces,
    }
}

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
