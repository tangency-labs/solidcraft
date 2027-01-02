//! Parameters of points on an [`EvalSurface`], on the evaluator's own surface form: a
//! surface's parameter box and periods, the parameters of a point on it (closed form on a plane,
//! damped Gauss–Newton elsewhere), unwrapping across a period, and its poles.
//!
//! A spline that closes on itself along a direction (its first and last control rows coincide,
//! weights included, and its knots are clamped there: a NURBS cylinder, a fillet ring round a
//! hole's rim) is periodic along it, one active knot interval per period: the record stays as it
//! is, and parameters outside the interval are evaluated a whole number of periods back inside
//! it ([`EvalSurface::derivs`]). So is a revolution along a profile closed on itself (a torus's
//! whole circle).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use super::collapse::collapsed;
use super::spline::{EvalCurve, EvalSurface};
use super::vec::VecExt;
use super::EvalError;
use crate::math::Vec3;

/// The parameter box of a surface and its periods.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Domain {
    /// Bounded ranges (`None`: unbounded, as a plane's).
    pub range: [Option<(f64, f64)>; 2],
    /// Periods (`None`: not periodic).
    pub period: [Option<f64>; 2],
}

/// The parameter box and periods of `s`.
pub fn domain(s: &EvalSurface) -> Domain {
    let tau = std::f64::consts::TAU;
    match s {
        EvalSurface::Plane { .. } => Domain {
            range: [None, None],
            period: [None, None],
        },
        EvalSurface::Nurbs(n) => {
            let range = [s.interval(0), s.interval(1)];
            let [r0, r1] = range;
            let [c0, c1] = n.closed();
            let period = [(r0, c0), (r1, c1)]
                .map(|(r, shut)| r.filter(|_| shut).map(|(a, b)| b - a).filter(|p| *p > 0.0));
            Domain { range, period }
        }
        EvalSurface::Revolved { profile, swap, .. } => {
            let r = profile.interval();
            // A profile closed on itself (a whole circle: a torus as another kernel writes it)
            // is periodic along the profile too.
            let along = r
                .filter(|_| closed_curve(profile))
                .map(|(a, b)| b - a)
                .filter(|p| *p > 0.0);
            let (a, b) = ((r, along), (Some((0.0, tau)), Some(tau)));
            let (u, v) = if *swap { (b, a) } else { (a, b) };
            Domain {
                range: [u.0, v.0],
                period: [u.1, v.1],
            }
        }
    }
}

/// Relative closeness of a spline's first and last control rows that makes it closed: control
/// points within this fraction of the control net's extent, weights within this fraction of
/// their size. Rows written as one (a producer's exact copy) pass; a surface whose ends merely
/// come near each other does not.
const CLOSED: f64 = 1e-9;

/// Whether a spline curve closes on itself: its knots clamped at both ends and its first and
/// last control points the same, weights included ([`closed`] for a curve).
pub fn closed_curve(c: &EvalCurve) -> bool {
    let ctrl = c.ctrl();
    let Some(extent) = net_extent(ctrl) else {
        return false;
    };
    ctrl.len() >= 2
        && clamped(c.degree(), ctrl.len(), c.knots())
        && same_point(ctrl.first(), ctrl.last(), extent)
}

pub use solidcore_nurbs::plan::uv::closed;

fn cartesian(c: &[f64; 4]) -> Option<Vec3> {
    (c[3] != 0.0).then(|| Vec3::new(c[0] / c[3], c[1] / c[3], c[2] / c[3]))
}

/// The diagonal of a control net's box; `None` when a weight vanishes or the net is a point.
fn net_extent(ctrl: &[[f64; 4]]) -> Option<f64> {
    let (mut lo, mut hi) = (
        Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for c in ctrl {
        let p = cartesian(c)?;
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let extent = hi.dist(lo);
    (extent.is_finite() && extent > 0.0).then_some(extent)
}

/// Two control points the same within [`CLOSED`] of the net's extent, weights included.
fn same_point(a: Option<&[f64; 4]>, b: Option<&[f64; 4]>, extent: f64) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            matches!((cartesian(a), cartesian(b)), (Some(p), Some(q)) if p.dist(q) <= CLOSED * extent)
                && (a[3] - b[3]).abs() <= CLOSED * a[3].abs().max(b[3].abs())
        }
        _ => false,
    }
}

