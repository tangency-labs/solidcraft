//! Not upstream (T-5031): the edge parameter a fillet law reads, taken to arc length.
//!
//! Upstream's laws run in the edge's own parameter: a "linear" law from `r0` to `r1` is
//! linear in that parameter, which on a curve whose parameter is not proportional to its
//! arc length (a rational arc, a spline) is not linear along the edge. The rounds of the
//! other kernels and the brep-bench cases read the law along the edge's length. A law with
//! an [`ArcLengthMap`] reads, in place of the edge parameter `t`, the parameter `u(t)` that
//! runs in proportion to the arc length and keeps the edge's interval `[t0, t1]` fixed:
//!
//! `u(t) = t0 + (t1 - t0) (s(t) - s(t0)) / (s(t1) - s(t0))`,
//!
//! `s` the arc length along the curve. The law, as a function of `u`, is the law it was,
//! so every law kind (linear, B-spline, the control radii) runs in arc length with one map.
//!
//! On a curve whose speed `|C'|` is constant (a line, any curve parametrised by its arc
//! length or in proportion to it) `u(t) = t` exactly and no map is kept. Otherwise the map
//! is a table of `s`, `s' = |C'|` and `s'' = C' . C'' / |C'|` at nodes along the curve (32 per
//! span of the curve's knots), `s` integrated between nodes by 8-point Gauss-Legendre, read
//! between them by quintic Hermite interpolation (exact for `s'` and `s''` at the nodes).
//! The table runs past the edge's ends along the curve's own continuation (its end spans'
//! polynomials), as the round's run-on reads the law there; past the table `s` continues
//! linearly with its end slope.

use super::{FilletLaw, FilletLawKind};
use crate::curve::curve::{Curve, CurveKind};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::{Result, Vec3};
use std::sync::atomic::Ordering;

/// The 8-point Gauss-Legendre abscissae on `[-1, 1]` (positive half).
const GL_X: [f64; 4] = [
    0.183_434_642_495_649_8,
    0.525_532_409_916_329,
    0.796_666_477_413_626_7,
    0.960_289_856_497_536_3,
];
/// The weights of [`GL_X`].
const GL_W: [f64; 4] = [
    0.362_683_783_378_362,
    0.313_706_645_877_887_3,
    0.222_381_034_453_374_5,
    0.101_228_536_290_376_3,
];

/// Nodes per knot span of the curve.
const PIECES_PER_SPAN: usize = 32;

/// Nodes over the edge for a curve with no knots of its own.
const PIECES_NO_KNOTS: usize = 32;

/// Relative spread of the speed below which a curve is taken as parametrised in proportion
/// to its arc length.
const CONSTANT_SPEED: f64 = 1.0e-12;

/// One node of the table: the curve parameter, the arc length from the table's start and
/// its first two derivatives by the parameter, from the left and from the right (they differ
/// at a knot where the curve is only C1 or C0).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Node {
    t: f64,
    s: f64,
    left: Slopes,
    right: Slopes,
}

/// `s'` and `s''` on one side of a node.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slopes {
    ds: f64,
    dds: f64,
}

/// The map from an edge's parameter to the parameter that runs in proportion to its arc
/// length (see the module).
#[derive(Debug, Clone, PartialEq)]
pub struct ArcLengthMap {
    /// The edge interval the map keeps fixed.
    interval: Extent1d,
    /// The table, ascending in `t` (at least two nodes).
    nodes: Vec<Node>,
    /// The table's first node.
    first: Node,
    /// The table's last node.
    last: Node,
    /// `s(t0)`.
    s0: f64,
    /// `(t1 - t0) / (s(t1) - s(t0))`.
    scale: f64,
    /// Whether the curvature jumps at a knot inside the edge, for a B-spline curve; `false` for
    /// any other.
    curvature_jumps: bool,
}

/// An edge whose curve ends this near its start is closed: its one vertex covers such a gap
/// within its tolerance, and no edge that carries a round is this short.
const CLOSED_GAP: f64 = 1.0e-5;

/// What evaluates the curve's first two derivatives for the table.
enum Source<'a> {
    /// A B-spline (the kind's B-spline part), evaluated past its ends as its end spans'
    /// polynomials.
    BSpline(BSplineCurve),
    /// Any other curve, through its own evaluation (on its interval only).
    Curve(&'a Kernel, &'a Curve),
}

