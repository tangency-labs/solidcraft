//! Patch on a closed loop of 3D sketch curves that lies in no plane (#34059): the fill of
//! [`super`], run on the loop's own curves instead of a body's edges.
//!
//! Each piece of the path (one sketch curve) becomes one edge: its exact spans
//! ([`crate::point_path::path_segs_by_piece`]) as one clamped B-spline (rational where a span
//! is, an arc's) joined as a loft section's piece across several spans is, or a line where the
//! piece is one. Neighbouring pieces' ends are snapped to the corner they share (their midpoint),
//! which moves the curves by half the gap; a gap over twice the fill's face tolerance is refused,
//! since the face is held to its edges only that closely. The edges are the wire edges of a record with no faces, and the fill runs on
//! that record exactly as it runs on a loop of a body's edges (`fill_chain`): the loop's plane
//! when it lies in one, else the height field over its best-fit plane, else the general fill.
//! The face and its edges are all new: the result carries no history.

use solidcore_record::Vec3;
use solidcore_record::brep as b;
use solidcraft_geom::bspline::CurveN;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::{EdgeOrigin, EdgeProv};
use crate::point_path::PointPath;
use crate::{KernelError, PathSeg, Result};

/// Most curves a loop may have: as many as a loop of a body's edges may have picks.
const MAX_LOOP_EDGES: usize = 10_000;

/// One edge of the loop: a line, or a clamped homogeneous NURBS (`[x·w, y·w, z·w, w]`).
enum Edge {
    Line(Vec3, Vec3),
    Nurbs(CurveN<4>),
}

impl Edge {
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

/// `p` as a homogeneous control point of weight `w`.
fn weighted(p: Vec3, w: f64) -> [f64; 4] {
    [p.x * w, p.y * w, p.z * w, w]
}

/// One face (or the general fill's patches) filling the closed `path` of 3D sketch curves, its
/// edges the curves themselves, one per piece (module docs).
///
/// # Errors
/// The path is empty or does not close within the fill's tolerance, a curve cannot be made
/// exact, the crown is out of range, or the fill's own refusal (a loop it does not fill yet; a
/// crown on a loop that bounds no height field). `crown` fills the middle of a fitted face as
/// [`crate::patch_edges_crowned`]'s does; a loop lying in a plane is its plane whatever the crown.
pub fn patch_path(path: &PointPath, crown: f64) -> Result<Body> {
    patch_path_from(path, crown).map(|(body, _)| body)
}

/// [`patch_path`], with the piece of `path` each edge of the face is (`None` for an edge that is none
/// of them, between two faces of a fill that has several).
///
/// # Errors
/// As [`patch_path`].
pub fn patch_path_from(path: &PointPath, crown: f64) -> Result<(Body, Vec<Option<usize>>)> {
    if !(solidcraft_geom::fill::MIN_CROWN..=solidcraft_geom::fill::MAX_CROWN).contains(&crown) {
        return Err(KernelError::Invalid("a patch's crown must be between -0.9 and 3".into()));
    }
    if path.pieces.is_empty() || path.pieces.len() > MAX_LOOP_EDGES {
        return Err(KernelError::Invalid(format!("a patch on curves needs a closed loop of 1 to {MAX_LOOP_EDGES} curves")));
    }
    // The corner before each piece: the middle of the ends meeting there, and how far apart they
    // are, read off the pieces as drawn (the segments snap a polyline onto the piece before it).
    let ends = |p: &crate::point_path::PointPiece| {
        let pts = crate::point_path::piece_points(p);
        pts.first().copied().zip(pts.last().copied())
    };
    let mut corners: Vec<(Vec3, f64)> = Vec::new();
    let mut before = path.pieces.last().and_then(ends).map(|(_, z)| z);
    for piece in &path.pieces {
        let (Some(end), Some((start, last))) = (before, ends(piece)) else { return Err(KernelError::Invalid("a loop curve has no points".into())) };
        corners.push(((end + start) * 0.5, end.dist(start)));
        before = Some(last);
    }
    let mut runs: Vec<Vec<PathSeg>> = vec![Vec::new(); path.pieces.len()];
    for (seg, k) in crate::point_path::path_segs_by_piece(path)? {
        if let Some(run) = runs.get_mut(k) {
            run.push(seg);
        }
    }
    let edges: Vec<Edge> = runs.iter().map(|run| piece_edge(run)).collect::<Result<_>>()?;
    let mut edges = edges;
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
    // Snapping moves a curve's end by half the gap: up to the face tolerance, the distance the
    // face is held to its edges anyway, so a gap up to twice it.
    let tol = super::face_tolerance(&carrier);
    let gap = corners.iter().map(|(_, g)| *g).fold(0.0, f64::max);
    if gap > 2.0 * tol {
        return Err(KernelError::Invalid(format!(
            "the loop's curves do not meet end to end: a gap of {gap:.6} mm at a corner (at most {:.6} mm)",
            2.0 * tol
        )));
    }
    let chain: Vec<(usize, bool)> = (0..edges.len()).map(|e| (e, true)).collect();
    let made = super::fill_chain(&carrier, &record, &chain, crown, None)?;
    // The carrier's edge k is the path's piece k.
    let piece = |edge: &EdgeProv| match edge.origins.as_slice() {
        [EdgeOrigin::Edge { edge, .. }] => Some(*edge),
        _ => None,
    };
    let from = made.history().map(|history| history.edges.iter().map(piece).collect()).unwrap_or_default();
    Ok((made.without_history(), from))
}

/// The edge of one piece's segments: a line, one segment's exact NURBS, or the segments' rational
/// Bézier pieces joined into the one B-spline they are (raised to one degree,
/// `solidcore_ops::sweep::join_loft_piece_parts`), as a loft section's piece across several spans
/// is. Parts of one circle or line are first that curve.
fn piece_edge(run: &[PathSeg]) -> Result<Edge> {
    let parts = cad_geom::space_section::one_curve_runs(run);
    match parts.as_slice() {
        [] => Err(KernelError::Invalid("a loop curve has no length".into())),
        [PathSeg::Line { a, b }] => Ok(Edge::Line(*a, *b)),
        [one] => Ok(Edge::Nurbs(crate::loft_rails::path_seg_nurbs(one)?)),
        _ => {
            let bad = || KernelError::Invalid("a loop curve's pieces do not join into one curve".into());
            let mut pieces: Vec<Vec<[f64; 4]>> = Vec::new();
            for part in &parts {
                let beziers = cad_geom::space_section::span_beziers(part).ok_or_else(bad)?;
                pieces.extend(beziers.iter().map(|b| b.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect()));
            }
            let joined = solidcore_ops::sweep::join_loft_piece_parts(&pieces).map_err(|_| bad())?;
            let solidcore_ops::sweep::Curve::Nurbs { degree, points, knots } = joined else { return Err(bad()) };
            Ok(Edge::Nurbs(CurveN { degree, knots, ctrl: points.iter().map(|q| weighted(Vec3::new(q[0], q[1], q[2]), q[3])).collect() }))
        }
    }
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
