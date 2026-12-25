//! Not upstream (solidcore#3774): a crossing curve that ends where the intersection's crossing
//! curves meet (a node: the two surfaces touch there, and their normals are parallel) ends on
//! one span from the last trace station clear of the node, instead of the marcher's crawl into
//! it.
//!
//! The marcher's step shrinks as the normals turn parallel, so a trace that runs into a node
//! takes its last steps down to `1e-7` to `1e-9` in parameter (a cylinder tangent to a sphere at
//! its pole: the last 5e-6 mm in ten steps of 5e-7). Written one Hermite piece per step, those
//! spans have control legs under the check's coincident-point tolerance (`SmBSplineCurve` test 15)
//! and tangents the near-parallel normals leave ill-conditioned (test 14). Where the node is on a
//! surface's parametric singularity (the sphere's pole, where `u` is any), the point inversion
//! gives the end a `u` other than the branch's, and the UV curve turns there (test 13).
//!
//! [`end_at_nodes`] replaces that run, at an end of a crossing curve that one other crossing
//! curve's end at least meets (within the trace's tolerance), with one cubic span: from the trace
//! station that ends the last span longer than [`CRAWL_SHARE`] of the curve's domain, with that
//! station's point and tangent, to the curve's own end point, the span a parabola (its end
//! tangent `2 (P1 - P0) / h - d0`, the branch's direction as the station sees it). Each UV
//! curve's span is made the same way, and where its surface's parameters are singular at the
//! end (moving the end's `u` or `v` to the station's leaves its point where it is), the end takes
//! the station's `u` (or `v`): the branch's, not the inversion's, and the span leaves that
//! parameter line along the other parameter alone (a pole's meridian: no u-rate at the pole). The new family is kept
//! only where each of its spans' sampled points lies within the trace's tolerance of both surfaces
//! (the 3D curve) or of the 3D curve (each UV image), and where the check passes all three
//! curves; anywhere else, and wherever building or measuring the span fails (for any cause but
//! cancellation), the curve stays as traced. The ends stay where they are: the edges'
//! vertices do not move.
//!
//! An offset joins the pieces of a branch that runs through a node by their directions there.
//! Where patches of a surface join at the node, a traced end can bend tens of degrees onto its
//! branch's line in its last step; the new span arrives without that bend, so two pieces that
//! ran on into each other no longer do, or a third does (solidcraft#36869). Under
//! [`NodeEnds::Paired`] such an end stays as traced ([`keeps_pairs`]); under
//! [`NodeEnds::Straight`], the default, it is noted, so a caller whose operation is refused can
//! try the other.
//!
//! A trace can also miss a node on the side of both faces by its last step (solidcraft#38458). Two
//! pipes of one radius that start on one circle and then part touch where their crossing curve
//! runs into that circle: every point of the circle there is on both surfaces, so where along it
//! the curve ends is known only to rounding. Far from the origin the curve arrived 1.3e-3 mm
//! beside the end found for it and turned sideways onto it in one step, a kink the check refuses;
//! or it stopped 6e-5 mm before the circle, and the loop stayed open. No other crossing curve ends
//! there (the circle is a touching curve), so the above leaves both. [`settled_end`] runs one span,
//! from a station further back, to where the trace was heading on that side ([`side_ahead`]), under
//! the same measurement and check. Any other end is left as it is.
//!
//! A trace that turned at a node from one branch onto another is split there
//! (`super::singular_splits`), and each piece keeps the one tangent the trace had at the node over
//! its last span. [`straighten_hook`] draws that span along the piece's own branch, whatever the
//! caller's [`NodeEnds`]: the two pieces are not one curve through the node (solidcraft#36413).
//!
//! Upstream: none.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::assert_array::ObjectKey;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::{Kernel, NodeEnds};
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::knots::Side;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::Surface;

/// The share of a traced curve's domain under which [`end_at_nodes`] reads a run of spans at an
/// end as the marcher's crawl into a node (as the trace refit's floor, `TRACE_SPAN_SHARE`).
const CRAWL_SHARE: f64 = 1e-3;

/// How many stations before the last long span's end [`settled_end`] tries to start from.
const STATIONS_BACK: usize = 6;

/// The sine of the angle between two surfaces' normals under which [`side_ahead`] reads a trace's
/// end as beside a point where they touch.
const TOUCHING: f64 = 1e-3;

/// The points along the new span at which [`end_at_nodes`] measures it.
const SAMPLES: usize = 16;

/// The sine of the angle within which two ends at a node run straight on into each other
/// ([`runs_on`]): half a degree, the angle an offset's join of two pieces through a tangent
/// point allows them.
const RUNS_ON: f64 = 8.7e-3;

/// `r` with every error but a cancellation as `None`: this step is a cleanup of curves the
/// trace has already made, so whatever stops it (an unported evaluation, a preparation a
/// read-only solve asks for, any status) leaves those curves as they are, and only a stop the
/// caller asked for goes on up.
///
/// # Errors
///
/// A cancellation ([`crate::error::SolidError::is_cancelled`]).
fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A check's answer, where it could not run (for any cause but cancellation) `false`: not
/// verified.
///
/// # Errors
///
/// A cancellation.
fn verified(r: Result<bool>) -> Result<bool> {
    Ok(soft(r)?.unwrap_or(false))
}

