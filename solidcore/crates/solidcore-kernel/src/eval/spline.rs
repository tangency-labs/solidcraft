//! Splines and revolutions: a plane, a rational tensor B-spline and a profile turned about
//! an axis, with their points, partial derivatives to the fourth order and normals. The
//! B-splines are evaluated by NLib ([`NlSurface::derivs`], [`NlCurve::derivs`]); a plane is
//! closed form; a revolution turns its profile's derivatives by the rotation's own
//! (Rodrigues).
//!
//! Outside its knot interval a spline continues as the polynomial of its end span (a line
//! extends for ever), except along a direction in which it closes on itself
//! ([`super::uv::closed`]), where the parameter is taken a whole number of periods back
//! inside ([`EvalSurface::wrap`]).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use super::uv;
use super::vec::VecExt;
use super::{Curve2, EvalError};
use crate::math::det;
use crate::math::{det3, Vec3};
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::{NetSide, Surface as NlSurface};
use crate::nurbs::srf_nurb::EuclidNet;

/// The highest spline degree the evaluator takes (`solidcore-nurbs`, shared with the applications).
pub use solidcore_nurbs::MAX_SPLINE_DEGREE;
/// Most knots in one evaluable knot vector, and most control points in one evaluable surface
/// (`solidcore-nurbs`, shared with the applications).
pub use solidcore_nurbs::{MAX_EVAL_KNOTS, MAX_EVAL_POINTS};

/// The highest total order of [`Partials`].
pub const MAX_PARTIAL_ORDER: usize = 4;

