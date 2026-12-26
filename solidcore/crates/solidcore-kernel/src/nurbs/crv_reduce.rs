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
//! | [`without_smooth_joints_if`] | none |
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
use crate::nurbs::crv_deviation::{certified_distance, norm_up};
use crate::nurbs::knots::{Side, MAX_DEGREE};
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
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
/// largest certified span bound against `orig` (0 where it moved nowhere): at each of its joints
/// (a knot held as many times as its degree, [`crate::nurbs::knots::joints`]) copies of the knot
/// are removed one at a time ([`Curve::remove_knot`], with no tolerance of its own) while every
/// point of the curve stays within `tol` of `orig`.
///
/// Equivalent to [`without_smooth_joints_if`] with an acceptance predicate that always allows a
/// removal.
///
/// # Errors
/// `InvalidInput` for a `tol` that is not finite or is negative, or a curve whose knots are not
/// clamped.
pub fn without_smooth_joints(orig: &Curve, tol: f64) -> Result<(Curve, f64)> {
    without_smooth_joints_if(orig, tol, |_| Ok(true))
}

/// Like [`without_smooth_joints`], additionally requiring `accept(&candidate)` to return
/// `Ok(true)` before each single knot removal is kept; `Ok(false)` or an error ends that joint's
/// removals without altering the curve.
///
/// Each removal is certified directly against `orig` on only the spans whose active control points
/// or knots changed (at most `O(degree)` spans on a smooth spline, found from the unchanged prefix
/// and suffix of control points and knots): unaffected spans keep their prior bound bit for bit,
/// and affected spans extract `orig` and the candidate into degree-`p` Bézier control polygons in
/// each span's own local frame with outward-rounded Bernstein convex-hull bounds (no triangle
/// inequality accumulation across joints). A removal past `tol`, one that leaves a non-finite
/// coordinate or non-positive weight, one rejected by `accept`, or one the kernel refuses or
/// cannot bound ends that joint's removals.
///
/// # Errors
/// `InvalidInput` for a `tol` that is not finite or is negative, or a curve whose knots are not
/// clamped.
pub fn without_smooth_joints_if(
    orig: &Curve,
    tol: f64,
    mut accept: impl FnMut(&Curve) -> Result<bool>,
) -> Result<(Curve, f64)> {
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
    if at.is_empty() || !can_bound_curve(orig) {
        return Ok((orig.clone(), 0.0));
    }
    let mut breaks: Vec<f64> = orig.knots().to_vec();
    breaks.dedup();
    let num_spans = breaks.len().saturating_sub(1);
    if num_spans == 0 {
        return Ok((orig.clone(), 0.0));
    }

    let rational = orig.is_rational();
    let mut span_bounds: Vec<f64> = std::iter::repeat_n(0.0_f64, num_spans).collect();
    let mut orig_cache: Vec<Option<OrigSpan>> = std::iter::repeat_n(None, num_spans).collect();
    let mut out = orig.clone();
    let mut updated: Vec<(usize, f64)> = Vec::new();

    for &t in &at {
        for _ in 0..p {
            let Ok(removal) = out.remove_knot(t, 1, f64::INFINITY) else {
                break;
            };
            if removal.removed == 0 {
                break;
            }
            let mut next = removal.curve;
            next.compress();
            let next_valid = next.cpts().iter().all(|q| {
                q.x.is_finite()
                    && q.y.is_finite()
                    && q.z.is_finite()
                    && (!rational || (q.w != NOW && q.w.is_finite() && q.w > 0.0))
            });
            if !next_valid {
                break;
            }
            if !matches!(accept(&next), Ok(true)) {
                break;
            }

            let (k_lo, k_hi) = affected_span_range(&out, &next, &breaks, num_spans, lo, hi);
            updated.clear();
            let mut fits = true;
            for k in k_lo..k_hi {
                let (Some(&ul), Some(&ur)) = (breaks.get(k), breaks.get(k + 1)) else {
                    fits = false;
                    break;
                };
                let Some(slot) = orig_cache.get_mut(k) else {
                    fits = false;
                    break;
                };
                if slot.is_none() {
                    let Some(built) = build_orig_span(orig, ul, ur, hi, rational) else {
                        fits = false;
                        break;
                    };
                    *slot = Some(built);
                }
                let Some(orig_span) = slot.as_ref() else {
                    fits = false;
                    break;
                };
                let Some(bound) = certify_span(orig_span, &next, ul, ur, hi) else {
                    fits = false;
                    break;
                };
                if !bound.is_finite() || bound > tol {
                    fits = false;
                    break;
                }
                updated.push((k, bound));
            }
            if !fits {
                break;
            }
            for &(k, bound) in &updated {
                if let Some(slot) = span_bounds.get_mut(k) {
                    *slot = bound;
                }
            }
            out = next;
        }
    }
    Ok((out, span_bounds.into_iter().fold(0.0_f64, f64::max)))
}

