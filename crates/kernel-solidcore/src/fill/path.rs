//! Patch on a closed loop of 3D sketch curves that lies in no plane (#34059): the fill of
//! [`super`], run on the loop's own curves instead of a body's edges.
//!
//! Each piece of the path (one sketch curve) becomes one edge: its exact spans
//! ([`crate::point_path::path_segs_by_piece`]) as one clamped B-spline (rational where a span
//! is, an arc's), the spans joined end to end with knots of full multiplicity between them so
//! each span keeps its exact shape, or a line where the piece is one. Where a piece's spans are
//! of different degrees each span is an edge of its own. Neighbouring pieces' ends are snapped to
//! the corner they share (their midpoint), which moves the curves by half the gap at most; a gap
//! larger than the fill's own face tolerance is refused, since the face is held to its edges only
//! that closely. The edges are the wire edges of a record with no faces, and the fill runs on
//! that record exactly as it runs on a loop of a body's edges (`fill_chain`): the loop's plane
//! when it lies in one, else the height field over its best-fit plane, else the general fill.
//! The face and its edges are all new: the result carries no history.

use solidcore_record::Vec3;
use solidcore_record::brep as b;
use solidcraft_geom::bspline::CurveN;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::point_path::PointPath;
use crate::{KernelError, PathSeg, Result};

/// Most edges a loop of curves may make: as many as a loop of a body's edges may have picks.
const MAX_LOOP_EDGES: usize = 10_000;

/// One edge of the loop: a line, or a clamped homogeneous NURBS (`[x·w, y·w, z·w, w]`).
enum Edge {
    Line(Vec3, Vec3),
    Nurbs(CurveN<4>),
}

impl Edge {
    fn start(&self) -> Option<Vec3> {
        match self {
            Edge::Line(a, _) => Some(*a),
            Edge::Nurbs(c) => c.ctrl.first().and_then(|h| point(*h)),
        }
    }

    fn end(&self) -> Option<Vec3> {
        match self {
            Edge::Line(_, z) => Some(*z),
            Edge::Nurbs(c) => c.ctrl.last().and_then(|h| point(*h)),
        }
    }

    /// The edge with its start moved to `p` (a clamped curve starts at its first control point).
    fn set_start(&mut self, p: Vec3) {
        match self {
            Edge::Line(a, _) => *a = p,
            Edge::Nurbs(c) => {
                if let Some(h) = c.ctrl.first_mut() {
                    *h = weighted(p, h[3]);
                }
            }
        }
    }

    fn set_end(&mut self, p: Vec3) {
        match self {
            Edge::Line(_, z) => *z = p,
            Edge::Nurbs(c) => {
                if let Some(h) = c.ctrl.last_mut() {
                    *h = weighted(p, h[3]);
                }
            }
        }
    }

    /// The record curve and its interval.
    fn record(&self) -> Result<(b::Curve, [f64; 2])> {
        let arr = |p: Vec3| [p.x, p.y, p.z];
        match self {
            Edge::Line(a, z) => Ok((b::Curve::Line { start: arr(*a), end: arr(*z) }, [0.0, 1.0])),
            Edge::Nurbs(c) => {
                let domain = [c.knots.get(c.degree).copied(), c.knots.len().checked_sub(c.degree + 1).and_then(|i| c.knots.get(i).copied())];
                let [Some(lo), Some(hi)] = domain else { return Err(KernelError::Failed("patch: a loop curve's knots".into())) };
                let curve = if c.ctrl.iter().all(|h| h[3] == 1.0) {
                    b::Curve::Spline { knots: c.knots.clone(), points: c.ctrl.iter().map(|h| [h[0], h[1], h[2]]).collect() }
                } else {
                    b::Curve::RationalSpline { knots: c.knots.clone(), homogeneous: c.ctrl.clone() }
                };
                Ok((curve, [lo, hi]))
            }
        }
    }
}

/// The point of a homogeneous control point.
fn point(h: [f64; 4]) -> Option<Vec3> {
    (h[3] > 0.0).then(|| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))
}

/// `p` as a homogeneous control point of weight `w`.
fn weighted(p: Vec3, w: f64) -> [f64; 4] {
    [p.x * w, p.y * w, p.z * w, w]
}