/// A surface's partial derivatives at a point: `d[i][j]` is `∂^(i+j) S / ∂u^i ∂v^j`, filled for
/// `i + j ≤` [`MAX_PARTIAL_ORDER`] (`d[0][0]` the point itself) and zero past it.
pub type Partials = [[Vec3; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];

/// The pairs `(i, j)` with `i + j ≤ MAX_PARTIAL_ORDER`.
pub(crate) fn orders() -> impl Iterator<Item = (usize, usize)> {
    (0..=MAX_PARTIAL_ORDER).flat_map(|i| (0..=MAX_PARTIAL_ORDER - i).map(move |j| (i, j)))
}

/// A table of partials from `f(i, j)`; `None` when one is missing or not finite.
pub(crate) fn tabulate(mut f: impl FnMut(usize, usize) -> Option<Vec3>) -> Option<Partials> {
    let mut d = [[Vec3::ZERO; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];
    for (i, j) in orders() {
        let x = f(i, j).filter(|x| x.is_finite())?;
        *d.get_mut(i)?.get_mut(j)? = x;
    }
    Some(d)
}

/// The first three derivatives of the parameter line `uv + t * [u, v]` at the point whose partials
/// are `d` (the chain rule along a straight line of parameters). `None` when one is not finite.
#[must_use]
pub fn line_derivatives(d: &Partials, [u, v]: [f64; 2]) -> Option<[Vec3; 3]> {
    let d1 = d[1][0] * u + d[0][1] * v;
    let d2 = d[2][0] * (u * u) + d[1][1] * (2.0 * u * v) + d[0][2] * (v * v);
    let d3 = d[3][0] * (u * u * u)
        + d[2][1] * (3.0 * u * u * v)
        + d[1][2] * (3.0 * u * v * v)
        + d[0][3] * (v * v * v);
    [d1, d2, d3]
        .iter()
        .all(|v| v.is_finite())
        .then_some([d1, d2, d3])
}

/// The parameter step `[du, dv]` that moves along the tangent `w`: `S_u du + S_v dv = w`. `None`
/// where the partials `su` and `sv` span no plane.
fn parameter_step(su: Vec3, sv: Vec3, w: Vec3) -> Option<[f64; 2]> {
    let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let det = a * c - b * b;
    let scale = a.max(c);
    (det > 1e-12 * scale * scale).then(|| {
        let (p, q) = (w.dot(su), w.dot(sv));
        [(c * p - b * q) / det, (a * q - b * p) / det]
    })
}

/// The `k`-th derivatives of cos and sin at `t`: `cos(t + kπ/2)` and `sin(t + kπ/2)`.
pub(crate) fn trig_derivative(t: f64, k: usize) -> (f64, f64) {
    let (sin, cos) = det::sin_cos(t);
    match k % 4 {
        0 => (cos, sin),
        1 => (-sin, cos),
        2 => (-cos, -sin),
        _ => (sin, -cos),
    }
}

/// Whether `knots` fit a spline of degree `p` over `n` control points the evaluator takes.
pub fn basis_check(p: usize, n: usize, knots: &[f64]) -> bool {
    (1..=MAX_SPLINE_DEGREE).contains(&p)
        && n > p
        && n.checked_add(p).and_then(|last| last.checked_add(1)) == Some(knots.len())
}

/// How far past its knot range, relative to the range's magnitude, a parameter is still the
/// range's end for derivatives of the second order and up: rounding (a boundary point carried
/// off by a pcurve's evaluation), not an extrapolation.
const BOUNDARY_ROUNDING: f64 = 1e-9;

/// How far from an interior knot, relative to the range's width, a parameter is still at the knot:
/// what a projection leaves of it.
const KNOT_ROUNDING: f64 = 1e-9;

/// How many units in the last place of the range's larger bound such a parameter may be off as
/// well: where the range starts far from 0, its width says nothing of the rounding there.
const KNOT_ROUNDING_ULPS: f64 = 64.0;

/// `t` on the knot range `[knots[p], knots[n]]`: the range's end when `t` is past it by no more
/// than rounding ([`BOUNDARY_ROUNDING`]), `None` when farther out (higher derivatives are taken
/// on the surface, never on its extrapolation), `t` inside.
pub(super) fn onto_knots(knots: &[f64], p: usize, n: usize, t: f64) -> Option<f64> {
    let (&lo, &hi) = (knots.get(p)?, knots.get(n)?);
    let slack = BOUNDARY_ROUNDING * (hi - lo).abs().max(lo.abs()).max(hi.abs()).max(1.0);
    if t < lo {
        (t >= lo - slack).then_some(lo)
    } else if t > hi {
        (t <= hi + slack).then_some(hi)
    } else {
        Some(t)
    }
}

/// NLib's control point for homogeneous `h`: non-rational (weight `NL_NOW`) when `rational` is
/// false.
fn cpoint(h: [f64; 4], rational: bool) -> CPoint {
    CPoint::new(h[0], h[1], h[2], if rational { h[3] } else { NOW })
}

/// Whether any homogeneous weight differs from 1.
fn rational(ctrl: &[[f64; 4]]) -> bool {
    ctrl.iter().any(|h| h[3] != 1.0)
}

/// NLib's 2D curve for a pcurve (`z` = `NL_NOZ`).
pub(crate) fn nl_curve2(c: &Curve2) -> Option<NlCurve> {
    let (knots, pw): (&[f64], Vec<CPoint>) = match c {
        Curve2::Spline { knots, points } => (
            knots,
            points
                .iter()
                .map(|&[u, v]| CPoint::new(u, v, NOZ, NOW))
                .collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous
                .iter()
                .map(|&[u, v, w]| CPoint::new(u, v, NOZ, w))
                .collect(),
        ),
    };
    let p = knots.len().checked_sub(pw.len() + 1)?;
    if !basis_check(p, pw.len(), knots) {
        return None;
    }
    NlCurve::new(pw, p, knots.to_vec()).ok()
}

/// A rational B-spline curve: homogeneous control points `[x·w, y·w, z·w, w]`. Outside its
/// domain it continues as the polynomial of the end span (a line extends for ever).
#[derive(Clone, Debug, PartialEq)]
pub struct EvalCurve {
    degree: usize,
    knots: Vec<f64>,
    ctrl: Vec<[f64; 4]>,
    /// NLib's curve, `None` when the data are malformed (nothing then evaluates).
    nl: Option<NlCurve>,
}

impl EvalCurve {
    /// The curve of `degree` on `knots` with homogeneous control points `ctrl` (all weights 1:
    /// a polynomial B-spline).
    #[must_use]
    pub fn new(degree: usize, knots: Vec<f64>, ctrl: Vec<[f64; 4]>) -> EvalCurve {
        let nl = basis_check(degree, ctrl.len(), &knots)
            .then(|| {
                let r = rational(&ctrl);
                NlCurve::new(
                    ctrl.iter().map(|h| cpoint(*h, r)).collect(),
                    degree,
                    knots.clone(),
                )
                .ok()
            })
            .flatten();
        EvalCurve {
            degree,
            knots,
            ctrl,
            nl,
        }
    }

    /// The degree.
    #[must_use]
    pub fn degree(&self) -> usize {
        self.degree
    }

    /// The knots.
    #[must_use]
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// The homogeneous control points.
    #[must_use]
    pub fn ctrl(&self) -> &[[f64; 4]] {
        &self.ctrl
    }

    /// The active interval `[knots[degree], knots[count]]`.
    #[must_use]
    pub fn interval(&self) -> Option<(f64, f64)> {
        Some((
            *self.knots.get(self.degree)?,
            *self.knots.get(self.ctrl.len())?,
        ))
    }

    /// The point and derivatives up to `order` (at most [`MAX_PARTIAL_ORDER`]) at `t` from
    /// the side of `t` named (`Side::Left`: the span starting at `t` where `t` is a knot).
    fn derivs_from(&self, t: f64, order: usize, side: Side) -> Option<Vec<Vec3>> {
        if !t.is_finite() || order > MAX_PARTIAL_ORDER {
            return None;
        }
        let d = self.nl.as_ref()?.derivs_continued(t, side, order).ok()?;
        d.iter().all(|x| x.is_finite()).then_some(d)
    }

    /// Point and first derivative at `t`; `None` if the curve is malformed or its weight
    /// vanishes there.
    #[must_use]
    pub fn eval(&self, t: f64) -> Option<(Vec3, Vec3)> {
        match self.derivs_from(t, 1, Side::Left)?.as_slice() {
            [p, d] => Some((*p, *d)),
            _ => None,
        }
    }

    /// The first derivative at `t` from either side: on the knot spans that end and start
    /// there where `t` is a knot (the polynomials either side of it), else the derivative twice.
    #[must_use]
    pub fn sides(&self, t: f64) -> Option<(Vec3, Vec3)> {
        let left = self.derivs_from(t, 1, Side::Right)?;
        let right = self.derivs_from(t, 1, Side::Left)?;
        Some((*left.get(1)?, *right.get(1)?))
    }

    /// The point and derivatives up to `order` at `t` (element `k` the `k`-th), exactly. `None`
    /// if the curve is malformed or its weight vanishes there.
    #[must_use]
    /// Past the knot range by no more than rounding, `t` is the range's end; farther out,
    /// `None`.
    pub fn derivatives(&self, t: f64, order: usize) -> Option<Vec<Vec3>> {
        self.derivatives_from(t, order, false)
    }

    /// [`EvalCurve::derivatives`] from the side of `t` named where `t` is a knot: with `below`,
    /// those of the span that ends there (the curve as it arrives at `t`), else of the span
    /// that starts there. Elsewhere the two are the same.
    #[must_use]
    pub fn derivatives_from(&self, t: f64, order: usize, below: bool) -> Option<Vec<Vec3>> {
        let t = onto_knots(&self.knots, self.degree, self.ctrl.len(), t)?;
        self.derivs_from(t, order, if below { Side::Right } else { Side::Left })
    }

    /// The homogeneous Bézier control points of the curve's piece over `[ta, tb]`, which lies
    /// within one of its knot spans (the parameters are taken onto its knot interval), each with
    /// a bound on each of its coordinates' rounding: point `i` of a degree-`d` piece is the
    /// curve's blossom at `ta` taken `d - i` times and `tb` `i` times (de Boor's steps with those
    /// parameters), so the piece lies in the convex hull of the exact points where their weights
    /// are positive. The span is the one the piece starts in (at the knot interval's end, the
    /// last span that is not empty), so a piece just short of a knot is not taken from the span
    /// past it, whose polynomial is not the curve there; the caller cuts its pieces at the knots,
    /// and a piece that runs past its span's end is `None`. `None` too for knots that do not fit
    /// the points, or numbers not finite.
    ///
    /// Each of de Boor's steps is `β x + α y`, `α = (u - a) / (b - a)` and `β = (b - u) / (b - a)`
    /// both in `[0, 1]` (the parameters lie in the span, inside each step's pair of knots) and
    /// each within 3 ulps of its value. A step's result is then within about 6 ulps of
    /// `β |x| + α |y|` of its exact value, plus its inputs' errors, weighted `β` and `α` (so not
    /// grown). The same steps on the control points' magnitudes give `M`, which bounds each
    /// step's `β |x| + α |y|`; after `d` steps a coordinate is within `6 d ε M` (to first order)
    /// of the exact blossom, and the bound returned is `16 (d + 1) ε M`. `M` is the piece's own:
    /// a curve whose weights span many orders of magnitude is not charged its largest control
    /// point's rounding where that point hardly counts (which a bound by the span's largest, as
    /// `crate::curve::length_bound`'s, is). Underflow is counted apart, absolutely: each bound
    /// has `4 (d + 1)` least normal numbers added, so a coordinate rounded to zero below the
    /// normal range is still enclosed. A knot span whose width overflows is `None`.
    #[must_use]
    pub fn bezier(&self, ta: f64, tb: f64) -> Option<Vec<([f64; 4], [f64; 4])>> {
        let (knots, count, degree) = (&self.knots, self.ctrl.len(), self.degree);
        if self.nl.is_none() || degree >= count {
            return None;
        }
        let (lo, hi) = (*knots.get(degree)?, *knots.get(count)?);
        if !(lo < hi) || !(ta <= tb) || !ta.is_finite() || !tb.is_finite() {
            return None;
        }
        // `lo < hi` and both ends finite (checked above); max/min, not clamp, cannot panic.
        let (ta, tb) = (ta.max(lo).min(hi), tb.max(lo).min(hi));
        // The span `ta` lies in: from its start up to, not including, its end. Not the span
        // of the piece's middle: that rounds onto the next knot for a piece ending at it whose
        // start is the float below.
        // Searched by halves: a curve is taken apart span by span, so a walk from its first knot
        // would cost the square of its spans.
        let mut span = degree + knots.get(degree + 1..count)?.partition_point(|k| *k <= ta);
        // `ta` at the interval's end (`tb` is then too): the last span with any width.
        while span > degree && *knots.get(span)? >= *knots.get(span + 1)? {
            span -= 1;
        }
        if tb > *knots.get(span + 1)? {
            return None;
        }
        let poles = (0..=degree)
            .map(|j| self.ctrl.get(j + span - degree).copied())
            .collect::<Option<Vec<_>>>()?;
        let ulps = 16.0 * (degree + 1) as f64 * f64::EPSILON;
        // Underflow: a quotient, product or sum below the normal range is off by up to half the
        // least subnormal, absolutely, whatever its relative error; each of the `d` steps makes
        // a few, so `4 (d + 1)` least normals bounds them all, with room.
        let tiny = 4.0 * (degree + 1) as f64 * f64::MIN_POSITIVE;
        (0..=degree)
            .map(|i| {
                // The blossom, and alongside it the same steps on the coordinates' magnitudes.
                let mut d = poles.clone();
                let mut m: Vec<[f64; 4]> = poles.iter().map(|p| p.map(f64::abs)).collect();
                for r in 1..=degree {
                    let u = if r <= degree - i { ta } else { tb };
                    for j in (r..=degree).rev() {
                        let k = j + span - degree;
                        let (a, b) = (*knots.get(k)?, *knots.get(k + 1 + degree - r)?);
                        // Each weight its own quotient, so each is within 3 ulps of its own value
                        // (and an absolute underflow, counted below). A width that overflows has
                        // no such quotient: no piece.
                        if !(b - a).is_finite() {
                            return None;
                        }
                        let (alpha, beta) = if b > a {
                            ((u - a) / (b - a), (b - u) / (b - a))
                        } else {
                            (0.0, 1.0)
                        };
                        let (x, y) = (*d.get(j - 1)?, *d.get(j)?);
                        let (mx, my) = (*m.get(j - 1)?, *m.get(j)?);
                        let (mut z, mut mz) = ([0.0; 4], [0.0; 4]);
                        for ((z, x), y) in z.iter_mut().zip(x).zip(y) {
                            *z = beta * x + alpha * y;
                        }
                        for ((mz, mx), my) in mz.iter_mut().zip(mx).zip(my) {
                            *mz = beta.abs() * mx + alpha.abs() * my;
                        }
                        *d.get_mut(j)? = z;
                        *m.get_mut(j)? = mz;
                    }
                }
                let (p, e) = (*d.get(degree)?, m.get(degree)?.map(|x| ulps * x + tiny));
                p.iter().chain(&e).all(|x| x.is_finite()).then_some((p, e))
            })
            .collect()
    }

    /// Whether the curve over `[ta, tb]` strays from the straight segment between its own ends
    /// there by more than `tol`, anywhere. `chord` is that segment as the caller drew it: its
    /// ends may be off the curve's by a vertex's tolerance, which does not count as straying.
    ///
    /// Every knot span is settled on its control points, not on points of the curve, so a bump
    /// between any points looked at is found. A piece of positive weights lies within the convex
    /// hull of its control points, and the distance to a segment is largest over a hull at one of
    /// them: a piece whose control points are all within `tol` is within it. One that starts or
    /// ends past `tol` strays. Any other is halved, and one still undecided after
    /// [`MAX_CHORD_HALVINGS`] strays by `tol` to rounding and counts as within. `false` too where
    /// the control points say nothing: a weight that is not positive, or malformed data.
    #[must_use]
    pub fn strays_from_chord(&self, [ta, tb]: [f64; 2], chord: [Vec3; 2], tol: f64) -> bool {
        let (count, degree) = (self.ctrl.len(), self.degree);
        if self.nl.is_none() || !(ta < tb) {
            return false;
        }
        let Some(inner) = self.knots.get(degree..=count) else {
            return false;
        };
        // The knot spans `[ta, tb]` runs through, the first and the last.
        let first = degree + inner.partition_point(|k| *k <= ta).saturating_sub(1);
        let last = degree + inner.partition_point(|k| *k < tb).saturating_sub(1);
        let (first, last) = (first.min(count - 1), last.min(count - 1));
        let Some(near) = self.ctrl.get(first - degree..=last.max(first)) else {
            return false;
        };
        if near
            .iter()
            .any(|h| !(h[3] > 0.0 && h[3].is_finite() && h.iter().all(|x| x.is_finite())))
        {
            return false;
        }
        let within = |cp: &[[f64; 4]], chord: [Vec3; 2]| {
            cp.iter().all(|h| to_segment(euclid(h), chord) <= tol)
        };
        if within(near, chord) {
            return false;
        }
        let mut pieces: Vec<(Vec<[f64; 4]>, u32)> = Vec::new();
        for span in first..=last {
            let (Some(&a), Some(&b)) = (self.knots.get(span), self.knots.get(span + 1)) else {
                continue;
            };
            let (a, b) = (a.max(ta), b.min(tb));
            if !(a < b) {
                continue;
            }
            let Some(piece) = self.bezier(a, b) else {
                return false;
            };
            pieces.push((piece.into_iter().map(|(p, _)| p).collect(), 0));
        }
        let ends = [
            pieces.first().and_then(|(cp, _)| cp.first()),
            pieces.last().and_then(|(cp, _)| cp.last()),
        ];
        let [Some(from), Some(to)] = ends else {
            return false;
        };
        let chord = [euclid(from), euclid(to)];
        while let Some((cp, depth)) = pieces.pop() {
            if within(&cp, chord) {
                continue;
            }
            if [cp.first(), cp.last()]
                .into_iter()
                .flatten()
                .any(|h| to_segment(euclid(h), chord) > tol)
            {
                return true;
            }
            if depth < MAX_CHORD_HALVINGS {
                let (left, right) = halves(cp);
                pieces.push((left, depth + 1));
                pieces.push((right, depth + 1));
            }
        }
        false
    }
}

/// The most halvings [`EvalCurve::strays_from_chord`] makes of one knot span's piece.
const MAX_CHORD_HALVINGS: u32 = 24;

/// The point of a homogeneous control point.
fn euclid(h: &[f64; 4]) -> Vec3 {
    Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])
}

