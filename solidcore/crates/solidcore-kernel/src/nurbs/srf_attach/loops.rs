//! The exact side of a filled sheet's attachments: targets
//! round a closed run, and the kink's directions (the bisector at a split point or a passed reflex
//! vertex).
//!
//! Not upstream.
//!
//! # A closed run
//!
//! A sheet side with no corner goes round a whole loop: its chain is closed and its run starts and
//! ends at its anchor, a join point of the run and a vertex of the chain. [`closed_side_plan`] works
//! it as [`super::targets::side_plan`] works an open side, the pieces scaled by constants walking
//! round from the anchor so the weights agree at every vertex (`stretch_targets`), and then makes
//! the anchor one inner vertex. Walked round a cycle, every vertex agrees
//! except the anchor itself: there the last piece's homogeneous rows are `K` times the first
//! piece's, `K = w_last(anchor) / w_first(anchor)`, the product of the pieces' end-weight ratios.
//! The anchor's common values are found with the incoming piece's end brought into the outgoing
//! piece's scale (divided by `K`), and each piece receives them in its own weight: the first as
//! found, the last times `K` (as [`super::corner::corner_solve`] pins a corner, each side in its
//! own weight). No weight function is applied: the anchor is a join point, so the two strips there
//! are different faces, and two faces share an edge as one rational curve, not as one set of
//! homogeneous coefficients (Farin, *NURBS: From Projective Geometry to Practical Use*, 1999,
//! ch. 4: rational forms are defined up to a common factor). So a closed run's degree along is
//! that of its pieces in an open run. The anchor's fade length is the shorter of its two spans.
//! `K` is kept in the plan ([`super::targets::SidePlan::wrap`]); `K = 1` exactly when every
//! piece's end weights are equal along the walk, which every polynomial edge has.
//!
//! **The curve's one point.** [`meet_at_wrap`] makes the last piece's `T_0` end and the first
//! piece's `T_0` start one point, their homogeneous mean in the last piece's scale,
//! `m = (P_last + K P_first) / 2`, the first receiving `m / K`: with `K = 1` it is
//! [`super::targets::meet_at_vertices`]'s mean.
//!
//! **The wrap pair** (the run's last face and its first). Every other join of the run has its
//! column copied by [`super::strip::share_column`]; the wrap pair's columns differ by the constant
//! `K`, so its column is copied by [`super::strip::share_column_scaled`] with `1/K`, the mismatch
//! measured after the scaling. With `K = 1` the wrap pair runs today's code.
//!
//! # Bisectors at kinks
//!
//! **G1 and G2** ([`super::targets::Vertex::bisect`], which carries the G0 bisector `b` below):
//! at a split point or a passed reflex vertex each piece's cross direction is `b` projected into
//! its own tangent plane, whatever the free row, its length the free row's (the
//! [`super::targets`] notes). Where the two pieces share one tangent plane `T_P` holding both
//! tangents, `b` lies in `T_P` and both take it: the bisector in `T_P`, the only plane where G1
//! holds, and the strip's row 1 is `P_0 + (t_1/m) T_1` for every `s`, so `S_t(v) ∥ b` and each
//! region corner at `v` is half the angle. At a smooth split point the projection is `T_P`'s leave
//! direction (as on an open side). Where the planes differ (a crease vertex) the two projections
//! differ and
//! the open side's vertex rule fades G1 (G2) to G0 at `v` from their mean, which keeps a component
//! along
//! `b` of the mean of the projections' lengths: it does not collapse where a loop crosses a step,
//! as the mean of two in-plane bisectors pointing apart would.
//!
//! **G0** ([`kink_bisector`]): the unit bisector of the interior angle in the plane of the two
//! tangents, `b = n_s × (t_- + t_+)` normalised, with `n_s = sign(A · n_c) n_c`, `n_c` the unit
//! normal `t_- × t_+` of the corner plane and `A` the loop's vector area (the opening on the loop's
//! left about `A`); at a smooth point, the tangents within the face check's `ANG_TOL_DEG` of
//! running on (the turn `query::rim_turn` reads as exactly straight), `n_s` is `Â` made orthogonal
//! to the incoming tangent. There the corner plane's normal is rounding's, not the loop's: two
//! arcs of one circle whose end tangents differ in their last bits (edges a boolean made) gave a
//! normal in any direction, and a bisector out of the loop's plane (on a plane pocket rim cut by a
//! boolean, the start's kink points were held far off the plane). Checks: the square corner `t_- =
//! x`, `t_+ = y` with `A = z` gives
//! `(−1, 1)/√2`; the L's inner corner `t_- = x`, `t_+ = −y` gives `(1, 1)/√2`. A planar loop's
//! bisectors lie in its plane, so its start stays planar. The fill's start fixes
//! `S_t(v) = λ_v b` with `λ_v` the mean arc length per knot unit.
//!
//! # Wraps (as on an open side)
//!
//! [`super::corner::corner_solve`] is not changed: a corner whose side `b` leans into side `a`'s
//! neighbour beyond its rounding bound is refused ([`super::targets::WRAP_START`],
//! [`super::targets::WRAP_END`]), at asked and default orders alike. A run
//! meeting itself at one corner is solved there with its one plan read at its two
//! ends, by its caller.
//!
//! Deviations: none (no upstream counterpart). Every step is a fixed sequence over the input's
//! pieces and vertices, polling the cancel token as [`super::targets::side_plan`] does.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::{Result, SolidError};
use crate::geom::tol::ANG_TOL_DEG;
use crate::kernel::CancelToken;
use crate::math::{det, Vec3};
use crate::nurbs::math::CPoint;