/// A piecewise cubic Bézier curve as the trace writes it (degree 3, every inner knot held three
/// times, the ends four): its unique knots and its control points (`3 n + 1` for `n` spans).
struct Pieces {
    knots: Vec<f64>,
    points: Vec<Point3>,
}

impl Pieces {
    /// The curve's end point, its first where `start`.
    fn end(&self, start: bool) -> Option<Point3> {
        if start {
            self.points.first().copied()
        } else {
            self.points.last().copied()
        }
    }

    /// The curve's end parameter, its first where `start`.
    fn end_knot(&self, start: bool) -> Option<f64> {
        if start {
            self.knots.first().copied()
        } else {
            self.knots.last().copied()
        }
    }
}

/// `c` as [`Pieces`], `None` where it is not one (another degree, a rational curve, other
/// multiplicities: a curve the trace did not write as it is).
fn pieces(c: &Curve) -> Result<Option<Pieces>> {
    let CurveKind::BSpline(b) = c.kind() else {
        return Ok(None);
    };
    if b.degree()? != 3 || b.is_rational()? {
        return Ok(None);
    }
    let (knots, mults) = b.knots(None)?;
    let n = knots.len();
    if n < 2 {
        return Ok(None);
    }
    let held = mults
        .iter()
        .enumerate()
        .all(|(i, &m)| m == if i == 0 || i + 1 == n { 4 } else { 3 });
    let cps = b.control_points()?;
    if !held || cps.len() != 3 * (n - 1) + 1 {
        return Ok(None);
    }
    let points = cps
        .iter()
        .map(|p| {
            Point3::new(
                p.x,
                p.y,
                if p.z.is_finite() && p.z.abs() < 1e300 {
                    p.z
                } else {
                    0.0
                },
            )
        })
        .collect();
    Ok(Some(Pieces { knots, points }))
}

/// The curve of `dim` with `knots` (unique) and the Bézier `points`, as the trace writes one.
fn curve_of(dim: u64, knots: &[f64], points: &[Point3]) -> Result<Curve> {
    let n = knots.len();
    let mults: Vec<usize> = (0..n)
        .map(|i| if i == 0 || i + 1 == n { 4 } else { 3 })
        .collect();
    Ok(Curve::from(BSplineCurve::create_canonical(
        &CanonicalData {
            dim,
            degree: 3,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        },
    )?))
}

/// The point and first derivative of `c` at `t`, taken from the side of `t` away from the end
/// that `start` names (the span kept).
fn point_and_tangent(k: &Kernel, c: &Curve, t: f64, start: bool) -> Result<(Point3, Vec3)> {
    let d = c.evaluate(k, t, 1, !start, false)?;
    match d.as_slice() {
        [p, v, ..] => Ok((*p, *v)),
        _ => Err(crate::error::SolidError::invalid_input(
            "intersect::node_ends",
            "an evaluation without its derivative",
        )),
    }
}

/// `p` with its run at the end `start` names (from knot index `m` on, for the end, or up to it,
/// for the start) replaced by one span from the station at that knot, with tangent `d0` (per unit
/// parameter), to the curve's end point `end`; `flat` names a component of the end's derivative
/// that is zero (a UV curve ending on its surface's singular parameter line). The span ends at
/// parameter `t_end` with the derivative `arriving`, a parabola's where that is `None`.
#[allow(clippy::too_many_arguments)] // the span's two ends
fn with_end_span(
    p: &Pieces,
    m: usize,
    start: bool,
    d0: Vec3,
    end: Point3,
    flat: Option<usize>,
    t_end: f64,
    arriving: Option<Vec3>,
) -> Option<Pieces> {
    // the end's derivative with the component `flat` names zeroed: a UV curve leaving a
    // surface's singular parameter line runs off it along the other parameter alone (a pole's
    // meridian: no u-rate)
    let flatten = |mut d: Vec3| {
        match flat {
            Some(0) => d.x = 0.0,
            Some(1) => d.y = 0.0,
            _ => {}
        }
        d
    };
    if start {
        // the run is spans 0 .. m: kept from knot m on
        let t0 = *p.knots.get(m)?;
        let h = t0 - t_end;
        let p0 = *p.points.get(3 * m)?;
        // the span runs from `end` (at t_end) to `p0` (at t0), arriving with d0
        let d_end = flatten(arriving.unwrap_or_else(|| (p0 - end) * (2.0 / h) - d0));
        let mut knots = vec![t_end];
        knots.extend_from_slice(p.knots.get(m..)?);
        let mut points = vec![end, end + d_end * (h / 3.0), p0 - d0 * (h / 3.0)];
        points.extend_from_slice(p.points.get(3 * m..)?);
        Some(Pieces { knots, points })
    } else {
        let t0 = *p.knots.get(m)?;
        let h = t_end - t0;
        let p0 = *p.points.get(3 * m)?;
        let d_end = flatten(arriving.unwrap_or_else(|| (end - p0) * (2.0 / h) - d0));
        let mut knots = p.knots.get(..=m)?.to_vec();
        knots.push(t_end);
        let mut points = p.points.get(..=3 * m)?.to_vec();
        points.extend_from_slice(&[p0 + d0 * (h / 3.0), end - d_end * (h / 3.0), end]);
        Some(Pieces { knots, points })
    }
}

