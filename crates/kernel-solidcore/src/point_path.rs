//! Sweep paths through 3D sketch curves ([`PointPath`]): drawn 3D splines, which the kernel gets
//! as their fit points and so exactly ([`solidcraft_geom::catmull_rom`]); curves it holds
//! exactly as path segments (sketch curves, body edges: [`edge_path`]); and polylines (curves
//! that reach it only as points: projected onto a face, intersection and iso curves). SMLib
//! follows the path's segments ([`path_segs`]), each free-form span exactly as a
//! [`PathSeg::Bezier`] ([`SpaceBezier`]); [`point_path_points`] is its polyline, for what takes
//! points (rails, curve networks).
//!
//! Reading a body edge's path as one straight line is here too ([`edge_line`]), since it is the
//! same segments: an app that selects the edges running parallel to one asks which edge is
//! straight and which way it runs, and whether two directions run parallel
//! ([`cad_geom::affine::directions_parallel`]).

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel};
use cad_geom::det::DetMath;
use solidcore_record::brep;
use solidcore_record::{MAX_BEZIER_DEGREE, Plane, Region2, Vec3};
use solidcraft_geom::bspline::{HPoint, segment};
use solidcraft_geom::catmull_rom;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::op_values::SpaceLoftPoint;

use crate::body::Body;
use crate::{KernelError, PathSeg, Result, SweepOptions};

/// A sweep path through 3D sketch curves and its pieces: kernel-api's
/// [`solidcraft_kernel_api::PointPath`] and [`solidcraft_kernel_api::PointPiece`] (a curve the
/// kernel holds exactly is [`PointPiece::Spans`] of [`PathSeg`]s: a sketch curve,
/// [`PathSeg::of_sketch`], or a body edge, [`edge_path`]).
pub use solidcraft_kernel_api::{PointPath, PointPiece};

/// How short (mm) a polyline's step is to be no line of its path.
const NO_LENGTH: f64 = 1e-9;

/// The piece's points in its direction of travel: the polyline, or the spline's samples
/// ([`catmull_rom::samples`]).
pub fn piece_points(piece: &PointPiece) -> Vec<Vec3> {
    match piece {
        PointPiece::Polyline(pts) => pts.clone(),
        PointPiece::Spline { fit, reversed } => {
            let mut pts = catmull_rom::samples(fit);
            if *reversed {
                pts.reverse();
            }
            pts
        }
        PointPiece::Spans(segs) => {
            let mut pts: Vec<Vec3> = segs.first().map(PathSeg::start).into_iter().collect();
            for s in segs {
                pts.extend(s.points_after_start(1e-2));
            }
            pts
        }
    }
}

/// The piece's exact segments in the direction of travel: a spline of three or more fit points
/// as its spans ([`PathSeg::Bezier`]), a curve held exactly as its segments; `None` for a
/// polyline (and a spline of one or two points, a point or a line).
pub fn piece_spans(piece: &PointPiece) -> Result<Option<Vec<PathSeg>>> {
    let (fit, reversed) = match piece {
        PointPiece::Spline { fit, reversed } => (fit, reversed),
        PointPiece::Spans(segs) => return Ok(Some(segs.clone())),
        PointPiece::Polyline(_) => return Ok(None),
    };
    let spans = catmull_rom::beziers(fit).ok_or_else(|| KernelError::Invalid("the 3D sketch spline is not finite".into()))?;
    if spans.is_empty() {
        return Ok(None);
    }
    let seg =
        |p: [Vec3; 4]| SpaceBezier::cubic(p).map(PathSeg::Bezier).ok_or_else(|| KernelError::Invalid("the 3D sketch spline is not finite".into()));
    Ok(Some(if *reversed {
        spans.into_iter().rev().map(|[a, b, c, d]| seg([d, c, b, a])).collect::<Result<_>>()?
    } else {
        spans.into_iter().map(seg).collect::<Result<_>>()?
    }))
}

/// The path as one polyline: the first piece's points, then each next piece's after its first
/// (where the one before ended).
pub fn point_path_points(path: &PointPath) -> Vec<Vec3> {
    point_path_points_at_planes(path, &[])
}

