//! A curve read exactly in a plane: an edge's curve, over its interval and in the direction it
//! runs, as the lines, circular arcs and free-form segments it is in a frame's coordinates. The
//! S→B contract for exact classes (owner rule 13564): a line or arc is returned only when the
//! curve's net B is proved on it span by span, to the rounding of checking it.
//!
//! - **A line kind** is its label: its points at the interval's ends, at one level.
//! - **A curve with a net** (a spline, a conic): its Bézier spans (knot insertion of its net,
//!   exact up to rounding) mapped into the frame, each control point at the curve's level within
//!   the tolerance. A line is proposed by the ends and proved by every span: control points
//!   within the tolerance of the chord, and `W T' - T W'` positive (an oriented traversal, not a
//!   retracing); a rational piece whose control points leave the chord by more than the zone
//!   tolerance is the arc it is proved on, and the line only when it is no arc. A circle is
//!   proposed by the curve's label (a circle kind's centre and radius) or by three of its
//!   points, and proved by every span: the Bernstein coefficients of
//!   `x^2 + y^2 - r^2 w^2` within the rounding of computing them and the tolerance, the angular
//!   determinant of one sign, the span in one open half plane about the centre (split in halves
//!   up to twelve times where needed). Else the one span is the free-form segment it is (a
//!   conic, a Bézier), its ends the edge's; with `each_span`, a curve of several spans is read
//!   span by span.
//!
//! Not upstream: SolidCraft's planar prism boundary reading (`prism_curve.rs`), moved into the
//! kernel and read off the kernel's curves (docs/layers.md §1).
//!
//! References: Farin, *Curves and Surfaces for CAGD* (5th ed.), §5.2 (Bernstein products and
//! derivatives), §12 (rational curves); Piegl & Tiller, *The NURBS Book* (2nd ed.), A5.1 (knot
//! insertion), A5.6 (Bézier decomposition).
//!
//! Deviations: none (no upstream counterpart). No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests, kept as written

use crate::math::det;
use std::f64::consts::{PI, TAU};

use super::profile::{cross2, derivative, halves, point_of, product, Seg2, H2};
use super::profile::{height, to_local, MAX_BEZIER_DEGREE};
use crate::curve::curve::{Curve, CurveKind};
use crate::eval::Frame;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{Point2, Vec2};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{NOW, NOZ};
use crate::topology::{edge, Brep, EdgeId};

const MAX_DEGREE: usize = 32;
/// Most control points one spline direction may carry.
const MAX_CONTROLS: usize = 131_072;
/// Nets with more controls than this were the largest the reader took before the control cap
/// rose. Their cost is charged per edge, as it always was; a bigger net is charged to the
/// body's net budget ([`NET_WORK`]) instead.
const SMALL_NET: usize = 4_096;
/// Units one visit of a control charges, when a big spline is merged after it is read, for each
/// distinct interior knot of the spline.
///
/// `merge_planar_joints` (run on the spline a whole edge or stretch is read as, in
/// `classify_pieces`) offers every distinct interior knot to `remove_joint_copies`, and each offer
/// works through the whole spline: it scans the knots, scans the controls for the tolerance
/// (interval arithmetic), runs the removal on a copy of the net, builds the stored candidate from
/// it, re-inserts the knot in interval arithmetic (a lower and an upper net of four coordinates)
/// and compares the nets control by control. A spline of `n` controls with `k` distinct interior
/// knots therefore costs `k n` control visits. A visit measured 60 to 87 ns for `n` of 5000 and
/// degrees 3 and 9 (19 ns for `n` of 2000 or degree 2; a degree 1 spline is not merged). A unit
/// of the reads below measured 8 to 17 ns for the read alone, and 47 ns with the classifying of
/// the spline that a sketch's outline does after each (1.8 s for 38 million units, nets of 9500
/// controls), so a visit is one unit, at the dear end: the budget bounds either spent alone at
/// about two seconds.
pub const JOINT_MERGE_UNITS: usize = 1;
/// Most `k n` control visits (see [`JOINT_MERGE_UNITS`]) the merges of one body's big splines may
/// make together: one spline of 5000 controls with 4996 distinct interior knots is 24,980,000.
///
/// The merge of a whole edge of 5000 controls and degree 3 took 1.5 s (60 ns a visit, in release
/// on a loaded host; 2.2 s at degree 9, 5000 controls), where 9500 controls took 6.3 s. A body's
/// merges are bounded at about that (25,000,000 visits), so an edge the merge read in a second or
/// two is still merged, and a larger one, or the next after the budget is spent, is kept as it
/// was read: the same curve on more controls, never a refusal.
pub const JOINT_MERGE_VISITS: usize = 5_000 * 5_000;
/// Work, in the units [`segment`] charges, that all the big nets (more than 4096 controls) read
/// for one body may cost together.
///
/// A net of `n` controls and degree `p` costs `n (p + 1) 2` units to cut: knot insertion runs
/// `p` times at each end of the interval, each pass copying the net. That is measured within
/// 25% of linear in the units (about 5 to 7 ns each, degree 2 and 16, `n` = 131072 on a
/// sub-interval: 4 ms for 786432 units, 29 ms for 4456448), so the reading of a net is a time
/// bound on a body, however many edges share one curve.
///
/// The least that part may be is what keeps a legal edge readable: the largest net the reader
/// takes is `MAX_CONTROLS` controls of `MAX_DEGREE`, 8650752 units. The drawing path reads an
/// edge twice (is it parallel to the view, then project it) from the one budget, so it is twice
/// that: 17301504 units.
///
/// A big spline is also merged once read (a whole edge, or a stretch of one), which costs `k n`
/// visits of [`JOINT_MERGE_UNITS`] each (`n` controls of the part, `k` its distinct interior
/// knots), charged from the same budget before the merge runs (whichever path reads it). That
/// part is [`JOINT_MERGE_VISITS`] visits at most, 25000000 units. The whole is 42301504 units:
/// two seconds or so of work for a body, at the rates above, however its edges and stretches
/// spend it.
pub const NET_WORK: usize =
    2 * MAX_CONTROLS * (MAX_DEGREE + 1) * 2 + JOINT_MERGE_UNITS * JOINT_MERGE_VISITS;