impl Source<'_> {
    /// `C'(t)` and `C''(t)` (from the left, or the right); `None` where the evaluation fails
    /// or is not finite.
    fn derivatives(&self, t: f64, from_left: bool) -> Result<Option<(Vec3, Vec3)>> {
        // (the evaluations' flag picks the span above a knot when set: `false` reads the
        // span below it, as `FilletLaw::corner_parameters` reads a law's left slope)
        let upper = !from_left;
        let values = match self {
            Self::BSpline(c) => c.evaluate(t, 2, upper, false),
            Self::Curve(k, c) => c.evaluate(k, t, 2, upper, false),
        };
        let values = match values {
            Ok(v) => v,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let (Some(&d1), Some(&d2)) = (values.get(1), values.get(2)) else {
            return Ok(None);
        };
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        Ok((finite(d1) && finite(d2)).then_some((d1, d2)))
    }

    /// `s'` and `s''` at `t` from one side; `None` where the curve has no speed there.
    fn slopes(&self, t: f64, from_left: bool) -> Result<Option<Slopes>> {
        let Some((d1, d2)) = self.derivatives(t, from_left)? else {
            return Ok(None);
        };
        let ds = d1.length();
        if !(ds > 0.0 && ds.is_finite()) {
            return Ok(None);
        }
        Ok(Some(Slopes {
            ds,
            dds: d1.dot(d2) / ds,
        }))
    }

    /// The node at `t` (its `s` left 0); `None` where the curve has no speed there.
    fn node(&self, t: f64) -> Result<Option<Node>> {
        let (Some(left), Some(right)) = (self.slopes(t, true)?, self.slopes(t, false)?) else {
            return Ok(None);
        };
        Ok(Some(Node {
            t,
            s: 0.0,
            left,
            right,
        }))
    }

    /// Whether the curvature vector jumps at the knot `t` by more than rounding, `span` the
    /// length of the shorter span beside it. `false` where an evaluation fails.
    ///
    /// The second derivative is a second difference of control points of size at most `R`, over
    /// `span` squared: `degree (degree - 1)` times four points, each off by up to two roundings
    /// of half an epsilon and as much again from its product, so `8 degree^2 epsilon R / span^2`
    /// on each side. The curvature is its part square to the curve, over the speed squared. An
    /// edge moved here from far away, or a rational one, can carry more: it then counts as one
    /// that jumps, which only keeps the fork's limit ([`FilletLaw::divides_at_rounding`]).
    fn curvature_jumps_at(&self, t: f64, span: f64) -> Result<bool> {
        let Self::BSpline(c) = self else {
            return Ok(false);
        };
        let (Some((l1, l2)), Some((r1, r2))) =
            (self.derivatives(t, true)?, self.derivatives(t, false)?)
        else {
            return Ok(false);
        };
        let curvature = |d1: Vec3, d2: Vec3| (d2 - d1 * (d1.dot(d2) / d1.dot(d1))) / d1.dot(d1);
        let jump = curvature(l1, l2).distance(curvature(r1, r2));
        let degree = c.degree()? as f64;
        let at = c.evaluate(t, 0, true, false)?;
        let size = at.first().map_or(0.0, |p| p.length()) + l1.length().max(r1.length()) * span;
        let speed = l1.dot(l1).min(r1.dot(r1));
        let rounding = 16.0 * degree * degree * f64::EPSILON * size / (span * span * speed);
        Ok(jump > rounding)
    }

    /// The arc length from `a` to `b` (Gauss-Legendre); `None` where an evaluation fails.
    fn length(&self, a: f64, b: f64) -> Result<Option<f64>> {
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        let mut sum = 0.0;
        for (x, w) in GL_X.iter().zip(GL_W) {
            for t in [mid - half * x, mid + half * x] {
                // (inside the piece: one side is the other)
                let Some((d1, _)) = self.derivatives(t, false)? else {
                    return Ok(None);
                };
                sum += w * d1.length();
            }
        }
        Ok(Some(sum * half))
    }
}

