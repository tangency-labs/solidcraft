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
//! loft between a 201-point and a 151-point fit spline: 350 control points a row, where 120
//! keep both within 5e-6 mm).
//!
//! [`common_knots_within`] first puts each curve on the smoothness it has ([`on_its_smoothness`]):
//! a curve given as Bezier pieces, every inner knot full, comes down to simple knots where its
//! pieces run on smoothly. It then makes the union of those and removes the knots every curve
//! lets go of within the tolerance. The curves, each on `[0, 1]`, are the rows of one surface of
//! degree 1 across them, and the kernel removes the surface's knots along the rows
//! ([`remove_knots_constrained_polled`], The NURBS Book's A5.8 with Tiller's running bound, the
//! smallest error first). Between two rows that surface is a convex combination of them, so
//! the surface moves no farther anywhere than its rows move: a knot it removes within the
//! tolerance is one every row lets go of within it, and the rows stay on one knot vector.
//! Each row is then certified against its own curve
//! ([`crate::nurbs::crv_deviation::certified_distance`]): the result is taken only when every
//! bound is within the tolerance.
//!
//! **The certificate.** The removal's running bound is of the distance between the curves, the
//! certificate of that between the control points of their Bezier pieces, which hold the curves in
//! their hull and can be farther apart than the curves are (up to five times for a cubic: the
//! Bezier points of the Chebyshev polynomial of degree 3 are 1, -5, 5 and -1). So a removal that
//! spends nearly all of the tolerance can keep to it and still not be proved. The
//! removal is then made again with less to spend ([`within_the_certificate`]) instead of the exact
//! union kept with every knot it has.
//!
//! A knot still as full as the degree is only `C0` by its knots: moving a point beside it, by
//! however little, turns the tangent there, and a face built on the curves would be cut at it
//! (a loft main made as one face came out as 43). So a curve that keeps such a knot, a crease or
//! a jump of speed of its own, gives no result; every other result is `C1` by its knots alone,
//! and stays so on a surface: a result with two distinct knots so close that a B-spline
//! surface's knot fix-up would merge them or move them apart ([`knots_fixup_would_move`]) is
//! given up, since the surface would not pass through the rows certified here.
//!
//! **Shared knots.** Sections whose joints nearly agree may come here already moved onto
//! one knot (`sweep::loft_sections::runs`, which has every curve as Bezier pieces and gives the
//! two pieces beside a shared joint new widths). The curve is the same, but its speed now jumps at
//! that joint and at the joints either side by the knots' tiny difference, so the three stay
//! full; taking the jump out in place would move the curve along itself by the shift times the
//! speed, past the tolerance (100 mm over `[0, 1]`, a joint moved by 4e-7: 1.3e-5 mm at a joint
//! of a cubic). Where a curve keeps a full knot, every curve is therefore first put back on its
//! own knots ([`on_their_own_speed`]): the knots it does not need go, and each stretch between
//! two full knots gets the width that carries the speed across. No control point moves, so it is
//! the same curve, on knots moved by no more than [`KNOT_SHIFT`]; a joint whose speed jumps by
//! more than such a shift explains is the curve's own, and gives no result as before. The knots
//! that nearly agree are then two, and the removal takes one of them away where the tolerance
//! allows; where it leaves two within [`KNOT_SHIFT`] of each other, there is no result. (The
//! sharing reaches farther in a column shorter than its degree in mm, a cubic under 3 mm: two
//! knots it made one can then both stay here, farther apart than [`KNOT_SHIFT`].)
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
//! That union is the given curves' own, unless they were first put on their own knots: then it
//! is the union of the curves on those. Their end points are still the given ones bit for bit,
//! and their directions there the given ones within rounding, but a curve whose first knot `u`
//! went back by `d` (at most [`KNOT_SHIFT`]) starts at `u / (u - d)` times the given speed, a
//! change of up to about `1e-6 / u`, and its second point is the one on the union's first knot
//! there; the same at the other end. The speeds are those the curves had before their joints were
//! moved, so curves that ran on from each other then do so again.
//!
//! **Work.** The passes that take knots out of a curve poll the caller's cancel token once a knot,
//! and the removal along the union once for each knot it bounds and each step it takes, so a
//! cancellation or a spent fuel budget stops the work inside a column. The knots' multiplicities
//! are read in one pass ([`inner_knots`]).
//!
//! Deviations: none (no upstream counterpart). Non-rational 3D curves with clamped knots only:
//! a rational or 2D curve gives no result (the caller keeps the exact union).

