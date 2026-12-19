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
//! [`common_knots_within`] starts from that union and removes the knots every curve lets go of
//! within a tolerance. The curves, each on `[0, 1]`, are the rows of one surface of degree 1
//! across them, and the kernel removes the surface's knots along the rows
//! ([`remove_knots_constrained`], The NURBS Book's A5.8 with Tiller's running bound, the
//! smallest error first). Between two rows that surface is a convex combination of them, so
//! the surface moves no farther anywhere than its rows move: a knot it removes within the
//! tolerance is one every row lets go of within it, and the rows stay on one knot vector.
//! Each row is then certified against its own curve
//! ([`crate::nurbs::crv_deviation::certified_distance`]): the result is taken only when every
//! bound is within the tolerance.
//!
//! The first and last distinct interior knots of the union are kept. Removing a knot of
//! multiplicity `s` at index `r` moves only the control points `r - p` to `r - s`, so with the
//! first interior knot kept every other removal starts at index 2 or later, and with the last
//! kept every one ends two before the last point: each curve keeps its first two and last two
//! control points as the union has them, bit for bit, so its ends, and its first derivative
//! there, are the union's (checked, not only argued). Curves that meet end to end, or run on
//! from each other at a speed, still do.
//!
//! Deviations: none (no upstream counterpart). Non-rational 3D curves with clamped knots only:
//! a rational or 2D curve gives no result (the caller keeps the exact union).

use crate::error::{Result, SolidError};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_deviation::certified_distance;
use crate::nurbs::crv_tool::p2::make_compatible_exact;
use crate::nurbs::geom::Interval;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::is_clamped;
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
/// `None` where nothing is gained or nothing is proved: a rational or 2D curve, a union with no
/// knot that can go, a certified bound past `tol`, or a curve whose first two or last two
/// points moved. The caller then keeps the exact union.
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
    let mut union = given.clone();
    make_compatible_exact(&mut union)?;
    let (q, v) = match union.first() {
        Some(c) => (c.degree(), c.knots().to_vec()),
        None => return Err(SolidError::invalid_input(OP, "fewer than two curves")),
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
    let reduced = remove_knots_constrained(&net, None, Some(&keep), tol, Direction::V)?;
    if reduced.m() >= net.m() {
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
