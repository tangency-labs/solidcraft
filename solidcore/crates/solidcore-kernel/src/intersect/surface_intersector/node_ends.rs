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
//! Two surfaces that miss touching by a gap within the trace's tolerance (#7039) have no node
//! their curves meet at: the branches turn off just before it, and where it lies on a side of a
//! surface's domain (a turned face's rim), each runs into that side beside it, square to its
//! own branch: 7e-5 mm off for a gap of 9.4e-11 mm. An edge on it turns there within a
//! distance the check reads as a cusp (tests 13 and 14). [`settled_end`] looks at one end at a
//! time, so it can take the turn out but leaves the ends apart. Within the tolerance the surfaces
//! do meet at that node, so ends beside it that are still apart after the above are made to end
//! on it, by the same span from the last station clear of the turn ([`end_at_near_nodes`]).
//!
//! Each half of a turned face is intersected by itself, and the halves share an edge only where
//! both end their curves on that node. So the traces' accidents must not decide whether one does:
//! where the marcher's last step before the node was long, the span leaves from a station solved
//! within that step ([`cut_at`]); a branch traced twice from one end counts as one
//! ([`one_branch`]); and where a second trace of a branch is a short piece that stops in the open,
//! it goes, for it would be left as an edge with a loose end ([`is_spur`]).
//!
//! Inside both domains a curve does not end at such a near node but passes it (#41755). The two
//! surfaces there are a gap under the tolerance apart, so on which side a branch turns off is
//! settled by less than the trace holds to: a ball and a rod whose wall runs 1.3e-6 mm outside it
//! were traced once straight across and twice turning off 0.018 mm before it, three curves over
//! two curves' way, and the boolean kept the wrong end of the rod. [`cut_at_near_nodes`] cuts
//! every curve that passes a near node there, runs both pieces into it by the same span, and
//! keeps one of two pieces that are one branch: what the surfaces are given when they touch.
//! A trace beside a further near pass may also have stopped there in the open, over a part of a
//! branch that another curve covers whole; that curve goes too ([`spurs`]).
//!
//! Upstream: none.

use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::assert_array::ObjectKey;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::{Kernel, NodeEnds};
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::knots::Side;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::Surface;

use super::singular_splits::{branch_lines, singular_point, NearPass};
use super::tangent_curves::{along_one_line, node_reach};
use super::tangent_tracer::{SolveMode, TangentTracer, TcPt};

/// The share of a traced curve's domain under which [`end_at_nodes`] reads a run of spans at an
/// end as the marcher's crawl into a node (as the trace refit's floor, `TRACE_SPAN_SHARE`).
const CRAWL_SHARE: f64 = 1e-3;

/// How many stations before the last long span's end [`settled_end`] tries to start from.
const STATIONS_BACK: usize = 6;

/// How many stations before a piece's end [`straighten_hook`] looks for the first one on the piece's
/// own branch: the marcher's steps are shortest at a node, and a trace can hold on to the branch it
/// came by for a dozen of them.
const STATIONS_PAST_TURN: usize = 24;

/// How many times [`laid_along`] halves the way from that station to the node.
const HALVINGS: usize = 6;

/// How far the branch may turn, as a sine, between that station and the node in [`laid_along`].
const LEAVES: f64 = 0.1;

/// The sine of the angle between two surfaces' normals under which [`side_ahead`] reads a trace's
/// end as beside a point where they touch.
const TOUCHING: f64 = 1e-3;

/// The points along the new span at which [`end_at_nodes`] measures it.
const SAMPLES: usize = 16;

/// How many times as far from a near node as the end beside it the station lies from which
/// [`end_at_near_nodes`] runs the new span into the node. A branch that passes a node at
/// distance `a` is, to second order, a hyperbola about it: `n a` away its tangent is within a
/// share `1 / (2 n^2)` of its asymptote's slope, here half a percent, so the span leaves the
/// station along the branch and not along the turn.
const CLEAR_OF_NODE: f64 = 10.0;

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

impl Pieces {
    /// The curve without its run at the end `start` names, up to the station at knot `m`.
    fn kept(&self, m: usize, start: bool) -> Option<Self> {
        let (knots, points) = if start {
            (self.knots.get(m..)?, self.points.get(3 * m..)?)
        } else {
            (self.knots.get(..=m)?, self.points.get(..=3 * m)?)
        };
        (knots.len() > 1).then(|| Self {
            knots: knots.to_vec(),
            points: points.to_vec(),
        })
    }

    /// The curve's derivative at the end `start` names.
    fn derivative(&self, start: bool) -> Option<Vec3> {
        if start {
            let (&[a, b], &[p, q]) = (self.knots.get(..2)?, self.points.get(..2)?) else {
                return None;
            };
            Some((q - p) * (3.0 / (b - a)))
        } else {
            let (knots, points) = (self.knots.len(), self.points.len());
            let (&[a, b], &[p, q]) = (
                self.knots.get(knots.checked_sub(2)?..)?,
                self.points.get(points.checked_sub(2)?..)?,
            ) else {
                return None;
            };
            Some((q - p) * (3.0 / (b - a)))
        }
    }

    /// The curve with one more station, at `at` in its span `i`: through `p` with the derivative
    /// `d`. The span's own ends keep their points and derivatives.
    fn with_station(&self, i: usize, at: f64, p: Point3, d: Vec3) -> Option<Self> {
        let (a, b) = (*self.knots.get(i)?, *self.knots.get(i + 1)?);
        let &[p0, p1, p2, p3] = self.points.get(3 * i..3 * i + 4)? else {
            return None;
        };
        let (before, after) = (at - a, b - at);
        let mut knots = self.knots.get(..=i)?.to_vec();
        knots.push(at);
        knots.extend_from_slice(self.knots.get(i + 1..)?);
        let mut points = self.points.get(..=3 * i)?.to_vec();
        points.extend_from_slice(&[
            p0 + (p1 - p0) * (before / (b - a)),
            p - d * (before / 3.0),
            p,
            p + d * (after / 3.0),
            p3 - (p3 - p2) * (after / (b - a)),
        ]);
        points.extend_from_slice(self.points.get(3 * i + 3..)?);
        Some(Self { knots, points })
    }

