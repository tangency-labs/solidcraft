//! The faces along an attached side made to hold the side's targets exactly: each face raised
//! and refined so the targets fit its net, its rows `0..=k` from the side set from the targets
//! with the clamped end formulas, the rows behind them kept. The side then holds `T_0..T_k`
//! exactly and the far side of each face is unchanged. Also: the raise, refinement and first-span
//! halving [`crate::nurbs::srf_match`] shares ([`refine_for_rows`]), the corner block where two
//! attached sides meet ([`corner_block`]), and exact copies between the kernel's [`Surface`] and
//! `solidcore-nurbs`'s `NurbsSurface` and `Tensor`.
//!
//! Not upstream.
//!
//! **Frame.** [`exact_side`] and [`corner_block`] work in the frame of
//! [`crate::nurbs::srf_attach`]: `u` along the side, `v` across it, the side at `v = v_min`. A
//! face that meets its side another way is turned by its caller first (`swap_uv`, a reversal),
//! as `srf_match` turns its surface. "Row `i`" is the line of control points with `v` index `i`;
//! "column `j`" the line with `u` index `j`. [`refine_for_rows`] takes the direction across as an
//! argument, so `srf_match`, whose turned frame has the boundary at `u = u_min`, calls it too.
//!
//! **The end derivatives across** (Piegl and Tiller, *The NURBS Book*, eq. 3.8, used twice: the
//! derivative of a B-spline of degree `m` on knots `v_0..` is a B-spline of degree `m - 1` on the
//! knots `v_1..`). For a clamped knot vector `v_0 = .. = v_m < v_(m+1) <= ..` and control points
//! `P_0, P_1, ..` across:
//!
//! ```text
//! S(v_0)   = P_0
//! S'(v_0)  = c1 (P_1 - P_0),                     c1 = m / (v_(m+1) - v_1)
//! S''(v_0) = c2 (P_2 - P_1) - c3 (P_1 - P_0),    c2 = m (m - 1) / ((v_(m+1) - v_2) (v_(m+2) - v_2))
//!                                                c3 = m (m - 1) / ((v_(m+1) - v_2) (v_(m+1) - v_1))
//! ```
//!
//! A tensor face's rows are curves on its `u` degree and knots, and `∂^j S^h / ∂v^j` at `v_0` is
//! the same linear combination of rows 0..=j, coefficient by coefficient (the net enters the
//! surface linearly). So when each target `T_j` is a curve on the face's own `u` degree and knots,
//! setting every column by
//!
//! ```text
//! P_0 = T_0
//! P_1 = P_0 + T_1 / c1
//! P_2 = P_1 + (T_2 + c3 (P_1 - P_0)) / c2
//! ```
//!
//! makes `∂^j S^h / ∂v^j (u, v_0) = T_j(u)` for every `u`, exactly up to the rounding of the
//! coefficients. All of it is homogeneous: the net is `(w P, w)`, `T_j` the `j`-th derivative of
//! `S^h`. On a Bézier span across, `[0, t_1]`, `c1 = m / t_1` and `c2 = c3 = m (m - 1) / t_1^2`,
//! which is `P_1 = P_0 + (t_1 / m) T_1` and `P_2 = 2 P_1 - P_0 + t_1^2 / (m (m - 1))
//! T_2` (Farin, *Curves and Surfaces for CAGD*, the Bézier end derivatives); the general form
//! covers a face that is not Bézier across, and the halved faces below.
//!
//! **One homogeneous factor for the whole face.** A rational side's `T_0 = E^h` carries the
//! curve's weight `w_E(u)`, and so do `T_1`, `T_2`: they are built from `E^h` and the neighbour's
//! field in the same homogeneous scale (each piece's field scaled with its curve so the weights
//! agree at the vertices, [`super::targets`]; an iso line's rows share the neighbour's weights
//! along it, an analytic field's cross derivatives are directions of weight 0 built from
//! `E^h`). The face's rows behind them are the cage's, of weight 1. Where `w_E` is only `C0`
//! (the join of two rational arcs: its derivative jumps), rows `0..=k` and the rows behind
//! would then join differently, and the face would crease there, more the deeper into it. So
//! before its rows are set, a face whose `T_0` has a weight that is not exactly 1 everywhere
//! ([`edge_scale`]; a constant weight `k != 1`, which a piece scaled to meet its neighbour's
//! weight has, included) is multiplied, row by row along `u`, by
//! `w_E(u)` (the product of a function and a curve,
//! [`super::field`]'s, raising the degree along by `w_E`'s). This changes no point: with
//! `f(u) > 0`, `S = Σ B_i(t) f P_i / Σ B_i(t) f w_i` is the face's own surface (homogeneous
//! coordinates are defined up to a common factor: Farin, *NURBS: From Projective Geometry to
//! Practical Use*, 1999, ch. 4, and *Curves and Surfaces for CAGD*, the projective invariance
//! of rational forms). Then every row carries the joint the same way, and the normal across a
//! joint is continuous wherever the curve and its neighbour are G1 there, as the neighbour's own
//! face is. A side whose weights are all exactly 1 is not multiplied: its faces are as before,
//! bit for bit. The factor's coefficients and the face's weights are positive, so the product's are.
//!
//! **What stays.** Rows `k + 1..=m` are not touched (beyond the factor above). The value and first two derivatives across
//! at the far side `v = v_end` depend only on the last three rows (eq. 3.8 at the other end), and
//! those are untouched rows when `m >= k + 3`. So the face is raised across to `m = 3` (G0), 4
//! (G1) or 5 (G2), and meets the face behind it C2 as before.
//!
//! **The targets fitted to the face** (no shape changes). Along `u`, the face and the targets are
//! raised to `q = max(3, the face's degree, deg T_j)` (degree elevation, *The NURBS Book* §5.5,
//! A5.9), then the union of their knots, each value at its largest multiplicity, is inserted
//! into the face and into each target (knot refinement, §5.3, A5.4). A target's knots are first
//! mapped onto its face's `u` range, which the contract makes the same range: the map only moves
//! rounding. The end column of a clamped face and the end control point of a clamped curve are
//! its end values, which neither elevation nor insertion changes; they are copied back from before
//! the refinement, so the refinement's rounding cannot part two faces that share a column. Across
//! `v` every face of the side has the same degree and knots (one side, one depth), so one `c1, c2,
//! c3` serves them all and a shared column is set from the same numbers on both faces.
//!
//! **Knots that are one.** A target's inner knots reach the face's `u` through affine maps: a
//! field's knot from the neighbour's own parameter onto the side's (a cut where the targets jump,
//! `targets::stretches`), a vertex's fade one cage span from such a cut, and the piece's
//! reparametrisation onto its range. Where such a knot is a knot of the face in exact arithmetic
//! (a circle of two arcs whose joint is the middle of a side of an even number of spans: the
//! cylinder's arc-length form maps its middle knot to `2.0000000000000004` on a side of 4 spans,
//! the cage's own line at 2), the two would part by the maps' rounding and leave a span of
//! rounding width, a C0 break of the face with a crease across it. So before the union, a
//! target's inner knot within [`KNOT_REACH`] of a face knot (relative to the face's range) is moved
//! onto it, unless that would give the knot more than `p` copies in the target. The move changes
//! the target by the map's rounding only. The bound counts the maps' roundings: each value is at
//! most `|u_l| + |u_r|`, the fraction `(s - s_0) / (s_1 - s_0)` takes three roundings, its image
//! `u_0 + f (u_1 - u_0)` three more, a fade's offset one and the piece's reparametrisation three:
//! ten roundings of quantities at most twice that size, `γ_10 · 2 ≤ 21u` of it, taken as
//! `16ε = 32u`.
//!
//! **Weights.** A rational face needs positive weights. The weights of rows `1..=k` are checked
//! exactly on their coefficients. Where one is not, the first span across is halved for every face
//! of the side together (so a shared column stays shared): `t_1 / 2` inserted `m - 2` times, which
//! leaves the face C2 there, then rows `0..=k` set again from the targets on the new first span.
//! The rows set are supported on `[v_0, v_(k+m+1)]`, inside the new first span because `k <= m -
//! 3`, so the change stays in it and joins the rest C2. Why it ends: after `h` halvings the first
//! span is `t = t_1 / 2^h` with `v_(m+1) = v_(m+2) = t` (multiplicity `m - 2 >= 2` where `k = 2`),
//! so `w(P_1) = w(P_0) + (t / m) w(T_1)` and `w(P_2) = 2 w(P_1) - w(P_0) + t^2 / (m (m - 1))
//! w(T_2)` both tend to `w(P_0) = w(T_0)`, fixed and positive, linearly in `t`. The halvings are
//! bounded by [`MAX_WEIGHT_HALVINGS`]; past it the side is refused ([`WEIGHT_BOUND`]). A row-0
//! weight that is not positive is `T_0`'s own, which no halving changes: refused at once. This is
//! the construction, decided by an exact sign test, not a retry.
//!
//! ***The corner block.** Where side `a` (its rows: the T side,
//! its edge at `v = 0`) and side `b` (its columns: the S side, its edge at `u = 0`) are both
//! attached to one corner face, each side's construction leaves its own version of the face.
//! Side `a` fixes `∂_v^m S^h(u, 0)` for `m <= k_a` and side `b` fixes `∂_u^l S^h(0, v)` for
//! `l <= k_b`, so both fix the mixed derivatives
//!
//! ```text
//! D_lm = ∂_u^l ∂_v^m S^h(0, 0),   0 <= l <= k_b,  0 <= m <= k_a.
//! ```
//!
//! On a common refinement, the overlap coefficients `Q_ij` (`i <= k_a` along `v`, `j <= k_b`
//! along `u`) are one and the same invertible triangular function of `{D_lm : l <= j, m <= i}`
//! for both versions (the clamped end formulas, Piegl and Tiller eq. 3.8, applied along `u` to
//! the rows and along `v` to the columns: `Q_ij` enters `D_lm` first at `l = j`, `m = i`, with a
//! nonzero factor). So the two versions' overlap blocks agree exactly when every `D_lm` does:
//! that is the corner condition [`super::corner`] solves and fades, so after it the versions
//! differ there by rounding.
//!
//! **The face is a sum, not a choice of coefficients.** The corner face lies in both sides' first
//! spans across, so each side's change reaches over all of it, and the knots each side's targets
//! bring along it (a chain vertex inside the corner face, the targets' own knots) are inside the
//! other side's first span across: inserting them spreads that side's changed rows into the
//! rows behind (Boehm insertion mixes neighbouring rows). So no choice of coefficients by index
//! from the two refined versions is either side's construction. With `c` the face as the cage had
//! it, `A = a - c` is `a`'s change (its rows `0..=k_a` on `a`'s own basis across, and 0 to second
//! order at the far side) and `F = b - c` `b`'s; the face is `a + F - P` with `P` the transfer of
//! `F`'s jet across `a`'s edge onto `a`'s own basis: `P = w_b(v) Σ_{i <= k_a} N_i(v) g_i(u)`, the
//! rows `g_i` solved from `∂_v^k P(u, 0) = ∂_v^k F(u, 0)`, `k <= k_a` (the clamped end formulas on
//! the common refinement for `F`'s jet, Leibniz for `w_b`, and the clamped end formulas on `a`'s
//! basis for the rows). Then the face keeps `a`'s jet across `a`'s edge exactly; it keeps `b`'s
//! across `b`'s edge exactly where `P`'s jet there equals `A`'s, which is the corner condition
//! (C) (both are the same triangular function of the mixed derivatives); it is `a` at the far
//! side along `a` (where `F` and `P` vanish to second order) and `b` at the far side along `b`
//! (where `A` and `P` do), so it meets both next strips as before. All of it is linear and exact
//! on the common refinement. Then row 0 is `a`'s edge and column 0 `b`'s, always, and `Q_00` and
//! the overlap's entries with `i, j >= 1` are the winner's (the lower order, `a` on a tie: the
//! attachment's one tie rule), which the sum equals to rounding. The winner's weights
//! were checked (or its first span halved), so they are positive. The largest difference of the
//! two versions over the overlap is returned ([`CornerBlock::mismatch`]), rounding where the
//! corner was solved. Each version carries its own side's scale (`a`'s `w_a(u)`, the weights of
//! its row 0; `b`'s `w_b(v)`, of its column 0: the factors [`exact_side`] multiplied their faces
//! by, [`SideFaces::scales`], joined over the version's pieces by [`version_scale`]), so before
//! they are combined `a`'s is multiplied by `w_b(v)`, `b`'s by `w_a(u)` and the cage's by both:
//! all three are then the face times `w_a(u) w_b(v)`, in one homogeneous scale. A version that
//! carries no factor is not multiplied. Each factor is taken on the edge's own degree, not as the
//! row's weights, which are the same function raised to the face's degree along the side: so the
//! corner face is of degree `max(p_a, d_b + deg w_a, 3 + deg w_a)` along `u` (`p_a` the degree
//! `a`'s targets raise it to, `d_b` the degree across `b`), and likewise along `v`, not
//! `d_b + p_a` (beside a circle's arc at Curvature `5 + 8`, past the degrees the offset's
//! certificates take). The columns the corner face shares with the next
//! strip, and its edges, are the same curves as the strip's to rounding, not bit for bit: the
//! factor and the knot union change their coefficients.
//!
//! **Per-edge orders** ([`exact_side_orders`]). A
//! side whose faces differ in order is raised across to its highest degree on its one knot vector
//! and made exact in one halving loop; at each vertex where the order drops, the higher face's
//! orders above the lower's ease, over about one cage span ending on a knot the faces have, to the
//! lower face's built cross derivatives extended to second order along the side, so the two faces
//! meet C2 across the vertex's column, and that column is made the lower face's, bit for bit.
//! [`exact_side`] is the one-order case, call for call.
//!
//! Deviations: none (no upstream counterpart). Bounds: [`MAX_ROW_HALVINGS`] and
//! [`MAX_WEIGHT_HALVINGS`] halvings across; no recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing weight tests