/// The distance from `p` to the segment between `a` and `b`.
fn to_segment(p: Vec3, [a, b]: [Vec3; 2]) -> f64 {
    let along = b - a;
    let length2 = along.len2();
    let t = if length2 > 0.0 {
        ((p - a).dot(along) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + along * t)).len()
}

/// The control points of the two halves of the Bézier piece on `points` (de Casteljau's steps
/// at the middle).
fn halves(points: Vec<[f64; 4]>) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut level = points;
    while let (Some(&first), Some(&last)) = (level.first(), level.last()) {
        left.push(first);
        right.push(last);
        level = level
            .iter()
            .zip(level.iter().skip(1))
            .map(|(a, b)| {
                std::array::from_fn(|i| {
                    0.5 * (a.get(i).copied().unwrap_or(0.0) + b.get(i).copied().unwrap_or(0.0))
                })
            })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// A rational tensor B-spline: control point `(i, j)` is `ctrl[j·count[0] + i]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Nurbs {
    degree: [usize; 2],
    knots: [Vec<f64>; 2],
    count: [usize; 2],
    ctrl: Vec<[f64; 4]>,
    /// Whether it closes on itself along each direction ([`uv::closed`]), worked out once
    /// (every evaluation outside the knot interval asks, and the test walks the whole net).
    closed: [bool; 2],
    /// Whole-surface certified bounds for pole classification ([`super::collapse`]), worked out
    /// once when the surface is built.
    collapse_bounds: super::collapse::CollapseBounds,
    /// NLib's surface and its Euclidean net, `None` when the data are malformed (nothing
    /// then evaluates).
    nl: Option<(NlSurface, EuclidNet)>,
    /// Cached projection search grid ([`super::uv::Starts`]), built lazily on first projection so
    /// repeated [`super::SurfaceEval::project`] / [`super::uv::project`] calls reuse one grid.
    starts: uv::Starts,
}

