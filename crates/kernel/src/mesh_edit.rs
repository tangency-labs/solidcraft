//! Edits of a mesh's points the router answers, as `solidcraft_kernel::mesh_edit`: a shape key's
//! weighted move ([`deform`]), whether a placement turns the mesh inside out
//! ([`reverses_winding`]), a point placed by it ([`placed_point`]), and a mirror's maths: a point
//! snapped onto a coordinate plane ([`snap_to_plane`]), where an edge crosses it ([`crossing`]),
//! a point reflected across it ([`mirror`]) and the plane distances a placed frame's tolerances
//! map to ([`plane_snap_limit`], [`mirror_seam_limit`]).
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

/// `point` with its `axis` coordinate set to zero where it lies within `tolerance` of the plane;
/// `None` always in the stub build.
pub fn snap_to_plane(point: [f64; 3], axis: usize, tolerance: f64) -> Option<[f64; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Some(me::snap_to_plane(point, axis, tolerance)),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::snap_to_plane", None),
    }
}

/// Where the segment from `a` to `b` crosses the `axis` coordinate plane; `None` for an axis past
/// the third, and always in the stub build.
pub fn crossing(a: [f64; 3], b: [f64; 3], axis: usize) -> Option<[f64; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => me::crossing(a, b, axis),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::crossing", None),
    }
}

/// `point` reflected across the `axis` coordinate plane, and whether it lies within `seam_limit`
/// of the plane (it is then put on the plane and merged with its reflection); `None` always in the
/// stub build.
pub fn mirror(point: [f64; 3], axis: usize, seam_limit: f64) -> Option<([f64; 3], bool)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Some(me::mirror(point, axis, seam_limit)),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::mirror", None),
    }
}

/// An object-space snap distance `tolerance` mapped into the placed frame's `axis` coordinate
/// plane; `None` for a frame that scale makes unusable, and always in the stub build.
pub fn plane_snap_limit(matrix: &Matrix, axis: usize, tolerance: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => me::plane_snap_limit(matrix, axis, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::plane_snap_limit", None),
    }
}

/// An object-space merge distance `tolerance` of a mirrored point pair mapped to a distance from
/// the `axis` plane; `None` for a frame that scale makes unusable, and always in the stub build.
pub fn mirror_seam_limit(matrix: &Matrix, axis: usize, tolerance: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => me::mirror_seam_limit(matrix, axis, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("mesh_edit::mirror_seam_limit", None),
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
        let (a, b) = ([0.0005, 2.0, 3.0], [-1.0, 4.0, 5.0]);
        assert_eq!(snap_to_plane(a, 0, 0.001), Some(me::snap_to_plane(a, 0, 0.001)));
        assert_eq!(crossing(a, b, 0), me::crossing(a, b, 0));
        assert_eq!(crossing(a, b, 3), None);
        assert_eq!(mirror(b, 0, 0.001), Some(me::mirror(b, 0, 0.001)));
        assert_eq!(plane_snap_limit(&MIRROR_X, 0, 0.001), me::plane_snap_limit(&MIRROR_X, 0, 0.001));
        assert_eq!(mirror_seam_limit(&MIRROR_X, 0, 0.001), me::mirror_seam_limit(&MIRROR_X, 0, 0.001));
    }

    /// The stub build has no kernel to ask, so every call answers nothing.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_answers_no_mesh_edit() {
        let p = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(deform(p, p, p, 1.0), None);
        assert_eq!(reverses_winding(&MIRROR_X, 1e-18), None);
        assert_eq!(placed_point(&MIRROR_X, p, 1.0), None);
        assert_eq!(snap_to_plane([0.0; 3], 0, 1.0), None);
        assert_eq!(crossing([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 0), None);
        assert_eq!(mirror([1.0, 0.0, 0.0], 0, 0.0), None);
        assert_eq!(plane_snap_limit(&MIRROR_X, 0, 0.001), None);
        assert_eq!(mirror_seam_limit(&MIRROR_X, 0, 0.001), None);
    }
}
