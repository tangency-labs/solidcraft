//! The router's line solves ([`solidcraft_kernel_api::Lines`]), as `solidcraft_kernel::lines`:
//! where two lines come closest and where a line crosses a plane, each the kernel's own solve.
//! They are routed with the points and picks ([`OpKind::Points`]). The stub build (no kernel)
//! answers none.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Lines;
use solidcraft_kernel_api::OpKind;

use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The parameters `(t, s)` of the closest points of the lines `p + t·u` and `q + s·v`. `None` for
/// a direction of no length, or lines that run parallel, each within the kernel's tolerance.
#[must_use]
pub fn line_line_closest(p: [f64; 3], u: [f64; 3], q: [f64; 3], v: [f64; 3]) -> Option<(f64, f64)> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.line_line_closest(p, u, q, v),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The parameter `t` at which the line `p + t·u` crosses the plane through `o` with normal `n`
/// (of any length but none). `None` for a direction or normal of no length, or a line that runs
/// along the plane, each within the kernel's tolerance.
#[must_use]
pub fn line_plane_crossing(p: [f64; 3], u: [f64; 3], o: [f64; 3], n: [f64; 3]) -> Option<f64> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.line_plane_crossing(p, u, o, n),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    /// A ray straight down at x = 7 passes the X axis 7 along it; a ray along the axis has no
    /// closest point; a ray down from z = 50 crosses the XY plane 50 along.
    #[test]
    fn the_router_answers_the_kernels_line_solves() {
        let closest = line_line_closest([7.0, 0.0, 50.0], [0.0, 0.0, -1.0], [0.0; 3], [1.0, 0.0, 0.0]);
        assert!(closest.is_some_and(|(_, s)| (s - 7.0).abs() < 1e-9), "{closest:?}");
        assert_eq!(line_line_closest([0.0; 3], [1.0, 0.0, 0.0], [0.0; 3], [1.0, 0.0, 0.0]), None);
        let crossing = line_plane_crossing([0.0, 0.0, 50.0], [0.0, 0.0, -1.0], [0.0; 3], [0.0, 0.0, 1.0]);
        assert!(crossing.is_some_and(|t| (t - 50.0).abs() < 1e-9), "{crossing:?}");
    }
}
