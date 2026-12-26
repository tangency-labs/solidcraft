//! A clamped B-spline curve with knots taken out until it has at most a given number of control
//! points, within a budget of the kernel's certified bounds.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`reduce_to_points`] | none     |
//! | [`Reduction`]        | none     |
//! | [`without_smooth_joints`] | none |
//!
//! Knots are taken out greedily, the one whose removal moves the curve least first, as that is
//! judged by the removal's own bound, [`Curve::remove_knot_max_err_of`] (`N_CrvRemoveKnotMaxErr`):
//! the removal changes one control point of the curve with the knot put back, by that distance, and
//! the basis functions are non-negative and sum to one, so the curve moves nowhere by more. The move
//! is that distance times the peak of the basis function, which is less than one, so the bound
//! overstates it, and a gate on it would refuse a curve the budget allows. It orders the removals;
//! the budget is held by the one comparison that follows, of the result with the original by
//! [`certified_distance`]. That is the bound returned, within the budget or past it. Fewer
//! removals are not tried when it is past: they leave more points than the cap, so they cannot
//! reach it either.
//!
//! Cost: the knots and points are a linked list, a removal is made on the dozen or so points
//! around the knot, and it changes the bound only of the removals within `3 degree + 4` places of
//! it, which are found again; a bound that comes out the same keeps its place in the heap of the
//! bounds, and the heap is cleared of the places that no longer count when they outnumber the
//! units. A removal is made with no tolerance, so the kernel does not search for the basis
//! maximum its own check would weigh. `n` removals at most, each a constant number of bounds and
//! heap steps of `O(log n)`, and one certified comparison, `O(n log n)` ([`certified_distance`]).
//! Measured on a helix trace (release build), 16801, 50401 and 100801 points take 0.08 s, 0.30 s
//! and 0.67 s to come down to 4096, about `n^1.2`.

use crate::error::{Result, SolidError};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_deviation::{certified_distance, certified_rational_distance_by_span};
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const OP: &str = "nurbs::crv_reduce::reduce_to_points";

/// The tangent angle (the sine of it, for the small angles that matter) past which the two sides
/// of a joint held `degree` times meet at a corner, not a smooth join a knot may be taken out of.
const CORNER: f64 = 1e-3;

/// What [`reduce_to_points`] came to.
#[derive(Clone, Debug)]
pub enum Reduction {
    /// The cap is reached within the budget.
    Reached {
        /// The curve after the removals made, with at most the number of control points asked
        /// for.
        curve: Curve,
        /// How far `curve` is from the original, everywhere: the kernel's certified bound
        /// ([`certified_distance`]), within the budget.
        bound: f64,
    },
    /// The cap is reached, but the curve that reaches it is further from the original than the
    /// budget.
    PastBudget {
        /// The kernel's certified bound ([`certified_distance`]) of how far the curve with all
        /// the removals made is from the original, past the budget.
        bound: f64,
    },
    /// No knot is left that may be taken out (corners, knots whose removal would move a point
    /// held, and knots the kernel does not remove) before the cap is reached.
    TooFewKnots {
        /// The control points left when no removal is.
        left: usize,
    },
}

const NONE: usize = usize::MAX;

/// The knots and control points of a clamped curve as a list of units, the `i`-th knot with the
/// `i`-th control point (the last `degree + 1` knots, equal to `last`, are not held).
struct Chain {
    degree: usize,
    first: f64,
    last: f64,
    knot: Vec<f64>,
    point: Vec<CPoint>,
    prev: Vec<usize>,
    next: Vec<usize>,
    alive: Vec<bool>,
    version: Vec<u32>,
    /// The bound of the unit's entry in the heap that counts, if one does.
    queued: Vec<Option<f64>>,
}

/// The units around one, as a curve's own arrays: `r` is where the unit is in them.
struct Window {
    points: Vec<CPoint>,
    knots: Vec<f64>,
    r: usize,
}

/// A heap key: the bound, least first.
#[derive(PartialEq)]
struct Key(f64);

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