use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::math::{EFF_ZERO_PARAM, EFF_ZERO_SQRT};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_deviation::{certified_distance, largest_coordinate};
use crate::nurbs::crv_tool::p2::make_compatible_exact;
use crate::nurbs::geom::{dist_cpt_cpt, Interval};
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::{is_clamped, knots_fixup_would_move};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p4::remove_knots_constrained_polled;

const OP: &str = "nurbs::crv_common_knots::common_knots_within";

/// Curves on one degree and one knot vector over `[0, 1]`, each within [`CommonKnots::bound`]
/// of the curve it was made from ([`common_knots_within`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CommonKnots {
    /// The curves, in the order given: one degree, one knot vector over `[0, 1]`.
    pub curves: Vec<Curve>,
    /// The largest of the curves' certified bounds: `|c(t) - c'(t)| <= bound` at every `t` of
    /// `[0, 1]`, `c` a given curve moved onto `[0, 1]` and `c'` its result, every rounding
    /// included. Where the curves were first put on their own knots (module docs), `c` is the
    /// given curve on those: the same points, its knots moved by [`KNOT_SHIFT`] at the most.
    pub bound: f64,
}

/// `curves` (at least two, each moved onto `[0, 1]` affinely) on one degree and one knot
/// vector: the exact union of their knots ([`make_compatible_exact`]) less every knot all of
/// them let go of within `tol`, the first and last distinct interior knots kept (module docs).
/// Each result lies within `tol` of its own curve (certified), its end points the curve's.
///
/// Its first two and last two control points are the exact union's, bit for bit, and so its end
/// derivatives, unless a curve keeps a full knot as given and all are first put on their own
/// knots (module docs, "Shared knots"). `tol` then holds against the given curve on its own knots
/// ([`CommonKnots::bound`]), the union is of the curves on those, and the end derivatives keep
/// their directions (within rounding) but may change in length, by up to about `1e-6` over the
/// length of the curve's first (last) knot span, relative.
///
/// `None` where nothing is gained or nothing is proved: a rational or 2D curve, a curve with a
/// crease or a jump of speed inside (a knot as full as its degree that cannot be thinned, the
/// curves on their own knots too), a union with no knot that can go, two knots left closer than
/// a surface keeps apart (or than [`KNOT_SHIFT`], the curves on their own knots), a certified
/// bound that stays past `tol` (module docs, "The certificate"), or a curve whose first two or last
/// two points the removal moved. The caller then keeps the exact union.
///
/// # Errors
///
/// `InvalidInput` for fewer than two curves, a `tol` that is not a positive number, or a knot
/// vector that is not a clamped one of the curve's size (checked before anything uses it);
/// those of the reparameterisation, of [`make_compatible_exact`], of the removal and of the
/// certificate (numbers not finite). `Cancelled` or `OutOfFuel` when `cancel`, polled as the
/// work goes (module docs), says stop; an unfired token changes nothing.
pub fn common_knots_within(
    curves: &[Curve],
    tol: f64,
    cancel: Option<&CancelToken>,
) -> Result<Option<CommonKnots>> {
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
    // the curves the results are certified against, what putting them there took, and how close
    // two knots of a result may be
    let (mut own, mut spent, mut least) = (given.clone(), 0.0, EFF_ZERO_PARAM);
    let mut on_simple = smoothed(&own, tol, cancel)?;
    if on_simple.is_none() {
        let Some((rows, by)) = on_their_own_speed(&given, cancel)? else {
            return Ok(None);
        };
        (own, spent, least) = (rows, by, KNOT_SHIFT);
        on_simple = smoothed(&own, tol, cancel)?;
    }
    let Some((mut union, moved)) = on_simple else {
        return Ok(None);
    };
    // (what these steps took of the tolerance is not left for the removal below)
    let left = tol - moved - spent;
    if left.is_nan() || left <= 0.0 {
        return Ok(None);
    }
    poll(cancel)?;
    make_compatible_exact(&mut union)?;
    let (q, v) = match union.first() {
        Some(c) => (c.degree(), c.knots().to_vec()),
        None => return Err(SolidError::invalid_input(OP, "fewer than two curves")),
    };
    // the size of the exact union of the curves as given: what a result has to come under
    poll(cancel)?;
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
    within_the_certificate(left, tol, |left| {
        let reduced =
            remove_knots_constrained_polled(&net, None, Some(&keep), left, Direction::V, cancel)?;
        if reduced.m() >= full || knots_fixup_would_move(reduced.v_knots(), least).is_some() {
            return Ok(Reduction::Nothing);
        }
        let mut made = Vec::new();
        let mut bound = 0.0_f64;
        for ((row, before), c) in reduced.rows().zip(&union).zip(&own) {
            poll(cancel)?;
            let after = Curve::new(row.to_vec(), reduced.q(), reduced.v_knots().to_vec())?;
            if !ends_kept(before.cpts(), after.cpts()) {
                return Ok(Reduction::Nothing);
            }
            let d = certified_distance(c, &after)? + spent;
            // (a NaN bound proves nothing)
            if d.is_nan() {
                return Ok(Reduction::Nothing);
            }
            bound = bound.max(d);
            made.push(after);
        }
        if made.len() != curves.len() {
            return Ok(Reduction::Nothing);
        }
        Ok(Reduction::Made(CommonKnots {
            curves: made,
            bound,
        }))
    })
}