/// The knot index the run of short spans at the end `start` names begins at (the knot the last
/// long span ends on), `None` where the end has no such run of at least `least` spans or the
/// curve is all short spans.
fn crawl_start(knots: &[f64], start: bool, least: usize) -> Option<usize> {
    let n = knots.len();
    let (first, last) = (*knots.first()?, *knots.last()?);
    let floor = CRAWL_SHARE * (last - first);
    if !(floor.is_finite() && floor > 0.0) || n < 3 {
        return None;
    }
    let short = |i: usize| {
        knots
            .get(i + 1)
            .zip(knots.get(i))
            .is_some_and(|(b, a)| b - a < floor)
    };
    if start {
        let mut m = 0;
        while m + 1 < n && short(m) {
            m += 1;
        }
        // enough short spans, and a long one kept after them
        (m >= least && m + 1 < n).then_some(m)
    } else {
        let mut m = n - 1;
        while m >= 1 && short(m - 1) {
            m -= 1;
        }
        (n - 1 - m >= least && m >= 1).then_some(m)
    }
}

/// `uv_end`, the end of a UV curve on `srf`, moved onto the branch where `srf`'s parameters are
/// singular there, with the parameter that is singular (0 for `u`, 1 for `v`): where a change of
/// `u` (or `v`) at the end leaves its point within `same` of where it is (the sphere's pole: any
/// `u`), the end takes the station's `u` (or `v`), its branch's. The end as it is, and `None`,
/// otherwise.
fn branch_end(
    k: &Kernel,
    srf: &Surface,
    uv_end: Point3,
    uv_station: Point3,
    same: f64,
) -> Result<(Point3, Option<usize>)> {
    let Some(at) = soft(srf.evaluate_point(k, Point2::new(uv_end.x, uv_end.y)))? else {
        return Ok((uv_end, None));
    };
    // a change of the parameter `axis` at the end: to the station's, or a step where that is the
    // end's own
    let probe = |end: f64, station: f64| {
        if station == end {
            end + 1e-3 * (1.0 + end.abs())
        } else {
            station
        }
    };
    for axis in [0, 1] {
        let moved = if axis == 0 {
            Point2::new(probe(uv_end.x, uv_station.x), uv_end.y)
        } else {
            Point2::new(uv_end.x, probe(uv_end.y, uv_station.y))
        };
        if let Some(p) = soft(srf.evaluate_point(k, moved))? {
            if p.distance(at) <= same {
                let to = if axis == 0 {
                    Point3::new(uv_station.x, uv_end.y, 0.0)
                } else {
                    Point3::new(uv_end.x, uv_station.y, 0.0)
                };
                return Ok((to, Some(axis)));
            }
        }
    }
    Ok((uv_end, None))
}

/// One end of a crossing curve as traced: the curve, which end (`start`: its first), its point
/// and its unit direction out of the curve (`None` where its derivative is zero there or does not
/// evaluate).
struct End {
    curve: usize,
    start: bool,
    point: Point3,
    outward: Option<Vec3>,
}

impl End {
    /// The end of `c`, the curve `curve`, that `start` names.
    fn of(k: &Kernel, c: &Curve, curve: usize, start: bool) -> Result<Self> {
        let ivl = c.natural_interval();
        let t = if start { ivl.min() } else { ivl.max() };
        let point = c.evaluate_point(k, t)?;
        let outward = soft(point_and_tangent(k, c, t, start))?
            .and_then(|(_, d)| if start { -d } else { d }.length_and_unit())
            .map(|(_, unit)| unit);
        Ok(Self {
            curve,
            start,
            point,
            outward,
        })
    }

    /// Whether `other` is this same end of this same curve.
    fn is(&self, other: &Self) -> bool {
        (self.curve, self.start) == (other.curve, other.start)
    }
}

/// Whether the ends `a` and `b` run straight on into each other: two ends within `tol_3d`, their
/// directions out of their curves opposite within an angle of sine `sine`.
fn runs_on(a: &End, b: &End, tol_3d: f64, sine: f64) -> bool {
    !a.is(b)
        && a.point.distance(b.point) <= tol_3d
        && a.outward
            .zip(b.outward)
            .is_some_and(|(a, b)| a.dot(b) < 0.0 && a.cross(b).length() <= sine)
}

/// The ends of `ends` that run on into `end` within [`RUNS_ON`].
fn partners<'a>(end: &'a End, ends: &'a [End], tol_3d: f64) -> impl Iterator<Item = &'a End> {
    ends.iter()
        .filter(move |o| runs_on(end, o, tol_3d, RUNS_ON))
}