/// Most controls a whole edge's net may carry for a sketch workflow to read it: more cost
/// memory and time to scan before the budget can refuse them.
pub const WHOLE_EDGE_CONTROLS: usize = 9_500;
/// How far an arc read off a curve may end from the curve's end (mm): half the gap a profile
/// loop may have between its segments and still close.
const ARC_END_TOL: f64 = 5e-7;

/// A curve over `interval` (its own parameter), run from `ends[0]` to `ends[1]`: from the
/// interval's min to its max when `forward`, back otherwise. The ends are the points it must
/// reach there (an edge's vertices).
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    /// The curve.
    pub curve: &'a Curve,
    /// Its interval.
    pub interval: Extent1d,
    /// Whether it runs from the interval's min.
    pub forward: bool,
    /// The points it starts and ends at.
    pub ends: [Point3; 2],
}

impl Run<'_> {
    /// The parameters it runs from and to.
    fn ends_along(&self) -> (f64, f64) {
        let (t0, t1) = (self.interval.min(), self.interval.max());
        if self.forward {
            (t0, t1)
        } else {
            (t1, t0)
        }
    }
}

/// One piece of an edge read exactly in a plane: a line, arc or single free-form segment, or a
/// free-form curve of several spans as the one B-spline it is ([`PlanarSpline`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PlanarPiece {
    /// A segment.
    Seg(Seg2),
    /// A B-spline.
    Spline(PlanarSpline),
}

/// A free-form curve of several Bézier spans in a plane, as the one B-spline it is: its degree,
/// clamped knots, control points in the frame's coordinates, and weights (empty: polynomial).
/// Its first and last control points are its ends.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarSpline {
    /// Its degree.
    pub degree: usize,
    /// Its clamped knots.
    pub knots: Vec<f64>,
    /// Its control points.
    pub points: Vec<Point2>,
    /// Its weights (empty: all one).
    pub weights: Vec<f64>,
}

fn charge(work: &mut usize, n: usize) -> Option<()> {
    *work = work.checked_sub(n)?;
    Some(())
}

/// The curve's net (`SmBSplineCurve`) when its kind has one.
fn net(curve: &Curve) -> Option<&BSplineCurve> {
    match curve.kind() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Ellipse(e) => Some(&e.base),
        CurveKind::Hyperbola(h) => Some(&h.base),
        _ => None,
    }
}

/// The circle a circle kind is labelled with: its centre, its plane's unit normal and radius.
fn circle_label(curve: &Curve) -> Option<(Point3, Vec3, f64)> {
    match curve.kind() {
        CurveKind::Ellipse(e) if e.circle && e.radius_x == e.radius_y => {
            let n = e.position.x_axis().cross(e.position.y_axis());
            Some((e.position.origin(), n, e.radius_x))
        }
        _ => None,
    }
}

fn hp(c: crate::nurbs::math::CPoint) -> [f64; 4] {
    let w = if c.w == NOW { 1.0 } else { c.w };
    let z = if c.z == NOZ { 0.0 } else { c.z };
    // a non-rational point is stored unweighted
    if c.w == NOW {
        [c.x, c.y, z, 1.0]
    } else {
        [c.x, c.y, z, w]
    }
}

/// The net's clamped segment over the run's interval (knot insertion), in the curve's own
/// direction: its degree, knots and homogeneous control points.
///
/// A net of at most [`SMALL_NET`] controls is charged to `work`; a bigger one is charged its cost
/// to `nets`, which a body shares among its edges, and not to `work`.
fn segment(
    run: &Run,
    work: &mut usize,
    nets: &mut usize,
) -> Option<(usize, Vec<f64>, Vec<[f64; 4]>)> {
    let nurb = net(run.curve)?.nurb.as_ref()?;
    let (degree, n) = (nurb.degree(), nurb.cpts().len());
    if !(1..=MAX_DEGREE).contains(&degree)
        || n > MAX_CONTROLS
        || nurb.knots().len() > crate::eval::MAX_EVAL_KNOTS
    {
        return None;
    }
    let sized = n.checked_mul(degree.checked_add(1)?)?.checked_mul(2)?;
    charge(if n <= SMALL_NET { work } else { nets }, sized)?;
    let (u0, u1) = nurb.param_bounds();
    let (t0, t1) = (run.interval.min(), run.interval.max());
    if !(t0 < t1 && t0 >= u0 && t1 <= u1) {
        return None;
    }
    let controls: Vec<_> = nurb.cpts().iter().map(|c| hp(*c)).collect();
    let (knots, pts) =
        crate::curve::spline_projection::segment(degree, nurb.knots(), &controls, t0, t1).ok()?;
    if pts.len() > MAX_CONTROLS {
        return None;
    }
    Some((degree, knots, pts))
}

/// The run's Bézier spans, homogeneous, in the direction it runs.
fn spans_of(run: &Run, work: &mut usize) -> Option<Vec<Vec<[f64; 4]>>> {
    let nurb = net(run.curve)?.nurb.as_ref()?;
    charge(
        work,
        nurb.cpts()
            .len()
            .checked_mul(nurb.knots().len())?
            .checked_mul(nurb.degree() + 1)?,
    )?;
    // The charge above is far past any budget a net of more than `SMALL_NET` controls could
    // pay, so such a net is refused here as it always was; it has no net budget to draw on.
    let (degree, knots, ctrl) = segment(run, work, &mut 0)?;
    let spans = crate::curve::spline_projection::bezier_spans(degree, &knots, &ctrl).ok()?;
    Some(if run.forward {
        spans
    } else {
        spans
            .into_iter()
            .rev()
            .map(|s| s.into_iter().rev().collect())
            .collect()
    })
}

