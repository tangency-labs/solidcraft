//! The curve a knot removal works on: every try and every removal touches only the knots
//! and control points around the one tried, whatever the length of the curve.
//!
//! Upstream: no counterpart (solidcraft#37409). `sm_CrvRemoveKnots` and `N_CrvRemoveKnots`
//! keep the curve and the error bounds of its knots in plain arrays. For each knot they try
//! they look through all bounds for the smallest, and for each knot they remove they shift
//! every array down by one from there to its end. On a curve of `n` control points with
//! `T` tries and `R` removals that is about `T n + 5 R n / 2` array entries, and `T` is at
//! least the number of distinct interior knots: the square of the curve's length.
//!
//! [`RemovalCurve`] gives the same steps the same numbers:
//!
//! - **The knots keep their place** (their *slot*, the index in the curve given) and are
//!   linked to the next and previous one left, so a removal unlinks one slot. Control point
//!   `i` is kept with knot `i`; a removal takes knot `r` and a control point at most a
//!   degree before it, so only the points between the two change slots.
//! - **A step works on a [`Window`]**: copies of the `2 p + 2` knots left on each side of the
//!   one tried, with the curve's own first and last `p + 1` knots before and after them where
//!   the window ends short of the curve's ends. The routines' arithmetic runs on it unchanged,
//!   by the same index differences. It reads knots and points at most `2 p + 1` places away,
//!   and the basis functions it bounds read their own `p + 2` knots and compare a parameter
//!   with the ends of the domain, which are in the window. So every value is computed from
//!   the same operands in the same order, and is the same to the last bit.
//! - **The knot tried next** is the one a scan from the start finds, the first of the
//!   smallest bounds, kept in a tournament tree ([`RemovalCurve::least`]).
//!
//! The memory is a fixed number of values for each knot. No recursion.

use crate::error::Result;
use crate::nurbs::index::{at, oob, put, sx};
use crate::nurbs::math::CPoint;

/// No slot.
const NONE: usize = usize::MAX;

/// The knots left around one of them, with what belongs to each, as the arrays of a short
/// curve: `points[0..=n]`, `knots[0..=m]` and, for each knot, its removal `bounds`, its
/// `multiplicity` and the `errors` accumulated on the span it starts.
#[derive(Debug, Default)]
pub(crate) struct Window {
    pub(crate) points: Vec<CPoint>,
    pub(crate) knots: Vec<f64>,
    pub(crate) bounds: Vec<f64>,
    pub(crate) multiplicity: Vec<isize>,
    pub(crate) errors: Vec<f64>,
    /// The index of the knot tried.
    pub(crate) r: isize,
    /// The highest control point index.
    pub(crate) n: isize,
    /// The highest knot index.
    pub(crate) m: isize,
    /// The slots of the knots copied; the first is at index `lead`.
    slots: Vec<usize>,
    lead: usize,
}

/// A curve while knots are removed from it (see the module documentation).
#[derive(Debug)]
pub(crate) struct RemovalCurve {
    degree: usize,
    /// The highest control point index of the curve given.
    first_n: usize,
    /// The highest control point index now.
    n: usize,
    /// Knots copied on each side of the one tried.
    reach: usize,
    // by slot (the points past the last one are fillers)
    points: Vec<CPoint>,
    knots: Vec<f64>,
    bounds: Vec<f64>,
    multiplicity: Vec<isize>,
    errors: Vec<f64>,
    next: Vec<usize>,
    prev: Vec<usize>,
    /// The tournament over the interior slots: entry `leaves + i` is the interior slot
    /// `degree + 1 + i` while it is left, entry `i < leaves` the better of `2 i` and `2 i + 1`.
    least: Vec<usize>,
    leaves: usize,
    /// How many slots are removed, as a Fenwick tree over `slot + 1`.
    removed: Vec<usize>,
    /// Knots copied and tournament entries played: the work done, for the tests.
    visited: usize,
}

