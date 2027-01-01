//! A corner where two attached sides meet smoothly: one
//! corner point, the corner values and slopes of both sides' targets, and the fades of what no
//! surface can hold, so the two versions of the corner face agree and the sheet holds as much
//! as the two neighbours allow at the corner.
//!
//! Not upstream.
//!
//! **Frame.** As [`super::strip::corner_block`]'s: the corner at `(u, v) = (0, 0)`; side `a` is
//! the T side, its rows along `u`, its edge at `v = 0`; side `b` is the S side, its columns along
//! `v`, its edge at `u = 0`; both parameters increase into the sheet. Each side's targets are in
//! its own along parameter; `x` below is that parameter measured from the corner into the piece
//! (`x = u - lo` at a side's start, `hi - u` at its end), so an `l`-th derivative along changes
//! sign by `(-1)^l` at a side's end. Each side's terms are in its own homogeneous scale; the
//! common scale multiplies side `a`'s version by `w_b(v)` and `b`'s by `w_a(u)` (the other
//! side's edge weight, [`super::strip::edge_scale`]), so with `ω^a_k = w_b^(k)(0)` and
//! `ω^b_k = w_a^(k)(0)`:
//!
//! ```text
//! A_m(u) = Σ_{p<=m} C(m,p) ω^a_{m-p} T^a_p(u),   B_l(v) = Σ_{p<=l} C(l,p) ω^b_{l-p} T^b_p(v).
//! ```
//!
//! **The conditions.** Side `a` fixes `∂_v^m S^h(u, 0)` for `m <= k_a`, side `b` fixes
//! `∂_u^l S^h(0, v)` for `l <= k_b`, so both fix `D_lm = ∂_u^l ∂_v^m S^h(0, 0)`:
//! `D^a_lm = A_m^(l)(0)` must equal `D^b_lm = B_l^(m)(0)` for `l <= k_b`, `m <= k_a` (C). On a
//! common refinement the overlap coefficients of the corner face are one invertible triangular
//! function of the `D_lm` for both versions (the clamped end formulas), so (C) holds exactly when
//! the two versions' overlap blocks agree ([`super::strip`]'s module notes). Writing the
//! neighbours as graphs `z = g_a`, `z = g_b` over a plane through the corner point `P`, with
//! `a`'s edge on `Y = 0` and `b`'s on `X = 0`, `G^k` across a curve means the heights differ by
//! a multiple of `Y^(k+1)`; so a sheet exists near `P` exactly when
//! `∂_X^l ∂_Y^m (g_a - g_b)(P) = 0` for every `l <= k_b`, `m <= k_a` (for a G0 side `b`, `b`'s
//! edge heights stand for `g_b` and only `l = 0` occurs). Each condition's unknowns multiply the
//! tangential vectors `E^h`, `E_a^h'`, `E_b^h'`, so they move only its tangential part; its
//! normal part, once every lower condition holds, is geometric (Faà di Bruno: the second-order
//! vectors earlier slopes reappear with combine into `II_a - II_b` on the tangential choice).
//!
//! | `(l, m)` | geometric condition | unknowns |
//! |---|---|---|
//! | (0,1) | `E_b' ∈ T_P N^a` (into the neighbour: a wrap) | `a`'s `α, β, ρ`, from `a`'s
//! decomposition |
//! | (1,0) | `E_a' ∈ T_P N^b` | `b`'s `α, β, ρ` |
//! | (0,2), (2,0) | `II_a(E_b', E_b') = n · E_b''`, mirrored | that side's `γ, δ, κ` |
//! | (1,1) | `II_a(E_a', E_b') = II_b(E_b', E_a')` (Gregory) | `β'_a, ρ'_a, β'_b, ρ'_b`; `α'` given |
//! | (1,2), (2,1) | `∂_X ∂_Y^2 (g_a - g_b) = 0`, mirrored | that side's `γ', δ', κ'` |
//! | (2,2) | `∂_X^2 ∂_Y^2 (g_a - g_b) = 0` | `γ''_a, κ''_a, γ''_b, κ''_b`; `δ'' = 0` |
//!
//! They are solved in that order (Barnhill, Brown and Klucewicz 1978 take the twists from the
//! boundary data; here they are solved where the data allow it). Each step reads the rows built
//! so far ([`super::targets::piece_rows`] on the corner piece with the corner values, slopes,
//! second derivatives and fades found so far, and the far vertex's values and fade, which is
//! flat to second order at the corner): the `l`-th hodograph's end control point, the clamped
//! end value, times `(-1)^l` at a side's end.
//!
//! **The corner point first** (what keeps both edges unbent at G0 too). The winner's point (the
//! lower order;
//! `a`, the T side, on a tie: the attachment's one tie rule) is written into both sides' `T_0`
//! end control points, each side receiving it in its own weight, `P^h_y = (w_y / w_x) P^h_x`, so
//! `ω^a_0 P^h_a = ω^b_0 P^h_b` to rounding; the curve's derivatives are taken again from the
//! pinned curve.
//!
//! **The value steps** (0,1), (1,0), (0,2), (2,0). The common value is the edge's own (`J = D^b`
//! for `m > l`, `D^a` for `l > m`: an edge always wins). For (0,1), side `a`'s `T_1(0)` must be
//! `t_1 = (J - ω_1 T_0(0)) / ω_0`; its decomposition on `{N^h_u, E^h', E^h}` gives `α = -a`,
//! `β`, `ρ`, unique, and the rest, the normal part, is faded (below). `α > 0` follows: `a > 0`
//! beyond its rounding bound is a wrap, refused ([`super::targets::WRAP_START`]); `|a|` within it
//! is the degenerate band (below). For (0,2) `T_2(0)` must be
//! `t_2 = (J - 2 ω_1 T_1(0) - ω_2 T_0(0)) / ω_0`, and `t_2 - (α^2 N_uu - 2αβ N_us + β^2 E'')`
//! decomposes to `δ, γ, κ`.
//!
//! **The slope steps.** (1,1): `α'` is given before them, 0 or the slope that keeps the pull's length
//! ([`super::targets`], The length beside a corner); its part is in the `D` read from the built rows and
//! lies in the plane. The tangential part of (C) is
//! `ω^a_0 (β'_a E_a^h' + ρ'_a P^h_a) - ω^b_0 (β'_b E_b^h' + ρ'_b P^h_b) = D^b_11 - D^a_11`
//! (each side's terms in its own corner weight); its decomposition on `{ω^a_0 E_a^h',
//! ω^b_0 E_b^h', ω^a_0 P^h_a}` (the plane's basis, since `E_a' ∦ E_b'` outside the degenerate
//! band) gives `β'_a = x`, `β'_b = -y` uniquely and `ρ'_a - ρ'_b = z`, whose null space is split
//! by least norm of `(h_a ρ'_a)^2 + (h_b ρ'_b)^2`: `ρ'_a = z h_b^2 / (h_a^2 + h_b^2)`,
//! `ρ'_b = -z h_a^2 / (h_a^2 + h_b^2)`. (1,2): side `a`'s `γ', δ', κ'` from the decomposition of
//! `(J - D^a_12) / ω^a_0` on its own frame, unique; (2,1) mirrored. (2,2): `δ'' = 0` on both sides
//! by construction, `γ''` from the same plane's decomposition, and
//! `κ''_a - κ''_b` split by least norm with the weights `h^4`. So every unknown has one value by
//! construction: there is no retry. `α`'s Bernstein coefficients `(α_0, α_0, α_1, α_1)` stay
//! positive with no check: both end values are. `β`, `ρ` are cubic Hermite functions with the
//! corner slope and a zero slope at the far end, `γ, δ, κ` quintic with the corner slope and
//! second derivative and zeros at the far end (Option B: no cubic gives `γ''`, and (2,2) needs
//! three such numbers).
//!
//! **The fades: always applied, C2, over the whole corner piece.** For each condition the
//! common value is `J = D^b` (`m > l`: `a` fades), `D^a` (`l > m`: `b` fades) or their mean
//! (`l = m`: each side fades half, a split of one geometric defect, not a choice between two
//! values). Side `a`'s row `m` then takes `φ_l(x) (J - D^a_lm) / ω^a_0`, side `b`'s row `l` takes
//! `φ_m(x) (J - D^b_lm) / ω^b_0`, each read after the earlier corrections, with `φ_l` the quintic
//! Hermite basis on the corner piece, `φ_l^(i)(0) = δ_il` (`i <= 2`) and flat to second order at
//! its far end: Bernstein coefficients `(1,1,1,0,0,0)`, `(0, h/5, 2h/5, 0,0,0)`,
//! `(0, 0, h^2/20, 0,0,0)`. No knot is inserted; the change stays in the corner face. Where the
//! corner is compatible the fade is the size of rounding. Here and above, on a side that follows its
//! free row the corner piece is its whole corner face, the curve's joints inside it passed
//! ([`super::targets`], A lean runs on through the cuts): `h` is that length. The bound: `max t (1-t)^3 (1+3t) =
//! 16/81` at `t = 1/3`, so with half a residual `R_n` on a side, `S_v` leaves that side's
//! tangent plane on `(0, h)` by `sin θ <= (8h/81) |R_n| / (min w ω^a_0 min |S_v|)`.
//!
//! **Compatibility is reported, never branched on.** After each step, the normal part of what
//! is left, `R_n = R - span(decompose(R))`, is compared with the rounding bound of its
//! computation (Higham 2002 §3.1, as [`super::targets`] bounds its residuals): the condition is
//! compatible when `ℓ_4(R_n) <= γ_N M + residual_bound`, `M` the sum of the sizes of the terms of
//! the two `D` and `residual_bound` the decomposition's conditioned bound. The rounding counts
//! `N` are sums (`γ_n` adds the roundings of both factors of a product), counted from
//! `Rows::of` on:
//! - a row `T_p` at the corner: `3 deg + 2` (the Boehm insertions of `extract_seg`, about `3p`,
//!   the reparametrisation and the scaling by `k`, and the pin), plus its products'
//!   `ops(deg, #knots, levels)` with levels 0, 2, 3 for `p` = 0, 1, 2 ([`super::field`]'s count);
//! - a hodograph step: 4 more (the knot span, the ratio, the difference and the product), so 4 for
//!   the first derivative and 8 for the second, which the code takes as two hodograph passes;
//! - `ω_k`: the other side's `T_0` count plus `4k`;
//! - `D^x_lm`: the sum over its terms `p` of the row's, the hodograph's and the `ω`'s counts, plus
//!   one per term for the sum and the binomial product;
//! - the step: both `D`'s counts plus 26: the decomposition 16 (as `RESIDUAL1_OPS`'s), the
//!   least-norm split 6, the span and the difference 4.
//!
//! The result only fills [`CornerHold`]: G0 holds at `P` always; G1 where (0,1) and (1,0) are
//! compatible; G2 where (0,2), (2,0) and (1,1) are too; on `(0, h)` below the order of the first
//! condition that fails, in solve order, and the full order from the corner face's far edge on.
//!
//! **The degenerate band** (`E_b'` along `E_a'`, the wrap test's `|s|` within its bound): no
//! condition is solved. Each side keeps its own `α` (from its free row, as at a free end),
//! its `β, ρ` and `γ, δ, κ` are the decomposition of the other's edge jet, every slope and second
//! derivative but `α`'s is 0, and each residual is faded as above. The hold reports G0 at `P`.
//!
//! **Literature.** Gregory 1974 (twist compatibility, condition (1,1)); Barnhill, Brown and
//! Klucewicz 1978 (twists from boundary data); Farin, *Curves and Surfaces for CAGD*, the Coons
//! chapter (the end-derivative map behind the triangular map); `DeRose` 1990 (G^k as C^k after
//! reparametrisation: the tangential and normal split); Peters 1991 and 2002 (vertex
//! enclosure, which reduces to (C) where the neighbours are given); Higham 2002 §3.1.
//!
//! Deviations: none (no upstream counterpart). Every step is a fixed sequence over at most eight
//! conditions, polling the cancel token; no loop depends on the data.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::math::{gamma, CPoint};