/// What one removal along the union came to ([`within_the_certificate`]).
enum Reduction {
    /// Rows with their certified bound, within the tolerance or past it.
    Made(CommonKnots),
    /// Rows that are no result, whatever their bound.
    Nothing,
}

/// The rows `reduce` makes on the error it is given to spend, `spend` at first, certified within
/// `tol`: where their bound is past it, made again on less, by the share the bound was past it and
/// [`SPEND_LESS`], [`REDUCTIONS`] times in all (module docs, "The certificate"). `None` where
/// `reduce` has none or no bound came within `tol`.
fn within_the_certificate(
    mut spend: f64,
    tol: f64,
    mut reduce: impl FnMut(f64) -> Result<Reduction>,
) -> Result<Option<CommonKnots>> {
    for _ in 0..REDUCTIONS {
        match reduce(spend)? {
            Reduction::Nothing => return Ok(None),
            Reduction::Made(made) if made.bound <= tol => return Ok(Some(made)),
            Reduction::Made(made) => spend *= SPEND_LESS * (tol / made.bound),
        }
    }
    Ok(None)
}

/// How often the removal is made at the most where its certificate stays past the tolerance
/// ([`within_the_certificate`]).
const REDUCTIONS: usize = 4;

/// The share of what would bring a certificate past the tolerance onto it, the knots removed
/// staying the same, that the next removal may spend ([`within_the_certificate`]).
const SPEND_LESS: f64 = 0.9;

/// The share of the tolerance one step of [`on_its_smoothness`] may move a curve by.
const SMOOTH_SHARE: f64 = 0.01;

/// The most a knot moves where a curve is put back on its own knots ([`on_their_own_speed`]):
/// the fraction below which the kernel takes the two sides of a first derivative as one, within
/// which a loft's sections share a knot (`sweep::loft_sections`' `ONE_DERIVATIVE`, the same
/// number). Two knots left closer than this give no result. A column shorter than its degree in mm
/// shares knots farther apart (`runs::MIN_CONTROL_GAP`): a joint that moved by more than this
/// gives no result, and two it had made one may both stay where they are farther apart than this.
const KNOT_SHIFT: f64 = EFF_ZERO_SQRT;