/// Whether `orig` meets the preconditions of the local per-span certified bound: valid degree
/// (`1..=MAX_DEGREE`), consistent non-decreasing finite knots, finite 3D coordinates, consistent
/// weights (all `NOW` or all positive finite), and no interior knot of multiplicity above `p`.
fn can_bound_curve(orig: &Curve) -> bool {
    let p = orig.degree();
    let knots = orig.knots();
    if !(1..=MAX_DEGREE).contains(&p)
        || knots.len() != orig.cpts().len().saturating_add(p).saturating_add(1)
        || !orig.knots_are_nondecreasing()
        || !knots.iter().all(|k| k.is_finite())
    {
        return false;
    }
    let rational = orig.is_rational();
    let cpts_ok = orig.cpts().iter().all(|q| {
        q.x.is_finite()
            && q.y.is_finite()
            && q.z.is_finite()
            && q.z != NOZ
            && if rational {
                q.w != NOW && q.w.is_finite() && q.w > 0.0
            } else {
                q.w == NOW
            }
    });
    if !cpts_ok {
        return false;
    }
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return false;
    };
    !knots
        .chunk_by(|a, b| a == b)
        .any(|run| run.first().is_some_and(|&k| lo < k && k < hi) && run.len() > p)
}

/// Cached local-frame Bézier reference for one span `[b_k, b_{k+1}]` of `orig`.
#[derive(Clone)]
enum OrigSpan {
    Poly {
        origin: CPoint,
        bezier: Vec<CPoint>,
        err_orig: f64,
    },
    Rat {
        c: [f64; 3],
        c_max: f64,
        w0: f64,
        bez_x: Vec<CPoint>,
        bez_w: Vec<CPoint>,
        err_orig_x: f64,
        err_orig_w: f64,
        sa: f64,
        reach: f64,
    },
}