/// Knots of degree `p` over `n` control points, clamped at both ends: the spline starts at its
/// first control point and ends at its last, its interval `[k[p], k[n]]` ending on knots of
/// multiplicity `p` within it. The outermost knots (`k[0]`, `k[n + p]`) take no part in the
/// spline over its interval, so they need not repeat: a periodic quadratic circle written with
/// knot multiplicities `1, 2, …, 2, 1` (as some writers do) is clamped.
fn clamped(p: usize, n: usize, k: &[f64]) -> bool {
    let Some(last) = n.checked_add(p) else {
        return false;
    };
    let ends = |r: std::ops::RangeInclusive<usize>| {
        k.get(r)
            .is_some_and(|s| s.windows(2).all(|w| w.first() == w.get(1)))
    };
    p >= 1 && last.checked_add(1) == Some(k.len()) && ends(1..=p) && ends(n..=last - 1)
}

/// How far past an end of the interval, relative to its size, a parameter is still that end:
/// rounding, not a period away.
const WRAP_SLACK: f64 = 1e-12;

/// `x` moved by whole periods `b − a` into `[a, b]` when it lies outside. A parameter a rounding
/// past an end (a pcurve ending on the seam one ulp beyond it) is that end, not moved a period
/// to the other one: a plan's node there would put its triangles across the whole period.
pub(crate) fn wrap_into(x: f64, (a, b): (f64, f64)) -> f64 {
    let period = b - a;
    if (a..=b).contains(&x) || !(period > 0.0) {
        return x;
    }
    let slack = WRAP_SLACK * period.max(a.abs()).max(b.abs());
    if x > b && x - b <= slack {
        return b;
    }
    if x < a && a - x <= slack {
        return a;
    }
    let w = x - ((x - a) / period).floor() * period;
    w.clamp(a, b)
}

impl Domain {
    /// `uv` clamped into the bounded ranges of directions that are not periodic.
    /// Any NaN bound produces NaN in that direction instead of selecting the finite endpoint.
    #[must_use]
    pub fn clamp(&self, uv: [f64; 2]) -> [f64; 2] {
        let mut out = uv;
        for ((x, range), period) in out.iter_mut().zip(self.range).zip(self.period) {
            if let (Some((a, b)), None) = (range, period) {
                *x = if a.is_nan() || b.is_nan() {
                    f64::NAN
                } else {
                    x.clamp(a.min(b), a.max(b))
                };
            }
        }
        out
    }
}

/// Damped Gauss–Newton (Levenberg–Marquardt) for the parameters nearest to `p`, from `start`.
/// Returns the parameters and their distance to `p`.
fn newton(s: &EvalSurface, dom: &Domain, p: Vec3, start: [f64; 2]) -> Option<([f64; 2], f64)> {
    const INITIAL_DAMPING: f64 = 1e-6;
    // Measure convergence in fractions of the intervals only when the two
    // spans differ vastly, so a large u coordinate cannot hide a step in v
    // while ordinary domains keep their exact stopping criterion.
    let [du, dv] = s.spline_spans();
    let skewed_spans = du.min(dv) < INITIAL_DAMPING * du.max(dv);
    let mut uv = dom.clamp(start);
    let (mut q, mut su, mut sv) = s.derivs(uv[0], uv[1])?;
    let mut dist = q.dist(p);
    let mut lambda = INITIAL_DAMPING;
    for _ in 0..60 {
        let r = p - q;
        let (a, b, c) = (su.len2(), su.dot(sv), sv.len2());
        let (g0, g1) = (su.dot(r), sv.dot(r));
        let scale = a + c;
        if !(scale > 0.0) || !scale.is_finite() {
            break;
        }
        // Keep the isotropic step in native parameters. On a long knot
        // interval one column can be so slow that even the minimum damping
        // overwhelms it. Cap its initial damping at its own squared speed only
        // when the knot intervals themselves are skewed, letting later changes
        // of lambda scale both penalties together. A zero column needs a
        // positive pivot to move away from a pole.
        let damp = |x: f64| {
            let weight = if skewed_spans && x > 0.0 {
                scale.min(x / INITIAL_DAMPING)
            } else {
                scale
            };
            x + lambda * weight
        };
        let (a2, c2) = (damp(a), damp(c));
        let det = a2 * c2 - b * b;
        if !(det.abs() > 0.0) {
            break;
        }
        let [u, v] = uv;
        let step_u = (c2 * g0 - b * g1) / det;
        let step_v = (a2 * g1 - b * g0) / det;
        let next @ [nu, nv] = dom.clamp([u + step_u, v + step_v]);
        let Some((nq, nsu, nsv)) = s.derivs(nu, nv) else {
            break;
        };
        let nd = nq.dist(p);
        if nd <= dist {
            let (moved, limit) = if skewed_spans {
                (
                    (nu - u).abs() / du + (nv - v).abs() / dv,
                    1e-15 * (1.0 + nu.abs() / du + nv.abs() / dv),
                )
            } else {
                (
                    (nu - u).abs() + (nv - v).abs(),
                    1e-15 * (1.0 + nu.abs() + nv.abs()),
                )
            };
            (uv, q, su, sv, dist) = (next, nq, nsu, nsv, nd);
            lambda = (lambda * 0.1).max(1e-12);
            if moved <= limit {
                break;
            }
        } else {
            lambda *= 10.0;
            if lambda > 1e8 {
                break;
            }
        }
    }
    Some((uv, dist))
}

