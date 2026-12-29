//! The router's planar projection, as `solidcraft_kernel::projection`: sketch curves carried
//! between planes, body edges read in a plane as sketch geometry, and projected outlines tidied.
//! Each calls scx (`scx_planar::sketch_projection`, `scx_bodyq::edge_projection`, `scx_hlr`)
//! directly.

use scx_curve::Curve;
use scx_num::budget::Budget;
use scx_num::extent1d::Extent1d;
use scx_num::frame::Frame;
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use scx_nurbs::NurbsCurve;
use scx_planar::ControlSpline;
use scx_planar::spline::Closure;
use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

/// A sketch piece's line, arc or single free-form segment (scx's planar segment).
pub use scx_planar::Seg2 as SketchSeg;
pub use scx_planar::{PlaneRelation, SketchImage, SketchPiece};
pub use solidcraft_kernel_api::projection::ProjectionRefused;

use crate::Body;

/// The work a caller starts a body's shared budget for big nets at ([`project_curve_within`]).
pub const NET_WORK: usize = 42_301_504;

/// A planar spline, as projection reads and writes it.
pub type PlanarSpline = NurbsCurve<2>;

/// A piece of a projected outline: an scx bounded plane curve over `[0, 1]`.
pub type OutlinePiece = scx_planar::Curve2;

fn refused(e: impl std::fmt::Display) -> ProjectionRefused {
    ProjectionRefused(e.to_string())
}

/// `plane` as scx's frame; `None` for a plane with no normal.
fn frame(plane: &Plane) -> Option<Frame> {
    let x = XVec3::new(plane.x.x, plane.x.y, plane.x.z);
    let y = XVec3::new(plane.y.x, plane.y.y, plane.y.z);
    Frame::new(Point3::new(plane.origin.x, plane.origin.y, plane.origin.z), x.cross(y), x)
}

fn frames(source: &Plane, target: &Plane) -> Result<(Frame, Frame), ProjectionRefused> {
    match (frame(source), frame(target)) {
        (Some(s), Some(t)) => Ok((s, t)),
        _ => Err(refused("a plane has no normal")),
    }
}

fn p2(v: Vec2) -> Point2 {
    Point2::new(v.x, v.y)
}

fn points2(p: &[Vec2]) -> Vec<Point2> {
    p.iter().map(|&q| p2(q)).collect()
}

fn closure(periodic: bool) -> Closure {
    if periodic { Closure::Closed } else { Closure::Open }
}

fn extent(i: [f64; 2]) -> Option<Extent1d> {
    Extent1d::new(i[0], i[1])
}

/// How `source` stands to `target`: parallel normals, seen edge on, an orientation reversed.
/// `None` where a plane has no normal.
pub fn plane_relation(source: &Plane, target: &Plane) -> Option<PlaneRelation> {
    let (s, t) = frames(source, target).ok()?;
    Some(scx_planar::plane_relation(&s, &t))
}

/// Points of `source` projected along `target`'s normal into `target`'s coordinates. `None`
/// where a plane has no normal.
pub fn project_points(source: &Plane, target: &Plane, points: &[Vec2]) -> Option<Vec<Vec2>> {
    let (s, t) = frames(source, target).ok()?;
    Some(scx_planar::project_points(&s, &t, &points2(points)).into_iter().map(|q| Vec2::new(q.x, q.y)).collect())
}

/// A control spline of `source` (its `degree`, and its knots and weights where `metadata`
/// has them) projected into `target`; `collapse` when the planes are seen edge on.
pub fn project_control(
    source: &Plane,
    target: &Plane,
    points: &[Vec2],
    degree: usize,
    metadata: Option<(&[f64], &[f64])>,
    collapse: bool,
    max_coord: f64,
) -> Result<Vec<SketchImage>, ProjectionRefused> {
    let (s, t) = frames(source, target)?;
    let pts = points2(points);
    let image = match metadata {
        Some((knots, weights)) if !knots.is_empty() => {
            let kv = scx_nurbs::KnotVector::new(degree, knots.to_vec()).map_err(refused)?;
            let weights = (!weights.is_empty()).then(|| weights.to_vec());
            let curve = NurbsCurve::new(kv, pts.iter().map(|q| [q.x, q.y]).collect(), weights).map_err(refused)?;
            scx_planar::project_control(&s, &t, ControlSpline::Curve(&curve), collapse, max_coord)
        }
        _ => scx_planar::project_control(&s, &t, ControlSpline::Uniform { points: &pts, degree }, collapse, max_coord),
    }
    .map_err(refused)?;
    Ok(vec![image])
}