use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::funcs_basic::CurveFunction;
use crate::nurbs::geom::Interval;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_attach::field::{coord, deriv, fmul, homog, join};
use crate::nurbs::srf_attach::{PieceTargets, MAX_ORDER};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p1::{insert_knot, insert_knots};
use crate::nurbs::srf_tool::p2::elevate_degree;
use crate::query::face_chart::natural_normal;
use solidcore_nurbs::spline::{HPoint, NurbsSurface};
use solidcore_nurbs::tspline::Tensor;

const OP: &str = "nurbs::srf_attach::strip::exact_side";
const OP_CORNER: &str = "nurbs::srf_attach::strip::corner_block";
const OP_CONVERT: &str = "nurbs::srf_attach::strip::convert";
const OP_SHARE: &str = "nurbs::srf_attach::strip::share_column";
const BAD_TENSOR: &str = "a tensor surface whose knots, degrees and controls do not agree";

/// The most halvings of the first span [`refine_for_rows`] makes to have rows enough.
pub const MAX_ROW_HALVINGS: usize = 8;

/// The most halvings of the first span across a side [`exact_side`] makes for positive weights:
/// past it the strip would be thinner than 1/65536 of its depth, and the target's weights change
/// faster than any face can follow.
pub const MAX_WEIGHT_HALVINGS: usize = 16;

/// The reason [`exact_side`] refuses a side whose weights stay non-positive past
/// [`MAX_WEIGHT_HALVINGS`]: its caller names the side.
pub const WEIGHT_BOUND: &str =
    "the weights next to the side stay non-positive past the halving bound";

fn invalid(op: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(op, reason)
}

// ---- the shared raise, refinement and halving ---------------------------------------------------

/// The degrees a face is raised to before its rows next to a side are set: across the side and
/// along it. A degree at or below the face's own leaves that direction as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowDegrees {
    /// The degree across the side.
    pub across: usize,
    /// The degree along the side.
    pub along: usize,
}

/// `s` raised across (`across`, the direction leaving the side) and along to `degrees`, the knots
/// `knots_along` gives for the raised surface inserted along, and the first span across halved
/// (one knot at its middle) until the net has at least `rows + 2` rows across. The surface's
/// shape does not change. `srf_match` and [`exact_side`] both refine with this, in this order.
///
/// # Errors
/// `InvalidInput` (from `op`) for `across` [`Direction::UV`], a knot vector shorter than its
/// degree, or rows enough not reached in [`MAX_ROW_HALVINGS`] halvings; the errors of
/// `knots_along`, the degree elevation and the knot insertion.
pub fn refine_for_rows(
    s: Surface,
    across: Direction,
    degrees: RowDegrees,
    knots_along: impl FnOnce(&Surface) -> Result<Vec<f64>>,
    rows: usize,
    op: &'static str,
) -> Result<Surface> {
    let along = other(across, op)?;
    let (da, _) = degrees_of(&s, across);
    let mut s = if da < degrees.across {
        elevate_degree(&s, degrees.across - da, across)?
    } else {
        s
    };
    let (_, dl) = degrees_of(&s, across);
    if dl < degrees.along {
        s = elevate_degree(&s, degrees.along - dl, along)?;
    }
    let mut add = knots_along(&s)?;
    if !add.is_empty() {
        add.sort_by(f64::total_cmp);
        s = insert_knots(&s, &add, along)?;
    }
    for _ in 0..MAX_ROW_HALVINGS {
        if last_row(&s, across) > rows {
            break;
        }
        s = halve_first(&s, across, 1, op)?;
    }
    if last_row(&s, across) < rows.saturating_add(1) {
        return Err(invalid(op, "the surface cannot be refined to rows enough"));
    }
    Ok(s)
}

/// `s` with the middle of its first span across (`across`) inserted `times` times.
///
/// # Errors
/// `InvalidInput` (from `op`) for [`Direction::UV`] or a knot vector shorter than its degree;
/// the errors of the knot insertion (a multiplicity above the degree).
pub fn halve_first(
    s: &Surface,
    across: Direction,
    times: usize,
    op: &'static str,
) -> Result<Surface> {
    let (p, knots) = match across {
        Direction::U => (s.p(), s.u_knots()),
        Direction::V => (s.q(), s.v_knots()),
        Direction::UV => return Err(invalid(op, "a direction across that is both")),
    };
    let (Some(&a), Some(&b)) = (knots.get(p), knots.get(p.saturating_add(1))) else {
        return Err(invalid(op, "a knot vector shorter than its degree"));
    };
    insert_knot(s, (a + b) / 2.0, times, across)
}

/// The clamped end coefficient `c1 = p / (u_(p+1) - u_1)`: `S'(u_0) = c1 (P_1 - P_0)`.
///
/// # Errors
/// `InvalidInput` (from `op`) for a knot past the vector or an empty first span.
pub fn first_coefficient(knots: &[f64], p: usize, op: &'static str) -> Result<f64> {
    Ok(p as f64 / span(knots, p.saturating_add(1), 1, op)?)
}

/// The clamped end coefficients `(c2, c3)`: `S''(u_0) = c2 (P_2 - P_1) - c3 (P_1 - P_0)`, with
/// `c2 = p (p - 1) / ((u_(p+1) - u_2) (u_(p+2) - u_2))` and `c3 = p (p - 1) / ((u_(p+1) - u_2)
/// (u_(p+1) - u_1))`.
///
/// # Errors
/// `InvalidInput` (from `op`) for degree 0, a knot past the vector or an empty first span.
pub fn second_coefficients(knots: &[f64], p: usize, op: &'static str) -> Result<(f64, f64)> {
    let pp = p.checked_sub(1).and_then(|d| p.checked_mul(d));
    let pp = pp.ok_or_else(|| invalid(op, "a degree 0 across"))? as f64;
    let a = span(knots, p.saturating_add(1), 2, op)?;
    let c2 = pp / (a * span(knots, p.saturating_add(2), 2, op)?);
    let c3 = pp / (a * span(knots, p.saturating_add(1), 1, op)?);
    Ok((c2, c3))
}

/// `u[i] - u[j]`, refused when not positive.
fn span(u: &[f64], i: usize, j: usize, op: &'static str) -> Result<f64> {
    let (Some(a), Some(b)) = (u.get(i), u.get(j)) else {
        return Err(invalid(op, "a knot past the vector"));
    };
    let d = a - b;
    if d > 0.0 {
        Ok(d)
    } else {
        Err(invalid(op, "an empty first span across the boundary"))
    }
}

/// Whether both knot vectors of `s` are clamped: `p + 1` equal knots at each end.
#[must_use]
pub fn clamped(s: &Surface) -> bool {
    let (p, q) = s.degrees();
    ends_clamped(s.u_knots(), p) && ends_clamped(s.v_knots(), q)
}

/// Whether `k` has `d + 1` equal knots at each end.
fn ends_clamped(k: &[f64], d: usize) -> bool {
    let (Some(first), Some(last)) = (k.first(), k.last()) else {
        return false;
    };
    k.len() >= d.saturating_add(1).saturating_mul(2)
        && k.iter().take(d.saturating_add(1)).all(|x| x == first)
        && k.iter().rev().take(d.saturating_add(1)).all(|x| x == last)
}

/// The other direction of `across`.
fn other(across: Direction, op: &'static str) -> Result<Direction> {
    match across {
        Direction::U => Ok(Direction::V),
        Direction::V => Ok(Direction::U),
        Direction::UV => Err(invalid(op, "a direction across that is both")),
    }
}

/// The degrees `(across, along)` of `s`.
fn degrees_of(s: &Surface, across: Direction) -> (usize, usize) {
    let (p, q) = s.degrees();
    match across {
        Direction::V => (q, p),
        _ => (p, q),
    }
}

/// The highest row index across.
fn last_row(s: &Surface, across: Direction) -> usize {
    match across {
        Direction::V => s.m(),
        _ => s.n(),
    }
}

// ---- knot vectors -------------------------------------------------------------------------------

/// The distinct values of a non-decreasing knot vector with their multiplicities.
fn runs(knots: &[f64]) -> Vec<(f64, usize)> {
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &x in knots {
        match out.last_mut() {
            Some((v, n)) if *v == x => *n = n.saturating_add(1),
            _ => out.push((x, 1)),
        }
    }
    out
}

/// The union of knot vectors: every value at the largest multiplicity it has in one of them.
fn union(vectors: &[&[f64]]) -> Vec<f64> {
    let mut all: Vec<(f64, usize)> = vectors.iter().flat_map(|k| runs(k)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, usize)> = Vec::new();
    for (x, n) in all {
        match merged.last_mut() {
            Some((v, m)) if *v == x => *m = (*m).max(n),
            _ => merged.push((x, n)),
        }
    }
    merged
        .into_iter()
        .flat_map(|(x, n)| std::iter::repeat_n(x, n))
        .collect()
}

/// The knots `want` has that `have` lacks (with multiplicity), in order.
///
/// # Errors
/// `InvalidInput` (from `op`) when `have` holds a knot `want` does not.
fn missing(have: &[f64], want: &[f64], op: &'static str) -> Result<Vec<f64>> {
    let (h, w) = (runs(have), runs(want));
    if h.iter().any(|&(x, n)| !holds(&w, x, n)) {
        return Err(invalid(
            op,
            "a knot vector holds a knot its refinement does not",
        ));
    }
    Ok(w.iter()
        .flat_map(|&(x, m)| {
            let n = h.iter().find(|(y, _)| *y == x).map_or(0, |r| r.1);
            std::iter::repeat_n(x, m.saturating_sub(n))
        })
        .collect())
}

