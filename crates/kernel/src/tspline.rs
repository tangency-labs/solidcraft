//! The router's T-splines ([`solidcraft_kernel_api::TSplines`]), as `solidcraft_kernel::tspline`:
//! a T-spline in the interface's plain form ([`TSplineDef`]) checked, its cage read, split and
//! merged, and its sheet built, by the kernel that runs the call. T-spline Surface saves and edits
//! its T-spline through these; the stub build refuses every one.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::TSplines;
use solidcraft_kernel_api::record::Vec3;

pub use solidcraft_kernel_api::tspline::{CageSquare, TRun, TSplineDef, TSplineError};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Body, Result, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The stub build's refusal.
#[cfg(not(feature = "solidcore"))]
fn no_kernel<T>() -> std::result::Result<T, TSplineError> {
    Err(TSplineError::Unsupported(NO_KERNEL.into()))
}

/// A flat cage over `size` (along x and y, its corner at the origin): `spans` squares each way,
/// degree `degree` both ways.
///
/// # Errors
/// [`TSplineError`]: a size, span count or degree the kernel refuses; always in the stub build.
pub fn flat_cage(size: [f64; 2], spans: [usize; 2], degree: usize) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_flat_cage(size, spans, degree),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` checked, as the kernel holds it: its points and weights as the kernel reads them back, its
/// runs the maximal ones.
///
/// # Errors
/// [`TSplineError::Invalid`]: a malformed mesh, or points or weights that do not match it; always
/// in the stub build.
pub fn check(ts: &TSplineDef) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_check(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// Whether each control point of `ts` is a frame point: hidden, it follows the cage's edge.
///
/// # Errors
/// As [`check`].
pub fn frame_vertices(ts: &TSplineDef) -> std::result::Result<Vec<bool>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_frame_vertices(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The cage's lines, as pairs of control point indices.
///
/// # Errors
/// As [`check`].
pub fn cage_lines(ts: &TSplineDef) -> std::result::Result<Vec<[usize; 2]>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_cage_lines(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The cage's squares, with the surface's point at each one's middle.
///
/// # Errors
/// As [`check`].
pub fn cage_squares(ts: &TSplineDef) -> std::result::Result<Vec<CageSquare>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_cage_squares(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `delta`, one move per control point, with the frame points' moves set so the edge follows the
/// cage's edge points.
///
/// # Errors
/// As [`check`].
pub fn edge_shares(ts: &TSplineDef, delta: &mut [Vec3]) -> std::result::Result<(), TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_edge_shares(ts, delta),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` with the squares that hold the parameter points `squares` split in four.
///
/// # Errors
/// As [`check`]; a point in no square.
pub fn split(ts: &TSplineDef, squares: &[[f64; 2]]) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_split(ts, squares),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` with the squares that hold the parameter points `squares` made one.
///
/// # Errors
/// As [`check`]; squares that do not make a rectangle.
pub fn merge(ts: &TSplineDef, squares: &[[f64; 2]]) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_merge(ts, squares),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` as a surface body; with `one_face`, its grid lines carried across first so the sheet is one
/// tensor face. Marks the Loft operation's family used, as a T-spline Surface's saved results name
/// it (a sheet through control points, as a boundary patch is one through curves).
///
/// # Errors
/// The kernel's refusal; always in the stub build.
pub fn sheet(ts: &TSplineDef, one_face: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_sheet(ts, one_face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("a T-spline sheet: {NO_KERNEL}"))),
    }
}
