//! How closely a display or export mesh follows the exact surfaces: the chord tolerance and the
//! facet angle, and how the planner reads them for a body of a given size.

use crate::mesher::size::Turn;

/// The sag, as a fraction of the chord tolerance, below which the angle no longer divides a
/// facet: at [`DISPLAY_ANGLE`] and the application's tolerance of 1/1000 of the body, a radius
/// under about 1/15000 of the body gets fewer facets than the angle asks for, and one under
/// a millionth of it only those of the chord tolerance.
const DISPLAY_ANGLE_FLOOR: f64 = 1e-3;

/// The finest angle a display mesh is divided by (one degree).
const MIN_DISPLAY_ANGLE: f64 = std::f64::consts::PI / 180.0;

/// How closely a mesh follows the exact surfaces: cad-mesh's, which the mesher reads here.
pub use cad_mesh::tolerance::{DISPLAY_ANGLE, MeshTolerance};

/// How the mesher reads a [`MeshTolerance`].
pub(crate) trait ToleranceRules {
    /// The planner's chord tolerance and facet angle for a body of size `size`.
    fn rules(&self, size: f64) -> (f64, Option<Turn>);
}

impl ToleranceRules for MeshTolerance {
    fn rules(&self, size: f64) -> (f64, Option<Turn>) {
        let tol = if self.chord.is_finite() && self.chord > 0.0 {
            self.chord
        } else {
            0.05
        };
        let tol = tol.max(size * 1e-6);
        let turn = self
            .angle
            .filter(|a| a.is_finite() && *a > 0.0)
            .map(|a| Turn {
                angle: a.max(MIN_DISPLAY_ANGLE),
                floor: tol * DISPLAY_ANGLE_FLOOR,
            });
        (tol, turn)
    }
}