/// Range `k_lo..k_hi` of original span indices whose curve on `[breaks[k], breaks[k + 1]]` may
/// differ between `out` and `next` (all spans outside this range share bit-for-bit identical
/// active control points and knots).
fn affected_span_range(
    out: &Curve,
    next: &Curve,
    breaks: &[f64],
    num_spans: usize,
    lo: f64,
    hi: f64,
) -> (usize, usize) {
    let p = next.degree();
    let (pa, pb) = (out.cpts(), next.cpts());
    let (ka, kb) = (out.knots(), next.knots());
    let cpts_len = pb.len();
    let knots_len = kb.len();

    let cp_prefix = pa.iter().zip(pb).take_while(|(a, b)| a == b).count();
    let kn_prefix = ka.iter().zip(kb).take_while(|(a, b)| a == b).count();
    let max_safe_spl = cp_prefix.min(kn_prefix.saturating_sub(p.saturating_add(1)));
    let u_safe_left = if max_safe_spl == 0 {
        lo
    } else {
        kb.get(max_safe_spl).copied().unwrap_or(lo)
    };
    let k_lo = breaks
        .partition_point(|&u| u <= u_safe_left)
        .saturating_sub(1)
        .min(num_spans);

    let cp_suffix = pa
        .iter()
        .rev()
        .zip(pb.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let kn_suffix = ka
        .iter()
        .rev()
        .zip(kb.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let min_safe_c_lo = cpts_len
        .saturating_sub(cp_suffix)
        .max(knots_len.saturating_sub(kn_suffix));
    let right_idx = min_safe_c_lo.saturating_add(p);
    let u_safe_right = if right_idx >= cpts_len {
        hi
    } else {
        kb.get(right_idx).copied().unwrap_or(hi)
    };
    let k_hi = breaks.partition_point(|&u| u < u_safe_right).min(num_spans);

    if k_lo >= k_hi {
        (0, 0)
    } else {
        (k_lo, k_hi)
    }
}

/// Active span indices `(spl, mll, spr, mlr)` of `c` over `[ul, ur]` when `(ul, ur)` contains no
/// knot of `c`. Returns `None` if indices do not form a single span of `p + 1` active points.
fn single_span_indices(
    c: &Curve,
    ul: f64,
    ur: f64,
    hi: f64,
) -> Option<(usize, usize, usize, usize)> {
    let p = c.degree();
    let m0 = c.m();
    let knt = c.knot_vector().ok()?;
    let (spl, mll) = knt.find_span_and_mult(p, ul, Side::Left).ok()?;
    let (mut spr, mut mlr) = knt.find_span_and_mult(p, ur, Side::Left).ok()?;
    if ur == hi {
        spr = m0;
        mlr = p.checked_add(1)?;
    }
    if spl < p || spr.checked_sub(mlr) != Some(spl) {
        return None;
    }
    Some((spl, mll, spr, mlr))
}

/// Extracts the degree-`p` Bézier control polygon over `[ul, ur]` in place from `qw` (initialized
/// with the `p + 1` active control points on span `spl`) using Boehm's left and right knot
/// insertions, returning the total number of insertions performed.
fn extract_span_bezier(
    up: &[f64],
    p: usize,
    qw: &mut [CPoint],
    ul: f64,
    ur: f64,
    spl: usize,
    mll: usize,
    spr: usize,
    mlr: usize,
) -> Option<usize> {
    let ins_l = p.saturating_sub(mll);
    let ins_r = p.saturating_sub(mlr);
    let ll = spl.checked_sub(p)?;
    for i in 1..=ins_l {
        for j in 0..=(ins_l - i) {
            let left = *up.get(ll.checked_add(i)?.checked_add(j)?)?;
            let right = *up.get(spl.checked_add(j)?.checked_add(1)?)?;
            let denom = right - left;
            if denom <= 0.0 || !denom.is_finite() {
                return None;
            }
            let alf = (ul - left) / denom;
            let oma = 1.0 - alf;
            let q_next = *qw.get(j.checked_add(1)?)?;
            let q_cur = *qw.get(j)?;
            *qw.get_mut(j)? = CPoint::combine2(alf, q_next, oma, q_cur);
        }
    }
    let lr = spr.checked_sub(p)?;
    for i in 1..=ins_r {
        for j in (0..=(ins_r - i)).rev() {
            let k = mlr.checked_add(i)?.checked_add(j)?;
            let mut left = *up.get(lr.checked_add(i)?.checked_add(j)?)?;
            if left < ul {
                left = ul;
            }
            let right = *up.get(spr.checked_add(j)?.checked_add(1)?)?;
            let denom = right - left;
            if denom <= 0.0 || !denom.is_finite() {
                return None;
            }
            let alf = (ur - left) / denom;
            let oma = 1.0 - alf;
            let q_cur = *qw.get(k)?;
            let q_prev = *qw.get(k.checked_sub(1)?)?;
            *qw.get_mut(k)? = CPoint::combine2(alf, q_cur, oma, q_prev);
        }
    }
    ins_l.checked_add(ins_r)
}

fn max_xyz_coord(pts: &[CPoint]) -> f64 {
    pts.iter().fold(0.0_f64, |m, q| {
        m.max(q.x.abs()).max(q.y.abs()).max(q.z.abs())
    })
}

fn insertion_err(ins: usize, size: f64) -> f64 {
    if ins == 0 {
        0.0
    } else {
        gamma(ins.saturating_add(1).saturating_mul(12)) * 2.0 * size
    }
}

fn max_bezier_gap(a: &[CPoint], b: &[CPoint]) -> Option<f64> {
    if a.len() != b.len() {
        return None;
    }
    let mut gap = 0.0_f64;
    for (p, r) in a.iter().zip(b) {
        let d = norm_up(p.x - r.x, p.y - r.y, p.z - r.z)?;
        gap = gap.max(d);
    }
    Some(gap)
}

fn build_orig_span(orig: &Curve, ul: f64, ur: f64, hi: f64, rational: bool) -> Option<OrigSpan> {
    let p = orig.degree();
    let (spl, mll, spr, mlr) = single_span_indices(orig, ul, ur, hi)?;
    let raw = orig.cpts().get(spl.checked_sub(p)?..=spl)?;
    let &a0 = raw.first()?;
    if !rational {
        let mut bezier: Vec<CPoint> = raw
            .iter()
            .map(|q| CPoint::new(q.x - a0.x, q.y - a0.y, q.z - a0.z, NOW))
            .collect();
        let size = max_xyz_coord(&bezier);
        let ins = extract_span_bezier(orig.knots(), p, &mut bezier, ul, ur, spl, mll, spr, mlr)?;
        let err_orig = gamma(2) * size + insertion_err(ins, size);
        return err_orig.is_finite().then_some(OrigSpan::Poly {
            origin: a0,
            bezier,
            err_orig,
        });
    }
    let c = [a0.x / a0.w, a0.y / a0.w, a0.z / a0.w];
    if !c.iter().all(|v| v.is_finite()) {
        return None;
    }
    let c_max = c.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let w0 = a0.w;
    let mut bez_x = Vec::new();
    let mut bez_w = Vec::new();
    let mut sa = 0.0_f64;
    let mut reach = 0.0_f64;
    for q in raw {
        bez_x.push(CPoint::new(
            q.x - c[0] * q.w,
            q.y - c[1] * q.w,
            q.z - c[2] * q.w,
            NOW,
        ));
        bez_w.push(CPoint::new(q.w - w0, 0.0, 0.0, NOW));
        sa = sa.max(q.x.abs().max(q.y.abs()).max(q.z.abs()) + c_max * q.w);
        let (qx, qy, qz) = (q.x / q.w, q.y / q.w, q.z / q.w);
        let d = norm_up(qx - c[0], qy - c[1], qz - c[2])?;
        let q_size = qx.abs().max(qy.abs()).max(qz.abs()) + c_max;
        reach = reach.max(d + 2.0 * gamma(2) * q_size);
    }
    let size_x = max_xyz_coord(&bez_x);
    let size_w = max_xyz_coord(&bez_w);
    let ins_x = extract_span_bezier(orig.knots(), p, &mut bez_x, ul, ur, spl, mll, spr, mlr)?;
    let ins_w = extract_span_bezier(orig.knots(), p, &mut bez_w, ul, ur, spl, mll, spr, mlr)?;
    let err_orig_x = insertion_err(ins_x, size_x);
    let err_orig_w = gamma(2) * size_w + insertion_err(ins_w, size_w);
    (err_orig_x.is_finite() && err_orig_w.is_finite() && sa.is_finite() && reach.is_finite())
        .then_some(OrigSpan::Rat {
            c,
            c_max,
            w0,
            bez_x,
            bez_w,
            err_orig_x,
            err_orig_w,
            sa,
            reach,
        })
}

fn certify_span(orig_span: &OrigSpan, next: &Curve, ul: f64, ur: f64, hi: f64) -> Option<f64> {
    let p = next.degree();
    let (spl, mll, spr, mlr) = single_span_indices(next, ul, ur, hi)?;
    let raw = next.cpts().get(spl.checked_sub(p)?..=spl)?;
    match orig_span {
        OrigSpan::Poly {
            origin,
            bezier: orig_bez,
            err_orig,
        } => {
            let mut next_bez: Vec<CPoint> = raw
                .iter()
                .map(|q| CPoint::new(q.x - origin.x, q.y - origin.y, q.z - origin.z, NOW))
                .collect();
            let size = max_xyz_coord(&next_bez);
            let ins =
                extract_span_bezier(next.knots(), p, &mut next_bez, ul, ur, spl, mll, spr, mlr)?;
            let err_next = gamma(2) * size + insertion_err(ins, size);
            let gap = max_bezier_gap(orig_bez, &next_bez)?;
            let bound = (gap + 2.0 * (err_orig + err_next)) * (1.0 + gamma(4));
            bound.is_finite().then_some(bound)
        }
        OrigSpan::Rat {
            c,
            c_max,
            w0,
            bez_x: orig_x,
            bez_w: orig_w,
            err_orig_x,
            err_orig_w,
            sa,
            reach,
        } => {
            let least_w = raw.iter().fold(f64::INFINITY, |m, q| m.min(q.w));
            if !least_w.is_finite() || least_w <= 0.0 {
                return None;
            }
            let mut next_x = Vec::new();
            let mut next_w = Vec::new();
            let mut sb = 0.0_f64;
            for q in raw {
                next_x.push(CPoint::new(
                    q.x - c[0] * q.w,
                    q.y - c[1] * q.w,
                    q.z - c[2] * q.w,
                    NOW,
                ));
                next_w.push(CPoint::new(q.w - w0, 0.0, 0.0, NOW));
                sb = sb.max(q.x.abs().max(q.y.abs()).max(q.z.abs()) + c_max * q.w);
            }
            let size_x = max_xyz_coord(&next_x);
            let size_w = max_xyz_coord(&next_w);
            let ins_x =
                extract_span_bezier(next.knots(), p, &mut next_x, ul, ur, spl, mll, spr, mlr)?;
            let ins_w =
                extract_span_bezier(next.knots(), p, &mut next_w, ul, ur, spl, mll, spr, mlr)?;
            let err_next_x = insertion_err(ins_x, size_x);
            let err_next_w = gamma(2) * size_w + insertion_err(ins_w, size_w);
            let gap_x = max_bezier_gap(orig_x, &next_x)?;
            let gap_w = max_bezier_gap(orig_w, &next_w)?;
            let x_bound = (gap_x + 2.0 * (err_orig_x + err_next_x)) * (1.0 + gamma(4));
            let w_bound = (gap_w + 2.0 * (err_orig_w + err_next_w)) * (1.0 + gamma(4));
            let moved = 4.0 * gamma(2) * sa.max(sb);
            let bound = ((x_bound + moved) + reach * w_bound) / least_w * (1.0 + gamma(5));
            bound.is_finite().then_some(bound)
        }
    }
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