/// The spans in `frame`: `[x w, y w, w]` per control point (weights scaled to at most 1), and
/// the rounding error of reading them; with `h`, every control must lie at that level.
fn controls(
    spans: Vec<Vec<[f64; 4]>>,
    frame: &Frame,
    h: Option<f64>,
    tol: f64,
) -> Option<(Vec<Vec<H2>>, f64)> {
    if spans.is_empty() || spans.len() > 256 || spans.iter().map(Vec::len).sum::<usize>() > 8192 {
        return None;
    }
    let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
    let mut error: f64 = 0.0;
    let mut out = Vec::new();
    for s in spans {
        if !(2..=MAX_DEGREE + 1).contains(&s.len()) {
            return None;
        }
        let max_w = s.iter().map(|p| p[3]).fold(0.0, f64::max);
        if !max_w.is_finite() || max_w <= 0.0 {
            return None;
        }
        let mut span = Vec::new();
        for p in s {
            if p[3] / max_w < 1e-12 {
                return None;
            }
            let v = Point3::new(p[0] / p[3], p[1] / p[3], p[2] / p[3]);
            let local = to_local(frame, v);
            let e = (v.x.abs() + v.y.abs() + v.z.abs() + o.length()) * f64::EPSILON * 256.0;
            if !(local.x.is_finite() && local.y.is_finite())
                || h.is_some_and(|h| (height(frame, v) - h).abs() + e > tol)
            {
                return None;
            }
            error = error.max(e);
            let w = p[3] / max_w;
            span.push([local.x * w, local.y * w, w]);
        }
        out.push(span);
    }
    (error < tol * 0.1).then_some((out, error))
}

/// `a b' - b a'` in Bernstein form, and a bound on its rounding.
fn determinant(a: &[f64], b: &[f64]) -> Option<(Vec<f64>, f64)> {
    let (ab, e1) = product(a, &derivative(b))?;
    let (ba, e2) = product(b, &derivative(a))?;
    let max = |v: &[f64]| v.iter().map(|x| x.abs()).fold(0.0, f64::max);
    let scale = max(a) * max(&derivative(b)) + max(b) * max(&derivative(a));
    #[allow(clippy::cast_precision_loss)]
    let error = scale * f64::EPSILON * 128.0 * (a.len() * a.len()) as f64 + e1 + e2;
    Some((ab.iter().zip(&ba).map(|(x, y)| x - y).collect(), error))
}

/// Whether the span `c` runs along the line from `a` to `b` within `tol`, forward all the way.
fn line_span(c: &[H2], a: Point2, b: Point2, tol: f64, error: f64) -> Option<()> {
    let d = b - a;
    let length = d.length();
    if length <= tol {
        return None;
    }
    let d = Vec2::new(d.x / length, d.y / length);
    let mut projected = Vec::new();
    let weights: Vec<f64> = c.iter().map(|p| p[2]).collect();
    for p in c {
        let v = point_of(*p) - a;
        let t = v.dot(d);
        if cross2(v, d).abs() + error > tol || t < -tol + error || t > length + tol - error {
            return None;
        }
        projected.push(t * p[2]);
    }
    // W T' - T W' > 0 proves the traversal oriented, not merely collinear
    let (der, mut err) = determinant(&weights, &projected)?;
    #[allow(clippy::cast_precision_loss)]
    let n2 = (c.len() * c.len()) as f64;
    err += error * n2 * 32.0;
    der.iter().all(|x| *x > err).then_some(())
}

/// The signed sweep of the span `c` about `center` on the circle of `radius`, proved: every
/// Bernstein coefficient of `x^2 + y^2 - r^2 w^2` within its rounding and the tolerance, the
/// angular determinant of one sign, the span in one open half plane about the centre; split in
/// halves (to depth twelve) where a radial or angular bound is not proved whole.
fn circle_span(
    c: &[H2],
    center: Point2,
    radius: f64,
    tol: f64,
    source_error: f64,
    refine: bool,
    work: &mut usize,
) -> Option<f64> {
    let mut total = 0.0_f64;
    let mut todo = vec![(c.to_vec(), 0u32)];
    while let Some((c, depth)) = todo.pop() {
        charge(work, c.len())?;
        let x: Vec<f64> = c.iter().map(|p| p[0] - center.x * p[2]).collect();
        let y: Vec<f64> = c.iter().map(|p| p[1] - center.y * p[2]).collect();
        let w: Vec<f64> = c.iter().map(|p| p[2]).collect();
        let min_w = w.iter().copied().fold(f64::INFINITY, f64::min);
        if min_w < 1e-12 {
            return None;
        }
        let (xx, ex) = product(&x, &x)?;
        let (yy, ey) = product(&y, &y)?;
        let (ww, ew) = product(&w, &w)?;
        let max = |v: &[f64]| v.iter().map(|x| x.abs()).fold(0.0, f64::max);
        let scale =
            det::powi(max(&x), 2) + det::powi(max(&y), 2) + radius * radius * det::powi(max(&w), 2);
        #[allow(clippy::cast_precision_loss)]
        let (n, n2) = (c.len() as f64, (c.len() * c.len()) as f64);
        let coordinate_error = source_error
            + (center.length() + radius) * f64::EPSILON * (f64::from(depth) + 1.0) * 128.0 * n;
        let roundoff = scale * f64::EPSILON * 256.0 * n2 + ex + ey + radius * radius * ew;
        let residual = xx
            .iter()
            .zip(&yy)
            .zip(&ww)
            .map(|((a, b), w)| (a + b - radius * radius * w).abs())
            .fold(0.0, f64::max);
        let radial_tol = tol - coordinate_error;
        if !(radial_tol > 0.0) {
            return None;
        }
        let radial =
            (residual + roundoff) / (min_w * min_w) <= radial_tol * (2.0 * radius - radial_tol);
        // A Bernstein hull can overestimate a marched rim's radial error. A boundary of a known
        // cylinder (`refine`) subdivides that bound like the angular one, never raising the
        // tolerance; every other reading keeps refusing as before.
        if !radial && !refine {
            return None;
        }
        let (angular, mut error) = determinant(&x, &y)?;
        let extent = x.iter().chain(&y).map(|v| v.abs()).fold(0.0, f64::max);
        error += coordinate_error * extent * n2 * 32.0;
        let positive = angular.iter().all(|v| *v > error);
        let negative = angular.iter().all(|v| *v < -error);
        let a = point_of(*c.first()?) - center;
        let b = point_of(*c.last()?) - center;
        let mid = a + b;
        // one open half plane and a derivative of one sign: no hidden turn
        let half_plane = mid.length() > radius * 1e-8
            && c.iter()
                .all(|p| (point_of(*p) - center).dot(mid) > coordinate_error * mid.length());
        if radial && (positive || negative) && half_plane {
            let sweep = det::atan2(cross2(a, b), a.dot(b));
            if !((positive && sweep > 0.0) || (negative && sweep < 0.0))
                || (total != 0.0 && total.signum() != sweep.signum())
            {
                return None;
            }
            total += sweep;
            continue;
        }
        if depth >= 12 {
            return None;
        }
        // the right half first off the stack after the left: sweeps add in order either way
        let (left, right) = halves(&c);
        todo.push((right, depth + 1));
        todo.push((left, depth + 1));
    }
    Some(total)
}

