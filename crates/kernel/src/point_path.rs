//! Sweep paths through 3D sketch curves ([`PointPath`]): drawn 3D splines, which the kernel gets
//! as their fit points and so exactly ([`solidcraft_geom::catmull_rom`]); curves it holds
//! exactly as path segments (sketch curves, body edges: [`edge_path`]); and polylines (curves
//! that reach it only as points: projected onto a face, intersection and iso curves). A sweep
//! follows the path's segments ([`PointPath::segs`]), each free-form span exactly as a
//! [`PathSeg::Bezier`] ([`SpaceBezier`]); [`PointPath::points`] is its polyline, for what takes
//! points (rails, curve networks).
//!
//! Reading a body edge's path as one straight line is here too ([`edge_line`]), since it is the
//! same segments: an app that selects the edges running parallel to one asks which edge is
//! straight and which way it runs, and whether two directions run parallel ([`directions_parallel`]).

use scx_curve::Curve;
use solidcraft_geom::bspline::{HPoint, bezier_point};
use solidcraft_geom::catmull_rom;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath as _;
use solidcraft_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Plane, Region2, Vec3};

use crate::body::Body;
use crate::{KernelError, PathSeg, Result, SweepControl};

/// The point `t` of the way along polyline `line` (0 its first point, 1 its last), by length; `None`
/// for a line of no length. A drawing leader's end on an edge (#22195).
pub fn polyline_point_at(line: &[Vec3], t: f64) -> Option<Vec3> {
    let total: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
    if !(total > 0.0 && t.is_finite()) {
        return None;
    }
    let goal = total * t.clamp(0.0, 1.0);
    let mut acc = 0.0;
    for w in line.windows(2) {
        let l = w[0].dist(w[1]);
        if l > 0.0 && acc + l >= goal {
            return Some(w[0] + (w[1] - w[0]) * ((goal - acc) / l));
        }
        acc += l;
    }
    line.last().copied()
}

/// How far along polyline `line` its point nearest `at` lies, as a part of its length (0 to 1);
/// `None` when the polyline has no length. A drawing leader picked on an edge keeps this fraction
/// so it follows the edge when the model changes (#22195).
pub fn polyline_fraction_at(line: &[Vec3], at: Vec3) -> Option<f64> {
    let total: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
    if !(total > 0.0) {
        return None;
    }
    let (mut acc, mut best) = (0.0, None::<(f64, f64)>);
    for w in line.windows(2) {
        let (a, d) = (w[0], w[1] - w[0]);
        let l = a.dist(w[1]);
        if l > 0.0 {
            // How far along the segment the pick's foot is.
            let s = (crate::affine::distance_along(a.into(), d.into(), at.into()) / (l * l)).clamp(0.0, 1.0);
            let gap = (a + d * s).dist(at);
            if best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, (acc + s * l) / total));
            }
        }
        acc += l;
    }
    best.map(|(_, f)| f.clamp(0.0, 1.0))
}

/// One curve of a [`PointPath`], in the path's direction of travel.
#[derive(Clone, Debug, PartialEq)]
pub enum PathPiece {
    /// Points joined by straight lines.
    Polyline(Vec<Vec3>),
    /// A drawn 3D spline: the centripetal Catmull–Rom spline through `fit`, from its last fit
    /// point back to its first when `reversed`.
    Spline { fit: Vec<Vec3>, reversed: bool },
    /// A curve the kernel holds exactly as path segments end to end: a sketch curve
    /// ([`PathSeg::of_sketch`]) or a body edge ([`edge_path`]).
    Segs(Vec<PathSeg>),
}

impl PathPiece {
    /// The piece's points in its direction of travel: the polyline, or the spline's samples
    /// ([`catmull_rom::samples`]).
    pub fn points(&self) -> Vec<Vec3> {
        match self {
            PathPiece::Polyline(pts) => pts.clone(),
            PathPiece::Spline { fit, reversed } => {
                let mut pts = catmull_rom::samples(fit);
                if *reversed {
                    pts.reverse();
                }
                pts
            }
            PathPiece::Segs(segs) => {
                let mut pts: Vec<Vec3> = segs.first().map(PathSeg::start).into_iter().collect();
                for s in segs {
                    pts.extend(s.points_after_start(1e-2));
                }
                pts
            }
        }
    }

    /// [`PathPiece::points`], with the piece's crossings of `planes`.
    fn points_at_planes(&self, planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
        let points = self.points();
        let spans = match self.spans() {
            Ok(Some(spans)) if !planes.is_empty() => spans,
            _ => return points,
        };
        let mut out: Vec<Vec3> = points.first().copied().into_iter().collect();
        if let PathPiece::Spline { .. } = self {
            // A spline's points are as many on each of its spans.
            let each = catmull_rom::SPAN_SAMPLES;
            if points.len() != spans.len() * each + 1 {
                return points;
            }
            for (span, own) in spans.iter().zip(points.get(1..).unwrap_or_default().chunks(each)) {
                out.extend(span.with_plane_crossings(own.to_vec(), planes));
            }
        } else {
            for s in &spans {
                out.extend(s.points_after_start_at_planes(1e-2, planes));
            }
        }
        out
    }

    /// The piece the other way round.
    pub fn reversed(self) -> PathPiece {
        match self {
            PathPiece::Polyline(mut pts) => {
                pts.reverse();
                PathPiece::Polyline(pts)
            }
            PathPiece::Spline { fit, reversed } => PathPiece::Spline { fit, reversed: !reversed },
            PathPiece::Segs(segs) => PathPiece::Segs(segs.iter().rev().map(PathSeg::reversed).collect()),
        }
    }

    /// The piece's exact segments in the direction of travel: a spline of three or more fit
    /// points as its spans ([`PathSeg::Bezier`]), a curve held exactly as its segments; `None`
    /// for a polyline (and a spline of one or two points, a point or a line).
    pub fn spans(&self) -> Result<Option<Vec<PathSeg>>> {
        let (fit, reversed) = match self {
            PathPiece::Spline { fit, reversed } => (fit, reversed),
            PathPiece::Segs(segs) => return Ok(Some(segs.clone())),
            PathPiece::Polyline(_) => return Ok(None),
        };
        let spans = catmull_rom::beziers(fit).ok_or_else(|| KernelError::Invalid("the 3D sketch spline is not finite".into()))?;
        if spans.is_empty() {
            return Ok(None);
        }
        let seg = |p: [Vec3; 4]| {
            SpaceBezier::cubic(p).map(PathSeg::Bezier).ok_or_else(|| KernelError::Invalid("the 3D sketch spline is not finite".into()))
        };
        Ok(Some(if *reversed {
            spans.into_iter().rev().map(|[a, b, c, d]| seg([d, c, b, a])).collect::<Result<_>>()?
        } else {
            spans.into_iter().map(seg).collect::<Result<_>>()?
        }))
    }
}

/// A sweep path through 3D sketch curves: its pieces end to end, each starting where the one
/// before it ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointPath {
    pub pieces: Vec<PathPiece>,
}

impl PointPath {
    /// A path of one polyline.
    pub fn polyline(pts: Vec<Vec3>) -> PointPath {
        PointPath { pieces: vec![PathPiece::Polyline(pts)] }
    }

    /// The path as one polyline: the first piece's points, then each next piece's after its
    /// first (where the one before ended).
    pub fn points(&self) -> Vec<Vec3> {
        let mut chain: Vec<Vec3> = Vec::new();
        for p in &self.pieces {
            let pts = p.points();
            if chain.is_empty() {
                chain = pts;
            } else {
                chain.extend(pts.into_iter().skip(1));
            }
        }
        chain
    }

    /// [`PointPath::points`], with the exact points at which its curved pieces cross the `planes`
    /// (an origin and a normal each) between their points (main's #35852).
    pub fn points_at_planes(&self, planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
        let mut chain: Vec<Vec3> = Vec::new();
        for p in &self.pieces {
            let pts = p.points_at_planes(planes);
            if chain.is_empty() {
                chain = pts;
            } else {
                chain.extend(pts.into_iter().skip(1));
            }
        }
        chain
    }