type Heap = BinaryHeap<(Reverse<Key>, Reverse<usize>, u32)>;

impl Chain {
    fn new(c: &Curve) -> Option<Self> {
        let (points, knots, degree) = (c.cpts(), c.knots(), c.degree());
        let units = points.len();
        let (first, last) = c.param_bounds();
        let tail = knots.get(units..)?;
        if degree == 0
            || knots.len() != units + degree + 1
            || tail.iter().any(|k| *k != last)
            || knots.get(..=degree)?.iter().any(|k| *k != first)
            || !knots.iter().all(|k| k.is_finite())
        {
            return None;
        }
        Some(Self {
            degree,
            first,
            last,
            knot: knots.get(..units)?.to_vec(),
            point: points.to_vec(),
            prev: (0..units)
                .map(|i| i.checked_sub(1).unwrap_or(NONE))
                .collect(),
            next: (0..units)
                .map(|i| if i + 1 < units { i + 1 } else { NONE })
                .collect(),
            alive: vec![true; units],
            version: vec![0; units],
            queued: vec![None; units],
        })
    }

    /// The units around `x`, `2 degree + 4` before it and as many after it.
    fn window(&self, x: usize) -> Option<Window> {
        let p = self.degree;
        let pad = 2 * p + 4;
        let (mut start, mut r) = (x, 0);
        while r < pad && *self.prev.get(start)? != NONE {
            start = *self.prev.get(start)?;
            r += 1;
        }
        let want = r + pad + 1 + p + 1;
        let mut units = Vec::new();
        let mut at = start;
        while at != NONE && units.len() < want {
            units.push(at);
            at = *self.next.get(at)?;
        }
        let (points, mut knots): (Vec<CPoint>, Vec<f64>) = if units.len() >= want {
            let keep = r + pad + 1;
            let pts = units.get(..keep)?;
            let ks = units.get(..keep + p + 1)?;
            (
                pts.iter()
                    .filter_map(|u| self.point.get(*u).copied())
                    .collect(),
                ks.iter()
                    .filter_map(|u| self.knot.get(*u).copied())
                    .collect(),
            )
        } else {
            (
                units
                    .iter()
                    .filter_map(|u| self.point.get(*u).copied())
                    .collect(),
                units
                    .iter()
                    .filter_map(|u| self.knot.get(*u).copied())
                    .collect(),
            )
        };
        knots.resize(points.len() + p + 1, self.last);
        Some(Window { points, knots, r })
    }

    /// The own bound of removing the knot of `x`, one copy; `None` when it is not one to take out:
    /// not the last copy of its value, not inside the domain, a corner, or a bound that is not a
    /// number.
    fn bound(&self, x: usize) -> Option<(f64, usize)> {
        #[cfg(test)]
        work::count(|w| w.bounds += 1);
        let p = self.degree;
        let w = self.window(x)?;
        let (&t, &after) = (w.knots.get(w.r)?, w.knots.get(w.r + 1)?);
        if !(t > self.first && t < self.last && t < after) {
            return None;
        }
        let mut s = 1;
        while s <= p && w.r >= s && w.knots.get(w.r - s) == Some(&t) {
            s += 1;
        }
        if s > p || w.r < p + 1 || (s == p && is_corner(&w.points, w.r, p)) {
            return None;
        }
        let b = Curve::remove_knot_max_err_of(&w.points, &w.knots, p, w.r, s).ok()?;
        (!b.is_nan()).then_some((b, s))
    }

