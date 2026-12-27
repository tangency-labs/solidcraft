//! Certified lower bounds on the distance from a point to a face or its supporting surface.

use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::{Brep, FaceId};
use crate::{Result, SolidError};

pub use crate::surface::distance_bound::{
    bspline_curve_distance_lower_bound, measurable, pieces_about, plane_distance_lower_bound,
    plane_side_distance_lower_bound, quotient_error, sphere_distance_lower_bound,
    surface_distance_lower_bound, surface_solve_distance_lower_bound, BezierPatches, FaceHull,
    Piece, MAX_PATCHES,
};

/// A certified lower bound of the distance from `p` to face `f` of `b`: no point of the face
/// is nearer to `p`. The face is bounded by its surface over the face's UV box (its trims
/// lie inside it): [`surface_distance_lower_bound`] on them.
///
/// # Errors
///
/// `InvalidInput` for a face without a surface; those of [`surface_distance_lower_bound`].
pub fn face_distance_lower_bound(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
    want: f64,
) -> Result<f64> {
    let face = b.face(f)?;
    let surf = face.surface.as_ref().ok_or_else(|| {
        SolidError::invalid_input(
            "query::distance_bound::face_distance_lower_bound",
            "a face without a surface",
        )
    })?;
    surface_distance_lower_bound(k, surf, Some(&face.uv_domain), p, want)
}