use super::field::{deriv, lin4, ops};
use super::targets::{
    base2, fixed_rows, l1, l4, mag, piece_rows, span, End, EndValues, Frame, Functions, Reach,
    Rows, SidePlan, D3_OPS, RESIDUAL1_OPS, WRAP_END, WRAP_START,
};

const OP: &str = "nurbs::srf_attach::corner";

/// The rounded operations of a step after its two `D`: the decomposition 16, the least-norm
/// split 6, the span and the difference 4 (module notes).
const SOLVE_OPS: usize = 26;

/// The product levels behind the rows `T_0`, `T_1`, `T_2` ([`super::field`]'s count).
const LEVELS: [usize; 3] = [0, 2, 3];

/// `C(c, p)` for `c <= 2`.
const BINOMIAL: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 2.0, 1.0]];

/// The conditions after (0, 0), in solve order.
const SOLVE_ORDER: [(usize, usize); 8] = [
    (0, 1),
    (1, 0),
    (0, 2),
    (2, 0),
    (1, 1),
    (1, 2),
    (2, 1),
    (2, 2),
];

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn poll(cancel: Option<&CancelToken>) -> Result<()> {
    match cancel {
        Some(t) => t.check(OP),
        None => Ok(()),
    }
}

/// One side at a corner: its plan and whether the corner is at the side's end.
#[derive(Clone, Copy, Debug)]
pub struct CornerSide<'p> {
    /// The side's plan ([`super::targets::side_plan`]), which names the corner.
    pub plan: &'p SidePlan,
    /// Whether the corner is at the side's end (else its start).
    pub at_end: bool,
}