/// How far, in units of the last place of a curve's largest coordinate, taking a knot it does not
/// need may move it: rounding, as a loft's runs allow their joints
/// (`sweep::loft_sections::runs::REMOVAL`, the same number).
const ROUNDING: f64 = 128.0;

/// The token's stop, if it has one (`None`: never).
fn poll(cancel: Option<&CancelToken>) -> Result<()> {
    cancel.map_or(Ok(()), |token| token.check(OP))
}

/// A distinct knot of a knot vector: its value, the index it first stands at and how often it
/// stands there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Knot {
    at: f64,
    first: usize,
    times: usize,
}

/// The distinct knots of the non-decreasing `knots`, in order: one pass, each knot read once.
fn distinct(knots: impl IntoIterator<Item = f64>) -> Vec<Knot> {
    let mut out: Vec<Knot> = Vec::new();
    for (first, at) in knots.into_iter().enumerate() {
        match out.last_mut() {
            Some(k) if k.at == at => k.times = k.times.saturating_add(1),
            _ => out.push(Knot {
                at,
                first,
                times: 1,
            }),
        }
    }
    out
}

/// The distinct interior knots of `c` (clamped): those that stand between its first and its last
/// `degree + 1` knots.
fn inner_knots(c: &Curve) -> Vec<Knot> {
    let order = c.degree().saturating_add(1);
    let end = c.knots().len().saturating_sub(order);
    let mut knots = distinct(c.knots().iter().copied());
    knots.retain(|k| k.first < end && k.first.saturating_add(k.times) > order);
    knots
}

/// `c` with its knot `t` taken out up to `most` times, each removal moving it by no more than
/// `tol` ([`Curve::remove_knot`], A5.8), and how often it went.
fn thinned(c: Curve, t: f64, most: usize, tol: f64) -> Result<(Curve, usize)> {
    let removal = c.remove_knot(t, most, tol)?;
    if removal.removed == 0 {
        return Ok((c, 0));
    }
    let thin = Curve::new(
        removal.curve.cpts().to_vec(),
        c.degree(),
        removal.curve.knots().to_vec(),
    )?;
    Ok((thin, removal.removed))
}

/// Each of `curves` on its smoothness ([`on_its_smoothness`]) and the most that moved one of
/// them (certified); `None` where one keeps a full knot, or `tol` is spent on it.
fn smoothed(
    curves: &[Curve],
    tol: f64,
    cancel: Option<&CancelToken>,
) -> Result<Option<(Vec<Curve>, f64)>> {
    let mut out = Vec::new();
    let mut most = 0.0_f64;
    for c in curves {
        let Some(smooth) = on_its_smoothness(c, SMOOTH_SHARE * tol, cancel)? else {
            return Ok(None);
        };
        poll(cancel)?;
        let moved = certified_distance(c, &smooth)?;
        // (a NaN bound proves nothing)
        if moved.is_nan() || moved >= tol {
            return Ok(None);
        }
        most = most.max(moved);
        out.push(smooth);
    }
    Ok(Some((out, most)))
}

/// Each of `curves` (non-rational, clamped, on `[0, 1]`) without the knots it does not need
/// (each removal within [`ROUNDING`]), then on the knots its own speed gives it
/// ([`at_one_speed`]), and the most the removals moved one of them (certified). `None` where
/// that moves a knot by more than [`KNOT_SHIFT`].
fn on_their_own_speed(
    curves: &[Curve],
    cancel: Option<&CancelToken>,
) -> Result<Option<(Vec<Curve>, f64)>> {
    let mut out = Vec::new();
    let mut most = 0.0_f64;
    for c in curves {
        let size = largest_coordinate(c);
        let mut own = c.clone();
        for k in inner_knots(c) {
            poll(cancel)?;
            (own, _) = thinned(own, k.at, k.times, ROUNDING * f64::EPSILON * size)?;
        }
        poll(cancel)?;
        let moved = certified_distance(c, &own)?;
        if moved.is_nan() {
            return Ok(None);
        }
        most = most.max(moved);
        let Some(even) = at_one_speed(&own)? else {
            return Ok(None);
        };
        out.push(even);
    }
    Ok(Some((out, most)))
}