impl RemovalCurve {
    /// The curve of `points[0..=n]` and `knots[0..=n+degree+1]` with, for each knot, the
    /// bound of the error of removing it once (`bounds`) and its `multiplicity`, both read
    /// at the last knot of each value.
    ///
    /// Errors with `InvalidInput` when the counts are not those of a curve.
    pub(crate) fn new(
        points: &[CPoint],
        knots: &[f64],
        degree: usize,
        bounds: Vec<f64>,
        multiplicity: Vec<isize>,
        op: &'static str,
    ) -> Result<Self> {
        let count = knots.len();
        let first_n = points
            .len()
            .checked_sub(1)
            .filter(|&n| {
                n >= degree
                    && n.checked_add(degree).and_then(|m| m.checked_add(2)) == Some(count)
                    && bounds.len() == count
                    && multiplicity.len() == count
            })
            .ok_or_else(|| oob(op))?;
        let mut all_points = points.to_vec();
        all_points.resize(count, CPoint::default());
        let leaves = (first_n - degree).max(1).next_power_of_two();
        let mut least = vec![NONE; 2 * leaves];
        for (leaf, slot) in least.iter_mut().skip(leaves).zip(degree + 1..=first_n) {
            *leaf = slot;
        }
        let mut curve = Self {
            degree,
            first_n,
            n: first_n,
            reach: 2 * degree + 2,
            points: all_points,
            knots: knots.to_vec(),
            bounds,
            multiplicity,
            errors: vec![0.0; count],
            next: (1..count).chain([NONE]).collect(),
            prev: [NONE].into_iter().chain(0..count - 1).collect(),
            least,
            leaves,
            removed: vec![0; count + 1],
            visited: 0,
        };
        for i in (1..leaves).rev() {
            curve.play(i, op)?;
        }
        Ok(curve)
    }

    /// The whole curve in every window, as the routines work upstream: the tests' reference.
    #[cfg(test)]
    pub(crate) fn whole(mut self) -> Self {
        self.reach = self.knots.len();
        self
    }

    /// The highest control point index now.
    pub(crate) const fn n(&self) -> usize {
        self.n
    }

    /// The work done so far: knots copied and tournament entries played.
    pub(crate) const fn visited(&self) -> usize {
        self.visited
    }

    /// Sets tournament entry `i` to the better of its two: the smaller bound, the first of
    /// equal ones, one that is not a number only against another.
    fn play(&mut self, i: usize, op: &'static str) -> Result<()> {
        let (a, b) = (at(&self.least, 2 * i, op)?, at(&self.least, 2 * i + 1, op)?);
        let best = if a == NONE {
            b
        } else if b == NONE {
            a
        } else {
            let (bound_a, bound_b) = (at(&self.bounds, a, op)?, at(&self.bounds, b, op)?);
            if bound_b < bound_a || bound_a.is_nan() {
                b
            } else {
                a
            }
        };
        self.visited = self.visited.saturating_add(1);
        put(&mut self.least, i, best, op)
    }

    /// Plays the tournament again from interior slot `slot`, whose bound changed or (`left`
    /// false) which was removed.
    fn replay(&mut self, slot: usize, left: bool, op: &'static str) -> Result<()> {
        let leaf = slot
            .checked_sub(self.degree + 1)
            .filter(|&i| i < self.leaves)
            .ok_or_else(|| oob(op))?;
        let mut i = self.leaves + leaf;
        put(&mut self.least, i, if left { slot } else { NONE }, op)?;
        while i > 1 {
            i >>= 1;
            self.play(i, op)?;
        }
        Ok(())
    }

    /// The slot of the interior knot a scan over the bounds from the first one on finds,
    /// `if bound < best`: the first of the smallest, passing over a bound that is not a number
    /// unless it is the very first, which no other is then smaller than. `None` when no
    /// interior knot is left.
    pub(crate) fn least(&self, op: &'static str) -> Result<Option<usize>> {
        // (the first and last `degree + 1` knots are never removed)
        let first = at(&self.next, self.degree, op)?;
        if first > self.first_n {
            return Ok(None);
        }
        if at(&self.bounds, first, op)?.is_nan() {
            return Ok(Some(first));
        }
        Ok(Some(at(&self.least, 1, op)?).filter(|&slot| slot != NONE))
    }

    /// The index of the knot at `slot` among the knots left.
    pub(crate) fn position(&self, slot: usize, op: &'static str) -> Result<usize> {
        let mut gone = 0;
        let mut i = slot;
        while i > 0 {
            gone += at(&self.removed, i, op)?;
            i &= i - 1;
        }
        slot.checked_sub(gone).ok_or_else(|| oob(op))
    }