    /// The path as segments: each spline span exactly ([`PathSeg::Bezier`]), each polyline as the
    /// lines between its points, starting where the piece before it ended (as [`Self::points`]
    /// chains them).
    pub(crate) fn segs(&self) -> Result<Vec<PathSeg>> {
        Ok(self.segs_by_piece()?.into_iter().map(|(s, _)| s).collect())
    }

    /// [`Self::segs`], each with the index of the piece (the drawn 3D sketch curve) it comes from.
    pub(crate) fn segs_by_piece(&self) -> Result<Vec<(PathSeg, usize)>> {
        let mut out: Vec<(PathSeg, usize)> = Vec::new();
        for (k, piece) in self.pieces.iter().enumerate() {
            if let Some(spans) = piece.spans()? {
                out.extend(spans.into_iter().map(|s| (s, k)));
                continue;
            }
            let mut pts = piece.points();
            // A point that is not finite is refused, as the points sweep refuses it: the length
            // test below would drop the lines beside it and leave a shorter path.
            if !pts.iter().all(|p| p.is_finite()) {
                return Err(KernelError::Invalid("the sweep path has a bad point".into()));
            }
            if let (Some(end), Some(first)) = (out.last().map(|(s, _)| s.end()), pts.first_mut()) {
                *first = end;
            }
            out.extend(pts.windows(2).filter(|w| w[0].dist(w[1]) > 1e-9).map(|w| (PathSeg::Line { a: w[0], b: w[1] }, k)));
        }
        Ok(out)
    }
}

/// The path as segments: each spline span exactly ([`PathSeg::Bezier`]), each polyline as the
/// lines between its points, starting where the piece before it ended ([`PointPath::points`]
/// chains them alike).
///
/// # Errors
/// [`KernelError::Invalid`] for a spline or point that is not finite.
pub fn path_segs(path: &PointPath) -> Result<Vec<PathSeg>> {
    path.segs()
}

/// A point of a loft section drawn in a 3D sketch ([`crate::SpaceLoftSection::Space`]) and where on
/// it: the piece of its path (one drawn curve) and the fraction (0 to 1) of that piece in the
/// path's direction, each span of the piece an equal share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpaceLoftPoint {
    pub at: Vec3,
    pub piece: usize,
    pub fraction: f64,
}

/// The point at `t` (0 to 1) of `seg`'s own parameter: a line's and an arc's grow with the
/// length, a free-form span's is its Bézier parameter.
fn at_parameter(seg: &PathSeg, t: f64) -> Option<Vec3> {
    match seg {
        PathSeg::Line { a, b } => Some(a.lerp(*b, t)),
        _ => match seg.space_bezier() {
            Some(span) => span.point(t),
            None => seg.along(t).map(|(p, _)| p),
        },
    }
}

/// The point at `fraction` (0 to 1) of a 3D sketch curve held as `path` (its drawn direction), as a
/// loft connector's point on it is placed: each span of the curve takes the same part of the
/// fraction, at its own parameter (main's `space_loft_curve_point`). `None` for a curve with no
/// spans or a fraction that is not a number.
///
/// # Errors
/// A path whose pieces do not read.
pub fn space_loft_curve_point(path: &PointPath, fraction: f64) -> Result<Option<Vec3>> {
    let spans = path.segs()?;
    if spans.is_empty() || fraction.is_nan() {
        return Ok(None);
    }
    let along = fraction.clamp(0.0, 1.0) * spans.len() as f64;
    let i = (along.floor() as usize).min(spans.len() - 1);
    Ok(spans.get(i).and_then(|s| at_parameter(s, along - i as f64)))
}