impl Nurbs {
    /// `uv` on the knot ranges ([`onto_knots`]).
    fn onto_knots(&self, [u, v]: [f64; 2]) -> Option<[f64; 2]> {
        let [k0, k1] = &self.knots;
        let ([p0, p1], [n0, n1]) = (self.degree, self.count);
        Some([onto_knots(k0, p0, n0, u)?, onto_knots(k1, p1, n1, v)?])
    }

    /// The partials at (u, v), each parameter at a knot read on its side's span.
    fn partials(&self, [u, v]: [f64; 2], [side_u, side_v]: [Side; 2]) -> Option<Partials> {
        let (surface, _) = self.nl.as_ref()?;
        let d = surface
            .derivs(
                u,
                v,
                side_u,
                side_v,
                true,
                MAX_PARTIAL_ORDER,
                MAX_PARTIAL_ORDER,
            )
            .ok()?;
        tabulate(|i, j| d.get(i)?.get(j).copied())
    }

    /// The knot of direction `d` that `t` (on its range) is at, to rounding
    /// ([`KNOT_ROUNDING`], the same wherever the range starts): an interior knot (of several, the last one the step `into` passes),
    /// or where the spline closes along `d` the end of the range that a step `into` runs into the
    /// range from. `None` at no knot and at an open end.
    fn knot_at(&self, d: usize, t: f64, into: f64) -> Option<f64> {
        let knots = self.knots.get(d)?;
        let lo = *knots.get(*self.degree.get(d)?)?;
        let hi = *knots.get(*self.count.get(d)?)?;
        let slack = KNOT_ROUNDING * (hi - lo).abs()
            + KNOT_ROUNDING_ULPS * f64::EPSILON * lo.abs().max(hi.abs());
        let at = |k: f64| (t - k).abs() <= slack;
        if at(lo) || at(hi) {
            let closed = *self.closed.get(d)?;
            return closed.then_some(if into < 0.0 { hi } else { lo });
        }
        // Knots closer together than the slack bound slivers: the span past all of them is meant.
        let near = knots.iter().copied().filter(|k| at(*k));
        if into < 0.0 {
            near.min_by(f64::total_cmp)
        } else {
            near.max_by(f64::total_cmp)
        }
    }