/// Whether the ends of `ends` (as traced) that run on into each other still do, and no other end
/// into them, with the end `new` in place of its traced one: an end that another runs on from
/// turns by at most half of what the angle between them leaves of [`RUNS_ON`], so they still do
/// when both turn, and one that none does is not turned onto the line of two that do. One turned
/// to meet an end that had none is what the new span is for.
fn keeps_pairs(new: &End, ends: &[End], tol_3d: f64) -> bool {
    let Some(traced) = ends.iter().find(|e| e.is(new)) else {
        return true;
    };
    if partners(traced, ends, tol_3d).next().is_none() {
        // (an end of the pair may itself turn, by half of the angle at most)
        return !ends.iter().any(|e| {
            runs_on(new, e, tol_3d, 1.5 * RUNS_ON) && partners(e, ends, tol_3d).next().is_some()
        });
    }
    let (Some(was), Some(is)) = (traced.outward, new.outward) else {
        return false;
    };
    let turned = was.cross(is).length();
    was.dot(is) > 0.0
        && partners(traced, ends, tol_3d)
            .filter_map(|o| o.outward)
            .all(|o| was.cross(o).length() + 2.0 * turned <= RUNS_ON)
}

/// Whether the check passes `c` (on `surface` for a UV curve); a check that cannot run for any
/// cause but cancellation does not verify it ([`verified`]), so it does not pass.
fn passes(k: &Kernel, c: &Curve, surface: Option<&Surface>) -> Result<bool> {
    let CurveKind::BSpline(b) = c.kind() else {
        return Ok(true);
    };
    verified(b.assert_valid_on(k, None, true, ObjectKey(0), surface))
}

/// What [`end_at_nodes`] makes of one end of crossing curve `ii`: its three curves with the new
/// end span and the deviation measured on it, `None` where the end is left as traced.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn new_end(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    (c3, u1, u2): (&Curve, &Curve, &Curve),
    ends: &[End],
    ii: usize,
    start: bool,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let (Some(p3), Some(q1), Some(q2)) = (pieces(c3)?, pieces(u1)?, pieces(u2)?) else {
        return Ok(None);
    };
    if p3.knots != q1.knots || p3.knots != q2.knots {
        return Ok(None);
    }
    let Some(m) = crawl_start(&p3.knots, start, 2) else {
        return Ok(None);
    };
    let (Some(end3), Some(e1), Some(e2), Some(t)) = (
        p3.end(start),
        q1.end(start),
        q2.end(start),
        p3.end_knot(start),
    ) else {
        return Ok(None);
    };
    // a node: another crossing curve's end meets this one
    if !ends
        .iter()
        .any(|e| e.point.distance(end3) <= tol_3d && !(e.curve == ii && e.point == end3))
    {
        return Ok(None);
    }
    let to = Target {
        t,
        ends: [end3, e1, e2],
        arriving: None,
    };
    let pieces = [&p3, &q1, &q2];
    let curves = (c3, u1, u2);
    span_from(
        k, srf1, srf2, tol_3d, curves, pieces, ends, ii, start, m, &to,
    )
}

/// Where a new end span runs to: its end parameter, the end points of the 3D and the two UV curves
/// there, and the derivatives they arrive with (`None`: a parabola's).
struct Target {
    t: f64,
    ends: [Point3; 3],
    arriving: Option<[Vec3; 3]>,
}

/// Whether the UV point `p` lies inside `dom`, off every side by more than its rounding.
fn off_the_sides(p: Point3, dom: &Extent2d) -> bool {
    let off = 2.0 * EFF_ZERO * (1.0 + dom.max_dimension());
    let (lo, hi) = (dom.min(), dom.max());
    p.x > lo.x + off && p.x < hi.x - off && p.y > lo.y + off && p.y < hi.y - off
}

/// The point at which the line from `p` along `d` first meets a side of `dom`, and the step to it
/// in units of `d`.
fn first_side(p: Point3, d: Vec3, dom: &Extent2d) -> Option<(Point3, f64)> {
    let (lo, hi) = (dom.min(), dom.max());
    let mut first: Option<(Point3, f64)> = None;
    for (axis, at, rate, low, high) in [(0, p.x, d.x, lo.x, hi.x), (1, p.y, d.y, lo.y, hi.y)] {
        let side = if rate > 0.0 { high } else { low };
        let step = (side - at) / rate;
        if !(step.is_finite() && step > 0.0) || first.is_some_and(|(_, s)| s <= step) {
            continue;
        }
        let q = p + d * step;
        let q = if axis == 0 {
            Point3::new(side, q.y, 0.0)
        } else {
            Point3::new(q.x, side, 0.0)
        };
        first = Some((q, step));
    }
    first
}