/// [`PointPath::points`], each point with the piece of the path it is on and the fraction of that
/// piece there ([`SpaceLoftPoint`]). Where two pieces meet, the point is the end of the first. A
/// point is only ever looked for on the span it was made from, so the work grows with the number
/// of points, not with points times spans.
///
/// # Errors
/// A piece with a point that is not finite, or a span that does not evaluate.
pub fn point_path_outline(path: &PointPath) -> Result<Vec<SpaceLoftPoint>> {
    /// Lines shorter than this are left out of a polyline's spans ([`PointPath::segs_by_piece`]).
    const NO_LENGTH: f64 = 1e-9;
    let mut out: Vec<SpaceLoftPoint> = Vec::new();
    for (piece, p) in path.pieces.iter().enumerate() {
        let points: Vec<(Vec3, f64)> = match p {
            // A drawn spline's samples are at even steps of each span's own parameter.
            PathPiece::Spline { fit, .. } if fit.len() > 2 => {
                let pts = p.points();
                let steps = pts.len().saturating_sub(1).max(1) as f64;
                pts.into_iter().enumerate().map(|(i, at)| (at, i as f64 / steps)).collect()
            }
            PathPiece::Spline { .. } | PathPiece::Polyline(_) => {
                let pts = p.points();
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
            PathPiece::Segs(spans) => {
                let n = spans.len().max(1) as f64;
                let mut pts: Vec<(Vec3, f64)> = spans.first().map(|s| (s.start(), 0.0)).into_iter().collect();
                for (i, span) in spans.iter().enumerate() {
                    let after = span.points_after_start(1e-2);
                    let last = after.len().saturating_sub(1);
                    for (j, at) in after.into_iter().enumerate() {
                        let t = if j == last { 1.0 } else { parameter_near(span, at)? };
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

/// The fraction of `span`'s own parameter at `at`, a point on it: the span's parameter nearest it
/// (scx's inversion of the curve).
fn parameter_near(span: &PathSeg, at: Vec3) -> Result<f64> {
    let bad = || KernelError::Invalid("a segment of the path does not evaluate".into());
    let (curve, [a, b]) = crate::scx::ops::sweeps::path_curve(span)?;
    let domain = scx_num::extent1d::Extent1d::new(a, b).ok_or_else(bad)?;
    let q = crate::scx::point(at.into());
    let t = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        let found = curve.invert_within(q, Some(&domain), &mut budget, cx.stop).ok()?;
        Some(curve.foot_within(&domain, q, found).at)
    })
    .ok_or_else(bad)?;
    Ok(((t - a) / (b - a)).clamp(0.0, 1.0))
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines.
pub fn sweep_point_path_with(plane: &Plane, region: &Region2, path: &PointPath, ctl: &SweepControl) -> Result<Body> {
    ctl.check()?;
    crate::sweep_path::sweep_points(plane, region, path, ctl)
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

/// A path segment scx gives as the kernel's.
fn of_scx(s: &scx_paths::PathSeg) -> Result<PathSeg> {
    let v = |p: scx_num::vector3d::Point3| Vec3::new(p.x, p.y, p.z);
    Ok(match *s {
        scx_paths::PathSeg::Line { a, b } => PathSeg::Line { a: v(a), b: v(b) },
        scx_paths::PathSeg::Arc { a, centre, axis, angle } => {
            PathSeg::Arc { a: v(a), center: v(centre), axis: Vec3::new(axis.x, axis.y, axis.z), angle }
        }
        scx_paths::PathSeg::Helix { a, centre, axis, angle, rise } => {
            PathSeg::Helix { a: v(a), center: v(centre), axis: Vec3::new(axis.x, axis.y, axis.z), angle, rise }
        }
        scx_paths::PathSeg::Bezier(b) => {
            let ctrl: Vec<HPoint> = b.ctrl().iter().map(|q| HPoint { x: q[0], y: q[1], z: q[2], w: q[3] }).collect();
            PathSeg::Bezier(SpaceBezier::new(&ctrl).ok_or_else(|| KernelError::Invalid("a path span scx gave does not evaluate".into()))?)
        }
    })
}

fn path_refused(e: scx_paths::PathCause) -> KernelError {
    KernelError::Invalid(format!("the curve as a path: {e:?}"))
}

/// Edge `edge` of `body` (its index in the body's edge order) as the path segments that are its
/// curve exactly, from its start vertex to its end (`scx_paths::edge_segs`): a line, an arc,
/// rational quadratic spans of an ellipse, the Bézier spans of a NURBS curve between its knots.
pub fn edge_path(body: &Body, edge: usize) -> Result<Vec<PathSeg>> {
    let brep = body.scx()?;
    // At the body's resolution: a NURBS span stored as a line or arc within its zone comes back as
    // that line or arc, so a sweep along it is exact.
    let segs = scx_paths::edge_segs(brep, body.edge_id(edge)?, brep.resolution()).map_err(path_refused)?;
    segs.iter().map(of_scx).collect()
}

/// The sketch segments `segs` on `plane` projected along `direction` (pointing from them toward
/// the face) onto the face of `body` at `face_at` (`scx_paths::project_onto_face`), as the curves
/// of the pieces of the projection that stay on the face, each on its interval.
pub fn project_onto_face(
    body: &Body,
    face_at: Vec3,
    plane: &Plane,
    segs: &[solidcraft_values::Seg2],
    direction: Vec3,
) -> Result<Vec<(Curve, [f64; 2])>> {
    pieces_on_face(body, face_at, plane, segs, direction)?.ok_or_else(|| KernelError::Invalid("curve projection: no curve on the face".into()))
}

/// [`project_onto_face`]; `None` where no curve falls on the face.
fn pieces_on_face(
    body: &Body,
    face_at: Vec3,
    plane: &Plane,
    segs: &[solidcraft_values::Seg2],
    direction: Vec3,
) -> Result<Option<Vec<(Curve, [f64; 2])>>> {
    if !(face_at.is_finite() && direction.is_finite() && direction.len() > 1e-12) || segs.is_empty() || segs.len() > 4096 {
        return Err(KernelError::Invalid("curve projection: a point, a direction and 1…4096 curves".into()));
    }
    let p = |v: Vec3| scx_num::vector3d::Point3::new(v.x, v.y, v.z);
    let d = |v: Vec3| scx_num::vector3d::Vec3::new(v.x, v.y, v.z);
    let n = plane.x.cross(plane.y);
    let frame = scx_num::frame::Frame::new(p(plane.origin), d(n), d(plane.x))
        .ok_or_else(|| KernelError::Invalid("curve projection: the sketch plane".into()))?;
    let segments = segs.iter().map(crate::scx::ops::sweeps::segment).collect::<Result<Vec<_>>>()?;
    let brep = body.scx()?;
    let projection = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        let made = scx_paths::project_onto_face(brep, p(face_at), &frame, &segments, d(direction), &mut budget, cx.stop);
        cx.scratch.note_charged(budget.used());
        made
    });
    match projection {
        Ok(p) => Ok(Some(p.pieces.into_iter().map(|o| (o.curve, [o.extent.min(), o.extent.max()])).collect())),
        Err(scx_paths::ProjectCause::Empty) => Ok(None),
        Err(scx_paths::ProjectCause::NoFace) => Err(KernelError::Invalid("curve projection: no face of the body at the point".into())),
        Err(e) => Err(KernelError::Failed(format!("curve projection: {e:?}"))),
    }
}

/// The parameters inside `interval` where `curve` (a curve [`project_onto_face`] made), seen along
/// `direction`, turns back on itself: where it crosses the outline of the face it lies on, seen
/// that way, from the side the projection meets first to the side behind (#36278). Ascending.
///
/// The curve turns where its tangent runs along `direction`. scx finds, proved, every place the
/// tangent is square to each of two directions square to `direction` and to each other
/// (`scx_curve::Curve::property_zeros`, `Property::Across`); a place where the whole part across
/// vanishes is a turn, so a bend that does not run along `direction` is none.
///
/// # Errors
/// When the search could not find them all, or was stopped: the turns are then not known.
pub fn projection_folds(curve: &Curve, interval: [f64; 2], direction: Vec3) -> Result<Vec<f64>> {
    /// How small, against the speed, the part of the derivative across the direction is at a turn.
    const TURN: f64 = 1e-6;
    folds_within(curve, interval, direction, TURN)
}

/// How much of `curve`'s speed at `t` runs across the unit direction `d` (0 to 1), and which way.
fn across(curve: &Curve, t: f64, d: Vec3) -> (f64, Vec3) {
    let [w] = curve.jet::<1>(t, scx_nurbs::Approach::Above).d;
    let w = Vec3::new(w.x, w.y, w.z);
    let over = w - d * w.dot(d);
    (over.len() / w.len().max(f64::MIN_POSITIVE), over)
}

/// The turns of a curve that was fitted to a projection, inside `interval`, ascending. Where the true
/// projection turns back, its tangent runs along `direction`; the fit's two parts across the
/// direction pass through zero a little apart there, so its tangent need not run along it exactly
/// anywhere, and [`projection_folds`] finds no turn (#36676). Taken is a place where one part is zero
/// and the other small, and the curve runs back the way it came, seen along `direction`, on the
/// other side of it.
fn fitted_folds(curve: &Curve, interval: [f64; 2], direction: Vec3) -> Result<Vec<f64>> {
    /// How much of the speed may run across the direction where the fit turns (3 degrees).
    const NEAR: f64 = 0.05;
    /// How far, against the interval, the places one turn is found at lie apart, and how far either
    /// side of it the curve's way is read.
    const APART: f64 = 0.01;
    let Some(d) = direction.normalized() else { return Ok(Vec::new()) };
    let (a, b) = (interval[0].min(interval[1]), interval[0].max(interval[1]));
    let apart = APART * (b - a);
    let mut found: Vec<Vec<f64>> = Vec::new();
    for t in folds_within(curve, interval, direction, NEAR)? {
        match found.last_mut() {
            Some(group) if group.last().is_some_and(|l| t - l <= apart) => group.push(t),
            _ => found.push(vec![t]),
        }
    }
    Ok(found
        .into_iter()
        .filter_map(|group| {
            let (first, last) = (*group.first()?, *group.last()?);
            let (before, after) = ((first - apart).max(0.5 * (a + first)), (last + apart).min(0.5 * (last + b)));
            let back = across(curve, before, d).1.dot(across(curve, after, d).1) < 0.0;
            let least = group.into_iter().min_by(|x, y| across(curve, *x, d).0.total_cmp(&across(curve, *y, d).0))?;
            back.then_some(least)
        })
        .collect())
}

/// [`projection_folds`], where at most `turn` of the curve's speed runs across the direction.
fn folds_within(curve: &Curve, interval: [f64; 2], direction: Vec3, turn: f64) -> Result<Vec<f64>> {
    /// How near square (the cosine) the tangent is held to be to a direction across.
    const SQUARE: f64 = 1e-9;
    let [a, b] = interval;
    let (mut a, mut b) = (a.min(b), a.max(b));
    if let Curve::Nurbs(n) = curve {
        let domain = n.domain();
        (a, b) = (a.max(domain.min()), b.min(domain.max()));
    }
    let Some(d) = direction.normalized() else { return Ok(Vec::new()) };
    let Some(over) = scx_num::extent1d::Extent1d::new(a, b).filter(|_| a < b) else { return Ok(Vec::new()) };
    let side = d.any_perp();
    let lost =
        |why: &dyn std::fmt::Display| KernelError::Invalid(format!("projected curve: where it turns behind the face could not be found: {why}"));
    let mut found = Vec::new();
    for e in [side, d.cross(side)] {
        let e = scx_num::vector3d::Vec3::new(e.x, e.y, e.z).normalized().ok_or_else(|| lost(&"a direction across it"))?;
        let zeros = crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            let zeros = curve.property_zeros(over, scx_curve::Property::Across(e), SQUARE, &mut budget, cx.stop);
            cx.scratch.note_charged(budget.used());
            zeros
        })
        .map_err(|e| lost(&format!("{e:?}")))?;
        // A stretch over which the tangent stays square to one direction across (a curve in a
        // plane along the view) says nothing by itself: the other direction finds its turns.
        found.extend(zeros.iter().filter(|z| !matches!(z, scx_curve::Zero::Along(_))).map(|z| z.start()));
    }
    let mut out: Vec<f64> = found.into_iter().filter(|&t| t > a && t < b && across(curve, t, d).0 <= turn).collect();
    out.sort_by(f64::total_cmp);
    // A turn both directions find once.
    out.dedup_by(|x, y| (*x - *y).abs() <= 1e-9 * (b - a));
    Ok(out)
}

/// One piece of a projection onto a face ([`project_past_face`]) and its continuation past the
/// face's edges.
#[derive(Debug, Clone, PartialEq)]
pub struct PastFace {
    /// The projection onto the face, cut at its edges, as [`project_onto_face`] gives it. Empty for
    /// a span wholly past the edges of a curve that meets the face with another of its spans.
    pub on_face: Vec<(Curve, [f64; 2])>,
    /// The same projection continued past the face's edges on the face's surface extended,
    /// holding every curve of [`PastFace::on_face`]; `None` where it cannot be continued.
    pub whole: Option<(Curve, [f64; 2])>,
    /// The continuation stops short of the curve's end, where the surface's extension ends.
    pub cut: bool,
}

/// [`project_onto_face`] with each piece on the face continued past the face's edges on the
/// face's surface extended, untrimmed, until the curve ends (main's #36065). On a flat face: each
/// sketch curve that meets the face, projected onto the face's whole plane. On a curved face, a
/// projection that passes no edge is whole as it is ([`whole_on_face`]); scx has no continuation there
/// for one that does (PF9937), which is refused by name.
pub fn project_past_face(body: &Body, face_at: Vec3, plane: &Plane, segs: &[solidcraft_values::Seg2], direction: Vec3) -> Result<Vec<PastFace>> {
    let bad = || KernelError::Invalid("curve projection: a point, a direction and 1…4096 curves".into());
    if !face_at.is_finite() || !direction.is_finite() || segs.is_empty() || segs.len() > 4096 {
        return Err(bad());
    }
    let along = direction.normalized().ok_or_else(bad)?;
    let face = crate::surfaces::nearest_face(body, face_at)?;
    let Some(floor) = body.face_plane(face) else {
        return whole_on_face(body, face_at, plane, segs, direction)?.ok_or_else(|| {
            crate::scx::gaps::unported(
                crate::scx::gaps::Gap::CurveSheetTools,
                "continuing a projected curve past the edge of a face that is not flat",
            )
            .into()
        });
    };
    let on = segs.iter().map(|seg| pieces_on_face(body, face_at, plane, std::slice::from_ref(seg), direction)).collect::<Result<Vec<_>>>()?;
    // Segments that run on one into the next are one curve (a spline's spans): a span wholly past
    // the edge goes on from the one that met the face.
    let mut run = 0_usize;
    let mut runs = vec![0_usize];
    for pair in segs.windows(2) {
        if let [a, b] = pair {
            run += usize::from((b.start() - a.end()).len() > 1e-9);
        }
        runs.push(run);
    }
    let met: std::collections::BTreeSet<usize> = runs.iter().zip(&on).filter(|(_, o)| o.is_some()).map(|(r, _)| *r).collect();
    let mut out = Vec::new();
    for ((seg, on_face), run) in segs.iter().zip(on).zip(&runs) {
        let one = std::slice::from_ref(seg);
        // A curve that misses the face has nothing to continue; the others may not miss it.
        let on_face = match on_face {
            Some(on_face) => on_face,
            None if met.contains(run) => Vec::new(),
            None => continue,
        };
        // A square of the face's plane that holds the whole curve's shadow with room to spare.
        let spots = seg
            .polyline(1e-2)
            .into_iter()
            .map(|q| crate::route::points::line_plane_point(&floor, plane.to_world(q), along).map(|p| floor.to_local(p)))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| KernelError::Invalid("curve projection: the direction runs along the face".into()))?;
        let reach = spots.iter().map(|q| q.x.abs().max(q.y.abs())).fold(1.0, f64::max) * 2.0;
        let corner = |x: f64, y: f64| solidcraft_values::Vec2::new(x * reach, y * reach);
        let square = solidcraft_values::Loop2::polygon(&[corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]);
        let sheet = crate::surfaces::patch_region(&floor, &Region2 { outer: square, holes: Vec::new() })?;
        let mut whole = project_onto_face(&sheet, floor.origin, plane, one, direction)?;
        // The curve as one piece, or no continuation of it.
        let whole = if whole.len() == 1 { whole.pop() } else { None };
        out.push(PastFace { on_face, cut: whole.is_none(), whole });
    }
    if out.is_empty() {
        return Err(KernelError::Invalid("curve projection: no curve on the face".into()));
    }
    Ok(out)
}

/// The projection of `segs` onto a curved face where it passes no edge of it, so nothing is left to
/// continue: each piece runs back into itself, or from one end of its sketch curve to the other. Cut
/// where it turns behind the face, each part on its own. `None` where a piece ends anywhere else.
fn whole_on_face(body: &Body, face_at: Vec3, plane: &Plane, segs: &[solidcraft_values::Seg2], direction: Vec3) -> Result<Option<Vec<PastFace>>> {
    let Some(along) = direction.normalized() else { return Ok(None) };
    let near = 1e-6 * body.size().max(1.0);
    let mut out = Vec::new();
    for seg in segs {
        let ends = [plane.to_world(seg.start()), plane.to_world(seg.end())];
        // Whether `p` is on the projecting line through an end of the sketch curve.
        let at_an_end = |p: Vec3| {
            ends.iter().any(|e| {
                let off = p - *e;
                (off - along * off.dot(along)).len() <= near
            })
        };
        let Some(pieces) = pieces_on_face(body, face_at, plane, std::slice::from_ref(seg), direction)? else { continue };
        for (curve, [a, b]) in pieces {
            let point = |t: f64| {
                let p = curve.point(t);
                Vec3::new(p.x, p.y, p.z)
            };
            let (from, to) = (point(a), point(b));
            if from.dist(to) > near && !(at_an_end(from) && at_an_end(to)) {
                return Ok(None);
            }
            let mut cuts = vec![a];
            cuts.extend(projection_folds(&curve, [a, b], direction)?);
            cuts.push(b);
            for part in cuts.windows(2) {
                let &[p, q] = part else { continue };
                let part = (curve.clone(), [p, q]);
                out.push(PastFace { on_face: vec![part.clone()], whole: Some(part), cut: false });
            }
        }
    }
    if out.is_empty() {
        return Err(KernelError::Invalid("curve projection: no curve on the face".into()));
    }
    Ok(Some(out))
}

/// A curve [`project_onto_face_with_turns`] made.
#[derive(Debug, Clone, PartialEq)]
pub struct Turning {
    pub curve: Curve,
    pub interval: [f64; 2],
    /// The parameters inside `interval`, ascending, where the curve, seen along the projection,
    /// turns back on itself: where it crosses the outline of the face's surface seen that way, from
    /// the side the projection meets first to the side behind, or back.
    pub turns: Vec<f64>,
}

/// [`project_onto_face`], each curve with its turns, told as a fitted curve's (`fitted_folds`)
/// (main's #36958).
///
/// # Errors
/// As [`project_onto_face`], and where a curve's turns could not all be found.
pub fn project_onto_face_with_turns(
    body: &Body,
    face_at: Vec3,
    plane: &Plane,
    segs: &[solidcraft_values::Seg2],
    direction: Vec3,
) -> Result<Vec<Turning>> {
    project_onto_face(body, face_at, plane, segs, direction)?
        .into_iter()
        .map(|(curve, interval)| {
            let turns = fitted_folds(&curve, interval, direction)?;
            Ok(Turning { curve, interval, turns })
        })
        .collect()
}

/// Whether `body` hides the middle of `piece` (a curve [`project_past_face`] made on face `face`)
/// from `source`, the plane of the curve projected along unit `direction`: the line through it meets
/// the body between the two, decided on the exact faces. The curve's own meeting is the one on
/// `face` nearest its middle. A meeting within `on_source` of the plane on another face is the face
/// the source lies on, which the projection goes on through. A line that runs in the plane starts
/// outside the body. `false` where the line misses `face`.
pub fn projection_hidden(body: &Body, face: usize, source: &Plane, piece: &(Curve, [f64; 2]), direction: Vec3, on_source: f64) -> Result<bool> {
    let (curve, [a, b]) = piece;
    let mid = curve.point(0.5 * (a + b));
    let mid = Vec3::new(mid.x, mid.y, mid.z);
    if !mid.is_finite() {
        return Err(KernelError::Invalid("projected curve: no middle point".into()));
    }
    let size = body.size().max(1e-9);
    let start = crate::route::points::line_plane_point(source, mid, direction).unwrap_or(mid - direction * (2.0 * size));
    let ahead = start.dist(mid);
    let hits = body.face_hits_by_ray(start.into(), direction.into())?;
    let own = hits.iter().filter(|h| h.face == face).map(|h| h.distance).min_by(|p, q| (p - ahead).abs().total_cmp(&(q - ahead).abs()));
    let Some(own) = own else { return Ok(false) };
    let apart = size * 1e-6;
    Ok(hits.iter().any(|h| h.distance < own - apart && (h.face == face || h.distance > on_source)))
}

/// The face `face` of `body` through `at` cut along `along` by the plane through `at` that holds
/// the face's normal there and `along` (`scx_paths::face_section_along`): the section's curves on
/// that face, each on its interval.
pub fn face_section_along(body: &Body, face: usize, at: Vec3, along: Vec3) -> Result<Vec<(Curve, [f64; 2])>> {
    let p = scx_num::vector3d::Point3::new(at.x, at.y, at.z);
    let d = scx_num::vector3d::Vec3::new(along.x, along.y, along.z);
    let brep = body.scx()?;
    let id = body.face_id(face)?;
    let done = crate::scx::with_cx(|cx| scx_paths::face_section_along(brep, id, p, d, cx))
        .map_err(|e| KernelError::Invalid(format!("face section: {e:?}")))?;
    let mut out = Vec::new();
    for e in done.body.edges() {
        if let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() {
            out.push((curve.clone(), [interval.min(), interval.max()]));
        }
    }
    if out.is_empty() {
        return Err(KernelError::Invalid("face section: no curve on the face".into()));
    }
    Ok(out)
}

/// The curve `c` on `[t0, t1]` as path segments ([`edge_path`], `scx_paths::curve_segs`).
pub fn curve_path(c: &Curve, interval: [f64; 2]) -> Result<Vec<PathSeg>> {
    // A free curve belongs to no body: read it at the document's resolution.
    let res = crate::scx::with_cx(|cx| cx.doc.resolution());
    let segs = scx_paths::curve_segs(c, interval, res).map_err(path_refused)?;
    segs.iter().map(of_scx).collect()
}

/// Lines within this angle (radians) of each other, either way along, are one direction: a
/// hundredth of a degree. An app comparing edges that run parallel passes it to
/// [`directions_parallel`]; an edge's own pieces run along its line within it ([`edge_line`]).
pub const PARALLEL_ANGLE: f64 = 0.01 * std::f64::consts::PI / 180.0;

/// An edge that runs along one straight line: its ends from its start vertex to its end, and the
/// line's unit direction in the edge's way from its start to its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLine {
    /// The edge's start.
    pub start: Vec3,
    /// The edge's end.
    pub end: Vec3,
    /// The unit direction of the line it runs along.
    pub direction: Vec3,
}

/// Edge `edge` of `body` when its curve is one straight line: a line, or straight pieces end to
/// end along one line. `None` for an edge the body does not have, a curved or degenerate edge,
/// and a curve that is not given as straight pieces (a B-spline).
///
/// An app that selects the edges running parallel to one asks this of every edge and compares the
/// answers with [`directions_parallel`]; it keeps the selection, not the maths.
#[must_use]
pub fn edge_line(body: &Body, edge: usize) -> Option<EdgeLine> {
    let path = edge_path(body, edge).ok()?;
    let ends = |seg: &PathSeg| match seg {
        PathSeg::Line { a, b } => Some((*a, *b)),
        _ => None,
    };
    let (start, _) = ends(path.first()?)?;
    let (_, end) = ends(path.last()?)?;
    let along = (end - start).normalized()?;
    // Every piece runs along that line; a piece with no direction is one of no length, which says
    // nothing about it.
    let on_line = |(a, b): (Vec3, Vec3)| match (b - a).normalized() {
        None => true,
        Some(p) => directions_parallel(along, p, PARALLEL_ANGLE),
    };
    path.iter().all(|seg| ends(seg).is_some_and(on_line)).then_some(EdgeLine { start, end, direction: along })
}

/// Whether the directions `a` and `b` run parallel, either way along, within `angle` radians: the
/// cosine of the angle between them against the cosine of `angle`. A direction of no length, or
/// one with numbers that are not finite, is parallel to nothing.
#[must_use]
pub fn directions_parallel(a: Vec3, b: Vec3, angle: f64) -> bool {
    if !(a.is_finite() && b.is_finite()) {
        return false;
    }
    match (a.normalized(), b.normalized()) {
        (Some(a), Some(b)) => a.dot(b).abs() >= angle.det_cos(),
        _ => false,
    }
}

/// A sketch segment on `plane` as the curve in space that is it, on its interval, running the
/// segment's way: a line (0 to 1), a circle (an arc's; clockwise ones turned over), a cubic or
/// Bézier as a NURBS curve of its degree, a conic as a rational quadratic. `None` for a segment
/// with non-finite numbers.
pub fn sketch_record_curve(plane: &Plane, s: &solidcraft_values::Seg2) -> Option<(Curve, [f64; 2])> {
    use scx_num::vector3d::{Point3, Vec3 as XVec3};
    use solidcraft_values::Seg2;
    let w = |p: solidcraft_values::Vec2| {
        let q = plane.to_world(p);
        Point3::new(q.x, q.y, q.z)
    };
    let d = |v: Vec3| XVec3::new(v.x, v.y, v.z);
    let nurbs = |pts: &[(solidcraft_values::Vec2, f64)]| -> Option<Curve> {
        let n = pts.len().checked_sub(1)?;
        let knots = std::iter::repeat_n(0.0, n + 1).chain(std::iter::repeat_n(1.0, n + 1)).collect();
        let knots = scx_nurbs::KnotVector::new(n, knots).ok()?;
        let points = pts.iter().map(|(p, _)| {
            let q = w(*p);
            [q.x, q.y, q.z]
        });
        let weights = pts.iter().any(|(_, k)| *k != 1.0).then(|| pts.iter().map(|(_, k)| *k).collect());
        scx_nurbs::NurbsCurve::new(knots, points.collect(), weights).ok().map(|c| Curve::Nurbs(std::sync::Arc::new(c)))
    };
    let out = match *s {
        Seg2::Line { a, b } => (Curve::Line(scx_curve::Line::through(w(a), w(b)).ok()?), [0.0, 1.0]),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite()) {
                return None;
            }
            let (sense, t0) = if sweep >= 0.0 { (scx_num::frame::Sense::Forward, start) } else { (scx_num::frame::Sense::Reversed, -start) };
            let frame = scx_num::frame::Frame::new(w(center), d(plane.x.cross(plane.y)), d(plane.x))?;
            let circle = scx_curve::Circle::new(frame, scx_num::units::Length::from_mm(radius), sense).ok()?;
            (Curve::Circle(circle), [t0, t0 + sweep.abs()])
        }
        Seg2::Cubic { p0, p1, p2, p3 } => (nurbs(&[(p0, 1.0), (p1, 1.0), (p2, 1.0), (p3, 1.0)])?, [0.0, 1.0]),
        Seg2::Bezier { n, p } => (nurbs(&p.get(..=usize::from(n))?.iter().map(|q| (*q, 1.0)).collect::<Vec<_>>())?, [0.0, 1.0]),
        Seg2::Conic { a, apex, b, w: wt } if wt.is_finite() && wt > 0.0 => (nurbs(&[(a, 1.0), (apex, wt), (b, 1.0)])?, [0.0, 1.0]),
        Seg2::Conic { .. } => return None,
    };
    out.1.iter().all(|t| t.is_finite()).then_some(out)
}