/// The grid of surface points [`project`] searches from when it has no hint that converges: up to
/// [`MAX_STARTS`] evaluations of the surface, the same for every point, so a caller projecting
/// many points onto one surface (a face's pcurves, its boundary) keeps one `Starts` for it and
/// the grid is evaluated once, on first use ([`project_with`]).
#[derive(Clone, Debug, Default)]
pub struct Starts(std::sync::OnceLock<Vec<(Vec3, [f64; 2])>>);

/// A cache of the surface's own points: any two are alike.
impl PartialEq for Starts {
    fn eq(&self, _: &Starts) -> bool {
        true
    }
}

impl Starts {
    /// The grid over `dom` ([`starts_along`] in each direction, thinned to [`MAX_STARTS`]):
    /// each start's point and parameters. Empty where a direction is unbounded.
    fn of(&self, s: &EvalSurface, dom: &Domain) -> &[(Vec3, [f64; 2])] {
        self.0.get_or_init(|| {
            let (Some(ru), Some(rv)) = (dom.range[0], dom.range[1]) else {
                return Vec::new();
            };
            let (mut us, mut vs) = (starts_along(s, 0, ru), starts_along(s, 1, rv));
            // Thin the longer list (every other start, its ends kept) until the grid fits.
            while us.len().saturating_mul(vs.len()) > MAX_STARTS {
                let longer = if us.len() >= vs.len() {
                    &mut us
                } else {
                    &mut vs
                };
                let last = longer.last().copied();
                *longer = longer.iter().step_by(2).copied().chain(last).collect();
                longer.dedup();
            }
            let mut grid = Vec::with_capacity(us.len() * vs.len());
            for &u in &us {
                for &v in &vs {
                    if let Some((q, _, _)) = s.derivs(u, v) {
                        grid.push((q, [u, v]));
                    }
                }
            }
            grid
        })
    }
}

/// Parameters of `p` (a point on the surface within `accept`), from `hint` when that
/// converges, else from the best starts of a grid over the surface's domain, as fine as its
/// knot spans ([`starts_along`]).
pub fn project(
    s: &EvalSurface,
    dom: &Domain,
    p: Vec3,
    hint: Option<[f64; 2]>,
    accept: f64,
) -> Option<[f64; 2]> {
    if let EvalSurface::Nurbs(n) = s {
        // The spline keeps one grid, over its own domain: a restricted domain gets its own.
        if *dom == domain(s) {
            return project_with(s, dom, n.starts(), p, hint, accept);
        }
    }
    project_with(s, dom, &Starts::default(), p, hint, accept)
}