/// What holds at a corner of two attached sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerHold {
    /// The order the sheet holds at the corner point to both neighbours: 0 (G0), 1 or 2, at
    /// most the higher of the two sides' orders.
    pub at_point: usize,
    /// The first condition `(l, m)`, in solve order, whose normal part is not rounding: the
    /// sheet holds below its order on the corner piece, and the full order from the corner
    /// face's far edge on. `None` when every condition holds.
    pub first_failure: Option<(usize, usize)>,
    /// Whether the corner is in the degenerate band (one edge along the other at the corner):
    /// every order above G0 fades out there, as beside a free end.
    pub degenerate: bool,
}

impl CornerHold {
    /// Whether the sheet holds the full orders up to and at the corner.
    #[must_use]
    pub fn full(&self) -> bool {
        !self.degenerate && self.first_failure.is_none()
    }
}

/// One side's values at a corner ([`corner_solve`]), for [`super::targets::side_rows`].
#[derive(Clone, Copy, Debug)]
pub struct CornerEnd {
    /// The corner end's values, slopes, second derivatives and fades.
    pub(super) values: EndValues,
    /// The corner point in this side's weight: the side's `T_0` ends on it.
    pub(super) point: CPoint,
    /// What holds at the corner (the same for both sides).
    pub hold: CornerHold,
}