/// [`point_path_points`], also inserting exact interior crossing points where curved pieces meet
/// any plane `(origin, normal)` in `planes` (#35852).
pub fn point_path_points_at_planes(path: &PointPath, planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    if planes.is_empty() {
        let mut chain: Vec<Vec3> = Vec::new();
        for p in &path.pieces {
            let pts = piece_points(p);
            if chain.is_empty() {
                chain = pts;
            } else {
                chain.extend(pts.into_iter().skip(1));
            }
        }
        return chain;
    }
    let mut chain: Vec<Vec3> = Vec::new();
    for p in &path.pieces {
        let pts = match p {
            PointPiece::Polyline(_) => piece_points(p),
            PointPiece::Spans(segs) => {
                let mut out: Vec<Vec3> = segs.first().map(PathSeg::start).into_iter().collect();
                for s in segs {
                    out.extend(s.points_after_start_at_planes(1e-2, planes));
                }
                out
            }
            PointPiece::Spline { .. } => match piece_spans(p) {
                Ok(Some(spans)) if spans.iter().any(|s| planes.iter().any(|&(o, n)| !s.plane_crossings(o, n).is_empty())) => {
                    let mut out: Vec<Vec3> = spans.first().map(PathSeg::start).into_iter().collect();
                    for s in &spans {
                        out.extend(s.points_after_start_with_steps_at_planes(catmull_rom::SPAN_SAMPLES, 1e-2, planes));
                    }
                    out
                }
                _ => piece_points(p),
            },
        };
        if chain.is_empty() {
            chain = pts;
        } else {
            chain.extend(pts.into_iter().skip(1));
        }
    }
    chain
}

/// [`point_path_points`], each point with the piece of the path it is on and the fraction of that
/// piece there ([`SpaceLoftPoint`]). Where two pieces meet, the point is the end of the first. A
/// point is only ever looked for on the span it was made from, so the work grows with the number
/// of points, not with points times spans: a drawn spline's samples are at even steps of each
/// span's own parameter, a polyline's points are its lines' ends, and a point inside any other
/// span is found on that span.
///
/// # Errors
/// A piece with a point that is not finite, or a span that does not evaluate.
pub fn point_path_outline(path: &PointPath) -> Result<Vec<SpaceLoftPoint>> {
    let mut out: Vec<SpaceLoftPoint> = Vec::new();
    for (piece, p) in path.pieces.iter().enumerate() {
        let points: Vec<(Vec3, f64)> = match p {
            PointPiece::Spline { fit, .. } if fit.len() > 2 => {
                let pts = piece_points(p);
                let steps = pts.len().saturating_sub(1).max(1) as f64;
                pts.into_iter().enumerate().map(|(i, at)| (at, i as f64 / steps)).collect()
            }
            PointPiece::Spline { .. } | PointPiece::Polyline(_) => {
                let pts = piece_points(p);
                // The lines a polyline is lofted as leave out its steps of no length.
                let lines = pts.windows(2).filter(|w| w[0].dist(w[1]) > NO_LENGTH).count().max(1) as f64;
                let mut before = 0usize;
                let mut from = pts.first().copied();
                pts.into_iter()
                    .map(|at| {
                        before += usize::from(from.is_some_and(|f| f.dist(at) > NO_LENGTH));
                        from = Some(at);
                        (at, before as f64 / lines)
                    })
                    .collect()
            }
            PointPiece::Spans(spans) => {
                let n = spans.len().max(1) as f64;
                let mut pts: Vec<(Vec3, f64)> = spans.first().map(|s| (s.start(), 0.0)).into_iter().collect();
                for (i, span) in spans.iter().enumerate() {
                    let after = span.points_after_start(1e-2);
                    let last = after.len().saturating_sub(1);
                    for (j, at) in after.into_iter().enumerate() {
                        let t = if j == last { 1.0 } else { fraction_on_span(span, at)? };
                        pts.push((at, (i as f64 + t) / n));
                    }
                }
                pts
            }
        };
        if !points.iter().all(|(at, _)| at.is_finite()) {
            return Err(KernelError::Invalid("the sweep path has a bad point".into()));
        }
        let skip = usize::from(!out.is_empty());
        out.extend(points.into_iter().skip(skip).map(|(at, fraction)| SpaceLoftPoint { at, piece, fraction }));
    }
    Ok(out)
}

/// The fraction of `span`'s own parameter nearest `at` (solidcore's `space_loft_curve_fraction`).
fn fraction_on_span(span: &PathSeg, at: Vec3) -> Result<f64> {
    solidcore_ops::sweep::space_loft_curve_fraction(std::slice::from_ref(span), at.into())
        .ok()
        .flatten()
        .map(|(t, _)| t)
        .ok_or_else(|| KernelError::Invalid("a segment of the path does not evaluate".into()))
}

/// The path as segments: each spline span exactly ([`PathSeg::Bezier`]), each polyline as the
/// lines between its points, starting where the piece before it ended (as
/// [`point_path_points`] chains them).
pub fn path_segs(path: &PointPath) -> Result<Vec<PathSeg>> {
    Ok(path_segs_by_piece(path)?.into_iter().map(|(s, _)| s).collect())
}