    /// NLib's surface on the net as it is (a non-rational net carries no weights), `None` when
    /// the data are malformed.
    pub(crate) fn nl_surface(&self) -> Option<&NlSurface> {
        self.nl.as_ref().map(|(s, _)| s)
    }

    /// The degrees along u and v.
    #[must_use]
    pub fn degree(&self) -> [usize; 2] {
        self.degree
    }
    /// The knots along u and v.
    #[must_use]
    pub fn knots(&self) -> &[Vec<f64>; 2] {
        &self.knots
    }
    /// The control points along u and v.
    #[must_use]
    pub fn count(&self) -> [usize; 2] {
        self.count
    }
    /// The homogeneous control points, u fastest.
    #[must_use]
    pub fn ctrl(&self) -> &[[f64; 4]] {
        &self.ctrl
    }
    /// Whether it closes on itself along u and v.
    #[must_use]
    pub fn closed(&self) -> [bool; 2] {
        self.closed
    }
    /// Whole-surface certified bounds for pole classification ([`super::collapse`]).
    pub(super) fn collapse_bounds(&self) -> super::collapse::CollapseBounds {
        self.collapse_bounds
    }
    /// Lazily populated projection search grid shared by repeated projections onto this surface.
    pub(super) fn starts(&self) -> &uv::Starts {
        &self.starts
    }
}

/// A surface in a form the evaluator (and a display evaluator) understands.
#[derive(Clone, Debug, PartialEq)]
pub enum EvalSurface {
    /// `origin + u·du + v·dv`.
    Plane {
        /// The point at (0, 0).
        origin: Vec3,
        /// `S_u`.
        du: Vec3,
        /// `S_v`.
        dv: Vec3,
    },
    /// A rational tensor B-spline ([`EvalSurface::nurbs`]).
    Nurbs(Box<Nurbs>),
    /// `profile(u)` turned by the angle `v` (right-handed) about the axis through `origin`
    /// along the unit `axis`, then mapped by the affine `transform` (row-major 3×4); with
    /// `swap` the parameters are exchanged first (the surface is evaluated at `(v, u)`).
    Revolved {
        /// The profile.
        profile: EvalCurve,
        /// A point of the axis.
        origin: Vec3,
        /// The unit axis.
        axis: Vec3,
        /// The affine map applied after the turn, row-major 3×4.
        transform: [[f64; 4]; 3],
        /// Whether u is the angle and v the profile's parameter.
        swap: bool,
    },
}

impl EvalSurface {
    /// The rational tensor B-spline of `degree` on `knots` over `count` control points
    /// (`ctrl[j·count[0] + i]`, homogeneous), with whether it closes on itself.
    #[must_use]
    pub fn nurbs(
        degree: [usize; 2],
        knots: [Vec<f64>; 2],
        count: [usize; 2],
        ctrl: Vec<[f64; 4]>,
    ) -> EvalSurface {
        let closed = uv::closed(degree, &knots, count, &ctrl);
        Self::nurbs_closed(degree, knots, count, ctrl, closed)
    }

    /// [`EvalSurface::nurbs`] whose closedness along u and v is known (`closed`, as
    /// [`super::uv::closed`] finds it): a net moved rigidly or by an affine map keeps that of
    /// the net it was moved from, without walking the net again.
    #[must_use]
    pub fn nurbs_closed(
        degree: [usize; 2],
        knots: [Vec<f64>; 2],
        count: [usize; 2],
        ctrl: Vec<[f64; 4]>,
        closed: [bool; 2],
    ) -> EvalSurface {
        let [pu, pv] = degree;
        let [nu, nv] = count;
        let ok = basis_check(pu, nu, &knots[0])
            && basis_check(pv, nv, &knots[1])
            && nu.checked_mul(nv) == Some(ctrl.len());
        let nl = ok
            .then(|| {
                let r = rational(&ctrl);
                // NLib's net: rows along u, `net[i][j]`.
                let net: Option<Vec<Vec<CPoint>>> = (0..nu)
                    .map(|i| {
                        (0..nv)
                            .map(|j| ctrl.get(j * nu + i).map(|h| cpoint(*h, r)))
                            .collect()
                    })
                    .collect();
                let nl = NlSurface::new(net?, pu, pv, knots[0].clone(), knots[1].clone()).ok()?;
                let euclid = nl.euclid_net().ok()?;
                Some((nl, euclid))
            })
            .flatten();
        let collapse_bounds = super::collapse::CollapseBounds::of(degree, &knots, count, &ctrl);
        EvalSurface::Nurbs(Box::new(Nurbs {
            degree,
            knots,
            count,
            ctrl,
            closed,
            collapse_bounds,
            nl,
            starts: uv::Starts::default(),
        }))
    }

