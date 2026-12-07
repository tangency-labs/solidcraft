//! Sweep and loft inputs between this crate's types and the kernel interface's plain data
//! ([`solidcraft_kernel_api::sweep`]): copies field for field, so a path or option set comes back
//! exactly as it went.

use solidcraft_kernel_api::{PathSpan, PointPiece, SweepOptions};

use crate::point_path::{PathPiece, PointPath};
use crate::{PathSeg, Result, SweepControl};

pub(crate) fn span(s: &PathSeg) -> PathSpan {
    match *s {
        PathSeg::Line { a, b } => PathSpan::Line { a, b },
        PathSeg::Arc { a, center, axis, angle } => PathSpan::Arc { a, center, axis, angle },
        PathSeg::Curve { plane, seg } => PathSpan::Curve { plane, seg },
        PathSeg::Bezier(b) => PathSpan::Bezier(b),
    }
}

pub(crate) fn spans(path: &[PathSeg]) -> Vec<PathSpan> {
    path.iter().map(span).collect()
}

pub(crate) fn seg(s: &PathSpan) -> Result<PathSeg> {
    Ok(match s {
        PathSpan::Line { a, b } => PathSeg::Line { a: *a, b: *b },
        PathSpan::Arc { a, center, axis, angle } => PathSeg::Arc { a: *a, center: *center, axis: *axis, angle: *angle },
        PathSpan::Curve { plane, seg } => PathSeg::Curve { plane: *plane, seg: *seg },
        PathSpan::Bezier(b) => PathSeg::Bezier(*b),
    })
}

pub(crate) fn segs(path: &[PathSpan]) -> Result<Vec<PathSeg>> {
    path.iter().map(seg).collect()
}

pub(crate) fn options(c: &SweepControl) -> SweepOptions {
    SweepOptions { orientation: c.orientation, twist: c.twist, scale: c.scale, rails: c.rails.clone(), rail_fit: c.rail_fit }
}

pub(crate) fn control(o: &SweepOptions) -> SweepControl {
    SweepControl { orientation: o.orientation, twist: o.twist, scale: o.scale, rails: o.rails.clone(), rail_fit: o.rail_fit }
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
