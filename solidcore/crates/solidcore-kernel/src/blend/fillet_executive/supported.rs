//! The radii a blend supports against a body's tolerance.

use crate::math::EFF_ZERO_SQRT;

/// The least radius or chamfer width [`is_radius_supported`] takes, in B-rep tolerances.
pub(crate) const SUPPORTED_TOLERANCES: f64 = 8.0;

/// `SmFilletExecutive::IsRadiusSupported`: `false` for a radius or chamfer width below
/// [`SUPPORTED_TOLERANCES`] (8) times the B-rep tolerance `brep_tol` (below that, some
/// fillets come out non-manifold, crash or hang), and for NaN.
#[must_use]
pub fn is_radius_supported(radius: f64, brep_tol: f64) -> bool {
    radius >= SUPPORTED_TOLERANCES * brep_tol * (1.0 - EFF_ZERO_SQRT)
}