    /// The curve up to `at` and the curve from there on; `None` where `at` is not inside it. An
    /// `at` nearer to a station than a short span ([`CRAWL_SHARE`]) of the span it is in cuts at
    /// that station.
    fn cut(&self, at: f64) -> Option<(Self, Self)> {
        let i = self.knots.windows(2).position(|w| {
            w.first().is_some_and(|&a| a <= at) && w.last().is_some_and(|&b| at < b)
        })?;
        let (a, b) = (*self.knots.get(i)?, *self.knots.get(i + 1)?);
        let share = (at - a) / (b - a);
        let station = if share < CRAWL_SHARE {
            Some(i)
        } else if 1.0 - share < CRAWL_SHARE {
            Some(i + 1)
        } else {
            None
        };
        if let Some(m) = station {
            if m == 0 || m + 1 == self.knots.len() {
                return None;
            }
            let lead = Self {
                knots: self.knots.get(..=m)?.to_vec(),
                points: self.points.get(..=3 * m)?.to_vec(),
            };
            let tail = Self {
                knots: self.knots.get(m..)?.to_vec(),
                points: self.points.get(3 * m..)?.to_vec(),
            };
            return Some((lead, tail));
        }
        let &[p0, p1, p2, p3] = self.points.get(3 * i..3 * i + 4)? else {
            return None;
        };
        let mix = |p: Point3, q: Point3| p + (q - p) * share;
        let (p01, p12, p23) = (mix(p0, p1), mix(p1, p2), mix(p2, p3));
        let (p012, p123) = (mix(p01, p12), mix(p12, p23));
        let p = mix(p012, p123);
        let mut knots = self.knots.get(..=i)?.to_vec();
        knots.push(at);
        let mut points = self.points.get(..=3 * i)?.to_vec();
        points.extend_from_slice(&[p01, p012, p]);
        let lead = Self { knots, points };
        let mut knots = vec![at];
        knots.extend_from_slice(self.knots.get(i + 1..)?);
        let mut points = vec![p, p123, p23];
        points.extend_from_slice(self.points.get(3 * i + 3..)?);
        Some((lead, Self { knots, points }))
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

/// The knot index of the first station from the end `start` names on, past the run of short
/// spans there (`crawl`), that lies at least `clear` from `node`; `None` where no station
/// before the other end does.
fn clear_of(
    p: &Pieces,
    start: bool,
    crawl: Option<usize>,
    node: Point3,
    clear: f64,
) -> Option<usize> {
    let last = p.knots.len() - 1;
    let far = |&m: &usize| {
        p.points
            .get(3 * m)
            .is_some_and(|q| q.distance(node) >= clear)
    };
    if start {
        (crawl.unwrap_or(1)..last).find(far)
    } else {
        (1..=crawl.unwrap_or(last - 1)).rev().find(far)
    }
}

/// Whether the curve `c` leaves `node`: one of its stations lies [`CLEAR_OF_NODE`] times as far
/// from it as its end `start` names does. The marcher also leaves crumbs that start in a near
/// node and stop beside it (4.6e-5 mm long for a gap of 1e-8 mm): no branch, and nothing to
/// make an end span from.
fn leaves(c: &Curve, start: bool, node: Point3) -> Result<bool> {
    let Some(p) = pieces(c)? else {
        return Ok(false);
    };
    let end = if start {
        p.points.first()
    } else {
        p.points.last()
    };
    let crawl = crawl_start(&p.knots, start, 2);
    Ok(end.is_some_and(|e| {
        clear_of(&p, start, crawl, node, CLEAR_OF_NODE * e.distance(node)).is_some()
    }))
}

/// Where in the span of `c3` (`p3`) from the station `m` ([`clear_of`]) towards the end `start`
/// names a new station is due for the new end span to leave from, `None` where that span is short.
/// It is halved for as long as its middle still lies `clear` from `node`: how long the marcher's
/// last step was says nothing of the branch, and a parabola over a long one leaves the surfaces
/// (over 0.75 mm by 5e-5 mm, where the mirrored branch, its last step 0.014 mm, was within
/// 1.3e-7 mm).
fn station_due(
    k: &Kernel,
    c3: &Curve,
    p3: &Pieces,
    start: bool,
    m: usize,
    node: Point3,
    clear: f64,
) -> Result<Option<f64>> {
    let nearer = if start { m.checked_sub(1) } else { Some(m + 1) };
    let (Some(&from), Some(&to)) = (nearer.and_then(|i| p3.knots.get(i)), p3.knots.get(m)) else {
        return Ok(None);
    };
    let mut share = 1.0_f64;
    for _ in 0..f64::MANTISSA_DIGITS {
        let middle = c3.evaluate_point(k, from + (to - from) * (0.5 * share))?;
        if middle.distance(node) < clear {
            break;
        }
        share *= 0.5;
    }
    Ok((share < 1.0).then_some(from + (to - from) * share))
}

/// A crossing curve and its two UV curves with a new station ([`cut_at`]).
struct Cut {
    pieces: [Pieces; 3],
    curves: [Curve; 3],
    /// The new station's knot index.
    m: usize,
    /// How far the span to the new station lies from the surfaces.
    worst: f64,
}

/// The `curves` (`pieces`: as [`Pieces`], on the same knots) with a station at `at`, in the span
/// from the station `m` towards the end `start` names. The span as traced lies up to `tol_3d` off
/// the surfaces between its ends, so the station is solved onto both of them, in the plane square
/// to the curve there, and the curves pass it square to both normals; the span from `m` to it is
/// made new with it. `None` where the solve finds no point, where the surfaces are tangent at it,
/// and where the new span leaves a surface by more than `tol_3d`.
///
/// # Errors
///
/// Those of the evaluations.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn cut_at(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
    surfaces: [&Surface; 2],
    tol_3d: f64,
    curves: [&Curve; 3],
    pieces: [&Pieces; 3],
    start: bool,
    m: usize,
    at: f64,
) -> Result<Option<Cut>> {
    let ([c3, u1, u2], [p3, q1, q2]) = (curves, pieces);
    let (span, new) = if start {
        (m.saturating_sub(1), m)
    } else {
        (m, m + 1)
    };
    let Some(&kept) = p3.knots.get(m) else {
        return Ok(None);
    };
    let (traced, d) = point_and_tangent(k, c3, at, start)?;
    let (a, b) = (u1.evaluate_point(k, at)?, u2.evaluate_point(k, at)?);
    let Some((speed, along)) = d.length_and_unit() else {
        return Ok(None);
    };
    let mut x = [a.x, a.y, b.x, b.y];
    let solved = tracer.solve(k, &mut x, SolveMode::Plane, traced, along, None, 0.0)?;
    let Some(station) = solved else {
        return Ok(None);
    };
    let Some((_, line)) = station.n.cross(station.n2).length_and_unit() else {
        return Ok(None);
    };
    let d3 = line * if line.dot(along) < 0.0 { -speed } else { speed };
    let Some([du1, dv1, du2, dv2]) = tracer.drop_dir(k, &station.x, d3)? else {
        return Ok(None);
    };
    let [ua, va, ub, vb] = station.x;
    let (s1, s2) = (Point3::new(ua, va, 0.0), Point3::new(ub, vb, 0.0));
    let (d1, d2) = (Vec3::new(du1, dv1, 0.0), Vec3::new(du2, dv2, 0.0));
    let (Some(n3), Some(n1), Some(n2)) = (
        p3.with_station(span, at, station.p, d3),
        q1.with_station(span, at, s1, d1),
        q2.with_station(span, at, s2, d2),
    ) else {
        return Ok(None);
    };
    let c3n = curve_of(3, &n3.knots, &n3.points)?;
    let u1n = curve_of(2, &n1.knots, &n1.points)?;
    let u2n = curve_of(2, &n2.knots, &n2.points)?;
    let made = [&c3n, &u1n, &u2n];
    let Some(worst) = off_the_surfaces(k, surfaces, made, at.min(kept), at.max(kept))? else {
        return Ok(None);
    };
    if worst.is_nan() || worst > tol_3d {
        return Ok(None);
    }
    Ok(Some(Cut {
        pieces: [n3, n1, n2],
        curves: [c3n, u1n, u2n],
        m: new,
        worst,
    }))
}

/// How far the first of `curves` lies, from `lo` to `hi`, from the images of the other two, its UV
/// curves, on the surfaces, at [`SAMPLES`] steps; `None` where a surface cannot be evaluated.
fn off_the_surfaces(
    k: &Kernel,
    [srf1, srf2]: [&Surface; 2],
    [c3, u1, u2]: [&Curve; 3],
    lo: f64,
    hi: f64,
) -> Result<Option<f64>> {
    let mut worst = 0.0_f64;
    for s in 0..=SAMPLES {
        let t = lo + (hi - lo) * (s as f64) / (SAMPLES as f64);
        let p = c3.evaluate_point(k, t)?;
        let a = u1.evaluate_point(k, t)?;
        let b = u2.evaluate_point(k, t)?;
        let (Some(sa), Some(sb)) = (
            soft(srf1.evaluate_point(k, Point2::new(a.x, a.y)))?,
            soft(srf2.evaluate_point(k, Point2::new(b.x, b.y)))?,
        ) else {
            return Ok(None);
        };
        worst = worst.max(p.distance(sa)).max(p.distance(sb));
    }
    Ok(Some(worst))
}

/// The unit direction from the end `end` of `c` to its first station `clear` away or farther.
fn leaving(c: &Curve, end: &End, clear: f64) -> Result<Option<Vec3>> {
    let Some(p) = pieces(c)? else {
        return Ok(None);
    };
    let crawl = crawl_start(&p.knots, end.start, 2);
    Ok(clear_of(&p, end.start, crawl, end.point, clear)
        .and_then(|m| p.points.get(3 * m))
        .and_then(|&q| (q - end.point).length_and_unit())
        .map(|(_, unit)| unit))
}

/// Whether the ends `a` and `b` are one branch's, traced twice: they meet within `tol_3d`, and
/// `clear` away, where neither turns off beside a near node any more, their curves lie in one
/// direction, as [`along_one_line`] tells the branches at a node apart.
///
/// # Errors
///
/// A cancellation.
fn one_branch(curves: &[Curve], a: &End, b: &End, tol_3d: f64, clear: f64) -> Result<bool> {
    let (Some(ca), Some(cb)) = (curves.get(a.curve), curves.get(b.curve)) else {
        return Ok(false);
    };
    if a.point.distance(b.point) > tol_3d {
        return Ok(false);
    }
    let (da, db) = (
        soft(leaving(ca, a, clear))?.flatten(),
        soft(leaving(cb, b, clear))?.flatten(),
    );
    Ok(da
        .zip(db)
        .is_some_and(|(da, db)| da.dot(db) > 0.0 && along_one_line(&[da, db])))
}

/// Puts the items of `from` that `moved` names in the places of `to`'s. The rest of `to` stays
/// itself: a copied curve has lost its owner and edge tolerance.
fn put<T>(to: &mut [T], from: Vec<T>, moved: &[usize]) {
    for (i, (old, new)) in to.iter_mut().zip(from).enumerate() {
        if moved.contains(&i) {
            *old = new;
        }
    }
}

/// Drops the items of `from` that `gone` names.
fn drop_items<T>(from: &mut Vec<T>, gone: &[usize]) {
    let mut i = 0;
    from.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
}

/// The near node the end at `t` of a crossing curve (its UV curves `u1` and `u2`) turns off
/// beside: the singular point solved from the end ([`singular_point`], within `reach`), where
/// the surfaces are no more than `tol_3d` apart, two branches cross ([`branch_lines`]: a point
/// two surfaces only touch at has none to end there), and the end and the point lie on one
/// side of a surface's domain (off it by no more than twice the trace's `uv_tol`).
///
/// # Errors
///
/// Those of the curve evaluations, of [`singular_point`] and of [`branch_lines`].
pub(super) fn near_node(
    k: &Kernel,
    tracer: &mut TangentTracer<'_>,
    [srf1, srf2]: [&Surface; 2],
    uv_domains: [Extent2d; 2],
    [u1, u2]: [&Curve; 2],
    t: f64,
    (tol_3d, reach): (f64, f64),
) -> Result<Option<TcPt>> {
    let Some(node) = singular_point(k, tracer, srf1, srf2, u1, u2, t, reach)? else {
        return Ok(None);
    };
    let ends = [u1.evaluate_point(k, t)?, u2.evaluate_point(k, t)?];
    let [a, b, c, d] = node.x;
    let on_one_side =
        uv_domains
            .iter()
            .zip(ends)
            .zip([(a, b), (c, d)])
            .any(|((dom, end), (u, v))| {
                let (lo, hi) = (dom.min(), dom.max());
                let on = 2.0 * EFF_ZERO * (1.0 + dom.max_dimension());
                [
                    (end.x, u, lo.x),
                    (end.x, u, hi.x),
                    (end.y, v, lo.y),
                    (end.y, v, hi.y),
                ]
                .iter()
                .any(|&(e, n, side)| (e - side).abs() <= on && (n - side).abs() <= on)
            });
    if !on_one_side || node.gap > tol_3d || branch_lines(k, tracer, &node.x)?.is_none() {
        return Ok(None);
    }
    Ok(Some(node))
}

/// A near node ([`near_node`]) that the end of a crossing curve is to run into.
struct NearEnd<'a, 's> {
    node: &'a TcPt,
    /// It solves stations on branches: not for touching points.
    tracer: &'a TangentTracer<'s>,
    /// The least distance from the node at which the new span may leave the curve, where
    /// [`CLEAR_OF_NODE`] asks for less.
    clear: f64,
    /// Whether the span arrives along the node's branch ([`along_branch`]): it holds over a
    /// longer way than the parabola it is otherwise.
    along_branch: bool,
}

/// The derivatives with which a crossing curve and its two UV curves come from `station` into the
/// near node along the branch there that lies nearest its way, `speed` fast.
///
/// # Errors
///
/// Those of the evaluations.
fn along_branch(
    k: &Kernel,
    near: &NearEnd<'_, '_>,
    station: Point3,
    speed: f64,
    start: bool,
) -> Result<Option<[Vec3; 3]>> {
    let x = &near.node.x;
    let way = (near.node.p - station) * if start { -1.0 } else { 1.0 };
    let Some([a, b]) = branch_lines(k, near.tracer, x)? else {
        return Ok(None);
    };
    let line = if a.dot(way).abs() >= b.dot(way).abs() {
        a
    } else {
        b
    };
    let d3 = line * if line.dot(way) < 0.0 { -speed } else { speed };
    let Some([du1, dv1, du2, dv2]) = near.tracer.drop_dir(k, x, d3)? else {
        return Ok(None);
    };
    Ok(Some([
        d3,
        Vec3::new(du1, dv1, 0.0),
        Vec3::new(du2, dv2, 0.0),
    ]))
}

/// What [`end_at_nodes`] makes of one end of crossing curve `ii`: its three curves with the new
/// end span and the deviation measured on it, `None` where the end is left as traced. The span
/// ends where the curve does, at a node another of `ends` meets it at, or in the near node
/// `near` ([`near_node`]).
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
    near: Option<&NearEnd<'_, '_>>,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let (Some(p3), Some(q1), Some(q2)) = (pieces(c3)?, pieces(u1)?, pieces(u2)?) else {
        return Ok(None);
    };
    if p3.knots != q1.knots || p3.knots != q2.knots {
        return Ok(None);
    }
    let crawl = crawl_start(&p3.knots, start, 2);
    let (Some(end3), Some(e1), Some(e2), Some(t)) = (
        p3.end(start),
        q1.end(start),
        q2.end(start),
        p3.end_knot(start),
    ) else {
        return Ok(None);
    };
    // a node: another crossing curve's end meets this one
    let met = || {
        ends.iter()
            .any(|e| e.point.distance(end3) <= tol_3d && !(e.curve == ii && e.point == end3))
    };
    let (m, end3, e1, e2) = match near {
        Some(NearEnd {
            node, clear: least, ..
        }) => {
            let clear = (CLEAR_OF_NODE * end3.distance(node.p)).max(*least);
            let [a, b, c, d] = node.x;
            let (n1, n2) = (Point3::new(a, b, 0.0), Point3::new(c, d, 0.0));
            (clear_of(&p3, start, crawl, node.p, clear), node.p, n1, n2)
        }
        None if met() => (crawl, end3, e1, e2),
        None => return Ok(None),
    };
    let Some(m) = m else {
        return Ok(None);
    };
    let mut cut = None;
    if let (Some(near), Some(end)) = (near, p3.end(start)) {
        let NearEnd { node, tracer, .. } = near;
        let clear = (CLEAR_OF_NODE * end.distance(node.p)).max(near.clear);
        let due = if crawl == Some(m) {
            None
        } else {
            station_due(k, c3, &p3, start, m, node.p, clear)?
        };
        if let Some(at) = due {
            let (surfaces, curves, pieces) = ([srf1, srf2], [c3, u1, u2], [&p3, &q1, &q2]);
            cut = cut_at(k, tracer, surfaces, tol_3d, curves, pieces, start, m, at)?;
            if cut.is_none() {
                return Ok(None);
            }
        }
    }
    let (pieces, [c3, u1, u2], m, off) = match &cut {
        Some(cut) => (
            cut.pieces.each_ref(),
            cut.curves.each_ref(),
            cut.m,
            cut.worst,
        ),
        None => ([&p3, &q1, &q2], [c3, u1, u2], m, 0.0),
    };
    let [p3, ..] = pieces;
    // The traced curve ran to its own end, not to the near node, and crawled there: its end
    // parameter says nothing of the way from the station to the node. A parabola that leaves with
    // the curve's speed and has the chord's length to go takes the chord over that speed.
    let mut arriving = None;
    let t = match (near, p3.knots.get(m)) {
        (Some(near), Some(&t0)) => {
            let node = near.node;
            let (station, d3) = point_and_tangent(k, c3, t0, start)?;
            if near.along_branch {
                arriving = along_branch(k, near, station, d3.length(), start)?;
                if arriving.is_none() {
                    return Ok(None);
                }
            }
            let way = node.p.distance(station) / d3.length();
            if !(way.is_finite() && way > 0.0) {
                return Ok(None);
            }
            if start {
                t0 - way
            } else {
                t0 + way
            }
        }
        _ => t,
    };
    let to = Target {
        t,
        ends: [end3, e1, e2],
        arriving,
    };
    let curves = (c3, u1, u2);
    let made = span_from(
        k, srf1, srf2, tol_3d, curves, pieces, ends, ii, start, m, &to,
    )?;
    Ok(made.map(|(c, a, b, worst)| (c, a, b, worst.max(off))))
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
/// same, but for the few the marcher took within the turn. So an end is a hook where the chord from
/// one of the last [`STATIONS_PAST_TURN`] stations and the trace's direction there agree within
/// [`RUNS_ON`], the end's own direction leaves them by more than that and twice what the branch
/// itself curves there, and the control point beside it is off the branch by more than `tol_3d` may
/// hide; the nearest such station is where the new span starts. The new span ([`span_from`]) must
/// also lie nearer both surfaces than the traced one: a bend that the surfaces have at the node,
/// where two patches of one join, is no hook. Where no one span does, stations are solved between
/// ([`laid_along`]), also from a station that only heads for the branch, within [`LEAVES`].
///
/// # Errors
///
/// A cancellation, and an evaluation's failure.
pub(super) fn straighten_hook(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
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
    let (Some(end3), Some(e1), Some(e2), Some(t)) = (
        p3.end(start),
        q1.end(start),
        q2.end(start),
        p3.end_knot(start),
    ) else {
        return Ok(None);
    };
    // the end's own direction, from the control point beside it
    let beside = if start {
        p3.points.get(1)
    } else {
        p3.points.iter().rev().nth(1)
    };
    let Some((length, bent)) = beside
        .map(|&b| if start { b - end3 } else { end3 - b })
        .and_then(Vec3::length_and_unit)
    else {
        return Ok(None);
    };
    let to = Target {
        t,
        ends: [end3, e1, e2],
        arriving: None,
    };
    // the nearest station that is on the branch, past those within the turn; where the branch
    // itself curves before the turn has faded, one that only heads for it
    let stations = 1..=STATIONS_PAST_TURN.min(n - 2);
    let tries = [RUNS_ON, LEAVES].map(|most| stations.clone().map(move |back| (most, back)));
    for (most, back) in tries.into_iter().flatten() {
        let m = if start { back } else { n - 1 - back };
        let Some(&t0) = p3.knots.get(m) else {
            return Ok(None);
        };
        let (station, along) = point_and_tangent(k, c3, t0, start)?;
        let chord = if start {
            station - end3
        } else {
            end3 - station
        };
        let (Some((_, along)), Some((_, chord))) =
            (along.length_and_unit(), chord.length_and_unit())
        else {
            return Ok(None);
        };
        let curves_by = chord.cross(along).length();
        let bend = chord.cross(bent).length();
        // (a cubic Bézier piece moves by 4/9 of its second control point's move)
        let hook = chord.dot(along) > 0.0
            && chord.dot(bent) > 0.0
            && curves_by <= most
            && bend > RUNS_ON + 2.0 * curves_by
            && bend * length * (4.0 / 9.0) > tol_3d;
        if !hook {
            continue;
        }
        let made = if most > RUNS_ON {
            None
        } else {
            span_from(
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
            )?
        };
        let was = off_the_surfaces(k, surfaces, curves, t0.min(t), t0.max(t))?;
        let Some(was) = was else {
            continue;
        };
        if let Some((c3n, u1n, u2n, off)) = made {
            if off < was {
                return Ok(Some(([c3n, u1n, u2n], off)));
            }
        }
        let laid = laid_along(
            k,
            tracer,
            surfaces,
            tol_3d.max(was),
            curves,
            [&p3, &q1, &q2],
            start,
            m,
        )?;
        if laid.is_some() {
            return Ok(laid);
        }
    }
    Ok(None)
}

/// The curves of [`straighten_hook`] with the run at the end `start` names, from the station at knot
/// `m` on, laid along its branch, and the deviation measured on it. The marcher can run on along
/// the branch it came by for some way past a node before it turns, so the first station on the
/// other branch can be too far from the node for one span: stations are solved between the two, on
/// both surfaces in planes square to the way there, each at half the distance from the node of the
/// one before, at least one and as few as bring every span within `within` of the surfaces. A station
/// that solves there shows the branch between the two. `None` where one does not, or leaves that
/// way by more than [`LEAVES`] (it found another branch), and where the check refuses
/// a curve that it accepts as traced.
///
/// # Errors
///
/// A cancellation, and an evaluation's failure.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn laid_along(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
    surfaces: [&Surface; 2],
    within: f64,
    [c3, u1, u2]: [&Curve; 3],
    [p3, q1, q2]: [&Pieces; 3],
    start: bool,
    m: usize,
) -> Result<Option<([Curve; 3], f64)>> {
    let (Some(end3), Some(e1), Some(e2), Some(t), Some(&t0)) = (
        p3.end(start),
        q1.end(start),
        q2.end(start),
        p3.end_knot(start),
        p3.knots.get(m),
    ) else {
        return Ok(None);
    };
    let (mut station, d) = point_and_tangent(k, c3, t0, start)?;
    let (mut a, mut b) = (u1.evaluate_point(k, t0)?, u2.evaluate_point(k, t0)?);
    let Some((speed, _)) = d.length_and_unit() else {
        return Ok(None);
    };
    let length = station.distance(end3);
    // the run is as long as its chord, not as the way round the turn
    let t = t0 + (t - t0).signum() * (length / speed);
    let mut crossing = tracer.clone();
    crossing.tangent = false;
    let mut pieces = [p3.kept(m, start), q1.kept(m, start), q2.kept(m, start)];
    let mut share = 1.0;
    let mut worst = 0.0_f64;
    for _ in 0..HALVINGS {
        // the last span as it would be, a parabola to the node
        let [Some(l3), Some(l1), Some(l2)] = &pieces else {
            return Ok(None);
        };
        let last = if start { 0 } else { l3.knots.len() - 1 };
        let Some(&from) = l3.knots.get(last) else {
            return Ok(None);
        };
        let ends = [(l3, end3), (l1, e1), (l2, e2)].map(|(p, end)| {
            let d = p.derivative(start)?;
            with_end_span(p, last, start, d, end, None, t, None)
        });
        let [Some(n3), Some(n1), Some(n2)] = ends else {
            return Ok(None);
        };
        let made = [
            curve_of(3, &n3.knots, &n3.points)?,
            curve_of(2, &n1.knots, &n1.points)?,
            curve_of(2, &n2.knots, &n2.points)?,
        ];
        let off = off_the_surfaces(
            k,
            surfaces,
            [&made[0], &made[1], &made[2]],
            t.min(from),
            t.max(from),
        )?;
        if share < 1.0 && off.is_some_and(|off| off.max(worst) <= within) {
            let sound = |[c, a, b]: [&Curve; 3]| -> Result<bool> {
                Ok(passes(k, c, None)?
                    && passes(k, a, Some(surfaces[0]))?
                    && passes(k, b, Some(surfaces[1]))?)
            };
            let holds = sound([&made[0], &made[1], &made[2]])? || !sound([c3, u1, u2])?;
            return Ok(holds.then_some((made, off.unwrap_or(worst).max(worst))));
        }
        // a station half as far from the node
        share *= 0.5;
        let at = t + (t0 - t) * share;
        let half = |end: Point3, far: Point3| end + (far - end) * 0.5;
        let (ga, gb) = (half(e1, a), half(e2, b));
        let mut x = [ga.x, ga.y, gb.x, gb.y];
        let q = half(end3, station);
        // the way the curve runs, whichever end this is
        let way = if start { q - end3 } else { end3 - q };
        let Some((away, way)) = way.length_and_unit() else {
            return Ok(None);
        };
        let Some(new) = crossing.solve(k, &mut x, SolveMode::Plane, q, way, None, 0.0)? else {
            return Ok(None);
        };
        let Some((_, line)) = new.n.cross(new.n2).length_and_unit() else {
            return Ok(None);
        };
        let line = if line.dot(way) < 0.0 { -line } else { line };
        if line.cross(way).length() > LEAVES || new.p.distance(q) > LEAVES * away {
            return Ok(None);
        }
        let d3 = line * speed;
        let Some([du1, dv1, du2, dv2]) = crossing.drop_dir(k, &new.x, d3)? else {
            return Ok(None);
        };
        let [ua, va, ub, vb] = new.x;
        (station, a, b) = (new.p, Point3::new(ua, va, 0.0), Point3::new(ub, vb, 0.0));
        let stations = [
            (new.p, d3),
            (a, Vec3::new(du1, dv1, 0.0)),
            (b, Vec3::new(du2, dv2, 0.0)),
        ];
        for (p, (point, rate)) in pieces.iter_mut().zip(stations) {
            *p = p.as_ref().and_then(|p| {
                let d = p.derivative(start)?;
                with_end_span(p, last, start, d, point, None, at, Some(rate))
            });
        }
        let [Some(n3), Some(n1), Some(n2)] = &pieces else {
            return Ok(None);
        };
        let made = [
            curve_of(3, &n3.knots, &n3.points)?,
            curve_of(2, &n1.knots, &n1.points)?,
            curve_of(2, &n2.knots, &n2.points)?,
        ];
        let off = off_the_surfaces(
            k,
            surfaces,
            [&made[0], &made[1], &made[2]],
            at.min(from),
            at.max(from),
        )?;
        match off {
            Some(off) if off <= within => worst = worst.max(off),
            _ => return Ok(None),
        }
    }
    Ok(None)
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
    let made = [&c3n, &u1n, &u2n];
    let Some(worst) = off_the_surfaces(k, [srf1, srf2], made, lo, hi)? else {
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

/// Puts what [`new_end`], or [`settled_end`] where no `near` node is given and that makes nothing,
/// makes of one end of crossing curve `ii` in that curve's place;
/// `false`, with the curve as it was, where the end is left as traced.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn replace_end(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    ends: &[End],
    ii: usize,
    start: bool,
    near: Option<&NearEnd<'_, '_>>,
    curves_3d: &mut [Curve],
    uv1_curves: &mut [Curve],
    uv2_curves: &mut [Curve],
    deviations: &mut [f64],
) -> Result<bool> {
    k.check_cancelled("intersect::node_ends")?;
    let (Some(c), Some(a), Some(b), Some(d)) = (
        curves_3d.get_mut(ii),
        uv1_curves.get_mut(ii),
        uv2_curves.get_mut(ii),
        deviations.get_mut(ii),
    ) else {
        return Ok(false);
    };
    let mut made = soft(new_end(
        k,
        srf1,
        srf2,
        tol_3d,
        (c, a, b),
        ends,
        ii,
        start,
        near,
    ))?
    .flatten();
    if made.is_none() && near.is_none() {
        let settled = settled_end(
            k,
            srf1,
            srf2,
            tol_3d,
            uv_domains,
            (c, a, b),
            ends,
            ii,
            start,
        );
        made = soft(settled)?.flatten();
    }
    let Some((c3n, u1n, u2n, worst)) = made else {
        return Ok(false);
    };
    *c = c3n;
    *a = u1n;
    *b = u2n;
    *d = d.max(worst);
    Ok(true)
}

/// Whether curve `i` is a spur of `at`, a node or another point where curves end: a second, shorter
/// trace of a branch whose curve (one of `moved`) ends there too. It runs from the node to a free end, where no other
/// curve ends and neither surface has a side, and all along it the surfaces lie within `tol_3d`
/// of each other from it across to the nearest point of the moved curves: within the trace's
/// tolerance it is that branch. That point must have left the node with it: where it is the node
/// itself, the curve runs away from every moved one and is a branch of its own. A curve of which
/// any of this cannot be measured is none.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn is_spur(
    k: &Kernel,
    srfs: [&Surface; 2],
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    at: Point3,
    i: usize,
    moved: &[usize],
    [curves_3d, uv1_curves, uv2_curves]: [&[Curve]; 3],
    caches: &mut DropPointCaches,
) -> Result<bool> {
    let (Some(c), Some(u1), Some(u2)) = (curves_3d.get(i), uv1_curves.get(i), uv2_curves.get(i))
    else {
        return Ok(false);
    };
    let ivl = c.natural_interval();
    let (Some(a), Some(b)) = (
        soft(c.evaluate_point(k, ivl.min()))?,
        soft(c.evaluate_point(k, ivl.max()))?,
    ) else {
        return Ok(false);
    };
    let (t_free, free) = match (a.distance(at) <= tol_3d, b.distance(at) <= tol_3d) {
        (true, false) => (ivl.max(), b),
        (false, true) => (ivl.min(), a),
        _ => return Ok(false),
    };
    for (j, o) in curves_3d.iter().enumerate() {
        if j == i {
            continue;
        }
        let ivl = o.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            let Some(p) = soft(o.evaluate_point(k, t))? else {
                return Ok(false);
            };
            if p.distance(free) <= tol_3d {
                return Ok(false);
            }
        }
    }
    let [dom1, dom2] = uv_domains;
    let (Some(f1), Some(f2)) = (
        soft(u1.evaluate_point(k, t_free))?,
        soft(u2.evaluate_point(k, t_free))?,
    ) else {
        return Ok(false);
    };
    if !(off_the_sides(f1, dom1) && off_the_sides(f2, dom2)) {
        return Ok(false);
    }
    let nearest = soft(nearest_on(k, curves_3d, moved, free, tol_3d, caches))?.flatten();
    let along = nearest.is_some_and(|n| n.point.distance(at) > tol_3d);
    if !along {
        return Ok(false);
    }
    let gap = gap_across(
        k,
        srfs,
        uv_domains,
        tol_3d,
        i,
        moved,
        [curves_3d, uv1_curves, uv2_curves],
        caches,
    );
    Ok(soft(gap)?.flatten().is_some_and(|g| g <= tol_3d))
}