impl ArcLengthMap {
    /// The map of `curve` over the edge interval `interval`: `None` where the curve's
    /// parameter already runs in proportion to its arc length (a line; any curve of
    /// constant speed), and where the interval is empty or not finite or the curve has no
    /// speed somewhere on it (a law there keeps the edge's parameter), and where a piece of
    /// the table on the edge cannot be refined to an increasing map that holds the length
    /// ([`refine`]; a curve whose weights vary wildly).
    ///
    /// `run_on` is how far past each end, as a share of the interval, the table follows
    /// the curve's continuation.
    ///
    /// # Errors
    ///
    /// [`crate::SolidError::Unported`] and cancellations from the curve's evaluation.
    pub fn for_edge(
        k: &Kernel,
        curve: &Curve,
        interval: &Extent1d,
        run_on: f64,
    ) -> Result<Option<Self>> {
        let (t0, t1) = (interval.min(), interval.max());
        if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
            return Ok(None);
        }
        let length = t1 - t0;
        let bspline = match curve.kind() {
            CurveKind::Line(_) => return Ok(None),
            CurveKind::BSpline(c) => Some(c),
            CurveKind::Ellipse(c) => Some(c.base()),
            CurveKind::Hyperbola(c) => Some(c.base()),
            CurveKind::Parabola(c) => Some(c.base()),
            _ => None,
        };
        let (source, breaks, pieces, reach) = match bspline {
            Some(c) => {
                let (knots, _) = c.knots(None)?;
                let mut c = c.clone();
                c.set_out_of_bounds_enabled(true);
                let reach = (run_on.max(0.0) * length).max(0.0);
                (Source::BSpline(c), knots, PIECES_PER_SPAN, reach)
            }
            None => (Source::Curve(k, curve), Vec::new(), PIECES_NO_KNOTS, 0.0),
        };
        let (a, b) = (t0 - reach, t1 + reach);
        // whether the curvature jumps at a knot inside the edge
        let mut curvature_jumps = false;
        let mut distinct = breaks.clone();
        distinct.dedup();
        for spans in distinct.windows(3) {
            let &[before, t, after] = spans else {
                continue;
            };
            curvature_jumps = curvature_jumps
                || (t > t0
                    && t < t1
                    && source.curvature_jumps_at(t, (t - before).min(after - t))?);
        }
        // the breakpoints: the table's ends, the edge's ends and the knots between
        let mut cuts: Vec<f64> = [a, t0, t1, b]
            .into_iter()
            .chain(breaks.into_iter().filter(|&t| t > a && t < b))
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() <= 1.0e-14 * (1.0 + x.abs() + y.abs()));
        let mut ts = Vec::new();
        for pair in cuts.windows(2) {
            let [lo, hi] = *pair else {
                continue;
            };
            let n = if lo >= t0 && hi <= t1 {
                pieces
            } else {
                // the run-on: as many nodes for its length as the edge has for its own
                pieces.max(PIECES_PER_SPAN)
            };
            for i in 0..n {
                ts.push(lo + (hi - lo) * (i as f64) / (n as f64));
            }
        }
        ts.push(b);
        // the nodes on the edge itself must all evaluate; past its ends the table stops at
        // the first node that does not
        let first_on_edge = ts.iter().position(|&t| t >= t0).unwrap_or(0);
        let mut nodes: Vec<Node> = Vec::new();
        let mut before = Vec::new();
        for &t in ts.iter().take(first_on_edge).rev() {
            match source.node(t)? {
                Some(n) => before.push(n),
                None => break,
            }
        }
        before.reverse();
        nodes.extend(before);
        for &t in ts.iter().skip(first_on_edge) {
            match source.node(t)? {
                Some(n) => nodes.push(n),
                None if t <= t1 => return Ok(None),
                None => break,
            }
        }
        if nodes.len() < 2 {
            return Ok(None);
        }
        let (lo, hi) = nodes.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), n| {
            (
                lo.min(n.left.ds).min(n.right.ds),
                hi.max(n.left.ds).max(n.right.ds),
            )
        });
        if hi - lo <= CONSTANT_SPEED * hi {
            return Ok(None);
        }
        // the arc length from the table's start, each piece refined until the interpolant
        // is monotone and holds the length (`refine`); a run-on piece that cannot be ends the
        // table there, a piece on the edge leaves the law on the edge's parameter
        let mut refined: Vec<Node> = Vec::new();
        let mut pieces = nodes.into_iter();
        let Some(mut start) = pieces.next() else {
            return Ok(None);
        };
        start.s = 0.0;
        refined.push(start);
        for next in pieces {
            match refine(&source, start, next, MAX_REFINE)? {
                Some(more) => {
                    if let Some(&end) = more.last() {
                        start = end;
                    }
                    refined.extend(more);
                }
                None if next.t <= t1 && start.t >= t0 => return Ok(None),
                None if start.t < t0 => {
                    // a run-in piece that cannot be refined: the table starts after it
                    refined.clear();
                    let mut fresh = next;
                    fresh.s = 0.0;
                    refined.push(fresh);
                    start = fresh;
                }
                None => break,
            }
        }
        let nodes = refined;
        let (Some(&first), Some(&last)) = (nodes.first(), nodes.last()) else {
            return Ok(None);
        };
        if nodes.len() < 2 {
            return Ok(None);
        }
        let mut map = Self {
            interval: *interval,
            first,
            last,
            nodes,
            s0: 0.0,
            scale: 1.0,
            curvature_jumps,
        };
        let (s_start, s_end) = (map.arc(t0).0, map.arc(t1).0);
        if s_end.partial_cmp(&s_start) != Some(core::cmp::Ordering::Greater) {
            return Ok(None);
        }
        map.s0 = s_start;
        map.scale = length / (s_end - s_start);
        Ok(Some(map))
    }

    /// The edge interval the map keeps fixed.
    #[must_use]
    pub const fn interval(&self) -> Extent1d {
        self.interval
    }

    /// `s(t)`, `s'(t)` and `s''(t)` from the table (at a node, from its right).
    fn arc(&self, t: f64) -> (f64, f64, f64) {
        self.arc_side(t, false)
    }

    /// `s(t)`, `s'(t)` and `s''(t)` from the table, at a node from its left (`from_left`)
    /// or its right.
    fn arc_side(&self, t: f64, from_left: bool) -> (f64, f64, f64) {
        let (first, last) = (self.first, self.last);
        if t < first.t {
            let ds = first.right.ds;
            return (first.s + ds * (t - first.t), ds, 0.0);
        }
        if t > last.t {
            let ds = last.left.ds;
            return (last.s + ds * (t - last.t), ds, 0.0);
        }
        let i = if from_left {
            self.nodes.partition_point(|n| n.t < t)
        } else {
            self.nodes.partition_point(|n| n.t <= t)
        };
        let (n0, n1) = self.piece(i);
        hermite(n0, n1, t)
    }

    /// The table's piece ending at node `i` (clamped to the table's pieces).
    fn piece(&self, i: usize) -> (Node, Node) {
        let last = self.nodes.len().saturating_sub(1).max(1);
        let i = if i < 1 {
            1
        } else if i > last {
            last
        } else {
            i
        };
        let end = self.nodes.get(i).copied().unwrap_or(self.last);
        let start = self.nodes.get(i - 1).copied().unwrap_or(self.first);
        (start, end)
    }

    /// `u(t)`, `u'(t)` and `u''(t)`.
    #[must_use]
    pub fn values(&self, t: f64) -> [f64; 3] {
        let (s, ds, dds) = self.arc(t);
        [
            self.interval.min() + (s - self.s0) * self.scale,
            ds * self.scale,
            dds * self.scale,
        ]
    }

    /// [`Self::values`] at a node of the table from its left (`from_left`) or its right
    /// (where the curve is only C1 its `u''` has two values).
    #[must_use]
    pub fn values_side(&self, t: f64, from_left: bool) -> [f64; 3] {
        let (s, ds, dds) = self.arc_side(t, from_left);
        [
            self.interval.min() + (s - self.s0) * self.scale,
            ds * self.scale,
            dds * self.scale,
        ]
    }

    /// The parameters of the table's nodes, ascending: the curve's knots among them.
    pub fn node_parameters(&self) -> impl Iterator<Item = f64> + '_ {
        self.nodes.iter().map(|n| n.t)
    }

    /// `u(t)` alone.
    #[must_use]
    pub fn map(&self, t: f64) -> f64 {
        self.values(t)[0]
    }

    /// The `t` with `u(t) = u` (`u` is increasing).
    #[must_use]
    pub fn inverse(&self, u: f64) -> f64 {
        let s = self.s0 + (u - self.interval.min()) / self.scale;
        let (first, last) = (self.first, self.last);
        if s <= first.s {
            return first.t + (s - first.s) / first.right.ds;
        }
        if s >= last.s {
            return last.t + (s - last.s) / last.left.ds;
        }
        let (n0, n1) = self.piece(self.nodes.partition_point(|n| n.s <= s));
        // Newton from the chord, kept inside the piece by bisection
        let (mut lo, mut hi) = (n0.t, n1.t);
        let mut t = n0.t + (n1.t - n0.t) * (s - n0.s) / (n1.s - n0.s);
        for _ in 0..50 {
            let (v, d, _) = hermite(n0, n1, t);
            let f = v - s;
            if f.abs() <= 1.0e-15 * (1.0 + s.abs()) {
                break;
            }
            if f > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            let next = t - f / d;
            t = if d > 0.0 && next > lo && next < hi {
                next
            } else {
                0.5 * (lo + hi)
            };
        }
        t
    }
}

/// How many times a piece of [`FilletLaw::along_arc_length`]'s law may be halved.
const MAX_HALVINGS: u32 = 10;

/// The share of the radius a piece of [`FilletLaw::along_arc_length`]'s law is held to.
const LAW_FIT: f64 = 1.0e-12;

