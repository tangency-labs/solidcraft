//! Points held on the extension of a line (#44756). A point on a line is held to the line's whole
//! length, not only to the piece drawn, so where two almost parallel lines meet can be far away
//! from both: a solution, but one to say.

use crate::{ConstraintKind, CurveKind, Sketch};
use cad_values::Vec2;

/// Nearer an end than this (mm) a point is on it: what the solver leaves a met constraint off by.
const ON_THE_END: f64 = 1e-6;

/// A point a constraint holds on a line, past one of the line's ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PastEnd {
    /// The constraint, the point it holds and the line, by index.
    pub constraint: usize,
    pub point: usize,
    pub line: usize,
    /// The end the point is past (a point's index) and where that is.
    pub end: usize,
    pub end_at: Vec2,
    /// How far past it, along the line (mm).
    pub by: f64,
}

/// Every point of `sk` that a constraint holds on a line, but past the end of what is drawn of it.
/// An infinite line has no ends.
pub fn past_ends(sk: &Sketch) -> Vec<PastEnd> {
    let past = |(constraint, c): (usize, &crate::Constraint)| -> Option<PastEnd> {
        let ConstraintKind::PointOnCurve { p, c: line } = c.kind else { return None };
        let curve = sk.curves.get(line).filter(|c| !c.infinite)?;
        let CurveKind::Line { a, b } = curve.kind else { return None };
        let ends = [sk.point(a)?, sk.point(b)?];
        let (which, by) = cad_geom::loop_lines::past_end(sk.point(p)?, ends)?;
        let (end, end_at) = if which == 0 { (a, ends[0]) } else { (b, ends[1]) };
        (by > ON_THE_END).then_some(PastEnd { constraint, point: p, line, end, end_at, by })
    };
    sk.constraints.iter().enumerate().filter_map(past).collect()
}