/// The run read in `frame` exactly, as lines, circular arcs and free-form segments (each
/// free-form curve one segment); with `each_span`, a curve of several Bézier spans that is no
/// line or arc as one segment per span. `None` when it does not lie in a plane parallel to the
/// frame within `tol`, is not read exactly, is not finite, or goes over the `work` budget.
#[must_use]
pub fn planar_pieces(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    each_span: bool,
) -> Option<Vec<Seg2>> {
    read_pieces(k, run, frame, tol, work, each_span, false)
}

/// A line kind no longer than `tol`, which [`planar_pieces`] refuses, read as the line between
/// its ends: a sheet whose strip is no wider than the tolerance has one across the strip's end
/// (SolidCraft #24489). `None` for any other run, one whose ends are not its vertices within
/// `tol` or not at one level within it, or one whose ends are one point to rounding.
#[must_use]
pub fn short_line(k: &Kernel, run: &Run, frame: &Frame, tol: f64) -> Option<Seg2> {
    let line = matches!(run.curve.kind(), CurveKind::Line(_));
    if !(line && tol.is_finite() && tol > 0.0) {
        return None;
    }
    let (ts, te) = run.ends_along();
    if !(ts.is_finite() && te.is_finite() && run.interval.min() < run.interval.max()) {
        return None;
    }
    let (a3, b3) = (
        run.curve.evaluate_point(k, ts).ok()?,
        run.curve.evaluate_point(k, te).ok()?,
    );
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !finite(a3)
        || !finite(b3)
        || a3.distance(run.ends[0]) > tol
        || b3.distance(run.ends[1]) > tol
    {
        return None;
    }
    let (a, b) = (to_local(frame, a3), to_local(frame, b3));
    let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
    let error = (a3.length() + b3.length() + o.length()) * f64::EPSILON * 256.0;
    (error < tol * 0.1
        && a.distance(b) > error
        && a.distance(b) <= tol
        && (height(frame, a3) - height(frame, b3)).abs() + error <= tol)
        .then_some(Seg2::Line { a, b })
}

fn read_pieces(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    each_span: bool,
    whole: bool,
) -> Option<Vec<Seg2>> {
    if !(tol.is_finite() && tol > 0.0) {
        return None;
    }
    charge(work, 1)?;
    let (ts, te) = run.ends_along();
    if !(ts.is_finite() && te.is_finite() && run.interval.min() < run.interval.max()) {
        return None;
    }
    let (a3, b3) = (
        run.curve.evaluate_point(k, ts).ok()?,
        run.curve.evaluate_point(k, te).ok()?,
    );
    let (a, b) = (to_local(frame, a3), to_local(frame, b3));
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !finite(a3)
        || !finite(b3)
        || a3.distance(run.ends[0]) > tol
        || b3.distance(run.ends[1]) > tol
    {
        return None;
    }
    let level = height(frame, a3);
    let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
    if let CurveKind::Line(_) = run.curve.kind() {
        let error = (a3.length() + b3.length() + o.length()) * f64::EPSILON * 256.0;
        return (error < tol * 0.1
            && a.distance(b) > tol
            && (level - height(frame, b3)).abs() + error <= tol)
            .then_some(vec![Seg2::Line { a, b }]);
    }
    let (spans, error) = controls(spans_of(run, work)?, frame, Some(level), tol)?;
    let first = point_of(*spans.first()?.first()?);
    let last = point_of(*spans.last()?.last()?);
    let joins = spans.iter().zip(spans.iter().skip(1)).all(|(p, q)| {
        p.last()
            .zip(q.first())
            .is_some_and(|(x, y)| point_of(*x).distance(point_of(*y)) + 2.0 * error <= tol)
    });
    if !joins || first.distance(a) + error > tol || last.distance(b) + error > tol {
        return None;
    }
    let label = circle_label(run.curve).and_then(|(c, n, r)| {
        let nl = n.dot(Vec3::new(0.0, 0.0, 0.0) + super::profile::axes(frame).3);
        // the label's plane parallel to the frame's, within the tolerance over the radius
        let tilt = r * n.cross(super::profile::axes(frame).3).length();
        (nl.is_finite() && tilt <= tol).then(|| (to_local(frame, c), r))
    });
    let zone = if k.tolerances.zone_tol_3d.is_finite() && k.tolerances.zone_tol_3d > 0.0 {
        k.tolerances.zone_tol_3d
    } else {
        tol
    };
    // A curve bending more than the kernel's zone tolerance off its chord is no straight line,
    // however large the reading tolerance `tol` (which scales with the body's size): flattening
    // a short piece of a large spline to its chord puts it off its wall and leaves a zero-area
    // crescent when planar booleans compare the two (#22818).
    let bend_tol = tol.min(zone.max(error * 10.0));
    let rational = is_rational(&spans);
    let proved = |work: &mut usize| {
        // Only a labelled circle or a rational NURBS can be an exact circular arc; a short
        // trimmed span of a polynomial spline lies within `tol` of its osculating circle yet
        // must stay the free-form curve it is.
        if label.is_none() && !rational {
            return None;
        }
        label
            .or_else(|| through_three(k, run, (ts, te), frame, a, tol))
            .and_then(|(center, radius)| {
                arc(&spans, center, radius, a, b, tol, error, work, whole, false)
            })
    };
    if a.distance(b) > tol
        && spans
            .iter()
            .all(|s| line_span(s, a, b, bend_tol, error).is_some())
    {
        // Within `bend_tol` of its chord the piece is that line, unless `arc_before_line` says it
        // is the arc it is proved on within `tol`; one that is no arc stays the line.
        let found = if arc_before_line(&spans, k.tolerances.zone_tol_3d) {
            proved(work)
        } else {
            None
        };
        return Some(found.unwrap_or_else(|| vec![Seg2::Line { a, b }]));
    }
    let free_bend = (bend_tol - 2.0 * error).max(0.0);
    proved(work)
        .or_else(|| free_form(&spans, a, b, tol, free_bend))
        .or_else(|| {
            if each_span {
                span_by_span(&spans, a, b, tol, free_bend)
            } else {
                None
            }
        })
}