/// One side as the corner is worked.
struct Work<'p> {
    plan: &'p SidePlan,
    at_end: bool,
    order: usize,
    /// The corner stretch's rows, the curve pinned to the corner point.
    rows: Rows,
    /// The values at the corner end and at the far end.
    near: EndValues,
    far: EndValues,
    fades: [f64; 2],
    /// Where the corner's values run out, and its length.
    reach: Reach,
    h: f64,
    /// The rows at the corner end, and their frame (G1 and up).
    end: End,
    frame: Option<Frame>,
    /// `ω_0, ω_1, ω_2`: the other side's edge weight and its derivatives at the corner, and
    /// their rounding count.
    omega: [f64; 3],
    omega_ops: usize,
    /// `T_1(0)` after the value step.
    t1: CPoint,
    /// The rows as built so far.
    built: Vec<Curve>,
}

impl<'p> Work<'p> {
    fn new(side: CornerSide<'p>) -> Result<Self> {
        let plan = side.plan;
        let last = plan
            .rows
            .len()
            .checked_sub(1)
            .ok_or_else(|| invalid("a side with no piece"))?;
        if last == 0 && plan.corners[0] && plan.corners[1] {
            return Err(invalid("a side whose two corners share one stretch"));
        }
        if !plan
            .corners
            .get(usize::from(side.at_end))
            .copied()
            .unwrap_or(false)
        {
            return Err(invalid("a corner the side's plan does not name"));
        }
        let index = if side.at_end { last } else { 0 };
        let missing = || invalid("a corner stretch without its rows");
        let rows = plan.rows.get(index).cloned().ok_or_else(missing)?;
        let far = if side.at_end {
            plan.starts.get(index)
        } else {
            plan.ends.get(index)
        }
        .copied()
        .ok_or_else(missing)?;
        let fades = plan.fades.get(index).copied().ok_or_else(missing)?;
        let reach = Reach::of(plan, side.at_end)?;
        let end = rows.end(side.at_end)?;
        Ok(Self {
            plan,
            at_end: side.at_end,
            // the corner's order is its end piece's: the side's
            // own on a side of one order, so a side of one order is refused as it always is
            order: plan.stretch_order(index)?,
            rows,
            near: EndValues {
                corner: Some([[CPoint::ZERO; 3]; 3]),
                ..EndValues::default()
            },
            far,
            fades,
            h: reach.length(),
            reach,
            end,
            frame: None,
            omega: [1.0, 0.0, 0.0],
            omega_ops: 0,
            t1: CPoint::ZERO,
            built: Vec::new(),
        })
    }

    /// The rows with the curve ending on `p`, and the corner end's frame.
    fn pin(&mut self, p: CPoint) -> Result<()> {
        self.rows = self.rows.pinned(self.at_end, p)?;
        self.end = self.rows.end(self.at_end)?;
        self.frame = if self.order >= 1 {
            Some(Frame::of(&self.end)?)
        } else {
            None
        };
        Ok(())
    }

    fn frame(&self) -> Result<Frame> {
        self.frame
            .ok_or_else(|| invalid("an order above G0 needs the neighbour's field"))
    }