/// Where a trace that ran up to a side of both domains, beside a point where the surfaces touch
/// there, meets it: from its UV points `from` at the parameter `t`, on along `along`, the
/// derivatives of its 3D and UV curves there. Both points lie inside their domains; each UV line
/// meets its domain's side within `reach` of parameter; the two surfaces' points there are within
/// `tol_3d` of each other; and the surfaces' normals at `from` are parallel within [`TOUCHING`].
/// `None` anywhere else: a trace that ends inside the domains then had another reason to stop.
#[allow(clippy::too_many_arguments)] // the two surfaces' data
fn side_ahead(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    from: [Point3; 2],
    along: [Vec3; 3],
    t: f64,
    start: bool,
    reach: f64,
) -> Result<Option<Target>> {
    let ([e1, e2], [_, d1, d2]) = (from, along);
    let [dom1, dom2] = uv_domains;
    if !(off_the_sides(e1, dom1) && off_the_sides(e2, dom2)) {
        return Ok(None);
    }
    // out of the curve
    let out = if start { -1.0 } else { 1.0 };
    let (Some((s1, step1)), Some((s2, step2))) = (
        first_side(e1, d1 * out, dom1),
        first_side(e2, d2 * out, dom2),
    ) else {
        return Ok(None);
    };
    if step1 > reach || step2 > reach {
        return Ok(None);
    }
    let uv = |p: Point3| Point2::new(p.x, p.y);
    let normal =
        |srf: &Surface, p: Point3| soft(srf.evaluate_normal(k, uv(p), Side::Left, Side::Left));
    let (Some(n1), Some(n2)) = (normal(srf1, e1)?, normal(srf2, e2)?) else {
        return Ok(None);
    };
    let sine = n1.cross(n2).length() / (n1.length() * n2.length());
    // (a sine that is not a number does not say that they touch)
    if sine.is_nan() || sine > TOUCHING {
        return Ok(None);
    }
    let (Some(p1), Some(p2)) = (
        soft(srf1.evaluate_point(k, uv(s1)))?,
        soft(srf2.evaluate_point(k, uv(s2)))?,
    ) else {
        return Ok(None);
    };
    let apart = p1.distance(p2);
    if apart.is_nan() || apart > tol_3d {
        return Ok(None);
    }
    Ok(Some(Target {
        t: t + out * step1.max(step2),
        ends: [p1, s1, s2],
        arriving: Some(along),
    }))
}

/// The end of crossing curve `ii` that `start` names where the trace missed a node on the side of
/// both faces by its last step: it turned sideways in its last short steps, so that the check
/// refuses one of the three curves as traced, or it stopped short of the side. The curves then run
/// one span to where the trace was heading on that side ([`side_ahead`]), or to the end it turned
/// onto where that finds none, arriving in the direction the last long span has. The span starts at
/// the nearest of the [`STATIONS_BACK`] stations before that long span's end from which it holds
/// ([`span_from`]). `None` where the end is neither, and where no station's span holds.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn settled_end(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    (c3, u1, u2): (&Curve, &Curve, &Curve),
    ends: &[End],
    ii: usize,
    start: bool,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let (Some(p3), Some(q1), Some(q2)) = (pieces(c3)?, pieces(u1)?, pieces(u2)?) else {
        return Ok(None);
    };
    if p3.knots != q1.knots || p3.knots != q2.knots {
        return Ok(None);
    }
    let (Some(m), Some(t)) = (crawl_start(&p3.knots, start, 0), p3.end_knot(start)) else {
        return Ok(None);
    };
    let (Some(&t0), Some(&first), Some(&last)) =
        (p3.knots.get(m), p3.knots.first(), p3.knots.last())
    else {
        return Ok(None);
    };
    let (Some(e3), Some(e1), Some(e2)) = (p3.end(start), q1.end(start), q2.end(start)) else {
        return Ok(None);
    };
    let stopped_short = off_the_sides(e1, &uv_domains[0]) && off_the_sides(e2, &uv_domains[1]);
    if !stopped_short
        && (t0 == t
            || (passes(k, c3, None)? && passes(k, u1, Some(srf1))? && passes(k, u2, Some(srf2))?))
    {
        return Ok(None);
    }
    // where the last long span ends, and the direction it arrives in
    let (at1, d1) = point_and_tangent(k, u1, t0, start)?;
    let (at2, d2) = point_and_tangent(k, u2, t0, start)?;
    let along = [point_and_tangent(k, c3, t0, start)?.1, d1, d2];
    let reach = CRAWL_SHARE * (last - first);
    let ahead = side_ahead(
        k,
        srf1,
        srf2,
        tol_3d,
        uv_domains,
        [at1, at2],
        along,
        t0,
        start,
        reach,
    )?;
    let to = match ahead {
        Some(to) => to,
        None if stopped_short => return Ok(None),
        None => Target {
            t,
            ends: [e3, e1, e2],
            arriving: Some(along),
        },
    };
    let top = p3.knots.len() - 1;
    for back in 1..=STATIONS_BACK {
        // (a long span is kept beside the new one)
        let station = if start {
            Some(m + back).filter(|&m| m < top)
        } else {
            m.checked_sub(back).filter(|&m| m > 0)
        };
        let Some(station) = station else {
            break;
        };
        let made = span_from(
            k,
            srf1,
            srf2,
            tol_3d,
            (c3, u1, u2),
            [&p3, &q1, &q2],
            ends,
            ii,
            start,
            station,
            &to,
        );
        if let Some(made) = soft(made)?.flatten() {
            return Ok(Some(made));
        }
    }
    Ok(None)
}