/// A point on curve `curve` at `parameter`.
struct Nearest {
    curve: usize,
    parameter: f64,
    point: Point3,
}

/// The point of the curves `to` nearest `p`; `None` where one of them cannot be measured.
///
/// # Errors
///
/// Those of the curves' drops and evaluations.
fn nearest_on(
    k: &Kernel,
    curves_3d: &[Curve],
    to: &[usize],
    p: Point3,
    tol_3d: f64,
    caches: &mut DropPointCaches,
) -> Result<Option<Nearest>> {
    let mut nearest: Option<(f64, usize, f64)> = None;
    for &j in to {
        let Some(o) = curves_3d.get(j) else {
            return Ok(None);
        };
        let drop = o.drop_point_in(
            k,
            &o.natural_interval(),
            p,
            None,
            tol_3d,
            None,
            SolverOperation::Minimize,
            caches,
            j,
        )?;
        if !drop.success {
            return Ok(None);
        }
        if nearest.is_none_or(|(d, _, _)| drop.distance < d) {
            nearest = Some((drop.distance, j, drop.parameter));
        }
    }
    let Some((_, curve, parameter)) = nearest else {
        return Ok(None);
    };
    let Some(o) = curves_3d.get(curve) else {
        return Ok(None);
    };
    Ok(Some(Nearest {
        curve,
        parameter,
        point: o.evaluate_point(k, parameter)?,
    }))
}

