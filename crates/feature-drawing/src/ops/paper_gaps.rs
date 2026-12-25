//! Bounded intersections for a paper stroke and its dimension obstacles.

/// A visible part and its distance from the original start, in paper units.
pub use crate::paper_gaps::{ArcPiece, Piece};

/// The length of a straight paper stroke.
pub fn straight_length(a: [f64; 2], b: [f64; 2]) -> f64 {
    crate::paper_gaps::straight_length(a, b)
}

/// Whether a line's endpoints project to distinct points in the given view plane.
pub fn projected_endpoints_are_distinct(basis: cad_values::Plane, ends: [cad_values::Vec3; 2]) -> bool {
    crate::paper_gaps::projected_endpoints_are_distinct(basis.origin.into(), [basis.x.into(), basis.y.into()], ends.map(Into::into))
}

/// Two orthogonal strokes through a circle, extending this far past its radius on either side.
pub fn centre_cross(centre: [f64; 2], radius: f64, overshoot: f64) -> Option<[[[f64; 2]; 2]; 2]> {
    crate::paper_gaps::centre_cross(centre, radius, overshoot)
}

/// [`centre_cross`] with each arm its own overshoot, by +x, +y, -x and -y: from the -x end to the +x
/// end, then from -y to +y.
pub fn centre_cross_ends(centre: [f64; 2], radius: f64, overshoot: [f64; 4]) -> Option<[[[f64; 2]; 2]; 2]> {
    crate::paper_gaps::centre_cross_ends(centre, radius, overshoot)
}

/// Cut a straight paper stroke around line crossings and convex text boxes.
///
/// # Errors
/// Returns an error for non-finite, out-of-range, degenerate or excessive input.
pub fn cut(a: [f64; 2], b: [f64; 2], lines: &[([f64; 2], [f64; 2])], boxes: &[[[f64; 2]; 4]], margin: f64) -> crate::Result<Vec<Piece>> {
    crate::paper_gaps::cut(a, b, lines, boxes, margin)
}

/// Cut a paper arc around line crossings and convex text boxes, as [`cut`] cuts a straight stroke.
///
/// # Errors
/// Returns an error for non-finite, out-of-range, degenerate or excessive input.
pub fn cut_arc(
    centre: [f64; 2],
    radius: f64,
    start: f64,
    sweep: f64,
    lines: &[([f64; 2], [f64; 2])],
    boxes: &[[[f64; 2]; 4]],
    margin: f64,
) -> crate::Result<Vec<ArcPiece>> {
    crate::paper_gaps::cut_arc(centre, radius, start, sweep, lines, boxes, margin)
}

/// Lengthen a straight paper stroke by `overshoot` past each end, along its own direction; with
/// no `overshoot`, whether its ends are apart. The ends may lie anywhere finite.
///
/// # Errors
/// Returns an error for non-finite input or output, an out-of-range `overshoot`, or ends that
/// coincide.
pub fn extend(a: [f64; 2], b: [f64; 2], overshoot: f64) -> crate::Result<([f64; 2], [f64; 2])> {
    crate::paper_gaps::extend(a, b, overshoot)
}

/// [`extend`] with its own overshoot past each end: past `a`, then past `b`.
///
/// # Errors
/// As [`extend`], for either overshoot.
pub fn extend_ends(a: [f64; 2], b: [f64; 2], overshoot: [f64; 2]) -> crate::Result<([f64; 2], [f64; 2])> {
    crate::paper_gaps::extend_ends(a, b, overshoot)
}