/// Whether the runs `w` hold `x` at multiplicity `n` or more.
fn holds(w: &[(f64, usize)], x: f64, n: usize) -> bool {
    w.iter().any(|&(y, m)| y == x && m >= n)
}

// ---- homogeneous arithmetic ---------------------------------------------------------------------

/// A control point's four homogeneous coordinates, for arithmetic coordinate by coordinate.
#[derive(Clone, Copy, Debug)]
struct H {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
}

impl H {
    fn of(c: CPoint) -> Self {
        Self {
            x: c.x,
            y: c.y,
            z: c.z,
            w: c.w,
        }
    }

    /// `f(self, o)` coordinate by coordinate.
    fn map2(self, o: Self, f: impl Fn(f64, f64) -> f64) -> Self {
        Self {
            x: f(self.x, o.x),
            y: f(self.y, o.y),
            z: f(self.z, o.z),
            w: f(self.w, o.w),
        }
    }

    /// `f(self, o, t)` coordinate by coordinate.
    fn map3(self, o: Self, t: Self, f: impl Fn(f64, f64, f64) -> f64) -> Self {
        Self {
            x: f(self.x, o.x, t.x),
            y: f(self.y, o.y, t.y),
            z: f(self.z, o.z, t.z),
            w: f(self.w, o.w, t.w),
        }
    }

    /// The control point; non-rational (weight [`NOW`]) in a non-rational net.
    fn point(self, rational: bool) -> CPoint {
        CPoint::new(self.x, self.y, self.z, if rational { self.w } else { NOW })
    }
}

// ---- one attached side --------------------------------------------------------------------------

/// The faces of one attached side made exact ([`exact_side`], [`exact_side_orders`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SideFaces {
    /// The faces, in the order given, raised and refined, rows `0..=k` set.
    pub faces: Vec<Surface>,
    /// How many times the first span across was halved for positive weights.
    pub halvings: usize,
    /// Per face, the factor it was multiplied by along `u` (its `T_0`'s weight, [`edge_scale`],
    /// on that curve's own degree and knots over the face's `u` range), `None` for a face that was
    /// not: the scale its homogeneous coordinates carry, which [`corner_block`] puts the other
    /// side's version of a corner face in ([`version_scale`]).
    pub scales: Vec<Option<CurveFunction>>,
    /// At the side's order changes ([`OrderDrop`]), the largest difference of the higher face's
    /// column at the vertex from the lower face's before it was made the lower's, in the 1-norm of
    /// the four homogeneous coordinates, as [`share_column`] measures a join: rounding. 0 on a side
    /// of one order.
    pub drop_mismatch: f64,
}

/// A vertex of a side where the order across changes between two faces ([`exact_side_orders`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrderDrop {
    /// The face before the vertex in the side's order: its end column is at the vertex.
    pub before: usize,
    /// The face after it, its start column at the vertex: `before + 1`, or the first face where
    /// `before` is the last (a closed run's anchor).
    pub after: usize,
    /// The constant the `after` face's homogeneous column at the vertex is times the `before`
    /// face's: 1, except at a closed run's anchor, where it is `1/K` (the [`super::loops`] notes).
    pub scale: f64,
    /// Where the ease ends: a face on the higher face's side (the higher
    /// face itself, or one further on through faces of the higher order, never past the side's
    /// first or last face) and a knot of that face's own `u` there (its far end included), so the
    /// ease brings no knot value of its own. The caller picks a cage line, about one cage span
    /// from the vertex.
    pub ease_end: (usize, f64),
}

/// The faces of one attached side (strips and corner faces, in order along it, each clamped with
/// the side at `v = v_min` and `u` along it) made to hold the side's targets to `order` (0, 1 or
/// 2) exactly: `targets[f]` is face `f`'s piece, its `rows` `T_0..=T_order` on the face's own `u`
/// range (`range` equal to the face's `u` bounds). A target `T_j` that is non-rational stands for
/// the homogeneous `(T_j, 1)` when `j = 0` and `(T_j, 0)` otherwise (a polynomial patch's
/// derivatives across have weight derivative 0); the faces come out rational when a face or a
/// target is. A face whose `T_0` has a weight that is not one constant is first multiplied by
/// that weight along `u` (the same surface, in the edge's homogeneous scale, so the face does not
/// crease where the weight's derivative jumps). See the module notes for the construction;
/// `cancel` is polled once a pass.
///
/// # Errors
/// `InvalidInput` for an order above [`MAX_ORDER`], no faces or a target count other than the
/// face count, a piece with fewer than `order + 1` rows, an unclamped face or target, a range
/// that is not its face's, faces with different knots across, a row-0 weight that is not
/// positive, and [`WEIGHT_BOUND`]; `Cancelled` when `cancel` fires; the errors of the elevation,
/// the refinement and the insertion.
pub fn exact_side(
    faces: &[Surface],
    targets: &[PieceTargets],
    order: usize,
    cancel: Option<&CancelToken>,
) -> Result<SideFaces> {
    if order > MAX_ORDER {
        return Err(invalid(OP, "an order above G2"));
    }
    exact_side_orders(faces, targets, &vec![order; faces.len()], &[], cancel)
}

/// [`exact_side`] with an order per face (per-edge
/// orders): `orders[f]` is face `f`'s (0, 1 or 2), its piece's rows `T_0..=T_{orders[f]}`, and
/// `drops` the vertices where two faces' orders differ.
///
/// **One degree across, one knot vector, one halving loop.** Every face is raised across to the
/// side's highest degree (3, 4 or 5 for its highest order), on the one knot vector across the
/// faces share; each face's rows `0..=orders[f]` are set from its targets, the rows behind kept;
/// the weights are tested and the first span across halved over all faces together, as for one
/// order. Elevation and halving keep each surface, so the faces at a drop hold their shared column
/// in one representation. Faces of a lower order are built at the higher degree across: an exact
/// elevation, and `m >= k_max + 3 >= k_f + 3`, so each still meets the face behind it C2.
///
/// **Per pass, in a fixed order:** the faces' rows are set class by class, the lowest order first
/// (each class in face order). Before a face of a higher order is set, at each drop whose ease
/// reaches it, its targets `T_j`, `k_l < j <= k_h`, are eased to the lower face's built cross
/// derivatives. With `x` the distance from the vertex into the higher face and
/// `J_j(x) = ∂_v^j S^h` of the lower face along the vertex's side, read with the clamped end
/// formulas across on the lower face's three columns at the vertex and along `u` on those
/// columns (every pass, since a halving moves them), the lower jet's second-order extension in the
/// higher face's homogeneous scale is `Ĵ_j = ρ J_j` to second order in `x`, `ρ = w_h / w_l` the
/// ratio of the two faces' factors along `u` ([`SideFaces::scales`], 1 where none; its value at the
/// vertex the drop's scale). The residuals `r_k = ∂_x^k (Ĵ_j - T_j)(0)`, `k <= 2`, are added with
/// the quintic Hermite basis over the ease `[0, L]` (Bernstein `(r_0, r_0 + L r_1 / 5,
/// r_0 + 2 L r_1 / 5 + L^2 r_2 / 20, 0, 0, 0)`, flat to second order at `L`, as a corner's fades),
/// so each eased row and its first two derivatives along `u` are the lower face's at the vertex,
/// and its own from `L` on: the two faces meet C2 across the vertex's column wherever their rows
/// up to `k_l` do (no crease). An ease runs through faces of the higher order to its
/// [`OrderDrop::ease_end`], each face taking its part. After every class, the higher face's column
/// at each drop is made the lower face's, every row, bit for bit (scaled at a closed run's
/// anchor); before the copy the two agree to rounding, which is measured
/// ([`SideFaces::drop_mismatch`]). Then the weights are tested over all faces. The ease ends on a
/// knot its face has, so it adds no knot value; it raises an eased face to degree 5 along `u`.
///
/// With one order and no drops this is [`exact_side`]'s construction, call for call.
///
/// # Errors
/// As [`exact_side`], and `InvalidInput` for an order count other than the face count, a drop
/// whose faces do not meet (`after` neither `before + 1` nor the first face after the last), whose
/// orders are equal, whose scale is not positive and finite or not 1 on a side that is not
/// rational, whose ease end is not a knot of a face of the higher order on the higher side (or
/// passes a face of another order or the side's end), and two drops at one end of a face.
#[allow(clippy::too_many_lines)]
pub fn exact_side_orders(
    faces: &[Surface],
    targets: &[PieceTargets],
    orders: &[usize],
    drops: &[OrderDrop],
    cancel: Option<&CancelToken>,
) -> Result<SideFaces> {
    if faces.is_empty() || faces.len() != targets.len() || orders.len() != faces.len() {
        return Err(invalid(OP, "a side needs one target piece per face"));
    }
    if orders.iter().any(|&k| k > MAX_ORDER) {
        return Err(invalid(OP, "an order above G2"));
    }
    let count = faces.len();
    let mut pieces: Vec<Vec<Curve>> = Vec::new();
    for (piece, &order) in targets.iter().zip(orders) {
        let Some(rows) = piece.rows.get(..=order) else {
            return Err(invalid(OP, "a piece without rows enough"));
        };
        pieces.push(rows.to_vec());
    }
    let rational =
        faces.iter().any(Surface::is_rational) || pieces.iter().flatten().any(Curve::is_rational);
    let top = orders
        .iter()
        .copied()
        .max()
        .ok_or_else(|| invalid(OP, "a side needs one target piece per face"))?;
    let across = match top {
        0 => 3,
        1 => 4,
        _ => 5,
    };
    // each drop's ease, checked; each face's parts of the eases that reach it
    let mut walks: Vec<Walk> = Vec::new();
    let mut ends: Vec<[bool; 2]> = vec![[false, false]; count];
    for d in drops {
        let w = walk(faces, orders, d, rational)?;
        let end = usize::from(w.at_end);
        let slot = ends
            .get_mut(w.higher)
            .and_then(|e| e.get_mut(end))
            .ok_or_else(|| invalid(OP, MEET))?;
        if *slot {
            return Err(invalid(OP, "two order changes at one end of a face"));
        }
        *slot = true;
        walks.push(w);
    }
    let mut refined: Vec<Surface> = Vec::new();
    let mut fitted: Vec<Vec<Curve>> = Vec::new();
    let mut scales: Vec<Option<CurveFunction>> = Vec::new();
    let mut steps: Vec<Vec<Step>> = Vec::new();
    for (g, ((face, piece), rows)) in faces.iter().zip(targets).zip(pieces).enumerate() {
        let r = face.parameter_bounds();
        let mut templates = Vec::new();
        let mut owners = Vec::new();
        for (di, w) in walks.iter().enumerate() {
            for &(h, part) in &w.parts {
                if h == g {
                    templates.extend(ease_basis(w, g, part, [r.ul, r.ur])?);
                    owners.push(di);
                }
            }
        }
        let (f, t, scale, made) = fit(face, piece.range, rows, across, rational, templates)?;
        let mut made = made.into_iter();
        let mut step = Vec::new();
        for di in owners {
            let (Some(a), Some(b), Some(c)) = (made.next(), made.next(), made.next()) else {
                return Err(invalid(OP, "an ease that does not fit its face's knots"));
            };
            step.push((di, [a, b, c]));
        }
        refined.push(f);
        fitted.push(t);
        scales.push(scale);
        steps.push(step);
    }
    let Some(first) = refined.first() else {
        return Err(invalid(OP, "a side needs one target piece per face"));
    };
    if refined
        .iter()
        .any(|f| f.q() != first.q() || f.v_knots() != first.v_knots())
    {
        return Err(invalid(OP, "the faces of a side differ across it"));
    }
    let times = first
        .q()
        .checked_sub(2)
        .ok_or_else(|| invalid(OP, "a degree below 3 across"))?;
    // the order classes, lowest first
    let mut classes: Vec<usize> = orders.to_vec();
    classes.sort_unstable();
    classes.dedup();
    let mut halvings = 0;
    loop {
        if let Some(token) = cancel {
            token.check(OP)?;
        }
        let mut built: Vec<Option<Surface>> = vec![None; count];
        let mut positive = true;
        for &class in &classes {
            for (f, (face, t)) in refined.iter().zip(&fitted).enumerate() {
                if orders.get(f) != Some(&class) {
                    continue;
                }
                let eased;
                let rows: &[Curve] = match steps.get(f) {
                    Some(list) if !list.is_empty() => {
                        let ctx = EaseInputs {
                            built: &built,
                            fitted: &fitted,
                            scales: &scales,
                            walks: &walks,
                            rational,
                        };
                        eased = eased_rows(f, t, list, &ctx)?;
                        &eased
                    }
                    _ => t,
                };
                let (s, ok) = set_rows(face, rows, class, rational)?;
                positive &= ok;
                if let Some(slot) = built.get_mut(f) {
                    *slot = Some(s);
                }
            }
        }
        let mut out: Vec<Surface> = built
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid(OP, "a face of the side was not built"))?;
        let mut drop_mismatch = 0.0f64;
        for d in drops {
            drop_mismatch = drop_mismatch.max(copy_drop_column(&mut out, orders, d, rational)?);
        }
        if positive {
            return Ok(SideFaces {
                faces: out,
                halvings,
                scales,
                drop_mismatch,
            });
        }
        if halvings >= MAX_WEIGHT_HALVINGS {
            return Err(invalid(OP, WEIGHT_BOUND));
        }
        refined = refined
            .iter()
            .map(|f| halve_first(f, Direction::V, times, OP))
            .collect::<Result<_>>()?;
        halvings += 1;
    }
}