/// Cubic Bézier pieces of `source` projected into `target`.
pub fn project_beziers(
    source: &Plane,
    target: &Plane,
    pieces: &[[Vec2; 4]],
    collapse: bool,
    max_coord: f64,
) -> Result<Vec<SketchImage>, ProjectionRefused> {
    let (s, t) = frames(source, target)?;
    let pieces: Vec<[Point2; 4]> = pieces.iter().map(|p| p.map(p2)).collect();
    scx_planar::project_beziers(&s, &t, &pieces, collapse, max_coord).map_err(refused)
}

/// A fit spline through `points` of `source` projected into `target`, at most `limit` points.
pub fn project_fit(
    source: &Plane,
    target: &Plane,
    points: &[Vec2],
    periodic: bool,
    limit: usize,
    collapse: bool,
    max_coord: f64,
) -> Result<Vec<SketchImage>, ProjectionRefused> {
    let (s, t) = frames(source, target)?;
    scx_planar::project_fit(&s, &t, &points2(points), closure(periodic), limit, collapse, max_coord).map_err(refused)
}

/// Circles and arcs of `source` projected into `target` exactly; `None` where they don't
/// project to circles, arcs, ellipses or lines.
pub fn project_arcs(source: &Plane, target: &Plane, arcs: &[Seg2], max_coord: f64) -> Result<Option<Vec<SketchImage>>, ProjectionRefused> {
    let (s, t) = frames(source, target)?;
    let arcs = arcs.iter().map(crate::prism::loose::seg).collect::<crate::Result<Vec<_>>>().map_err(refused)?;
    scx_planar::project_arcs(&s, &t, &arcs, max_coord).map_err(refused)
}

/// `segs`, sketch segments in a plane, as the pieces [`classify_pieces`] takes.
pub fn sketch_pieces(segs: &[Seg2]) -> Result<Vec<SketchPiece>, ProjectionRefused> {
    segs.iter().map(|s| crate::prism::loose::seg(s).map(SketchPiece::Seg)).collect::<crate::Result<Vec<_>>>().map_err(refused)
}

/// Pieces read in `target` classified into sketch geometry, splines past `limit` points split.
pub fn classify_pieces(target: &Plane, pieces: &[SketchPiece], limit: usize, max_coord: f64) -> Result<Vec<SketchImage>, ProjectionRefused> {
    let t = frame(target).ok_or_else(|| refused("the plane has no normal"))?;
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    scx_planar::classify_pieces(&t, pieces, limit, max_coord, &mut budget, &stop).map_err(refused)
}

/// [`classify_pieces`]; `_nets` is not read: scx's own budget bounds each call.
pub fn classify_pieces_within(
    target: &Plane,
    pieces: &[SketchPiece],
    limit: usize,
    max_coord: f64,
    _nets: &mut usize,
) -> Result<Vec<SketchImage>, ProjectionRefused> {
    classify_pieces(target, pieces, limit, max_coord)
}

