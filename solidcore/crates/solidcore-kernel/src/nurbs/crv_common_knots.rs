//! Curves on one degree and one knot vector, with no more knots than a tolerance needs (not
//! upstream, tangency-labs/solidcraft#34057).
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`common_knots_within`]  | none     |
//! | [`CommonKnots`]          | none     |
//!
//! A skin interpolates the corresponding control points of its sections, so the sections must
//! share one degree and one knot vector. Made compatible exactly ([`make_compatible_exact`]),
//! every curve carries the union of all their knots: two curves of `n1` and `n2` spans on
//! unrelated parameters come out with about `n1 + n2` spans, whatever their shapes need (a
//! loft between a 201-point and a 151-point fit spline: 350 control points a row, where 114
//! keep both within 5e-6 mm).
//!
//! [`common_knots_within`] first puts each curve on the smoothness it has ([`on_its_smoothness`]):
//! a curve given as Bezier pieces, every inner knot full, comes down to simple knots where its
//! pieces run on smoothly. It then makes the union of those and removes the knots every curve
//! lets go of within the tolerance. The curves, each on `[0, 1]`, are the rows of one surface of
//! degree 1 across them, and the kernel removes the surface's knots along the rows
//! ([`remove_knots_constrained`], The NURBS Book's A5.8 with Tiller's running bound, the
//! smallest error first). Between two rows that surface is a convex combination of them, so
//! the surface moves no farther anywhere than its rows move: a knot it removes within the
//! tolerance is one every row lets go of within it, and the rows stay on one knot vector.
//! Each row is then certified against its own curve
//! ([`crate::nurbs::crv_deviation::certified_distance`]): the result is taken only when every
//! bound is within the tolerance.
//!
//! A knot still as full as the degree is only `C0` by its knots: moving a point beside it, by
//! however little, turns the tangent there, and a face built on the curves would be cut at it
//! (a loft main made as one face came out as 43). So a curve that keeps such a knot, a crease or
//! a jump of speed of its own, gives no result; every other result is `C1` by its knots alone,
//! and stays so on a surface: a result with two distinct knots so close that a B-spline
//! surface's knot fix-up would merge them or move them apart ([`knots_fixup_would_move`]) is
//! given up, since the surface would not pass through the rows certified here.
//!
//! The first and last distinct interior knots of the union are kept. Removing a knot of
//! multiplicity `s` at index `r` moves only the control points `r - p` to `r - s`, so with the
//! first interior knot kept every other removal starts at index 2 or later, and with the last
//! kept every one ends two before the last point (and so does taking either from full to
//! simple: `s` is 2 or more for each removal): each curve keeps its first two and last two
//! control points as the union has them, bit for bit, so its ends, and its first derivative
//! there, are the union's (checked, not only argued). Curves that meet end to end, or run on
//! from each other at a speed, still do.
//!
//! Deviations: none (no upstream counterpart). Non-rational 3D curves with clamped knots only:
//! a rational or 2D curve gives no result (the caller keeps the exact union).

use crate::error::{Result, SolidError};
use crate::math::EFF_ZERO_PARAM;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_deviation::certified_distance;
use crate::nurbs::crv_tool::p2::make_compatible_exact;
use crate::nurbs::geom::Interval;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::{is_clamped, knots_fixup_would_move};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p4::remove_knots_constrained;

const OP: &str = "nurbs::crv_common_knots::common_knots_within";

/// Curves on one degree and one knot vector over `[0, 1]`, each within [`CommonKnots::bound`]
/// of the curve it was made from ([`common_knots_within`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CommonKnots {
    /// The curves, in the order given: one degree, one knot vector over `[0, 1]`.
    pub curves: Vec<Curve>,
    /// The largest of the curves' certified bounds: `|c(t) - c'(t)| <= bound` at every `t` of
    /// `[0, 1]`, `c` a given curve moved onto `[0, 1]` and `c'` its result, every rounding
    /// included.
    pub bound: f64,
}

