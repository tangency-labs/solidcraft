//! Ordered Cholesky and Schur-complement solves for bounded spline fitting: the neutral
//! `solidcore-nurbs`' (moved there unchanged), under their old path. Their refusal is
//! [`LinearSolveFailure`]; [`error`] is the kernel's `SolidError` for it
//! (`NurbsFailure::LinearSolve`, operation `geom::ordered_solve`), as these solves gave before.
use crate::error::nurbs::{LinearSolveFailure, NurbsFailure};
use crate::SolidError;

pub use solidcore_nurbs::ordered_solve::{
    Band, Normal, MAX_COORDINATES, MAX_SHARED_UNKNOWNS, MAX_SPARSE_COORDINATES,
};

const OP: &str = "geom::ordered_solve";

/// The kernel's error for an ordered-solve refusal.
#[must_use]
pub fn error(reason: LinearSolveFailure) -> SolidError {
    SolidError::nurbs(OP, NurbsFailure::LinearSolve(reason))
}