/// [`project`] with the grid kept in `starts`, which must have been used with this surface and
/// domain only.
pub fn project_with(
    s: &EvalSurface,
    dom: &Domain,
    starts: &Starts,
    p: Vec3,
    hint: Option<[f64; 2]>,
    accept: f64,
) -> Option<[f64; 2]> {
    if let EvalSurface::Plane { origin, du, dv } = s {
        let r = p - *origin;
        let (a, b, c) = (du.len2(), du.dot(*dv), dv.len2());
        let det = a * c - b * b;
        if !(det.abs() > 0.0) {
            return None;
        }
        let (g0, g1) = (du.dot(r), dv.dot(r));
        let uv = [(c * g0 - b * g1) / det, (a * g1 - b * g0) / det];
        return (uv[0].is_finite() && uv[1].is_finite()).then_some(uv);
    }
    let mut best: Option<([f64; 2], f64)> = None;
    if let Some((uv, d)) = hint.and_then(|h| newton(s, dom, p, h)) {
        if d <= accept {
            return Some(uv);
        }
        best = Some((uv, d));
    }
    if dom.range.iter().any(Option::is_none) {
        return None;
    }
    let grid = starts.of(s, dom);
    if grid.is_empty() {
        return best.filter(|(_, d)| *d <= accept).map(|(uv, _)| uv);
    }
    let by_distance = |a: &(f64, usize), b: &(f64, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
    // Fast path: when `accept.is_finite()`, try the single closest grid point first (exact same
    // tie-break as sorting `near`) so the common case where the nearest start converges avoids
    // allocating and partially sorting up to `MAX_STARTS` entries.
    let mut tried_first: Option<usize> = None;
    if accept.is_finite() {
        let mut first_best: Option<(f64, usize)> = None;
        for (i, (q, _)) in grid.iter().enumerate() {
            let cand = ((*q - p).len2(), i);
            if first_best.is_none_or(|cur| by_distance(&cand, &cur).is_lt()) {
                first_best = Some(cand);
            }
        }
        if let Some((_, idx)) = first_best {
            tried_first = Some(idx);
            if let Some((_, start)) = grid.get(idx) {
                if let Some((uv, d)) = newton(s, dom, p, *start) {
                    if best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((uv, d));
                    }
                }
                if best.is_some_and(|(_, d)| d <= accept) {
                    return best.map(|(uv, _)| uv);
                }
            }
        }
    }
    // The nearest starts first (in grid order where equally near), until one converges within
    // `accept`: where turns of a surface pass close to each other (a thread's root band a tenth
    // of a millimetre from the next turn's), the nearest few can all lie on the wrong turn.
    let mut near: Vec<(f64, usize)> = grid
        .iter()
        .enumerate()
        .map(|(i, (q, _))| ((*q - p).len2(), i))
        .collect();
    if near.len() > NEWTON_STARTS {
        near.select_nth_unstable_by(NEWTON_STARTS, by_distance);
        near.truncate(NEWTON_STARTS);
    }
    near.sort_by(by_distance);
    for (_, i) in &near {
        if tried_first == Some(*i) {
            continue;
        }
        let Some((_, start)) = grid.get(*i) else {
            continue;
        };
        if let Some((uv, d)) = newton(s, dom, p, *start) {
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((uv, d));
            }
        }
        if accept.is_finite() && best.is_some_and(|(_, d)| d <= accept) {
            break;
        }
    }
    best.filter(|(_, d)| *d <= accept).map(|(uv, _)| uv)
}

/// Evenly spaced starts along each direction of [`project`]'s search of the whole surface.
const EVEN_STARTS: usize = 16;
/// Starts per knot span of a direction where the surface has its own knots.
const SPAN_STARTS: usize = 2;
/// Most points of the surface the search measures.
const MAX_STARTS: usize = 1 << 14;
/// Most of them it runs Gauss–Newton from.
const NEWTON_STARTS: usize = 32;