impl FilletLaw {
    /// Not upstream (T-5031): this law, read along the arc length of `curve` over the edge
    /// interval `interval` (the law running from its end when `reverse`), as a B-spline law
    /// of the edge's own parameter; `None` where the curve's parameter already runs with its
    /// length ([`ArcLengthMap::for_edge`]), for the base law, for a law that keeps its
    /// parameter ([`FilletLaw::keeps_parameter`]), and (for now) for a law with
    /// corners ([`FilletLaw::corner_parameters`]), which keeps the edge's parameter: a
    /// law-cornered round's pieces carry each side's law on past its corner as that side's end
    /// span, and the end piece of this fitted law, a short quintic, does not continue as the
    /// side's own law does.
    ///
    /// The law read at the edge parameter `t` is this law's at `u(t)`, the parameter that
    /// runs with the arc length ([`ArcLengthMap`]). As a function of the share `T` of the
    /// interval (from the law's start) it is a piecewise quintic: on each piece between the
    /// map's nodes (the curve's knots among them), the Hermite quintic of its value and first
    /// two derivatives at the piece's ends (each from inside the piece), a piece halved until it
    /// is within `1e-12` of the radius of the law at three points inside it (`None`, the law
    /// left on the edge's parameter, where a piece is not after [`MAX_HALVINGS`]). The pieces join
    /// with the law's value and slope, so this law has no corners. Its edge
    /// map is `[0, 1]`, and its curve runs on past the edge's ends, `run_on` of the interval
    /// at each, as the law continued along the curve's own continuation (the trace's run-on
    /// reads it there); further out it continues as its end pieces' polynomials, as any
    /// B-spline law does, or straight on ([`super::PastFit`]).
    ///
    /// # Errors
    ///
    /// [`crate::SolidError::Unported`] and cancellations from the curve's evaluation; those
    /// of the law's evaluation and of the law curve's construction.
    pub fn along_arc_length(
        &self,
        k: &Kernel,
        curve: &Curve,
        interval: &Extent1d,
        reverse: bool,
        run_on: f64,
    ) -> Result<Option<Self>> {
        if self.keeps_parameter || matches!(self.kind, FilletLawKind::Base) {
            return Ok(None);
        }
        // a law with corners keeps the edge's parameter: a law-cornered round's pieces carry
        // each side's law on past its corner as the side's end span, which a piece of the
        // fitted law (a short quintic) does not continue as the side's own law does
        if !self.corner_parameters(interval, reverse)?.is_empty() {
            return Ok(None);
        }
        let Some(map) = ArcLengthMap::for_edge(k, curve, interval, run_on)? else {
            return Ok(None);
        };
        let closed = curve.is_closed(k, interval, CLOSED_GAP)?;
        let (t0, t1) = (interval.min(), interval.max());
        let length = t1 - t0;
        let sign = if reverse { -1.0 } else { 1.0 };
        let t_of = |share: f64| {
            if reverse {
                t1 - share * length
            } else {
                t0 + share * length
            }
        };
        let share_of = |t: f64| {
            if reverse {
                (t1 - t) / length
            } else {
                (t - t0) / length
            }
        };
        // the pieces' ends: the map's nodes
        let mut cuts: Vec<f64> = map.node_parameters().map(share_of).collect();
        // the law over the edge and as far past its ends as the map follows the curve
        let (lo, hi) = {
            let ends = [share_of(map.first.t), share_of(map.last.t)];
            (
                ends[0].min(ends[1]).max(-run_on),
                ends[0].max(ends[1]).min(1.0 + run_on),
            )
        };
        cuts.extend([lo, 0.0, 1.0, hi]);
        cuts.retain(|x| x.is_finite() && (lo..=hi).contains(x));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() <= 1.0e-13);
        let mut law = self.clone();
        // the law's value and derivatives by T at the share T, from the left of T or its right
        let mut at = |share: f64, from_left: bool| -> Result<Node> {
            let t = t_of(share);
            let t_side = if reverse { !from_left } else { from_left };
            let [u, du, ddu] = map.values_side(t, t_side);
            // (the law's flag, as the curve's, picks the span above a knot when set)
            let [r, ru, ruu] = law.evaluate_side(u, interval, reverse, !from_left)?;
            let (rt, rtt) = (ru * du, ruu * du * du + ru * ddu);
            let slopes = Slopes {
                ds: rt * sign * length,
                dds: rtt * length * length,
            };
            Ok(Node {
                t: share,
                s: r,
                left: slopes,
                right: slopes,
            })
        };
        let mut pieces: Vec<[f64; 6]> = Vec::new();
        let mut knots: Vec<f64> = Vec::new();
        // (the radius at a joint, one value for the pieces on both sides of it: read from each
        // side it differs by the rounding of the edge's parameter, which would turn the law)
        let mut joint: Option<f64> = None;
        for pair in cuts.windows(2) {
            let [a, b] = *pair else {
                continue;
            };
            let mut start = at(a, false)?;
            start.s = joint.unwrap_or(start.s);
            let end = at(b, true)?;
            joint = Some(end.s);
            if !fit_piece(&mut at, start, end, 0, &mut pieces, &mut knots)? {
                return Ok(None);
            }
        }
        let (Some(&first), Some(&last)) = (cuts.first(), cuts.last()) else {
            return Ok(None);
        };
        // Further out the end pieces' polynomials go on. Such a piece can be a few millionths of
        // the edge long, and continued by a share of the edge its quintic is only its own rounding,
        // enlarged: one from 0.473 to 0.245 came to -5e13 (solidcraft#38863). Told so
        // ([`super::PastFit::straight`]), a straight piece one edge long at each end goes on with the law's
        // value and slope there instead.
        let (start, end) = (at(first, false)?, at(last, true)?);
        let straight =
            |from: f64, slope: f64| [0.0, 0.2, 0.4, 0.6, 0.8, 1.0].map(|x| from + slope * x);
        let mut unique = vec![first];
        unique.extend(knots.iter().copied());
        if self.past_fit.straight {
            pieces.insert(0, straight(start.s - start.right.ds, start.right.ds));
            pieces.push(straight(end.s, end.left.ds));
            unique.insert(0, first - 1.0);
            unique.push(last + 1.0);
        } else {
            // one edge length out: the end piece's polynomial against the straight line
            let off = |piece: &[f64; 6], x: f64, line: f64, r: f64| {
                let gone = (continued(piece, x) - line).abs();
                gone.is_nan() || gone > RAN_AWAY * r.abs()
            };
            let ends = (
                pieces.first(),
                pieces.last(),
                unique.get(1),
                knots.iter().rev().nth(1),
            );
            if let (Some(a), Some(b), Some(&second), before) = ends {
                let before = before.copied().unwrap_or(first);
                if off(
                    a,
                    -1.0 / (second - first),
                    start.s - start.right.ds,
                    start.s,
                ) || off(b, 1.0 + 1.0 / (last - before), end.s + end.left.ds, end.s)
                {
                    self.past_fit.ran_away.store(true, Ordering::Relaxed);
                }
            }
        }
        let last_value = pieces.last().map_or(end.s, |piece| piece[5]);
        // one B-spline of degree 5: each piece's Bezier points, the joints shared
        let mut cps = Vec::new();
        for piece in &pieces {
            for &x in piece.iter().take(5) {
                cps.push(Point3::new(x, 0.0, 0.0));
            }
        }
        cps.push(Point3::new(last_value, 0.0, 0.0));
        let mut mults = vec![5; unique.len()];
        if let Some(m) = mults.first_mut() {
            *m = 6;
        }
        if let Some(m) = mults.last_mut() {
            *m = 6;
        }
        let law_curve = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 5,
            control_points: &cps,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots: &unique,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })?;
        Ok(Some(Self {
            kind: FilletLawKind::BSpline {
                law_curve,
                extended_law: None,
            },
            edge_map: Extent1d::from_min_max(0.0, 1.0),
            edge_arc_length: self.edge_arc_length,
            extended: self.extended.clone(),
            section: self.section,
            measured: self.measured,
            run_on: self.run_on,
            keeps_parameter: false,
            short_proof: self.short_proof,
            proof_work: self.proof_work.clone(),
            divides_at_rounding: self.divides_at_rounding || map.curvature_jumps || closed,
            rounding_let_by: self.rounding_let_by.clone(),
            past_fit: self.past_fit.clone(),
        }))
    }
}