/// What [`fit`] gives: the face, its targets, its factor along `u` and its ease steps, all on the
/// face's `u` degree and knots.
type Fitted = (Surface, Vec<Curve>, Option<CurveFunction>, Vec<Curve>);

/// `face` raised across to `across` and along with its targets, and the targets refined onto its
/// `u` degree and knots: the face (rows untouched) and the targets, homogeneous as the net is, the
/// factor the face was multiplied by along `u` ([`SideFaces::scales`]), and the ease steps
/// `templates` ([`ease_basis`], scalar in `x`) on the same degree and knots (none on a side of one
/// order, where nothing else changes).
/// The reach, relative to `|u_l| + |u_r|` of the face's range, within which a target's inner knot
/// is the face's knot (module notes, Knots that are one): `16ε`, the counted rounding of the
/// affine maps that bring it there.
pub const KNOT_REACH: f64 = 16.0 * f64::EPSILON;

/// Each inner knot of `c` within `reach` of a value of `face`, a face's knots or a side's lines (and
/// not equal to it), moved onto the nearest such value, unless the target would then hold it more
/// than its degree times (module notes, Knots that are one).
pub(super) fn onto_knots(c: &mut Curve, face: &[f64], reach: f64) {
    let p = c.degree();
    let before: Vec<f64> = c.knots().to_vec();
    let Some(end) = before.len().checked_sub(p + 1) else {
        return;
    };
    let count = |v: f64| before.iter().filter(|&&k| k == v).count();
    let Some(inner) = c.knots_mut().get_mut(p + 1..end) else {
        return;
    };
    for x in inner.iter_mut() {
        let here = *x;
        let near = face
            .iter()
            .copied()
            .filter(|&f| f != here && (f - here).abs() <= reach)
            .min_by(|a, b| (a - here).abs().total_cmp(&(b - here).abs()));
        if let Some(f) = near {
            if count(f) + count(here) <= p {
                *x = f;
            }
        }
    }
}

fn fit(
    face: &Surface,
    range: [f64; 2],
    rows: Vec<Curve>,
    across: usize,
    rational: bool,
    mut templates: Vec<Curve>,
) -> Result<Fitted> {
    if !clamped(face) {
        return Err(invalid(OP, "an unclamped face"));
    }
    let r = face.parameter_bounds();
    let [lo, hi] = range;
    if r.ul != lo || r.ur != hi {
        return Err(invalid(OP, "a piece's range is not its face's"));
    }
    let mut face = face.clone();
    if rational && !face.is_rational() {
        face.non_rat_to_rat();
    }
    let mut curves = Vec::new();
    for (j, mut c) in rows.into_iter().enumerate() {
        if !ends_clamped(c.knots(), c.degree()) {
            return Err(invalid(OP, "an unclamped target"));
        }
        if rational && !c.is_rational() {
            // (T, 1) for the edge, (T, 0) for a derivative across
            let w = if j == 0 { 1.0 } else { 0.0 };
            for p in c.cpts_mut() {
                p.w = w;
            }
        }
        c.reparam_to_interval(Interval::new(r.ul, r.ur))?;
        curves.push(c);
    }
    // a target's knot that is the face's in exact arithmetic, the face's (module notes)
    let reach = KNOT_REACH * (r.ul.abs() + r.ur.abs());
    for c in &mut curves {
        onto_knots(c, face.u_knots(), reach);
    }
    // the face in the edge's homogeneous scale (module notes)
    let scale = curves.first().map(edge_scale).transpose()?.flatten();
    if let Some(f) = &scale {
        face = times_along_u(&face, f, OP)?;
    }
    let q = curves
        .iter()
        .chain(&templates)
        .map(Curve::degree)
        .fold(face.p().max(3), usize::max);
    let ends: Vec<(Option<CPoint>, Option<CPoint>)> = curves
        .iter()
        .map(|c| (c.cpts().first().copied(), c.cpts().last().copied()))
        .collect();
    let step_ends: Vec<(Option<CPoint>, Option<CPoint>)> = templates
        .iter()
        .map(|c| (c.cpts().first().copied(), c.cpts().last().copied()))
        .collect();
    for c in curves.iter_mut().chain(templates.iter_mut()) {
        if c.degree() < q {
            *c = c.elevate_degree(q - c.degree())?;
        }
    }
    let raised = refine_for_rows(
        face,
        Direction::V,
        RowDegrees { across, along: 0 },
        |_: &Surface| Ok(Vec::new()),
        0,
        OP,
    )?;
    let mut full = refine_for_rows(
        raised.clone(),
        Direction::V,
        RowDegrees {
            across: 0,
            along: q,
        },
        |s: &Surface| {
            let mut all: Vec<&[f64]> = vec![s.u_knots()];
            all.extend(curves.iter().map(Curve::knots));
            all.extend(templates.iter().map(Curve::knots));
            missing(s.u_knots(), &union(&all), OP)
        },
        0,
        OP,
    )?;
    // the end columns are the face's end curves across, which the refinement along keeps
    for (from, to) in [(0, 0), (raised.n(), full.n())] {
        for i in 0..=raised.m() {
            *full.cpt_mut(to, i)? = raised.cpt(from, i)?;
        }
    }
    for (c, (first, last)) in curves.iter_mut().zip(ends) {
        let add = missing(c.knots(), full.u_knots(), OP)?;
        if !add.is_empty() {
            *c = c.refine(&add)?;
        }
        if c.degree() != full.p() || c.knots() != full.u_knots() {
            return Err(invalid(OP, "a target that does not fit its face's knots"));
        }
        // a clamped curve's end control points are its end values
        let cps = c.cpts_mut();
        if let (Some(slot), Some(p)) = (cps.first_mut(), first) {
            *slot = p;
        }
        if let (Some(slot), Some(p)) = (cps.last_mut(), last) {
            *slot = p;
        }
    }
    for (c, (first, last)) in templates.iter_mut().zip(step_ends) {
        let add = missing(c.knots(), full.u_knots(), OP)?;
        if !add.is_empty() {
            *c = c.refine(&add)?;
        }
        if c.degree() != full.p() || c.knots() != full.u_knots() {
            return Err(invalid(OP, "an ease that does not fit its face's knots"));
        }
        let cps = c.cpts_mut();
        if let (Some(slot), Some(p)) = (cps.first_mut(), first) {
            *slot = p;
        }
        if let (Some(slot), Some(p)) = (cps.last_mut(), last) {
            *slot = p;
        }
    }
    Ok((full, curves, scale, templates))
}

/// The refusal of a drop whose faces do not meet.
const MEET: &str = "an order change between faces that do not meet";

/// One drop's ease, checked ([`walk`]): its faces, orders, scale and the faces it runs through.
#[derive(Clone, Debug)]
struct Walk {
    /// The lower and the higher face at the vertex.
    lower: usize,
    higher: usize,
    /// Whether the vertex is at the higher face's end (it is the drop's `before`).
    at_end: bool,
    /// The lower face's homogeneous column at the vertex times this is the higher face's.
    scale: f64,
    /// The two orders, `k_l < k_h`.
    kl: usize,
    kh: usize,
    /// The faces the ease runs through, from the higher face on, each with its part of `x` (the
    /// distance from the vertex), and the ease's whole length.
    parts: Vec<(usize, [f64; 2])>,
    length: f64,
    /// The ease's end: its face and the knot of that face's `u` it ends on.
    end: (usize, f64),
}

/// A face's part of one ease after the fit: the drop and the three Hermite basis functions on
/// the face's `u` degree and knots.
type Step = (usize, [Curve; 3]);

/// The drop `d` checked and its ease walked (module notes): from the higher face away from the
/// vertex, through faces of the higher order, to the ease's end, a knot of its face.
///
/// # Errors
/// `InvalidInput` for faces that do not meet, equal orders, a scale that is not positive and
/// finite or not 1 on a side that is not rational, and an ease end that is not a knot of a face
/// of the higher order on the higher side, reached before the side's end.
fn walk(faces: &[Surface], orders: &[usize], d: &OrderDrop, rational: bool) -> Result<Walk> {
    let count = faces.len();
    let meets = d.before < count
        && d.after < count
        && (d.after == d.before + 1 || (d.after == 0 && d.before + 1 == count && count > 1));
    let (Some(&kb), Some(&ka)) = (orders.get(d.before), orders.get(d.after)) else {
        return Err(invalid(OP, MEET));
    };
    if !meets {
        return Err(invalid(OP, MEET));
    }
    if kb == ka {
        return Err(invalid(OP, "an order change between faces of one order"));
    }
    if !(d.scale > 0.0 && d.scale.is_finite()) || (d.scale != 1.0 && !rational) {
        return Err(invalid(
            OP,
            "an order change whose scale is not positive, or not 1 on a side that is not rational",
        ));
    }
    let at_end = kb > ka;
    let (lower, higher, scale, kl, kh) = if at_end {
        (d.after, d.before, 1.0 / d.scale, ka, kb)
    } else {
        (d.before, d.after, d.scale, kb, ka)
    };
    let (end_face, value) = d.ease_end;
    let past = || invalid(OP, "an ease that is not a knot of a face of its order");
    let mut parts = Vec::new();
    let mut x = 0.0;
    let mut g = higher;
    loop {
        let face = faces.get(g).ok_or_else(past)?;
        if orders.get(g) != Some(&kh) {
            return Err(past());
        }
        let r = face.parameter_bounds();
        if g == end_face {
            let inside = if at_end {
                r.ul <= value && value < r.ur
            } else {
                r.ul < value && value <= r.ur
            };
            if !inside || !face.u_knots().contains(&value) {
                return Err(past());
            }
            let portion = if at_end { r.ur - value } else { value - r.ul };
            parts.push((g, [x, x + portion]));
            return Ok(Walk {
                lower,
                higher,
                at_end,
                scale,
                kl,
                kh,
                parts,
                length: x + portion,
                end: (g, value),
            });
        }
        let portion = r.ur - r.ul;
        parts.push((g, [x, x + portion]));
        x += portion;
        g = if at_end {
            g.checked_sub(1).ok_or_else(past)?
        } else {
            g + 1
        };
    }
}