/// [`path_segs`], each with the index of the piece (the drawn 3D sketch curve) it comes from.
pub(crate) fn path_segs_by_piece(path: &PointPath) -> Result<Vec<(PathSeg, usize)>> {
    let mut out: Vec<(PathSeg, usize)> = Vec::new();
    for (k, piece) in path.pieces.iter().enumerate() {
        if let Some(spans) = piece_spans(piece)? {
            out.extend(spans.into_iter().map(|s| (s, k)));
            continue;
        }
        let mut pts = piece_points(piece);
        // A point that is not finite is refused, as the points sweep refuses it: the length
        // test below would drop the lines beside it and leave a shorter path.
        if !pts.iter().all(|p| p.is_finite()) {
            return Err(KernelError::Invalid("the sweep path has a bad point".into()));
        }
        if let (Some(end), Some(first)) = (out.last().map(|(s, _)| s.end()), pts.first_mut()) {
            *first = end;
        }
        out.extend(pts.windows(2).filter(|w| w[0].dist(w[1]) > NO_LENGTH).map(|w| (PathSeg::Line { a: w[0], b: w[1] }, k)));
    }
    Ok(out)
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines (through SMLib).
pub fn sweep_point_path_with(plane: &Plane, region: &Region2, path: &PointPath, ctl: &SweepOptions) -> Result<Body> {
    ctl.check()?;
    crate::sweep_path::smlib_sweep_points(plane, region, path, ctl)
}

/// The point a fraction `t` of the way along `path` (its segments end to end) by arc length, and
/// the unit direction of travel there: 0 is where the path starts, 1 where it ends. Each
/// segment's length and its point at a length are exact ([`PathSeg::length`],
/// [`PathSeg::along`]): closed forms for lines and arcs, the arc-length parameter of a free-form
/// span. A `t` outside 0…1 is refused: the path does not go on past its ends.
pub fn along_path(path: &[PathSeg], t: f64) -> Result<(Vec3, Vec3)> {
    if !(0.0..=1.0).contains(&t) {
        return Err(KernelError::Invalid(format!("t is {t}: a point along a path is 0 (its start) to 1 (its end) of the way along it")));
    }
    let bad = || KernelError::Invalid("a segment of the path does not evaluate".into());
    let lengths: Vec<f64> = path.iter().map(|s| s.length().ok_or_else(bad)).collect::<Result<_>>()?;
    let total: f64 = lengths.iter().sum();
    if !(total > 0.0 && total.is_finite()) {
        return Err(KernelError::Invalid("the path has no length".into()));
    }
    let mut left = t * total;
    let live = || path.iter().zip(&lengths).filter(|(_, l)| **l > 0.0);
    let last = live().next_back().ok_or_else(bad)?;
    for (seg, &l) in live() {
        if left <= l || std::ptr::eq(seg, last.0) {
            return seg.along((left / l).min(1.0)).ok_or_else(bad);
        }
        left -= l;
    }
    Err(bad())
}

/// Most segments one edge's curve may give a path.
const MAX_EDGE_SEGS: usize = 1000;

/// Most spans one B-spline may give a path. The kernel refines a helix past 1000 spans to hold
/// its tolerance: 10,451 spans for 1e-6 at radius 5 over 124.25 turns (`HELIX_SPAN_LIMIT` in
/// solidcore's `b_spline_curve_n_lib.rs`). [`crate::helix_curve`] asks for a millionth of the
/// size, 5 times looser there, and the count goes with the tolerance's fourth root: about 7,000
/// at its most turns. This is twice that.
const MAX_SPLINE_SPANS: usize = 1 << 14;

/// Edge `edge` of `body` (its index in the body's edge order) as the path segments that are its
/// curve exactly, from its start vertex to its end: a line, an arc, rational quadratic spans of
/// an ellipse, the lines of a polyline, the Bézier spans of a B-spline between its knots. An
/// intersection curve, which the record holds only as its surfaces and a leader near it, is
/// refused.
pub fn edge_path(body: &Body, edge: usize) -> Result<Vec<PathSeg>> {
    crate::native::refuse_mesh(body)?;
    let record = body.try_record()?;
    let e = record.edges.get(edge).ok_or_else(|| KernelError::Invalid(format!("the body has no edge {edge}")))?;
    curve_path(e.parameters(), e.interval)
}

/// The sketch segments `segs` on `plane` projected along `direction` (pointing from them toward
/// the face) onto the face of `body` at `face_at`, as the record curves SMLib's projection makes
/// (one per piece of the projection that stays on the face), each on its interval.
pub fn project_onto_face(
    body: &Body,
    face_at: Vec3,
    plane: &Plane,
    segs: &[solidcore_record::Seg2],
    direction: Vec3,
) -> Result<Vec<(brep::Curve, [f64; 2])>> {
    if !(face_at.is_finite() && direction.is_finite() && direction.len() > 1e-12) || segs.is_empty() || segs.len() > 4096 {
        return Err(KernelError::Invalid("curve projection: a point, a direction and 1…4096 curves".into()));
    }
    crate::smlib_sweeps::project_onto_face(body, face_at, plane, segs, direction)
}

/// The path spans `path` (pieces of sketch curves, or curves in space such as a 3D sketch's)
/// projected along `direction` onto the face of `body` at `face_at`, as [`project_onto_face`].
pub fn project_path_onto_face(body: &Body, face_at: Vec3, path: &[PathSeg], direction: Vec3) -> Result<Vec<(brep::Curve, [f64; 2])>> {
    if !(face_at.is_finite() && direction.is_finite() && direction.len() > 1e-12) || path.is_empty() || path.len() > 4096 {
        return Err(KernelError::Invalid("curve projection: a point, a direction and 1…4096 curves".into()));
    }
    crate::smlib_sweeps::project_path_onto_face(body, face_at, path, direction)
}

/// The path spans `path` dropped onto the face of `body` at `face_at` along the face's own
/// normal: each point goes to its foot on the face's surface (its nearest point there), as the
/// record curves SMLib's surface drop makes, each on its interval.
pub fn drop_path_onto_face(body: &Body, face_at: Vec3, path: &[PathSeg]) -> Result<Vec<(brep::Curve, [f64; 2])>> {
    if !face_at.is_finite() || path.is_empty() || path.len() > 4096 {
        return Err(KernelError::Invalid("curve drop along the face's normal: a point and 1…4096 curves".into()));
    }
    crate::smlib_sweeps::drop_path_onto_face(body, face_at, path)
}

/// One piece of a projection onto a face ([`project_past_face`]) and its continuation past the
/// face's edges.
#[derive(Debug, Clone, PartialEq)]
pub struct PastFace {
    /// The projection onto the face, cut at its edges, as [`project_onto_face`] gives it.
    pub on_face: Vec<(brep::Curve, [f64; 2])>,
    /// The same projection continued past the face's edges on the face's surface extended,
    /// holding every curve of [`PastFace::on_face`]; `None` where it cannot be continued.
    pub whole: Option<(brep::Curve, [f64; 2])>,
    /// The continuation stops short of the curve's end, where the surface's extension ends.
    pub cut: bool,
}

/// [`project_path_onto_face`] with each piece on the face continued past the face's edges on the
/// face's surface extended, untrimmed, until the curve ends or the projection turns round the
/// surface's outline seen along `direction` (solidcore's `sweep::past_face`).
pub fn project_past_face(body: &Body, face_at: Vec3, path: &[PathSeg], direction: Vec3) -> Result<Vec<PastFace>> {
    if !(face_at.is_finite() && direction.is_finite() && direction.len() > 1e-12) || path.is_empty() || path.len() > 4096 {
        return Err(KernelError::Invalid("curve projection: a point, a direction and 1…4096 curves".into()));
    }
    crate::smlib_sweeps::project_past_face(body, face_at, path, direction)
}

/// The parameters inside `interval` where the record curve `curve` (a curve
/// [`project_onto_face`] made), seen along `direction`, turns back on itself: where it crosses
/// the outline of the face it lies on, seen that way, from the side the projection meets first to
/// the side behind. Ascending; a curve whose tangent is not held (a traced intersection) gives
/// none. Refused when the turns could not all be isolated.
pub fn projection_folds(curve: &brep::Curve, interval: [f64; 2], direction: Vec3) -> Result<Vec<f64>> {
    let eval = solidcore_ops::eval_curve::ExactCurve::new(curve).map_err(|_| KernelError::Invalid("projected curve: it does not evaluate".into()))?;
    let [a, b] = interval;
    eval.folds_along([a.min(b), a.max(b)], direction)
        .ok_or_else(|| KernelError::Invalid("projected curve: where it turns behind the face could not be found".into()))
}

/// A curve [`project_onto_face_with_turns`] made.
#[derive(Debug, Clone, PartialEq)]
pub struct Turning {
    pub curve: brep::Curve,
    pub interval: [f64; 2],
    /// The parameters inside `interval`, ascending, where the curve, seen along the projection,
    /// turns back on itself: where it crosses the outline of the face's surface seen that way, from
    /// the side the projection meets first to the side behind, or back.
    pub turns: Vec<f64>,
}

/// [`project_onto_face`], each curve with its turns. They are told on the curve that was
/// projected as well as on the fitted projection, which need not turn back exactly anywhere
/// (solidcore's `sweep::past_face::turns`).
pub fn project_onto_face_with_turns(body: &Body, face_at: Vec3, path: &[PathSeg], direction: Vec3) -> Result<Vec<Turning>> {
    if !(face_at.is_finite() && direction.is_finite() && direction.len() > 1e-12) || path.is_empty() || path.len() > 4096 {
        return Err(KernelError::Invalid("curve projection: a point, a direction and 1…4096 curves".into()));
    }
    crate::smlib_sweeps::project_onto_face_with_turns(body, face_at, path, direction)
}

/// Whether `body` hides the middle of `piece` (a curve [`project_past_face`] made on face `face`)
/// from `source`, the plane of the curve projected along unit `direction`: the line through it meets
/// the body between the two, decided on the exact faces. The curve's own meeting is the one on
/// `face` nearest its middle. A meeting within `on_source` of the plane on another face is the face
/// the source lies on, which the projection goes on through. A line that runs in the plane starts
/// outside the body. `false` where the line misses `face`.
pub fn projection_hidden(body: &Body, face: usize, source: &Plane, piece: &(brep::Curve, [f64; 2]), direction: Vec3, on_source: f64) -> Result<bool> {
    let InFront { own, other } = in_front(body, face, source, piece, direction, on_source)?;
    Ok(own || other)
}

/// [`projection_hidden`] by other faces of `body` alone: `false` too where `face` itself is met
/// before the piece, as the near side of a ring is before its far one.
pub fn projection_behind_another_face(
    body: &Body,
    face: usize,
    source: &Plane,
    piece: &(brep::Curve, [f64; 2]),
    direction: Vec3,
    on_source: f64,
) -> Result<bool> {
    let InFront { own, other } = in_front(body, face, source, piece, direction, on_source)?;
    Ok(other && !own)
}

/// What a projection meets before a piece of its curve: the face it lies on, or another.
struct InFront {
    own: bool,
    other: bool,
}

/// What stands in front of the middle of `piece` ([`projection_hidden`]).
fn in_front(body: &Body, face: usize, source: &Plane, piece: &(brep::Curve, [f64; 2]), direction: Vec3, on_source: f64) -> Result<InFront> {
    let mid = middle(piece)?;
    let size = body.size().max(1e-9);
    let start = solidcore_ops::measure::line_plane_point(source, mid, direction).unwrap_or(mid - direction * (2.0 * size));
    let ahead = start.dist(mid);
    let hits = body.face_hits_by_ray(start.into(), direction.into())?;
    let at = hits.iter().filter(|h| h.face == face).map(|h| h.distance).min_by(|p, q| (p - ahead).abs().total_cmp(&(q - ahead).abs()));
    let Some(at) = at else { return Ok(InFront { own: false, other: false }) };
    let apart = size * 1e-6;
    let before = |h: &solidcraft_kernel_api::FaceHit| h.distance < at - apart;
    Ok(InFront {
        own: hits.iter().any(|h| before(h) && h.face == face),
        other: hits.iter().any(|h| before(h) && h.face != face && h.distance > on_source),
    })
}

/// The point halfway along the parameters of `piece`, a curve a projection made.
fn middle((curve, [a, b]): &(brep::Curve, [f64; 2])) -> Result<Vec3> {
    let bad = |what: &str| KernelError::Invalid(format!("projected curve: {what}"));
    let eval = solidcore_ops::eval_curve::ExactCurve::new(curve).map_err(|_| bad("it does not evaluate"))?;
    eval.point(0.5 * (a + b)).ok_or_else(|| bad("no middle point"))
}

/// Whether a projection along unit `direction` goes out of `body` through face `face` at the middle of
/// `piece`, a curve it made there: it meets the face from inside the material. Two pieces of one
/// projection between which the face's outline, seen along `direction`, lies differ in this.
/// `None` where the face has no normal there. The curve is fitted and lies up to some 1e-4 off the
/// face, farther than a point of the face may, so the normal is read where the line through its
/// middle meets the face.
pub fn projection_leaves_body(body: &Body, face: usize, piece: &(brep::Curve, [f64; 2]), direction: Vec3) -> Result<Option<bool>> {
    let mid = middle(piece)?;
    // (from outside the body: `direction` is unit, so the middle lies `ahead` from there)
    let ahead = 2.0 * body.size().max(1e-9);
    let Some(start) = solidcore_ops::measure::point_along_line(mid.into(), direction.into(), -ahead) else { return Ok(None) };
    let hits = body.face_hits_by_ray(start, direction.into())?;
    let on_face = hits.iter().filter(|h| h.face == face).min_by(|p, q| (p.distance - ahead).abs().total_cmp(&(q.distance - ahead).abs()));
    let Some(on_face) = on_face else { return Ok(None) };
    let normal = body.face_normal_at(face, on_face.point.into())?;
    Ok(normal.map(|normal| solidcore_ops::measure::cosine_between(normal.into(), direction.into()) > 0.0))
}

/// The face `face` of `body` through `at` cut along `along` by the plane through `at` that holds
/// the face's normal there (its exact normal from the record) and `along`: SMLib's section curves
/// on that face, as record curves on their intervals.
pub fn face_section_along(body: &Body, face: usize, at: Vec3, along: Vec3) -> Result<Vec<(brep::Curve, [f64; 2])>> {
    use solidcore_ops::eval_surface::ExactSurface;
    let f = body.record().faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let eval = ExactSurface::new(f.parameters()).map_err(|e| KernelError::Failed(format!("face section: {e}")))?;
    let [[u0, u1], [v0, v1]] = f.domain;
    let size = body.size().max(1e-9);
    let uv = eval
        .project(at, Some([0.5 * (u0 + u1), 0.5 * (v0 + v1)]), size * 1e-3 + 1e-6)
        .ok_or_else(|| KernelError::Invalid("face section: the point is not on the face".into()))?;
    let (_, du, dv) = eval.derivs(uv[0], uv[1]).ok_or_else(|| KernelError::Failed("face section: the surface does not evaluate there".into()))?;
    let normal = du
        .cross(dv)
        .cross(along)
        .normalized()
        .ok_or_else(|| KernelError::Invalid("face section: the direction runs along the face's normal".into()))?;
    crate::smlib_sweeps::face_section(body, at, at, normal)
}

/// Most control points a record curve given to [`curve_path`] may have.
pub(crate) const MAX_CURVE_POINTS: usize = 100_000;

/// The record curve `c` on `[t0, t1]` as path segments ([`edge_path`]); the numbers are checked
/// first (they may come from a design file).
pub fn curve_path(c: &brep::Curve, [t0, t1]: [f64; 2]) -> Result<Vec<PathSeg>> {
    let bad = |what: &str| KernelError::Invalid(format!("the curve's {what} does not evaluate"));
    if !(t0.is_finite() && t1.is_finite() && t0 < t1 && t0.abs() < 1e9 && t1.abs() < 1e9) {
        return Err(bad("interval"));
    }
    let v = |q: [f64; 3]| Vec3::new(q[0], q[1], q[2]);
    let frame_ok = |f: &brep::Frame| {
        let (x, y) = (v(f.x_axis), v(f.y_axis));
        v(f.origin).is_finite() && (x.len() - 1.0).abs() < 1e-6 && (y.len() - 1.0).abs() < 1e-6 && x.dot(y).abs() < 1e-6
    };
    let finite = |pts: &[[f64; 3]]| pts.len() <= MAX_CURVE_POINTS && pts.iter().all(|q| v(*q).is_finite());
    match c {
        brep::Curve::Line { start, end } if !finite(&[*start, *end]) => return Err(bad("line")),
        brep::Curve::Circle { frame, radius } if !(frame_ok(frame) && radius.is_finite() && *radius > 0.0) => return Err(bad("circle")),
        brep::Curve::Ellipse { frame, radii } if !(frame_ok(frame) && radii.iter().all(|r| r.is_finite() && *r > 0.0)) => return Err(bad("ellipse")),
        brep::Curve::Polyline { points } | brep::Curve::Spline { points, .. } if !finite(points) => return Err(bad("points")),
        brep::Curve::RationalSpline { homogeneous, .. } if homogeneous.len() > MAX_CURVE_POINTS => return Err(bad("points")),
        _ => {}
    }
    let out = match c {
        brep::Curve::Line { start, end } => {
            let (s, e) = (v(*start), v(*end));
            vec![PathSeg::Line { a: s + (e - s) * t0, b: s + (e - s) * t1 }]
        }
        brep::Curve::Circle { frame, radius } => {
            let (o, x, y) = (v(frame.origin), v(frame.x_axis), v(frame.y_axis));
            vec![PathSeg::Arc { a: o + (x * t0.det_cos() + y * t0.det_sin()) * *radius, center: o, axis: x.cross(y), angle: t1 - t0 }]
        }
        brep::Curve::Ellipse { frame, radii } => {
            // Each span of at most a quarter turn the affine image of a circular arc's rational
            // quadratic: ends on the ellipse, the middle point at the tangents' meeting, weight
            // cos(half the span).
            let (o, x, y) = (v(frame.origin), v(frame.x_axis) * radii[0], v(frame.y_axis) * radii[1]);
            let at = |t: f64, r: f64| o + (x * t.det_cos() + y * t.det_sin()) * r;
            let m = ((t1 - t0) / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
            if m > MAX_EDGE_SEGS {
                return Err(bad("ellipse"));
            }
            let d = (t1 - t0) / m as f64;
            (0..m)
                .map(|i| {
                    let a = t0 + d * i as f64;
                    let w = (d / 2.0).det_cos();
                    let ctrl =
                        [HPoint::weighted(at(a, 1.0), 1.0), HPoint::weighted(at(a + d / 2.0, 1.0 / w), w), HPoint::weighted(at(a + d, 1.0), 1.0)];
                    SpaceBezier::new(&ctrl).map(PathSeg::Bezier).ok_or_else(|| bad("ellipse"))
                })
                .collect::<Result<_>>()?
        }
        brep::Curve::Polyline { points } => {
            let at = |t: f64| -> Option<Vec3> {
                let i = (t.floor().max(0.0) as usize).min(points.len().saturating_sub(2));
                let (a, b) = (v(*points.get(i)?), v(*points.get(i + 1)?));
                Some(a + (b - a) * (t - i as f64))
            };
            let mut ts = vec![t0];
            ts.extend((t0.floor() as i64 + 1..=t1.ceil() as i64 - 1).map(|k| k as f64).filter(|k| *k > t0 && *k < t1));
            ts.push(t1);
            if ts.len() > MAX_EDGE_SEGS {
                return Err(bad("polyline"));
            }
            ts.windows(2).map(|w| Some(PathSeg::Line { a: at(w[0])?, b: at(w[1])? })).collect::<Option<_>>().ok_or_else(|| bad("polyline"))?
        }
        brep::Curve::Spline { knots, points } => {
            let ctrl: Vec<HPoint> = points.iter().map(|q| HPoint::weighted(v(*q), 1.0)).collect();
            spline_spans(knots, &ctrl, t0, t1)?
        }
        brep::Curve::RationalSpline { knots, homogeneous } => {
            let ctrl: Vec<HPoint> = homogeneous.iter().map(|q| HPoint { x: q[0], y: q[1], z: q[2], w: q[3] }).collect();
            spline_spans(knots, &ctrl, t0, t1)?
        }
        brep::Curve::SurfaceIntersection { .. } => {
            return Err(KernelError::Failed("not supported yet: a path along an intersection curve (the record holds no exact curve for it)".into()));
        }
    };
    Ok(out)
}

/// A certified circular form for a sweep bend. Ordinary path readers retain the
/// spline's pieces and parameterisation; only a sweep reaching the axis needs this form.
pub(crate) fn circular_bend(seg: &PathSeg) -> Option<PathSeg> {
    let (brep::Curve::RationalSpline { knots, homogeneous }, [t0, t1]) = record_curve(seg).ok()? else { return None };
    let (a, center, axis, angle) = solidcore_ops::eval_curve::spline_circle(&knots, &homogeneous, t0, t1)?;
    Some(PathSeg::Arc { a: a.into(), center: center.into(), axis: axis.into(), angle })
}

/// An edge that runs along one straight line: kernel-api's value, so every build names it.
pub use solidcraft_kernel_api::body_values::EdgeLine;

/// Edge `edge` of `record` when its curve is one straight line: a line label, or straight pieces
/// end to end along one line (a polyline). `None` for an edge the record does not have, a curved
/// or degenerate edge, and a curve that is not given as straight pieces (a B-spline, an
/// intersection curve). The direction is the kernel's unit direction ([`solidcore_ops::affine`]).
///
/// An app that selects the edges running parallel to one asks this of every edge and compares the
/// answers with [`cad_geom::affine::directions_parallel`]; it keeps the selection, not the maths.
#[must_use]
pub fn edge_line(record: &brep::Brep, edge: usize) -> Option<EdgeLine> {
    record_edge_line(record.edges.get(edge)?)
}

/// Record edge `e` when its curve is one straight line ([`edge_line`]).
pub(crate) fn record_edge_line(e: &brep::Edge) -> Option<EdgeLine> {
    let path = curve_path(e.parameters(), e.interval).ok()?;
    let ends = |seg: &PathSeg| match seg {
        PathSeg::Line { a, b } => Some((*a, *b)),
        _ => None,
    };
    let (start, _) = ends(path.first()?)?;
    let (_, end) = ends(path.last()?)?;
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let unit = |q: [f64; 3]| Vec3::new(q[0], q[1], q[2]);
    let along = unit(solidcore_ops::affine::directed_unit(arr(end - start))?);
    // Every piece runs along that line. [`curve_path`] has refused the curve's numbers that are
    // not finite, so a piece with no direction is one of no length, which says nothing about it.
    let on_line = |(a, b): (Vec3, Vec3)| match solidcore_ops::affine::directed_unit(arr(b - a)) {
        None => true,
        Some(p) => directions_parallel(arr(along), p, PARALLEL_ANGLE),
    };
    path.iter().all(|seg| ends(seg).is_some_and(on_line)).then_some(EdgeLine { start, end, direction: along })
}

/// A sketch segment on `plane` as the record curve that is it: kernel-api's, under the path its
/// callers always used.
pub use solidcraft_kernel_api::brep_values::sketch_record_curve;

/// The B-spline (homogeneous `ctrl` on `knots`) on `[t0, t1]` as its Bézier spans, one per knot
/// span: each the piece of the spline between two neighbouring knots ([`segment`]), exactly.
fn spline_spans(knots: &[f64], ctrl: &[HPoint], t0: f64, t1: f64) -> Result<Vec<PathSeg>> {
    let bad = || KernelError::Invalid("the edge's B-spline does not evaluate".into());
    let p = knots.len().checked_sub(ctrl.len() + 1).ok_or_else(bad)?;
    if !(1..=MAX_BEZIER_DEGREE).contains(&p) {
        return Err(KernelError::Failed(format!("not supported yet: a path along a B-spline of degree {p}")));
    }
    let mut cuts = vec![t0];
    cuts.extend(knots.iter().copied().filter(|k| *k > t0 && *k < t1));
    cuts.push(t1);
    cuts.dedup();
    if cuts.len() > MAX_SPLINE_SPANS + 1 {
        return Err(KernelError::Failed(format!("not supported yet: a path along an edge of more than {MAX_SPLINE_SPANS} spans")));
    }
    cuts.windows(2)
        .map(|w| {
            let (_, piece) = segment(p, knots, ctrl, w[0], w[1]).map_err(|e| KernelError::Invalid(format!("the edge's B-spline: {e}")))?;
            SpaceBezier::new(&piece).map(PathSeg::Bezier).ok_or_else(bad)
        })
        .collect()
}

/// A rational Bézier span in space (a [`PathSeg::Bezier`]): the kernel interface's one type,
/// with its maths in `cad-geom`.
pub use solidcraft_kernel_api::SpaceBezier;

/// The record curves of path segments, each with its interval, in order.
///
/// # Errors
/// A segment [`record_curve`] refuses.
pub fn record_curves(segs: &[PathSeg]) -> Result<Vec<(brep::Curve, [f64; 2])>> {
    segs.iter().map(record_curve).collect()
}

/// The record curve of one path segment and its interval. An arc segment goes to the datum
/// constructions' `arc_curve`, which takes its radius.
pub(crate) fn record_curve(seg: &PathSeg) -> Result<(brep::Curve, [f64; 2])> {
    let arr = |v: Vec3| [v.x, v.y, v.z];
    match seg {
        PathSeg::Line { a, b } => Ok((brep::Curve::Line { start: arr(*a), end: arr(*b) }, [0.0, 1.0])),
        PathSeg::Bezier(z) => {
            let n = z.ctrl().len().checked_sub(1).ok_or_else(|| KernelError::Invalid("a Bezier span has no control points".into()))?;
            let knots = std::iter::repeat_n(0.0, n + 1).chain(std::iter::repeat_n(1.0, n + 1)).collect();
            let homogeneous = z.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
            Ok((brep::Curve::RationalSpline { knots, homogeneous }, [0.0, 1.0]))
        }
        PathSeg::Curve { plane, seg } => {
            sketch_record_curve(plane, seg).ok_or_else(|| KernelError::Invalid("a sketch segment has numbers that are not finite".into()))
        }
        PathSeg::Arc { .. } => Err(KernelError::Invalid("an arc segment: give the arc to arc_curve, which takes its radius".into())),
    }
}

#[cfg(test)]
mod circle_tests {
    use super::*;

    #[test]
    fn circular_bends_preserve_direction_but_path_readers_keep_spline_pieces() {
        let w = cad_geom::det::sqrt(0.5);
        let knots = vec![0., 0., 0., 1., 1., 1.];
        let h = vec![[1., 0., 0., 1.], [w, w, 0., w], [0., 1., 0., 1.]];
        for reverse in [false, true] {
            let mut homogeneous = h.clone();
            if reverse {
                homogeneous.reverse();
            }
            let c = brep::Curve::RationalSpline { knots: knots.clone(), homogeneous };
            let mut path: Vec<_> = curve_path(&c, [0., 1.]).unwrap().iter().filter_map(circular_bend).collect();
            assert_eq!(path.len(), 1);
            let PathSeg::Arc { a, center, axis, angle } = path.remove(0) else { panic!("circle became a spline") };
            assert!(center.len() < 1e-12);
            assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
            assert!((axis.z - if reverse { -1. } else { 1. }).abs() < 1e-12);
            assert!((a - if reverse { Vec3::new(0., 1., 0.) } else { Vec3::new(1., 0., 0.) }).len() < 1e-12);
            assert!(curve_path(&c, [0.2, 0.8]).unwrap().iter().all(|s| circular_bend(s).is_some()));
        }
        // A full circle retains all four joints for closed-path rotation and naming.
        let full = vec![
            [1., 0., 0., 1.],
            [w, w, 0., w],
            [0., 1., 0., 1.],
            [-w, w, 0., w],
            [-1., 0., 0., 1.],
            [-w, -w, 0., w],
            [0., -1., 0., 1.],
            [w, -w, 0., w],
            [1., 0., 0., 1.],
        ];
        let circle = brep::Curve::RationalSpline { knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.], homogeneous: full };
        let full_path = curve_path(&circle, [0., 4.]).unwrap();
        assert_eq!(full_path.len(), 4);
        assert!(full_path.iter().all(|s| matches!(s, PathSeg::Bezier(_))));
        let homogeneous = h.into_iter().map(|[x, y, z, w]| [2. * x, y, z, w]).collect();
        let c = brep::Curve::RationalSpline { knots, homogeneous };
        assert!(matches!(curve_path(&c, [0., 1.]).unwrap().as_slice(), [PathSeg::Bezier(_)]));
    }
}