    /// Convert a spline's tangents to derivatives on the unit square. A plane or
    /// revolution keeps its native coordinates.
    pub(super) fn spline_spans(&self) -> [f64; 2] {
        match self {
            Self::Nurbs(_) => [0, 1].map(|d| self.interval(d).map_or(1.0, |(a, b)| b - a)),
            _ => [1.0, 1.0],
        }
    }

    /// Point and unit normal (`S_u × S_v`, oriented as the surface) at `(u, v)`. At a
    /// degenerate point (a cone's apex, a sphere's pole) the normal is the limit there from
    /// the second derivatives, oriented by NLib's rule. [`EvalError::Unevaluable`] where the
    /// surface cannot be evaluated, [`EvalError::Degenerate`] where it has no normal (the limit
    /// vanishes too).
    pub fn eval(&self, u: f64, v: f64) -> Result<(Vec3, Vec3), EvalError> {
        let unevaluable = || EvalError::Unevaluable(format!("the surface at ({u}, {v})"));
        let (p, du, dv) = self.derivs(u, v).ok_or_else(unevaluable)?;
        // At a collapsed boundary, summing weighted points can leave a small
        // residual. Inside the domain the rounding bound on a translated
        // iso-line can hide real motion, so keep the actual tangent there.
        let limit = crate::surface::surface::p2::derivative_limit(p);
        let at_pole = |d, across, t: Vec3, min, max| {
            let Self::Nurbs(net) = self else {
                return false;
            };
            let Some((lo, hi)) = self.interval(1 - d) else {
                return false;
            };
            let side = if across == lo {
                min
            } else if across == hi {
                max
            } else {
                return false;
            };
            if t.len2() < limit * limit {
                matches!(super::collapse::collapsed(self, [u, v], d, 0.0), Ok(true))
            } else {
                net.nl_surface().is_some_and(|s| s.rounded_pole(side, true))
            }
        };
        let du_pole = at_pole(0, v, du, NetSide::VMin, NetSide::VMax);
        let dv_pole = at_pole(1, u, dv, NetSide::UMin, NetSide::UMax);
        if !du_pole && !dv_pole {
            let n = self.oriented(du.cross(dv));
            if let Some(n) = n
                .normalized()
                .filter(|_| n.len2() > 1e-20 * (du.len2() * dv.len2()).max(1e-300))
            {
                return Ok((p, n));
            }
        }
        let [u_span, v_span] = self.spline_spans().map(|span| span.max(1.0));
        let du = if du_pole { Vec3::ZERO } else { du * u_span };
        let dv = if dv_pole { Vec3::ZERO } else { dv * v_span };
        // A shear or a long knot interval can make the unscaled cross product
        // fail the threshold above on a regular spline. Once pole residuals are
        // removed, only a zero cross product is singular.
        if let Self::Nurbs(_) = self {
            let n = self.oriented(du.cross(dv));
            if let Some((_, unit)) = n.length_and_unit() {
                return Ok((p, unit));
            }
        }
        // The limit at the pole, by NLib's rule (N_SrfEvalPtNormalAtPole): where S_u vanishes,
        // S_uv × S_v, with S_v turned round at the end of v (S_u ≈ S_uv (v − v_end) there);
        // where S_v vanishes, S_u × S_uv, with S_u turned round at the end of u. Where that
        // vanishes too, there is no normal (NLib's NL_GEO_ERR).
        let at_end = |d: usize, t: f64| self.interval(d).is_some_and(|(_, hi)| t >= hi);
        let (_, suv, _) = self.second(u, v).ok_or_else(unevaluable)?;
        let suv = suv * u_span * v_span;
        let m = if du.len2() <= dv.len2() {
            suv.cross(if at_end(1, v) { -dv } else { dv })
        } else {
            (if at_end(0, u) { -du } else { du }).cross(suv)
        };
        let n = self
            .oriented(m)
            .normalized()
            .ok_or_else(|| EvalError::Degenerate(format!("no normal at the pole ({u}, {v})")))?;
        Ok((p, n))
    }

    /// The unit normal at `(u, v)` approached along the parameter direction `dir`, oriented as
    /// the surface. Whether `(u, v)` is a pole, exactly or within `reach` mm (a row an importer
    /// left coinciding only to its tolerance), is the one classifier's ([`super::collapse`]):
    /// off a pole it is the normal ([`EvalSurface::eval`]); at one, the partials along each
    /// collapsed direction are set to exact zero and it is the first coefficient of the
    /// expansion of `S_u × S_v` along `dir` that does not vanish by cancellation
    /// ([`super::pole::limit_along`]), and [`EvalError::Degenerate`] at a pole of order above
    /// three.
    pub fn normal_along(
        &self,
        u: f64,
        v: f64,
        dir: [f64; 2],
        reach: f64,
    ) -> Result<Vec3, EvalError> {
        Ok(self.limit_along(u, v, dir, reach)?.0)
    }