/// The ease's three quintic Hermite basis functions in `x` over `[0, L]` (Bernstein `(1, 1, 1, 0,
/// 0, 0)`, `(0, L/5, 2L/5, 0, 0, 0)`, `(0, 0, L^2/20, 0, 0, 0)`: value, slope and second
/// derivative 1 at the vertex in turn, flat to second order at `L`), each cut to the face's part
/// `[x0, x1]` and laid on the face's `u` range `[lo, hi]` (`u` against `x` where the vertex is at
/// the face's end), zero past the ease's end: on the knots `[lo^6, hi^6]`, or `[lo^6, u_e^3, hi^6]`
/// where the ease ends at the face's knot `u_e`. Non-rational scalar curves, their value in `x`.
///
/// # Errors
/// The curves' own refusals (an empty part).
fn ease_basis(w: &Walk, g: usize, part: [f64; 2], [lo, hi]: [f64; 2]) -> Result<[Curve; 3]> {
    let l = w.length;
    let [x0, x1] = part;
    let mut knots = vec![0.0; 6];
    knots.extend(std::iter::repeat_n(l, 6));
    let coefs = [
        [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        [0.0, l / 5.0, 2.0 * l / 5.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, l * l / 20.0, 0.0, 0.0, 0.0],
    ];
    // whether the ease ends inside this face, on its knot `ue`
    let (end_face, ue) = w.end;
    let far = if w.at_end { lo } else { hi };
    let whole = g != end_face || ue == far;
    let mut out = Vec::new();
    for c in coefs {
        let pts = c.iter().map(|&k| CPoint::new(k, 0.0, 0.0, NOW)).collect();
        let full = Curve::new(pts, 5, knots.clone())?;
        let mut cut = if x0 == 0.0 && x1 == l {
            full
        } else {
            full.extract_seg(x0, x1)?
        };
        if w.at_end {
            cut = cut.reversed()?;
        }
        let at = if whole {
            Interval::new(lo, hi)
        } else if w.at_end {
            Interval::new(ue, hi)
        } else {
            Interval::new(lo, ue)
        };
        cut.reparam_to_interval(at)?;
        if whole {
            out.push(cut);
            continue;
        }
        // the part ends at a knot inside the face: zero from there on, C2 (the basis is flat to
        // second order at the ease's end, so the cut's three points there are zero)
        let pts = cut.cpts();
        let zero = CPoint::new(0.0, 0.0, 0.0, NOW);
        let rep = |x: f64, n: usize| std::iter::repeat_n(x, n);
        let (coefs, knots): (Vec<CPoint>, Vec<f64>) = if w.at_end {
            let tail = pts.get(3..6).ok_or_else(|| invalid(OP, "an empty ease"))?;
            (
                std::iter::repeat_n(zero, 6)
                    .chain(tail.iter().copied())
                    .collect(),
                rep(lo, 6).chain(rep(ue, 3)).chain(rep(hi, 6)).collect(),
            )
        } else {
            let head = pts.get(..3).ok_or_else(|| invalid(OP, "an empty ease"))?;
            (
                head.iter()
                    .copied()
                    .chain(std::iter::repeat_n(zero, 6))
                    .collect(),
                rep(lo, 6).chain(rep(ue, 3)).chain(rep(hi, 6)).collect(),
            )
        };
        out.push(Curve::new(coefs, 5, knots)?);
    }
    let mut it = out.into_iter();
    match (it.next(), it.next(), it.next()) {
        (Some(a), Some(b), Some(c)) => Ok([a, b, c]),
        _ => Err(invalid(OP, "an empty ease")),
    }
}

/// `∂_v^j S^h` along the face's column `col`, `j = 0..=upto` (at most 2), by the clamped end
/// formulas across (module notes), as homogeneous coordinates; rows past `upto` read 0.
///
/// # Errors
/// `InvalidInput` for a face without rows enough; the coefficients' refusals.
fn column_jet(face: &Surface, col: usize, upto: usize) -> Result<[H; 3]> {
    let (_, m) = face.degrees();
    let v = face.v_knots();
    let row = |i: usize| face.cpt(col, i).map(H::of);
    let zero = H::of(CPoint::ZERO);
    let p0 = row(0)?;
    if upto == 0 {
        return Ok([p0, zero, zero]);
    }
    let c1 = first_coefficient(v, m, OP)?;
    let p1 = row(1)?;
    let j1 = p1.map2(p0, |a, b| c1 * (a - b));
    if upto == 1 {
        return Ok([p0, j1, zero]);
    }
    let (c2, c3) = second_coefficients(v, m, OP)?;
    let p2 = row(2)?;
    let j2 = p2.map3(p1, p0, |c, b, a| c2 * (c - b) - c3 * (b - a));
    Ok([p0, j1, j2])
}

/// The value and the first two derivatives into a spline from its start (`at_end` false) or its
/// end, the derivative taken along `u` from the start and along `-u` from the end: `q` are its
/// first three coefficients counted from that end, on `knots` of degree `p` (the clamped end
/// formulas, Piegl and Tiller eq. 3.8, on the knots turned round at the end).
///
/// # Errors
/// The coefficients' refusals (a degree below 2, an empty first span).
fn into_jet(q: [H; 3], knots: &[f64], p: usize, at_end: bool) -> Result<[H; 3]> {
    let turned: Vec<f64>;
    let k: &[f64] = if at_end {
        turned = knots.iter().rev().map(|x| -x).collect();
        &turned
    } else {
        knots
    };
    let c1 = first_coefficient(k, p, OP)?;
    let (c2, c3) = second_coefficients(k, p, OP)?;
    let [q0, q1, q2] = q;
    Ok([
        q0,
        q1.map2(q0, |a, b| c1 * (a - b)),
        q2.map3(q1, q0, |c, b, a| c2 * (c - b) - c3 * (b - a)),
    ])
}

/// The three coefficients of a list counted from its start or its end.
fn three<T: Copy>(list: &[T], at_end: bool) -> Result<[T; 3]> {
    let n = list.len();
    let pick = |i: usize| -> Result<T> {
        let k = if at_end {
            n.checked_sub(i + 1)
        } else {
            Some(i)
        };
        k.and_then(|k| list.get(k))
            .copied()
            .ok_or_else(|| invalid(OP, "a spline with fewer than three coefficients"))
    };
    Ok([pick(0)?, pick(1)?, pick(2)?])
}

/// A face's factor along `u` and its first two derivatives into the face from its start or end
/// (1, 0, 0 for a face with none).
///
/// # Errors
/// The function's evaluation refusals.
fn factor_jet(f: Option<&CurveFunction>, at_end: bool) -> Result<[f64; 3]> {
    let Some(f) = f else {
        return Ok([1.0, 0.0, 0.0]);
    };
    let (u, side) = if at_end {
        (f.knots().last(), Side::Right)
    } else {
        (f.knots().first(), Side::Left)
    };
    let u = u
        .copied()
        .ok_or_else(|| invalid(OP, "a factor with no knots"))?;
    let d = f.derivs(u, side, 2)?;
    let (Some(&w), Some(&w1), Some(&w2)) = (d.first(), d.get(1), d.get(2)) else {
        return Err(invalid(OP, "a factor without its derivatives"));
    };
    Ok([w, if at_end { -w1 } else { w1 }, w2])
}

/// `a x + b y`, all four coordinates.
fn hlin(a: f64, x: H, b: f64, y: H) -> H {
    x.map2(y, |p, q| a * p + b * q)
}

/// What the eases read while a pass builds its faces.
struct EaseInputs<'a> {
    built: &'a [Option<Surface>],
    fitted: &'a [Vec<Curve>],
    scales: &'a [Option<CurveFunction>],
    walks: &'a [Walk],
    rational: bool,
}

/// One ease's residuals per eased row: the row, `[r_0, r_1, r_2]` and `Ĵ_j` at the vertex.
type Residuals = Vec<(usize, [H; 3], H)>;

/// The residuals of one ease, per eased row `j` (`k_l < j <= k_h`): `[r_0, r_1, r_2]`, the
/// derivatives in `x` of `Ĵ_j - T_j` at the vertex (the [`exact_side_orders`] notes), and `Ĵ_j`
/// there, the eased row's value at the vertex.
///
/// # Errors
/// `InvalidInput` for a lower face not built yet, faces or targets without rows or coefficients
/// enough, a factor that is not positive at the vertex; the coefficients' refusals.
fn ease_residuals(w: &Walk, inputs: &EaseInputs<'_>) -> Result<Residuals> {
    let low = inputs
        .built
        .get(w.lower)
        .and_then(Option::as_ref)
        .ok_or_else(|| invalid(OP, "an order change read before its lower face is built"))?;
    let rows = inputs
        .fitted
        .get(w.higher)
        .ok_or_else(|| invalid(OP, "an order change without its higher face"))?;
    // the lower face's columns at the vertex: its end where the vertex is at the higher's start
    let low_end = !w.at_end;
    let last = low.n();
    let cols = if low_end {
        [last, last.saturating_sub(1), last.saturating_sub(2)]
    } else {
        [0, 1, 2]
    };
    let [c0, c1, c2] = cols;
    let jets = [
        column_jet(low, c0, w.kh)?,
        column_jet(low, c1, w.kh)?,
        column_jet(low, c2, w.kh)?,
    ];
    let scale_of = |i: usize| -> Result<Option<&CurveFunction>> {
        inputs
            .scales
            .get(i)
            .map(Option::as_ref)
            .ok_or_else(|| invalid(OP, "an order change without its face's factor"))
    };
    // the factors in x: into the higher face is x; into the lower face is -x
    let [_, wh1, wh2] = factor_jet(scale_of(w.higher)?, w.at_end)?;
    let [wl0, wl1, wl2] = factor_jet(scale_of(w.lower)?, low_end)?;
    if !(wl0 > 0.0 && wl0.is_finite()) {
        return Err(invalid(
            OP,
            "a factor that is not positive at an order change",
        ));
    }
    let (wl1, rho0) = (-wl1, w.scale);
    let rho1 = (wh1 - rho0 * wl1) / wl0;
    let rho2 = (wh2 - 2.0 * rho1 * wl1 - rho0 * wl2) / wl0;
    let mut out = Vec::new();
    for j in (w.kl + 1)..=w.kh {
        let pick = |c: &[H; 3]| {
            c.get(j)
                .copied()
                .ok_or_else(|| invalid(OP, "an order change above G2"))
        };
        let [ka, kb, kc] = &jets;
        let along = [pick(ka)?, pick(kb)?, pick(kc)?];
        let [ja, jb, jc] = into_jet(along, low.u_knots(), low.p(), low_end)?;
        // in x: the lower face's derivative into it is along -x
        let (j0, j1, j2) = (ja, hlin(-1.0, jb, 0.0, jb), jc);
        let a0 = hlin(rho0, j0, 0.0, j0);
        let a1 = hlin(rho1, j0, rho0, j1);
        let a2 = hlin(rho2, j0, 2.0 * rho1, j1).map2(j2, |p, q| p + rho0 * q);
        let row = rows
            .get(j)
            .ok_or_else(|| invalid(OP, "a piece without rows enough"))?;
        let cps: Vec<H> = row.cpts().iter().copied().map(H::of).collect();
        let [t0, t1, t2] = into_jet(three(&cps, w.at_end)?, row.knots(), row.degree(), w.at_end)?;
        out.push((
            j,
            [
                hlin(1.0, a0, -1.0, t0),
                hlin(1.0, a1, -1.0, t1),
                hlin(1.0, a2, -1.0, t2),
            ],
            a0,
        ));
    }
    Ok(out)
}