/// The circle through `a` and the run's points 5/16 and 11/16 along: a proposal only.
fn through_three(
    k: &Kernel,
    run: &Run,
    (ts, te): (f64, f64),
    frame: &Frame,
    a: Point2,
    tol: f64,
) -> Option<(Point2, f64)> {
    let at = |f: f64| {
        run.curve
            .evaluate_point(k, ts + (te - ts) * f)
            .ok()
            .map(|p| to_local(frame, p))
    };
    circle_through(a, at(5.0 / 16.0)?, at(11.0 / 16.0)?, tol)
}

/// A circle proposal from three points. Only the span checks can establish incidence.
pub(super) fn circle_through(a: Point2, b: Point2, c: Point2, tol: f64) -> Option<(Point2, f64)> {
    let (q, r) = (b - a, c - a);
    let det = 2.0 * cross2(q, r);
    if !det.is_finite() || det.abs() < 1e-300 {
        return None;
    }
    let offset = Vec2::new(
        (q.dot(q) * r.y - r.dot(r) * q.y) / det,
        (q.x * r.dot(r) - r.x * q.dot(q)) / det,
    );
    let (center, radius) = (a + offset, offset.length());
    (radius.is_finite() && radius > tol && center.x.is_finite() && center.y.is_finite())
        .then_some((center, radius))
}

/// Read a boundary as an arc of a known circle about `center` of `radius` in `frame`: a
/// cylinder's seen along its axis, or the one a curve's ends and end directions give. The circle
/// is given, never a fit. The native net must certify the radial bound, one-way traversal and
/// selected extent, including its vertices, within `tol`.
pub fn circular_boundary(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    center: Point2,
    radius: f64,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    if !(tol.is_finite()
        && tol > 0.0
        && radius.is_finite()
        && radius > tol
        && center.x.is_finite()
        && center.y.is_finite())
        || matches!(run.curve.kind(), CurveKind::Line(_))
    {
        return None;
    }
    let (ts, te) = run.ends_along();
    let a = run.curve.evaluate_point(k, ts).ok()?;
    let b = run.curve.evaluate_point(k, te).ok()?;
    if !(a.distance(run.ends[0]) <= tol && b.distance(run.ends[1]) <= tol) {
        return None;
    }
    let (spans, error) = controls(spans_of(run, work)?, frame, None, tol)?;
    let (a, b) = (to_local(frame, a), to_local(frame, b));
    if !(point_of(*spans.first()?.first()?).distance(a) + error <= tol
        && point_of(*spans.last()?.last()?).distance(b) + error <= tol
        && spans.iter().zip(spans.iter().skip(1)).all(|(p, q)| {
            p.last()
                .zip(q.first())
                .is_some_and(|(x, y)| point_of(*x).distance(point_of(*y)) + 2.0 * error <= tol)
        }))
    {
        return None;
    }
    // Retain the native endpoint angles on the given exact circle. A
    // marched end can be radially off it within the certified reading bound.
    let on_circle = |p: Point2| {
        let d = p - center;
        let length = d.length();
        (length.is_finite() && length > tol).then(|| center + d * (radius / length))
    };
    // Each returned end must itself be within the tolerance of its vertex: the marched end and
    // its move onto the circle are each bounded by it, but their sum is not.
    let (start, end) = (on_circle(a)?, on_circle(b)?);
    let (vertex_a, vertex_b) = (to_local(frame, run.ends[0]), to_local(frame, run.ends[1]));
    if !(start.distance(vertex_a) <= tol && end.distance(vertex_b) <= tol) {
        return None;
    }
    let pieces = arc(
        &spans, center, radius, start, end, tol, error, work, true, true,
    )?;
    // The arc is computed from its sweep, so its own end points can differ from `start` and `end`
    // (by the end tolerance `arc` allows): they too must lie within the tolerance of the vertices,
    // up to the rounding of computing them.
    let rounding = |p: Point2, q: Point2| {
        (p.x.abs() + p.y.abs() + q.x.abs() + q.y.abs() + radius) * f64::EPSILON * 8.0
    };
    let (first, last) = (pieces.first()?, pieces.last()?);
    let (arc_start, arc_end) = (first.start(), last.end());
    if !(arc_start.distance(vertex_a) <= tol + rounding(arc_start, vertex_a)
        && arc_end.distance(vertex_b) <= tol + rounding(arc_end, vertex_b))
    {
        return None;
    }
    Some(pieces.into_iter().map(PlanarPiece::Seg).collect())
}

/// The spans (from `a` to `b`) as one circular arc about `center` of `radius`, when every span
/// is proved on it ([`circle_span`]) and turning one way; a whole turn as its two halves.
#[allow(clippy::too_many_arguments)]
fn arc(
    spans: &[Vec<H2>],
    center: Point2,
    radius: f64,
    a: Point2,
    b: Point2,
    tol: f64,
    error: f64,
    work: &mut usize,
    whole: bool,
    refine: bool,
) -> Option<Vec<Seg2>> {
    let mut sweep: f64 = 0.0;
    for span in spans {
        let ds = circle_span(span, center, radius, tol, error, refine, work)?;
        if sweep != 0.0 && sweep.signum() != ds.signum() {
            return None;
        }
        sweep += ds;
    }
    let ac = a - center;
    let start = det::atan2(ac.y, ac.x);
    let end = center + Vec2::new(det::cos(start + sweep), det::sin(start + sweep)) * radius;
    // the arc ends where the curve does, as closely as a profile loop must close
    if end.distance(b) + error > tol.min(ARC_END_TOL) {
        return None;
    }
    let angular_tol = tol / radius;
    if sweep.abs() > TAU + angular_tol || sweep.abs() < angular_tol {
        return None;
    }
    if a.distance(b) < tol {
        if (sweep.abs() - TAU).abs() > angular_tol {
            return None;
        }
        if whole {
            return Some(vec![Seg2::Arc {
                center,
                radius,
                start: principal(start),
                sweep: sweep.signum() * TAU,
            }]);
        }
        let h = sweep.signum() * PI;
        return Some(vec![
            Seg2::Arc {
                center,
                radius,
                start: principal(start),
                sweep: h,
            },
            Seg2::Arc {
                center,
                radius,
                start: principal(start + h),
                sweep: h,
            },
        ]);
    }
    Some(vec![Seg2::Arc {
        center,
        radius,
        start: principal(start),
        sweep,
    }])
}