/// The farthest the two surfaces lie apart on the way from curve `i` across to the nearest point
/// of the curves `to`, in both parameter planes at once, measured at [`SAMPLES`] steps along the
/// curve and across; `None` where a nearest point is not found. Where a surface closes
/// ([`periods`]) the way is the short one, over its seam: the long one would measure across the
/// whole surface.
///
/// # Errors
///
/// Any evaluation's.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn gap_across(
    k: &Kernel,
    [srf1, srf2]: [&Surface; 2],
    [dom1, dom2]: &[Extent2d; 2],
    tol_3d: f64,
    i: usize,
    to: &[usize],
    [curves_3d, uv1_curves, uv2_curves]: [&[Curve]; 3],
    caches: &mut DropPointCaches,
) -> Result<Option<f64>> {
    let (Some(c), Some(u1), Some(u2)) = (curves_3d.get(i), uv1_curves.get(i), uv2_curves.get(i))
    else {
        return Ok(None);
    };
    let (per1, per2) = (periods(k, srf1, dom1)?, periods(k, srf2, dom2)?);
    let ivl = c.natural_interval();
    let step = |s: usize| (s as f64) / (SAMPLES as f64);
    let mut worst = 0.0_f64;
    for s in 0..=SAMPLES {
        let t = ivl.min() + (ivl.max() - ivl.min()) * step(s);
        let p = c.evaluate_point(k, t)?;
        let Some(near) = nearest_on(k, curves_3d, to, p, tol_3d, caches)? else {
            return Ok(None);
        };
        let (Some(o1), Some(o2)) = (uv1_curves.get(near.curve), uv2_curves.get(near.curve)) else {
            return Ok(None);
        };
        let n1 = o1.evaluate_point(k, near.parameter)?;
        let n2 = o2.evaluate_point(k, near.parameter)?;
        let (p1, p2) = (u1.evaluate_point(k, t)?, u2.evaluate_point(k, t)?);
        let (n1, n2) = (image_near(n1, p1, per1), image_near(n2, p2, per2));
        for x in 0..=SAMPLES {
            let (q1, q2) = (p1 + (n1 - p1) * step(x), p2 + (n2 - p2) * step(x));
            let (_, q1) =
                dom1.contains_periodic_point(Point2::new(q1.x, q1.y), per1.x, per1.y, 0.0);
            let (_, q2) =
                dom2.contains_periodic_point(Point2::new(q2.x, q2.y), per2.x, per2.y, 0.0);
            let a = srf1.evaluate_point(k, q1)?;
            let b = srf2.evaluate_point(k, q2)?;
            worst = worst.max(a.distance(b));
        }
    }
    Ok(Some(worst))
}