    /// Copies the knots around the one at `slot` into `w`.
    pub(crate) fn window(&mut self, slot: usize, w: &mut Window, op: &'static str) -> Result<()> {
        w.points.clear();
        w.knots.clear();
        w.bounds.clear();
        w.multiplicity.clear();
        w.errors.clear();
        w.slots.clear();

        let mut start = slot;
        let mut before = 0;
        while before < self.reach {
            match at(&self.prev, start, op)? {
                NONE => break,
                p => start = p,
            }
            before += 1;
        }
        // the start of the domain, as far as the window does not reach it (the first and last
        // `degree + 1` knots are never removed, so slots and indices agree there)
        let ends = self.degree + 1;
        w.lead = ends.min(start);
        for i in 0..w.lead {
            self.copy(i, w, op)?;
        }
        let mut last = start;
        let mut after = 0;
        let mut s = start;
        while s != NONE && after <= before + self.reach {
            self.copy(s, w, op)?;
            w.slots.push(s);
            last = s;
            s = at(&self.next, s, op)?;
            after += 1;
        }
        // and its end
        for i in (self.first_n + 1).max(last + 1)..self.knots.len() {
            self.copy(i, w, op)?;
        }
        self.visited = self.visited.saturating_add(w.knots.len());
        w.r = sx(w.lead + before, op)?;
        w.m = sx(w.knots.len(), op)? - 1;
        w.n = w.m - sx(ends, op)?;
        Ok(())
    }

    /// Appends what is kept at `slot` to `w`.
    fn copy(&self, slot: usize, w: &mut Window, op: &'static str) -> Result<()> {
        w.points.push(at(&self.points, slot, op)?);
        w.knots.push(at(&self.knots, slot, op)?);
        w.bounds.push(at(&self.bounds, slot, op)?);
        w.multiplicity.push(at(&self.multiplicity, slot, op)?);
        w.errors.push(at(&self.errors, slot, op)?);
        Ok(())
    }

    /// Takes over what a step made of `w`. With `removed` its arrays were shifted down over
    /// knot `w.r`, which leaves the curve.
    pub(crate) fn put_back(&mut self, w: &Window, removed: bool, op: &'static str) -> Result<()> {
        let tried = usize::try_from(w.r)
            .ok()
            .and_then(|r| r.checked_sub(w.lead))
            .ok_or_else(|| oob(op))?;
        if removed {
            let slot = at(&w.slots, tried, op)?;
            let (p, q) = (at(&self.prev, slot, op)?, at(&self.next, slot, op)?);
            put(&mut self.next, p, q, op)?;
            put(&mut self.prev, q, p, op)?;
            self.n = self.n.checked_sub(1).ok_or_else(|| oob(op))?;
            let mut i = slot + 1;
            while let Some(gone) = self.removed.get_mut(i) {
                *gone += 1;
                i += i & i.wrapping_neg();
            }
            self.replay(slot, false, op)?;
        }
        let left = w
            .slots
            .iter()
            .enumerate()
            .filter(|&(i, _)| !(removed && i == tried));
        for (i, (_, &slot)) in left.enumerate() {
            let i = w.lead + i;
            put(&mut self.points, slot, at(&w.points, i, op)?, op)?;
            put(
                &mut self.multiplicity,
                slot,
                at(&w.multiplicity, i, op)?,
                op,
            )?;
            put(&mut self.errors, slot, at(&w.errors, i, op)?, op)?;
            let bound = at(&w.bounds, i, op)?;
            if at(&self.bounds, slot, op)?.to_bits() != bound.to_bits() {
                put(&mut self.bounds, slot, bound, op)?;
                if slot > self.degree && slot <= self.first_n {
                    self.replay(slot, true, op)?;
                }
            }
        }
        Ok(())
    }

    /// The control points and the knots left.
    pub(crate) fn finish(self, op: &'static str) -> Result<(Vec<CPoint>, Vec<f64>)> {
        let mut points = Vec::new();
        let mut knots = Vec::new();
        let mut slot = 0;
        while slot != NONE {
            if points.len() <= self.n {
                points.push(at(&self.points, slot, op)?);
            }
            knots.push(at(&self.knots, slot, op)?);
            slot = at(&self.next, slot, op)?;
        }
        Ok((points, knots))
    }
}

/// For the tests of the removal routines: a cubic of `count` control points whose polygon is
/// straight for 6 points, rippled for 40, straight for 40, and so on, with a double knot now and
/// then. The straight stretches give many bounds that are equal or nearly so.
#[cfg(test)]
pub(crate) fn rippled(count: u32, rational: bool) -> crate::nurbs::crv_basic::Curve {
    let spans = count - 3;
    let mut knots = vec![0.0; 3];
    // (every tenth knot repeats the one before it)
    knots.extend((0..spans).map(|i| f64::from(if i % 10 == 9 { i - 1 } else { i })));
    knots.extend([f64::from(spans); 4]);
    let points = (0..count)
        .zip(knots.windows(4))
        .map(|(i, u)| {
            let y = if (i + 34) % 80 < 40 {
                0.0
            } else {
                f64::from(i * i * 7 % 11) * 1e-3
            };
            let w = if rational {
                1.0 + f64::from(i % 5) * 0.1
            } else {
                crate::nurbs::math::NOW
            };
            CPoint::new((u[1] + u[2] + u[3]) / 3.0, y, 0.0, w)
        })
        .collect();
    crate::nurbs::crv_basic::Curve::new(points, 3, knots).unwrap()
}