/// `c` (non-rational, clamped, on `[0, 1]`) with its speed carried through each full interior
/// knot: the same control points, the stretch after such a knot scaled in the parameter by the
/// ratio of the speeds after and before it, the whole put back on `[0, 1]`. Between two full
/// knots the curve is a B-spline of its own, so a scale of its knots leaves its points as they
/// are: the curve is `c`, run through at other speeds. `None` where a side has no speed, a knot
/// would move by more than [`KNOT_SHIFT`], or two knots would meet.
fn at_one_speed(c: &Curve) -> Result<Option<Curve>> {
    let (p, u, pw) = (c.degree(), c.knots(), c.cpts());
    // each stretch: where it starts, where it goes before the whole is scaled, and its scale
    let mut stretches = vec![(0.0, 0.0, 1.0)];
    let (mut from, mut to, mut scale) = (0.0, 0.0, 1.0);
    for Knot {
        at: t,
        first,
        times,
    } in inner_knots(c)
    {
        if times < p {
            continue;
        }
        // the curve passes through the point before the knot's first index
        if first < 2 {
            return Ok(None);
        }
        let (Some(&[a, at, b]), Some(&before), Some(&after)) = (
            pw.get(first.saturating_sub(2)..=first)
                .and_then(|w| <&[CPoint; 3]>::try_from(w).ok()),
            u.get(first.saturating_sub(1)),
            u.get(first.saturating_add(p)),
        ) else {
            return Ok(None);
        };
        let arrives = dist_cpt_cpt(at, a) / (t - before);
        let leaves = dist_cpt_cpt(b, at) / (after - t);
        to += (t - from) * scale;
        from = t;
        scale *= leaves / arrives;
        if !(scale.is_finite() && scale > 0.0) {
            return Ok(None);
        }
        stretches.push((from, to, scale));
    }
    let total = to + (1.0 - from) * scale;
    let moved: Vec<f64> = u
        .iter()
        .map(|&x| {
            // the last stretch that starts at or before the knot (their starts increase)
            let after = stretches.partition_point(|s| s.0 <= x);
            let on = after.checked_sub(1).and_then(|i| stretches.get(i));
            match on {
                Some(&(from, to, scale)) if x > 0.0 && x < 1.0 => (to + (x - from) * scale) / total,
                _ => x,
            }
        })
        .collect();
    let near = |(a, b): (&f64, &f64)| (a - b).abs() <= KNOT_SHIFT;
    // (equal knots stay equal, distinct ones distinct and in order)
    let ordered = u
        .windows(2)
        .zip(moved.windows(2))
        .all(|(x, y)| matches!((x, y), ([a, b], [c, d]) if c <= d && (a == b) == (c == d)));
    if !(ordered && moved.iter().zip(u).all(near)) {
        return Ok(None);
    }
    Curve::new(pw.to_vec(), p, moved).map(Some)
}

/// `c` (non-rational, clamped) with each interior knot thinned to the multiplicity its
/// smoothness there needs, one at the least, each removal moving it by no more than `tol`
/// ([`Curve::remove_knot`], A5.8). `None` where a knot stays as full as the degree: the curve
/// is creased there or its speed jumps.
fn on_its_smoothness(c: &Curve, tol: f64, cancel: Option<&CancelToken>) -> Result<Option<Curve>> {
    let mut out = c.clone();
    for k in inner_knots(c) {
        poll(cancel)?;
        let mut left = k.times;
        if left > 1 {
            let (thin, gone) = thinned(out, k.at, left.saturating_sub(1), tol)?;
            out = thin;
            left = left.saturating_sub(gone);
        }
        if left >= c.degree() {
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
