//! Edits of a mesh's points the router answers, as `solidcraft_kernel::mesh_edit`: a shape key's
//! weighted move ([`deform`]), whether a placement turns the mesh inside out
//! ([`reverses_winding`]) and a point placed by it ([`placed_point`]).
//!
//! The router asks the kernel that runs the call ([`crate::which`]). solidcore's mesh edits are the
//! one implementation: the solidcore build asks them through its adapter. The stub build has no
//! kernel to ask, so every call answers nothing (`None`).
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::affine::Matrix;
use solidcraft_kernel_api::record::Vec3;

#[cfg(not(feature = "solidcore"))]
use crate::stub::unanswered;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::services::mesh_edit as me;

/// `point` moved by `weight` times the shape key's offset `shape - reference`; `None` when the
/// result is not finite, and always in the stub build.
pub fn deform(point: Vec3, shape: Vec3, reference: Vec3, weight: f64) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => me::deform(point, shape, reference, weight),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::deform", None),
    }
}

/// Whether the placement `matrix` mirrors, so a mesh placed by it must reverse its faces'
/// winding; `None` when its linear part's determinant is not finite or smaller than `minimum`
/// (a singular placement), and always in the stub build.
pub fn reverses_winding(matrix: &Matrix, minimum: f64) -> Option<bool> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => me::reverses_winding(matrix, minimum),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::reverses_winding", None),
    }
}

/// `point` placed by `matrix`, then scaled by `unit`; `None` when the result is not finite, and
/// always in the stub build.
pub fn placed_point(matrix: &Matrix, point: Vec3, unit: f64) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => me::placed_point(matrix, point, unit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::placed_point", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIRROR_X: Matrix = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]];

    /// solidcore's mesh edits answer through the router as they do through the adapter.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_answers_the_mesh_edits() {
        use solidcraft_kernel_solidcore::services::mesh_edit as me;
        let (p, s, r) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(2.0, 2.0, 5.0), Vec3::new(1.0, 0.0, 3.0));
        assert_eq!(deform(p, s, r, 0.5), me::deform(p, s, r, 0.5));
        assert!(deform(p, s, r, f64::INFINITY).is_none());
        assert_eq!(reverses_winding(&MIRROR_X, 1e-18), me::reverses_winding(&MIRROR_X, 1e-18));
        assert_eq!(reverses_winding(&[[0.0; 4]; 4], 1e-18), None);
        assert_eq!(placed_point(&MIRROR_X, p, 2.0), me::placed_point(&MIRROR_X, p, 2.0));
    }

    /// The stub build has no kernel to ask, so every call answers nothing.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_answers_no_mesh_edit() {
        let p = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(deform(p, p, p, 1.0), None);
        assert_eq!(reverses_winding(&MIRROR_X, 1e-18), None);
        assert_eq!(placed_point(&MIRROR_X, p, 1.0), None);
    }
}