/// The angle `a` in (-π, π]: unchanged when it is already (so an angle in range keeps its bits),
/// else turned by whole turns (`atan2` answers -π for a point on the negative x axis at y = -0,
/// and a whole turn's second half starts past π).
pub(super) fn principal(a: f64) -> f64 {
    if a > -PI && a <= PI {
        return a;
    }
    let r = a.rem_euclid(TAU);
    if r > PI {
        r - TAU
    } else {
        r
    }
}

/// Several spans end to end from `a` to `b`, each the segment it is: a polynomial span along its
/// chord (within `bend_tol`) a line, the others as [`free_form`] reads them. Spans whose ends
/// meet are left out; each segment starts where the one before ended.
fn span_by_span(
    spans: &[Vec<H2>],
    a: Point2,
    b: Point2,
    tol: f64,
    bend_tol: f64,
) -> Option<Vec<Seg2>> {
    let spans: Vec<&Vec<H2>> = spans
        .iter()
        .filter(|s| {
            s.first()
                .zip(s.last())
                .is_some_and(|(p, q)| point_of(*p).distance(point_of(*q)) > tol)
        })
        .collect();
    if spans.len() < 2 {
        return None;
    }
    let mut out = Vec::new();
    let mut start = a;
    let count = spans.len();
    for (i, span) in spans.into_iter().enumerate() {
        let end = if i + 1 == count {
            b
        } else {
            point_of(*span.last()?)
        };
        let pts: Vec<Point2> = span.iter().map(|p| point_of(*p)).collect();
        let seg = match free_form(std::slice::from_ref(span), start, end, tol, bend_tol) {
            Some(mut s) => s.pop()?,
            None if span.iter().all(|p| (p[2] - 1.0).abs() <= 1e-12)
                && off_chord(&pts) <= bend_tol =>
            {
                Seg2::Line { a: start, b: end }
            }
            None => return None,
        };
        out.push(seg);
        start = end;
    }
    Some(out)
}

/// Whether any Bézier span of `spans` has weights differing by more than their rounding.
fn is_rational(spans: &[Vec<H2>]) -> bool {
    spans.iter().any(|s| {
        let (lo, hi) = s
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p[2]), hi.max(p[2]))
            });
        hi - lo > lo.abs().max(hi.abs()) * f64::EPSILON * 64.0
    })
}

/// Whether a piece within the reading tolerance of the chord between its ends is read as the
/// arc it is proved on before that line: its Bézier `spans` (homogeneous, in the frame) are
/// rational (a circle's or a conic's: the weights of a span differ by more than their rounding)
/// and their control points leave the chord by more than `zone`, the zone tolerance an edge keeps
/// to its face. The piece lies in the hull of its control points, so only then can the line lie
/// farther than `zone` off it. Read as the line, a few hundredths of a millimetre of a circle made
/// a flat prism side 1e-5 off its cylinder.
#[must_use]
pub fn arc_before_line(spans: &[Vec<H2>], zone: f64) -> bool {
    let pts: Vec<Point2> = spans.iter().flatten().map(|p| point_of(*p)).collect();
    is_rational(spans) && off_chord(&pts) > zone
}

/// A run read as a line can still be a shallow arc of a known circle. Require a
/// rational bend beyond the rounding of both the chord and its controls. A straight
/// chord could pass the radial bound alone, even when stored with unequal weights.
pub(super) fn curved_rational_run(
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
) -> Option<bool> {
    let (spans, error) = controls(spans_of(run, work)?, frame, None, tol)?;
    Some(
        spans.iter().all(|span| {
            span.len() >= 3 && arc_before_line(std::slice::from_ref(span), 2.0 * error)
        }),
    )
}

/// How far the points lie off the chord between the first and the last.
fn off_chord(pts: &[Point2]) -> f64 {
    let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) else {
        return f64::INFINITY;
    };
    let chord = last - first;
    let len = chord.length();
    if !(len > 0.0) {
        return f64::INFINITY;
    }
    pts.iter()
        .map(|p| cross2(chord, *p - first).abs())
        .fold(0.0, f64::max)
        / len
}

/// One Bézier span that is neither a line nor an arc, as the exact free-form segment it is (a
/// polynomial Bézier, a polynomial quadratic as the conic of weight 1, a conic), its ends `a` and
/// `b`. `None` for several spans, degrees past [`MAX_BEZIER_DEGREE`], rational spans other than
/// conics, and control polygons within `bend_tol` of their chord.
fn free_form(
    spans: &[Vec<H2>],
    a: Point2,
    b: Point2,
    tol: f64,
    bend_tol: f64,
) -> Option<Vec<Seg2>> {
    let [span] = spans else { return None };
    let pts: Vec<Point2> = span.iter().map(|p| point_of(*p)).collect();
    let (first, last) = (*pts.first()?, *pts.last()?);
    if first.distance(a) > tol
        || last.distance(b) > tol
        || first.distance(last) <= tol
        || !(off_chord(&pts) > bend_tol)
    {
        return None;
    }
    let rational = span.iter().any(|p| (p[2] - 1.0).abs() > 1e-12);
    let seg = match (pts.len(), rational) {
        (4, false) => Seg2::Cubic {
            p0: a,
            p1: *pts.get(1)?,
            p2: *pts.get(2)?,
            p3: b,
        },
        // a polynomial quadratic is the conic of weight 1, as a profile writes one (a font's
        // quadratic curves)
        (3, false) => Seg2::Conic {
            a,
            apex: *pts.get(1)?,
            b,
            w: 1.0,
        },
        (n, false) if (2..=MAX_BEZIER_DEGREE + 1).contains(&n) => {
            let mut p = [Vec2::ZERO; super::profile::MAX_BEZIER_CTRL];
            for (slot, q) in p.iter_mut().zip(&pts) {
                *slot = *q;
            }
            *p.first_mut()? = a;
            *p.get_mut(n - 1)? = b;
            Seg2::Bezier {
                n: u8::try_from(n - 1).ok()?,
                p,
            }
        }
        (3, true) => {
            // weights normalised to 1 at the ends: the middle one is the conic's
            let (w0, w1, w2) = (span.first()?[2], span.get(1)?[2], span.get(2)?[2]);
            let w = w1 / (w0 * w2).sqrt();
            if !(w.is_finite() && w > 1e-9) {
                return None;
            }
            Seg2::Conic {
                a,
                apex: *pts.get(1)?,
                b,
                w,
            }
        }
        _ => return None,
    };
    Some(vec![seg])
}