/// The part `interval` of `curve` read exactly in `plane` to `tol`, spending at most `work`
/// steps (what is spent is taken off); `None` where it isn't read exactly. The pieces run along
/// the curve's parameter; `_forward` and `_ends` are not read.
pub fn project_curve(
    curve: &Curve,
    interval: [f64; 2],
    _forward: bool,
    _ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<SketchPiece>> {
    let over = extent(interval)?;
    let t = frame(plane)?;
    let mut budget = Budget::new(u64::try_from(*work).unwrap_or(u64::MAX));
    let stop = crate::scx::call_stop();
    let read = scx_planar::read_in_plane(curve, over, &t, tol, &mut budget, &stop);
    *work = work.saturating_sub(usize::try_from(budget.used()).unwrap_or(usize::MAX));
    read.ok().flatten()
}

/// [`project_curve`]; `_nets` is not read: `work` bounds the read.
#[allow(clippy::too_many_arguments)]
pub fn project_curve_within(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    work: &mut usize,
    _nets: &mut usize,
) -> Option<Vec<SketchPiece>> {
    project_curve(curve, interval, forward, ends, plane, tol, work)
}

/// The part `interval` of `curve` lying in `plane` as sketch geometry; `None` where it isn't
/// read exactly. `_ends` is not read.
pub fn projected_part(
    curve: &Curve,
    interval: [f64; 2],
    _ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<Option<Vec<SketchImage>>, ProjectionRefused> {
    let over = extent(interval).ok_or_else(|| refused("the interval is not finite and in order"))?;
    let t = frame(plane).ok_or_else(|| refused("the plane has no normal"))?;
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    scx_planar::project_edge_curve(curve, over, &t, tol, limit, max_coord, &mut budget, &stop).map_err(refused)
}

/// Edge `index` of `body` projected into `plane` as sketch geometry; `None` where it isn't
/// projected exactly. `_tol` is not read: scx reads edges to its own tolerance.
pub fn projected_edge(
    body: &Body,
    plane: &Plane,
    index: usize,
    _tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<Option<Vec<SketchImage>>, ProjectionRefused> {
    let brep = body.scx().map_err(refused)?;
    let edge = body.edge_id(index).map_err(refused)?;
    let t = frame(plane).ok_or_else(|| refused("the plane has no normal"))?;
    crate::scx::with_cx(|cx| scx_bodyq::projected_edge(brep, edge, &t, limit, max_coord, cx)).map_err(refused)
}

/// [`projected_edge`]; `_nets` is not read.
pub fn projected_edge_within(
    body: &Body,
    plane: &Plane,
    index: usize,
    tol: f64,
    limit: usize,
    max_coord: f64,
    _nets: &mut usize,
) -> Result<Option<Vec<SketchImage>>, ProjectionRefused> {
    projected_edge(body, plane, index, tol, limit, max_coord)
}

/// How near two ends or centres are to count as one in a tidy: the pin's fixed coincidence.
const TIDY_COINCIDE: f64 = 1e-9;

/// The projected pieces of one stretch of an edge, tidied: a point (an edge seen end on)
/// dropped, then as [`tidy_silhouette`] (`scx_planar::tidy::tidy_stretch`, the pin's).
///
/// # Errors
///
/// A piece scx's tidy does not read (a rational Bézier past degree 2).
pub fn tidy_stretch(geom: Vec<OutlinePiece>) -> Result<Vec<Seg2>, ProjectionRefused> {
    sketch_segments(scx_planar::tidy::tidy_stretch(geom, TIDY_COINCIDE).map_err(refused)?)
}

/// One silhouette's pieces, tidied, as sketch segments: a conic seen edge on as the line it
/// covers, circular conics as arcs of their circle, arcs of one circle that follow each other
/// joined (a run that closes as the whole circle); every other piece as it was given
/// (`scx_planar::tidy::tidy_silhouette`, the pin's). scx computes; this only converts.
///
/// # Errors
///
/// A piece scx's tidy does not read (a rational Bézier past degree 2).
pub fn tidy_silhouette(geom: Vec<OutlinePiece>) -> Result<Vec<Seg2>, ProjectionRefused> {
    sketch_segments(scx_planar::tidy::tidy_silhouette(geom, TIDY_COINCIDE).map_err(refused)?)
}

/// `images` with arcs of one circle that follow each other joined, a run that closes as the
/// whole circle (`scx_planar::tidy::round_conics`, the pin's); every other piece as it came, in
/// order. A section is cut where its curve closes and at the surface's seam.
#[must_use]
pub fn round_images(images: Vec<SketchImage>) -> Vec<SketchImage> {
    fn flush(run: &mut Vec<(SketchSeg, scx_planar::Segment)>, out: &mut Vec<SketchImage>) {
        let (given, segments): (Vec<_>, Vec<_>) = std::mem::take(run).into_iter().unzip();
        let joined = scx_planar::tidy::round_conics(segments, TIDY_COINCIDE);
        // Nothing joined: each piece as it came, to the digit, but a conic that is an arc of a
        // circle.
        if joined.len() == given.len() {
            for (piece, segment) in given.into_iter().zip(&joined) {
                if matches!((&piece, segment), (SketchSeg::Conic { .. }, scx_planar::Segment::Arc { .. })) {
                    out.extend(segment.to_loose().into_iter().map(SketchImage::Segment));
                } else {
                    out.push(SketchImage::Segment(piece));
                }
            }
        } else {
            out.extend(joined.iter().flat_map(scx_planar::Segment::to_loose).map(SketchImage::Segment));
        }
    }
    let mut out = Vec::with_capacity(images.len());
    let mut run = Vec::new();
    for image in images {
        if let SketchImage::Segment(s @ (SketchSeg::Arc { .. } | SketchSeg::Conic { .. })) = &image
            && let Ok(segment) = scx_planar::Segment::from_loose(s, scx_num::units::Resolution::DEFAULT)
        {
            run.push((*s, segment));
            continue;
        }
        flush(&mut run, &mut out);
        out.push(image);
    }
    flush(&mut run, &mut out);
    out
}

/// scx's tidied segments as sketch segments (an ellipse arc as its conic arcs).
fn sketch_segments(segments: Vec<scx_planar::Segment>) -> Result<Vec<Seg2>, ProjectionRefused> {
    let mut out = Vec::with_capacity(segments.len());
    for s in &segments {
        out.extend(crate::prism::loose::segment(s).map_err(refused)?);
    }
    Ok(out)
}

/// Indexes, in order, of the straight pieces of `geom` whose two ends lie strictly inside two
/// different other pieces within `tol` (a partial cylinder seen edge on: its rim's line across
/// the outline), for the caller to drop (`scx_planar::tidy::interior_line_indexes`, the pin's
/// `interior_line_indexes`). `None` where there is none, past the pin's cap of pieces, or where
/// scx gives no answer.
#[must_use]
pub fn interior_line_indexes(geom: &[OutlinePiece], tol: f64) -> Option<Vec<usize>> {
    let mut budget = crate::scx::budget();
    match scx_planar::tidy::interior_line_indexes(geom, tol, &mut budget) {
        Ok(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

/// One face's silhouette curve seen along a plane's normal, in the plane's coordinates.
#[derive(Clone, Debug)]
pub struct PlaneSilhouette {
    /// The face, by its index in the body.
    pub face: usize,
    /// The curve's exact images in the plane: a line's or a circle's pieces on the face, when
    /// they are proved. Empty otherwise.
    pub exact: Vec<SketchImage>,
    /// Each piece of the curve on the face, sampled in the plane's coordinates. Always given.
    pub points: Vec<Vec<Vec2>>,
    /// How far the curve may stand from the face's true silhouette (mm); 0 for exact.
    pub deviation: f64,
    /// Whether the pieces on the face are proved; if not, `points` is the curve over a range
    /// that holds them.
    pub decided: bool,
}

/// A body's silhouettes seen along a plane's normal ([`plane_silhouettes`]).
#[derive(Clone, Debug, Default)]
pub struct PlaneSilhouettes {
    /// Each curve.
    pub curves: Vec<PlaneSilhouette>,
    /// The faces scx gave no silhouette for, with why.
    pub unsupported: Vec<(usize, String)>,
}

/// The silhouettes of `body`'s faces seen along `plane`'s normal (`scx_hlr::silhouettes`), in
/// the plane's coordinates and the body's face indices. Lines and circles proved on their face
/// are projected exactly (`tol`, `limit` and `max_coord` as [`projected_part`]); every curve is
/// also sampled, `samples` points a piece (a traced curve at its own points).
///
/// # Errors
///
/// A plane with no normal, a mesh body, and scx's refusal.
pub fn plane_silhouettes(
    body: &Body,
    plane: &Plane,
    samples: usize,
    tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<PlaneSilhouettes, ProjectionRefused> {
    let brep = body.scx().map_err(refused)?;
    let t = frame(plane).ok_or_else(|| refused("the plane has no normal"))?;
    let normal = plane.x.cross(plane.y);
    let view = scx_hlr::View::along(XVec3::new(normal.x, normal.y, normal.z)).map_err(refused)?;
    let found = crate::scx::with_cx(|cx| scx_hlr::silhouettes(brep, &view, cx)).map_err(refused)?;
    let index =
        |f: scx_brep::FaceId| body.ids().and_then(|ids| ids.face_index(f)).ok_or_else(|| refused("a silhouette on a face the body does not have"));
    let local = |p: Point3| {
        let r = Vec3::new(p.x - plane.origin.x, p.y - plane.origin.y, p.z - plane.origin.z);
        Vec2::new(r.dot(plane.x), r.dot(plane.y))
    };
    let samples = samples.max(2);
    let mut out = PlaneSilhouettes::default();
    for s in &found.curves {
        let (pieces, decided) = match &s.on_face {
            scx_hlr::OnFace::Proved(pieces) => (pieces.clone(), true),
            scx_hlr::OnFace::Undecided { over, .. } => (vec![*over], false),
        };
        let deviation = match s.accuracy {
            scx_hlr::Exactness::Exact => 0.0,
            scx_hlr::Exactness::Recognized { deviation } | scx_hlr::Exactness::Traced { deviation } => deviation.mm(),
        };
        let points = pieces.iter().map(|piece| sampled(&s.curve, *piece, samples).into_iter().map(local).collect()).collect();
        let mut exact = Vec::new();
        if decided && deviation == 0.0 {
            let curve = match &s.curve {
                scx_hlr::SilhouetteCurve::Line(l) => Some(Curve::Line(*l)),
                scx_hlr::SilhouetteCurve::Circle(c) => Some(Curve::Circle(*c)),
                // A revolution's meridian turned onto its outline (seen square to its axis):
                // projected as the spline it is.
                scx_hlr::SilhouetteCurve::Spline(c) => Some(Curve::Nurbs(std::sync::Arc::clone(c))),
                _ => None,
            };
            if let Some(curve) = curve {
                for piece in &pieces {
                    for over in within_turn(&curve, *piece) {
                        let mut budget = crate::scx::budget();
                        let stop = crate::scx::call_stop();
                        match scx_planar::project_edge_curve(&curve, over, &t, tol, limit, max_coord, &mut budget, &stop).map_err(refused)? {
                            Some(mut images) => exact.append(&mut images),
                            None => {
                                exact.clear();
                                break;
                            }
                        }
                    }
                }
            }
        }
        out.curves.push(PlaneSilhouette { face: index(s.face)?, exact, points, deviation, decided });
    }
    for u in &found.unsupported {
        out.unsupported.push((index(u.face)?, format!("{:?}", u.why)));
    }
    Ok(out)
}

/// A circle's piece that wraps past a whole turn, as the two pieces inside it; any other piece
/// as it is.
fn within_turn(curve: &Curve, piece: Extent1d) -> Vec<Extent1d> {
    use std::f64::consts::TAU;
    if matches!(curve, Curve::Circle(_)) && piece.max() > TAU {
        [Extent1d::new(piece.min(), TAU), Extent1d::new(0.0, piece.max() - TAU)].into_iter().flatten().filter(|e| e.max() > e.min()).collect()
    } else {
        vec![piece]
    }
}

/// Points of `curve` over `piece`: a traced polyline's own corners inside it and its ends,
/// any other curve at `samples` even steps.
fn sampled(curve: &scx_hlr::SilhouetteCurve, piece: Extent1d, samples: usize) -> Vec<Point3> {
    let (lo, hi) = (piece.min(), piece.max());
    if let scx_hlr::SilhouetteCurve::Traced(traced) = curve {
        let line = traced.curve();
        let knots = line.knots();
        let mut points = vec![curve.point(lo)];
        // A degree-1 curve's corner `i` sits at knot `i + 1`.
        for (i, p) in line.points().iter().enumerate() {
            if knots.get(i + 1).is_some_and(|&k| k > lo && k < hi) {
                points.push(Point3::new(p[0], p[1], p[2]));
            }
        }
        points.push(curve.point(hi));
        return points;
    }
    let steps = samples.saturating_sub(1).max(1);
    (0..=steps).map(|k| curve.point(lo + (hi - lo) * k as f64 / steps as f64)).collect()
}

/// Whether `p` lies within `tol` of the piece `g` (`scx_planar::tidy::near_curve`). False where
/// scx does not read the piece or runs out of work before it decides.
pub fn near(g: &OutlinePiece, p: Vec2, tol: f64) -> bool {
    let mut budget = crate::scx::budget();
    scx_planar::tidy::near_curve(g, p2(p), tol, &mut budget).unwrap_or(false)
}

/// The pieces, each end within `gap` of an end met before moved onto it, in order: each piece's
/// start, then its end (`scx_planar::tidy::meet_curves_at_shared_ends`): a line takes its new
/// ends, a conic keeps its apex and weight, and a Bézier keeps its inner control points.
#[must_use]
pub fn meet_at_shared_ends(geom: Vec<OutlinePiece>, gap: f64) -> Vec<OutlinePiece> {
    scx_planar::tidy::meet_curves_at_shared_ends(geom, gap)
}

/// The pieces, those that coincide within `tol` drawn once.
pub fn drop_coincident(geom: Vec<OutlinePiece>, tol: f64) -> Vec<OutlinePiece> {
    scx_hlr::drop_coincident(geom, tol)
}

/// `spline` cut exactly, in order along it, at its interior knot nearest each of `at` within
/// `tol` times (1 + its size); `None` when none of them cuts it.
pub fn split_spline_at(spline: &PlanarSpline, at: &[Vec2], tol: f64) -> Result<Option<Vec<PlanarSpline>>, ProjectionRefused> {
    scx_planar::split_spline_at(spline, &points2(at), tol).map_err(refused)
}

/// A rational quadratic spline whose inner knots are all double (a circle's stretch at a
/// slant), as its conic spans (`scx_planar::tidy::conic_spans`); `None` for any other spline.
pub fn conic_spans(spline: &PlanarSpline) -> Option<Vec<Seg2>> {
    let spans = scx_planar::tidy::conic_spans(spline)?;
    let mut out = Vec::new();
    for s in &spans {
        out.extend(crate::prism::loose::segment(s).ok()?);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_carry_between_parallel_planes() {
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(5.0, -2.0)];
        let rel = plane_relation(&Plane::XY, &Plane::XY).unwrap();
        assert!(rel.parallel && !rel.edge_on && !rel.flip);
        assert_eq!(project_points(&Plane::XY, &Plane::XY, &pts).unwrap(), pts.to_vec());
        assert!(!project_fit(&Plane::XY, &Plane::XY, &pts, false, 100, false, 1e6).unwrap().is_empty());
    }

    #[test]
    fn a_point_near_a_line_piece_is_near() {
        let line = OutlinePiece::Line { start: Point2::new(0.0, 0.0), end: Point2::new(1.0, 0.0) };
        assert!(near(&line, Vec2::new(0.5, 1e-9), 1e-6));
        assert!(!near(&line, Vec2::new(0.5, 1.0), 1e-6));
    }
}