/// A whole ellipse drawn on `plane` as the curve in space that is it, on its interval: its centre,
/// the end of its major axis and its minor radius. `None` where it is none: numbers that are not
/// finite, or an axis with no length.
pub fn sketch_record_ellipse(
    plane: &Plane,
    center: solidcraft_values::Vec2,
    major: solidcraft_values::Vec2,
    minor: f64,
) -> Option<(Curve, [f64; 2])> {
    use solidcraft_math::sketch;
    let axis = sketch::line_direction(center, major)?;
    let reach = sketch::along(major - center, axis);
    if ![reach, minor].iter().all(|r| r.is_finite() && *r > 0.0) {
        return None;
    }
    let (o, x) = (sketch::plane_to_world(plane, center), sketch::plane_dir_to_world(plane, axis));
    let d = |v: Vec3| scx_num::vector3d::Vec3::new(v.x, v.y, v.z);
    let frame = scx_num::frame::Frame::new(scx_num::vector3d::Point3::new(o.x, o.y, o.z), d(plane.x.cross(plane.y)), d(x))?;
    let mm = scx_num::units::Length::from_mm;
    let ellipse = scx_curve::Ellipse::new(frame, mm(reach), mm(minor), scx_num::frame::Sense::Forward).ok()?;
    Some((Curve::Ellipse(ellipse), [0.0, std::f64::consts::TAU]))
}