use super::targets::{
    side_plan, side_plan_orders, solve_meeting, End, EndValues, SideInput, SidePlan, Vertex,
};
use super::PieceTargets;

const OP: &str = "nurbs::srf_attach::loops";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// `c` times `f`, all four coordinates.
fn times(c: CPoint, f: f64) -> CPoint {
    CPoint::new(c.x * f, c.y * f, c.z * f, c.w * f)
}

/// A piece's rows at an end brought into a scale `f` times theirs: every row times `f`.
fn scaled_end(e: &End, f: f64) -> End {
    End {
        e: times(e.e, f),
        e1: times(e.e1, f),
        e2: times(e.e2, f),
        nu: times(e.nu, f),
        nuu: times(e.nuu, f),
        nus: times(e.nus, f),
    }
}

/// End values brought from one homogeneous scale into another `f` times it: the vectors (the
/// common values and the residuals) times `f`; the coefficients `α, β, ρ, γ, δ, κ` stay, since
/// they multiply rows that scale with them.
fn scaled_values(v: &EndValues, f: f64) -> EndValues {
    EndValues {
        r1: times(v.r1, f),
        c1: times(v.c1, f),
        r2: times(v.r2, f),
        c2: times(v.c2, f),
        ..*v
    }
}

/// A closed run's side planned up to its vertex values (module notes): [`side_plan`] with the
/// anchor made one inner vertex between the last stretch and the first, and the run's `K` kept
/// ([`SidePlan::wrap`]). `side.vertices` are the pieces' plus one as for an open side, its first and
/// its last both the anchor (the first's free row is the anchor's; the fade is the shorter of the
/// two).
///
/// Refused: a side that names a corner (a closed run has none), a weight at the anchor that is not
/// positive; [`side_plan`]'s and the vertex's refusals.
pub fn closed_side_plan(side: &SideInput<'_>, cancel: Option<&CancelToken>) -> Result<SidePlan> {
    closed_plan_with(side, None, cancel)
}

/// [`closed_side_plan`] with an order per piece ([`super::targets::side_plan_orders`]): the anchor,
/// where the last piece meets the first, solved by
/// the `solve_meeting` rule of [`super::targets`] when their orders differ. With every order the side's,
/// this is [`closed_side_plan`].
///
/// Refused: [`closed_side_plan`]'s and [`super::targets::side_plan_orders`]' refusals.
pub fn closed_side_plan_orders(
    side: &SideInput<'_>,
    orders: &[usize],
    cancel: Option<&CancelToken>,
) -> Result<SidePlan> {
    closed_plan_with(side, Some(orders), cancel)
}

/// [`closed_side_plan`] and [`closed_side_plan_orders`].
fn closed_plan_with(
    side: &SideInput<'_>,
    orders: Option<&[usize]>,
    cancel: Option<&CancelToken>,
) -> Result<SidePlan> {
    if side.corners.iter().any(|&c| c) {
        return Err(invalid("a closed run has no corner"));
    }
    let (Some(first_v), Some(last_v)) = (side.vertices.first(), side.vertices.last()) else {
        return Err(invalid("one vertex per piece end is needed"));
    };
    let anchor = Vertex {
        d_free: first_v.d_free,
        fade: first_v.fade.min(last_v.fade),
        bisect: first_v.bisect,
    };
    let mut plan = if let Some(list) = orders {
        side_plan_orders(side, list, cancel)?
    } else {
        side_plan(side, cancel)?
    };
    let last = plan
        .rows
        .len()
        .checked_sub(1)
        .ok_or_else(|| invalid("a side with no piece"))?;
    let meeting = [plan.stretch_order(last)?, plan.stretch_order(0)?];
    let (Some(head), Some(tail)) = (plan.rows.first(), plan.rows.get(last)) else {
        return Err(invalid("a side with no piece"));
    };
    let outgoing = head.end(false)?;
    let incoming = tail.end(true)?;
    let k = incoming.e.w / outgoing.e.w;
    if !(k > 0.0 && k.is_finite()) {
        return Err(invalid(
            "a weight that is not positive at a closed run's anchor",
        ));
    }
    let brought = scaled_end(&incoming, 1.0 / k);
    let [l, r] = solve_meeting([Some(&brought), Some(&outgoing)], &anchor, meeting, false)?;
    let (Some(l), Some(r)) = (l, r) else {
        return Err(invalid("a closed run's anchor without its two pieces"));
    };
    plan.faded |= l.faded || r.faded;
    if let Some(slot) = plan.ends.get_mut(last) {
        *slot = scaled_values(&l, k);
    }
    if let Some(slot) = plan.starts.first_mut() {
        *slot = r;
    }
    if let Some(f) = plan.fades.first_mut() {
        f[0] = anchor.fade;
    }
    if let Some(f) = plan.fades.get_mut(last) {
        f[1] = anchor.fade;
    }
    plan.wrap = Some(k);
    // the anchor's values are the first and last runs' ends
    super::targets::run_values(&mut plan)?;
    Ok(plan)
}