    /// [`Self::normal_along`] with the order `k` of the coefficient it is (0 off a pole).
    pub fn limit_along(
        &self,
        u: f64,
        v: f64,
        dir: [f64; 2],
        reach: f64,
    ) -> Result<(Vec3, usize), EvalError> {
        let c = super::collapse::collapse(self, [u, v], reach)?;
        if c == super::collapse::Collapse::Neither {
            return Ok((self.eval(u, v)?.1, 0));
        }
        let (mut d, mut errors) = super::collapse::certified_partials(self, [u, v])?;
        super::pole::zero_collapsed(&mut d, &mut errors, c.flags());
        let (n, k) = super::pole::limit_along(&d, dir, &errors)?;
        Ok((self.oriented(n), k))
    }

    /// The active parameter interval along `d` (0: u, 1: v) of a spline, or of a revolution's
    /// profile; `None` where the parameter is unbounded (a plane, a revolution's angle).
    #[must_use]
    pub fn interval(&self, d: usize) -> Option<(f64, f64)> {
        match self {
            EvalSurface::Plane { .. } => None,
            EvalSurface::Nurbs(n) => Some((
                *n.knots.get(d)?.get(*n.degree.get(d)?)?,
                *n.knots.get(d)?.get(*n.count.get(d)?)?,
            )),
            EvalSurface::Revolved { profile, swap, .. } => (d == usize::from(*swap))
                .then(|| profile.interval())
                .flatten(),
        }
    }

    /// Mirror transforms reverse the cross product of the mapped derivatives.
    fn oriented(&self, n: Vec3) -> Vec3 {
        match self {
            EvalSurface::Revolved { transform: m, .. } if det3(m) < 0.0 => -n,
            _ => n,
        }
    }

    /// `uv` with each parameter along which a spline closes on itself (or a revolution's
    /// profile does) moved by whole periods into the active knot interval (unchanged inside it,
    /// and for any other surface).
    #[must_use]
    pub fn wrap(&self, uv: [f64; 2]) -> [f64; 2] {
        if let EvalSurface::Revolved { profile, swap, .. } = self {
            let d = usize::from(*swap);
            let range = self.interval(d);
            let mut out = uv;
            if let (Some(r), Some(x)) = (range, out.get_mut(d)) {
                if !(r.0..=r.1).contains(x) && uv::closed_curve(profile) {
                    *x = uv::wrap_into(*x, r);
                }
            }
            return out;
        }
        let EvalSurface::Nurbs(n) = self else {
            return uv;
        };
        let mut out = uv;
        for (d, (x, shut)) in out.iter_mut().zip(n.closed).enumerate() {
            if let (true, Some(r)) = (shut, self.interval(d)) {
                if !(r.0..=r.1).contains(x) {
                    *x = uv::wrap_into(*x, r);
                }
            }
        }
        out
    }