/// Face `f`'s targets `t` eased by each ease that reaches it (`steps`: the drop and its basis on
/// the face; the [`exact_side_orders`] notes): rows `k_l + 1..=k_h` plus `Σ_k φ_k r_k`, and on the
/// higher face the value at the vertex then `Ĵ_j` exactly (on a side that is not rational the
/// weights are left as they are).
///
/// # Errors
/// [`ease_residuals`]' refusals, and `InvalidInput` for a basis that does not fit the rows.
fn eased_rows(
    f: usize,
    t: &[Curve],
    steps: &[Step],
    inputs: &EaseInputs<'_>,
) -> Result<Vec<Curve>> {
    let mut rows = t.to_vec();
    for (di, basis) in steps {
        let w = inputs
            .walks
            .get(*di)
            .ok_or_else(|| invalid(OP, "an ease without its order change"))?;
        for (j, r, value) in ease_residuals(w, inputs)? {
            let row = rows
                .get_mut(j)
                .ok_or_else(|| invalid(OP, "a piece without rows enough"))?;
            let cps = row.cpts_mut();
            if basis.iter().any(|b| b.cpts().len() != cps.len()) {
                return Err(invalid(OP, "an ease that does not fit its face's knots"));
            }
            let [p0, p1, p2] = basis;
            let [r0, r1, r2] = r;
            for (((c, b0), b1), b2) in cps.iter_mut().zip(p0.cpts()).zip(p1.cpts()).zip(p2.cpts()) {
                let add = hlin(b0.x, r0, b1.x, r1).map2(r2, |p, q| p + b2.x * q);
                c.x += add.x;
                c.y += add.y;
                c.z += add.z;
                if inputs.rational {
                    c.w += add.w;
                }
            }
            if f == w.higher {
                let slot = if w.at_end {
                    cps.last_mut()
                } else {
                    cps.first_mut()
                };
                if let Some(c) = slot {
                    *c = CPoint::new(
                        value.x,
                        value.y,
                        value.z,
                        if inputs.rational { value.w } else { c.w },
                    );
                }
            }
        }
    }
    Ok(rows)
}

/// `c` times `k`, all four coordinates; `c` itself, bit for bit, when `k` is 1.
fn scaled_h(c: H, k: f64) -> H {
    if k == 1.0 {
        c
    } else {
        c.map2(c, |x, _| x * k)
    }
}

/// At the order change `d`, the higher face's column at the vertex made the lower face's, every
/// row, bit for bit (in the higher face's scale), and the largest difference before, in the
/// 1-norm of the four homogeneous coordinates.
///
/// # Errors
/// `InvalidInput` for faces with different rows across or a drop past the faces.
fn copy_drop_column(
    faces: &mut [Surface],
    orders: &[usize],
    d: &OrderDrop,
    rational: bool,
) -> Result<f64> {
    let (Some(&kb), Some(&ka)) = (orders.get(d.before), orders.get(d.after)) else {
        return Err(invalid(
            OP,
            "an order change between faces that do not meet",
        ));
    };
    // (lower, its column at the vertex is its end, higher, scale lower → higher)
    let (lower, higher, scale) = if kb < ka {
        (d.before, d.after, d.scale)
    } else {
        (d.after, d.before, 1.0 / d.scale)
    };
    let (Some(low), Some(high)) = (faces.get(lower), faces.get(higher)) else {
        return Err(invalid(
            OP,
            "an order change between faces that do not meet",
        ));
    };
    if low.m() != high.m() || low.q() != high.q() || low.v_knots() != high.v_knots() {
        return Err(invalid(
            OP,
            "two faces of a side with different rows across",
        ));
    }
    let low_col = if lower == d.before { low.n() } else { 0 };
    let column = (0..=low.m())
        .map(|i| low.cpt(low_col, i).map(|c| scaled_h(H::of(c), scale)))
        .collect::<Result<Vec<H>>>()?;
    let high = faces
        .get_mut(higher)
        .ok_or_else(|| invalid(OP, "an order change between faces that do not meet"))?;
    let high_col = if higher == d.before { high.n() } else { 0 };
    let mut mismatch = 0.0f64;
    for (i, p) in column.into_iter().enumerate() {
        let slot = high.cpt_mut(high_col, i)?;
        let diff = p.map2(H::of(*slot), |x, y| (x - y).abs());
        mismatch = mismatch.max(diff.x + diff.y + diff.z + if rational { diff.w } else { 0.0 });
        *slot = p.point(rational);
    }
    Ok(mismatch)
}

/// `face` with rows `0..=order` across set from the targets `t` (on its `u` knots), and whether
/// the weights of rows `1..=order` are positive.
///
/// # Errors
/// `InvalidInput` for a target of another length than the rows, a row-0 weight that is not
/// positive; the coefficients' refusals.
fn set_rows(face: &Surface, t: &[Curve], order: usize, rational: bool) -> Result<(Surface, bool)> {
    let (_, m) = face.degrees();
    let v = face.v_knots();
    let c1 = if order >= 1 {
        first_coefficient(v, m, OP)?
    } else {
        1.0
    };
    let (c2, c3) = if order >= 2 {
        second_coefficients(v, m, OP)?
    } else {
        (1.0, 1.0)
    };
    let count = face.n().saturating_add(1);
    let short = |c: &Curve| c.cpts().len() != count;
    if t.iter().take(order + 1).any(short) {
        return Err(invalid(OP, "a target that does not fit its face's knots"));
    }
    let mut out = face.clone();
    let mut positive = true;
    for col in 0..=face.n() {
        let at = |j: usize| -> Result<H> {
            t.get(j)
                .and_then(|c| c.cpts().get(col))
                .copied()
                .map(H::of)
                .ok_or_else(|| invalid(OP, "a piece without rows enough"))
        };
        let p0 = at(0)?;
        if rational && !(p0.w > 0.0) {
            return Err(invalid(OP, "an edge whose weight is not positive"));
        }
        *out.cpt_mut(col, 0)? = p0.point(rational);
        if order >= 1 {
            let p1 = p0.map2(at(1)?, |a, t1| a + t1 / c1);
            positive &= !rational || p1.w > 0.0;
            *out.cpt_mut(col, 1)? = p1.point(rational);
            if order >= 2 {
                let p2 = p0.map3(p1, at(2)?, |a, b, t2| b + (t2 + c3 * (b - a)) / c2);
                positive &= !rational || p2.w > 0.0;
                *out.cpt_mut(col, 2)? = p2.point(rational);
            }
        }
    }
    Ok((out, positive))
}

// ---- a join's column -----------------------------------------------------------------------------

/// The end column (along `u`) of `before` made the start column of `after`, bit for bit: two faces
/// of one side that meet at a join of a sheet's charts, cut from two charts' constructions of the
/// same sheet, so the same column in exact arithmetic. Returns the largest difference of the two
/// columns before, in the 1-norm of the four homogeneous coordinates, as
/// [`CornerBlock::mismatch`] reports its overlap's. The faces must have the same rows across.
///
/// # Errors
/// `InvalidInput` for faces with different rows across; the coefficients' refusals.
pub fn share_column(before: &Surface, after: &mut Surface) -> Result<f64> {
    if before.m() != after.m() || before.q() != after.q() || before.v_knots() != after.v_knots() {
        return Err(invalid(
            OP_SHARE,
            "two faces of a side with different rows across",
        ));
    }
    let last = before.n();
    let mut mismatch = 0.0f64;
    for i in 0..=before.m() {
        let p = before.cpt(last, i)?;
        let slot = after.cpt_mut(0, i)?;
        let d = H::of(p).map2(H::of(*slot), |x, y| (x - y).abs());
        mismatch = mismatch.max(d.x + d.y + d.z + d.w);
        *slot = p;
    }
    Ok(mismatch)
}

/// [`share_column`] at the wrap pair of a closed run (the
/// [`super::loops`] notes): `before` is the run's last face and `after` its first, whose
/// homogeneous columns at the anchor differ by the constant `k` (`K`: the same rational curve, in
/// two homogeneous scales). The end column of `before` divided by `k` is made the start column of
/// `after`, bit for bit; the difference is measured after the scaling, so it is rounding where the
/// run is right, not `|K − 1|` times the column. With `k` exactly 1 this is [`share_column`],
/// today's code.
///
/// # Errors
/// `InvalidInput` for faces with different rows across, a `k` that is not positive and finite,
/// and a `k` other than 1 on a polynomial face (whose columns have no weight to scale); the
/// coefficients' refusals.
pub fn share_column_scaled(before: &Surface, after: &mut Surface, k: f64) -> Result<f64> {
    if k == 1.0 {
        return share_column(before, after);
    }
    if !(k > 0.0 && k.is_finite()) {
        return Err(invalid(
            OP_SHARE,
            "a wrap pair scaled by a factor that is not positive",
        ));
    }
    let scale = 1.0 / k;
    if !(before.is_rational() && after.is_rational()) {
        return Err(invalid(
            OP_SHARE,
            "a wrap pair scaled on a face that is not rational",
        ));
    }
    if before.m() != after.m() || before.q() != after.q() || before.v_knots() != after.v_knots() {
        return Err(invalid(
            OP_SHARE,
            "two faces of a side with different rows across",
        ));
    }
    let last = before.n();
    let mut mismatch = 0.0f64;
    for i in 0..=before.m() {
        let q = before.cpt(last, i)?;
        let p = CPoint::new(q.x * scale, q.y * scale, q.z * scale, q.w * scale);
        let slot = after.cpt_mut(0, i)?;
        let d = H::of(p).map2(H::of(*slot), |x, y| (x - y).abs());
        mismatch = mismatch.max(d.x + d.y + d.z + d.w);
        *slot = p;
    }
    Ok(mismatch)
}

// ---- the corner block ---------------------------------------------------------------------------

/// A corner face made from its two sides' versions ([`corner_block`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CornerBlock {
    /// The face.
    pub surface: Surface,
    /// The largest difference, in the 1-norm of the four homogeneous coordinates, of the two
    /// versions' coefficients over the overlap `i <= k_a`, `j <= k_b`, in the common scale and
    /// refinement: rounding where the corner was solved.
    pub mismatch: f64,
}

