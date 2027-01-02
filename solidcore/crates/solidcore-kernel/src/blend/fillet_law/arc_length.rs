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

/// How far inside a piece, as a share of the edge, its second derivative at a joint is read: far
/// above the rounding of a joint's parameter (about 1e-16), and near enough that a smooth law's
/// second derivative is the joint's to about as many digits.
const INSIDE_JOINT: f64 = 1.0e-12;

/// The share of the radius a piece of [`FilletLaw::along_arc_length`]'s law is held to.
const LAW_FIT: f64 = 1.0e-12;

/// How near an end of its edge, as a share of it, a knot of the radius law is at that end, and no
/// place to divide the round: a strip that short is no face. As near as a trace's station is on a
/// corner of the law.
const KNOT_AT_END: f64 = 1.0e-9;

impl FilletLaw {
    /// Not upstream (T-5031): this law, read along the arc length of `curve` over the edge
    /// interval `interval` (the law running from its end when `reverse`), as a B-spline law
    /// of the edge's own parameter; `None` where the curve's parameter already runs with its
    /// length ([`ArcLengthMap::for_edge`]), for the base law, for a law that keeps its
    /// parameter ([`FilletLaw::keeps_parameter`]), and (for now) for a law with
    /// corners ([`FilletLaw::own_corner_parameters`]), which keeps the edge's parameter: a
    /// law-cornered round's pieces carry each side's law on past its corner as that side's end
    /// span, and the end piece of this fitted law, a short quintic, does not continue as the
    /// side's own law does.
    ///
    /// The law read at the edge parameter `t` is this law's at `u(t)`, the parameter that
    /// runs with the arc length ([`ArcLengthMap`]). As a function of the share `T` of the
    /// interval (from the law's start) it is a piecewise quintic: on each piece between the
    /// map's nodes (also the preimages of the radius law's knots on an open edge), the Hermite
    /// quintic of its value and first two derivatives at the piece's ends (each from inside the
    /// piece),
    /// a piece halved until it is within `1e-12` of the radius of the law at three points
    /// inside it (`None`, the law
    /// left on the edge's parameter, where a piece is not after [`MAX_HALVINGS`]). The pieces join
    /// with the law's value and slope ([`FilletLaw::joins_smoothly`]). Closed edges still retain
    /// their split construction, and so do requested strips ([`FilletLaw::divides_at_rounding`]),
    /// which meet at the radius law's own knots where it has some ([`FilletLaw::divided_at`]).
    /// The law is read so whether or not strips are requested.
    ///
    /// On a closed edge the pieces first keep to the map's nodes. Halving finds a joint of the
    /// law only where its second derivative by the share jumps by little: on a circle it gives up
    /// from some 15 to 35 on, and a radius going from 2 to 4 and back can jump by 60. The law is
    /// then fitted with its knots among the pieces' ends, as on an open edge, and the round is
    /// built as one face first, as it was with the law left on the edge's parameter.
    /// Its edge
    /// map is `[0, 1]`, and its curve runs on past the edge's ends, `run_on` of the interval
    /// at each, as the law continued along the curve's own continuation (the trace's run-on
    /// reads it there); further out it continues as its end pieces' polynomials, as any
    /// B-spline law does.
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
        if !self.own_corner_parameters(interval, reverse)?.is_empty() {
            return Ok(None);
        }
        let Some(map) = ArcLengthMap::for_edge(k, curve, interval, run_on)? else {
            return Ok(None);
        };
        let closed = curve.is_closed(k, interval, CLOSED_GAP)?;
        if let Some(law) = self.fitted_along(&map, interval, reverse, run_on, closed, !closed)? {
            return Ok(Some(law));
        }
        if closed {
            return self.fitted_along(&map, interval, reverse, run_on, closed, true);
        }
        Ok(None)
    }

    /// [`Self::along_arc_length`]'s law from the map of its edge, `closed` or not. `at_knots`:
    /// the law's own knots are ends of pieces too. `None` where a piece is not held.
    fn fitted_along(
        &self,
        map: &ArcLengthMap,
        interval: &Extent1d,
        reverse: bool,
        run_on: f64,
        closed: bool,
        at_knots: bool,
    ) -> Result<Option<Self>> {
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
        // the pieces' ends: the map's nodes, each with its own parameter. A share turned back into
        // a parameter can round to the other side of the node, and the second derivative read
        // there is the next piece's where the curve is only C1: no quintic then fits the piece.
        let mut cuts: Vec<(f64, Option<f64>)> = map
            .node_parameters()
            .map(|t| (share_of(t), Some(t)))
            .collect();
        // the law over the edge and as far past its ends as the map follows the curve
        let (lo, hi) = {
            let ends = [share_of(map.first.t), share_of(map.last.t)];
            (
                ends[0].min(ends[1]).max(-run_on),
                ends[0].max(ends[1]).min(1.0 + run_on),
            )
        };
        cuts.extend([lo, 0.0, 1.0, hi].map(|x| (x, None)));
        cuts.retain(|(x, _)| x.is_finite() && (lo..=hi).contains(x));
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        cuts.dedup_by(|next, kept| {
            let same = (next.0 - kept.0).abs() <= 1.0e-13;
            if same {
                kept.1 = kept.1.or(next.1);
            }
            same
        });
        // A smooth input law can be only C1: its second derivative jumps at a knot.
        // A quintic straddling that jump need not pass fit_piece after MAX_HALVINGS.
        // Returning None then keeps the original *parameter* law in set_law_arc_length:
        // on a rational arc even a successful round would have the wrong radii.
        // On an open edge fit each side separately rather than halving across that jump until
        // the fit gives up, in strips as well as whole: a round tried again in strips must have
        // the radii it was first tried with. A closed rim retains its adaptive pieces where they
        // hold: their joints also place the round's checked strips, not just its radius
        // approximation. Moving those joints can leave a law-corner piece without a face after
        // trimming. Only where strips are requested at joints of the law that jump by rounding,
        // since its strips meet there, or where the adaptive pieces gave up (`at_knots`), does a
        // closed rim take the law's joints too.
        // Keep the exact law knot for its one-sided endpoint evaluations:
        // mapping its preimage back can round to the other side of the knot.
        let mut boundaries: Vec<_> = cuts.into_iter().map(|(at, t)| (at, t, None)).collect();
        let joints = if !at_knots && self.divides_at_rounding {
            self.corners_where(interval, reverse, true, |_| true)?
        } else {
            Vec::new()
        };
        if let FilletLawKind::BSpline { law_curve, .. } = &self.kind {
            let (knots, _) = law_curve.knots(None)?;
            let natural = law_curve.natural_interval();
            for knot in knots {
                let own = at_knots || joints.iter().any(|&(_, joint)| joint == knot);
                if !own || knot <= natural.min() || knot >= natural.max() {
                    continue;
                }
                let share = (knot - self.edge_map.min()) / self.edge_map.length();
                let at = share_of(map.inverse(t_of(share)));
                if at.is_finite() && (lo..=hi).contains(&at) {
                    boundaries.push((at, None, Some(knot)));
                }
            }
        }
        boundaries.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Keep the existing distinct-cut threshold, preferring the law's exact endpoint
        // sample where its preimage rounds onto a map node. Do not create a tiny span
        // between two representations of that same boundary.
        boundaries.dedup_by(|next, kept| {
            if (next.0 - kept.0).abs() > 1.0e-13 {
                return false;
            }
            let node = kept.1.or(next.1);
            if next.2.is_some() {
                *kept = *next;
            }
            kept.1 = node;
            true
        });
        let cuts: Vec<f64> = boundaries.iter().map(|&(at, _, _)| at).collect();
        let nodes: Vec<_> = boundaries
            .iter()
            .filter_map(|&(at, t, _)| t.map(|t| (at, t)))
            .collect();
        let law_knots: Vec<_> = boundaries
            .into_iter()
            .filter_map(|(at, _, knot)| knot.map(|knot| (at, knot)))
            .collect();
        // (a knot in the run-on or at an end divides nothing: it lies on another edge of the
        // chain, or where two of them meet)
        let divided_at = law_knots
            .iter()
            .map(|&(at, _)| at)
            .filter(|at| (KNOT_AT_END..=1.0 - KNOT_AT_END).contains(at))
            .collect();
        let mut law = self.clone();
        // the law's value and derivatives by T at the share T, from the left of T or its right
        let mut read = |share: f64, from_left: bool| -> Result<Node> {
            let node = stored_at(&nodes, share).filter(|_| !self.joints_read_apart);
            let t = node.map_or_else(|| t_of(share), |&(_, t)| t);
            let t_side = if reverse { !from_left } else { from_left };
            let [u, du, ddu] = map.values_side(t, t_side);
            // (the law's flag, as the curve's, picks the span above a knot when set)
            let knot = stored_at(&law_knots, share);
            let [r, ru, ruu] = match (&self.kind, knot) {
                (FilletLawKind::BSpline { law_curve, .. }, Some(&(_, knot))) => super::law_values(
                    law_curve,
                    knot,
                    length / self.edge_map.length(),
                    reverse,
                    !from_left,
                )?,
                _ => law.evaluate_side(u, interval, reverse, !from_left)?,
            };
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
        // The second derivative is read a hair inside the piece it is for. At a joint of the map or
        // the law, or at an end of the edge, it jumps, and the parameter of any of them can round to
        // the far side: the piece would be given its neighbour's, and no quintic then fits it. The
        // radius and its slope go on over them, and are read there.
        let mut at = |share: f64, from_left: bool| -> Result<Node> {
            let mut node = read(share, from_left)?;
            if self.joints_read_apart {
                return Ok(node);
            }
            let inside = if from_left {
                share - INSIDE_JOINT
            } else {
                share + INSIDE_JOINT
            };
            let dds = read(inside, from_left)?.left.dds;
            node.left.dds = dds;
            node.right.dds = dds;
            Ok(node)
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
            start.s = joint.filter(|_| !self.joints_read_apart).unwrap_or(start.s);
            let end = at(b, true)?;
            joint = Some(end.s);
            if !fit_piece(&mut at, start, end, 0, &mut pieces, &mut knots)? {
                return Ok(None);
            }
        }
        let (Some(&first), Some(last)) = (cuts.first(), pieces.last()) else {
            return Ok(None);
        };
        // one B-spline of degree 5: each piece's Bezier points, the joints shared
        let mut cps = Vec::new();
        for piece in &pieces {
            for &x in piece.iter().take(5) {
                cps.push(Point3::new(x, 0.0, 0.0));
            }
        }
        cps.push(Point3::new(last[5], 0.0, 0.0));
        let mut unique = vec![first];
        unique.extend(knots.iter().copied());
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
            // A smooth law on an open edge needs no split at rounding, even where the
            // edge's curvature jumps: r_s is continuous, and r_t = r_s |C_t|.
            // Closed edges still need the split construction and its edge checks, but where the
            // law was fitted at its own knots: that round was built as one face before.
            divides_at_rounding: self.divides_at_rounding || (closed && !at_knots),
            rounding_let_by: self.rounding_let_by.clone(),
            joins_smoothly: true,
            joints_read_apart: self.joints_read_apart,
            divided_at,
        }))
    }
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