/// The control points and knots of a curve, bit for bit.
#[cfg(test)]
pub(crate) fn curve_bits(c: &crate::nurbs::crv_basic::Curve) -> (Vec<[u64; 4]>, Vec<u64>) {
    let points = c.cpts().iter();
    (
        points
            .map(|p| [p.x, p.y, p.z, p.w].map(f64::to_bits))
            .collect(),
        c.knots().iter().map(|u| u.to_bits()).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const OP: &str = "t";

    /// Degree 1 over the knots `0, 0, 1, 2, .., k, k + 1, k + 1` with the interior `bounds`.
    fn with_bounds(bounds: &[f64]) -> RemovalCurve {
        let k = bounds.len();
        let points = vec![CPoint::default(); k + 2];
        let mut knots = vec![0.0];
        knots.extend((0..k + 2).map(|i| i as f64));
        knots.push((k + 1) as f64);
        let mut all = vec![f64::MAX; 2];
        all.extend_from_slice(bounds);
        all.extend([f64::MAX; 2]);
        RemovalCurve::new(&points, &knots, 1, all, vec![1; k + 4], OP).unwrap()
    }

    /// The scan the routines do upstream, over the interior knots left.
    fn scan(c: &RemovalCurve) -> Option<usize> {
        let mut slot = c.next[c.degree];
        let mut found: Option<usize> = None;
        while slot <= c.first_n {
            if found.is_none_or(|f| c.bounds[slot] < c.bounds[f]) {
                found = Some(slot);
            }
            slot = c.next[slot];
        }
        found
    }

    #[test]
    fn the_least_bound_is_the_one_a_scan_finds() {
        assert!(with_bounds(&[]).least(OP).unwrap().is_none());
        // many equal bounds, and some that are not numbers (the first among them)
        for (size, nan_every) in [(1, 7), (10, 7), (1000, 7), (1000, 11), (1000, 2000)] {
            let bounds: Vec<f64> = (0..size)
                .map(|i| match i % nan_every {
                    0 if nan_every <= 11 => f64::NAN,
                    _ => f64::from(i * 37 % 5),
                })
                .collect();
            let mut c = with_bounds(&bounds);
            let mut w = Window::default();
            for step in 0..size {
                let slot = c.least(OP).unwrap();
                assert_eq!(slot, scan(&c), "size {size}, step {step}");
                let slot = slot.unwrap();
                c.window(slot, &mut w, OP).unwrap();
                let r = w.r as usize;
                let position = c.position(slot, OP).unwrap();
                assert_eq!(w.knots[r], c.knots[slot]);
                assert_eq!(scan_position(&c, slot), position);
                // remove the knot and the control point after it, and give the next a new bound
                w.knots.remove(r);
                w.bounds.remove(r);
                w.points.remove(r);
                w.multiplicity.remove(r);
                w.errors.remove(r);
                w.bounds[r] = f64::from(step % 3);
                c.put_back(&w, true, OP).unwrap();
            }
            assert!(c.least(OP).unwrap().is_none());
            let (points, knots) = c.finish(OP).unwrap();
            let end = f64::from(size + 1);
            assert_eq!(knots, [0.0, 0.0, end, end]);
            assert_eq!(points.len(), 2);
        }
    }

    fn scan_position(c: &RemovalCurve, slot: usize) -> usize {
        let (mut s, mut i) = (0, 0);
        while s != slot {
            s = c.next[s];
            i += 1;
        }
        i
    }

    #[test]
    fn a_curve_whose_counts_do_not_match_is_refused() {
        let points = vec![CPoint::default(); 3];
        let six = vec![0.0; 6];
        // three points of degree 1 have five knots
        assert!(RemovalCurve::new(&points, &six, 1, six.clone(), vec![1; 6], OP).is_err());
        assert!(RemovalCurve::new(&points, &six, 2, six.clone(), vec![1; 6], OP).is_ok());
        assert!(RemovalCurve::new(&points, &six, usize::MAX, six.clone(), vec![1; 6], OP).is_err());
        assert!(RemovalCurve::new(&[], &six, 1, six.clone(), vec![1; 6], OP).is_err());
    }
}