/// The corner face where side `a` (its rows: `a` at `v = v_min`) and side `b` (its columns: `b`
/// at `u = u_min`) are both attached, at orders `ka` and `kb`, from the face as each side's
/// [`exact_side`] left it (`b`'s turned into this frame, the corner at `(u_min, v_min)` in both)
/// and the face as the cage had it, `c` (module notes): all three in one homogeneous scale and on
/// their common refinement, the face is `a + b - c - P`, `P` the transfer of `b`'s change onto
/// `a`'s rows; then row 0 is `a`'s edge and column 0 `b`'s, always, and `Q_00` and the overlap's
/// entries with `i, j >= 1` are the winner's (the lower order, `a` on a tie). `scales` are the
/// factors the two versions carry, `w_a(u)` and `w_b(v)` in this frame ([`version_scale`] of
/// each side's [`SideFaces::scales`]), `None` for a version that carries none.
///
/// # Errors
/// `InvalidInput` for an order above [`MAX_ORDER`], an unclamped face, faces on different
/// parameter ranges, a version with a knot or degree the others cannot be refined to, orders
/// past the net, and a weight that is not positive; the errors of the elevation, the insertion
/// and the products (a factor on another range than its version's edge).
#[allow(clippy::too_many_lines)]
pub fn corner_block(
    a: &Surface,
    b: &Surface,
    c: &Surface,
    ka: usize,
    kb: usize,
    scales: [Option<&CurveFunction>; 2],
) -> Result<CornerBlock> {
    if ka > MAX_ORDER || kb > MAX_ORDER {
        return Err(invalid(OP_CORNER, "an order above G2"));
    }
    if !clamped(a) || !clamped(b) || !clamped(c) {
        return Err(invalid(OP_CORNER, "an unclamped face"));
    }
    if a.parameter_bounds() != b.parameter_bounds() || a.parameter_bounds() != c.parameter_bounds()
    {
        return Err(invalid(
            OP_CORNER,
            "the corner face's versions differ in range",
        ));
    }
    let rational = a.is_rational() || b.is_rational() || c.is_rational();
    let lift = |s: &Surface| {
        let mut s = s.clone();
        if rational && !s.is_rational() {
            s.non_rat_to_rat();
        }
        s
    };
    let (mut a, mut b, mut c) = (lift(a), lift(b), lift(c));
    // a's own basis across, which its change lives on, and b's edge weight's jet there
    let (qa, va) = (a.q(), a.v_knots().to_vec());
    let col0 = line_of(&b, Direction::V)?;
    let omega = start_jet(&col0)?;
    // all three in one homogeneous scale: `w_a(u) w_b(v)` times the face, each factor on its own
    // degree (module notes)
    let [w_a, w_b] = scales;
    if let Some(f) = w_b {
        a = times_along_v(&a, f, OP_CORNER)?;
        c = times_along_v(&c, f, OP_CORNER)?;
    }
    if let Some(f) = w_a {
        b = times_along_u(&b, f, OP_CORNER)?;
        c = times_along_u(&c, f, OP_CORNER)?;
    }
    let p = a.p().max(b.p()).max(c.p());
    let q = a.q().max(b.q()).max(c.q());
    let (a, b, c) = (raise_to(a, p, q)?, raise_to(b, p, q)?, raise_to(c, p, q)?);
    let u = union(&[a.u_knots(), b.u_knots(), c.u_knots()]);
    let v = union(&[a.v_knots(), b.v_knots(), c.v_knots()]);
    let (a, b, c) = (
        refine_to(a, &u, &v)?,
        refine_to(b, &u, &v)?,
        refine_to(c, &u, &v)?,
    );
    let (n, m) = (a.n(), a.m());
    if b.n() != n || b.m() != m || c.n() != n || c.m() != m || ka > m || kb > n {
        return Err(invalid(
            OP_CORNER,
            "the corner face's nets do not hold the orders",
        ));
    }
    // P: b's change F = b - c has the jet `J_k(u) = ∂_v^k F(u, v_min)`, k <= ka, which a's rows
    // already hold; P carries exactly that jet on a's own basis across, times `w_b(v)`, so
    // `a + F - P` keeps a's jet, and P vanishes where a's change does (module notes)
    let at = |s: &Surface, j: usize, i: usize| s.cpt(j, i).map(H::of);
    let lin = |x: H, k: f64, y: H| x.map2(y, |p, q| p + k * q);
    let scale = |x: H, k: f64| x.map2(x, |p, _| k * p);
    let zero = H::of(CPoint::new(0.0, 0.0, 0.0, 0.0));
    let (c1, (c2, c3)) = (
        if ka >= 1 {
            first_coefficient(&v, q, OP_CORNER)?
        } else {
            1.0
        },
        if ka >= 2 {
            second_coefficients(&v, q, OP_CORNER)?
        } else {
            (1.0, 1.0)
        },
    );
    let (c1a, (c2a, c3a)) = (
        if ka >= 1 {
            first_coefficient(&va, qa, OP_CORNER)?
        } else {
            1.0
        },
        if ka >= 2 {
            second_coefficients(&va, qa, OP_CORNER)?
        } else {
            (1.0, 1.0)
        },
    );
    let [w0, w1, w2] = omega;
    let rows_a = va
        .len()
        .checked_sub(qa + 1)
        .ok_or_else(|| invalid(OP_CORNER, "a knot vector shorter than its degree"))?;
    if rows_a < ka + 1 {
        return Err(invalid(
            OP_CORNER,
            "the corner face's nets do not hold the orders",
        ));
    }
    let mut g_net: Vec<Vec<CPoint>> = Vec::new();
    for j in 0..=n {
        let f = |i: usize| -> Result<H> {
            if i > ka {
                return Ok(zero);
            }
            Ok(at(&b, j, i)?.map2(at(&c, j, i)?, |p, q| p - q))
        };
        let (f0, f1, f2) = (f(0)?, f(1)?, f(2)?);
        let jet0 = f0;
        let jet1 = scale(lin(f1, -1.0, f0), c1);
        let jet2 = lin(scale(lin(f2, -1.0, f1), c2), -c3, lin(f1, -1.0, f0));
        let k0 = scale(jet0, 1.0 / w0);
        let k1 = scale(lin(jet1, -w1, k0), 1.0 / w0);
        let k2 = scale(lin(lin(jet2, -2.0 * w1, k1), -w2, k0), 1.0 / w0);
        let g0 = k0;
        let g1 = lin(g0, 1.0 / c1a, k1);
        let g2 = lin(g1, 1.0 / c2a, lin(k2, c3a, lin(g1, -1.0, g0)));
        let g = [g0, g1, g2];
        g_net.push(
            (0..rows_a)
                .map(|i| {
                    g.get(i)
                        .filter(|_| i <= ka)
                        .copied()
                        .unwrap_or(zero)
                        .point(rational)
                })
                .collect(),
        );
    }
    let mut pt = Surface::new(g_net, p, qa, u.clone(), va)?;
    if let Some(f) = w_b {
        pt = times_along_v(&pt, f, OP_CORNER)?;
    }
    let pt = refine_to(raise_to(pt, p, q)?, &u, &v)?;
    if pt.n() != n || pt.m() != m {
        return Err(invalid(
            OP_CORNER,
            "the corner face's nets do not hold the orders",
        ));
    }
    let mut out = a.clone();
    for j in 0..=n {
        for i in 0..=m {
            let sum = at(&a, j, i)?.map2(at(&b, j, i)?, |x, y| x + y).map3(
                at(&c, j, i)?,
                at(&pt, j, i)?,
                |x, y, z| x - y - z,
            );
            *out.cpt_mut(j, i)? = sum.point(rational);
        }
    }
    // a's row 0 and b's column 0, always; the overlap's corner and inner entries the winner's;
    // the versions' largest difference there
    for j in 0..=n {
        *out.cpt_mut(j, 0)? = a.cpt(j, 0)?;
    }
    for i in 0..=m {
        *out.cpt_mut(0, i)? = b.cpt(0, i)?;
    }
    let winner = if ka <= kb { &a } else { &b };
    let mut mismatch = 0.0f64;
    for i in 0..=ka {
        for j in 0..=kb {
            let d = at(&a, j, i)?.map2(at(&b, j, i)?, |p, q| (p - q).abs());
            mismatch = mismatch.max(d.x + d.y + d.z + d.w);
            if (i == 0) == (j == 0) {
                *out.cpt_mut(j, i)? = winner.cpt(j, i)?;
            }
        }
    }
    if rational {
        for j in 0..=n {
            for i in 0..=m {
                if !(out.cpt(j, i)?.w > 0.0) {
                    return Err(invalid(
                        OP_CORNER,
                        "a corner block weight that is not positive",
                    ));
                }
            }
        }
    }
    Ok(CornerBlock {
        surface: out,
        mismatch,
    })
}

/// The weight of `edge` and its first two derivatives at its start: `[w, w', w'']`, `[1, 0, 0]`
/// for an edge that is not rational.
fn start_jet(edge: &Curve) -> Result<[f64; 3]> {
    if !edge.is_rational() {
        return Ok([1.0, 0.0, 0.0]);
    }
    let e = homog(edge)?;
    let d1 = deriv(&e)?;
    let d2 = deriv(&d1)?;
    let first = |c: &Curve| {
        c.cpts()
            .first()
            .map(|p| p.w)
            .ok_or_else(|| invalid(OP_CORNER, "an empty control polygon"))
    };
    let w = first(&e)?;
    if !(w > 0.0 && w.is_finite()) {
        return Err(invalid(OP_CORNER, "a corner weight that is not positive"));
    }
    Ok([w, first(&d1)?, first(&d2)?])
}

/// The weight of `edge` (its fourth homogeneous coordinate) as a function, or `None` where every
/// weight is exactly 1: the factor a face along the edge is multiplied by (module notes). A
/// constant weight `k != 1` is a factor too, so both versions of a
/// corner face are in one scale whatever constant a piece was scaled by.
///
/// # Errors
/// `InvalidInput` for an empty control polygon; the coordinate's own refusals.
pub(super) fn edge_scale(edge: &Curve) -> Result<Option<CurveFunction>> {
    let e = homog(edge)?;
    if e.cpts().is_empty() {
        return Err(invalid(OP, "an empty control polygon"));
    }
    if e.cpts().iter().all(|p| p.w == 1.0) {
        return Ok(None);
    }
    coord(&e, 3).map(Some)
}

/// The factor one side's version of a corner face carries along its edge, in the corner's frame
/// ([`corner_block`]'s `scales`): the factors of the version's pieces (each face's
/// [`SideFaces::scales`] entry with the face's `u` range, in the side's order; a piece with none
/// carries 1) joined into one function, each raised to the highest degree among them, a piece
/// meeting the one before with that one's value (their weights agree where they meet:
/// [`super::targets`] scales each piece so), then turned round (`f(-u)`: the values reversed, the
/// knots negated and reversed) when the corner's frame runs against the side (`turned`), as the
/// version's faces are turned. `None` when no piece carries a factor.
///
/// The factors keep the edge's own degree. The weights of the version's row 0 are the same
/// function, but raised to the face's degree along the side; multiplying the other version by
/// them raised the corner face's degree by that whole degree (a corner beside a circle's arc
/// came out of degree 12 or 13, past the offset's Bernstein forms).
///
/// # Errors
/// `InvalidInput` for pieces that do not follow one another and a factor on another range than
/// its piece's; the errors of the elevation.
pub fn version_scale(
    pieces: &[(Option<&CurveFunction>, [f64; 2])],
    turned: bool,
) -> Result<Option<CurveFunction>> {
    if pieces.iter().all(|(f, _)| f.is_none()) {
        return Ok(None);
    }
    let mut curves = Vec::with_capacity(pieces.len());
    let mut end: Option<f64> = None;
    for &(f, [lo, hi]) in pieces {
        if !(lo < hi) || end.is_some_and(|e| e != lo) {
            return Err(invalid(
                OP_CORNER,
                "a version's pieces that do not follow one another",
            ));
        }
        end = Some(hi);
        let f = match f {
            Some(f) => {
                if f.knots().first() != Some(&lo) || f.knots().last() != Some(&hi) {
                    return Err(invalid(
                        OP_CORNER,
                        "a factor on another range than its piece's",
                    ));
                }
                f.clone()
            }
            // the constant 1, on degree 1 so that it can be raised
            None => CurveFunction::new(vec![1.0, 1.0], 1, vec![lo, lo, hi, hi])?,
        };
        // the function as a curve, its values in `x` (as `field`'s products take it)
        let pts = f
            .values()
            .iter()
            .map(|&x| CPoint::new(x, 0.0, 0.0, 0.0))
            .collect();
        curves.push(Curve::new(pts, f.degree(), f.knots().to_vec())?);
    }
    let joined = coord(&join(curves, false)?, 0)?;
    if !turned {
        return Ok(Some(joined));
    }
    let values = joined.values().iter().rev().copied().collect();
    let knots = joined.knots().iter().rev().map(|k| -k).collect();
    CurveFunction::new(values, joined.degree(), knots).map(Some)
}