/// The run in `frame` exactly, for a sketch to project it: as [`planar_pieces`], and else a
/// curve of several Bézier spans as the one B-spline it is (its clamped segment over the run's
/// interval, its knots and weights its own). Spline and ellipse control points project between
/// nonparallel planes too. `None` when the curve is not read exactly.
///
/// A net of more than 4096 controls is not read here (no budget of its own, so a caller's loop
/// cannot multiply the cost); [`planar_curves_within`] reads it from the body's budget.
#[must_use]
pub fn planar_curves(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    planar_curves_within(k, run, frame, tol, work, &mut 0)
}

/// [`planar_curves`] with the body's net budget `nets` (see [`NET_WORK`]) shared with the other
/// runs of the body, so that edges sharing one big curve cost no more than the one budget.
#[must_use]
pub fn planar_curves_within(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    read_curves(k, run, frame, tol, work, nets, false)
}

/// Read only curves in a plane parallel to `frame`, including their trimmed spline nets.
/// This keeps the parallel reader's eligibility separate from general projection. As
/// [`planar_curves`], a net of more than 4096 controls needs [`parallel_curves_within`].
#[must_use]
pub fn parallel_curves(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    parallel_curves_within(k, run, frame, tol, work, &mut 0)
}

/// [`parallel_curves`] with the body's net budget `nets` (see [`NET_WORK`]).
#[must_use]
pub fn parallel_curves_within(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    read_curves(k, run, frame, tol, work, nets, true)
}

fn read_curves(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
    parallel_only: bool,
) -> Option<Vec<PlanarPiece>> {
    // A failed analytic certificate must leave work for the exact spline form.
    let allowance = *work / 2;
    let mut analytic_work = allowance;
    let analytic = read_pieces(k, run, frame, tol, &mut analytic_work, false, true);
    *work -= allowance - analytic_work;
    if let Some(segs) = analytic {
        let native_spline = matches!(run.curve.kind(), CurveKind::BSpline(_));
        if !native_spline
            || segs
                .iter()
                .all(|s| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }))
        {
            return Some(segs.into_iter().map(PlanarPiece::Seg).collect());
        }
    }
    let spline = one_spline(k, run, frame, tol, work, nets, parallel_only)?;
    Some(vec![simplify_cusped_projection(k, frame, spline, tol)])
}

/// Collapses a projected clamped B-spline to its exact chord segment when its positive-weight
/// control hull lies within the kernel's straightness tolerance (`bend_tol`) of `[a, b]` without
/// reversing past `bend_tol` AND the spline itself is degenerate (has a collapsed control leg or
/// fails `SmBSplineCurve::Test #13/#14 Bad CurveCusp` or `Test #15 Bad Repeated CPts`).
///
/// Smooth near-straight splines (such as a gentle cubic or a short certified arc that passes the
/// curvature check) are left untouched as `PlanarPiece::Spline`.
fn simplify_cusped_projection(
    k: &Kernel,
    frame: &Frame,
    spline: PlanarSpline,
    tol: f64,
) -> PlanarPiece {
    if spline.degree < 2
        || spline.points.len() <= spline.degree
        || spline.points.len() > SMALL_NET
        || !(tol.is_finite() && tol > 0.0)
    {
        return PlanarPiece::Spline(spline);
    }
    let (Some(&a), Some(&b)) = (spline.points.first(), spline.points.last()) else {
        return PlanarPiece::Spline(spline);
    };
    let chord = b - a;
    let length = chord.length();
    if !(length.is_finite() && length > tol) {
        return PlanarPiece::Spline(spline);
    }
    let o_len = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]).length();
    let max_coord = spline
        .points
        .iter()
        .fold(o_len, |m, p| m.max(p.x.abs() + p.y.abs()));
    let error = (max_coord + o_len) * f64::EPSILON * 256.0;
    let zone = if k.tolerances.zone_tol_3d.is_finite() && k.tolerances.zone_tol_3d > 0.0 {
        k.tolerances.zone_tol_3d
    } else {
        tol
    };
    let bend_tol = tol.min(zone);
    if !(bend_tol > error) {
        return PlanarPiece::Spline(spline);
    }
    let d = Vec2::new(chord.x / length, chord.y / length);
    let mut max_t = f64::NEG_INFINITY;
    let mut has_collapsed_leg = false;
    let mut prev: Option<Point2> = None;
    for &p in &spline.points {
        let v = p - a;
        let t = v.dot(d);
        if cross2(v, d).abs() + error > bend_tol
            || t < -bend_tol + error
            || t > length + bend_tol - error
            || t < max_t - bend_tol
        {
            return PlanarPiece::Spline(spline);
        }
        max_t = max_t.max(t);
        if let Some(q) = prev {
            if q.distance(p) <= error {
                has_collapsed_leg = true;
            }
        }
        prev = Some(p);
    }
    if has_collapsed_leg || spline_has_cusp_or_pole(k, &spline) {
        PlanarPiece::Seg(Seg2::Line { a, b })
    } else {
        PlanarPiece::Spline(spline)
    }
}