/// The parameters along direction `d` (over `range`) that [`project`] starts from when it has no
/// hint: even steps across the range, and where the surface has its own knots along `d` (a
/// spline's, a revolution's profile's) each span's start and points inside it, so a surface that
/// winds several turns along `d` (a thread's flank, one turn every few spans) is searched on
/// every turn and a point is never taken to the turn beside its own.
fn starts_along(s: &EvalSurface, d: usize, (a, b): (f64, f64)) -> Vec<f64> {
    let knots = match s {
        EvalSurface::Plane { .. } => None,
        EvalSurface::Nurbs(n) => n.knots().get(d).map(Vec::as_slice),
        EvalSurface::Revolved { profile, swap, .. } => {
            (usize::from(*swap) == d).then_some(profile.knots())
        }
    };
    let (lo, hi) = (a.min(b), a.max(b));
    let mut out: Vec<f64> = (0..=EVEN_STARTS)
        .map(|k| a + (b - a) * k as f64 / EVEN_STARTS as f64)
        .collect();
    if let Some(knots) = knots {
        let inside = knots.iter().copied().filter(|k| *k > lo && *k < hi);
        let mut ends: Vec<f64> = std::iter::once(lo)
            .chain(inside)
            .chain(std::iter::once(hi))
            .collect();
        ends.dedup();
        for w in ends.windows(2).take(MAX_STARTS) {
            let (Some(&k0), Some(&k1)) = (w.first(), w.get(1)) else {
                continue;
            };
            out.extend(
                (0..SPAN_STARTS).map(|j| k0 + (k1 - k0) * (j as f64 + 0.5) / SPAN_STARTS as f64),
            );
            out.push(k0);
        }
    }
    out.retain(|x| x.is_finite());
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

/// `x` moved by whole periods to lie within half a period of `near`.
pub fn unwrap(x: f64, near: f64, period: Option<f64>) -> f64 {
    match period {
        Some(p) if p > 0.0 => x - ((x - near) / p).round() * p,
        _ => x,
    }
}

/// Whether `s` is collapsed along direction `d` (0: u, 1: v) at `uv`: a pole, where moving
/// along `d` does not move the point ([`super::collapse::collapse`] at no reach). Refused with
/// a typed error where that cannot be decided, and for `d` past v.
pub fn degenerate(s: &EvalSurface, uv: [f64; 2], d: usize) -> Result<bool, EvalError> {
    collapsed(s, uv, d, 0.0)
}

/// [`degenerate`], or collapsed to within `reach` mm: moving along `d` across the iso-line's
/// whole range moves the point by no more than `reach`, certified ([`super::collapse`]): a
/// boundary point on a patch side collapsed to within a tolerance, not to a point, where its
/// parameter along `d` is as free as at a pole.
pub fn degenerate_within(
    s: &EvalSurface,
    uv: [f64; 2],
    d: usize,
    reach: f64,
) -> Result<bool, EvalError> {
    collapsed(s, uv, d, reach)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_clamping_propagates_two_nan_bounds_in_each_direction() {
        for bad in 0..2 {
            let mut dom = Domain {
                range: [Some((0.0, 1.0)), Some((-2.0, 2.0))],
                period: [None, None],
            };
            dom.range[bad] = Some((f64::NAN, f64::NAN));
            let actual = dom.clamp([3.0, -3.0]);
            assert!(actual[bad].is_nan());
            assert_eq!(actual[1 - bad], [1.0, -2.0][1 - bad]);
        }
        let dom = Domain {
            range: [Some((f64::NAN, f64::NAN)); 2],
            period: [None, None],
        };
        assert!(dom.clamp([0.5, 0.5]).iter().all(|x| x.is_nan()));
    }

    #[test]
    fn domain_clamping_propagates_one_nan_bound_in_each_direction() {
        for bad in 0..2 {
            for range in [(f64::NAN, 2.0), (-2.0, f64::NAN)] {
                let mut dom = Domain {
                    range: [Some((0.0, 1.0)), Some((-2.0, 2.0))],
                    period: [None, None],
                };
                dom.range[bad] = Some(range);
                let actual = dom.clamp([3.0, -3.0]);
                assert!(actual[bad].is_nan(), "{bad}: {range:?} gave {actual:?}");
                assert_eq!(actual[1 - bad], [1.0, -2.0][1 - bad]);
            }
        }
    }

    #[test]
    fn domain_clamping_retains_valid_and_unclamped_ranges() {
        let mut dom = Domain {
            range: [Some((2.0, -2.0)), Some((0.0, 1.0))],
            period: [None, None],
        };
        assert_eq!(dom.clamp([3.0, -3.0]), [2.0, 0.0]);
        assert_eq!(dom.clamp([-3.0, 3.0]), [-2.0, 1.0]);
        assert_eq!(dom.clamp([0.5, 0.5]), [0.5, 0.5]);

        dom.range = [None, Some((f64::NAN, f64::NAN))];
        dom.period = [None, Some(1.0)];
        assert_eq!(dom.clamp([3.0, -3.0]), [3.0, -3.0]);

        dom.range = [Some((f64::NAN, 2.0)), Some((-2.0, f64::NAN))];
        dom.period = [None, None];
        assert!(dom.clamp([3.0, -3.0]).iter().all(|x| x.is_nan()));
        dom.range = [Some((f64::NEG_INFINITY, f64::INFINITY)); 2];
        assert_eq!(dom.clamp([3.0, -3.0]), [3.0, -3.0]);
    }

    #[test]
    fn closure_rejects_impossible_degrees_without_overflowing() {
        let knots = [vec![0.0, 0.0, 0.5, 1.0, 1.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]];
        let mut ctrl = Vec::new();
        for y in [0.0, 1.0, 0.0] {
            for x in [0.0, 1.0, 0.0] {
                ctrl.push([x, y, 0.0, 1.0]);
            }
        }
        assert_eq!(closed([1, 1], &knots, [3, 3], &ctrl), [true, true]);
        for degree in [usize::MAX, usize::MAX - 1, usize::MAX - 2, usize::MAX - 3] {
            assert_eq!(closed([degree, 1], &knots, [3, 3], &ctrl), [false, true]);
            assert_eq!(closed([1, degree], &knots, [3, 3], &ctrl), [true, false]);
            assert_eq!(
                closed([degree, degree], &knots, [3, 3], &ctrl),
                [false, false]
            );
        }
    }

    fn cylinder() -> EvalSurface {
        EvalSurface::Revolved {
            profile: EvalCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![[3.0, 0.0, 0.0, 1.0], [3.0, 0.0, 4.0, 1.0]],
            ),
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            swap: false,
        }
    }

    #[test]
    fn projection_can_leave_a_pole_along_the_nonzero_tangent() {
        // S = (uv, v, 0). At v = 0 the u column vanishes.
        let s = EvalSurface::nurbs(
            [1, 1],
            [vec![0., 0., 1., 1.], vec![0., 0., 1., 1.]],
            [2, 2],
            vec![
                [0., 0., 0., 1.],
                [0., 0., 0., 1.],
                [0., 1., 0., 1.],
                [1., 1., 0., 1.],
            ],
        );
        let p = Vec3::new(0.25, 0.5, 0.);
        let (_, distance) = newton(&s, &domain(&s), p, [0.5, 0.]).unwrap();
        assert!(distance < 1e-12);
    }

    #[test]
    fn projects_points_back_to_their_parameters() {
        let s = cylinder();
        let dom = domain(&s);
        for &(u, v) in &[(0.1, 0.2), (0.5, 3.0), (0.9, 6.0), (0.0, 1.0)] {
            let (p, _) = s.eval(u, v).unwrap();
            let Some(uv) = project(&s, &dom, p, None, 1e-9) else {
                panic!("projects")
            };
            let (q, _) = s.eval(uv[0], uv[1]).unwrap();
            assert!(q.dist(p) < 1e-9);
            assert!((uv[0] - u).abs() < 1e-9);
        }
        // Off the surface by more than `accept`: no parameters.
        assert!(project(&s, &dom, Vec3::new(5.0, 0.0, 1.0), None, 1e-3).is_none());
    }

    /// A quadratic spline round a square in u (first and last columns the same), straight
    /// up in v, `last` moving its last u column.
    fn ring(last: [f64; 4], u_knots: Vec<f64>) -> EvalSurface {
        let around = [
            [2.0, 0.0, 0.0, 1.0],
            [2.0, 2.0, 0.0, 1.0],
            [-2.0, 2.0, 0.0, 1.0],
            [-2.0, -2.0, 0.0, 1.0],
            [2.0, -2.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
        ];
        let mut ctrl = Vec::new();
        for z in [0.0, 3.0] {
            for (i, c) in around.iter().enumerate() {
                let c = if i == around.len() - 1 {
                    [
                        c[0] + last[0],
                        c[1] + last[1],
                        c[2] + last[2],
                        c[3] + if z == 0.0 { last[3] } else { 0.0 },
                    ]
                } else {
                    *c
                };
                ctrl.push([c[0] * c[3], c[1] * c[3], (c[2] + z) * c[3], c[3]]);
            }
        }
        EvalSurface::nurbs([2, 1], [u_knots, vec![0.0, 0.0, 1.0, 1.0]], [6, 2], ctrl)
    }

    #[test]
    fn proportional_ring_weights_preserve_the_net_and_wrap_both_ways() {
        let knots = vec![0., 0., 0., 0.25, 0.5, 0.75, 1., 1., 1.];
        let EvalSurface::Nurbs(ring) = ring([0.; 4], knots.clone()) else {
            panic!("a spline")
        };
        let ctrl = ring.ctrl();
        for (factor, scale) in [(1. + 1e-6, 1.), (0.5, 8.), (2., 0.125)] {
            let mut net = ctrl.to_vec();
            for (i, h) in net.iter_mut().enumerate() {
                let w = if i % 6 == 5 { factor * scale } else { scale };
                *h = h.map(|x| x * w);
            }
            let s = EvalSurface::nurbs(
                [2, 1],
                [knots.clone(), vec![0., 0., 1., 1.]],
                [6, 2],
                net.clone(),
            );
            let EvalSurface::Nurbs(kept) = &s else {
                unreachable!()
            };
            assert_eq!(kept.ctrl(), net.as_slice());
            let dom = domain(&s);
            assert_eq!(dom.period, [Some(1.), None]);
            for (u, outside) in [(0.02, 1.02), (0.98, -0.02)] {
                let p = s.derivs(u, 0.4).unwrap().0;
                assert!(s.derivs(outside, 0.4).unwrap().0.dist(p) < 1e-12);
                let uv = project(&s, &dom, p, Some([1. - u, 0.4]), 1e-9).unwrap();
                assert!((unwrap(uv[0], u, dom.period[0]) - u).abs() < 1e-9);
                assert!((uv[1] - 0.4).abs() < 1e-9);
            }
            // Keep the Cartesian endpoint fixed but spoil the common ratio.
            net[5] = net[5].map(|x| x * (1. + 2e-9));
            assert_eq!(
                closed([2, 1], &[knots.clone(), vec![0., 0., 1., 1.]], [6, 2], &net),
                [false; 2]
            );
        }
    }

    #[test]
    fn a_spline_closed_on_itself_is_periodic_over_its_knot_interval() {
        let clamped = || vec![0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0];
        let s = ring([0.0; 4], clamped());
        let EvalSurface::Nurbs(n) = &s else {
            panic!("a spline")
        };
        assert_eq!(
            closed(n.degree(), n.knots(), n.count(), n.ctrl()),
            [true, false]
        );
        assert_eq!(
            n.closed(),
            [true, false],
            "the constructor keeps what the test finds"
        );
        assert_eq!(domain(&s).period, [Some(1.0), None]);
        // A period away is the same point; inside the interval nothing moves.
        for (u, inside) in [(1.25, 0.25), (-0.25, 0.75), (3.6, 0.6)] {
            let (Some(a), Some(b)) = (s.derivs(u, 0.4), s.derivs(inside, 0.4)) else {
                panic!("evaluates")
            };
            assert!(
                a.0.dist(b.0) < 1e-12 && a.1.dist(b.1) < 1e-12,
                "{u}: {a:?} {b:?}"
            );
        }
        assert_eq!(s.wrap([1.0, 0.5]), [1.0, 0.5]);
        assert_eq!(s.wrap([1.25, 2.0]), [0.25, 2.0]);
        // A rounding past an end is that end, not the other one a period away.
        assert_eq!(s.wrap([1.0 + f64::EPSILON, 0.5]), [1.0, 0.5]);
        assert_eq!(s.wrap([-1e-17, 0.5]), [0.0, 0.5]);
        // Projection finds a point near the seam from either side.
        let p = s.derivs(0.02, 0.5).map_or(Vec3::ZERO, |d| d.0);
        let dom = domain(&s);
        let Some(q) = project(&s, &dom, p, Some([0.98, 0.5]), 1e-9) else {
            panic!("projects")
        };
        assert!(
            (unwrap(q[0], 0.98, dom.period[0]) - 1.02).abs() < 1e-9,
            "{q:?}"
        );
        // Knots whose outermost values do not repeat, as some writers write a periodic circle:
        // the interval still ends on knots of multiplicity 2, so the spline is closed there.
        let outer_once = ring(
            [0.0; 4],
            vec![-0.25, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.25],
        );
        assert_eq!(domain(&outer_once).period, [Some(1.0), None]);
        // Ends that only come near each other, a weight that differs, or unclamped knots: open,
        // and evaluated past the interval as before (the end span continued).
        for (what, open) in [
            ("ends apart", ring([0.0, 1e-6, 0.0, 0.0], clamped())),
            ("weights differ", ring([0.0, 0.0, 0.0, 1e-6], clamped())),
            (
                "unclamped",
                ring(
                    [0.0; 4],
                    vec![-0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5],
                ),
            ),
        ] {
            assert_eq!(domain(&open).period, [None, None], "{what}");
            assert_eq!(open.wrap([1.25, 0.5]), [1.25, 0.5], "{what}");
        }
    }

    /// A revolution of a whole circle (a torus, the profile a rational quadratic closed on
    /// itself) is periodic along the profile too, over its knot interval; a cylinder's line
    /// profile is not.
    #[test]
    fn a_revolution_of_a_closed_profile_is_periodic_along_it() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        // The circle of radius 1 about (3, 0, 0) in the xz plane, four quarter arcs.
        let pts = [
            [4.0, 0.0],
            [4.0, 1.0],
            [3.0, 1.0],
            [2.0, 1.0],
            [2.0, 0.0],
            [2.0, -1.0],
            [3.0, -1.0],
            [4.0, -1.0],
            [4.0, 0.0],
        ];
        let ctrl: Vec<[f64; 4]> = pts
            .iter()
            .enumerate()
            .map(|(i, [x, z])| {
                let wt = if i % 2 == 1 { w } else { 1.0 };
                [x * wt, 0.0, z * wt, wt]
            })
            .collect();
        let knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        for swap in [false, true] {
            let s = EvalSurface::Revolved {
                profile: EvalCurve::new(2, knots.clone(), ctrl.clone()),
                origin: Vec3::ZERO,
                axis: Vec3::Z,
                transform: [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
                swap,
            };
            let (along, around) = if swap { (1, 0) } else { (0, 1) };
            let dom = domain(&s);
            assert_eq!(
                (dom.period[along], dom.period[around]),
                (Some(1.0), Some(std::f64::consts::TAU)),
                "swap {swap}"
            );
            let at = |t: f64, a: f64| if swap { [a, t] } else { [t, a] };
            let wrapped = s.wrap(at(1.3, 0.4));
            assert!(
                (wrapped[along] - 0.3).abs() < 1e-12 && wrapped[around] == 0.4,
                "swap {swap}: {wrapped:?}"
            );
            assert_eq!(
                s.wrap(at(0.3, 7.0)),
                at(0.3, 7.0),
                "the angle is left alone"
            );
            let (Some(p), Some(q)) = (
                s.derivs(at(1.3, 0.4)[0], at(1.3, 0.4)[1]),
                s.derivs(at(0.3, 0.4)[0], at(0.3, 0.4)[1]),
            ) else {
                panic!("evaluates")
            };
            assert!(p.0.dist(q.0) < 1e-12, "swap {swap}: {p:?} {q:?}");
        }
        assert_eq!(
            domain(&cylinder()).period,
            [None, Some(std::f64::consts::TAU)]
        );
    }

    #[test]
    fn unwraps_across_the_period() {
        let tau = std::f64::consts::TAU;
        assert!((unwrap(0.1, tau - 0.1, Some(tau)) - (tau + 0.1)).abs() < 1e-12);
        assert_eq!(unwrap(0.1, 6.0, None), 0.1);
    }

    #[test]
    fn project_cached_nurbs_starts_and_nearest_fast_path_match_fresh() {
        // Bi-quadratic curved NURBS patch: verify cached `Nurbs::starts()` + single-nearest
        // fast path in `project_with` produce bit-identical UV to fresh `Starts::default()`.
        let knots = [
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        ];
        let mut ctrl = Vec::with_capacity(9);
        for iv in 0..3 {
            let v = f64::from(iv) * 0.5;
            for iu in 0..3 {
                let u = f64::from(iu) * 0.5;
                let z = 0.4 * (u - 0.5) * (u - 0.5) - 0.3 * (v - 0.5) * (v - 0.5) + 0.15 * u * v;
                ctrl.push([u * 10.0, v * 10.0, z * 10.0, 1.0]);
            }
        }
        let s = EvalSurface::nurbs([2, 2], knots, [3, 3], ctrl);
        let dom = domain(&s);
        for &(u, v, dz) in &[
            (0.12, 0.87, 0.0),
            (0.53, 0.41, 1e-5),
            (0.95, 0.05, -2e-4),
            (0.31, 0.69, 0.25),
        ] {
            let (base, _, _) = s.derivs(u, v).expect("evaluates");
            let p = Vec3::new(base.x, base.y, base.z + dz);
            for accept in [1e-3, 1e-6, f64::INFINITY] {
                let via_cached = project(&s, &dom, p, None, accept);
                let fresh_starts = Starts::default();
                let via_fresh = project_with(&s, &dom, &fresh_starts, p, None, accept);
                assert_eq!(
                    via_cached.map(|q| [q[0].to_bits(), q[1].to_bits()]),
                    via_fresh.map(|q| [q[0].to_bits(), q[1].to_bits()]),
                    "mismatch at ({u}, {v}, dz={dz}, accept={accept})"
                );
            }
        }
    }

    /// The spline's kept grid covers its own domain only: a projection over a corner of it
    /// first must not leave a later whole-domain projection with that corner's starts.
    #[test]
    fn a_restricted_projection_does_not_narrow_the_kept_grid() {
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let ctrl = vec![
            [0.0, 0.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
            [0.0, 10.0, 0.0, 1.0],
            [10.0, 10.0, 5.0, 1.0],
        ];
        let s = EvalSurface::nurbs([1, 1], knots, [2, 2], ctrl);
        let full = domain(&s);
        let corner = Domain {
            range: [Some((0.0, 0.0)), Some((0.0, 0.0))],
            period: full.period,
        };
        let kept =
            |s: &EvalSurface| matches!(s, EvalSurface::Nurbs(n) if n.starts().0.get().is_some());
        let off = Vec3::new(3.0, 4.0, 1.0);
        let _ = project(&s, &corner, off, None, 1e-12);
        assert!(
            !kept(&s),
            "a corner's grid is not kept for the whole spline"
        );
        let (far, _, _) = s.derivs(0.9, 0.8).expect("evaluates");
        let fresh = project_with(&s, &full, &Starts::default(), far, None, 1e-9);
        assert!(fresh.is_some());
        assert_eq!(project(&s, &full, far, None, 1e-9), fresh);
        assert!(kept(&s), "the whole domain's grid is kept");
    }
}