    /// Takes one copy of the knot of `x` out, on the units around it; the unit before it when that
    /// is done, `None` when the kernel removes nothing, or it would move the curve at a parameter of
    /// `held` by more than rounding (and a billionth of the budget).
    fn remove(&mut self, x: usize, s: usize, held: &[f64], budget: f64) -> Option<usize> {
        #[cfg(test)]
        work::count(|w| w.removals += 1);
        let p = self.degree;
        let w = self.window(x)?;
        let t = *w.knots.get(w.r)?;
        let win = Curve::new(w.points.clone(), p, w.knots.clone()).ok()?;
        // no tolerance: the removal's own check is not wanted, `held` and the certified
        // comparison hold the curve
        let done = win.remove_knot(t, 1, f64::INFINITY).ok()?;
        if done.removed != 1 {
            return None;
        }
        let (a, b) = (w.r.checked_sub(p)?, w.r.checked_sub(s)?);
        let piece = done.curve.cpts().get(a..b)?.to_vec();
        if piece.len() + 1 != b + 1 - a
            || !piece
                .iter()
                .all(|q| q.x.is_finite() && q.y.is_finite() && q.z.is_finite())
        {
            return None;
        }
        // the curves differ only between the first and last knot of the points moved
        let (lo, hi) = (*w.knots.get(a)?, *w.knots.get(b + p + 1)?);
        for &h in held.iter().filter(|h| **h >= lo && **h <= hi) {
            let (Ok(u), Ok(v)) = (win.eval(h, Side::Left), done.curve.eval(h, Side::Left)) else {
                return None;
            };
            let size = [u.x, u.y, u.z, v.x, v.y, v.z]
                .iter()
                .fold(0.0_f64, |m, c| m.max(c.abs()));
            let moved = norm([u.x - v.x, u.y - v.y, u.z - v.z]);
            if moved.is_nan() || moved > 1e-9 * budget + 64.0 * f64::EPSILON * size {
                return None;
            }
        }
        // the units from `r - degree` to the one before the knot's take the points that are left
        let mut units = vec![x];
        for _ in 0..p {
            units.push(*self.prev.get(*units.last()?)?);
        }
        units.reverse();
        for (i, unit) in units.iter().enumerate().take(units.len() - 1) {
            let new = if i < piece.len() {
                *piece.get(i)?
            } else {
                *self.point.get(*units.get(i + 1)?)?
            };
            *self.point.get_mut(*unit)? = new;
        }
        let (before, after) = (*self.prev.get(x)?, *self.next.get(x)?);
        *self.alive.get_mut(x)? = false;
        *self.next.get_mut(before)? = after;
        if let Some(p) = self.prev.get_mut(after) {
            *p = before;
        }
        Some(before)
    }

    /// The bounds of the removals near `from` (the unit before one taken out), found again.
    fn refresh(&mut self, from: usize, heap: &mut Heap) {
        let p = self.degree;
        let mut at = from;
        for _ in 0..2 * p + 2 {
            match self.prev.get(at) {
                Some(&b) if b != NONE => at = b,
                _ => break,
            }
        }
        for _ in 0..3 * p + 5 {
            self.push(at, heap);
            match self.next.get(at) {
                Some(&n) if n != NONE => at = n,
                _ => break,
            }
        }
    }

    /// Puts the removal of the knot of `x` in the heap with its bound found again. A bound that
    /// is the same as the one in the heap leaves that entry (it pops where a new one would); any
    /// other makes it stale.
    fn push(&mut self, x: usize, heap: &mut Heap) {
        let fresh = self.bound(x).map(|(b, _)| b);
        let Some(queued) = self.queued.get_mut(x) else {
            return;
        };
        if fresh.map(f64::to_bits) == queued.map(f64::to_bits) {
            return;
        }
        *queued = fresh;
        if let Some(v) = self.version.get_mut(x) {
            *v = v.wrapping_add(1);
            if let Some(b) = fresh {
                heap.push((Reverse(Key(b)), Reverse(x), *v));
            }
        }
        // the stale entries cleared once they outnumber the units, so the heap stays within
        // twice the units and each entry is cleared once: constant time a push
        if heap.len() > 2 * self.version.len() + 64 {
            heap.retain(|(_, Reverse(x), v)| {
                self.version.get(*x) == Some(v) && self.alive.get(*x) == Some(&true)
            });
        }
    }

    /// Whether the entry of `x` with `version`, just popped, counts; it is no longer queued.
    fn take(&mut self, x: usize, version: u32) -> bool {
        if self.alive.get(x) != Some(&true) || self.version.get(x) != Some(&version) {
            return false;
        }
        if let Some(q) = self.queued.get_mut(x) {
            *q = None;
        }
        true
    }