    /// Point and first partial derivatives (a closed spline's parameters wrapped into its
    /// active interval first, [`EvalSurface::wrap`]).
    #[must_use]
    pub fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        match self {
            EvalSurface::Plane { origin, du, dv } => Some((*origin + *du * u + *dv * v, *du, *dv)),
            EvalSurface::Nurbs(n) => {
                let [u, v] = self.wrap([u, v]);
                let mut d = [[Vec3::ZERO; 2]; 2];
                let (nl, euclid) = n.nl.as_ref()?;
                nl.first_derivs_net_into(Some(euclid), u, v, Side::Left, Side::Left, true, &mut d)
                    .ok()?;
                let [[p, sv], [su, _]] = d;
                (p.is_finite() && su.is_finite() && sv.is_finite()).then_some((p, su, sv))
            }
            EvalSurface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => {
                let [u, v] = self.wrap([u, v]);
                let (s, a) = if *swap { (v, u) } else { (u, v) };
                let (c, dc) = profile.eval(s)?;
                let (sin, cos) = det::sin_cos(a);
                let rot =
                    |x: Vec3| x * cos + axis.cross(x) * sin + *axis * (axis.dot(x) * (1.0 - cos));
                let r = c - *origin;
                let p = *origin + rot(r);
                let ds = rot(dc);
                // d/dθ of the rotated point: axis × (rotated radius).
                let da = axis.cross(rot(r));
                let (p, ds, da) = (
                    affine(transform, p),
                    linear(transform, ds),
                    linear(transform, da),
                );
                Some(if *swap { (p, da, ds) } else { (p, ds, da) })
            }
        }
    }

    /// The second partial derivatives `(S_uu, S_uv, S_vv)` at (u, v).
    #[must_use]
    pub fn second(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        match self {
            EvalSurface::Plane { .. } => Some((Vec3::ZERO, Vec3::ZERO, Vec3::ZERO)),
            EvalSurface::Nurbs(n) => {
                let [u, v] = n.onto_knots(self.wrap([u, v]))?;
                let (nl, euclid) = n.nl.as_ref()?;
                let mut d = [[Vec3::ZERO; 3]; 3];
                nl.second_derivs_net_into(Some(euclid), u, v, Side::Left, Side::Left, true, &mut d)
                    .ok()?;
                let [[_, _, vv], [_, uv, _], [uu, _, _]] = d;
                (uu.is_finite() && uv.is_finite() && vv.is_finite()).then_some((uu, uv, vv))
            }
            EvalSurface::Revolved { .. } => {
                let d = self.partials(u, v)?;
                Some((d[2][0], d[1][1], d[0][2]))
            }
        }
    }

    /// The first three derivatives of the parameter line `uv + t * direction` on a spline open
    /// in both directions, from its [`Self::partials`]. At the boundary they describe the
    /// continuation of the end span. `None` on a plane, a revolution or a closed spline, outside
    /// the knots and at an interior knot, where the two spans' jets can differ and the caller
    /// must choose a side.
    #[must_use]
    pub fn spline_line_derivatives(&self, uv: [f64; 2], direction: [f64; 2]) -> Option<[Vec3; 3]> {
        let EvalSurface::Nurbs(n) = self else {
            return None;
        };
        if n.closed != [false, false] {
            return None;
        }
        for axis in 0..2 {
            let k = n.knots.get(axis)?;
            let lo = *n.degree.get(axis)?;
            let hi = *n.count.get(axis)?;
            let t = *uv.get(axis)?;
            let interior = k.get(lo.checked_add(1)?..hi)?;
            if t < *k.get(lo)?
                || t > *k.get(hi)?
                || interior.get(interior.partition_point(|k| *k < t)) == Some(&t)
            {
                return None;
            }
        }
        line_derivatives(&self.partials(uv[0], uv[1])?, direction)
    }

    /// The [`Self::partials`] on the side of a knot a face keeps, for a face whose boundary runs
    /// along the knot at `uv` in the direction `run`, the face on its left seen from the natural
    /// normal `S_u × S_v`. The spans either side can bend differently, and the one past the
    /// boundary is no part of the face. A knot that crosses the boundary has the face on both
    /// sides: it is read as [`Self::partials`] reads it, so two faces that meet along the boundary
    /// read it alike. `along` is the tangent the caller reads the shape along. The ends of a
    /// direction the spline closes along are a knot too. `None` where no knot runs along the boundary (to rounding, [`KNOT_ROUNDING`]),
    /// where `along` runs along the boundary, where the kept span has no tangent plane, and on any
    /// other surface.
    #[must_use]
    pub fn partials_kept(&self, uv: [f64; 2], run: Vec3, along: Vec3) -> Option<Partials> {
        /// The sine of the angle within which two tangents run along each other.
        const PARALLEL: f64 = 1e-4;
        let EvalSurface::Nurbs(n) = self else {
            return None;
        };
        let (_, su, sv) = self.derivs(uv[0], uv[1])?;
        let (run, along) = (run.normalized()?, along.normalized()?);
        let inwards = su.cross(sv).normalized()?.cross(run).dot(along);
        if inwards.abs() <= PARALLEL {
            return None;
        }
        // The parameter step along the caller's line, turned to run into the face.
        let into = parameter_step(su, sv, along)?.map(|x| x * inwards.signum());
        let [u, v] = n.onto_knots(self.wrap(uv))?;
        let [ku, kv] = [n.knot_at(0, u, into[0]), n.knot_at(1, v, into[1])];
        // The boundary runs along a knot of u where it does not move in u, and the same for v.
        let [ru, rv] = parameter_step(su, sv, run)?;
        let ku = ku.filter(|_| (ru * su.len()).abs() <= PARALLEL);
        let kv = kv.filter(|_| (rv * sv.len()).abs() <= PARALLEL);
        if ku.is_none() && kv.is_none() {
            return None;
        }
        let side = |knot: Option<f64>, x: f64| match knot {
            Some(_) if x < 0.0 => Side::Right,
            _ => Side::Left,
        };
        n.partials(
            [ku.unwrap_or(u), kv.unwrap_or(v)],
            [side(ku, into[0]), side(kv, into[1])],
        )
        .filter(|d| parameter_step(d[1][0], d[0][1], along).is_some())
    }

    /// The partial derivatives at (u, v) up to the fourth order ([`Partials`]), exactly: a closed
    /// spline's parameters wrapped first as in [`EvalSurface::derivs`]. `None` where the surface
    /// cannot be evaluated (a malformed spline, a vanishing weight).
    #[must_use]
    pub fn partials(&self, u: f64, v: f64) -> Option<Partials> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        match self {
            EvalSurface::Plane { origin, du, dv } => tabulate(|i, j| {
                Some(match (i, j) {
                    (0, 0) => *origin + *du * u + *dv * v,
                    (1, 0) => *du,
                    (0, 1) => *dv,
                    _ => Vec3::ZERO,
                })
            }),
            EvalSurface::Nurbs(n) => {
                n.partials(n.onto_knots(self.wrap([u, v]))?, [Side::Left, Side::Left])
            }
            EvalSurface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => {
                let [u, v] = self.wrap([u, v]);
                let (s, a) = if *swap { (v, u) } else { (u, v) };
                let c = profile.derivatives(s, MAX_PARTIAL_ORDER)?;
                let turned = |i: usize, j: usize| -> Option<Vec3> {
                    // The profile's i-th derivative (its point taken about the axis), turned by
                    // the j-th derivative of the rotation.
                    let x = if i == 0 {
                        *c.first()? - *origin
                    } else {
                        *c.get(i)?
                    };
                    let r = rotation_derivative(*axis, x, a, j);
                    Some(if i == 0 && j == 0 {
                        affine(transform, *origin + r)
                    } else {
                        linear(transform, r)
                    })
                };
                tabulate(|i, j| if *swap { turned(j, i) } else { turned(i, j) })
            }
        }
    }
}

/// The `j`-th derivative by the angle `a` of `x` turned by `a` about the unit `axis` (Rodrigues:
/// `x cos a + (axis × x) sin a + axis (axis · x)(1 − cos a)`).
pub(super) fn rotation_derivative(axis: Vec3, x: Vec3, a: f64, j: usize) -> Vec3 {
    let (cos, sin) = trig_derivative(a, j);
    let along = axis * axis.dot(x);
    let constant = if j == 0 { along } else { Vec3::ZERO };
    x * cos + axis.cross(x) * sin - along * cos + constant
}

/// The affine map `m` (row-major 3×4) of a point.
pub(crate) fn affine(m: &[[f64; 4]; 3], p: Vec3) -> Vec3 {
    linear(m, p) + Vec3::new(m[0][3], m[1][3], m[2][3])
}

/// The linear part of `m` applied to a vector.
pub(crate) fn linear(m: &[[f64; 4]; 3], v: Vec3) -> Vec3 {
    let row = |r: &[f64; 4]| r[0] * v.x + r[1] * v.y + r[2] * v.z;
    Vec3::new(row(&m[0]), row(&m[1]), row(&m[2]))
}
