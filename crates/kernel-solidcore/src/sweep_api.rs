//! Sweep and loft inputs between this crate's types and the kernel interface's plain data
//! ([`solidcraft_kernel_api::sweep`]): copies field for field, so a path or option set comes back
//! exactly as it went.

use solidcraft_kernel_api::{PathSpan, PointPiece, SweepOptions};

use crate::point_path::{PathPiece, PointPath};
use crate::{PathSeg, Result, SweepControl};

/// The path as the kernel interface takes it: the same segments ([`PathSeg`] is
/// [`PathSpan`]).
pub(crate) fn spans(path: &[PathSeg]) -> Vec<PathSpan> {
    path.to_vec()
}

/// The path as this crate takes it: the same segments.
pub(crate) fn segs(path: &[PathSpan]) -> Result<Vec<PathSeg>> {
    Ok(path.to_vec())
}

/// The options as the kernel interface takes them: the same type.
pub(crate) fn options(c: &SweepControl) -> SweepOptions {
    c.clone()
}

/// The options as this crate takes them: the same type.
pub(crate) fn control(o: &SweepOptions) -> SweepControl {
    o.clone()
}

pub(crate) fn point_path(p: &PointPath) -> solidcraft_kernel_api::PointPath {
    let piece = |x: &PathPiece| match x {
        PathPiece::Polyline(pts) => PointPiece::Polyline(pts.clone()),
        PathPiece::Spline { fit, reversed } => PointPiece::Spline { fit: fit.clone(), reversed: *reversed },
        PathPiece::Segs(s) => PointPiece::Spans(spans(s)),
    };
    solidcraft_kernel_api::PointPath { pieces: p.pieces.iter().map(piece).collect() }
}

pub(crate) fn path_of_points(p: &solidcraft_kernel_api::PointPath) -> Result<PointPath> {
    let piece = |x: &PointPiece| -> Result<PathPiece> {
        Ok(match x {
            PointPiece::Polyline(pts) => PathPiece::Polyline(pts.clone()),
            PointPiece::Spline { fit, reversed } => PathPiece::Spline { fit: fit.clone(), reversed: *reversed },
            PointPiece::Spans(s) => PathPiece::Segs(segs(s)?),
        })
    };
    Ok(PointPath { pieces: p.pieces.iter().map(piece).collect::<Result<_>>()? })
}