/// The share of the radius by which an end piece's polynomial may be off the straight line one edge
/// length out before the law counts as run away ([`super::PastFit::ran_away`]).
const RAN_AWAY: f64 = 0.01;

/// The quintic with the Bezier points `piece` over `[0, 1]`, at `x`, inside or not.
fn continued(piece: &[f64; 6], x: f64) -> f64 {
    let mut points = *piece;
    for left in (1..points.len()).rev() {
        for i in 0..left {
            let (Some(&a), Some(&b)) = (points.get(i), points.get(i + 1)) else {
                return f64::NAN;
            };
            if let Some(p) = points.get_mut(i) {
                *p = a + (b - a) * x;
            }
        }
    }
    points[0]
}

/// The law between `start` and `end` (value `s` and slopes by the share): its quintic
/// Hermite's Bezier points pushed to `pieces` and `end`'s share to `knots`, or the piece
/// halved where the quintic is more than [`LAW_FIT`] of the radius off the law inside it;
/// `false` (nothing to push for the law) where a piece is still off after [`MAX_HALVINGS`].
fn fit_piece(
    at: &mut dyn FnMut(f64, bool) -> Result<Node>,
    start: Node,
    end: Node,
    halvings: u32,
    pieces: &mut Vec<[f64; 6]>,
    knots: &mut Vec<f64>,
) -> Result<bool> {
    let h = end.t - start.t;
    let tol = LAW_FIT * (1.0 + start.s.abs() + end.s.abs());
    let mut worst: f64 = 0.0;
    for x in [0.25, 0.5, 0.75] {
        let share = start.t + x * h;
        let (fitted, _, _) = hermite(start, end, share);
        worst = worst.max((fitted - at(share, false)?.s).abs());
    }
    // (a NaN is not within it either)
    if worst.is_nan() || worst > tol {
        if halvings >= MAX_HALVINGS {
            // not held after the last halving: no law is made
            return Ok(false);
        }
        let mid = start.t + 0.5 * h;
        let (left, mut right) = (at(mid, true)?, at(mid, false)?);
        right.s = left.s;
        if !fit_piece(at, start, left, halvings + 1, pieces, knots)? {
            return Ok(false);
        }
        return fit_piece(at, right, end, halvings + 1, pieces, knots);
    }
    let (p0, m0, a0) = (start.s, start.right.ds * h, start.right.dds * h * h);
    let (p1, m1, a1) = (end.s, end.left.ds * h, end.left.dds * h * h);
    pieces.push([
        p0,
        p0 + m0 / 5.0,
        p0 + 2.0 * m0 / 5.0 + a0 / 20.0,
        p1 - 2.0 * m1 / 5.0 + a1 / 20.0,
        p1 - m1 / 5.0,
        p1,
    ]);
    knots.push(end.t);
    Ok(true)
}

/// How many times [`refine`] may halve a piece of the table.
const MAX_REFINE: u32 = 12;

/// The share of the arc length a piece of the table is held to ([`refine`]).
const TABLE_FIT: f64 = 1.0e-12;