/// A control point spline drawn on `plane` as the curve in space that is it, on its domain: its
/// degree, its full `knots`, a weight for each point and its control points. All weights alike
/// make a plain B-spline; others are taken with the largest as 1, which leaves the curve as it is
/// and keeps the weighted points finite. `None` where the counts do not fit, a weight is not
/// positive or a number is not finite.
pub fn sketch_record_spline(
    plane: &Plane,
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    points: &[solidcraft_values::Vec2],
) -> Option<(Curve, [f64; 2])> {
    let n = points.len();
    let counts = degree >= 1 && n > degree && weights.len() == n && Some(knots.len()) == n.checked_add(degree)?.checked_add(1);
    let finite = knots.iter().chain(weights).all(|x| x.is_finite()) && points.iter().all(|p| p.x.is_finite() && p.y.is_finite());
    if !counts || !finite || weights.iter().any(|w| *w <= 0.0) {
        return None;
    }
    let interval = [*knots.get(degree)?, *knots.get(n)?];
    if !(interval[0] < interval[1]) {
        return None;
    }
    let world: Vec<[f64; 3]> = points.iter().map(|p| plane.to_world(*p)).map(|q| [q.x, q.y, q.z]).collect();
    let largest = weights.iter().copied().fold(0.0, f64::max);
    let own = weights.windows(2).any(|w| matches!(w, [a, b] if a != b)).then(|| weights.iter().map(|w| w / largest).collect());
    let knots = scx_nurbs::KnotVector::new(degree, knots.to_vec()).ok()?;
    let curve = scx_nurbs::NurbsCurve::new(knots, world, own).ok()?;
    Some((Curve::Nurbs(std::sync::Arc::new(curve)), interval))
}