    /// The corner stretch's rows from the values found so far.
    fn build(&mut self) -> Result<()> {
        let mut parts = if self.reach.passes() {
            self.reach.parts(self.plan, &self.rows, &self.near, 1)?
        } else {
            Vec::new()
        };
        // on a reach past a cut, this stretch's part of its functions and fades
        let (s, t, fades) = match parts.pop() {
            Some((_, p)) => (p.s, p.t, Some(p.fades)),
            None if self.at_end => (self.far, self.near, None),
            None => (self.near, self.far, None),
        };
        let extra = fades
            .as_ref()
            .map_or([None, None], |[a, b]| [Some(a), Some(b)]);
        let mut fixed = [Vec::new(), Vec::new()];
        for (m, (slot, extra)) in fixed.iter_mut().zip(extra).enumerate().take(self.order) {
            let ends = (self.fades, self.plan.places.as_slice());
            *slot = fixed_rows(self.rows.bounds(), [&s, &t], ends, extra, m + 1)?;
        }
        let alpha = self.reach.alpha_on(self.rows.bounds(), &s, &t)?;
        let f = Functions::of(self.rows.bounds(), &s, &t, alpha, self.order)?;
        let pin = |e: &EndValues| e.corner.is_none().then_some([e.c1, e.c2]);
        let [f1, f2] = &fixed;
        let (rows, _) = piece_rows(&self.rows, &f, [f1, f2], [pin(&s), pin(&t)], self.order)?;
        self.built = rows;
        Ok(())
    }

    /// `∂_x^g T_p` at the corner, the size of its hodograph's coefficients and its rounding
    /// count (module notes).
    fn hodograph(&self, p: usize, g: usize) -> Result<(CPoint, f64, usize)> {
        let mut c = if p == 0 {
            self.rows.e.clone()
        } else {
            self.built
                .get(p)
                .cloned()
                .ok_or_else(|| invalid("a corner row not built"))?
        };
        let level = LEVELS.get(p).copied().unwrap_or(3);
        let n = 3 * c.degree() + 2 + ops(c.degree(), c.knots().len(), level) + 4 * g;
        for _ in 0..g {
            c = deriv(&c)?;
        }
        let at = if self.at_end {
            c.cpts().last()
        } else {
            c.cpts().first()
        };
        let v = at
            .copied()
            .ok_or_else(|| invalid("an empty control polygon"))?;
        let sign = if self.at_end && g == 1 { -1.0 } else { 1.0 };
        Ok((lin4(sign, v, 0.0, v), mag(&c), n))
    }

    /// `D^x(g, c) = Σ_{p <= c} C(c, p) ω_{c-p} ∂_x^g T_p(0)`: the corner's mixed derivative from
    /// this side (`g` derivatives along it, `c` across), its size and its rounding count.
    fn d(&self, g: usize, c: usize) -> Result<(CPoint, f64, usize)> {
        let mut sum = CPoint::ZERO;
        let (mut size, mut n) = (0.0, c + 1);
        for p in 0..=c {
            let binomial = BINOMIAL
                .get(c)
                .and_then(|row| row.get(p))
                .copied()
                .ok_or_else(|| invalid("a corner condition above G2"))?;
            let omega = c
                .checked_sub(p)
                .and_then(|k| self.omega.get(k))
                .copied()
                .ok_or_else(|| invalid("a corner condition above G2"))?;
            let k = binomial * omega;
            let (v, m, np) = self.hodograph(p, g)?;
            sum = lin4(1.0, sum, k, v);
            size += k.abs() * m;
            n += np + self.omega_ops + 4 * (c - p);
        }
        Ok((sum, size, n))
    }

    /// Adds `v` to the corner fade of row `row` with the basis `φ_basis`.
    fn add_fade(&mut self, row: usize, basis: usize, v: CPoint) -> Result<()> {
        let slot = self
            .near
            .corner
            .as_mut()
            .and_then(|c| c.get_mut(row))
            .and_then(|r| r.get_mut(basis))
            .ok_or_else(|| invalid("a corner fade above G2"))?;
        *slot = lin4(1.0, *slot, 1.0, v);
        Ok(())
    }

    /// This side's own `α` at the corner from its free row, as at a free end (the degenerate band).
    fn own_alpha(&self, f: &Frame) -> Result<f64> {
        let d_free = self
            .plan
            .free
            .get(usize::from(self.at_end))
            .copied()
            .ok_or_else(|| invalid("a corner without its free row"))?;
        let len = d_free.length();
        if !(len > 0.0 && len.is_finite()) {
            return Err(invalid("the free row meets the edge at a corner"));
        }
        let d = f.own_direction(d_free);
        let dl = d.length();
        if !(dl > 0.0 && dl.is_finite()) {
            return Err(invalid("no direction leaves the edge at a corner"));
        }
        Ok(-f.split(d * (len / dl)).0)
    }
}