/// How far the 3D curve is from the two surfaces' images of its UV curves, at most, over the
/// [`SAMPLES`] sampled points from the parameter `lo` to `hi`; `None` where a surface does not
/// evaluate.
fn span_off(
    k: &Kernel,
    surfaces: [&Surface; 2],
    [c3, uv @ ..]: [&Curve; 3],
    lo: f64,
    hi: f64,
) -> Result<Option<f64>> {
    let mut worst = 0.0_f64;
    for s in 0..=SAMPLES {
        let t = lo + (hi - lo) * (s as f64) / (SAMPLES as f64);
        let p = c3.evaluate_point(k, t)?;
        for (surface, c) in surfaces.iter().zip(uv) {
            let q = c.evaluate_point(k, t)?;
            let Some(q) = soft(surface.evaluate_point(k, Point2::new(q.x, q.y)))? else {
                return Ok(None);
            };
            worst = worst.max(p.distance(q));
        }
    }
    Ok(Some(worst))
}

/// The end `start` names of a piece that a split left at a node
/// (`super::singular_splits::split_curves_at_singular_points`), where the trace turned there from
/// one branch onto another (solidcraft#36413): the piece's three curves `curves` with its end span
/// drawn along its own branch, and the deviation measured on it. `None` where the end is not such
/// a hook.
///
/// A trace has one tangent at a point it runs through. Where it came in on one branch and left on
/// another, that tangent lies between them, and each piece keeps it at its end over its last span:
/// the two pieces read as one smooth curve through the node, and an offset joined the edge of a
/// loft's wall to the branch beside its own. The stations of the trace are on the branch all the
/// same. So an end is a hook where the last span's chord and the trace's direction at the station
/// before it agree within [`RUNS_ON`], the end's own direction leaves them by more than that and
/// twice what the branch itself curves there, and the control point beside it is off the branch by
/// more than `tol_3d` may hide. The new span ([`span_from`]) must also lie nearer both surfaces
/// than the traced one: a bend that the surfaces have at the node, where two patches of one join,
/// is no hook.
///
/// # Errors
///
/// A cancellation, and an evaluation's failure.
pub(super) fn straighten_hook(
    k: &Kernel,
    surfaces: [&Surface; 2],
    tol_3d: f64,
    curves: [&Curve; 3],
    start: bool,
) -> Result<Option<([Curve; 3], f64)>> {
    let [srf1, srf2] = surfaces;
    let [c3, u1, u2] = curves;
    let (Some(p3), Some(q1), Some(q2)) = (pieces(c3)?, pieces(u1)?, pieces(u2)?) else {
        return Ok(None);
    };
    // (a span is kept beside the new one)
    let n = p3.knots.len();
    if n < 3 || p3.knots != q1.knots || p3.knots != q2.knots {
        return Ok(None);
    }
    let m = if start { 1 } else { n - 2 };
    let (Some(end3), Some(e1), Some(e2), Some(t), Some(&t0)) = (
        p3.end(start),
        q1.end(start),
        q2.end(start),
        p3.end_knot(start),
        p3.knots.get(m),
    ) else {
        return Ok(None);
    };
    let (station, along) = point_and_tangent(k, c3, t0, start)?;
    // the end's own direction, from the control point beside it
    let beside = if start {
        p3.points.get(1)
    } else {
        p3.points.iter().rev().nth(1)
    };
    let Some(leg) = beside.map(|&b| if start { b - end3 } else { end3 - b }) else {
        return Ok(None);
    };
    let chord = if start {
        station - end3
    } else {
        end3 - station
    };
    let (Some((_, along)), Some((length, bent)), Some((_, chord))) = (
        along.length_and_unit(),
        leg.length_and_unit(),
        chord.length_and_unit(),
    ) else {
        return Ok(None);
    };
    let curves_by = chord.cross(along).length();
    let bend = chord.cross(bent).length();
    // (a cubic Bézier piece moves by 4/9 of its second control point's move)
    let hook = chord.dot(along) > 0.0
        && chord.dot(bent) > 0.0
        && curves_by <= RUNS_ON
        && bend > RUNS_ON + 2.0 * curves_by
        && bend * length * (4.0 / 9.0) > tol_3d;
    if !hook {
        return Ok(None);
    }
    let to = Target {
        t,
        ends: [end3, e1, e2],
        arriving: None,
    };
    let made = span_from(
        k,
        srf1,
        srf2,
        tol_3d,
        (c3, u1, u2),
        [&p3, &q1, &q2],
        &[],
        0,
        start,
        m,
        &to,
    )?;
    let Some((c3n, u1n, u2n, off)) = made else {
        return Ok(None);
    };
    let was = span_off(k, surfaces, curves, t0.min(t), t0.max(t))?;
    Ok(was
        .is_some_and(|was| off < was)
        .then_some(([c3n, u1n, u2n], off)))
}