/// The table's piece from `a` to `b` (`a.s` set): the nodes after `a` up to `b`, their `s`
/// set, the piece halved until on each part the Gauss-Legendre length agrees with its halves'
/// sum, the quintic Hermite interpolant meets the length at a quarter, the middle and three
/// quarters, all to [`TABLE_FIT`],
/// and its slope is positive at seven points inside (so the map is increasing); `None` where
/// that takes more than `halvings` halvings or the curve has no speed at a middle (a curve whose
/// weights vary wildly, whose map then is not made).
fn refine(source: &Source<'_>, a: Node, b: Node, halvings: u32) -> Result<Option<Vec<Node>>> {
    let m = 0.5 * (a.t + b.t);
    let (Some(whole), Some(left), Some(right)) = (
        source.length(a.t, b.t)?,
        source.length(a.t, m)?,
        source.length(m, b.t)?,
    ) else {
        return Ok(None);
    };
    let Some(mut mid) = source.node(m)? else {
        return Ok(None);
    };
    mid.s = a.s + left;
    let mut end = b;
    end.s = a.s + left + right;
    let tol = TABLE_FIT * (1.0 + a.s.abs() + whole.abs());
    let (at_mid, _, _) = hermite(a, end, m);
    let increasing = (1..8).all(|i| {
        let (_, ds, _) = hermite(a, end, a.t + (b.t - a.t) * f64::from(i) / 8.0);
        ds > 0.0
    });
    // the interpolant against the length at a quarter and three quarters too
    let mut quarters = true;
    for (x, from, base) in [(0.25, a.t, a.s), (0.75, m, mid.s)] {
        let q = a.t + (b.t - a.t) * x;
        let Some(part) = source.length(from, q)? else {
            return Ok(None);
        };
        let (fitted, _, _) = hermite(a, end, q);
        quarters &= (fitted - (base + part)).abs() <= tol;
    }
    let holds = quarters && (whole - left - right).abs() <= tol && (at_mid - mid.s).abs() <= tol;
    if holds && increasing && left > 0.0 && right > 0.0 {
        return Ok(Some(vec![end]));
    }
    if halvings == 0 {
        return Ok(None);
    }
    let Some(mut first) = refine(source, a, mid, halvings - 1)? else {
        return Ok(None);
    };
    // (the second half starts where the first half's own lengths end, not at this piece's
    // coarser `left`)
    if let Some(end_of_first) = first.last() {
        mid.s = end_of_first.s;
    }
    let Some(second) = refine(source, mid, b, halvings - 1)? else {
        return Ok(None);
    };
    first.extend(second);
    Ok(Some(first))
}

/// The quintic Hermite interpolant of `s` between two nodes, and its first two
/// derivatives, at `t`.
fn hermite(n0: Node, n1: Node, t: f64) -> (f64, f64, f64) {
    let h = n1.t - n0.t;
    let x = (t - n0.t) / h;
    let (x2, x3) = (x * x, x * x * x);
    let (x4, x5) = (x3 * x, x3 * x2);
    let (p0, m0, a0) = (n0.s, n0.right.ds * h, n0.right.dds * h * h);
    let (p1, m1, a1) = (n1.s, n1.left.ds * h, n1.left.dds * h * h);
    // the basis: value, slope and curvature at 0, then at 1
    let b = [
        1.0 - 10.0 * x3 + 15.0 * x4 - 6.0 * x5,
        x - 6.0 * x3 + 8.0 * x4 - 3.0 * x5,
        0.5 * (x2 - 3.0 * x3 + 3.0 * x4 - x5),
        10.0 * x3 - 15.0 * x4 + 6.0 * x5,
        -4.0 * x3 + 7.0 * x4 - 3.0 * x5,
        0.5 * (x3 - 2.0 * x4 + x5),
    ];
    let d = [
        -30.0 * x2 + 60.0 * x3 - 30.0 * x4,
        1.0 - 18.0 * x2 + 32.0 * x3 - 15.0 * x4,
        0.5 * (2.0 * x - 9.0 * x2 + 12.0 * x3 - 5.0 * x4),
        30.0 * x2 - 60.0 * x3 + 30.0 * x4,
        -12.0 * x2 + 28.0 * x3 - 15.0 * x4,
        0.5 * (3.0 * x2 - 8.0 * x3 + 5.0 * x4),
    ];
    let dd = [
        -60.0 * x + 180.0 * x2 - 120.0 * x3,
        -36.0 * x + 96.0 * x2 - 60.0 * x3,
        0.5 * (2.0 - 18.0 * x + 36.0 * x2 - 20.0 * x3),
        60.0 * x - 180.0 * x2 + 120.0 * x3,
        -24.0 * x + 84.0 * x2 - 60.0 * x3,
        0.5 * (6.0 * x - 24.0 * x2 + 20.0 * x3),
    ];
    let c = [p0, m0, a0, p1, m1, a1];
    let dot = |w: &[f64; 6]| w.iter().zip(c).map(|(w, c)| w * c).sum::<f64>();
    (dot(&b), dot(&d) / h, dot(&dd) / (h * h))
}

#[cfg(test)]
mod tests {
    use super::super::{PastFit, ProofWork, GN_STRAIGHT_PIECES};
    use super::*;

    fn node(t: f64) -> Node {
        // s = t^5 / 5 + t: an exact quintic, reproduced exactly
        let slopes = Slopes {
            ds: t * t * t * t + 1.0,
            dds: 4.0 * t * t * t,
        };
        Node {
            t,
            s: t * t * t * t * t / 5.0 + t,
            left: slopes,
            right: slopes,
        }
    }

    #[test]
    fn hermite_reproduces_a_quintic_and_its_derivatives() {
        let (n0, n1) = (node(0.3), node(1.1));
        for i in 0..=10 {
            let t = 0.3 + 0.08 * f64::from(i);
            let (s, ds, dds) = hermite(n0, n1, t);
            let e = node(t);
            assert!((s - e.s).abs() < 1e-14, "{t}: {s} {}", e.s);
            assert!((ds - e.left.ds).abs() < 1e-13, "{t}: {ds} {}", e.left.ds);
            assert!(
                (dds - e.left.dds).abs() < 1e-12,
                "{t}: {dds} {}",
                e.left.dds
            );
        }
    }