/// `c / k` in all four coordinates.
fn over(c: CPoint, k: f64) -> CPoint {
    lin4(1.0 / k, c, 0.0, c)
}

/// `a - b` in all four coordinates.
fn minus(a: CPoint, b: CPoint) -> CPoint {
    lin4(1.0, a, -1.0, b)
}

/// The edge weight of `rows` and its first two derivatives at the corner, in the parameter
/// measured from the corner, and their rounding count.
fn weight_jet(rows: &Rows, at_end: bool) -> Result<([f64; 3], usize)> {
    let e = &rows.e;
    let d1 = deriv(e)?;
    let d2 = deriv(&d1)?;
    let pick = |c: &Curve| -> Result<f64> {
        let p = if at_end {
            c.cpts().last()
        } else {
            c.cpts().first()
        };
        p.map(|p| p.w)
            .ok_or_else(|| invalid("an empty control polygon"))
    };
    let sign = if at_end { -1.0 } else { 1.0 };
    let w = pick(e)?;
    if !(w > 0.0 && w.is_finite()) {
        return Err(invalid("a weight that is not positive at a corner"));
    }
    let n = 3 * e.degree() + 2 + 8;
    Ok(([w, sign * pick(&d1)?, pick(&d2)?], n))
}

/// Whether `r`'s normal part on the frame `(f, e)` is within the rounding bound `γ_n size` plus
/// the decomposition's conditioned bound (module notes).
fn compatible(f: &Frame, e: &End, r: CPoint, n: usize, size: f64) -> bool {
    let (a, b, c) = f.decompose(e, r);
    let rn = minus(r, span(e, a, b, c));
    l4(rn) <= gamma(n) * size + f.residual_bound(e, r, [a, b, c], RESIDUAL1_OPS)
}

/// The plane of the two edges at the corner, in the common scale: `{ω^a_0 E_a^h',
/// ω^b_0 E_b^h', ω^a_0 P^h_a}` as a frame (`e1`, `nu`, `e`).
fn shared(a: &Work<'_>, b: &Work<'_>) -> Result<(Frame, End)> {
    let (wa, wb) = (a.omega[0], b.omega[0]);
    let e = End {
        e: lin4(wa, a.end.e, 0.0, a.end.e),
        e1: lin4(wa, a.end.e1, 0.0, a.end.e1),
        nu: lin4(wb, b.end.e1, 0.0, b.end.e1),
        ..End::default()
    };
    Ok((Frame::of(&e)?, e))
}

/// The value step of `x` at (0, 1) (`x = a`) or (1, 0) (`x = b`): `T_1(0)` from the other
/// side's edge derivative, decomposed on `x`'s frame; `α` from the decomposition, or `x`'s own
/// in the degenerate band; the normal part faded. Whether it was compatible.
fn value1(x: &mut Work<'_>, other: &Work<'_>, degenerate: bool) -> Result<bool> {
    let (j, jm, jn) = other.d(1, 0)?;
    let [w0, w1, _] = x.omega;
    let p = x.end.e;
    let t1 = over(lin4(1.0, j, -w1, p), w0);
    let f = x.frame()?;
    let (an, bt, ce) = f.decompose(&x.end, t1);
    let alpha = if degenerate { x.own_alpha(&f)? } else { -an };
    if !(alpha > 0.0 && alpha.is_finite()) {
        return Err(invalid(
            "the cross derivative does not leave the neighbour at a corner",
        ));
    }
    let r = minus(t1, span(&x.end, -alpha, bt, ce));
    x.near.alpha = alpha;
    x.near.beta = bt;
    x.near.rho = ce;
    x.reach.keep_length(x.plan, &x.rows, &mut x.near)?;
    x.t1 = t1;
    x.add_fade(1, 0, r)?;
    let n = jn + other.omega_ops + x.omega_ops + SOLVE_OPS;
    let size = (jm + w1.abs() * l4(p)) / w0;
    Ok(compatible(&f, &x.end, r, n, size))
}