/// Whether `spline` fails `SmBSplineCurve::Test #13/#14` (`Bad CurveCusp`) or `Test #15`
/// (`Bad Repeated CPts`) when evaluated in its plane (`z = 0`).
fn spline_has_cusp_or_pole(k: &Kernel, spline: &PlanarSpline) -> bool {
    let rational = !spline.weights.is_empty();
    let cpts: Vec<crate::nurbs::math::CPoint> = if rational {
        if spline.weights.len() != spline.points.len() {
            return false;
        }
        spline
            .points
            .iter()
            .zip(&spline.weights)
            .map(|(p, &w)| crate::nurbs::math::CPoint::new(p.x * w, p.y * w, 0.0, w))
            .collect()
    } else {
        spline
            .points
            .iter()
            .map(|p| crate::nurbs::math::CPoint::new(p.x, p.y, 0.0, 1.0))
            .collect()
    };
    let Ok(nurb) = crate::nurbs::crv_basic::Curve::new(cpts, spline.degree, spline.knots.clone())
    else {
        return false;
    };
    let bs = BSplineCurve::from_nurb(nurb, 3, rational);
    let mut list = crate::geom::assert_array::AssertArray::new();
    let Ok(ok) = bs.assert_valid_on_edge(
        k,
        Some(&mut list),
        false,
        crate::geom::assert_array::ObjectKey(1),
        None,
        None,
    ) else {
        return false;
    };
    if ok {
        return false;
    }
    list.reports()
        .iter()
        .any(|r| !r.ok && matches!(r.test_index, 13..=15))
}

/// The run's net over its interval, the way it runs, as one clamped B-spline in `frame`.
fn one_spline(
    k: &Kernel,
    run: &Run,
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
    parallel_only: bool,
) -> Option<PlanarSpline> {
    if !(tol.is_finite() && tol > 0.0) {
        return None;
    }
    let (degree, knots, ctrl) = if matches!(run.curve.kind(), CurveKind::Line(_)) {
        charge(work, 1)?;
        let (lo, hi) = (run.interval.min(), run.interval.max());
        let a = run.curve.evaluate_point(k, lo).ok()?;
        let b = run.curve.evaluate_point(k, hi).ok()?;
        (
            1,
            vec![lo, lo, hi, hi],
            vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]],
        )
    } else {
        segment(run, work, nets)?
    };
    let (knots, ctrl) = if run.forward {
        (knots, ctrl)
    } else {
        (
            knots.iter().rev().map(|t| -t).collect(),
            ctrl.into_iter().rev().collect(),
        )
    };
    let max_w = ctrl.iter().map(|p| p[3]).fold(0.0, f64::max);
    if !(max_w.is_finite() && max_w > 0.0) {
        return None;
    }
    let ctrl: Vec<_> = ctrl.into_iter().map(|p| p.map(|v| v / max_w)).collect();
    let max_w = 1.0;
    let project = |p: &[f64; 4]| Point3::new(p[0] / p[3], p[1] / p[3], p[2] / p[3]);
    let (first, last) = (project(ctrl.first()?), project(ctrl.last()?));
    if first.distance(run.ends[0]) > tol || last.distance(run.ends[1]) > tol {
        return None;
    }
    let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for p in &ctrl {
        if p[3] / max_w < 1e-12 {
            return None;
        }
        let v = project(p);
        let error = (v.x.abs() + v.y.abs() + v.z.abs() + o.length()) * f64::EPSILON * 256.0;
        if error > tol * 0.1 {
            return None;
        }
        if parallel_only && (height(frame, v) - height(frame, first)).abs() + error > tol {
            return None;
        }
        let local = to_local(frame, v);
        if !(local.x.is_finite() && local.y.is_finite()) {
            return None;
        }
        points.push(local);
        weights.push(p[3] / max_w);
    }
    if weights.iter().all(|w| *w == 1.0) {
        weights.clear();
    }
    Some(PlanarSpline {
        degree,
        knots,
        points,
        weights,
    })
}

/// Edge `e` of `b` run forward (from its start vertex) or back, its vertices' points its ends.
#[must_use]
pub fn edge_run(b: &Brep, e: EdgeId, forward: bool) -> Option<Run<'_>> {
    let ed = b.edge(e).ok()?;
    let curve = ed.curve.as_ref()?;
    let v0 = edge::start_vertex(b, e).ok()??;
    let v1 = edge::end_vertex(b, e).ok()??;
    let (p0, p1) = (b.vertex(v0).ok()?.point, b.vertex(v1).ok()?.point);
    Some(Run {
        curve,
        interval: ed.interval,
        forward,
        ends: if forward { [p0, p1] } else { [p1, p0] },
    })
}

/// How far [`planar_edges`] lets a piece it reads as a line or an arc lie from the edge's curve,
/// so how far a piece's ends may lie from the edge's vertices: ten times the larger of 1e-9 and
/// 1e-7 of the body's size. `None` for a body without edges.
#[must_use]
pub fn planar_edges_tolerance(b: &Brep) -> Option<f64> {
    super::measure::body_size(b).map(|size| (size * 1e-7).max(1e-9) * 10.0)
}

/// Edges `edges` of `b`, each run forward, in `frame`'s coordinates exactly
/// ([`planar_curves`], to [`planar_edges_tolerance`]). Splines and ellipses can also project
/// between nonparallel planes. `None` for an edge that cannot be read exactly or is not there.
/// Each edge has its own work budget; the edges' big nets share the one [`NET_WORK`], spent in
/// the order of `edges`, so the result does not depend on anything but that order. An edge whose
/// net finds it spent is `None`, as an edge not read exactly is.
#[must_use]
pub fn planar_edges(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    edges: &[EdgeId],
) -> Vec<Option<Vec<PlanarPiece>>> {
    let Some(tol) = planar_edges_tolerance(b) else {
        return vec![None; edges.len()];
    };
    let mut nets = NET_WORK;
    edges
        .iter()
        .map(|e| {
            let mut work = 262_144usize;
            edge_run(b, *e, true)
                .and_then(|run| planar_curves_within(k, &run, frame, tol, &mut work, &mut nets))
        })
        .collect()
}