/// The period of `srf` over `dom` in u and in v: the length of the direction in which it closes
/// there, `0` where it does not ([`Extent2d::contains_periodic_point`]'s convention).
///
/// # Errors
///
/// [`Surface::is_closed`]'s.
fn periods(k: &Kernel, srf: &Surface, dom: &Extent2d) -> Result<Point2> {
    let (u, _) = srf.is_closed(k, dom, SurfParamType::U, None, false)?;
    let (v, _) = srf.is_closed(k, dom, SurfParamType::V, None, false)?;
    Ok(Point2::new(
        if u { dom.u_interval().length() } else { 0.0 },
        if v { dom.v_interval().length() } else { 0.0 },
    ))
}

/// The UV point `p` moved by whole periods to its image nearest `to`.
fn image_near(p: Point3, to: Point3, period: Point2) -> Point3 {
    let near = |p: f64, to: f64, period: f64| {
        if period > 0.0 {
            p + period * ((to - p) / period).round()
        } else {
            p
        }
    };
    Point3::new(near(p.x, to.x, period.x), near(p.y, to.y, period.y), p.z)
}

/// See the module docs: the ends that turn off beside one near node ([`near_node`]) end on it,
/// all of them or none, since an end left as traced would lie apart from the ones moved. A
/// curve that never [`leaves`] the node is no branch and does not count. One branch alone stays,
/// and so does an end another branch meets: that is a node, [`end_at_nodes`]' own case. A branch
/// traced twice ([`one_branch`]) counts once, and both its curves move.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn end_at_near_nodes(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: [Extent2d; 2],
    size: f64,
    ends: &[End],
    curves_3d: &mut Vec<Curve>,
    uv1_curves: &mut Vec<Curve>,
    uv2_curves: &mut Vec<Curve>,
    curve_types: &mut Vec<TsectCurveType>,
    deviations: &mut Vec<f64>,
) -> Result<()> {
    let reach = node_reach(tol_3d, size);
    let mut tracer = TangentTracer::new([srf1, srf2], uv_domains, tol_3d, size);
    let clear = CLEAR_OF_NODE * reach;
    let mut near = Vec::new();
    for end in ends {
        let (ii, start) = (end.curve, end.start);
        // two ends within `reach` of one node are within twice that of each other
        let (mut met, mut another) = (false, false);
        for o in ends {
            let apart = o.point.distance(end.point);
            if o.is(end) || apart > 2.0 * reach || one_branch(curves_3d, end, o, tol_3d, clear)? {
                continue;
            }
            another = true;
            met = met || apart <= tol_3d;
        }
        if met || !another {
            continue;
        }
        let (Some(c), Some(u1), Some(u2)) =
            (curves_3d.get(ii), uv1_curves.get(ii), uv2_curves.get(ii))
        else {
            continue;
        };
        let ivl = u1.natural_interval();
        let node = near_node(
            k,
            &mut tracer,
            [srf1, srf2],
            uv_domains,
            [u1, u2],
            if start { ivl.min() } else { ivl.max() },
            (tol_3d, reach),
        );
        let Some(node) = soft(node)?.flatten() else {
            continue;
        };
        if soft(leaves(c, start, node.p))?.unwrap_or(false) {
            near.push((end, node));
        }
    }
    // from here on it solves stations on branches, where the surfaces cross
    tracer.tangent = false;
    let mut spurs = Vec::new();
    while let Some(at) = near.last().map(|(_, node)| node.p) {
        let (beside, rest): (Vec<_>, Vec<_>) = near
            .into_iter()
            .partition(|(_, node)| node.p.distance(at) <= tol_3d);
        near = rest;
        let mut branches = false;
        if let Some(((first, _), others)) = beside.split_first() {
            for (other, _) in others {
                branches = branches || !one_branch(curves_3d, first, other, tol_3d, clear)?;
            }
        }
        if !branches {
            continue;
        }
        let (mut c, mut u1, mut u2, mut d) = (
            curves_3d.clone(),
            uv1_curves.clone(),
            uv2_curves.clone(),
            deviations.clone(),
        );
        // an end that lies on the node already has nowhere to move to
        let away: Vec<_> = beside
            .iter()
            .filter(|(end, node)| node.p.distance(end.point) > tol_3d)
            .collect();
        let mut all = true;
        for (end, node) in &away {
            all = all
                && replace_end(
                    k,
                    srf1,
                    srf2,
                    tol_3d,
                    &uv_domains,
                    ends,
                    end.curve,
                    end.start,
                    Some(&NearEnd {
                        node,
                        tracer: &tracer,
                        clear: 0.0,
                        along_branch: false,
                    }),
                    &mut c,
                    &mut u1,
                    &mut u2,
                    &mut d,
                )?;
        }
        if all {
            let moved: Vec<usize> = away.iter().map(|(end, _)| end.curve).collect();
            put(curves_3d, c, &moved);
            put(uv1_curves, u1, &moved);
            put(uv2_curves, u2, &moved);
            put(deviations, d, &moved);
            let mut caches = DropPointCaches::default();
            for (i, _) in curves_3d.iter().enumerate() {
                // a curve with no ends listed is not a crossing one
                if ends.iter().any(|e| e.curve == i)
                    && !moved.contains(&i)
                    && is_spur(
                        k,
                        [srf1, srf2],
                        tol_3d,
                        &uv_domains,
                        at,
                        i,
                        &moved,
                        [curves_3d, uv1_curves, uv2_curves],
                        &mut caches,
                    )?
                {
                    spurs.push(i);
                }
            }
        }
    }
    // only now: until here `ends` and `near` name the curves by their places
    drop_items(curves_3d, &spurs);
    drop_items(uv1_curves, &spurs);
    drop_items(uv2_curves, &spurs);
    drop_items(curve_types, &spurs);
    drop_items(deviations, &spurs);
    Ok(())
}

