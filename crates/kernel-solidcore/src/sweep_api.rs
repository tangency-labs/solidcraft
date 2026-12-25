//! Sweep and loft inputs between this crate's types and the kernel interface's plain data
//! ([`solidcraft_kernel_api::sweep`]): copies field for field, so a path or option set comes back
//! exactly as it went.

use solidcraft_kernel_api::PathSpan;

use crate::point_path::PointPath;
use crate::{PathSeg, Result};

/// The path as the kernel interface takes it: the same segments ([`PathSeg`] is
/// [`PathSpan`]).
pub(crate) fn spans(path: &[PathSeg]) -> Vec<PathSpan> {
    path.to_vec()
}

/// The path as this crate takes it: the same segments.
pub(crate) fn segs(path: &[PathSpan]) -> Result<Vec<PathSeg>> {
    Ok(path.to_vec())
}

/// The path as the kernel interface takes it: the same type.
pub(crate) fn point_path(p: &PointPath) -> solidcraft_kernel_api::PointPath {
    p.clone()
}

/// The path as this crate takes it: the same type.
pub(crate) fn path_of_points(p: &solidcraft_kernel_api::PointPath) -> Result<PointPath> {
    Ok(p.clone())
}