/// `curves` (at least two, each moved onto `[0, 1]` affinely) on one degree and one knot
/// vector: the exact union of their knots ([`make_compatible_exact`]) less every knot all of
/// them let go of within `tol`, the first and last distinct interior knots kept (module docs).
/// Each result lies within `tol` of its own curve (certified), and its first two and last two
/// control points are the exact union's, bit for bit.
///
/// `None` where nothing is gained or nothing is proved: a rational or 2D curve, a curve with a
/// crease or a jump of speed inside (a knot as full as its degree that cannot be thinned), a
/// union with no knot that can go, two knots left closer than a surface keeps apart, a
/// certified bound past `tol`, or a curve whose first two or last two points moved. The caller
/// then keeps the exact union.
///
/// # Errors
///
/// `InvalidInput` for fewer than two curves, a `tol` that is not a positive number, or a knot
/// vector that is not a clamped one of the curve's size (checked before anything uses it);
/// those of the reparameterisation, of [`make_compatible_exact`], of the removal and of the
/// certificate (numbers not finite).
pub fn common_knots_within(curves: &[Curve], tol: f64) -> Result<Option<CommonKnots>> {
    if curves.len() < 2 {
        return Err(SolidError::invalid_input(OP, "fewer than two curves"));
    }
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a tolerance that is not a positive number",
        ));
    }
    // the reparameterisation below sets the end knots: a knot vector that is not one of the
    // curve's (its length, its order, its clamped ends) would come out as another curve's
    if curves.iter().any(|c| !knots_of(c)) {
        return Err(SolidError::invalid_input(
            OP,
            "a knot vector that is not a clamped one of its curve's size",
        ));
    }
    if curves
        .iter()
        .flat_map(Curve::cpts)
        .any(|p| p.w != NOW || p.z == NOZ)
    {
        return Ok(None);
    }
    let mut given = curves.to_vec();
    for c in &mut given {
        c.reparam_to_interval(Interval::new(0.0, 1.0))?;
    }
    let mut union = Vec::new();
    let mut left = tol;
    for c in &given {
        let Some(smooth) = on_its_smoothness(c, SMOOTH_SHARE * tol)? else {
            return Ok(None);
        };
        // (what thinning took of the tolerance is not left for the removal below; a NaN bound
        // proves nothing)
        let moved = certified_distance(c, &smooth)?;
        if moved.is_nan() || moved >= tol {
            return Ok(None);
        }
        left = left.min(tol - moved);
        union.push(smooth);
    }
    make_compatible_exact(&mut union)?;
    let (q, v) = match union.first() {
        Some(c) => (c.degree(), c.knots().to_vec()),
        None => return Err(SolidError::invalid_input(OP, "fewer than two curves")),
    };
    // the size of the exact union of the curves as given: what a result has to come under
    let full = {
        let mut exact = given.clone();
        make_compatible_exact(&mut exact)?;
        exact
            .first()
            .map_or(0, |c| c.cpts().len())
            .saturating_sub(1)
    };
    // the distinct interior knots: the first and last are kept
    let interior = v
        .get(q.saturating_add(1)..v.len().saturating_sub(q.saturating_add(1)))
        .unwrap_or(&[]);
    let (Some(&start), Some(&first), Some(&last)) = (v.first(), interior.first(), interior.last())
    else {
        return Ok(None);
    };
    let keep: Vec<f64> = if first == last {
        vec![start, first]
    } else {
        vec![start, first, last]
    };
    // degree 1 across the rows: knots 0, 0, 1, ..., rows - 1, rows - 1
    let rows: Vec<Vec<CPoint>> = union.iter().map(|c| c.cpts().to_vec()).collect();
    let mut u = vec![0.0];
    let mut at = 0.0;
    for _ in &rows {
        u.push(at);
        at += 1.0;
    }
    u.push(at - 1.0);
    let net = Surface::new(rows, 1, q, u, v)?;
    let reduced = remove_knots_constrained(&net, None, Some(&keep), left, Direction::V)?;
    if reduced.m() >= full || knots_fixup_would_move(reduced.v_knots(), EFF_ZERO_PARAM).is_some() {
        return Ok(None);
    }
    let mut made = Vec::new();
    let mut bound = 0.0_f64;
    for ((row, before), c) in reduced.rows().zip(&union).zip(&given) {
        let after = Curve::new(row.to_vec(), reduced.q(), reduced.v_knots().to_vec())?;
        if !ends_kept(before.cpts(), after.cpts()) {
            return Ok(None);
        }
        let d = certified_distance(c, &after)?;
        // (a NaN bound proves nothing)
        if d.is_nan() || d > tol {
            return Ok(None);
        }
        bound = bound.max(d);
        made.push(after);
    }
    if made.len() != curves.len() {
        return Ok(None);
    }
    Ok(Some(CommonKnots {
        curves: made,
        bound,
    }))
}

/// The share of the tolerance one step of [`on_its_smoothness`] may move a curve by.
const SMOOTH_SHARE: f64 = 0.01;

/// `c` (non-rational, clamped) with each interior knot thinned to the multiplicity its
/// smoothness there needs, one at the least, each removal moving it by no more than `tol`
/// ([`Curve::remove_knot`], A5.8). `None` where a knot stays as full as the degree: the curve
/// is creased there or its speed jumps.
fn on_its_smoothness(c: &Curve, tol: f64) -> Result<Option<Curve>> {
    let p = c.degree();
    let times = |c: &Curve, t: f64| c.knots().iter().filter(|&&u| u == t).count();
    let inside = p.saturating_add(1)..c.knots().len().saturating_sub(p.saturating_add(1));
    let mut knots = c.knots().get(inside).unwrap_or(&[]).to_vec();
    knots.dedup();
    let mut out = c.clone();
    for t in knots {
        let s = times(&out, t);
        if s > 1 {
            let removal = out.remove_knot(t, s.saturating_sub(1), tol)?;
            if removal.removed > 0 {
                out = Curve::new(
                    removal.curve.cpts().to_vec(),
                    p,
                    removal.curve.knots().to_vec(),
                )?;
            }
        }
        if times(&out, t) >= p {
            return Ok(None);
        }
    }
    Ok(Some(out))
}

/// Whether `c`'s knots are a clamped, non-decreasing vector of `points + degree + 1` finite
/// numbers over a span of positive length.
fn knots_of(c: &Curve) -> bool {
    let (u, p) = (c.knots(), c.degree());
    let size = c.cpts().len().checked_add(p).and_then(|n| n.checked_add(1));
    Some(u.len()) == size
        && u.iter().all(|x| x.is_finite())
        && u.windows(2).all(|w| matches!(w, [a, b] if a <= b))
        && is_clamped(u, p)
        && matches!((u.first(), u.last()), (Some(a), Some(b)) if a < b)
}

/// Whether `after` starts with the first two points of `before` and ends with its last two.
fn ends_kept(before: &[CPoint], after: &[CPoint]) -> bool {
    before.get(..2).is_some_and(|b| after.get(..2) == Some(b))
        && before
            .len()
            .checked_sub(2)
            .and_then(|i| before.get(i..))
            .is_some_and(|b| after.len().checked_sub(2).and_then(|i| after.get(i..)) == Some(b))
}

#[cfg(test)]
#[path = "crv_common_knots_tests.rs"]
mod tests;
