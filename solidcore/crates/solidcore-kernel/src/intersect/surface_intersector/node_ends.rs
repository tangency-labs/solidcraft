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
//! A trace can also turn sideways in its very last step (solidcraft#38458). Two pipes of one
//! radius that start on one circle and then part touch where their crossing curve runs into that
//! circle: every point of the circle there is on both surfaces, so the end's place along it is
//! known only to rounding, and far from the origin the curve arrived 1.3e-3 mm beside the end
//! found for it. No other crossing curve ends there and the crawl is one step long, so the above
//! leaves it. Where such a curve fails the check, [`straight_end`] runs one span to the same end
//! from a station further back, under the same measurement and the same check. A curve that
//! passes the check is left as it is.
//!
//! Upstream: none.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::assert_array::ObjectKey;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::{Kernel, NodeEnds};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::Surface;

/// The share of a traced curve's domain under which [`end_at_nodes`] reads a run of spans at an
/// end as the marcher's crawl into a node (as the trace refit's floor, `TRACE_SPAN_SHARE`).
const CRAWL_SHARE: f64 = 1e-3;

/// How many stations before the last long span's end [`straight_end`] tries to start from.
const STATIONS_BACK: usize = 6;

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
/// that is zero (a UV curve ending on its surface's singular parameter line).
fn with_end_span(
    p: &Pieces,
    m: usize,
    start: bool,
    d0: Vec3,
    end: Point3,
    flat: Option<usize>,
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
    let n = p.knots.len();
    if start {
        // the run is spans 0 .. m: kept from knot m on
        let t_end = *p.knots.first()?;
        let t0 = *p.knots.get(m)?;
        let h = t0 - t_end;
        let p0 = *p.points.get(3 * m)?;
        // the span runs from `end` (at t_end) to `p0` (at t0), arriving with d0
        let d_end = flatten((p0 - end) * (2.0 / h) - d0);
        let mut knots = vec![t_end];
        knots.extend_from_slice(p.knots.get(m..)?);
        let mut points = vec![end, end + d_end * (h / 3.0), p0 - d0 * (h / 3.0)];
        points.extend_from_slice(p.points.get(3 * m..)?);
        Some(Pieces { knots, points })
    } else {
        let t_end = *p.knots.get(n - 1)?;
        let t0 = *p.knots.get(m)?;
        let h = t_end - t0;
        let p0 = *p.points.get(3 * m)?;
        let d_end = flatten((end - p0) * (2.0 / h) - d0);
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
    let Some(end3) = p3.end(start) else {
        return Ok(None);
    };
    // a node: another crossing curve's end meets this one
    if !ends
        .iter()
        .any(|e| e.point.distance(end3) <= tol_3d && !(e.curve == ii && e.point == end3))
    {
        return Ok(None);
    }
    let pieces = [&p3, &q1, &q2];
    span_from(
        k,
        srf1,
        srf2,
        tol_3d,
        (c3, u1, u2),
        pieces,
        ends,
        ii,
        start,
        m,
    )
}

/// The end of crossing curve `ii` that `start` names where the trace turned sideways in its last
/// steps, so that the check refuses one of the three curves as traced: its curves with one span to
/// the same end from the nearest station, of the last long span's end and the [`STATIONS_BACK`]
/// before it, whose span holds ([`span_from`]). `None` where the end has no short step, where the
/// curves pass the check as they are, or where no station's span holds.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn straight_end(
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
    let Some(m) = crawl_start(&p3.knots, start, 1) else {
        return Ok(None);
    };
    if passes(k, c3, None)? && passes(k, u1, Some(srf1))? && passes(k, u2, Some(srf2))? {
        return Ok(None);
    }
    let last = p3.knots.len() - 1;
    for back in 0..=STATIONS_BACK {
        // (a long span is kept beside the new one)
        let station = if start {
            Some(m + back).filter(|&m| m < last)
        } else {
            m.checked_sub(back).filter(|&m| m > 0)
        };
        let Some(station) = station else {
            break;
        };
        let pieces = [&p3, &q1, &q2];
        let curves = (c3, u1, u2);
        let made = span_from(
            k, srf1, srf2, tol_3d, curves, pieces, ends, ii, start, station,
        );
        if let Some(made) = soft(made)?.flatten() {
            return Ok(Some(made));
        }
    }
    Ok(None)
}

/// The three curves of crossing curve `ii` (`pieces`: as [`Pieces`], on the same knots) with the
/// run at the end `start` names, from the station at knot `m` on, made one span, and the deviation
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
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let (Some(end3), Some(e1), Some(e2)) = (p3.end(start), q1.end(start), q2.end(start)) else {
        return Ok(None);
    };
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
        with_end_span(p3, m, start, d3, end3, None),
        with_end_span(q1, m, start, d1, e1, flat1),
        with_end_span(q2, m, start, d2, e2, flat2),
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
    let mut worst = 0.0_f64;
    for s in 0..=SAMPLES {
        let t = lo + (hi - lo) * (s as f64) / (SAMPLES as f64);
        let p = c3n.evaluate_point(k, t)?;
        let a = u1n.evaluate_point(k, t)?;
        let b = u2n.evaluate_point(k, t)?;
        let (Some(sa), Some(sb)) = (
            soft(srf1.evaluate_point(k, Point2::new(a.x, a.y)))?,
            soft(srf2.evaluate_point(k, Point2::new(b.x, b.y)))?,
        ) else {
            return Ok(None);
        };
        worst = worst.max(p.distance(sa)).max(p.distance(sb));
    }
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
                made = soft(straight_end(
                    k, srf1, srf2, tol_3d, curves, &ends, ii, start,
                ))?
                .flatten();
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