/// The three curves of crossing curve `ii` (`pieces`: as [`Pieces`], on the same knots) with the
/// run at the end `start` names, from the station at knot `m` on, made one span to `to`, and the deviation
/// measured on it; `None` where the span leaves a surface by more than `tol_3d`, where the check
/// refuses a curve, or where it turns a pair of ends the caller keeps ([`NodeEnds::Paired`]).
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn span_from(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    (c3, u1, u2): (&Curve, &Curve, &Curve),
    [p3, q1, q2]: [&Pieces; 3],
    ends: &[End],
    ii: usize,
    start: bool,
    m: usize,
    to: &Target,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let [end3, e1, e2] = to.ends;
    let [a3, a1, a2] = to.arriving.map_or([None; 3], |a| a.map(Some));
    let Some(&t0) = p3.knots.get(m) else {
        return Ok(None);
    };
    let (_, d3) = point_and_tangent(k, c3, t0, start)?;
    let (station1, d1) = point_and_tangent(k, u1, t0, start)?;
    let (station2, d2) = point_and_tangent(k, u2, t0, start)?;
    let same = 1e-9 * (1.0 + end3.length());
    let (e1, flat1) = branch_end(k, srf1, e1, station1, same)?;
    let (e2, flat2) = branch_end(k, srf2, e2, station2, same)?;
    let (Some(n3), Some(n1), Some(n2)) = (
        with_end_span(p3, m, start, d3, end3, None, to.t, a3),
        with_end_span(q1, m, start, d1, e1, flat1, to.t, a1),
        with_end_span(q2, m, start, d2, e2, flat2, to.t, a2),
    ) else {
        return Ok(None);
    };
    let c3n = curve_of(3, &n3.knots, &n3.points)?;
    let turns_a_pair = !keeps_pairs(&End::of(k, &c3n, ii, start)?, ends, tol_3d);
    let readings = k.contact_readings();
    if turns_a_pair && readings.node_ends() == NodeEnds::Paired {
        return Ok(None);
    }
    let u1n = curve_of(2, &n1.knots, &n1.points)?;
    let u2n = curve_of(2, &n2.knots, &n2.points)?;
    // the new span measured: its 3D points on both surfaces' images of its UV points
    let (lo, hi) = match (n3.knots.first(), n3.knots.last()) {
        (Some(&a), _) if start => (a, t0),
        (_, Some(&b)) if !start => (t0, b),
        _ => return Ok(None),
    };
    let Some(worst) = span_off(k, [srf1, srf2], [&c3n, &u1n, &u2n], lo, hi)? else {
        return Ok(None);
    };
    if worst.is_nan() || worst > tol_3d {
        return Ok(None);
    }
    if !passes(k, &c3n, None)? || !passes(k, &u1n, Some(srf1))? || !passes(k, &u2n, Some(srf2))? {
        return Ok(None);
    }
    if turns_a_pair {
        readings.note_pair_turned();
    }
    Ok(Some((c3n, u1n, u2n, worst)))
}