/// A rational Bézier span in space (a [`PathSeg::Bezier`]): degree 1…[`MAX_BEZIER_DEGREE`],
/// homogeneous control points `(x·w, y·w, z·w, w)` with positive weights, on 0…1. A drawn 3D
/// spline's spans are cubics of weight one; an edge's NURBS curve and an ellipse are spans of
/// their degree, exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpaceBezier {
    n: u8,
    p: [HPoint; MAX_BEZIER_CTRL],
}

/// Pieces a span's length is integrated over (8-point Gauss–Legendre on each).
const LENGTH_PIECES: usize = 16;

/// Nodes and weights of the 8-point Gauss–Legendre rule on [-1, 1].
pub(crate) const GAUSS_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
];

impl SpaceBezier {
    /// The span over `ctrl` (2…[`MAX_BEZIER_CTRL`] finite homogeneous points, positive weights).
    pub fn new(ctrl: &[HPoint]) -> Option<SpaceBezier> {
        let n = u8::try_from(ctrl.len().checked_sub(1)?).ok()?;
        if !(1..=MAX_BEZIER_DEGREE as u8).contains(&n) || ctrl.iter().any(|q| !q.is_finite() || !(q.w > 0.0)) {
            return None;
        }
        let mut p = [HPoint::ZERO; MAX_BEZIER_CTRL];
        p.get_mut(..ctrl.len())?.copy_from_slice(ctrl);
        Some(SpaceBezier { n, p })
    }

    /// The cubic over `p` (weights one).
    pub fn cubic(p: [Vec3; 4]) -> Option<SpaceBezier> {
        SpaceBezier::new(&p.map(|q| HPoint::weighted(q, 1.0)))
    }

    pub fn degree(&self) -> usize {
        usize::from(self.n)
    }

    /// The homogeneous control points.
    pub fn ctrl(&self) -> &[HPoint] {
        self.p.get(..=self.degree()).unwrap_or(&[])
    }

    /// The point at `x` (0…1).
    pub fn point(&self, x: f64) -> Option<Vec3> {
        bezier_point(self.ctrl(), x).project()
    }

    pub fn start(&self) -> Vec3 {
        self.ctrl().first().and_then(|q| q.project()).unwrap_or_default()
    }

    pub fn end(&self) -> Vec3 {
        self.ctrl().last().and_then(|q| q.project()).unwrap_or_default()
    }

    /// The derivative at `x`: the quotient rule on the homogeneous curve and its hodograph.
    pub fn derivative(&self, x: f64) -> Option<Vec3> {
        let c = self.ctrl();
        let n = self.degree() as f64;
        let hodograph: Vec<HPoint> = c.windows(2).map(|w| (w[1] - w[0]) * n).collect();
        let (h, d) = (bezier_point(c, x), bezier_point(&hodograph, x));
        (h.w.abs() > f64::MIN_POSITIVE).then(|| (d.xyz() * h.w - h.xyz() * d.w) * (1.0 / (h.w * h.w))).filter(|v| v.is_finite())
    }

    /// The span the other way round.
    pub fn reversed(&self) -> SpaceBezier {
        let mut r = *self;
        if let Some(c) = r.p.get_mut(..=self.degree()) {
            c.reverse();
        }
        r
    }

    /// The span carried by the affine map `f` of points (weights kept: an affine image of a
    /// rational Bézier is the Bézier of the images of its control points).
    pub fn mapped(&self, f: impl Fn(Vec3) -> Vec3) -> Option<SpaceBezier> {
        let ctrl: Vec<HPoint> = self.ctrl().iter().map(|q| q.project().map(|p| HPoint::weighted(f(p), q.w))).collect::<Option<_>>()?;
        SpaceBezier::new(&ctrl)
    }

    fn speed(&self, x: f64) -> Option<f64> {
        self.derivative(x).map(Vec3::len)
    }

    /// The length from `a` to `b` (8-point Gauss–Legendre).
    fn length_between(&self, a: f64, b: f64) -> Option<f64> {
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        GAUSS_8.iter().try_fold(0.0, |sum, (x, w)| Some(sum + w * half * self.speed(mid + half * x)?))
    }

    /// The length before each of the [`LENGTH_PIECES`] pieces, and the whole length last.
    fn lengths(&self) -> Option<Vec<f64>> {
        let mut out = vec![0.0];
        for i in 0..LENGTH_PIECES {
            let (a, b) = (i as f64 / LENGTH_PIECES as f64, (i + 1) as f64 / LENGTH_PIECES as f64);
            out.push(out.last().copied().unwrap_or(0.0) + self.length_between(a, b)?);
        }
        out.last().is_some_and(|t| t.is_finite()).then_some(out)
    }

    /// Its length (`None` for a span that does not evaluate).
    pub fn length(&self) -> Option<f64> {
        self.lengths()?.last().copied()
    }