/// The value step of `x` at (0, 2) or (2, 0): `T_2(0)` from the other side's second edge
/// derivative, less the part `α` and `β` fix, decomposed to `δ, γ, κ`; the normal part faded.
fn value2(x: &mut Work<'_>, other: &Work<'_>) -> Result<bool> {
    let (j, jm, jn) = other.d(2, 0)?;
    let [w0, w1, w2] = x.omega;
    let p = x.end.e;
    let t2 = over(lin4(1.0, lin4(1.0, j, -2.0 * w1, x.t1), -w2, p), w0);
    let base = base2(&x.end, x.near.alpha, x.near.beta);
    let delta4 = minus(t2, base);
    let f = x.frame()?;
    let (dn, dg, dk) = f.decompose(&x.end, delta4);
    x.near.delta = dn;
    x.near.gamma = dg;
    x.near.kappa = dk;
    let r = minus(delta4, span(&x.end, dn, dg, dk));
    x.add_fade(2, 0, r)?;
    let n = jn + other.omega_ops + x.omega_ops + SOLVE_OPS + 16;
    let size = (jm + 2.0 * w1.abs() * l4(x.t1) + w2.abs() * l4(p)) / w0 + l4(base);
    Ok(compatible(&f, &x.end, delta4, n, size))
}