/// See the module docs: the curves that pass beside one near node ([`NearPass`]) are cut there and
/// their pieces end on it, all of them or none. Which way a trace turned beside the node says
/// nothing within the tolerance, and two traces that turned different ways cover a branch twice,
/// or cross with no end where they do: ended on the node, each piece is one branch's, and of two
/// that are the same branch's ([`same_branch`]) one goes.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn cut_at_near_nodes(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: [Extent2d; 2],
    size: f64,
    mut passes: Vec<NearPass>,
    curves_3d: &mut Vec<Curve>,
    uv1_curves: &mut Vec<Curve>,
    uv2_curves: &mut Vec<Curve>,
    curve_types: &mut Vec<TsectCurveType>,
    deviations: &mut Vec<f64>,
) -> Result<()> {
    let mut tracer = TangentTracer::new([srf1, srf2], uv_domains, tol_3d, size);
    // it solves stations on branches, where the surfaces cross
    tracer.tangent = false;
    let reach = node_reach(tol_3d, size);
    // from the last parameter down: a cut curve keeps its leading part
    passes.sort_by(|a, b| b.t.total_cmp(&a.t));
    let mut cut_any = false;
    while let Some(at) = passes.first().map(|pass| pass.node.p) {
        let (beside, rest): (Vec<_>, Vec<_>) = passes
            .into_iter()
            .partition(|pass| pass.node.p.distance(at) <= tol_3d);
        passes = rest;
        let mut arrays = [curves_3d.clone(), uv1_curves.clone(), uv2_curves.clone()];
        let (mut types, mut devs) = (curve_types.clone(), deviations.clone());
        // each cut with the pieces that end and start there
        let mut cuts: Vec<(&NearPass, usize, usize)> = Vec::new();
        for pass in &beside {
            let Some(tail) = soft(cut_curve(&mut arrays, &mut devs, pass))?.flatten() else {
                break;
            };
            types.extend(curve_types.get(pass.curve).copied());
            // a curve that passes the node twice: what led to the later cut is the new tail
            for (_, lead, _) in &mut cuts {
                if *lead == pass.curve {
                    *lead = tail;
                }
            }
            cuts.push((pass, pass.curve, tail));
        }
        if cuts.len() != beside.len() || types.len() != devs.len() {
            continue;
        }
        let [c, u1, u2] = &mut arrays;
        let crossing = |i: usize| types.get(i).is_some_and(|t| is_crossing(*t));
        let ends = crossing_ends(k, c, crossing)?;
        let mut all = true;
        for (pass, lead, tail) in &cuts {
            for (piece, start) in [(*lead, false), (*tail, true)] {
                // The span leaves the curve where it first clears the node ([`CLEAR_OF_NODE`]),
                // and a span too short for the check gives way to a longer one: one that
                // starts the node's reach away from it, then four and sixteen times that. How far
                // out the traced curve has left the branch depends on the gap, so it is tried, not
                // worked out. Each is held to the same check: a longer one is taken only where it
                // lies on both surfaces within the tolerance, and with none no curve is cut here.
                let mut made = false;
                for clear in [0.0, reach, 4.0 * reach, 16.0 * reach] {
                    let near = NearEnd {
                        node: &pass.node,
                        tracer: &tracer,
                        clear,
                        along_branch: true,
                    };
                    made = all
                        && replace_end(
                            k,
                            srf1,
                            srf2,
                            tol_3d,
                            &uv_domains,
                            &ends,
                            piece,
                            start,
                            Some(&near),
                            c,
                            u1,
                            u2,
                            &mut devs,
                        )?;
                    if made || !all {
                        break;
                    }
                }
                all = made;
            }
        }
        if !all {
            continue;
        }
        let ends = crossing_ends(k, c, crossing)?;
        let mut caches = DropPointCaches::default();
        let mut twice: Vec<usize> = Vec::new();
        for (i, a) in ends.iter().enumerate() {
            for b in ends.iter().skip(i + 1) {
                if a.curve != b.curve
                    && !twice.contains(&a.curve)
                    && !twice.contains(&b.curve)
                    && a.point.distance(at) <= tol_3d
                    && same_branch(
                        k,
                        [srf1, srf2],
                        tol_3d,
                        &uv_domains,
                        [a, b],
                        CLEAR_OF_NODE * reach,
                        &ends,
                        [c, u1, u2],
                        &mut caches,
                    )?
                {
                    twice.push(b.curve);
                }
            }
        }
        // the curves no pass cut stay themselves: a copied curve has lost its owner
        let cut: Vec<usize> = beside.iter().map(|pass| pass.curve).collect();
        let [c, u1, u2] = arrays;
        for (to, from) in [
            (&mut *curves_3d, c),
            (&mut *uv1_curves, u1),
            (&mut *uv2_curves, u2),
        ] {
            let whole = to.len();
            for (i, piece) in from.into_iter().enumerate() {
                if i >= whole {
                    to.push(piece);
                } else if let Some(old) = to.get_mut(i).filter(|_| cut.contains(&i)) {
                    *old = piece;
                }
            }
        }
        *curve_types = types;
        *deviations = devs;
        // the passes still to come name the curves by their places
        for pass in &mut passes {
            if let Some((.., tail)) = cuts
                .iter()
                .filter(|(p, ..)| p.curve == pass.curve && p.t < pass.t)
                .max_by(|(p, ..), (q, ..)| p.t.total_cmp(&q.t))
            {
                pass.curve = *tail;
            }
        }
        passes.retain(|pass| !twice.contains(&pass.curve));
        for pass in &mut passes {
            pass.curve -= twice.iter().filter(|&&i| i < pass.curve).count();
        }
        drop_items(curves_3d, &twice);
        drop_items(uv1_curves, &twice);
        drop_items(uv2_curves, &twice);
        drop_items(curve_types, &twice);
        drop_items(deviations, &twice);
        cut_any = true;
    }
    if cut_any {
        let spurs = spurs(
            k,
            [srf1, srf2],
            tol_3d,
            &uv_domains,
            [curves_3d, uv1_curves, uv2_curves],
            curve_types,
        )?;
        drop_items(curves_3d, &spurs);
        drop_items(uv1_curves, &spurs);
        drop_items(uv2_curves, &spurs);
        drop_items(curve_types, &spurs);
        drop_items(deviations, &spurs);
    }
    Ok(())
}