    fn curve(&self) -> Option<Curve> {
        let (mut points, mut knots) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at != NONE {
            points.push(*self.point.get(at)?);
            knots.push(*self.knot.get(at)?);
            at = *self.next.get(at)?;
        }
        knots.extend(std::iter::repeat_n(self.last, self.degree + 1));
        Curve::new(points, self.degree, knots).ok()
    }
}

/// `curve` with knots taken out, the cheapest first, until it has at most `cap` control points
/// ([`Reduction::Reached`], within `budget` of `curve` everywhere), with the certified distance of
/// that curve when it is past `budget` ([`Reduction::PastBudget`]), or the points left when no
/// removal is left first ([`Reduction::TooFewKnots`]). A curve with at most `cap` points is
/// reached as it is, bound 0.
///
/// A knot is left in where the curve has a corner (held as many times as the degree, whose two
/// sides meet at more than [`CORNER`]; held more than that), and where taking it out would move
/// the curve at a parameter of `keep` or at an end of its domain by more than rounding.
///
/// # Errors
///
/// `InvalidInput` for a `budget` that is not finite and positive, or a curve that is rational or
/// not clamped; those of [`certified_distance`].
pub fn reduce_to_points(orig: Curve, cap: usize, budget: f64, keep: &[f64]) -> Result<Reduction> {
    if !budget.is_finite() || budget <= 0.0 {
        return Err(SolidError::invalid_input(
            OP,
            "a budget that is not finite and positive",
        ));
    }
    if orig.is_rational() {
        return Err(SolidError::invalid_input(OP, "a rational curve"));
    }
    let Some(mut chain) = Chain::new(&orig) else {
        return Err(SolidError::invalid_input(OP, "a curve that is not clamped"));
    };
    let held: Vec<f64> = keep
        .iter()
        .copied()
        .chain([chain.first, chain.last])
        .filter(|t| *t >= chain.first && *t <= chain.last)
        .collect();
    let need = orig.cpts().len().saturating_sub(cap);
    let mut heap = Heap::new();
    for x in 0..orig.cpts().len() {
        chain.push(x, &mut heap);
    }
    let mut removed = 0usize;
    while removed < need {
        let Some((Reverse(_), Reverse(x), version)) = heap.pop() else {
            break;
        };
        if !chain.take(x, version) {
            continue;
        }
        let Some((_, s)) = chain.bound(x) else {
            continue;
        };
        if let Some(before) = chain.remove(x, s, &held, budget) {
            removed += 1;
            chain.refresh(before, &mut heap);
        }
    }
    if removed < need {
        return Ok(Reduction::TooFewKnots {
            left: orig.cpts().len() - removed,
        });
    }
    if removed == 0 {
        return Ok(Reduction::Reached {
            curve: orig,
            bound: 0.0,
        });
    }
    let Some(cur) = chain.curve() else {
        return Err(SolidError::invalid_input(
            OP,
            "a curve whose knots and points, with the removals made, the kernel does not take",
        ));
    };
    #[cfg(test)]
    work::count(|w| w.comparisons += 1);
    let bound = certified_distance(&orig, &cur)?;
    Ok(if bound <= budget {
        Reduction::Reached { curve: cur, bound }
    } else {
        Reduction::PastBudget { bound }
    })
}