/// The corner of side `a` (the T side) and side `b` (the S side) solved (module notes): the
/// values each side's rows take at the corner, in `[a, b]` order, and what holds there.
///
/// # Errors
/// [`WRAP_START`] or [`WRAP_END`] (the corner at `a`'s start or end) for a sheet that would
/// wrap around a convex corner; `InvalidInput` for a plan that does not name the corner, a
/// side whose two corners share one stretch, a weight that is not positive at the corner, a
/// free row on the edge in the degenerate band; the rows' construction's refusals; `Cancelled`.
pub fn corner_solve(
    a: CornerSide<'_>,
    b: CornerSide<'_>,
    cancel: Option<&CancelToken>,
) -> Result<[CornerEnd; 2]> {
    poll(cancel)?;
    let wrap = if a.at_end { WRAP_END } else { WRAP_START };
    let (mut wa, mut wb) = (Work::new(a)?, Work::new(b)?);
    let (ka, kb) = (wa.order, wb.order);
    // one corner point, the winner's, in each side's own weight
    let a_wins = ka <= kb;
    let px = if a_wins { wa.end.e } else { wb.end.e };
    let wx = px.w;
    // NaN-refusing: a weight that is not a positive finite number fails the test.
    let positive = wx > 0.0 && wx.is_finite() && wa.end.e.w > 0.0 && wb.end.e.w > 0.0;
    if !positive {
        return Err(invalid("a weight that is not positive at a corner"));
    }
    let to = |w: f64| lin4(w / wx, px, 0.0, px);
    let (pa, pb) = if a_wins {
        (px, to(wb.end.e.w))
    } else {
        (to(wa.end.e.w), px)
    };
    wa.pin(pa)?;
    wb.pin(pb)?;
    let (oa, na) = weight_jet(&wb.rows, wb.at_end)?;
    let (ob, nb) = weight_jet(&wa.rows, wa.at_end)?;
    (wa.omega, wa.omega_ops, wb.omega, wb.omega_ops) = (oa, na, ob, nb);
    let exists = |(l, m): (usize, usize)| l <= kb && m <= ka;
    // the wrap and the degenerate band, from the first-order conditions
    let mut degenerate = false;
    for (x, other) in [(&wa, &wb), (&wb, &wa)] {
        if x.order == 0 {
            continue;
        }
        let (j, _, _) = other.d(1, 0)?;
        let [w0, w1, _] = x.omega;
        let t1 = over(lin4(1.0, j, -w1, x.end.e), w0);
        let f = x.frame()?;
        let v = f.euclid(t1);
        let s = f.t.cross(v).dot(f.n);
        let bound = gamma(D3_OPS) * 2.0 * l1(f.t) * l1(v) * l1(f.n);
        if s > bound {
            return Err(invalid(wrap));
        }
        if s.abs() <= bound {
            degenerate = true;
        }
    }
    poll(cancel)?;
    let mut compat: Vec<((usize, usize), bool)> = Vec::new();
    // the value steps
    if exists((0, 1)) {
        compat.push(((0, 1), value1(&mut wa, &wb, degenerate)?));
    }
    if exists((1, 0)) {
        compat.push(((1, 0), value1(&mut wb, &wa, degenerate)?));
    }
    if exists((0, 2)) {
        compat.push(((0, 2), value2(&mut wa, &wb)?));
    }
    if exists((2, 0)) {
        compat.push(((2, 0), value2(&mut wb, &wa)?));
    }
    wa.build()?;
    wb.build()?;
    poll(cancel)?;
    let (ha2, hb2) = (wa.h * wa.h, wb.h * wb.h);
    // (1, 1): β', ρ' on both sides, then the mean
    if exists((1, 1)) {
        if !degenerate {
            let ((da, _, _), (db, _, _)) = (wa.d(1, 1)?, wb.d(1, 1)?);
            let (f, e) = shared(&wa, &wb)?;
            let (y, x, z) = f.decompose(&e, minus(db, da));
            wa.near.slopes[0] = x;
            wb.near.slopes[0] = -y;
            wa.near.slopes[1] = z * hb2 / (ha2 + hb2);
            wb.near.slopes[1] = -z * ha2 / (ha2 + hb2);
            wa.build()?;
            wb.build()?;
        }
        let ((da, ma, na), (db, mb, nb)) = (wa.d(1, 1)?, wb.d(1, 1)?);
        let ok = !degenerate && {
            let (f, e) = shared(&wa, &wb)?;
            compatible(&f, &e, minus(db, da), na + nb + SOLVE_OPS, ma + mb)
        };
        compat.push(((1, 1), ok));
        let j = lin4(0.5, da, 0.5, db);
        wa.add_fade(1, 1, over(minus(j, da), wa.omega[0]))?;
        wb.add_fade(1, 1, over(minus(j, db), wb.omega[0]))?;
        wa.build()?;
        wb.build()?;
    }
    poll(cancel)?;
    // (1, 2): a's γ', δ', κ'; (2, 1): b's
    for (lm, x_is_a) in [((1, 2), true), ((2, 1), false)] {
        if !exists(lm) {
            continue;
        }
        let (x, other) = if x_is_a {
            (&mut wa, &wb)
        } else {
            (&mut wb, &wa)
        };
        // x's view: 1 derivative along, 2 across; the other's: 2 along, 1 across
        if !degenerate {
            let ((dx, _, _), (dy, _, _)) = (x.d(1, 2)?, other.d(2, 1)?);
            let f = x.frame()?;
            let (dn, dg, dk) = f.decompose(&x.end, over(minus(dy, dx), x.omega[0]));
            x.near.slopes[2] = dg;
            x.near.slopes[3] = dn;
            x.near.slopes[4] = dk;
            x.build()?;
        }
        let ((dx, mx, nx), (dy, my, ny)) = (x.d(1, 2)?, other.d(2, 1)?);
        let r = over(minus(dy, dx), x.omega[0]);
        let f = x.frame()?;
        let ok =
            !degenerate && compatible(&f, &x.end, r, nx + ny + SOLVE_OPS, (mx + my) / x.omega[0]);
        compat.push((lm, ok));
        x.add_fade(2, 1, r)?;
        x.build()?;
    }
    poll(cancel)?;
    // (2, 2): γ'', κ'' on both sides (δ'' = 0), then the mean
    if exists((2, 2)) {
        if !degenerate {
            let ((da, _, _), (db, _, _)) = (wa.d(2, 2)?, wb.d(2, 2)?);
            let (f, e) = shared(&wa, &wb)?;
            let (y, x, z) = f.decompose(&e, minus(db, da));
            let (ha4, hb4) = (ha2 * ha2, hb2 * hb2);
            wa.near.seconds[0] = x;
            wb.near.seconds[0] = -y;
            wa.near.seconds[1] = z * hb4 / (ha4 + hb4);
            wb.near.seconds[1] = -z * ha4 / (ha4 + hb4);
            wa.build()?;
            wb.build()?;
        }
        let ((da, ma, na), (db, mb, nb)) = (wa.d(2, 2)?, wb.d(2, 2)?);
        let ok = !degenerate && {
            let (f, e) = shared(&wa, &wb)?;
            compatible(&f, &e, minus(db, da), na + nb + SOLVE_OPS, ma + mb)
        };
        compat.push(((2, 2), ok));
        let j = lin4(0.5, da, 0.5, db);
        wa.add_fade(2, 2, over(minus(j, da), wa.omega[0]))?;
        wb.add_fade(2, 2, over(minus(j, db), wb.omega[0]))?;
    }
    // what holds
    let holds = |lm: (usize, usize)| {
        compat
            .iter()
            .find(|(c, _)| *c == lm)
            .is_none_or(|(_, ok)| *ok)
    };
    let top = ka.max(kb);
    let at_point = if degenerate || !(holds((0, 1)) && holds((1, 0))) {
        0
    } else if !(holds((0, 2)) && holds((2, 0)) && holds((1, 1))) {
        top.min(1)
    } else {
        top.min(2)
    };
    let first_failure = SOLVE_ORDER
        .iter()
        .copied()
        .find(|&lm| compat.iter().any(|&(c, ok)| c == lm && !ok));
    let hold = CornerHold {
        at_point,
        first_failure,
        degenerate,
    };
    Ok([
        CornerEnd {
            values: wa.near,
            point: wa.end.e,
            hold,
        },
        CornerEnd {
            values: wb.near,
            point: wb.end.e,
            hold,
        },
    ])
}

#[cfg(test)]
mod tests;