    /// The point `f` (0…1) of the way along the span by length, and the unit direction there.
    pub fn along(&self, f: f64) -> Option<(Vec3, Vec3)> {
        let table = self.lengths()?;
        let want = table.last()? * f.clamp(0.0, 1.0);
        let k = table.partition_point(|l| *l <= want).saturating_sub(1).min(LENGTH_PIECES - 1);
        let (a, before) = (k as f64 / LENGTH_PIECES as f64, *table.get(k)?);
        let (mut lo, mut hi) = (a, (k + 1) as f64 / LENGTH_PIECES as f64);
        for _ in 0..60 {
            let x = 0.5 * (lo + hi);
            if before + self.length_between(a, x)? < want {
                lo = x;
            } else {
                hi = x;
            }
        }
        let x = 0.5 * (lo + hi);
        Some((self.point(x)?, self.derivative(x)?.normalized()?))
    }

    /// Points along the span, without its start, every chord within `tol` of it (by the bound
    /// on the homogeneous second differences, as for a polynomial span of weight one; a rational
    /// span's homogeneous bound over its smallest weight).
    pub fn polyline(&self, tol: f64) -> Vec<Vec3> {
        let c = self.ctrl();
        let n = self.degree() as f64;
        let wmin = c.iter().map(|q| q.w).fold(f64::INFINITY, f64::min).max(1e-12);
        let bend = c.windows(3).map(|w| (w[0] - w[1] * 2.0 + w[2]).xyz().len()).fold(0.0, f64::max) * n * (n - 1.0).max(1.0) / wmin;
        let k = ((bend / (8.0 * tol.max(1e-9))).sqrt().ceil() as usize).clamp(1, 512);
        (1..=k).filter_map(|i| self.point(i as f64 / k as f64)).collect()
    }
}

#[cfg(test)]
mod helix_span_tests {
    use super::*;

    /// scx's helix span (PF5848) on the kernel's path: one turn of radius 10 about Z rising a
    /// pitch of 5 is read by scx's closed forms, its end (10, 0, 5), its length 2π·√(10² + c²)
    /// with c = 5/2π the rise per radian, its middle half a turn round at height 2.5 heading −y
    /// and up, and its reverse running from the end back to the start. No path scx gives today
    /// holds one (edges and curves become lines, arcs and spans), so this is the kernel's own
    /// reading of it.
    #[test]
    fn a_helix_span_is_read_by_scx_closed_forms() {
        let tau = std::f64::consts::TAU;
        let c = 5.0 / tau;
        let p = |x: f64, y: f64, z: f64| scx_num::vector3d::Point3::new(x, y, z);
        let h = scx_paths::PathSeg::Helix {
            a: p(10.0, 0.0, 0.0),
            centre: p(0.0, 0.0, 0.0),
            axis: scx_num::vector3d::Vec3::new(0.0, 0.0, 1.0),
            angle: tau,
            rise: c,
        };
        let seg = of_scx(&h).unwrap();
        assert!(matches!(seg, PathSeg::Helix { .. }), "{seg:?}");
        assert!(seg.start().dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-12);
        assert!(seg.end().dist(Vec3::new(10.0, 0.0, 5.0)) < 1e-9, "{:?}", seg.end());
        let want = tau * solidcraft_math::det::sqrt(100.0 + c * c);
        assert!((seg.length().unwrap() - want).abs() < 1e-9 * want, "{:?} vs {want}", seg.length());
        let (mid, dir) = seg.along(0.5).unwrap();
        assert!(mid.dist(Vec3::new(-10.0, 0.0, 2.5)) < 1e-9, "{mid:?}");
        assert!(dir.y < 0.0 && dir.z > 0.0 && (dir.len() - 1.0).abs() < 1e-12, "{dir:?}");
        let back = seg.reversed();
        assert!(back.start().dist(seg.end()) < 1e-9 && back.end().dist(seg.start()) < 1e-9, "{back:?}");
        assert!(seg.tangents().is_some());
    }

    /// A curve turns back where it runs along the direction it is seen in (main's
    /// `a_curve_turns_back_where_it_runs_along_the_direction`): a circle of radius 20 about the
    /// origin in z = 0, seen along y, at x = ±20 (0 and π); an end of the interval is no turn; seen
    /// along z, square to its plane, it never turns, and a line never does.
    #[test]
    fn a_projected_curve_turns_back_where_it_runs_along_the_view() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let arc = solidcraft_values::Seg2::Arc { center: solidcraft_values::Vec2::new(0.0, 0.0), radius: 20.0, start: 0.0, sweep: TAU };
        let (circle, _) = sketch_record_curve(&plane, &arc).unwrap();
        let y = Vec3::new(0.0, 3.0, 0.0);
        let turns = projection_folds(&circle, [-FRAC_PI_2, 3.0 * FRAC_PI_2], y).unwrap();
        assert_eq!(turns.len(), 2, "{turns:?}");
        assert!(turns[0].abs() < 1e-9 && (turns[1] - PI).abs() < 1e-9, "{turns:?}");
        let turns = projection_folds(&circle, [0.0, TAU], y).unwrap();
        assert!(turns.len() == 1 && (turns[0] - PI).abs() < 1e-9, "{turns:?}");
        assert!(projection_folds(&circle, [0.0, TAU], Vec3::Z).unwrap().is_empty());
        assert!(projection_folds(&circle, [0.0, TAU], Vec3::ZERO).unwrap().is_empty());
        let line = solidcraft_values::Seg2::Line { a: solidcraft_values::Vec2::new(0.0, 0.0), b: solidcraft_values::Vec2::new(1.0, 2.0) };
        let (line, over) = sketch_record_curve(&plane, &line).unwrap();
        assert!(projection_folds(&line, over, Vec3::X).unwrap().is_empty());
    }
}

#[cfg(test)]
mod sketch_curve_tests {
    use super::*;
    use solidcraft_values::Vec2;