/// See the module docs: each crossing curve's ends at a node, their crawl replaced by one span
/// where that holds within `tol_3d` and passes the check. `deviations` grow to what the new
/// spans were measured at, where larger. A curve whose new end fails to build or measure for any
/// cause but cancellation stays as traced ([`soft`]): this step never fails an intersection.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
pub(crate) fn end_at_nodes(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: [Extent2d; 2],
    curves_3d: &mut [Curve],
    uv1_curves: &mut [Curve],
    uv2_curves: &mut [Curve],
    curve_types: &[TsectCurveType],
    deviations: &mut [f64],
) -> Result<()> {
    if !(tol_3d.is_finite() && tol_3d > 0.0) {
        return Ok(());
    }
    let crossing = |i: usize| {
        matches!(
            curve_types.get(i),
            Some(TsectCurveType::Crossing | TsectCurveType::NearTangent)
        )
    };
    // every crossing curve's two end points, to find the ends another curve meets (a curve
    // whose ends do not evaluate takes no part)
    let mut ends: Vec<End> = Vec::new();
    for (i, c) in curves_3d.iter().enumerate() {
        if !crossing(i) || !matches!(c.kind(), CurveKind::BSpline(_)) {
            continue;
        }
        if let (Some(a), Some(b)) = (
            soft(End::of(k, c, i, true))?,
            soft(End::of(k, c, i, false))?,
        ) {
            ends.extend([a, b]);
        }
    }
    for ii in 0..curves_3d.len() {
        if !crossing(ii) {
            continue;
        }
        for start in [true, false] {
            k.check_cancelled("intersect::node_ends")?;
            let (Some(c3), Some(u1), Some(u2)) =
                (curves_3d.get(ii), uv1_curves.get(ii), uv2_curves.get(ii))
            else {
                continue;
            };
            let curves = (c3, u1, u2);
            let mut made =
                soft(new_end(k, srf1, srf2, tol_3d, curves, &ends, ii, start))?.flatten();
            if made.is_none() {
                let made_end =
                    settled_end(k, srf1, srf2, tol_3d, &uv_domains, curves, &ends, ii, start);
                made = soft(made_end)?.flatten();
            }
            let Some((c3n, u1n, u2n, worst)) = made else {
                continue;
            };
            if let (Some(c), Some(a), Some(b), Some(d)) = (
                curves_3d.get_mut(ii),
                uv1_curves.get_mut(ii),
                uv2_curves.get_mut(ii),
                deviations.get_mut(ii),
            ) {
                *c = c3n;
                *a = u1n;
                *b = u2n;
                *d = d.max(worst);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;

    /// #35763 review: the cleanup gives way on every error but a cancellation. An unported
    /// evaluation, a preparation a read-only solve asks for, or any other status leaves the
    /// traced curves (`None`), so the step never fails an intersection main completed; a
    /// cancellation (or a spent work budget) still goes up.
    #[test]
    fn the_node_end_step_gives_way_on_every_error_but_a_cancellation() {
        let unported = SolidError::Unported {
            upstream: "SmCurve::Evaluate",
            unit: "geom.curve",
        };
        let preparation = SolidError::PreparationRequired {
            operation: "a read-only solve",
        };
        let invalid = SolidError::invalid_input("intersect::node_ends", "a bad curve");
        for e in [unported, preparation, invalid] {
            let what = e.to_string();
            assert!(matches!(soft::<u8>(Err(e)), Ok(None)), "{what}");
        }
        assert!(matches!(soft(Ok(7_u8)), Ok(Some(7))));
        assert!(soft::<u8>(Err(SolidError::cancelled("a stop"))).is_err());
    }

    /// solidcraft#38458: a line in a face's domain meets the side its direction runs to first, on
    /// that side exactly; one that stands still meets none. A point is off the sides only by more
    /// than its rounding.
    #[test]
    fn a_line_in_a_domain_meets_the_side_ahead_of_it() {
        let dom = Extent2d::from_bounds(-1.0, 0.0, 3.0, 0.7);
        let from = Point3::new(1.0, 0.1, 0.0);
        let (at, step) = first_side(from, Vec3::new(0.5, -0.1, 0.0), &dom).unwrap();
        assert_eq!((at.y, step), (0.0, 1.0));
        assert!((at.x - 1.5).abs() < 1e-15);
        let (at, step) = first_side(from, Vec3::new(-4.0, 0.1, 0.0), &dom).unwrap();
        assert_eq!((at.x, step), (-1.0, 0.5));
        assert!(first_side(from, Vec3::ZERO, &dom).is_none());
        assert!(off_the_sides(from, &dom));
        assert!(!off_the_sides(at, &dom));
        assert!(!off_the_sides(Point3::new(1.0, 1e-14, 0.0), &dom));
    }

    /// #35763 review: a check that cannot run does not verify a curve, so the new curve is not
    /// taken on it (`false`); a check that ran gives its own answer, and a cancellation goes up.
    #[test]
    fn a_check_that_cannot_run_does_not_pass_a_curve() {
        let unported = SolidError::Unported {
            upstream: "SmBSplineCurve::AssertValid",
            unit: "nurbs.b_spline_curve",
        };
        assert!(!verified(Err(unported)).unwrap());
        assert!(!verified(Err(SolidError::PreparationRequired {
            operation: "a check"
        }))
        .unwrap());
        assert!(verified(Ok(true)).unwrap());
        assert!(!verified(Ok(false)).unwrap());
        assert!(verified(Err(SolidError::cancelled("a stop"))).is_err());
    }

    /// solidcraft#36869: at a node where two ends run on into each other, a new end keeps the
    /// pair (what [`NodeEnds::Paired`] asks): one of the two may not turn off the other, and a third end may not turn onto their
    /// line. A lone end may turn, also to meet another lone end (solidcore#3774: a trace whose
    /// last step points anywhere). An end elsewhere counts for nothing.
    #[test]
    fn a_new_end_leaves_the_pairs_at_a_node_as_they_were() {
        let end = |curve: usize, x: f64, degrees: f64| {
            let a = degrees.to_radians();
            End {
                curve,
                start: false,
                point: Point3::new(x, 0.0, 0.0),
                outward: Some(Vec3::new(
                    crate::math::det::cos(a),
                    crate::math::det::sin(a),
                    0.0,
                )),
            }
        };
        let tol = 1e-6;
        // 0 and 1 run on into each other; 2 and 3 are alone; 4 is elsewhere, opposite to 2
        let ends = [
            end(0, 0.0, 0.0),
            end(1, 0.0, 180.0),
            end(2, 0.0, 60.0),
            end(3, 0.0, 265.0),
            end(4, 1.0, 240.0),
        ];
        let keeps = |curve, degrees| keeps_pairs(&end(curve, 0.0, degrees), &ends, tol);
        assert!(keeps(0, 0.2) && keeps(1, 180.2));
        assert!(!keeps(0, 0.3) && !keeps(1, 160.0) && !keeps(0, 180.0));
        assert!(!keeps(2, 0.0) && !keeps(2, 180.0) && !keeps(3, 359.7));
        assert!(keeps(2, 60.0) && keeps(2, 85.0) && keeps(3, 240.0));
        // two that are 0.4 degrees off each other may turn by 0.05 each
        let loose = [end(0, 0.0, 0.0), end(1, 0.0, 180.4)];
        let keeps = |curve, degrees| keeps_pairs(&end(curve, 0.0, degrees), &loose, tol);
        assert!(keeps(0, -0.04) && keeps(1, 180.44));
        assert!(!keeps(0, -0.1) && !keeps(1, 180.5));
    }
}