/// The crossing curves that are spurs ([`is_spur`]) of the point one of their ends shares with
/// other crossing curves: a trace that turned off beside a further near pass can stop there in the
/// open, over a part of a branch another curve covers whole. An edge of it would have a loose end.
///
/// # Errors
///
/// A cancellation.
fn spurs(
    k: &Kernel,
    srfs: [&Surface; 2],
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    arrays: [&[Curve]; 3],
    curve_types: &[TsectCurveType],
) -> Result<Vec<usize>> {
    let crossing = |i: usize| curve_types.get(i).is_some_and(|t| is_crossing(*t));
    let ends = crossing_ends(k, arrays[0], crossing)?;
    let mut caches = DropPointCaches::default();
    let mut gone: Vec<usize> = Vec::new();
    for end in &ends {
        if gone.contains(&end.curve) {
            continue;
        }
        let mut others: Vec<usize> = ends
            .iter()
            .filter(|o| {
                o.curve != end.curve
                    && !gone.contains(&o.curve)
                    && o.point.distance(end.point) <= tol_3d
            })
            .map(|o| o.curve)
            .collect();
        others.dedup();
        if !others.is_empty()
            && is_spur(
                k,
                srfs,
                tol_3d,
                uv_domains,
                end.point,
                end.curve,
                &others,
                arrays,
                &mut caches,
            )?
        {
            gone.push(end.curve);
        }
    }
    Ok(gone)
}

/// Cuts the curve `pass` names there, in the 3D and the two UV `arrays`: it keeps the leading
/// part, and the tail comes last in each. The tail's place, `None` where the curve is not one the
/// trace wrote ([`Pieces`]).
///
/// # Errors
///
/// Those of building the pieces.
fn cut_curve(
    arrays: &mut [Vec<Curve>; 3],
    deviations: &mut Vec<f64>,
    pass: &NearPass,
) -> Result<Option<usize>> {
    let place = deviations.len();
    let Some(&deviation) = deviations.get(pass.curve) else {
        return Ok(None);
    };
    for (curves, dim) in arrays.iter_mut().zip([3, 2, 2]) {
        let Some(c) = curves.get_mut(pass.curve) else {
            return Ok(None);
        };
        let Some((lead, tail)) = pieces(c)?.and_then(|p| p.cut(pass.t)) else {
            return Ok(None);
        };
        *c = curve_of(dim, &lead.knots, &lead.points)?;
        curves.push(curve_of(dim, &tail.knots, &tail.points)?);
    }
    deviations.push(deviation);
    Ok(Some(place))
}

/// Whether the two curves with the ends `a` and `b` at one node are one branch traced twice: they
/// leave it as one ([`one_branch`]), their other ends meet, and all along the surfaces lie within
/// `tol_3d` of each other from one across to the other.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn same_branch(
    k: &Kernel,
    srfs: [&Surface; 2],
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    [a, b]: [&End; 2],
    clear: f64,
    ends: &[End],
    arrays: [&[Curve]; 3],
    caches: &mut DropPointCaches,
) -> Result<bool> {
    let [curves_3d, ..] = arrays;
    let other = |e: &End| ends.iter().find(|o| o.curve == e.curve && !o.is(e));
    let (Some(far_a), Some(far_b)) = (other(a), other(b)) else {
        return Ok(false);
    };
    if far_a.point.distance(far_b.point) > tol_3d || !one_branch(curves_3d, a, b, tol_3d, clear)? {
        return Ok(false);
    }
    let gap = gap_across(
        k,
        srfs,
        uv_domains,
        tol_3d,
        b.curve,
        &[a.curve],
        arrays,
        caches,
    );
    Ok(soft(gap)?.flatten().is_some_and(|g| g <= tol_3d))
}

/// Whether a curve of the type `t` crosses, and may end at a node.
const fn is_crossing(t: TsectCurveType) -> bool {
    matches!(t, TsectCurveType::Crossing | TsectCurveType::NearTangent)
}