/// The entry of `stored`, ascending by share, at exactly `share`.
fn stored_at(stored: &[(f64, f64)], share: f64) -> Option<&(f64, f64)> {
    stored
        .get(stored.partition_point(|&(at, _)| at < share))
        .filter(|&&(at, _)| at == share)
}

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

    /// Edges on a part of a circle (a rational curve whose joints are only C1), with a smooth law
    /// 2, 4.2, 3 whose middle is 0.37 along: wherever the edge's ends lie, the law follows the
    /// arc. The joints' shares of such an edge often don't turn back into the joints' own
    /// parameters, and what lies past a joint is not the piece that ends there.
    #[test]
    fn a_smooth_law_holds_on_an_arc_whose_joints_round_past_themselves() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use std::f64::consts::PI;
        let k = Kernel::default();
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, 6.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            reference: Vec3::new(1.0, 0.0, 0.0),
            radius: 27.1,
            start: 0.0,
            end: 2.0 * PI,
        };
        let curve = Curve::from(Ellipse::arc(&k, &arc).unwrap());
        let whole = curve.natural_interval();
        let m = 0.37;
        let knots = [0.0, 0.0, 0.0, 0.0, m, m, m, 1.0, 1.0, 1.0, 1.0];
        let radii = [2.0, 2.0, 4.2, 4.2, 4.2, 3.0, 3.0];
        let law = FilletLaw::of_radii(3, &knots, &radii, false).unwrap();
        let (mut past, mut wrong) = (0, Vec::new());
        for i in 0..40 {
            let from = 0.003 + 0.0049 * f64::from(i);
            let to = from + 0.47 + 0.0071 * f64::from(i);
            let ivl = Extent1d::from_min_max(
                whole.min() + from * whole.length(),
                whole.min() + to * whole.length(),
            );
            let map = ArcLengthMap::for_edge(&k, &curve, &ivl, 1.0)
                .unwrap()
                .unwrap();
            let length = ivl.max() - ivl.min();
            past += map
                .node_parameters()
                .filter(|t| ivl.min() + (t - ivl.min()) / length * length != *t)
                .count();
            for reverse in [false, true] {
                let Some(mut along) = law
                    .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                    .unwrap()
                else {
                    wrong.push(format!("{from} to {to}, {reverse}: no law"));
                    continue;
                };
                for j in 1..20 {
                    let t = ivl.min() + length * f64::from(j) / 20.0;
                    let r = along.evaluate(t, &ivl, reverse).unwrap()[0];
                    let want = law.clone().evaluate(map.map(t), &ivl, reverse).unwrap()[0];
                    if (r - want).abs() > 1e-10 {
                        wrong.push(format!("{from} to {to}, {reverse}, {t}: {r}, not {want}"));
                    }
                }
            }
        }
        assert!(past > 0, "no joint rounds past itself: nothing is tested");
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
            nodes,
        };
        assert!(map.map(0.0).abs() < 1e-15 && (map.map(1.0) - 1.0).abs() < 1e-15);
        for t in [-0.7, -0.5, -0.1, 0.0, 0.2, 0.5, 0.77, 1.0, 1.5, 1.9] {
            let back = map.inverse(map.map(t));
            assert!((back - t).abs() < 1e-12, "{t}: {back}");
        }
    }

    /// The C1 law is `2 + (s - a)^2` below `a = 0.37`, `2 + 2 (s - a)^2` above it:
    /// zero slope at the join, but second derivatives 2 and 4. Degree elevation gives
    /// the cubic controls below. Its knot's preimage must be a fit boundary; without
    /// the fix the fit either gives up across the jump or has no boundary there.
    /// For `C(t) = (t, t^2, 0)`, the arc length from 0 is
    /// `S(t) = t sqrt(1 + 4 t^2)/2 + asinh(2 t)/4`, giving an independent radius oracle.
    /// Reflection, reversal and a submap preserve both that length and continuity.
    #[test]
    fn a_smooth_laws_second_derivative_jump_is_a_fit_boundary_not_a_corner() {
        let k = Kernel::default();
        let a = 0.37_f64;
        let radii = [
            2.0 + a * a,
            2.0 + a * a / 3.0,
            2.0,
            2.0,
            2.0,
            2.0 + 2.0 * (1.0 - a) * (1.0 - a) / 3.0,
            2.0 + 2.0 * (1.0 - a) * (1.0 - a),
        ];
        let knots = [0.0, 0.0, 0.0, 0.0, a, a, a, 1.0, 1.0, 1.0, 1.0];
        let length =
            |t: f64| 0.5 * t * (1.0 + 4.0 * t * t).sqrt() + 0.25 * crate::math::det::asinh(2.0 * t);
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        for sign in [-1.0, 1.0] {
            let curve = Curve::from(
                BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 2,
                    control_points: &[
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(0.5 * sign, 0.0, 0.0),
                        Point3::new(sign, 1.0, 0.0),
                    ],
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &[3, 3],
                    knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    trim: None,
                })
                .unwrap(),
            );
            let map = ArcLengthMap::for_edge(&k, &curve, &ivl, 0.5)
                .unwrap()
                .unwrap();
            for reverse in [false, true] {
                for (lo, hi) in [(0.0, 1.0), (0.2, 0.8)] {
                    let mut law = FilletLaw::of_radii(3, &knots, &radii, false).unwrap();
                    law.edge_map = Extent1d::from_min_max(lo, hi);
                    assert!(law.corner_parameters(&ivl, reverse).unwrap().is_empty());
                    let mut fitted = law
                        .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                        .unwrap()
                        .expect("a C1 law fits piece by piece");
                    let share = (a - lo) / (hi - lo);
                    let t = map.inverse(if reverse { 1.0 - share } else { share });
                    let boundary = if reverse { 1.0 - t } else { t };
                    let (knots, _) = fitted.law_curve().unwrap().knots(None).unwrap();
                    assert!(knots.contains(&boundary));
                    assert!(fitted.corner_parameters(&ivl, reverse).unwrap().is_empty());
                    assert!(fitted.rounding_let_by.any());
                    for i in 0..=40 {
                        let t = f64::from(i) / 40.0;
                        let s = length(t) / length(1.0);
                        let s = lo + (hi - lo) * if reverse { 1.0 - s } else { s };
                        let c = if s < a { 1.0 } else { 2.0 };
                        let want = 2.0 + c * (s - a) * (s - a);
                        let [got, _, _] = fitted.evaluate(t, &ivl, reverse).unwrap();
                        assert!(
                            (got - want).abs() < 1e-9,
                            "{sign} {reverse} {lo} {t}: {got} vs {want}"
                        );
                    }
                }
                let neighbor = FilletLaw::linear(2.0, 3.0, None);
                assert!(neighbor
                    .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                    .unwrap()
                    .is_some());
            }
        }
    }

    /// Part 68's arc and Catmull-Rom radius law. The radius in each span is its
    /// Hermite cubic, composed with the arc-length table's quintic. This is a
    /// polynomial of degree 15. In Bernstein form the convex hull of its difference
    /// from the fitted quintic bounds the error *everywhere*, not at three samples.
    /// All coefficient arithmetic below is rounded outwards. Subdivision tightens
    /// that enclosure without changing either polynomial or the fit tolerance.
    /// Main fails at `expect`: halving across the law's C1 knot can give up, leaving
    /// the parameter law. A successful fit must also pass the whole-span enclosure.
    #[test]
    fn a_circular_arcs_smooth_radius_fit_holds_between_its_check_points() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::certified::{product_bounds, quotient_bounds, sum_bounds};
        use std::f64::consts::PI;

        type I = (f64, f64);
        fn point(x: f64) -> I {
            (x, x)
        }
        fn add(a: I, b: I) -> I {
            (sum_bounds(a.0, b.0).0, sum_bounds(a.1, b.1).1)
        }
        fn neg(a: I) -> I {
            (-a.1, -a.0)
        }
        fn mul(a: I, b: I) -> I {
            let products = [
                product_bounds(a.0, b.0),
                product_bounds(a.0, b.1),
                product_bounds(a.1, b.0),
                product_bounds(a.1, b.1),
            ];
            (
                products.iter().map(|p| p.0).fold(f64::INFINITY, f64::min),
                products
                    .iter()
                    .map(|p| p.1)
                    .fold(f64::NEG_INFINITY, f64::max),
            )
        }
        fn divide(a: I, b: f64) -> I {
            assert!(b > 0.0);
            (quotient_bounds(a.0, b).0, quotient_bounds(a.1, b).1)
        }
        // Degrees never exceed 15: every intermediate integer is exactly representable.
        fn choose(n: usize, k: usize) -> f64 {
            let mut c = 1.0;
            for j in 0..k {
                c = c * (n - j) as f64 / (j + 1) as f64;
            }
            c
        }
        fn product(a: &[I], b: &[I]) -> Vec<I> {
            let (m, n) = (a.len() - 1, b.len() - 1);
            let mut out = vec![point(0.0); m + n + 1];
            for (i, &a) in a.iter().enumerate() {
                for (j, &b) in b.iter().enumerate() {
                    let weight = divide(point(choose(m, i) * choose(n, j)), choose(m + n, i + j));
                    out[i + j] = add(out[i + j], mul(mul(a, b), weight));
                }
            }
            out
        }
        fn split(p: &[I], t: I) -> (Vec<I>, Vec<I>) {
            let mut row = p.to_vec();
            let (mut left, mut right) = (Vec::new(), Vec::new());
            while !row.is_empty() {
                left.push(row[0]);
                right.push(*row.last().unwrap());
                row = row
                    .iter()
                    .zip(row.iter().skip(1))
                    .map(|(&a, &b)| add(mul(a, add(point(1.0), neg(t))), mul(b, t)))
                    .collect();
            }
            right.reverse();
            (left, right)
        }
        fn enclosed(p: &[I], tol: f64, depth: u32) -> bool {
            if p.iter().all(|&(lo, hi)| lo >= -tol && hi <= tol) {
                return true;
            }
            if depth == 0 {
                return false;
            }
            let (a, b) = split(p, point(0.5));
            enclosed(&a, tol, depth - 1) && enclosed(&b, tol, depth - 1)
        }
        // Quintic Hermite in Bernstein form, from exact stored table nodes.
        fn controls(a: Node, b: Node) -> Vec<I> {
            let h = add(point(b.t), neg(point(a.t)));
            let (m0, m1) = (mul(point(a.right.ds), h), mul(point(b.left.ds), h));
            let (d0, d1) = (
                mul(point(a.right.dds), mul(h, h)),
                mul(point(b.left.dds), mul(h, h)),
            );
            vec![
                point(a.s),
                add(point(a.s), divide(m0, 5.0)),
                add(
                    add(point(a.s), divide(mul(point(2.0), m0), 5.0)),
                    divide(d0, 20.0),
                ),
                add(
                    add(point(b.s), neg(divide(mul(point(2.0), m1), 5.0))),
                    divide(d1, 20.0),
                ),
                add(point(b.s), neg(divide(m1, 5.0))),
                point(b.s),
            ]
        }

        let k = Kernel::default();
        let (radius, cut) = (17.872_f64, 6.447_f64);
        let beta = crate::math::det::asin(cut / radius);
        let curve = Curve::from(
            Ellipse::arc(
                &k,
                &ArcDefinition {
                    centre: Point3::new(0.0, 0.0, 19.766),
                    axis: Vec3::new(0.0, 0.0, -1.0),
                    reference: Vec3::new(1.0, 0.0, 0.0),
                    radius,
                    start: beta,
                    end: PI - beta,
                },
            )
            .unwrap(),
        );
        let points = [
            (0.0, 1.581),
            (0.15, 1.63),
            (0.3, 1.44),
            (0.45, 2.56),
            (0.9, 1.24),
            (1.0, 1.624),
        ];
        let slopes: Vec<f64> = points
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let (a, b) = (points[i.saturating_sub(1)], points[(i + 1).min(5)]);
                (b.1 - a.1) / (b.0 - a.0)
            })
            .collect();
        let mut knots = vec![0.0; 4];
        let mut radii = vec![points[0].1];
        for (i, (a, b)) in points.iter().zip(points.iter().skip(1)).enumerate() {
            let h = b.0 - a.0;
            radii.extend([
                a.1 + slopes[i] * h / 3.0,
                b.1 - slopes[i + 1] * h / 3.0,
                b.1,
            ]);
            knots.extend(std::iter::repeat_n(b.0, if i == 4 { 4 } else { 3 }));
        }
        let law = FilletLaw::of_radii(3, &knots, &radii, false).unwrap();
        let ivl = curve.natural_interval();
        let map = ArcLengthMap::for_edge(&k, &curve, &ivl, 0.5)
            .unwrap()
            .unwrap();
        let fit = law
            .along_arc_length(&k, &curve, &ivl, false, 0.5)
            .unwrap()
            .expect("fit on each side of the smooth law's knots");
        let fitted = fit.law_curve().unwrap().canonical().unwrap();
        let mut checked = 0;
        for (i, (&a, &b)) in fitted
            .knots
            .iter()
            .zip(fitted.knots.iter().skip(1))
            .enumerate()
        {
            if a < 0.0 || b > 1.0 {
                continue;
            }
            let t0 = ivl.min() + a * ivl.length();
            let t1 = ivl.min() + b * ivl.length();
            let (&n0, &n1) = map
                .nodes
                .iter()
                .zip(map.nodes.iter().skip(1))
                .find(|(x, y)| x.t <= 0.5 * (t0 + t1) && 0.5 * (t0 + t1) <= y.t)
                .unwrap();
            assert!(t0 >= n0.t - 1e-13 && t1 <= n1.t + 1e-13);
            let h = n1.t - n0.t;
            let lo = divide(add(point(t0), neg(point(n0.t))), h);
            let hi = divide(add(point(t1), neg(point(n0.t))), h);
            let (prefix, _) = split(&controls(n0, n1), hi);
            // lo/hi, with the common positive cell width cancelled.
            let relative = divide(add(point(t0), neg(point(n0.t))), t1 - n0.t);
            let (_, restricted) = split(&prefix, relative);
            assert!(lo.0 > -1e-10 && hi.1 < 1.0 + 1e-10);
            let u: Vec<I> = restricted
                .into_iter()
                .map(|s| {
                    divide(
                        mul(add(s, neg(point(map.s0))), point(map.scale)),
                        ivl.length(),
                    )
                })
                .collect();
            let middle = (map.map(0.5 * (t0 + t1)) - ivl.min()) / ivl.length();
            let span = points
                .iter()
                .skip(1)
                .take_while(|p| p.0 < middle)
                .count()
                .min(4);
            let (start, end) = (points[span].0, points[span + 1].0);
            let u: Vec<I> = u
                .into_iter()
                .map(|x| divide(add(x, neg(point(start))), end - start))
                .collect();
            assert!(u[0].0 > -1e-9 && u.last().unwrap().1 < 1.0 + 1e-9);
            let complement: Vec<I> = u.iter().map(|&x| add(point(1.0), neg(x))).collect();
            // Subtract a common origin before composing, so coefficient cancellation
            // is governed by radius changes rather than the absolute radius.
            let origin = radii[3 * span];
            let mut rows: Vec<Vec<I>> = radii
                .iter()
                .skip(3 * span)
                .take(4)
                .map(|&r| vec![add(point(r), neg(point(origin)))])
                .collect();
            while rows.len() > 1 {
                rows = rows
                    .iter()
                    .zip(rows.iter().skip(1))
                    .map(|(a, b)| {
                        product(a, &complement)
                            .into_iter()
                            .zip(product(b, &u))
                            .map(|(a, b)| add(a, b))
                            .collect()
                    })
                    .collect();
            }
            let expected = &rows[0];
            let mut got: Vec<I> = fitted
                .control_points
                .iter()
                .skip(5 * i)
                .take(6)
                .map(|p| add(point(p.x), neg(point(origin))))
                .collect();
            while got.len() < expected.len() {
                got = product(&got, &[point(1.0), point(1.0)]);
            }
            let residual: Vec<I> = got
                .into_iter()
                .zip(expected)
                .map(|(a, &b)| add(a, neg(b)))
                .collect();
            let ends = [
                fitted.control_points[5 * i].x,
                fitted.control_points[5 * i + 5].x,
            ];
            let tolerance = LAW_FIT * (1.0 + ends[0].abs() + ends[1].abs());
            assert!(enclosed(&residual, tolerance, 8), "radius fit on {a}..{b}");
            checked += 1;
        }
        assert!(checked > 32);
    }

    /// A law along a whole circle keeps the split construction. Along an open curve a
    /// curvature jump alone creates no radius corner: `r_s` remains continuous and the two
    /// values of `r_t = r_s |C_t|` agree wherever `C_t` agrees. The spline is two cubic pieces on
    /// `[0, 1, 2]` with the control points of `y = x^3`'s graph over `[-1, 1]`: at `x = 0` both
    /// sides have the curvature vector 0. Raising the second piece's third point by 0.1 gives
    /// that side the second derivative `6 * 0.1`, and leaves the point and the slope there.
    #[test]
    fn only_a_closed_edge_forces_a_smooth_fit_to_split_at_rounding() {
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
        for raised in [0.0, 0.1] {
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
            assert!(
                !divides(&spline, Extent1d::from_min_max(0.0, 2.0)),
                "{raised}"
            );
        }
    }

    /// A smooth law round a whole circle is read along it too where its second derivative jumps by
    /// more than halved pieces can hold. The radius goes from 2 to 4.2 at the share 0.37 and back,
    /// by cubics with no slope at their ends: `r0 + (r1 - r0) (3 x^2 - 2 x^3)` from each end to
    /// the middle, whose second derivatives there are `-6 * 2.2 / 0.37^2` and
    /// `-6 * 2.2 / 0.63^2`, 63 apart. After ten halvings a piece over the joint is still three
    /// times the fit's tolerance off. The share of a circle's length is that of its angle. The
    /// law of a gentle rim, 2 to 2.05, is held by halved pieces as before.
    #[test]
    fn a_smooth_law_round_a_whole_circle_is_read_along_it() {
        use crate::blend::fillet_law::RoundingLetBy;
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use std::f64::consts::PI;
        let k = Kernel::default();
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, 6.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            reference: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            start: 0.0,
            end: 2.0 * PI,
        };
        let ellipse = Ellipse::arc(&k, &arc).unwrap();
        let base = ellipse.base().clone();
        let curve = Curve::from(ellipse);
        let ivl = curve.natural_interval();
        let (at, r0) = (0.37_f64, 2.0_f64);
        let knots = [0.0, 0.0, 0.0, 0.0, at, at, at, 1.0, 1.0, 1.0, 1.0];
        for (r1, one_face_first) in [(4.2, true), (2.05, false)] {
            let radii = [r0, r0, r1, r1, r1, r0, r0];
            for divides in [false, true] {
                let law = FilletLaw::of_radii(3, &knots, &radii, false)
                    .unwrap()
                    .dividing_at_rounding(divides, &RoundingLetBy::default());
                for reverse in [false, true] {
                    let row = format!("to {r1}, strips {divides}, reverse {reverse}");
                    let mut along = law
                        .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                        .unwrap()
                        .unwrap_or_else(|| panic!("{row}: left on the circle's parameter"));
                    assert_eq!(
                        along.divides_at_rounding,
                        divides || !one_face_first,
                        "{row}"
                    );
                    // (not at the two ends, where the angle is that of both)
                    for i in 1..80 {
                        let t = ivl.evaluate(f64::from(i) / 80.0);
                        let p = base.evaluate_point(t).unwrap();
                        let turn = crate::math::det::atan2(p.y, p.x) / (2.0 * PI);
                        let turned = if turn < 0.0 { turn + 1.0 } else { turn };
                        let s = if reverse { 1.0 - turned } else { turned };
                        let x = if s < at {
                            s / at
                        } else {
                            (1.0 - s) / (1.0 - at)
                        };
                        let want = r0 + (r1 - r0) * x * x * (3.0 - 2.0 * x);
                        let [got, _, _] = along.evaluate(t, &ivl, reverse).unwrap();
                        assert!((got - want).abs() < 1e-9, "{row}, {t}: {got}, {want}");
                    }
                    if one_face_first {
                        let strips = along.corner_parameters(&ivl, reverse).unwrap();
                        assert_eq!(strips.len(), usize::from(divides), "{row}: {strips:?}");
                    }
                }
            }
        }
    }

    /// Strips are divided at a knot of the law inside their own edge only. An edge that carries
    /// the first 0.36 or 0.37 of a law whose knot is at 0.37 has that knot in its run-on, or at
    /// its end to a rounding: it gives this edge no strip of its own.
    #[test]
    fn a_knot_past_or_at_an_edges_end_divides_nothing_on_it() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use std::f64::consts::PI;
        let k = Kernel::default();
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, 6.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            reference: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            start: 0.0,
            end: PI,
        };
        let curve = Curve::from(Ellipse::arc(&k, &arc).unwrap());
        let ivl = curve.natural_interval();
        let at = 0.37;
        let knots = [0.0, 0.0, 0.0, 0.0, at, at, at, 1.0, 1.0, 1.0, 1.0];
        let radii = [2.0, 2.0, 4.2, 4.2, 4.2, 2.0, 2.0];
        for (end, inside) in [(0.36, 0), (at, 0), (at + 1.0e-15, 0), (0.5, 1), (1.0, 1)] {
            for reverse in [false, true] {
                let mut law = FilletLaw::of_radii(3, &knots, &radii, false).unwrap();
                law.edge_map = Extent1d::from_min_max(0.0, end);
                law.divides_at_rounding = true;
                let along = law
                    .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                    .unwrap()
                    .expect("a smooth law on a half circle");
                assert_eq!(along.divided_at.len(), inside, "to {end}, {reverse}");
            }
        }
    }

    /// A round tried again in strips reads a smooth law along the arc as its first try did, and
    /// its strips meet at the law's own knot. On a half circle of radius 5 the share of the
    /// length is the share of the angle. Two cubic laws, both ways along it:
    ///
    /// - radii 1.88, 4.02 and 2.67 at 0, 0.37 and 1 with the slopes between their neighbours,
    ///   whose second derivative jumps at 0.37: with that knot left out of the fit no piece over
    ///   it is held, and the law stayed on the arc's rational parameter;
    /// - 2 up to `h = 2^-10` and `2 + (s - h)^2` after it, with the control radius before the
    ///   knot two roundings too large. The slope before the knot is then `-3 * 2^-50 / h`,
    ///   -2.7e-12, and 0 after it. That is over the limit of a corner (1e-12) and under what
    ///   rounding makes on so short a span (`12 * 2^-52 * 2 / h`, 5.5e-12).
    #[test]
    fn a_smooth_law_tried_again_in_strips_is_still_read_along_the_arc() {
        use crate::blend::fillet_law::RoundingLetBy;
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
        let base = ellipse.base().clone();
        let curve = Curve::from(ellipse);
        let ivl = curve.natural_interval();
        // the share of the half turn come at the parameter `t`
        let turned = |t: f64| {
            let p = base.evaluate_point(t).unwrap();
            0.5 + crate::math::det::atan2(p.y, p.x) / PI
        };
        let (a, first, middle, last) = (0.37_f64, 1.88, 4.02, 2.67);
        let (s0, s1, s2) = (
            (middle - first) / a,
            last - first,
            (last - middle) / (1.0 - a),
        );
        let bent = [
            first,
            first + s0 * a / 3.0,
            middle - s1 * a / 3.0,
            middle,
            middle + s1 * (1.0 - a) / 3.0,
            last - s2 * (1.0 - a) / 3.0,
            last,
        ];
        let h = 1.0 / 1024.0;
        let rounded = [
            2.0,
            2.0,
            2.0 + 4.0 * f64::EPSILON,
            2.0,
            2.0,
            2.0 + (1.0 - h) * (1.0 - h) / 3.0,
            2.0 + (1.0 - h) * (1.0 - h),
        ];
        for (at, radii, turns_by_rounding) in [(a, bent, false), (h, rounded, true)] {
            let knots = [0.0, 0.0, 0.0, 0.0, at, at, at, 1.0, 1.0, 1.0, 1.0];
            // the radius at the share `s`, from the Bezier points of its span
            let want = |s: f64| {
                let (lo, hi, p) = if s < at {
                    (0.0, at, &radii[..4])
                } else {
                    (at, 1.0, &radii[3..])
                };
                let x = (s - lo) / (hi - lo);
                let y = 1.0 - x;
                y * y * y * p[0]
                    + 3.0 * x * y * y * p[1]
                    + 3.0 * x * x * y * p[2]
                    + x * x * x * p[3]
            };
            for divides in [false, true] {
                let law = FilletLaw::of_radii(3, &knots, &radii, false)
                    .unwrap()
                    .dividing_at_rounding(divides, &RoundingLetBy::default());
                for reverse in [false, true] {
                    let row = format!("knot {at}, strips {divides}, reverse {reverse}");
                    let own = law.own_corner_parameters(&ivl, reverse).unwrap();
                    assert!(own.is_empty(), "{row}: {own:?}");
                    let joints = law.corner_parameters(&ivl, reverse).unwrap();
                    assert_eq!(!joints.is_empty(), divides && turns_by_rounding, "{row}");
                    let mut along = law
                        .along_arc_length(&k, &curve, &ivl, reverse, 0.5)
                        .unwrap()
                        .unwrap_or_else(|| panic!("{row}: left on the arc's parameter"));
                    for i in 0..=80 {
                        let t = ivl.evaluate(f64::from(i) / 80.0);
                        let s = if reverse { 1.0 - turned(t) } else { turned(t) };
                        let [r, _, _] = along.evaluate(t, &ivl, reverse).unwrap();
                        assert!((r - want(s)).abs() < 1e-9, "{row}, {t}: {r}, {}", want(s));
                    }
                    let strips = along.corner_parameters(&ivl, reverse).unwrap();
                    if !divides {
                        assert!(strips.is_empty(), "{row}: {strips:?}");
                        continue;
                    }
                    let [t] = strips[..] else {
                        panic!("{row}: {strips:?}")
                    };
                    let s = if reverse { 1.0 - turned(t) } else { turned(t) };
                    assert!((s - at).abs() < 1e-9, "{row}: {t} is at {s}");
                    assert!(along.has_corner_within(&ivl, reverse, t, 1e-9).unwrap());
                }
            }
        }
        // a law that does turn keeps the arc's parameter, in strips or not
        let turning =
            FilletLaw::of_radii(1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[1.0, 3.0, 1.0], false).unwrap();
        for divides in [false, true] {
            let law = turning
                .clone()
                .dividing_at_rounding(divides, &RoundingLetBy::default());
            let along = law.along_arc_length(&k, &curve, &ivl, false, 0.5).unwrap();
            assert!(along.is_none(), "strips {divides}");
        }
    }
}