/// Whether the knot at `r` of the points `pw`, held `degree` times, is at a corner: the two sides
/// of the joint are not smooth ([`CORNER`]) or one has no length.
fn is_corner(pw: &[CPoint], r: usize, degree: usize) -> bool {
    let at = |i: usize| pw.get(i).map(|p| [p.x, p.y, p.z]);
    let sides = r.checked_sub(degree).and_then(|j| {
        let (a, b, c) = (at(j.checked_sub(1)?)?, at(j)?, at(j + 1)?);
        Some((sub(b, a), sub(c, b)))
    });
    let Some((l, r)) = sides else { return true };
    let (nl, nr) = (norm(l), norm(r));
    if nl.is_nan() || nr.is_nan() || nl <= 0.0 || nr <= 0.0 {
        return true;
    }
    let dot = l[0] * r[0] + l[1] * r[1] + l[2] * r[2];
    let cross = [
        l[1] * r[2] - l[2] * r[1],
        l[2] * r[0] - l[0] * r[2],
        l[0] * r[1] - l[1] * r[0],
    ];
    dot <= 0.0 || norm(cross) / (nl * nr) > CORNER
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// `orig` (a clamped curve, rational or not) with the joints it does not need taken out, and the
/// largest sum of the certified bounds of the removals that moved any one of its spans (0 where
/// it moved nowhere): at each of its joints (a knot held as many times as its degree,
/// [`crate::nurbs::knots::joints`]) copies of the knot are removed one at a time
/// ([`Curve::remove_knot`], with no tolerance of its own) while every point of the curve stays
/// within `tol` of where it was.
///
/// Each removal is certified on the part of the curve it can move, not the whole curve: the
/// stretch between the nearest knots on either side held as many times as the degree (or the
/// curve's ends). Such a knot cuts the curve exactly (the control point there lies on it, and the
/// two sides share no other), so the stretch before and after the removal is the curve's own
/// control points and knots between them, with no arithmetic; the removal is taken as kept to
/// that stretch when every control point and knot outside it comes out the same, bit for bit
/// (checked; else the whole curves are compared). The bound is [`certified_distance`], or for a
/// rational curve the largest span bound of [`certified_rational_distance_by_span`]. Each span
/// of `orig` keeps the sum of the bounds of the removals that moved it, and a removal is kept
/// only while every span it moves stays within `tol`: each point is then within `tol` of where it
/// was (the triangle inequality, span by span). A removal past that, one that leaves a weight
/// that is not positive, or one the kernel refuses or cannot bound ends that joint's removals.
///
/// Cost: each bound is over the few spans of one stretch, so the removals cost about the number
/// of joints times a stretch, not times the curve.
///
/// # Errors
/// `InvalidInput` for a `tol` that is not finite or is negative, or a curve whose knots are not
/// clamped.
pub fn without_smooth_joints(orig: &Curve, tol: f64) -> Result<(Curve, f64)> {
    const OP_JOINTS: &str = "nurbs::crv_reduce::without_smooth_joints";
    if !tol.is_finite() || tol < 0.0 {
        return Err(SolidError::invalid_input(
            OP_JOINTS,
            "a tolerance that is not finite and not negative",
        ));
    }
    let p = orig.degree();
    let (Some(&lo), Some(&hi)) = (orig.knots().first(), orig.knots().last()) else {
        return Err(SolidError::invalid_input(
            OP_JOINTS,
            "a curve without knots",
        ));
    };
    let clamped = |end: Option<&[f64]>, at: f64| end.is_some_and(|e| e.iter().all(|k| *k == at));
    let last = orig.knots().len().checked_sub(p + 1);
    if lo >= hi
        || lo.is_nan()
        || hi.is_nan()
        || !clamped(orig.knots().get(..=p), lo)
        || !clamped(last.and_then(|s| orig.knots().get(s..)), hi)
    {
        return Err(SolidError::invalid_input(
            OP_JOINTS,
            "knots that are not clamped",
        ));
    }
    let at = crate::nurbs::knots::joints(orig.knots(), p, [lo, hi]);
    // the original's spans (between its distinct knots) and what has moved each so far
    let mut breaks: Vec<f64> = orig.knots().to_vec();
    breaks.dedup();
    let mut spent = vec![0.0_f64; breaks.len().saturating_sub(1)];
    let mut out = orig.clone();
    for &t in &at {
        for _ in 0..p {
            let Ok(removal) = out.remove_knot(t, 1, f64::MAX) else {
                break;
            };
            if removal.removed == 0 {
                break;
            }
            let next = removal.curve;
            if out.is_rational() && !next.cpts().iter().all(|q| q.w > 0.0) {
                break;
            }
            let (from, to) = stretch(&out, t, [lo, hi]);
            let bound = match (sliced(&out, from, to), sliced(&next, from, to)) {
                (Some(a), Some(b)) if same_outside(&out, &next, from, to) => moved_by(&a, &b),
                _ => moved_by(&out, &next),
            };
            let Ok(bound) = bound else {
                break;
            };
            let span = |k: usize| {
                breaks
                    .get(k)
                    .zip(breaks.get(k + 1))
                    .is_some_and(|(a, b)| *a >= from && *b <= to)
            };
            let fits = spent
                .iter()
                .enumerate()
                .filter(|(k, _)| span(*k))
                .all(|(_, s)| *s + bound <= tol);
            if !bound.is_finite() || !fits {
                break;
            }
            for (k, s) in spent.iter_mut().enumerate() {
                if span(k) {
                    *s += bound;
                }
            }
            out = next;
        }
    }
    Ok((out, spent.iter().copied().fold(0.0_f64, f64::max)))
}

/// The stretch of `c` a removal at its interior knot `t` can move: from the nearest knot below
/// `t` held as many times as the degree (or more: the curve's start) to the nearest one above.
fn stretch(c: &Curve, t: f64, [lo, hi]: [f64; 2]) -> (f64, f64) {
    let p = c.degree();
    let full: Vec<f64> = c
        .knots()
        .chunk_by(|a, b| a == b)
        .filter_map(|run| run.first().filter(|_| run.len() >= p).copied())
        .collect();
    let from = full.iter().copied().filter(|k| *k < t).fold(lo, f64::max);
    let to = full.iter().copied().filter(|k| *k > t).fold(hi, f64::min);
    (from, to)
}

/// `c` over `[from, to]`, two of its knots held at least as many times as its degree: its own
/// control points and knots between them, clamped there (a knot so held cuts the curve exactly),
/// or `None` when they do not make a curve.
fn sliced(c: &Curve, from: f64, to: f64) -> Option<Curve> {
    let (first, last) = control_range(c, from, to)?;
    let p = c.degree();
    let inner = c.knots().iter().copied().filter(|k| *k > from && *k < to);
    let knots: Vec<f64> = std::iter::repeat_n(from, p + 1)
        .chain(inner)
        .chain(std::iter::repeat_n(to, p + 1))
        .collect();
    let points: Vec<CPoint> = c.cpts().get(first..=last)?.to_vec();
    Curve::new(points, p, knots).ok()
}

/// The indices of the first and last control points of `c` over `[from, to]`, two of its knots
/// held at least as many times as its degree: the control point at a knot so held is the one
/// before its first copy (the first control point at the curve's start, whose first copy is the
/// first knot).
fn control_range(c: &Curve, from: f64, to: f64) -> Option<(usize, usize)> {
    let knots = c.knots();
    let at = |u: f64| {
        knots
            .iter()
            .position(|k| *k == u)
            .map(|f| f.saturating_sub(1))
    };
    let (a, b) = (at(from)?, at(to)?);
    (a < b && b < c.cpts().len()).then_some((a, b))
}

/// Whether `a` and `b` (`b` one control point and one knot fewer, a removal inside `[from, to]`)
/// hold the same control points and knots outside that stretch, bit for bit.
fn same_outside(a: &Curve, b: &Curve, from: f64, to: f64) -> bool {
    let (Some((a0, a1)), Some((b0, b1))) = (control_range(a, from, to), control_range(b, from, to))
    else {
        return false;
    };
    let (pa, pb) = (a.cpts(), b.cpts());
    let (ka, kb) = (a.knots(), b.knots());
    let before = |k: &&f64| **k <= from;
    let after = |k: &&f64| **k >= to;
    a0 == b0
        && pa.get(..=a0) == pb.get(..=b0)
        && pa.get(a1..) == pb.get(b1..)
        && ka.iter().filter(before).eq(kb.iter().filter(before))
        && ka.iter().filter(after).eq(kb.iter().filter(after))
}

/// The certified bound of how far `b` is from `a` at the same parameter: [`certified_distance`],
/// or for rational curves the largest span bound of [`certified_rational_distance_by_span`].
fn moved_by(a: &Curve, b: &Curve) -> Result<f64> {
    if !a.is_rational() {
        return certified_distance(a, b);
    }
    Ok(certified_rational_distance_by_span(a, b)?
        .iter()
        .map(|s| s.bound)
        .fold(0.0_f64, f64::max))
}

/// How much work [`reduce_to_points`] did on this thread, counted for the tests.
#[cfg(test)]
mod work {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default)]
    pub struct Work {
        /// Bounds of a removal found.
        pub bounds: usize,
        /// Removals tried.
        pub removals: usize,
        /// Certified comparisons of the result with the original.
        pub comparisons: usize,
    }

    thread_local! {
        static WORK: Cell<Work> = Cell::new(Work::default());
    }

    pub fn count(add: impl FnOnce(&mut Work)) {
        WORK.with(|c| {
            let mut w = c.get();
            add(&mut w);
            c.set(w);
        });
    }

    /// The work counted since the last call.
    pub fn take() -> Work {
        WORK.with(Cell::take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::math::NOW;

    /// A cubic chain of `pieces` Bezier pieces along a helix of radius 3, three turns and 20 long,
    /// each a Hermite fit, with a knot held three times at every joint.
    fn helix(pieces: usize) -> Curve {
        let w = 6.0 * std::f64::consts::PI;
        let h = 1.0 / pieces as f64;
        let at = |t: f64| [3.0 * det::cos(w * t), 3.0 * det::sin(w * t), 20.0 * t];
        let slope = |t: f64| [-3.0 * w * det::sin(w * t), 3.0 * w * det::cos(w * t), 20.0];
        let point = |[x, y, z]: [f64; 3]| CPoint::new(x, y, z, NOW);
        let (mut points, mut knots) = (vec![point(at(0.0))], vec![0.0; 4]);
        for k in 0..pieces {
            let (a, z) = (k as f64 * h, (k + 1) as f64 * h);
            let (p, q, dp, dq) = (at(a), at(z), slope(a), slope(z));
            points.push(point([0, 1, 2].map(|c| p[c] + dp[c] * h / 3.0)));
            points.push(point([0, 1, 2].map(|c| q[c] - dq[c] * h / 3.0)));
            points.push(point(q));
            if k + 1 < pieces {
                knots.extend([z; 3]);
            }
        }
        knots.extend([1.0; 4]);
        Curve::new(points, 3, knots).unwrap()
    }

    /// A budget too small for the cap is refused with the work of one reduction: one bound for
    /// each point to start with, for each removal its own bound and those of the `3 degree + 5`
    /// places it can change, and one certified comparison, which does not depend on the budget.
    /// Counted, not timed, so a busy machine changes nothing. Trying again with fewer removals or
    /// a smaller budget needs a second comparison.
    #[test]
    fn a_refusal_takes_no_more_work_than_a_reduction() {
        let c = helix(2800);
        let (n, cap, p) = (c.cpts().len(), 4096, 3);
        assert_eq!(n, 8401);
        for (budget, within) in [(2e-3, true), (1e-10, false)] {
            work::take();
            let done = reduce_to_points(c.clone(), cap, budget, &[0.0, 1.0]).unwrap();
            let w = work::take();
            match done {
                Reduction::Reached { curve, bound } => {
                    assert!(
                        within && bound <= budget && curve.cpts().len() == cap,
                        "{bound}"
                    );
                }
                Reduction::PastBudget { bound } => assert!(!within && bound > budget, "{bound}"),
                Reduction::TooFewKnots { left } => panic!("{left} points left"),
            }
            assert_eq!(w.comparisons, 1, "{budget}: {w:?}");
            // every removal but the few that would move an end of the curve is made
            assert!(
                (n - cap..=n - cap + 2 * p).contains(&w.removals),
                "{budget}: {w:?}"
            );
            assert!(w.bounds <= n + (3 * p + 6) * w.removals, "{budget}: {w:?}");
        }
    }
}