/// The two ends of every curve `crossing` names, to find the ends another curve meets (a curve
/// whose ends do not evaluate takes no part).
fn crossing_ends(
    k: &Kernel,
    curves_3d: &[Curve],
    crossing: impl Fn(usize) -> bool,
) -> Result<Vec<End>> {
    let mut ends = Vec::new();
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
    Ok(ends)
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
    size: f64,
    curves_3d: &mut Vec<Curve>,
    uv1_curves: &mut Vec<Curve>,
    uv2_curves: &mut Vec<Curve>,
    curve_types: &mut Vec<TsectCurveType>,
    deviations: &mut Vec<f64>,
    near_passes: Vec<NearPass>,
) -> Result<()> {
    if !(tol_3d.is_finite() && tol_3d > 0.0) {
        return Ok(());
    }
    cut_at_near_nodes(
        k,
        srf1,
        srf2,
        tol_3d,
        uv_domains,
        size,
        near_passes,
        curves_3d,
        uv1_curves,
        uv2_curves,
        curve_types,
        deviations,
    )?;
    let crossing = |i: usize| curve_types.get(i).is_some_and(|t| is_crossing(*t));
    let ends = crossing_ends(k, curves_3d, crossing)?;
    for ii in 0..curves_3d.len() {
        if !crossing(ii) {
            continue;
        }
        for start in [true, false] {
            replace_end(
                k,
                srf1,
                srf2,
                tol_3d,
                &uv_domains,
                &ends,
                ii,
                start,
                None,
                curves_3d,
                uv1_curves,
                uv2_curves,
                deviations,
            )?;
        }
    }
    // the ends as they are now: those the above made meet are left alone
    let ends = crossing_ends(k, curves_3d, crossing)?;
    end_at_near_nodes(
        k,
        srf1,
        srf2,
        tol_3d,
        uv_domains,
        size,
        &ends,
        curves_3d,
        uv1_curves,
        uv2_curves,
        curve_types,
        deviations,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::cone::Cone;
    use crate::surface::plane::Plane;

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

    /// #39948 review: a group of ends that moves onto a node takes the new curves of its own ends
    /// only. A curve beside it stays the one it was, with the edge tolerance a copy drops.
    #[test]
    fn a_curve_no_end_of_which_moved_stays_itself() {
        let line = |y: f64| {
            let points = [0.0, 1.0, 2.0, 3.0].map(|x| Point3::new(x, y, 0.0));
            let mut c = curve_of(3, &[0.0, 1.0], &points).unwrap();
            c.set_owner_zone_tol_3d(Some(0.25));
            c
        };
        let mut curves = [line(0.0), line(1.0), line(2.0)];
        let staged = curves.to_vec();
        assert!(staged.iter().all(|c| c.owner_zone_tol_3d().is_none()));
        put(&mut curves, staged, &[2, 0, 2]);
        let kept = curves.each_ref().map(Curve::owner_zone_tol_3d);
        assert_eq!(kept, [None, Some(0.25), None]);
    }

    /// #39948 review: a span with one more station in it is the same curve on the same knots.
    #[test]
    fn a_curve_with_one_more_station_stays_the_same() {
        let at = |p: &Pieces, t: f64| {
            let i = p.knots.windows(2).position(|w| t <= w[1]).unwrap();
            let s = (t - p.knots[i]) / (p.knots[i + 1] - p.knots[i]);
            let r = 1.0 - s;
            let q = &p.points[3 * i..=3 * i + 3];
            q[0] + (q[1] - q[0]) * (3.0 * r * r * s)
                + (q[2] - q[0]) * (3.0 * r * s * s)
                + (q[3] - q[0]) * (s * s * s)
        };
        let along = |p: &Pieces, t: f64| {
            let i = p.knots.windows(2).position(|w| t <= w[1]).unwrap();
            let long = p.knots[i + 1] - p.knots[i];
            let s = (t - p.knots[i]) / long;
            let r = 1.0 - s;
            let q = &p.points[3 * i..=3 * i + 3];
            (q[1] - q[0]) * (3.0 * r * r / long)
                + (q[2] - q[1]) * (6.0 * r * s / long)
                + (q[3] - q[2]) * (3.0 * s * s / long)
        };
        let xy = [0.0, 1.0, 3.0, 4.0, 5.0, 5.5, 7.0].map(|x: f64| Point3::new(x, x * x, 1.0 - x));
        let two = Pieces {
            knots: vec![0.0, 1.0, 3.0],
            points: xy.to_vec(),
        };
        for (span, new) in [(0, 0.3), (1, 2.6)] {
            let three = two
                .with_station(span, new, at(&two, new), along(&two, new))
                .unwrap();
            assert_eq!((three.knots.len(), three.points.len()), (4, 10));
            assert_eq!(three.knots[span + 1], new);
            assert!(three.points[3 * (span + 1)].distance(at(&two, new)) < 1e-14);
            for t in [0.0, 0.2, 0.3, 0.7, 1.0, 1.9, 2.6, 2.9, 3.0] {
                assert!(at(&three, t).distance(at(&two, t)) < 1e-14, "{span} {t}");
            }
        }
        let (p, d) = (Point3::new(7.0, 7.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        assert!(two.with_station(2, 3.5, p, d).is_none());
    }

    /// #39948 review: two curves from one point are one branch traced twice where they lie in one
    /// direction away from it, whatever they do right at the point. Curves that part there, or run
    /// on through it, or start apart are not.
    #[test]
    fn a_branch_traced_twice_is_one() {
        // from the origin 0.1 in the direction `first`, then to 3 and on to 6 `away`
        let curve = |first: [f64; 2], away: [f64; 2]| {
            let at = |[x, y]: [f64; 2], s: f64| Point3::new(s * x, s * y, 0.0);
            let mut points = vec![at(first, 0.0)];
            for (from, to) in [
                (at(first, 0.0), at(first, 0.1)),
                (at(first, 0.1), at(away, 3.0)),
                (at(away, 3.0), at(away, 6.0)),
            ] {
                points.extend([1.0, 2.0, 3.0].map(|i| from + (to - from) * (i / 3.0)));
            }
            curve_of(3, &[0.0, 1.0, 2.0, 3.0], &points).unwrap()
        };
        let curves = [
            curve([1.0, 0.0], [1.0, 0.0]),
            curve([0.0, 1.0], [1.0, 0.0]),
            curve([1.0, 0.0], [0.0, 1.0]),
            curve([1.0, 0.0], [-1.0, 0.0]),
        ];
        let end = |curve: usize, x: f64| End {
            curve,
            start: true,
            point: Point3::new(x, 0.0, 0.0),
            outward: None,
        };
        let one =
            |b: usize, x: f64| one_branch(&curves, &end(0, 0.0), &end(b, x), 5e-6, 1.0).unwrap();
        assert!(one(1, 0.0), "one direction away from the point");
        assert!(!one(2, 0.0), "square to each other");
        assert!(!one(3, 0.0), "through the point");
        assert!(!one(1, 1e-3), "not from one point");
    }

    /// The parameters at `degrees` and height `z` of the cylinder about Z, 5 mm in radius, whose
    /// seam runs along `y = 0`.
    fn on_the_round(k: &Kernel, degrees: f64, z: f64) -> Point2 {
        let round = Cone::create_canonical_cylinder(k, &Axis2Placement::IDENTITY, 5.0).unwrap();
        round
            .convert_uv_from_step_to_nurbs(k, Point2::new(degrees, z))
            .unwrap()
    }

    /// That cylinder and the plane that touches it along its seam: at `y` beside that line they
    /// lie `y^2 / 10` apart. The cylinder's domain is cut at `top`.
    fn touching_at_a_seam(k: &Kernel, top: f64) -> ([Surface; 2], [Extent2d; 2]) {
        let (low, high) = (on_the_round(k, 0.0, 0.0), on_the_round(k, 360.0, top));
        let doms = [
            Extent2d::from_bounds(low.x, low.y, high.x, high.y),
            Extent2d::from_bounds(-10.0, 0.0, 10.0, 4.0),
        ];
        let round = Cone::create_canonical_cylinder(k, &Axis2Placement::IDENTITY, 5.0).unwrap();
        let flat = Plane::new(
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::Y,
            Vec3::Z,
            Point2::new(1.0, 1.0),
            &doms[1],
        );
        ([round.into(), flat.into()], doms)
    }

    /// The straight curve beside that seam from `from` to `to`, both `(y, z)`, with its lines on
    /// the cylinder, counted from `seam` (0 or 360 degrees), and on the plane.
    fn beside_the_seam(k: &Kernel, from: [f64; 2], to: [f64; 2], seam: f64) -> [Curve; 3] {
        let line = |dim: u64, at: &dyn Fn([f64; 2]) -> Point3| {
            let (p, q) = (at(from), at(to));
            let points = [0.0, 1.0, 2.0, 3.0].map(|i| p + (q - p) * (i / 3.0));
            curve_of(dim, &[0.0, 1.0], &points).unwrap()
        };
        [
            line(3, &|[y, z]| Point3::new(5.0, y, z)),
            line(2, &|[y, z]| {
                let uv = on_the_round(k, seam + (y / 5.0).to_degrees(), z);
                Point3::new(uv.x, uv.y, 0.0)
            }),
            line(2, &|[y, z]| Point3::new(y, z, 0.0)),
        ]
    }

    /// The curves' 3D, first and second UV curves, each in an array of its own.
    fn arrays(curves: &[[Curve; 3]]) -> [Vec<Curve>; 3] {
        [0, 1, 2].map(|i| curves.iter().map(|c| c[i].clone()).collect())
    }

    /// #39948 review: from a curve on one side of a cylinder's seam across to one on the other
    /// side is the short way over the seam, where the cylinder and the plane along it are no more
    /// than 2.5e-6 mm apart, and not the way round, on which they are a diameter apart.
    #[test]
    fn the_way_across_a_seam_is_the_short_one() {
        let k = Kernel::default();
        let ([round, flat], doms) = touching_at_a_seam(&k, 3.0);
        let [c3, u1, u2] = arrays(&[
            beside_the_seam(&k, [-0.005, 1.0], [-0.005, 2.0], 360.0),
            beside_the_seam(&k, [0.005, 1.0], [0.005, 2.0], 0.0),
        ]);
        let gap = gap_across(
            &k,
            [&round, &flat],
            &doms,
            5e-6,
            1,
            &[0],
            [&c3, &u1, &u2],
            &mut DropPointCaches::default(),
        );
        let gap = gap.unwrap().unwrap();
        assert!((gap - 2.5e-6).abs() < 1e-9, "{gap}");
        let period = periods(&k, &round, &doms[0]).unwrap();
        assert_eq!((period.x, period.y), (doms[0].u_interval().length(), 0.0));
        let near = image_near(
            Point3::new(3.75, 2.9, 0.0),
            Point3::new(0.25, 0.0, 0.0),
            Point2::new(4.0, 0.0),
        );
        assert_eq!((near.x, near.y), (-0.25, 2.9));
    }

    /// #39948 review: a short trace from a node to a free end, all along which the surfaces lie
    /// within the tolerance of each other across to the branch that ends on the node, is a spur
    /// of it. One that meets another curve or a side of a domain there, one the surfaces part
    /// beside, one that does not start at the node, and one that leaves it the other way are none.
    #[test]
    fn a_short_second_trace_of_a_branch_is_a_spur() {
        let k = Kernel::default();
        let spur = |branch: [f64; 2], from: [f64; 2], others: &[[Curve; 3]], top: f64| {
            let ([round, flat], doms) = touching_at_a_seam(&k, top);
            let mut curves = vec![
                beside_the_seam(&k, [0.0, 1.0], branch, 0.0),
                beside_the_seam(&k, from, [0.005, 1.5], 0.0),
            ];
            curves.extend_from_slice(others);
            let [c3, u1, u2] = arrays(&curves);
            is_spur(
                &k,
                [&round, &flat],
                5e-6,
                &doms,
                Point3::new(5.0, 0.0, 1.0),
                1,
                &[0],
                [&c3, &u1, &u2],
                &mut DropPointCaches::default(),
            )
            .unwrap()
        };
        let (branch, node) = ([0.002, 3.0], [0.0, 1.0]);
        assert!(spur(branch, node, &[], 3.0));
        let on = beside_the_seam(&k, [0.005, 1.5], [0.005, 2.5], 0.0);
        assert!(!spur(branch, node, &[on], 3.0), "it runs on into another");
        assert!(!spur(branch, node, &[], 1.5), "it ends on a side");
        assert!(!spur([1.0, 3.0], node, &[], 3.0), "the surfaces part");
        assert!(!spur(branch, [0.001, 1.1], &[], 3.0), "not from the node");
        assert!(!spur([0.002, 0.1], node, &[], 3.0), "the other way");
    }

    /// A curve dropped from the arrays leaves the others in their order.
    #[test]
    fn dropped_items_leave_the_rest_in_order() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        drop_items(&mut v, &[2, 0, 2]);
        assert_eq!(v, ['b', 'd']);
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