/// One face (or the general fill's patches) filling the closed `path` of 3D sketch curves, its
/// edges the curves themselves (module docs).
///
/// # Errors
/// The path is empty or does not close within the fill's tolerance, a curve cannot be made
/// exact, or the fill's own refusal (a loop it does not fill yet).
pub fn patch_path(path: &PointPath) -> Result<Body> {
    let segs = crate::point_path::path_segs_by_piece(path)?;
    let mut edges: Vec<Edge> = Vec::new();
    let mut rest: &[(PathSeg, usize)] = &segs;
    while let Some(&(_, piece)) = rest.first() {
        let n = rest.iter().take_while(|(_, p)| *p == piece).count();
        let (run, after) = rest.split_at(n);
        edges.extend(piece_edges(run)?);
        rest = after;
        if edges.len() > MAX_LOOP_EDGES {
            return Err(KernelError::Invalid(format!("a patch on curves takes at most {MAX_LOOP_EDGES} pieces of curve")));
        }
    }
    if edges.is_empty() {
        return Err(KernelError::Invalid("a patch needs a closed loop of curves".into()));
    }
    // The corner before each edge: the middle of the ends meeting there, and how far apart they are.
    let mut corners: Vec<(Vec3, f64)> = Vec::new();
    let mut before = edges.last().and_then(Edge::end);
    for e in &edges {
        let (Some(end), Some(start)) = (before, e.start()) else { return Err(KernelError::Invalid("a loop curve has a bad end".into())) };
        corners.push(((end + start) * 0.5, end.dist(start)));
        before = e.end();
    }
    for (k, e) in edges.iter_mut().enumerate() {
        if let Some(&(c, _)) = corners.get(k) {
            e.set_start(c);
        }
        if let Some(&(c, _)) = corners.get(k + 1).or(corners.first()) {
            e.set_end(c);
        }
    }
    // The record: one vertex per corner, one wire edge per curve from its corner to the next.
    let mut record = crate::body::empty_record();
    for &(c, _) in &corners {
        record.vertices.push(b::Vertex { point: [c.x, c.y, c.z], tolerance: solidcraft_geom::LINEAR_TOL });
    }
    let count = u32::try_from(edges.len()).map_err(|_| KernelError::Invalid("too many loop curves".into()))?;
    for (k, e) in (0..count).zip(&edges) {
        let (curve, interval) = e.record()?;
        let next = if k + 1 == count { 0 } else { k + 1 };
        record.edges.push(b::Edge { curve, nurbs: None, interval, vertices: [k, next], tolerance: solidcraft_geom::LINEAR_TOL, uses: Vec::new() });
    }
    let carrier = Body::bare(record.clone(), None);
    let tol = super::face_tolerance(&carrier);
    let gap = corners.iter().map(|(_, g)| *g).fold(0.0, f64::max);
    if gap > tol {
        return Err(KernelError::Invalid(format!(
            "the loop's curves do not meet end to end: a gap of {gap:.6} mm at a corner (at most {tol:.6} mm)"
        )));
    }
    let chain: Vec<(usize, bool)> = (0..edges.len()).map(|e| (e, true)).collect();
    Ok(super::fill_chain(&carrier, &record, &chain, 0.0)?.without_history())
}

/// The edges of one piece's spans: one line, one B-spline of its joined spans, or (spans of
/// different degrees) an edge per span.
fn piece_edges(run: &[(PathSeg, usize)]) -> Result<Vec<Edge>> {
    if let [(PathSeg::Line { a, b }, _)] = run {
        return Ok(vec![Edge::Line(*a, *b)]);
    }
    let spans: Vec<CurveN<4>> = run.iter().map(|(s, _)| crate::loft_rails::path_seg_nurbs(s)).collect::<Result<_>>()?;
    let degree = spans.first().map(|c| c.degree);
    if spans.iter().any(|c| Some(c.degree) != degree) {
        return Ok(spans.into_iter().map(Edge::Nurbs).collect());
    }
    let mut joined: Option<CurveN<4>> = None;
    for (k, span) in spans.into_iter().enumerate() {
        let span = on_unit_span(span, k as f64)?;
        joined = Some(match joined {
            None => span,
            Some(c) => join(c, span)?,
        });
    }
    Ok(joined.map(Edge::Nurbs).into_iter().collect())
}

/// `c` with its knots mapped affinely onto `[at, at + 1]`.
fn on_unit_span(mut c: CurveN<4>, at: f64) -> Result<CurveN<4>> {
    let lo = c.knots.get(c.degree).copied();
    let hi = c.knots.len().checked_sub(c.degree + 1).and_then(|i| c.knots.get(i).copied());
    let (Some(lo), Some(hi)) = (lo, hi) else { return Err(KernelError::Failed("patch: a loop span's knots".into())) };
    if !(hi > lo) {
        return Err(KernelError::Invalid("a loop curve has a span of no length".into()));
    }
    for t in &mut c.knots {
        *t = at + (*t - lo) / (hi - lo);
    }
    Ok(c)
}

/// The clamped curve `a` followed by the clamped curve `b` of the same degree, `b` starting
/// where `a` ends in parameter: `a`'s knots but its last, `b`'s after its first `degree + 1`, so
/// the joint keeps `degree` knots (each span exactly as it was, meeting in a point). `b`'s
/// weights are scaled so its first equals `a`'s last (scaling all of a rational curve's weights
/// leaves the curve), and that shared control point is `a`'s last.
fn join(mut a: CurveN<4>, b: CurveN<4>) -> Result<CurveN<4>> {
    let bad = || KernelError::Failed("patch: joining a loop curve's spans".into());
    let (Some(last), Some(first)) = (a.ctrl.last().copied(), b.ctrl.first().copied()) else { return Err(bad()) };
    if !(first[3] > 0.0) {
        return Err(bad());
    }
    let s = last[3] / first[3];
    a.knots.pop();
    a.knots.extend(b.knots.iter().skip(b.degree + 1));
    a.ctrl.extend(b.ctrl.iter().skip(1).map(|h| [h[0] * s, h[1] * s, h[2] * s, h[3] * s]));
    if a.knots.len() != a.ctrl.len() + a.degree + 1 {
        return Err(bad());
    }
    Ok(a)
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