    /// On a half circle of radius 5 (a rational curve), `u` runs with the angle: the share of
    /// the interval `u` has come is the share of the half turn, on the arc and a quarter of
    /// its interval past each end, and `u'` and `u''` are the map's own slopes.
    #[test]
    fn a_half_circle_maps_to_its_angle() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::vector3d::Point3;
        use std::f64::consts::PI;
        let k = Kernel::default();
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, 6.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            reference: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            start: -PI / 2.0,
            end: PI / 2.0,
        };
        let ellipse = Ellipse::arc(&k, &arc).unwrap();
        let mut base = ellipse.base().clone();
        base.set_out_of_bounds_enabled(true);
        let curve = Curve::from(ellipse);
        let ivl = curve.natural_interval();
        let map = ArcLengthMap::for_edge(&k, &curve, &ivl, 1.0)
            .unwrap()
            .unwrap();
        let (t0, t1) = (ivl.min(), ivl.max());
        // the curve continued past its ends as its end spans
        let angle = |t: f64| {
            let p = base.evaluate_point(t).unwrap();
            crate::math::det::atan2(p.y, p.x)
        };
        let mut worst: (f64, f64) = (0.0, 0.0);
        for i in 0..=60 {
            let t = t0 + (t1 - t0) * (-0.25 + 1.5 * f64::from(i) / 60.0);
            let share = (map.map(t) - t0) / (t1 - t0);
            let want = (angle(t) + PI / 2.0) / PI;
            if (share - want).abs() > worst.0 {
                worst = ((share - want).abs(), t);
            }
            let h = 1e-5 * (t1 - t0);
            // (finite differences only off the knots, where u'' has two values)
            if [t0, 0.5 * (t0 + t1), t1]
                .iter()
                .any(|&knot| (t - knot).abs() < 2.0 * h)
            {
                continue;
            }
            let [_, du, ddu] = map.values(t);
            let fd = (map.map(t + h) - map.map(t - h)) / (2.0 * h);
            let fdd = (map.map(t + h) - 2.0 * map.map(t) + map.map(t - h)) / (h * h);
            assert!((du - fd).abs() < 1e-7 * (1.0 + du.abs()), "{t}: {du} {fd}");
            assert!(
                (ddu - fdd).abs() < 1e-3 * (1.0 + ddu.abs()),
                "{t}: {ddu} {fdd}"
            );
        }
        assert!(worst.0 < 1e-11, "{worst:?} on [{t0}, {t1}]");
        assert!((map.map(t0) - t0).abs() < 1e-14 && (map.map(t1) - t1).abs() < 1e-12);
    }

    /// A linear law from 1 to 2 along the same half circle, both ways round, read as the
    /// solver reads it: at each point the radius is 1 plus the share of the half turn come
    /// from the law's start, its slope by the parameter that share's, to `1e-11`.
    #[test]
    fn a_linear_law_runs_with_the_angle_of_a_half_circle() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use std::f64::consts::PI;
        let k = Kernel::default();
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, 6.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            reference: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            start: -PI / 2.0,
            end: PI / 2.0,
        };
        let ellipse = Ellipse::arc(&k, &arc).unwrap();
        let mut base = ellipse.base().clone();
        base.set_out_of_bounds_enabled(true);
        let curve = Curve::from(ellipse);
        let ivl = curve.natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        // the curve continued past its ends as its end spans
        let angle = |t: f64| {
            let p = base.evaluate_point(t).unwrap();
            crate::math::det::atan2(p.y, p.x)
        };
        for reverse in [false, true] {
            let law = FilletLaw::linear(1.0, 2.0, None);
            // (run on a quarter of the interval past each end: the law continues along the
            // circle)
            let mut along = law
                .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                .unwrap()
                .unwrap();
            assert_eq!(
                along.corner_parameters(&ivl, reverse).unwrap(),
                Vec::<f64>::new()
            );
            let FilletLawKind::BSpline { law_curve, .. } = &along.kind else {
                panic!("a B-spline law")
            };
            // no piece halved: each of the map's pieces is one quintic of the law
            let (knots, _) = law_curve.knots(None).unwrap();
            assert!(knots.len() <= 4 * 32 + 1, "{}", knots.len());
            for i in -10..=50 {
                let t = t0 + (t1 - t0) * f64::from(i) / 40.0;
                let share = (angle(t) + PI / 2.0) / PI;
                // (past the ends: on round the circle)
                let share = if i < 0 && share > 0.5 {
                    share - 2.0
                } else {
                    share
                };
                let share = if i > 40 && share < 0.5 {
                    share + 2.0
                } else {
                    share
                };
                let share = if reverse { 1.0 - share } else { share };
                let [r, dr, _] = along.evaluate(t, &ivl, reverse).unwrap();
                assert!(
                    (r - (1.0 + share)).abs() < 1e-11,
                    "{reverse} {t}: {r} {share}"
                );
                if i == -10 || i == 50 {
                    continue;
                }
                let h = 1e-6;
                let fd = ((angle(t + h) - angle(t - h)) / (2.0 * h)) / PI;
                let fd = if reverse { -fd } else { fd };
                assert!(
                    (dr - fd).abs() < 1e-6 * (1.0 + fd.abs()),
                    "{reverse} {t}: {dr} {fd}"
                );
            }
        }
    }

    /// Past the curve's continuation the law of the same half circle goes on straight, however
    /// short the last piece of the fit is (solidcraft#38863): an even radius stays what it is up to
    /// three edge lengths past both ends, and one rising from 1 to 2 rises at the rate it has there.
    #[test]
    fn a_law_goes_on_straight_past_its_run_on() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use std::f64::consts::PI;
        let k = Kernel::default();
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, 6.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            reference: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            start: -PI / 2.0,
            end: PI / 2.0,
        };
        let curve = Curve::from(Ellipse::arc(&k, &arc).unwrap());
        let ivl = curve.natural_interval();
        let (t0, length) = (ivl.min(), ivl.length());
        for run_on in [0.5, 0.500_003, 0.1] {
            for reverse in [false, true] {
                let law = |r0: f64, r1: f64| {
                    let law = FilletLaw::linear(r0, r1, None).with_past_fit(&PastFit::straight());
                    law.along_arc_length(&k, &curve, &ivl, reverse, run_on)
                        .unwrap()
                        .unwrap()
                };
                let (mut even, mut rising) = (law(0.3, 0.3), law(1.0, 2.0));
                for (end, way) in [(0.0, -1.0), (1.0, 1.0)] {
                    let at = |out: f64| t0 + length * (end + way * (run_on + out));
                    let [r0, dr, _] = rising.evaluate(at(1e-3), &ivl, reverse).unwrap();
                    for out in [0.01, 0.1, 0.7, 1.5, 3.0] {
                        let [r, _, _] = even.evaluate(at(out), &ivl, reverse).unwrap();
                        assert!((r - 0.3).abs() < 1e-9, "{run_on} {reverse} {out}: {r}");
                        let [r, _, _] = rising.evaluate(at(out), &ivl, reverse).unwrap();
                        let want = r0 + dr * (at(out) - at(1e-3));
                        assert!(
                            (r - want).abs() < 1e-7,
                            "{run_on} {reverse} {out}: {r} {want}"
                        );
                    }
                }
            }
        }
    }

    /// A law that goes on straight proves its round the short way, with [`GN_STRAIGHT_PIECES`] for
    /// every law of the fillet together, so a fillet refused either way does not take minutes; one
    /// that goes on as its fit does is proved as before (solidcraft#38863).
    #[test]
    fn a_round_going_on_straight_has_one_limit_on_its_proofs() {
        let work = ProofWork::default();
        let law = |past: &PastFit| {
            FilletLaw::linear(1.0, 2.0, None)
                .with_proof_work(&work)
                .with_past_fit(past)
        };
        assert!(!law(&PastFit::default()).proves_shortly());
        let (one, other) = (law(&PastFit::straight()), law(&PastFit::straight()));
        assert!(one.proves_shortly() && other.proves_shortly());
        assert_eq!(one.proof_pieces_left(), GN_STRAIGHT_PIECES);
        one.count_proof_pieces(GN_STRAIGHT_PIECES - 10);
        assert_eq!(other.proof_pieces_left(), 10);
        other.count_proof_pieces(11);
        assert_eq!(one.proof_pieces_left(), 0);
        // refused for its proofs alone while none of its laws' rounds is proved
        let past = PastFit::straight();
        let (one, other) = (law(&past), law(&past));
        assert!(!past.only_unproved());
        one.note_proof(false);
        assert!(past.only_unproved());
        other.note_proof(true);
        assert!(!past.only_unproved());
    }

    /// A straight edge as a rational line whose weights are 0.001 and 1: its point is
    /// `x(t) = t / (0.001 (1 - t) + t)` along it, so the share of its length `x(t)` has come
    /// is that, rising from 0 to 1. The map, where it is made, follows it to `1e-9` and never
    /// runs backward; a linear law along the edge then reads 1 + x(t), never below 1.
    #[test]
    fn a_rational_line_of_uneven_weights_maps_forward_or_not_at_all() {
        let k = Kernel::default();
        let line = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &[Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[0.001, 1.0]),
            trim: None,
        })
        .unwrap();
        let curve = Curve::from(line);
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let x = |t: f64| t / (0.001 * (1.0 - t) + t);
        if let Some(map) = ArcLengthMap::for_edge(&k, &curve, &ivl, 0.5).unwrap() {
            let mut last = f64::NEG_INFINITY;
            for i in 0..=400 {
                let t = f64::from(i) / 400.0;
                let u = map.map(t);
                assert!(u >= last, "{t}: {u} after {last}");
                assert!((u - x(t)).abs() < 1e-9, "{t}: {u} vs {}", x(t));
                last = u;
            }
        }
        let law = FilletLaw::linear(1.0, 2.0, None);
        if let Some(mut along) = law.along_arc_length(&k, &curve, &ivl, false, 0.5).unwrap() {
            for i in 0..=400 {
                let t = f64::from(i) / 400.0;
                let [r, _, _] = along.evaluate(t, &ivl, false).unwrap();
                assert!((r - (1.0 + x(t))).abs() < 1e-9, "{t}: {r}");
            }
        }
    }

    #[test]
    fn inverse_undoes_the_map() {
        let nodes: Vec<Node> = (0..=8).map(|i| node(-0.5 + 0.25 * f64::from(i))).collect();
        let map = ArcLengthMap {
            interval: Extent1d::from_min_max(0.0, 1.0),
            first: nodes[0],
            last: nodes[8],
            s0: node(0.0).s,
            scale: 1.0 / (node(1.0).s - node(0.0).s),
            curvature_jumps: false,
            nodes,
        };
        assert!(map.map(0.0).abs() < 1e-15 && (map.map(1.0) - 1.0).abs() < 1e-15);
        for t in [-0.7, -0.5, -0.1, 0.0, 0.2, 0.5, 0.77, 1.0, 1.5, 1.9] {
            let back = map.inverse(map.map(t));
            assert!((back - t).abs() < 1e-12, "{t}: {back}");
        }
    }

    /// (#39682) A law along a whole circle, or along a spline whose curvature jumps, keeps the
    /// fork's limit for a corner; one along half the circle, or along the same spline without the
    /// jump, allows the rounding of its short pieces. The spline is two cubic pieces on
    /// `[0, 1, 2]` with the control points of `y = x^3`'s graph over `[-1, 1]`: at `x = 0` both
    /// sides have the curvature vector 0. Raising the second piece's third point by 0.1 gives
    /// that side the second derivative `6 * 0.1`, and leaves the point and the slope there.
    #[test]
    fn a_closed_edge_and_one_whose_curvature_jumps_keep_the_forks_limit() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use std::f64::consts::PI;
        let k = Kernel::default();
        let divides = |curve: &Curve, ivl: Extent1d| {
            let law = FilletLaw::linear(1.0, 2.0, None);
            let fitted = law.along_arc_length(&k, curve, &ivl, false, 0.5).unwrap();
            fitted.unwrap().divides_at_rounding
        };
        let arc = |end: f64| {
            let arc = ArcDefinition {
                centre: Point3::new(0.0, 0.0, 6.0),
                axis: Vec3::new(0.0, 0.0, 1.0),
                reference: Vec3::new(1.0, 0.0, 0.0),
                radius: 5.0,
                start: 0.0,
                end,
            };
            Curve::from(Ellipse::arc(&k, &arc).unwrap())
        };
        for (end, want) in [(PI, false), (2.0 * PI, true)] {
            let circle = arc(end);
            assert_eq!(divides(&circle, circle.natural_interval()), want, "{end}");
        }
        let third = 1.0 / 3.0;
        for (raised, want) in [(0.0, false), (0.1, true)] {
            let points = [
                (-1.0, -1.0),
                (-2.0 * third, 0.0),
                (-third, 0.0),
                (0.0, 0.0),
                (third, 0.0),
                (2.0 * third, raised),
                (1.0, 1.0),
            ];
            let points = points.map(|(x, y)| CPoint::new(x, y, 0.0, NOW)).to_vec();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
            let nurb = NurbCurve::new(points, 3, knots).unwrap();
            let spline = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
            assert_eq!(
                divides(&spline, Extent1d::from_min_max(0.0, 2.0)),
                want,
                "{raised}"
            );
        }
    }
}