/// The closed run's `T_0` made one point at its anchor (module notes): the last piece's end and the
/// first piece's start set to `m = (P_last + k P_first) / 2` and `m / k`, `k` the run's `K`. With
/// `k = 1` this is [`super::targets::meet_at_vertices`]'s mean.
///
/// Refused: no piece, a piece without its curve, a weight that is not positive, a `k` that is not
/// positive and finite.
pub fn meet_at_wrap(pieces: &mut [PieceTargets], k: f64) -> Result<()> {
    if !(k > 0.0 && k.is_finite()) {
        return Err(invalid(
            "a weight that is not positive at a closed run's anchor",
        ));
    }
    let end = |t: Option<&PieceTargets>, last: bool| -> Result<CPoint> {
        let c = t
            .and_then(|t| t.rows.first())
            .ok_or_else(|| invalid("a piece without its curve"))?;
        let p = if last {
            c.cpts().last()
        } else {
            c.cpts().first()
        };
        let p = p
            .copied()
            .ok_or_else(|| invalid("an empty control polygon"))?;
        if !(p.w > 0.0 && p.w.is_finite()) {
            return Err(invalid("a weight that is not positive at a vertex"));
        }
        Ok(p)
    };
    let a = end(pieces.last(), true)?;
    let b = end(pieces.first(), false)?;
    let m = if k == 1.0 {
        super::field::lin4(0.5, a, 0.5, b)
    } else {
        super::field::lin4(0.5, a, 0.5 * k, b)
    };
    let to_first = if k == 1.0 { m } else { times(m, 1.0 / k) };
    if let Some(c) = pieces.last_mut().and_then(|t| t.rows.first_mut()) {
        if let Some(slot) = c.cpts_mut().last_mut() {
            *slot = m;
        }
    }
    if let Some(c) = pieces.first_mut().and_then(|t| t.rows.first_mut()) {
        if let Some(slot) = c.cpts_mut().first_mut() {
            *slot = to_first;
        }
    }
    Ok(())
}

/// Whether a loop runs on at a vertex, `t_in` and `t_out` its incoming and outgoing tangents (any
/// lengths): the angle `φ` between `−t_in` and `t_out` (the face check's own quantity, the
/// arctangent of the cross product's length over the dot product, in degrees) is within the check's
/// `ANG_TOL_DEG` of 180°. The one test of a straight point: `query::rim_turn` reads such a vertex
/// as straight, `θ = 180°`, and [`kink_bisector`] takes its bisector from the loop's area, not
/// from the corner plane, whose normal there is rounding's.
#[must_use]
pub fn runs_on(t_in: Vec3, t_out: Vec3) -> bool {
    let back = -t_in;
    let phi = det::atan2(back.cross(t_out).length(), back.dot(t_out)).to_degrees();
    phi > 180.0 - ANG_TOL_DEG
}

/// The unit bisector of a loop's interior angle at a kink, in the plane of the two tangents
/// (module notes, G0): `t_in` and `t_out` the incoming and outgoing edges' tangents at the vertex,
/// running the loop's way, and `area` the loop's vector area (the opening on its left about it).
///
/// Where the tangents run on ([`runs_on`], as `query::rim_turn` reads a straight point), the corner
/// plane is not used: its normal there is rounding's.
///
/// Refused: a tangent or the area that is zero or not finite, tangents that turn straight back (a
/// cusp or a slit, which the layout refuses first), and an area along a smooth point's tangent.
pub fn kink_bisector(t_in: Vec3, t_out: Vec3, area: Vec3) -> Result<Vec3> {
    let unit = |v: Vec3, why: &'static str| {
        v.length_and_unit()
            .map(|(_, u)| u)
            .filter(|u| u.x.is_finite() && u.y.is_finite() && u.z.is_finite())
            .ok_or_else(|| invalid(why))
    };
    let a = unit(t_in, "a kink's incoming tangent is zero")?;
    let b = unit(t_out, "a kink's outgoing tangent is zero")?;
    let n_area = unit(area, "a loop with no vector area")?;
    let sum = a + b;
    let cross = a.cross(b);
    // a smooth point: the tangents within the check's angle of running on (module notes, G0)
    let n_s = if runs_on(a, b) {
        unit(
            n_area - a * n_area.dot(a),
            "a loop's vector area along its tangent at a smooth point",
        )?
    } else {
        let n_c = unit(cross, "a kink's corner plane has no normal")?;
        if n_area.dot(n_c) < 0.0 {
            -n_c
        } else {
            n_c
        }
    };
    unit(
        n_s.cross(sum),
        "a kink whose tangents turn straight back has no bisector",
    )
}

#[cfg(test)]
mod tests;