    /// An ellipse and a control point spline of a sketch are the curves they are on its plane (here
    /// YZ-like: x along world Y, y along world Z), weights carried where they differ.
    #[test]
    fn sketch_ellipses_and_splines_become_their_record_curves() {
        let plane = Plane { origin: Vec3::new(5.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let v = Vec2::new;
        let at = |c: &Curve, t: f64, want: [f64; 3]| {
            let p = c.point(t);
            let off = (p.x - want[0]).abs().max((p.y - want[1]).abs()).max((p.z - want[2]).abs());
            assert!(off < 1e-12, "{p:?} at {t}, not {want:?}");
        };
        let (ellipse, over) = sketch_record_ellipse(&plane, v(1.0, 2.0), v(1.0, 8.0), 3.0).unwrap();
        assert_eq!(over, [0.0, std::f64::consts::TAU]);
        at(&ellipse, 0.0, [5.0, 1.0, 8.0]);
        at(&ellipse, std::f64::consts::FRAC_PI_2, [5.0, -2.0, 2.0]);
        assert_eq!(sketch_record_ellipse(&plane, v(1.0, 2.0), v(1.0, 2.0), 3.0), None);
        assert_eq!(sketch_record_ellipse(&plane, v(1.0, 2.0), v(1.0, 8.0), 0.0), None);

        let (knots, points) = ([0.0, 0.0, 0.0, 2.0, 2.0, 2.0], [v(0.0, 0.0), v(1.0, 2.0), v(3.0, 0.0)]);
        let (flat, over) = sketch_record_spline(&plane, 2, &knots, &[1.0; 3], &points).unwrap();
        assert_eq!(over, [0.0, 2.0]);
        assert!(matches!(&flat, Curve::Nurbs(n) if n.weights().is_none() && n.points() == [[5.0, 0.0, 0.0], [5.0, 1.0, 2.0], [5.0, 3.0, 0.0]]));
        // The same curve whatever the scale of its weights, also where a weight times a coordinate
        // is past the largest number.
        for weights in [[1.0, 0.5, 1.0], [2.0, 1.0, 2.0], [1e308, 5e307, 1e308]] {
            let (weighted, over) = sketch_record_spline(&plane, 2, &knots, &weights, &points).unwrap();
            assert_eq!(over, [0.0, 2.0]);
            assert!(matches!(&weighted, Curve::Nurbs(n) if n.weights() == Some(&[1.0, 0.5, 1.0][..])), "{weights:?}");
        }
        for (degree, weights) in [(3, vec![1.0; 3]), (2, vec![1.0; 2]), (2, vec![1.0, 0.0, 1.0]), (usize::MAX, vec![1.0; 3])] {
            assert_eq!(sketch_record_spline(&plane, degree, &knots, &weights, &points), None, "{degree} {weights:?}");
        }
    }
}

#[cfg(test)]
mod past_face_tests {
    use super::*;
    use crate::{box_solid, cylinder};
    use solidcraft_values::{Seg2, Vec2};

    fn span(c: &(Curve, [f64; 2])) -> f64 {
        let (a, b) = (c.0.point(c.1[0]), c.0.point(c.1[1]));
        (b - a).length()
    }

    /// A line 20 long drawn 5 above a 10 mm box, along x from -5 to 15 at y = 5, projected down:
    /// 10 of it lies on the top, and continued past the top's edges it is the whole 20.
    #[test]
    fn a_line_past_a_flat_face_is_continued_on_its_plane() {
        let bx = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let line = [Seg2::Line { a: Vec2::new(-5.0, 5.0), b: Vec2::new(15.0, 5.0) }];
        let from = Plane { origin: Vec3::new(0.0, 0.0, 15.0), ..Plane::XY };
        let down = Vec3::new(0.0, 0.0, -1.0);
        let pieces = project_past_face(&bx, Vec3::new(5.0, 5.0, 10.0), &from, &line, down).unwrap();
        assert_eq!((pieces.len(), pieces[0].on_face.len(), pieces[0].cut), (1, 1, false));
        assert!((span(&pieces[0].on_face[0]) - 10.0).abs() < 1e-9);
        let whole = pieces[0].whole.as_ref().unwrap();
        assert!((span(whole) - 20.0).abs() < 1e-9 && (whole.0.point(whole.1[0]).z - 10.0).abs() < 1e-9);
        // Nothing stands between it and the sketch above; from below, the box itself does.
        assert!(!projection_hidden(&bx, crate::surfaces::nearest_face(&bx, Vec3::new(5.0, 5.0, 10.0)).unwrap(), &from, whole, down, 1e-3).unwrap());
        let under = Plane { origin: Vec3::new(0.0, 0.0, -5.0), ..Plane::XY };
        let top = crate::surfaces::nearest_face(&bx, Vec3::new(5.0, 5.0, 10.0)).unwrap();
        assert!(projection_hidden(&bx, top, &under, whole, Vec3::Z, 1e-3).unwrap());
    }

    /// A curved face's continuation past its edge is refused by name (PF9937): the line on the wall of
    /// a 10 mm high cylinder runs from z = 5 to 15. One that passes no edge has nothing to continue,
    /// and is whole.
    #[test]
    fn a_curved_face_is_not_continued() {
        let can = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let from = Plane::new(Vec3::new(0.0, -20.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let on = |a: Vec2, b: Vec2| project_past_face(&can, Vec3::new(0.0, -5.0, 5.0), &from, &[Seg2::Line { a, b }], Vec3::Y);
        let e = on(Vec2::new(0.0, 5.0), Vec2::new(0.0, 15.0)).unwrap_err().to_string();
        assert!(e.contains("not flat"), "{e}");
        let round = on(Vec2::new(-2.0, 5.0), Vec2::new(2.0, 5.0)).unwrap();
        assert!(!round.is_empty() && round.iter().all(|p| p.whole.is_some() && !p.cut), "{round:?}");
    }
}

#[cfg(test)]
mod plane_crossing_tests {
    use super::*;
    use solidcraft_values::{Seg2, Vec2};

    const FAR: (Vec3, Vec3) = (Vec3::new(50.0, 0.0, 0.0), Vec3::X);

    fn has(points: &[Vec3], at: Vec3) -> bool {
        points.iter().any(|p| p.dist(at) < 1e-9)
    }

    fn cubic(p: [[f64; 2]; 4]) -> PathSeg {
        let [p0, p1, p2, p3] = p.map(|[x, y]| Vec2::new(x, y));
        PathSeg::Curve { plane: Plane::XY, seg: Seg2::Cubic { p0, p1, p2, p3 } }
    }

    /// Main's #35852: a rail's points have the exact places it crosses the sections' planes among
    /// them. A cubic from x = 4 to 10 at x = 6; an arc of radius 10 at x = 5, where y is the root of
    /// 75; an S that crosses y = 0 three times. A plane that misses, or only meets an end, changes no
    /// point.
    #[test]
    fn a_rails_points_have_its_crossings_of_the_planes() {
        let on_plane = |seg: &PathSeg, plane: (Vec3, Vec3)| -> Vec<Vec3> {
            let plain = seg.points_after_start(1e-2);
            let with = seg.points_after_start_at_planes(1e-2, &[plane]);
            assert!(plain.iter().all(|p| has(&with, *p)), "every point stays");
            with.into_iter().filter(|p| (*p - plane.0).dot(plane.1).abs() < 1e-9).collect()
        };
        let one = cubic([[4.0, 3.0], [6.0, 3.0], [8.0, 1.0], [10.0, 0.0]]);
        assert_eq!(on_plane(&one, (Vec3::new(6.0, 0.0, 0.0), Vec3::X)).len(), 1);
        let s = cubic([[0.0, 1.0], [3.0, -4.0], [7.0, 4.0], [10.0, -1.0]]);
        let crossed = on_plane(&s, (Vec3::ZERO, Vec3::Y));
        assert_eq!(crossed.len(), 3, "{crossed:?}");
        assert!(crossed.windows(2).all(|w| w[0].x < w[1].x), "in order along it: {crossed:?}");
        let arc = PathSeg::Arc { a: Vec3::new(10.0, 0.0, 0.0), center: Vec3::ZERO, axis: Vec3::Z, angle: std::f64::consts::FRAC_PI_2 };
        assert!(has(&on_plane(&arc, (Vec3::new(5.0, 0.0, 0.0), Vec3::X)), Vec3::new(5.0, 75.0f64.sqrt(), 0.0)));
        let line = PathSeg::Line { a: Vec3::new(0.1, 0.2, 0.0), b: Vec3::new(7.3, 0.4, 0.0) };
        for seg in [&one, &s, &arc, &line] {
            assert_eq!(seg.points_after_start_at_planes(1e-2, &[FAR]), seg.points_after_start(1e-2));
        }
        assert_eq!(one.points_after_start_at_planes(1e-2, &[(Vec3::new(10.0, 0.0, 0.0), Vec3::X)]), one.points_after_start(1e-2));
    }

    /// A drawn spline crosses x = 5 between its points too, and a rail that only touches y = 0, at
    /// its middle, keeps its point there.
    #[test]
    fn a_drawn_spline_and_a_touching_rail_have_their_place_on_the_plane() {
        let path = PointPath {
            pieces: vec![PathPiece::Spline { fit: vec![Vec3::ZERO, Vec3::new(4.0, 3.0, 0.0), Vec3::new(11.0, 1.0, 2.0)], reversed: false }],
        };
        let plane = (Vec3::new(5.0, 0.0, 0.0), Vec3::X);
        let (plain, with) = (path.points(), path.points_at_planes(&[plane]));
        assert_eq!(path.points_at_planes(&[]), plain);
        assert_eq!(path.points_at_planes(&[FAR]), plain);
        assert!(with.iter().any(|p| (p.x - 5.0).abs() < 1e-9), "{with:?}");
        assert!(plain.iter().all(|p| has(&with, *p)));

        let ctrl = [[0.0, 1.0], [5.0, -1.0], [10.0, 1.0]].map(|[x, y]| HPoint::weighted(Vec3::new(x, y, 0.0), 1.0));
        let touching = PathSeg::Bezier(SpaceBezier::new(&ctrl).unwrap());
        let rail = crate::path_polyline_at_planes(&[touching], &[(Vec3::ZERO, Vec3::Y)]).unwrap();
        assert!(rail.iter().any(|p| p.y.abs() < 1e-12 && (p.x - 5.0).abs() < 1e-9), "{rail:?}");
    }
}