/// The face's side at `v = v_min` (`Direction::U`: its row 0, along `u`) or at `u = u_min`
/// (`Direction::V`: its column 0, along `v`) as a curve.
///
/// # Errors
/// `InvalidInput` for [`Direction::UV`]; the curve's own refusals.
fn line_of(s: &Surface, along: Direction) -> Result<Curve> {
    let (pts, p, knots) = match along {
        Direction::U => (
            (0..=s.n())
                .map(|i| s.cpt(i, 0))
                .collect::<Result<Vec<_>>>()?,
            s.p(),
            s.u_knots(),
        ),
        Direction::V => (
            (0..=s.m())
                .map(|j| s.cpt(0, j))
                .collect::<Result<Vec<_>>>()?,
            s.q(),
            s.v_knots(),
        ),
        Direction::UV => return Err(invalid(OP_CORNER, "a direction across that is both")),
    };
    Curve::new(pts, p, knots.to_vec())
}

/// `s` with every row along `u` multiplied by the function `f(u)` (on `s`'s `u` range): the same
/// surface, its homogeneous coordinates scaled by `f`, its degree along `u` raised by `f`'s.
///
/// # Errors
/// `InvalidInput` (from `op`) for rows that come out on different knots; the product's own
/// refusals (a function on another range).
fn times_along_u(s: &Surface, f: &CurveFunction, op: &'static str) -> Result<Surface> {
    let mut rows = Vec::new();
    for j in 0..=s.m() {
        let pts = (0..=s.n())
            .map(|i| s.cpt(i, j))
            .collect::<Result<Vec<_>>>()?;
        let row = homog(&Curve::new(pts, s.p(), s.u_knots().to_vec())?)?;
        rows.push(fmul(f, &row)?);
    }
    let Some(first) = rows.first() else {
        return Err(invalid(op, "a face with no rows"));
    };
    let (p, knots) = (first.degree(), first.knots().to_vec());
    if rows
        .iter()
        .any(|r| r.degree() != p || r.knots() != knots.as_slice())
    {
        return Err(invalid(op, "rows that a factor takes to different knots"));
    }
    let count = first.cpts().len();
    let net = (0..count)
        .map(|i| {
            rows.iter()
                .map(|r| {
                    r.cpts()
                        .get(i)
                        .copied()
                        .ok_or_else(|| invalid(op, "rows that a factor takes to different knots"))
                })
                .collect::<Result<Vec<CPoint>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    Surface::new(net, p, s.q(), knots, s.v_knots().to_vec())
}

/// [`times_along_u`] along `v`: every column multiplied by `f(v)`.
///
/// # Errors
/// As [`times_along_u`].
fn times_along_v(s: &Surface, f: &CurveFunction, op: &'static str) -> Result<Surface> {
    let mut t = s.clone();
    t.swap_uv();
    let mut out = times_along_u(&t, f, op)?;
    out.swap_uv();
    Ok(out)
}

/// `s` raised to degrees `(p, q)` where it is below them.
fn raise_to(s: Surface, p: usize, q: usize) -> Result<Surface> {
    let s = if s.p() < p {
        elevate_degree(&s, p - s.p(), Direction::U)?
    } else {
        s
    };
    if s.q() < q {
        elevate_degree(&s, q - s.q(), Direction::V)
    } else {
        Ok(s)
    }
}

/// `s` with the knots of `u` and `v` it lacks inserted.
fn refine_to(s: Surface, u: &[f64], v: &[f64]) -> Result<Surface> {
    let add = missing(s.u_knots(), u, OP_CORNER)?;
    let s = if add.is_empty() {
        s
    } else {
        insert_knots(&s, &add, Direction::U)?
    };
    let add = missing(s.v_knots(), v, OP_CORNER)?;
    if add.is_empty() {
        Ok(s)
    } else {
        insert_knots(&s, &add, Direction::V)
    }
}

// ---- copies between the kernel's surfaces and solidcore-nurbs's ---------------------------------

/// A `solidcore-nurbs` tensor surface as the kernel's [`Surface`], exactly: its homogeneous
/// control points and knots copied (`s` along `u`, `t` along `v`), rational.
///
/// # Errors
/// `InvalidInput` for a tensor whose knots, degrees and controls do not agree.
pub fn surface_from_tensor(t: &Tensor) -> Result<Surface> {
    let count = t.count().map_err(|_| invalid(OP_CONVERT, BAD_TENSOR))?;
    from_homogeneous(t.degree, &t.knots, count, &t.ctrl)
}

/// A `solidcore-nurbs` NURBS surface as the kernel's [`Surface`], exactly: its homogeneous
/// control points and knots copied, rational.
///
/// # Errors
/// `InvalidInput` for a control net shorter than its counts.
pub fn surface_from_nurbs(n: &NurbsSurface) -> Result<Surface> {
    from_homogeneous(n.degree(), n.knots(), n.count(), n.homogeneous())
}

/// The kernel's [`Surface`] as a `solidcore-nurbs` NURBS surface, exactly: its homogeneous
/// control points and knots copied (weight 1 for a non-rational surface, `z` 0 for a 2D one).
///
/// # Errors
/// `InvalidInput` for what a NURBS surface refuses: a degree of 0, too few knots, a weight
/// that is not positive, a coordinate that is not finite.
pub fn nurbs_from_surface(s: &Surface) -> Result<NurbsSurface> {
    let rational = s.is_rational();
    let mut ctrl = Vec::new();
    for j in 0..=s.m() {
        for i in 0..=s.n() {
            let c = s.cpt(i, j)?;
            ctrl.push(HPoint {
                x: c.x,
                y: c.y,
                z: if c.z == NOZ { 0.0 } else { c.z },
                w: if rational { c.w } else { 1.0 },
            });
        }
    }
    let (p, q) = s.degrees();
    NurbsSurface::from_homogeneous([p, q], [s.u_knots().to_vec(), s.v_knots().to_vec()], ctrl)
        .map_err(|_| invalid(OP_CONVERT, "a surface a NURBS surface cannot hold"))
}

/// A net from homogeneous controls, `u` fastest (`ctrl[j * count_u + i]` is point `(i, j)`).
fn from_homogeneous(
    degree: [usize; 2],
    knots: &[Vec<f64>; 2],
    count: [usize; 2],
    ctrl: &[HPoint],
) -> Result<Surface> {
    let [cu, cv] = count;
    let net = (0..cu)
        .map(|i| {
            (0..cv)
                .map(|j| {
                    j.checked_mul(cu)
                        .and_then(|k| k.checked_add(i))
                        .and_then(|k| ctrl.get(k))
                        .map(|h| CPoint::new(h.x, h.y, h.z, h.w))
                        .ok_or_else(|| invalid(OP_CONVERT, "a net shorter than its counts"))
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    let [p, q] = degree;
    let [ku, kv] = knots;
    Surface::new(net, p, q, ku.clone(), kv.clone())
}

/// The least principal radius of `face` over its part inside `rect` (in the face's own
/// parameters), from its exact first and second derivatives
/// ([`crate::eval::normal_section::principal_curvatures`]) at `stations[0] × stations[1]` evenly
/// spaced stations of that part, its edges included: the tightest bend a thin band's report
/// gives (measured at stations, no floor). Each station is
/// read from inside the part: on a knot from the span that starts there ([`Side::Left`]), at the
/// part's upper end from the one that ends there ([`Side::Right`]).
/// `None` where the face meets `rect` in no area, or the part is flat at every station.
///
/// # Errors
/// `InvalidInput` for fewer than two stations either way; the evaluation's errors.
pub fn least_radius(
    face: &Surface,
    rect: [[f64; 2]; 2],
    stations: [usize; 2],
) -> Result<Option<f64>> {
    const OP_RADIUS: &str = "nurbs::srf_attach::strip::least_radius";
    let [nu, nv] = stations;
    if nu < 2 || nv < 2 {
        return Err(invalid(OP_RADIUS, "fewer than two stations"));
    }
    let r = face.parameter_bounds();
    let [[a0, a1], [b0, b1]] = rect;
    let (u0, u1, v0, v1) = (r.ul.max(a0), r.ur.min(a1), r.vb.max(b0), r.vt.min(b1));
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let at = |lo: f64, hi: f64, i: usize, n: usize| {
        let x = lo + (hi - lo) * (i as f64 / (n - 1) as f64);
        let side = if i + 1 == n { Side::Right } else { Side::Left };
        (if i + 1 == n { hi } else { x }, side)
    };
    let mut most = 0.0f64;
    for i in 0..nu {
        let (u, su) = at(u0, u1, i, nu);
        for j in 0..nv {
            let (v, sv) = at(v0, v1, j, nv);
            let d = face.derivs(u, v, su, sv, true, 2, 2)?;
            let get = |k: usize, l: usize| {
                d.get(k)
                    .and_then(|row| row.get(l))
                    .copied()
                    .unwrap_or(crate::math::Vec3::ZERO)
            };
            let mut p: crate::eval::Partials = [[crate::math::Vec3::ZERO;
                crate::eval::MAX_PARTIAL_ORDER + 1];
                crate::eval::MAX_PARTIAL_ORDER + 1];
            for (k, row) in p.iter_mut().enumerate().take(3) {
                for (l, x) in row.iter_mut().enumerate().take(3 - k) {
                    *x = get(k, l);
                }
            }
            if let Some([k1, k2]) = crate::eval::normal_section::principal_curvatures(&p) {
                most = most.max(k1.abs()).max(k2.abs());
            }
        }
    }
    Ok((most > 0.0).then(|| 1.0 / most))
}

/// Where `face` turns over inside `rect` (in the face's own parameters): the first of
/// `stations[0] × stations[1]` evenly spaced places of that part, its edges included, whose normal
/// points against the one a station before it (`n · n' < 0`), along either parameter. `None` where
/// no two do. A sign, with no size in it. A place with no normal (a fold's own line, a pole) is
/// passed over, its neighbours compared with each other. A fold that turns over and back between two
/// stations is not seen.
///
/// # Errors
/// `InvalidInput` for fewer than two stations either way; the evaluation's errors.
pub fn turned_over(
    face: &Surface,
    rect: [[f64; 2]; 2],
    stations: [usize; 2],
) -> Result<Option<crate::math::Vec3>> {
    const OP_OVER: &str = "nurbs::srf_attach::strip::turned_over";
    let [nu, nv] = stations;
    if nu < 2 || nv < 2 {
        return Err(invalid(OP_OVER, "fewer than two stations"));
    }
    let r = face.parameter_bounds();
    let [[a0, a1], [b0, b1]] = rect;
    let (u0, u1, v0, v1) = (r.ul.max(a0), r.ur.min(a1), r.vb.max(b0), r.vt.min(b1));
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let at = |lo: f64, hi: f64, i: usize, n: usize| {
        if i + 1 == n {
            (hi, Side::Right)
        } else {
            (lo + (hi - lo) * (i as f64 / (n - 1) as f64), Side::Left)
        }
    };
    // the last normal met on each line across, and on the line walked
    let mut below: Vec<Option<crate::math::Vec3>> = vec![None; nv];
    for i in 0..nu {
        let (u, su) = at(u0, u1, i, nu);
        let mut before: Option<crate::math::Vec3> = None;
        for (j, last) in below.iter_mut().enumerate() {
            let (v, sv) = at(v0, v1, j, nv);
            let d = face.derivs(u, v, su, sv, true, 1, 1)?;
            let get = |k: usize, l: usize| d.get(k).and_then(|row| row.get(l)).copied();
            let (Some(p), Some(du), Some(dv)) = (get(0, 0), get(1, 0), get(0, 1)) else {
                return Err(invalid(OP_OVER, "a surface with no derivatives"));
            };
            let Some(n) = natural_normal(du, dv) else {
                continue;
            };
            if [before, *last].iter().flatten().any(|m| m.dot(n) < 0.0) {
                return Ok(Some(p));
            }
            before = Some(n);
            *last = Some(n);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
