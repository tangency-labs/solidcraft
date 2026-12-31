//! A certified bound of how far apart two B-spline curves are at the same parameters, over
//! their whole domain or span by span, and of their Hausdorff distance over two parameter
//! intervals.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                           | Upstream |
//! |--------------------------------|----------|
//! | [`certified_distance`]         | none     |
//! | [`certified_distance_by_span`] | none     |
//! | [`certified_distance_floor`]   | none     |
//! | [`SpanDistance`]               | none     |
//! | [`certified_hausdorff`]        | none     |
//! | [`certified_segment_hausdorff`] | none    |
//! | [`certified_chain_hausdorff`]  | none     |
//! | [`CHAIN_PIECES`]               | none     |
//! | [`certified_rational_distance_by_span`] | none |
//! | [`interpolation_bound`]        | none     |
//! | [`onto_unit_interval`]         | none     |
//! | [`unweighted`]                 | none     |
//!
//! [`certified_distance_by_span`] gives one bound per common span of the two curves (the
//! union of their breakpoints), so a caller can tell where they are far apart, for one where
//! to add knots; [`certified_distance`] is the largest of those bounds. Each span's bound is
//! formed from that span's own largest control point difference, with the same rounding
//! terms: addition and multiplication by a positive number round monotonically, so the
//! largest of the spans' bounds is, to the bit, the bound formed from the largest difference.
//! [`certified_distance_floor`] is what the rounding terms come to at the least for a curve,
//! whatever it is compared with: a tolerance below it is one no refinement reaches.
//!
//! Both curves are cut into Bézier pieces over the union of their breakpoints (and, for
//! [`certified_hausdorff`], the intervals' ends; [`Curve::refine`], [`Curve::decompose_bez`]) and each piece raised to the higher of the
//! two degrees ([`Curve::elevate_degree`], on a piece with no interior knot only the Bézier
//! elevation). On a common span the difference of two pieces of one degree is the Bézier
//! piece of the differences of their control points, which lies in their convex hull
//! (Farouki and Rajan 1987; Piegl and Tiller, *The NURBS Book*, 2nd ed., §5.6): at no
//! parameter of the span are the curves farther apart than the largest difference.
//!
//! Rounding (docs/definitions-and-certificates.md §4.4): every new control point of a knot
//! insertion is one convex combination of two points, its ratio a quotient of knot
//! differences and its complement one subtraction, so each insertion adds at most
//! `γ_12 M` per coordinate, `M` the net's largest coordinate (a convex combination neither
//! grows the coordinates nor the errors it is given); `I` insertions carry `γ_(12 (I + 1))`
//! of twice `M`. Both curves are first moved into their own frame (minus the first control
//! point of the first; each moved coordinate rounds once, `γ_2` of `M`), so `M` is their size
//! there, not their distance from the origin. The elevation of a piece by `t` forms each point as a convex combination of
//! at most `p + 1` points with coefficients that are quotients of binomials: `γ_(8 q)` of
//! `M`, `q` the degree reached. The norm of each difference is rounded up by `γ_8`, and a
//! coordinate error `e` moves a point by at most `2 e` (`√3 e`).
//!
//! [`interpolation_bound`] bounds how far a curve misses points it was fitted through at
//! their parameters: each point of the curve is evaluated (the basis functions of The NURBS
//! Book's A2.3 at order 0, the general basis whatever the knots, and their sum with the
//! control points: `γ_(12 p + 4)` of `M` per coordinate,
//! the count `eval::collapse` gives de Boor's `p` levels) and its computed distance from the
//! data point rounded up by `γ_8`. Every distance is a scaled norm (the components divided by
//! the largest before squaring), so a difference near the bottom of the floating range is not
//! lost to underflow.
//!
//! [`onto_unit_interval`] maps a curve onto `[0, 1]` and bounds what the rounding of its mapped
//! interior knots moves it (its docs).
//!
//! [`certified_rational_distance_by_span`] is the span bound for two rational curves, formed
//! from the bounds of their homogeneous points and of their weights (its docs).
//!
//! Deviations: none (no upstream counterpart). Non-rational 3D curves only, of degree 1 to
//! [`MAX_DEGREE`], but for [`certified_rational_distance_by_span`] (rational 3D curves with
//! positive weights; elsewhere a rational curve is bounded through its non-rational twin,
//! [`unweighted`]); their knot vectors clamped, on one domain for [`certified_distance`],
//! [`certified_distance_by_span`] and [`certified_rational_distance_by_span`].

use crate::error::query::QueryFailure;
use crate::error::{Result, SolidError};
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::knots::{Side, MAX_DEGREE};
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ, UNIT};

const OP: &str = "nurbs::crv_deviation::certified_distance";
const OP_BY_SPAN: &str = "nurbs::crv_deviation::certified_distance_by_span";
const OP_FLOOR: &str = "nurbs::crv_deviation::certified_distance_floor";
const OP_HAUSDORFF: &str = "nurbs::crv_deviation::certified_hausdorff";
const OP_SEGMENT: &str = "nurbs::crv_deviation::certified_segment_hausdorff";
const OP_CHAIN: &str = "nurbs::crv_deviation::certified_chain_hausdorff";
const OP_FIT: &str = "nurbs::crv_deviation::interpolation_bound";
const OP_UNIT: &str = "nurbs::crv_deviation::onto_unit_interval";
const OP_UNWEIGHTED: &str = "nurbs::crv_deviation::unweighted";
const OP_RATIONAL: &str = "nurbs::crv_deviation::certified_rational_distance_by_span";

/// A bound `d` with `|c(u_k) - q_k| <= d` for every point `q_k` of `points` and its
/// parameter `u_k` of `params`, every rounding of computing it included (module docs): how
/// far the curve fitted through the points misses them.
///
/// # Errors
///
/// `InvalidInput` for a rational or 2D curve, a parameter count other than the points', or a
/// number not finite;
/// [`QueryFailure::BoundOverflows`] when the bound overflows the floating range; those of the
/// evaluation (a parameter outside the knots).
pub fn interpolation_bound(c: &Curve, params: &[f64], points: &[Vec3]) -> Result<f64> {
    if c.cpts().iter().any(|p| p.w != NOW || p.z == NOZ) {
        return Err(SolidError::invalid_input(OP_FIT, "a rational or 2D curve"));
    }
    if params.len() != points.len() {
        return Err(SolidError::invalid_input(
            OP_FIT,
            "one parameter per point needed",
        ));
    }
    // a NaN distance would be dropped by `f64::max`: every number is checked first
    if !shaped(c) {
        return Err(SolidError::invalid_input(
            OP_FIT,
            "a degree of 0 or past the most, or knots that do not fit the points",
        ));
    }
    if !finite(c)
        || !params.iter().all(|u| u.is_finite())
        || !points
            .iter()
            .all(|q| q.x.is_finite() && q.y.is_finite() && q.z.is_finite())
    {
        return Err(SolidError::invalid_input(OP_FIT, "numbers not finite"));
    }
    let size = largest_coordinate(c);
    let mut largest = 0.0_f64;
    for (&u, q) in params.iter().zip(points) {
        // the general basis (derivatives of order 0): the NLib `eval` keeps upstream's
        // clamped reading of a domain's ends, wrong on a periodic curve's
        let p = c
            .derivs(u, Side::Left, 0)?
            .first()
            .copied()
            .ok_or_else(|| SolidError::query(OP_FIT, QueryFailure::Defect { why: "the curve's evaluation of order 0 returned no point, though an evaluation that succeeds returns the point it is asked for" }))?;
        let d = norm_up(p.x - q.x, p.y - q.y, p.z - q.z)
            .ok_or_else(|| SolidError::query(OP_FIT, QueryFailure::BoundOverflows))?;
        largest = largest.max(d);
    }
    let eval_err = gamma(c.degree().saturating_mul(12).saturating_add(4)) * size;
    let bound = (largest + 2.0 * eval_err) * (1.0 + gamma(2));
    if !bound.is_finite() {
        return Err(SolidError::query(OP_FIT, QueryFailure::BoundOverflows));
    }
    Ok(bound)
}

/// A bound `d` with `|a(t) - b(t)| <= d` at every parameter `t` of the curves' common
/// domain, every rounding of computing it included: the largest distance between the
/// control points of their Bézier pieces raised to one degree over common spans (module
/// docs). A curve and itself, with a knot inserted or its degree raised, are within
/// rounding.
///
/// # Errors
///
/// `InvalidInput` for a rational or 2D curve, a number not finite, knots not clamped, or two
/// curves on different domains; [`QueryFailure::BoundOverflows`] when the bound overflows the
/// floating range; those of the refinement, the extraction and the elevation.
pub fn certified_distance(a: &Curve, b: &Curve) -> Result<f64> {
    // the largest of the spans' bounds: the bound of the largest difference, to the bit
    // (module docs)
    by_span(a, b, OP)?
        .iter()
        .map(|s| s.bound)
        .reduce(f64::max)
        .ok_or_else(|| SolidError::query(OP, QueryFailure::Defect { why: "the Bézier extraction refuses a curve without a span of non-zero length, so it gives at least one piece" }))
}

/// One common span of two curves and how far apart they are over it
/// ([`certified_distance_by_span`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanDistance {
    /// Where the span starts.
    pub from: f64,
    /// Where the span ends.
    pub to: f64,
    /// A bound of `|a(t) - b(t)|` for every `t` of the span, every rounding included.
    pub bound: f64,
}

/// [`certified_distance`] span by span: for each common span of the two curves (the union of
/// their breakpoints), in order from the domain's start to its end, each once and without a
/// gap, a bound `d` with `|a(t) - b(t)| <= d` at every parameter `t` of the span, every
/// rounding of computing it included. Each span's bound is formed as [`certified_distance`]'s,
/// from the largest distance between the control points of that span's two Bézier pieces
/// raised to one degree (module docs); the largest of the bounds is [`certified_distance`].
///
/// # Errors
///
/// Those of [`certified_distance`]: `InvalidInput` for a rational or 2D curve, a number not
/// finite, knots not clamped, or two curves on different domains;
/// [`QueryFailure::BoundOverflows`] when a bound overflows the floating range; those of the
/// refinement, the extraction and the elevation.
pub fn certified_distance_by_span(a: &Curve, b: &Curve) -> Result<Vec<SpanDistance>> {
    by_span(a, b, OP_BY_SPAN)
}

/// A number that no bound of [`certified_distance`] for `a` and another curve, and no span's
/// bound of [`certified_distance_by_span`], is below, `a` being the first of the two: the
/// rounding the bounds count on `a`'s own size. A caller that refines a curve towards a
/// tolerance below it can stop, since no refinement brings a span's bound within it.
///
/// A bound is `(g + e) (1 + γ_2)`: `g` the span's largest difference, not negative, and `e`
/// twice the sum of the two curves' coordinate errors. Each coordinate error is at least
/// `γ_12` of twice the size (the term of a refinement that inserts no knot) plus `γ_2` of the
/// size (the move into the curves' own frame), and the size is at least the largest
/// coordinate of `a` in its own frame, whatever the other curve. The floor is that least
/// value, formed by the operations the bounds are formed by on numbers that are never larger:
/// each of them rounds monotonically, so no bound is below it, to the bit. A curve of one
/// span against itself has it as its bound.
///
/// # Errors
///
/// `InvalidInput` for a rational or 2D curve, a number not finite, or knots not clamped, as
/// [`certified_distance`] refuses them.
pub fn certified_distance_floor(a: &Curve) -> Result<f64> {
    check(a, OP_FLOOR)?;
    let Some(&c0) = a.cpts().first() else {
        return Err(SolidError::invalid_input(
            OP_FLOOR,
            "a curve without points",
        ));
    };
    // the largest coordinate of `a` in its own frame, each formed as `in_own_frame` forms it
    let size = a.cpts().iter().fold(0.0_f64, |m, p| {
        m.max((p.x - c0.x).abs())
            .max((p.y - c0.y).abs())
            .max((p.z - c0.z).abs())
    });
    // one curve's coordinate error where its refinement inserts no knot and nothing is raised
    let least = gamma(12) * 2.0 * size + gamma(2) * size;
    Ok(2.0 * (least + least) * (1.0 + gamma(2)))
}

/// `c` mapped onto `[0, 1]` ([`Curve::reparam_to_interval`]), and `within` widened by how far
/// the rounding of the mapped knots moves it: where `within` bounds the distance of `c` from
/// some curve at every parameter, the returned bound holds between the returned curve and that
/// curve at every parameter mapped exactly, every rounding included. A curve already on `[0, 1]`
/// and one without an interior knot keep `within` to the bit. `None` where `[0, 1]` cannot keep
/// two of the knots apart (a span of the curve would be lost), or where the domain is so long or
/// so short that its length or the reciprocal leaves the normal floating range.
///
/// Mapped exactly, knot `u_j` becomes `(u_j - u_0) / w`, `w` the domain's length, and the curve
/// only changes its parameter. The stored knot is `fac * (u_j - u_0)`, `fac` the rounded `1 / w`:
/// four roundings of a number of at most 1, so within `γ_4` (and the smallest normal number, for a
/// product that underflows) of it. What knots off by that much move the curve is
/// [`knot_shift_bound`]'s, with its proof; the sum is rounded up by `γ_2`.
///
/// # Errors
///
/// `InvalidInput` for a rational or 2D curve, a number not finite, knots not clamped, or a
/// `within` that is no bound (not finite, or negative);
/// [`QueryFailure::BoundOverflows`] when the bound overflows the floating range.
pub fn onto_unit_interval(c: &Curve, within: f64) -> Result<Option<(Curve, f64)>> {
    check(c, OP_UNIT)?;
    if !(within.is_finite() && within >= 0.0) {
        return Err(SolidError::invalid_input(
            OP_UNIT,
            "a bound not finite or negative",
        ));
    }
    let mut unit = c.clone();
    let (Some(&lo), Some(&hi)) = (c.knots().first(), c.knots().last()) else {
        return Ok(None);
    };
    if lo == 0.0 && hi == 1.0 {
        return Ok(Some((unit, within)));
    }
    let fac = 1.0 / (hi - lo);
    if !fac.is_normal() {
        return Ok(None);
    }
    unit.reparam_to_interval(crate::nurbs::geom::Interval { ul: 0.0, ur: 1.0 })?;
    let kept = c
        .knots()
        .windows(2)
        .zip(unit.knots().windows(2))
        .all(|(from, to)| from.first() == from.last() || to.first() < to.last());
    if !kept {
        return Ok(None);
    }
    let p = c.degree();
    if c.cpts().len() == p + 1 {
        return Ok(Some((unit, within)));
    }
    let moved = knot_shift_bound(unit.cpts(), unit.knots(), p, gamma(4) + f64::MIN_POSITIVE)
        .ok_or_else(|| SolidError::query(OP_UNIT, QueryFailure::BoundOverflows))?;
    let bound = (within + moved) * (1.0 + gamma(2));
    if !bound.is_finite() {
        return Err(SolidError::query(OP_UNIT, QueryFailure::BoundOverflows));
    }
    Ok(Some((unit, bound)))
}

/// A bound of how far moving every knot of a B-spline curve by at most `delta` moves the curve
/// (the control points kept): `None` where it cannot be formed (a degree of 0, knots that are not
/// finite and non-decreasing or do not fit the points, a `delta` that is not finite and
/// non-negative).
///
/// Claim (knot shift). Let `P₀ … Pₙ` be control points, `K` and `K′` non-decreasing knot vectors
/// of `n + p + 2` knots, both clamped (the end knots `p + 1`-fold) on one domain, with
/// `|K_j − K′_j| ≤ δ` for every `j`, and `C`, `C′` the degree-`p` curves of `P` on them. At every
/// `t` of the domain
///
/// `|C(t) − C′(t)| ≤ Σ_{i ∈ A(t)} |P_{i+1} − P_i| · min(1, p δ / g′_i)`,
///
/// `g′_i = K′_{i+p+1} − K′_{i+1}` and `A(t)` the legs `i` with
/// `K′_{i+1} − δ ≤ t ≤ K′_{i+p+1} + δ`. A leg with `g′_i = 0` counts its whole `|ΔPᵢ|`.
///
/// Proof. Write `N_m`, `N′_m` for the basis functions on `K`, `K′`; both sum to 1 on the domain
/// (clamped), so `Σ_m P_m (N_m − N′_m) = Σ_m (P_m − P₀)(N_m − N′_m)`, and summing by parts
/// `C − C′ = Σ_{i<n} (P_{i+1} − P_i) (R_i − R′_i)`, `R_i = Σ_{m>i} N_m`. By the derivative
/// formula of B-splines (The NURBS Book, 2nd ed., eq. 2.7) the sum telescopes:
/// `R_i′ = p N_{i+1,p−1} / (K_{i+p+1} − K_{i+1})`, which is the Curry–Schoenberg B-spline of the
/// knots `K_{i+1} … K_{i+p+1}`, a probability density; by the Hermite–Genocchi formula it is the
/// density of `X_i = Σ_j λ_j K_{i+1+j}`, `λ` uniform on the `p`-simplex. So `R_i(t) = P(X_i ≤ t)`
/// (checked on `p = 1, 2` with the Bézier knots), and with the same `λ` for `K′`,
/// `R′_i(t) = P(X′_i ≤ t)`, `|X_i − X′_i| ≤ Σ λ_j |K_j − K′_j| ≤ δ`. Hence
/// `R_i(t − δ) ≤ R′_i(t) ≤ R_i(t + δ)` and the same with the two swapped, so
/// `|R_i(t) − R′_i(t)| ≤ R′_i(t + δ) − R′_i(t) ≤ δ · sup (R′_i)′ ≤ p δ / g′_i` (`N ≤ 1`), and of
/// course at most 1. It vanishes unless `t` lies between the smallest of `K_{i+1}, K′_{i+1}` and
/// the largest of `K_{i+p+1}, K′_{i+p+1}`, inside the window of `A(t)`. ∎
///
/// So a knot error of `δ` moves a point by at most `δ |Q_i|`, `|Q_i| = p |ΔP_i| / g_i` the
/// derivative control point's magnitude, for each leg whose window holds `t`: `p` legs where no
/// knot lies within `2 δ` of `t`, and `p + r` with `r` knots there. That is the sense in which a
/// B-spline moves "at most `L` per unit of knot error", `L` the largest `|Q_i|`: per leg, and
/// the number of legs is `p` only away from knots (an estimate "`2 p L δ`", which this bound
/// replaced, was never proved, and is not claimed for knots that cluster: with more than `2 p`
/// windows over a point the proof above gives more terms, and none of the cases tried broke it).
/// Where a knot is `p + 1`-fold inside the domain, or the knots coincide to rounding, `g′` is 0 and
/// `|Q|` infinite: the leg then counts its whole `|ΔP_i|`, which no knot error can exceed, so
/// such a curve gets a (large) bound, not a refusal, and the cap then declines it.
///
/// Computing it. The windows' ends are non-decreasing in `i` (the knots are), so the largest
/// total weight over a point is found at a window's start, where the legs covering it are a
/// contiguous range found by two pointers, and its weight is a difference of prefix sums. Each
/// window is widened by `2 δ + 4 u M` (`M` the largest knot, so the rounding of its ends, at
/// most `u M`, cannot narrow it below `δ`; the windows are taken closed). Roundings: each leg's
/// length is `norm_up` of the coordinate differences, scaled by the largest so that nothing
/// underflows and rounded up (`γ₈`, its three subtractions included), the share is a subtraction
/// of knots, a product and a quotient (`γ₃`) and the weight one more product (`γ₁`), so each
/// weight is within `γ₁₂ ≤ γ₁₆` of its exact value, and the prefix sums add `γ_(n)` each side of a
/// difference: the result is `(best + 2 γ_(n+2) Σ w)(1 + γ₁₆)`, plus one subnormal step a leg for
/// a weight that underflows (a product with a share below one is the one thing `norm_up` does not
/// scale). A leg whose coordinates differ by so little that their squares underflow
/// is read as its true length, not as zero.
pub(crate) fn knot_shift_bound(
    points: &[CPoint],
    knots: &[f64],
    degree: usize,
    delta: f64,
) -> Option<f64> {
    let n = points.len();
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if degree == 0
        || n == 0
        || knots.len() != n.checked_add(degree)?.checked_add(1)?
        || !(delta >= 0.0 && delta.is_finite())
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| w.first() > w.get(1))
    {
        return None;
    }
    let d = degree as f64;
    let big = knots.iter().fold(0.0_f64, |m, k| m.max(k.abs()));
    let slack = 2.0 * delta + 4.0 * UNIT * big;
    let (mut lo, mut hi, mut weight) = (Vec::new(), Vec::new(), Vec::new());
    for (i, w) in points.windows(2).enumerate() {
        let (c, e) = (w.first()?, w.get(1)?);
        // Scaled and rounded up, so a leg of tiny coordinates is not read as zero.
        let step = norm_up(e.x - c.x, e.y - c.y, e.z - c.z)?;
        let (first, last) = (*knots.get(i + 1)?, *knots.get(i + degree + 1)?);
        let gap = last - first;
        let share = if gap > 0.0 {
            (d * delta / gap).min(1.0)
        } else {
            1.0
        };
        lo.push(first - slack);
        hi.push(last + slack);
        weight.push(step * share);
    }
    let legs = weight.len();
    let mut prefix = Vec::new();
    prefix.push(0.0_f64);
    for (i, w) in weight.iter().enumerate() {
        prefix.push(prefix.get(i)? + w);
    }
    let total = *prefix.last()?;
    let (mut from, mut to, mut best) = (0, 0, 0.0_f64);
    for start in lo.iter().copied() {
        while hi.get(from).is_some_and(|h| *h < start) {
            from += 1;
        }
        while lo.get(to).is_some_and(|l| *l <= start) {
            to += 1;
        }
        best = best.max(prefix.get(to)? - prefix.get(from)?);
    }
    let bound = (best + 2.0 * gamma(legs + 2) * total) * (1.0 + gamma(16))
        + 4.0 * f64::from_bits(1) * legs as f64;
    bound.is_finite().then_some(bound)
}

/// The common spans of `a` and `b` with their bounds, the refusals named by `op`: the one
/// implementation behind [`certified_distance`] and [`certified_distance_by_span`]. Every
/// difference is computed before any bound, so the refusals come in the order they always
/// came.
fn by_span(a: &Curve, b: &Curve, op: &'static str) -> Result<Vec<SpanDistance>> {
    check(a, op)?;
    check(b, op)?;
    if a.knots().first() != b.knots().first() || a.knots().last() != b.knots().last() {
        return Err(SolidError::invalid_input(
            op,
            "the curves are not on one domain",
        ));
    }
    let (a_local, b_local) = in_own_frame(a, b, op)?;
    let (a, b) = (&a_local, &b_local);
    let q = a.degree().max(b.degree());
    let size = largest_coordinate(a).max(largest_coordinate(b));
    let moved = gamma(2) * size;
    let (pa, ea) = pieces(a, b, &[], q, size, op, || Ok(()))?;
    let (pb, eb) = pieces(b, a, &[], q, size, op, || Ok(()))?;
    let (ea, eb) = (ea + moved, eb + moved);
    let gaps = span_gaps(&pa, &pb, op)?;
    // one rounding term and one factor for every span, each formed as the whole curves'
    let err = 2.0 * (ea + eb);
    let grow = 1.0 + gamma(2);
    let mut spans = Vec::new();
    for (piece, gap) in pa.iter().zip(gaps) {
        let (Some(&from), Some(&to)) = (piece.knots().first(), piece.knots().last()) else {
            return Err(SolidError::query(
                op,
                QueryFailure::Defect {
                    why:
                        "a curve holds at least one knot, so a Bézier piece has a first and a last",
                },
            ));
        };
        let bound = (gap + err) * grow;
        if !bound.is_finite() {
            return Err(SolidError::query(op, QueryFailure::BoundOverflows));
        }
        spans.push(SpanDistance { from, to, bound });
    }
    Ok(spans)
}

/// A bound `d` such that every point of `a` over `ia` is within `d` of a point of `b` over
/// `ib` and every point of `b` over `ib` within `d` of a point of `a` over `ia` (their
/// Hausdorff distance), every rounding of computing it included. The intervals need not be
/// equal, nor the curves' domains: two edges whose ends differ in the last bits are bounded.
///
/// Over the parameters both intervals hold, `[c0, c1]`, the bound is [`certified_distance`]'s,
/// taken on the Bézier pieces of that common interval only (each curve is also cut at both
/// intervals' ends). A piece of one interval past the common one (`[ia_0, c0]`, say) lies in
/// the convex hull of its control points, so each of its points is within the largest
/// distance `s` of those from the curve's point at `c0`, which is within the common bound of
/// the other curve's point at `c0`, a point of the other edge: the bound is the common one
/// plus the largest such `s`. Each of the two points of an `s` carries the curve's coordinate
/// error (`4 e` more), and the four additions, three deep, and the product round (`γ_5`).
/// Without such a piece (equal intervals) the bound is the common one alone, as
/// [`certified_distance`] forms it: on the curves' whole common domain, the same number.
///
/// # Errors
///
/// Those of [`certified_distance`] but for the domains; `InvalidInput` for an interval with a
/// number not finite, reversed, or not inside its curve's domain, and for intervals that share
/// no more than a point.
pub fn certified_hausdorff(a: &Curve, ia: [f64; 2], b: &Curve, ib: [f64; 2]) -> Result<f64> {
    certified_hausdorff_with_poll(a, ia, b, ib, || Ok(()))
}

/// [`certified_hausdorff`], the same bound to the bit, asking `poll` as it goes: once for each
/// curve before its knots are inserted, once or more for each Bézier piece as it is taken out,
/// and once for each piece raised to the other curve's degree. The first error of `poll` ends
/// the work and is returned, so a caller can stop it by the kernel's cancel token however many
/// spans the curves have.
///
/// # Errors
///
/// Those of [`certified_hausdorff`], and `poll`'s.
pub(crate) fn certified_hausdorff_with_poll(
    a: &Curve,
    ia: [f64; 2],
    b: &Curve,
    ib: [f64; 2],
    poll: impl Fn() -> Result<()>,
) -> Result<f64> {
    check(a, OP_HAUSDORFF)?;
    check(b, OP_HAUSDORFF)?;
    let inside = |c: &Curve, [lo, hi]: [f64; 2]| {
        lo.is_finite()
            && hi.is_finite()
            && lo <= hi
            && c.knots().first().is_some_and(|&k| k <= lo)
            && c.knots().last().is_some_and(|&k| hi <= k)
    };
    if !(inside(a, ia) && inside(b, ib)) {
        return Err(SolidError::invalid_input(
            OP_HAUSDORFF,
            "an interval not inside its curve's domain",
        ));
    }
    let (c0, c1) = (ia[0].max(ib[0]), ia[1].min(ib[1]));
    if c0 >= c1 {
        return Err(SolidError::invalid_input(
            OP_HAUSDORFF,
            "the intervals do not overlap",
        ));
    }
    let (a_local, b_local) = in_own_frame(a, b, OP_HAUSDORFF)?;
    let (a, b) = (&a_local, &b_local);
    let q = a.degree().max(b.degree());
    let size = largest_coordinate(a).max(largest_coordinate(b));
    let moved = gamma(2) * size;
    let ends = [ia[0], ia[1], ib[0], ib[1]];
    let (pa, ea) = pieces(a, b, &ends, q, size, OP_HAUSDORFF, &poll)?;
    let (pb, eb) = pieces(b, a, &ends, q, size, OP_HAUSDORFF, &poll)?;
    let (ea, eb) = (ea + moved, eb + moved);
    // the pieces over [lo, hi]; every interval end is a breakpoint of both curves' pieces
    let over = |p: &[Curve], lo: f64, hi: f64| -> Vec<Curve> {
        p.iter()
            .filter(|x| {
                x.knots().first().is_some_and(|&k| lo <= k)
                    && x.knots().last().is_some_and(|&k| k <= hi)
            })
            .cloned()
            .collect()
    };
    let (ca, cb) = (over(&pa, c0, c1), over(&pb, c0, c1));
    if ca.is_empty() {
        return Err(SolidError::query(OP_HAUSDORFF, QueryFailure::Defect { why: "every interval end is a breakpoint of both curves' pieces and the intervals overlap past a point, so a piece lies in their common interval" }));
    }
    let largest = largest_gap(&ca, &cb, OP_HAUSDORFF)?;
    // the largest distance of a piece past the common interval from the curve's point there,
    // `None` without such a piece
    let beyond = |p: &[Curve], common: &[Curve], [lo, hi]: [f64; 2]| -> Result<Option<f64>> {
        let first = common.first().and_then(|x| x.cpts().first());
        let last = common.last().and_then(|x| x.cpts().last());
        let (Some(&at_c0), Some(&at_c1)) = (first, last) else {
            return Err(SolidError::query(OP_HAUSDORFF, QueryFailure::Defect { why: "the common pieces were checked to pair up, and a Bézier piece of degree 1 or more has at least two control points" }));
        };
        let mut s = None;
        for (lo, hi, end) in [(lo, c0, at_c0), (c1, hi, at_c1)] {
            if lo >= hi {
                continue;
            }
            for r in over(p, lo, hi).iter().flat_map(Curve::cpts) {
                let d = norm_up(r.x - end.x, r.y - end.y, r.z - end.z)
                    .ok_or_else(|| SolidError::query(OP_HAUSDORFF, QueryFailure::BoundOverflows))?;
                s = Some(s.map_or(d, |m: f64| m.max(d)));
            }
        }
        Ok(s)
    };
    let bound = match (beyond(&pa, &ca, ia)?, beyond(&pb, &cb, ib)?) {
        (None, None) => (largest + 2.0 * (ea + eb)) * (1.0 + gamma(2)),
        (sa, sb) => {
            let sliver = sa.unwrap_or(0.0).max(sb.unwrap_or(0.0));
            let err = 2.0 * (ea + eb) + 4.0 * ea.max(eb);
            (largest + sliver + err) * (1.0 + gamma(5))
        }
    };
    if !bound.is_finite() {
        return Err(SolidError::query(
            OP_HAUSDORFF,
            QueryFailure::BoundOverflows,
        ));
    }
    Ok(bound)
}

/// A bound `d` of the Hausdorff distance between the straight segment `seg` (each end's
/// coordinates within `seg_err` of the exact end) and the B-spline `b` over `ib`, every
/// rounding of computing it included, whatever the two parameterisations: a line edge and a
/// curve computed along it (an intersection's section curve) run at different speeds, so
/// [`certified_hausdorff`], which pairs equal parameters, has no use for them.
///
/// `b` over `ib` lies in the convex hull of the control points of its Bezier pieces there,
/// and the distance to a segment is a convex function, so every point of that piece of `b`
/// is within `d1`, the largest distance of those control points from the segment. The other
/// way round: `b`'s piece runs from `s0` to `s1`, and the ends are paired with the segment's
/// so that each lies within `e` of its end. Projected onto the segment's line, `b` sweeps a
/// connected range that holds both ends' projections, so a point `q` of the segment within
/// that range is the projection of a point of `b`, which lies within `d1` of the line and
/// so of `q`; a point of the segment outside that range lies between an end `a` of the
/// segment and the projection `p` of the end `x` of `b` paired with it. The distance from
/// `x` to a point of the segment `[a, p]` is convex, so at most its larger value at the two
/// ends: `|a - x| <= e`, and `|p - x|`, `x`'s distance from the line, at most `d1` (`x` is a
/// point of `b`). Hence `d = max(d1, e)`: an edge beside a line edge at its tolerance, ends
/// included, is bounded by that gap once, not twice.
///
/// Both are moved into the segment's frame (minus its first end; each moved coordinate
/// rounds once). The pieces' coordinates carry the error of [`certified_hausdorff`]'s, the
/// ends theirs, and the nearest point formed for each control point lies within rounding of
/// the segment; each such error enters `d1` and `e` once.
///
/// # Errors
///
/// Those of [`certified_hausdorff`] for `b`: `InvalidInput` for a rational, 2D or unclamped
/// curve, numbers not finite, an interval reversed, of no length or not inside `b`'s
/// domain, and for a curve broken at an interior knot (of multiplicity above its degree);
/// `BoundOverflows` for a bound past the largest number.
pub fn certified_segment_hausdorff(
    seg: [Vec3; 2],
    seg_err: f64,
    b: &Curve,
    ib: [f64; 2],
) -> Result<f64> {
    check(b, OP_SEGMENT)?;
    unbroken(b, OP_SEGMENT)?;
    let [lo, hi] = ib;
    let inside = lo.is_finite()
        && hi.is_finite()
        && lo < hi
        && b.knots().first().is_some_and(|&k| k <= lo)
        && b.knots().last().is_some_and(|&k| hi <= k);
    let [a0, a1] = seg;
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let err_ok = seg_err.is_finite() && seg_err >= 0.0;
    if !inside || !finite(a0) || !finite(a1) || !err_ok {
        return Err(SolidError::invalid_input(
            OP_SEGMENT,
            "an interval of no length or outside the curve's domain, or a segment not finite",
        ));
    }
    let overflow = || SolidError::query(OP_SEGMENT, QueryFailure::BoundOverflows);
    let pw = b
        .cpts()
        .iter()
        .map(|p| CPoint::new(p.x - a0.x, p.y - a0.y, p.z - a0.z, NOW))
        .collect();
    let local = Curve::new(pw, b.degree(), b.knots().to_vec())?;
    let end = Vec3::new(a1.x - a0.x, a1.y - a0.y, a1.z - a0.z);
    let size = largest_coordinate(&local).max(end.x.abs().max(end.y.abs()).max(end.z.abs()));
    let moved = gamma(2) * size;
    let (all, eb) = pieces(
        &local,
        &local,
        &[lo, hi],
        local.degree(),
        size,
        OP_SEGMENT,
        || Ok(()),
    )?;
    let over: Vec<&Curve> = all
        .iter()
        .filter(|x| {
            x.knots().first().is_some_and(|&k| lo <= k)
                && x.knots().last().is_some_and(|&k| k <= hi)
        })
        .collect();
    let (Some(first), Some(last)) = (
        over.first().and_then(|x| x.cpts().first()),
        over.last().and_then(|x| x.cpts().last()),
    ) else {
        return Err(SolidError::query(OP_SEGMENT, QueryFailure::Defect { why: "the interval's ends are breakpoints of the pieces and the interval has length, so a piece lies in it" }));
    };
    let length2 = end.x * end.x + end.y * end.y + end.z * end.z;
    // the distance from `p` to a point `t end` of the segment formed with rounding: `t` is in
    // [0, 1] whatever it rounds to, so `t end` is within rounding of the segment (added below)
    let to_segment = |p: &CPoint| -> Option<f64> {
        let t = if length2 > 0.0 {
            ((p.x * end.x + p.y * end.y + p.z * end.z) / length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let t = if t.is_finite() { t } else { 0.0 };
        norm_up(p.x - t * end.x, p.y - t * end.y, p.z - t * end.z)
    };
    let mut d1 = 0.0_f64;
    for piece in &over {
        for p in piece.cpts() {
            d1 = d1.max(to_segment(p).ok_or_else(overflow)?);
        }
    }
    let dist = |p: &CPoint, q: Vec3| norm_up(p.x - q.x, p.y - q.y, p.z - q.z).ok_or_else(overflow);
    let zero = Vec3::new(0.0, 0.0, 0.0);
    let along = dist(first, zero)?.max(dist(last, end)?);
    let across = dist(first, end)?.max(dist(last, zero)?);
    let e = along.min(across);
    // each coordinate error moves a point by at most sqrt(3) of it, under 2, and enters `d1`
    // and `e` once each (counted twice, as for their sum); a point `t end` formed with
    // rounding is within 2 γ_1 size of the segment
    let err = 4.0 * (seg_err + eb + moved) + 2.0 * gamma(1) * size;
    let bound = (d1.max(e) + err) * (1.0 + gamma(4));
    if !bound.is_finite() {
        return Err(overflow());
    }
    Ok(bound)
}

/// A bound `d` of the Hausdorff distance between the B-spline `a` over `ia` and the B-spline
/// `b` over `ib`, every rounding of computing it included, whatever the two
/// parameterisations: two edges along one curve written by different systems run over
/// unrelated parameter ranges (one over `[2.66, 2.96]`, the other over `[0, 0.5]`), which
/// [`certified_hausdorff`], pairing equal parameters, has no use for.
///
/// `ia` is cut at `t_0 < … < t_n` and `ib` at `s_0, …, s_n`, both in order from the ends
/// paired with each other (`b`'s reversed when its start lies nearer `a`'s end), each `s_k`
/// found by projecting `a(t_k)` onto `b`. The pieces `σ_k = a[t_k, t_(k+1)]` cover `a` over
/// `ia`, the pieces `τ_k = b[s_k, s_(k+1)]` cover `b` over `ib`, and the Hausdorff distance of
/// two unions is at most the largest of the pieces' pairwise ones. For each pair, with `S_k`
/// the segment between the computed points `a(t_k)` and `a(t_(k+1))` (any segment: the cuts
/// and the projections need not be exact, only in order), `H(σ_k, τ_k) <= H(σ_k, S_k) +
/// H(S_k, τ_k)`, each bounded by [`certified_segment_hausdorff`] with no error on the
/// segment's ends. The first term is how far `a` bends away from its chord, which falls
/// with the square of the piece's length; the second is the gap between the curves and
/// `b`'s own bend. A pair whose first term is more than a 64th of its second is cut in two
/// again, breadth first, up to [`CHAIN_PIECES`] pairs, so the bound comes close to the gap
/// itself.
///
/// # Errors
///
/// `InvalidInput` for a rational, 2D or unclamped curve, numbers not finite, or an interval
/// reversed, of no length or not inside its curve's domain, for a curve broken at an interior
/// knot (of multiplicity above its degree), and for curves whose first cuts project out of
/// order (a projection later is only not used: its pair is kept whole);
/// `BoundOverflows` for a bound past the largest number; those of the evaluation.
pub fn certified_chain_hausdorff(a: &Curve, ia: [f64; 2], b: &Curve, ib: [f64; 2]) -> Result<f64> {
    const FIRST: u32 = 8;
    let op = OP_CHAIN;
    check(a, op)?;
    check(b, op)?;
    unbroken(a, op)?;
    unbroken(b, op)?;
    let inside = |c: &Curve, [lo, hi]: [f64; 2]| {
        lo.is_finite()
            && hi.is_finite()
            && lo < hi
            && c.knots().first().is_some_and(|&k| k <= lo)
            && c.knots().last().is_some_and(|&k| hi <= k)
    };
    if !(inside(a, ia) && inside(b, ib)) {
        return Err(SolidError::invalid_input(
            op,
            "an interval of no length or not inside its curve's domain",
        ));
    }
    let at = |c: &Curve, u: f64| -> Result<Vec3> {
        c.derivs(u, Side::Left, 0)?
            .first()
            .copied()
            .ok_or_else(|| SolidError::query(op, QueryFailure::Defect { why: "the curve's evaluation of order 0 returned no point, though an evaluation that succeeds returns the point it is asked for" }))
    };
    let far = |p: Vec3, q: Vec3| (p - q).length();
    let (a0, a1) = (at(a, ia[0])?, at(a, ia[1])?);
    let (b0, b1) = (at(b, ib[0])?, at(b, ib[1])?);
    // `b`'s parameters in the order paired with `a`'s
    let reversed = far(a0, b1) + far(a1, b0) < far(a0, b0) + far(a1, b1);
    let (s_first, s_last) = if reversed {
        (ib[1], ib[0])
    } else {
        (ib[0], ib[1])
    };
    // `x` strictly between `lo` and `hi` in `b`'s paired order
    let between = |lo: f64, x: f64, hi: f64| {
        if reversed {
            hi < x && x < lo
        } else {
            lo < x && x < hi
        }
    };
    // `b`'s parameter of the point nearest `p`, from `guess`; `None` when the projection fails
    // or lands outside `(lo, hi)`
    let project = |p: Vec3, guess: f64, lo: f64, hi: f64| -> Option<f64> {
        let found = b.closest_pt_search(p, guess, 1e-14, 1e-14, 50).ok()?;
        let (u, _) = found.best?;
        (u.is_finite() && between(lo, u, hi)).then_some(u)
    };
    // the bound of one pair and its two terms
    let pair = |t: [f64; 2], s: [f64; 2]| -> Result<(f64, f64)> {
        let seg = [at(a, t[0])?, at(a, t[1])?];
        let bend = certified_segment_hausdorff(seg, 0.0, a, t)?;
        let gap = certified_segment_hausdorff(seg, 0.0, b, [s[0].min(s[1]), s[0].max(s[1])])?;
        Ok((bend, gap))
    };
    // the first cuts: `ia` in eight, each projected from the paired place along `b`
    let mut ts = Vec::new();
    let mut ss = Vec::new();
    for k in 0..=FIRST {
        let f = f64::from(k) / f64::from(FIRST);
        let t = if k == FIRST {
            ia[1]
        } else {
            ia[0] + (ia[1] - ia[0]) * f
        };
        let s = if k == 0 {
            s_first
        } else if k == FIRST {
            s_last
        } else {
            let guess = s_first + (s_last - s_first) * f;
            let prev = ss.last().copied().unwrap_or(s_first);
            project(at(a, t)?, guess, prev, s_last).ok_or_else(|| {
                SolidError::invalid_input(
                    op,
                    "a point of the first curve projects out of order onto the second",
                )
            })?
        };
        if ts.last().is_some_and(|&p: &f64| p >= t) {
            return Err(SolidError::invalid_input(
                op,
                "an interval too short to cut",
            ));
        }
        ts.push(t);
        ss.push(s);
    }
    // breadth first, so the cap leaves the pieces of one size, not one place cut fine
    let mut work: std::collections::VecDeque<([f64; 2], [f64; 2])> = ts
        .windows(2)
        .zip(ss.windows(2))
        .filter_map(|(t, s)| Some(([*t.first()?, *t.get(1)?], [*s.first()?, *s.get(1)?])))
        .collect();
    let mut pairs = work.len();
    let mut largest = 0.0_f64;
    while let Some((t, s)) = work.pop_front() {
        let (bend, gap) = pair(t, s)?;
        let mid_t = 0.5 * (t[0] + t[1]);
        let cut = if bend * 64.0 > gap && pairs < CHAIN_PIECES && t[0] < mid_t && mid_t < t[1] {
            project(at(a, mid_t)?, 0.5 * (s[0] + s[1]), s[0], s[1])
        } else {
            None
        };
        match cut {
            Some(mid_s) => {
                work.push_back(([t[0], mid_t], [s[0], mid_s]));
                work.push_back(([mid_t, t[1]], [mid_s, s[1]]));
                pairs += 1;
            }
            None => largest = largest.max((bend + gap) * (1.0 + gamma(1))),
        }
    }
    if !largest.is_finite() {
        return Err(SolidError::query(op, QueryFailure::BoundOverflows));
    }
    Ok(largest)
}

/// The most piece pairs [`certified_chain_hausdorff`] cuts two curves into.
pub const CHAIN_PIECES: usize = 512;

/// The non-rational curve `c0` with `c`'s knots and its control points' Euclidean points, and
/// a bound `d` such that `c` at every parameter of its domain is within `d` of `c0` at the
/// same parameter, every rounding of computing it included: `c` itself and `0` for a
/// non-rational curve. The bounds above take non-rational curves only; a rational curve whose
/// weights are all but equal (an exchange file's straight line written as a rational
/// B-spline, weights `1 - 3e-11`) is bounded through `c0`, any of their bounds growing by `d`.
///
/// At a parameter `t` with basis functions `N_i` (not negative, summing to 1 on a clamped
/// curve's domain), `c(t) = Σ N_i w_i P_i / W` with `W = Σ N_i w_i`, and `c0(t) = Σ N_i P_i`,
/// so `c(t) - c0(t) = Σ N_i (w_i / W - 1) (P_i - P_0)` (the coefficients sum to 0). `W` lies
/// between the least and the largest weight, so each `|w_i / W - 1|` is at most
/// `ρ = (w_max - w_min) / w_min`, and the difference at most `ρ R`, `R` the largest distance of
/// a control point from `P_0`. Each Euclidean point is formed by one division per coordinate
/// (within `γ_1` of the largest coordinate `M`, moving it by at most `e = 2 γ_2 M`), which
/// moves `c0` by at most `e` and `R` by at most `2 e`: `d = (ρ (R + 2 e) + e) (1 + γ_3)`, `ρ`
/// rounded up by `γ_2`.
///
/// # Errors
///
/// `InvalidInput` for a 2D curve, numbers not finite, a weight not positive, a degree or knots
/// that do not fit, or knots not clamped; `BoundOverflows` for a bound past the largest number.
pub fn unweighted(c: &Curve) -> Result<(Curve, f64)> {
    let op = OP_UNWEIGHTED;
    let rational = c.cpts().iter().any(|p| p.w != NOW);
    if !rational {
        check(c, op)?;
        return Ok((c.clone(), 0.0));
    }
    if !c.cpts().iter().all(|p| p.w.is_finite() && p.w > 0.0) {
        return Err(SolidError::invalid_input(
            op,
            "a weight not positive or not finite",
        ));
    }
    // (the 2D marker is a z value: divided by a weight it would no longer be recognised)
    if c.cpts().iter().any(|p| p.z == NOZ) {
        return Err(SolidError::invalid_input(op, "a 2D curve"));
    }
    let points = c
        .cpts()
        .iter()
        .map(|p| CPoint::new(p.x / p.w, p.y / p.w, p.z / p.w, NOW))
        .collect();
    let plain = Curve::new(points, c.degree(), c.knots().to_vec())?;
    check(&plain, op)?;
    let overflow = || SolidError::query(op, QueryFailure::BoundOverflows);
    let (w_min, w_max) = c
        .cpts()
        .iter()
        .fold((f64::INFINITY, 0.0_f64), |(lo, hi), p| {
            (lo.min(p.w), hi.max(p.w))
        });
    let rho = (w_max - w_min) / w_min * (1.0 + gamma(2));
    let Some(&p0) = plain.cpts().first() else {
        return Err(SolidError::invalid_input(op, "a curve without points"));
    };
    let mut r = 0.0_f64;
    for p in plain.cpts() {
        r = r.max(norm_up(p.x - p0.x, p.y - p0.y, p.z - p0.z).ok_or_else(overflow)?);
    }
    let e = 2.0 * gamma(2) * largest_coordinate(&plain);
    let bound = (rho * (r + 2.0 * e) + e) * (1.0 + gamma(3));
    if !bound.is_finite() {
        return Err(overflow());
    }
    Ok((plain, bound))
}

/// [`certified_distance_by_span`] for two rational curves: for each common span of the two
/// curves (the union of their breakpoints), in order and without a gap, a bound `d` with
/// `|a(t) - b(t)| <= d` at every parameter `t` of the span, the points being the curves' own (the
/// homogeneous points divided by their weights), every rounding of computing it included.
///
/// With `X`, `W` the homogeneous point and the weight of each curve and `c` any point,
/// `b - a = [(X_b - c W_b) - (X_a - c W_a) - (a - c) (W_b - W_a)] / W_b` (multiply out:
/// `X_b - a W_b`, as `a W_a = X_a`). On a span:
///
/// - the first difference is two non-rational curves, the homogeneous points moved to `c`, and
///   the third two curves of one coordinate, the weights: both are bounded as
///   [`certified_distance_by_span`] bounds them;
/// - `|a - c|` is at most the largest distance from `c` of `a`'s points over the span (its
///   control points that are not zero there, divided by their weights): with positive weights a
///   rational curve lies in their convex hull (The NURBS Book, 2nd ed., §4.2);
/// - `W_b` is at least the least of `b`'s weights over the span, for the same reason.
///
/// `c` is `a`'s first point. Rounding: each moved coordinate `x - c_x w` is one product and one
/// subtraction, `γ_2 (|x| + |c_x| w)`, so the moved curves' difference is off by at most twice the
/// largest of those per coordinate and its length by `2 √3` of it (`4` taken); `c` is any point,
/// so its own rounding is none. Each distance of a point from `c` is formed from the quotients
/// `x / w` (one rounding, then the subtraction: `γ_2 (|x / w| + |c_x|)` per coordinate, twice that
/// taken for the length). The last two sums, the product, the quotient and the product by the
/// factor itself round by `γ_5`.
///
/// # Errors
///
/// `InvalidInput` for a curve that is not rational, is 2D, has a weight that is not positive or
/// a number not finite, knots not clamped, or two curves on different domains;
/// [`QueryFailure::BoundOverflows`] when a bound overflows the floating range; those of the
/// refinement, the extraction and the elevation.
pub fn certified_rational_distance_by_span(a: &Curve, b: &Curve) -> Result<Vec<SpanDistance>> {
    const OP: &str = OP_RATIONAL;
    for c in [a, b] {
        if !shaped(c) {
            return Err(SolidError::invalid_input(
                OP,
                "a degree of 0 or past the most, or knots that do not fit the points",
            ));
        }
        if !finite(c) || !c.cpts().iter().all(|p| p.w.is_finite()) {
            return Err(SolidError::invalid_input(OP, "numbers not finite"));
        }
        if c.cpts().iter().any(|p| p.w == NOW) {
            return Err(SolidError::invalid_input(
                OP,
                "a curve that is not rational",
            ));
        }
        if c.cpts().iter().any(|p| p.z == NOZ) {
            return Err(SolidError::invalid_input(OP, "a 2D curve"));
        }
        if !c.cpts().iter().all(|p| p.w > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "a weight that is not positive",
            ));
        }
    }
    let Some(&a0) = a.cpts().first() else {
        return Err(SolidError::invalid_input(OP, "a curve without points"));
    };
    let c = [a0.x / a0.w, a0.y / a0.w, a0.z / a0.w];
    if !c.iter().all(|v| v.is_finite()) {
        return Err(SolidError::query(OP, QueryFailure::BoundOverflows));
    }
    let c_max = c.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let (xa, wa, sa) = moved_homogeneous(a, c, c_max)?;
    let (xb, wb, sb) = moved_homogeneous(b, c, c_max)?;
    let gx = by_span(&xa, &xb, OP)?;
    let gw = by_span(&wa, &wb, OP)?;
    if gx.len() != gw.len() {
        return Err(SolidError::query(OP, QueryFailure::Defect { why: "the homogeneous points and the weights of each curve share its knots, so their common spans are the same" }));
    }
    let moved = 4.0 * gamma(2) * sa.max(sb);
    let grow = 1.0 + gamma(5);
    let mut spans = Vec::new();
    for (x, w) in gx.iter().zip(&gw) {
        if x.from != w.from || x.to != w.to {
            return Err(SolidError::query(OP, QueryFailure::Defect { why: "the homogeneous points and the weights of each curve share its knots, so their common spans are the same" }));
        }
        let mut reach = 0.0_f64;
        for q in span_points(a, x.from)? {
            let (qx, qy, qz) = (q.x / q.w, q.y / q.w, q.z / q.w);
            let d = norm_up(qx - c[0], qy - c[1], qz - c[2])
                .ok_or_else(|| SolidError::query(OP, QueryFailure::BoundOverflows))?;
            let size = qx.abs().max(qy.abs()).max(qz.abs()) + c_max;
            reach = reach.max(d + 2.0 * gamma(2) * size);
        }
        let least = span_points(b, x.from)?
            .iter()
            .fold(f64::INFINITY, |m, q| m.min(q.w));
        if least.is_nan() || least <= 0.0 {
            return Err(SolidError::query(OP, QueryFailure::Defect { why: "every weight was checked positive, and a span has at least one control point" }));
        }
        let bound = ((x.bound + moved) + reach * w.bound) / least * grow;
        if !bound.is_finite() {
            return Err(SolidError::query(OP, QueryFailure::BoundOverflows));
        }
        spans.push(SpanDistance {
            from: x.from,
            to: x.to,
            bound,
        });
    }
    Ok(spans)
}

/// A rational curve's homogeneous points moved to `c` (`X - c W`) and its weights, each as a
/// non-rational 3D curve on its knots (the weight as the first coordinate), and the largest
/// `|x| + |c|_max w` over its points, which bounds each moved coordinate's rounding by `γ_2` of
/// it ([`certified_rational_distance_by_span`]).
fn moved_homogeneous(cv: &Curve, c: [f64; 3], c_max: f64) -> Result<(Curve, Curve, f64)> {
    let mut xs = Vec::new();
    let mut ws = Vec::new();
    let mut size = 0.0_f64;
    for p in cv.cpts() {
        xs.push(CPoint::new(
            p.x - c[0] * p.w,
            p.y - c[1] * p.w,
            p.z - c[2] * p.w,
            NOW,
        ));
        ws.push(CPoint::new(p.w, 0.0, 0.0, NOW));
        size = size.max(p.x.abs().max(p.y.abs()).max(p.z.abs()) + c_max * p.w);
    }
    Ok((
        Curve::new(xs, cv.degree(), cv.knots().to_vec())?,
        Curve::new(ws, cv.degree(), cv.knots().to_vec())?,
        size,
    ))
}

/// The control points of `cv` that are not zero over its knot span holding `from` (the span
/// starting at the last knot at or before `from`): `degree + 1` of them. `from` lies in the curve's
/// domain, before its last knot.
fn span_points(cv: &Curve, from: f64) -> Result<&[CPoint]> {
    let p = cv.degree();
    let knots = cv.knots();
    let last = cv.cpts().len().saturating_sub(1);
    let j = knots
        .partition_point(|&u| u <= from)
        .saturating_sub(1)
        .min(last);
    j.checked_sub(p)
        .and_then(|lo| cv.cpts().get(lo..=j))
        .ok_or_else(|| SolidError::query(OP_RATIONAL, QueryFailure::Defect { why: "a common span starts inside the clamped domain, past the first degree + 1 knots, so its span has degree + 1 control points" }))
}

/// `a` and `b` in their own frame: both moved by minus `a`'s first control point, so the
/// rounding counted on them follows their size, not their distance from the origin. The
/// difference of the two is the same in either frame; each moved coordinate rounds once.
fn in_own_frame(a: &Curve, b: &Curve, op: &'static str) -> Result<(Curve, Curve)> {
    let Some(&c0) = a.cpts().first() else {
        return Err(SolidError::invalid_input(op, "a curve without points"));
    };
    let local = |c: &Curve| -> Result<Curve> {
        let pw = c
            .cpts()
            .iter()
            .map(|p| CPoint::new(p.x - c0.x, p.y - c0.y, p.z - c0.z, NOW))
            .collect();
        Curve::new(pw, c.degree(), c.knots().to_vec())
    };
    Ok((local(a)?, local(b)?))
}

/// The largest distance between the control points of two lists of Bézier pieces of one
/// degree on the same spans (computed, each rounded up by `γ_8`): the largest of
/// `span_gaps`. Every distance is finite and not negative, so the largest of the spans'
/// largest is the largest of all, to the bit.
fn largest_gap(pa: &[Curve], pb: &[Curve], op: &'static str) -> Result<f64> {
    Ok(span_gaps(pa, pb, op)?.into_iter().fold(0.0_f64, f64::max))
}

/// For each pair of Bézier pieces of one degree on the same span, in order, the largest
/// distance between their control points (computed, each rounded up by `γ_8`).
fn span_gaps(pa: &[Curve], pb: &[Curve], op: &'static str) -> Result<Vec<f64>> {
    if pa.len() != pb.len() {
        return Err(SolidError::query(op, QueryFailure::Defect { why: "both curves are cut into Bézier pieces at the union of their breakpoints, so their pieces pair up span by span" }));
    }
    let mut gaps = Vec::new();
    for (x, y) in pa.iter().zip(pb) {
        if x.knots().first() != y.knots().first() || x.knots().last() != y.knots().last() {
            return Err(SolidError::query(op, QueryFailure::Defect { why: "both curves are cut into Bézier pieces at the union of their breakpoints, so their pieces pair up span by span" }));
        }
        if x.cpts().len() != y.cpts().len() {
            return Err(SolidError::query(op, QueryFailure::Defect { why: "both curves' pieces are raised to the higher of the two degrees, so paired pieces have as many control points" }));
        }
        let mut largest = 0.0_f64;
        for (p, r) in x.cpts().iter().zip(y.cpts()) {
            let d = norm_up(p.x - r.x, p.y - r.y, p.z - r.z)
                .ok_or_else(|| SolidError::query(op, QueryFailure::BoundOverflows))?;
            largest = largest.max(d);
        }
        gaps.push(largest);
    }
    Ok(gaps)
}

/// An upper bound of the length of the difference `(dx, dy, dz)` (each one subtraction),
/// every rounding included and nothing lost to underflow: the components are divided by the
/// largest before they are squared (each quotient rounds by `γ_1`, the squares, sums and
/// root by `γ_5`, the product by `γ_1`, the subtractions by `γ_1`: `γ_8` in all), and the
/// smallest subnormals a product with a subnormal largest can lose are added back. `None`
/// for a difference that overflows.
pub(crate) fn norm_up(dx: f64, dy: f64, dz: f64) -> Option<f64> {
    let s = dx.abs().max(dy.abs()).max(dz.abs());
    if !s.is_finite() {
        return None;
    }
    if s == 0.0 {
        return Some(0.0);
    }
    let (x, y, z) = (dx / s, dy / s, dz / s);
    let bound = s * (x * x + y * y + z * z).sqrt() * (1.0 + gamma(8)) + 4.0 * f64::from_bits(1);
    bound.is_finite().then_some(bound)
}

/// Whether `c`'s degree is one NLib takes (1 to [`MAX_DEGREE`]) and its knots fit its control
/// points (their count plus the degree plus one), checked before any arithmetic on the
/// degree.
fn shaped(c: &Curve) -> bool {
    let p = c.degree();
    (1..=MAX_DEGREE).contains(&p) && c.knots().len() == c.cpts().len() + p + 1
}

/// Whether every control point coordinate and knot of `c` is finite.
fn finite(c: &Curve) -> bool {
    c.cpts()
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        && c.knots().iter().all(|k| k.is_finite())
}

/// Refuses a curve the bound does not take: rational, 2D, with a number not finite, or with
/// knots not clamped.
fn check(c: &Curve, op: &'static str) -> Result<()> {
    if !finite(c) {
        return Err(SolidError::invalid_input(op, "numbers not finite"));
    }
    if !shaped(c) {
        return Err(SolidError::invalid_input(
            op,
            "a degree of 0 or past the most, or knots that do not fit the points",
        ));
    }
    if c.cpts().iter().any(|p| p.w != NOW) {
        return Err(SolidError::invalid_input(op, "a rational curve"));
    }
    if c.cpts().iter().any(|p| p.z == NOZ) {
        return Err(SolidError::invalid_input(op, "a 2D curve"));
    }
    let p = c.degree();
    let knots = c.knots();
    let flat =
        |run: Option<&[f64]>| run.is_some_and(|r| r.windows(2).all(|w| w.first() == w.get(1)));
    let last = knots.len().checked_sub(p + 1);
    if p == 0 || !flat(knots.get(..=p)) || !flat(last.and_then(|s| knots.get(s..))) {
        return Err(SolidError::invalid_input(op, "knots not clamped"));
    }
    Ok(())
}

/// Refuses a curve broken at an interior knot: one of multiplicity above the degree, where the
/// pieces either side need not meet (`KnotVector::validate`'s rule). The segment and chain
/// bounds compare only the outer ends of the pieces in an interval, so they take the curve to
/// be connected through it: a gap between two pieces would go uncounted.
fn unbroken(c: &Curve, op: &'static str) -> Result<()> {
    let p = c.degree();
    let knots = c.knots();
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Ok(());
    };
    let broken = knots
        .chunk_by(|x, y| x == y)
        .any(|run| run.first().is_some_and(|&k| first < k && k < last) && run.len() > p);
    if broken {
        return Err(SolidError::invalid_input(
            op,
            "an interior knot of multiplicity above the degree (a curve in pieces that need not meet)",
        ));
    }
    Ok(())
}

/// The largest absolute coordinate of `c`'s control points.
fn largest_coordinate(c: &Curve) -> f64 {
    c.cpts().iter().fold(0.0_f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
    })
}

/// The Bézier pieces of `c` over the union of its breakpoints, `other`'s and `ends`, each
/// raised to degree `q`, and the error each of their coordinates may carry (module docs),
/// `size` the largest coordinate of both nets. The first error of `poll`, asked before the
/// refinement, by the extraction and before each piece is raised, ends the work.
fn pieces(
    c: &Curve,
    other: &Curve,
    ends: &[f64],
    q: usize,
    size: f64,
    op: &'static str,
    poll: impl Fn() -> Result<()>,
) -> Result<(Vec<Curve>, f64)> {
    poll()?;
    let (Some(&lo), Some(&hi)) = (c.knots().first(), c.knots().last()) else {
        return Err(SolidError::invalid_input(op, "a curve without knots"));
    };
    // the breakpoints of `other` and the `ends` that `c` lacks, once each, in order; `c`'s knots
    // searched by halves when they are in order (a valid curve's are), so two long curves cost
    // the sum of their lengths times a logarithm, not the product
    let own = c.knots();
    let sorted = own.windows(2).all(|w| w.first() <= w.get(1));
    let holds = |u: f64| {
        if sorted {
            own.get(own.partition_point(|k| *k < u)) == Some(&u)
        } else {
            own.contains(&u)
        }
    };
    let mut missing: Vec<f64> = other
        .knots()
        .iter()
        .chain(ends)
        .copied()
        .filter(|&u| u > lo && u < hi && !holds(u))
        .collect();
    missing.sort_by(f64::total_cmp);
    missing.dedup();
    let refined = if missing.is_empty() {
        c.clone()
    } else {
        c.refine(&missing)?
    };
    let p = c.degree();
    let pieces = refined.decompose_bez_with_poll(&poll)?;
    // knots inserted: those of the pieces' joined knot vector, 2 (p + 1) + (s - 1) p, past c's
    let joined = pieces
        .len()
        .saturating_sub(1)
        .saturating_mul(p)
        .saturating_add(2 * (p + 1));
    let inserted = joined.saturating_sub(c.knots().len());
    let mut err = gamma(inserted.saturating_add(1).saturating_mul(12)) * 2.0 * size;
    let raise = q.saturating_sub(p);
    if raise == 0 {
        return Ok((pieces, err));
    }
    err += gamma(q.saturating_mul(8)) * (size + err);
    let raised = pieces
        .iter()
        .map(|piece| {
            poll()?;
            piece.elevate_degree(raise)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((raised, err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::knots::clamped_uniform;

    fn spline(points: &[[f64; 3]], degree: usize) -> Curve {
        let pw = points
            .iter()
            .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)))
            .collect();
        Curve::new(pw, degree, clamped_uniform(points.len(), degree).unwrap()).unwrap()
    }

    const WAVE: [[f64; 3]; 6] = [
        [0.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [2.0, -1.0, 0.0],
        [3.0, 3.0, 0.0],
        [4.0, 0.0, 1.0],
        [5.0, 1.0, 0.0],
    ];

    #[test]
    fn a_curve_is_no_distance_from_itself_or_its_refinements() {
        let c = spline(&WAVE, 3);
        let d = certified_distance(&c, &c).unwrap();
        assert!(d < 1e-12, "{d}");
        let more = c.insert_knot(0.3, 2).unwrap();
        let higher = c.elevate_degree(2).unwrap();
        for other in [&more, &higher] {
            let d = certified_distance(&c, other).unwrap();
            assert!(d < 1e-12, "{d}");
            let d = certified_distance(other, &c).unwrap();
            assert!(d < 1e-12, "{d}");
        }
    }

    #[test]
    fn a_moved_control_point_is_bounded_by_its_move_and_not_less_than_the_curves_gap() {
        let c = spline(&WAVE, 3);
        let mut moved = WAVE;
        moved[2][2] += 1.0;
        let m = spline(&moved, 3);
        let d = certified_distance(&c, &m).unwrap();
        // the gap is the moved point's basis function times 1: at most 1, and the bound
        // holds every sampled gap
        assert!(d <= 1.0 + 1e-12, "{d}");
        for i in 0..=200 {
            let t = f64::from(i) / 200.0;
            let (p, r) = (
                c.eval(t, Side::Left).unwrap(),
                m.eval(t, Side::Left).unwrap(),
            );
            let gap2 = det::powi(p.x - r.x, 2) + det::powi(p.y - r.y, 2) + det::powi(p.z - r.z, 2);
            assert!(gap2 <= d * d, "at {t}: {gap2} past {d}²");
        }
    }

    #[test]
    fn curves_of_other_degrees_and_knots_are_compared_on_common_pieces() {
        // a line from 0 to 5 along x at speed 5, as a polyline of six points (knots at
        // fifths) and as one segment, and that segment raised to a cubic
        let polyline = spline(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0].map(|x| [x, 0.0, 0.0]), 1);
        let line = spline(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]], 1);
        let d = certified_distance(&polyline, &line).unwrap();
        assert!(d < 1e-12, "{d}");
        let cubic = line.elevate_degree(2).unwrap();
        let d = certified_distance(&polyline, &cubic).unwrap();
        assert!(d < 1e-12, "{d}");
        // moved off the line by 2 in y at its middle: at least the gap there
        let bent = spline(&[[0.0, 0.0, 0.0], [2.5, 4.0, 0.0], [5.0, 0.0, 0.0]], 2);
        let d = certified_distance(&polyline, &bent).unwrap();
        assert!(d >= 2.0, "{d}");
    }

    #[test]
    fn a_periodic_curves_ends_are_read_through_the_general_basis() {
        // the periodic uniform cubic on a square's corners (polygon wrapped, knots unclamped)
        // starts and ends at (P0 + 4 P1 + P2) / 6; the NLib eval would answer P0 and P2
        let square = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        let pw = square
            .iter()
            .chain(&square[..3])
            .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)))
            .collect();
        let knots = crate::nurbs::knots::periodic_uniform(4, 3).unwrap();
        let closed = Curve::new(pw, 3, knots).unwrap();
        let start = Vec3::new(50.0 / 6.0, 10.0 / 6.0, 0.0);
        let d = interpolation_bound(&closed, &[0.0, 1.0], &[start, start]).unwrap();
        assert!(d < 1e-12, "{d}");
    }

    #[test]
    fn an_interpolants_bound_holds_its_misses_and_counts_them() {
        let c = spline(&WAVE, 3);
        let params = [0.0, 0.25, 0.5, 1.0];
        let on: Vec<Vec3> = params
            .iter()
            .map(|&u| c.eval(u, Side::Left).unwrap())
            .collect();
        let d = interpolation_bound(&c, &params, &on).unwrap();
        assert!(d < 1e-12, "{d}");
        let mut off = on.clone();
        off[2].z += 0.5;
        let d = interpolation_bound(&c, &params, &off).unwrap();
        assert!((0.5..0.5 + 1e-12).contains(&d), "{d}");
        assert!(interpolation_bound(&c, &params[..3], &on).is_err());
    }

    #[test]
    fn numbers_not_finite_are_refused_not_dropped() {
        let c = spline(&WAVE, 3);
        let params = [0.0, 0.5, 1.0];
        let mut on: Vec<Vec3> = params
            .iter()
            .map(|&u| c.eval(u, Side::Left).unwrap())
            .collect();
        assert!(matches!(
            interpolation_bound(&c, &[0.0, f64::NAN, 1.0], &on),
            Err(SolidError::InvalidInput { .. })
        ));
        on[1].y = f64::NAN;
        assert!(matches!(
            interpolation_bound(&c, &params, &on),
            Err(SolidError::InvalidInput { .. })
        ));
        let mut bad = WAVE;
        bad[2][0] = f64::NAN;
        let nan = spline(&bad, 3);
        assert!(matches!(
            certified_distance(&c, &nan),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            interpolation_bound(&nan, &params, &on[..]),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// Finite curves too far apart for the bound: each difference of control points is
    /// finite, its length is not.
    #[test]
    fn curves_too_far_apart_for_the_bound_overflow_by_name() {
        use crate::error::query::QueryFailure;
        let a = spline(&[[8e307, 8e307, 0.0], [8e307, 8e307, 1.0]], 1);
        let b = spline(&[[-8e307, -8e307, 0.0], [-8e307, -8e307, 1.0]], 1);
        for e in [
            certified_distance(&a, &b).unwrap_err(),
            certified_hausdorff(&a, [0.0, 1.0], &b, [0.0, 1.0]).unwrap_err(),
        ] {
            assert_eq!(
                e.query_failure(),
                Some(&QueryFailure::BoundOverflows),
                "{e}"
            );
            assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
            assert!(!e.is_defect());
        }
    }

    #[test]
    fn an_extreme_degree_is_refused_not_overflowed() {
        let c = spline(&WAVE, 3);
        let pw = WAVE
            .iter()
            .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)))
            .collect();
        let wild = Curve::new(pw, usize::MAX, clamped_uniform(6, 3).unwrap()).unwrap();
        assert!(matches!(
            certified_distance(&c, &wild),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            certified_distance(&wild, &c),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            interpolation_bound(&wild, &[0.0], &[Vec3::new(0.0, 0.0, 0.0)]),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn a_gap_near_the_bottom_of_the_floating_range_is_not_lost_to_underflow() {
        // a line of length 1e-200 and points 1e-200 off it: squaring 1e-200 underflows to 0
        let line = spline(&[[0.0, 0.0, 0.0], [1e-200, 0.0, 0.0]], 1);
        let off = Vec3::new(0.0, 1e-200, 0.0);
        let d = interpolation_bound(&line, &[0.0], &[off]).unwrap();
        assert!(d >= 1e-200, "{d}");
        let beside = spline(&[[0.0, 1e-200, 0.0], [1e-200, 1e-200, 0.0]], 1);
        let d = certified_distance(&line, &beside).unwrap();
        assert!(d >= 1e-200, "{d}");
        assert!(d <= 1.0001e-200, "{d}");
    }

    #[test]
    fn the_bound_follows_the_curves_size_not_their_place() {
        // the wave a thousand kilometres along x, against itself and its refinement: the
        // rounding counted is the wave's, not 1e9's
        let far: Vec<[f64; 3]> = WAVE.iter().map(|&[x, y, z]| [x + 1e9, y, z]).collect();
        let c = spline(&far, 3);
        let d = certified_distance(&c, &c).unwrap();
        assert!(d < 1e-9, "{d}");
        let higher = c.elevate_degree(1).unwrap();
        let d = certified_distance(&c, &higher).unwrap();
        // the raise itself rounds at 1e9 (u 1e9 is about 1e-7): the bound holds that, no more
        assert!(d < 1e-5, "{d}");
    }

    /// The proof's path, sampled: with the arguments in either order, each curve's point at
    /// `t` is within the bound of the other curve's point at `t` held to the other's interval.
    /// Returns the larger of the two bounds.
    fn held_both_ways(a: &Curve, ia: [f64; 2], b: &Curve, ib: [f64; 2]) -> f64 {
        let bounds = [
            certified_hausdorff(a, ia, b, ib).unwrap(),
            certified_hausdorff(b, ib, a, ia).unwrap(),
        ];
        for d in bounds {
            for (x, ix, y, iy) in [(a, ia, b, ib), (b, ib, a, ia)] {
                for i in 0..=400 {
                    let t = ix[0] + (ix[1] - ix[0]) * f64::from(i) / 400.0;
                    let p = x.eval(t, Side::Left).unwrap();
                    let r = y.eval(t.clamp(iy[0], iy[1]), Side::Left).unwrap();
                    assert!(p.distance(r) <= d, "at {t}: {} past {d}", p.distance(r));
                }
            }
        }
        bounds[0].max(bounds[1])
    }

    /// Over intervals that differ, a piece past the common interval is bounded from the
    /// curve's point at the common end, at either end and for either argument. The wave
    /// against itself on a domain ending a few bits short is within rounding; over halves of
    /// its domain against the whole, the bound holds every sampled point and is at least the
    /// far end's distance. A curve that runs off and comes back near the common end is
    /// bounded by how far it runs, not by its end. A quadratic against its cubic elevation
    /// compares raised pieces. Intervals that do not overlap, are reversed or not finite, or
    /// reach past the domain, are refused.
    #[test]
    fn intervals_that_differ_are_bounded_through_the_common_ends() {
        let c = spline(&WAVE, 3);
        let mut knots = c.knots().to_vec();
        let short = 1.0 - 4.0 * f64::EPSILON;
        for k in knots.iter_mut().filter(|k| **k == 1.0) {
            *k = short;
        }
        let rounded = Curve::new(c.cpts().to_vec(), 3, knots).unwrap();
        let d = held_both_ways(&c, [0.0, 1.0], &rounded, [0.0, short]);
        assert!(d < 1e-12, "{d}");
        let at = |t: f64| c.eval(t, Side::Left).unwrap();
        for (part, far, common) in [([0.0, 0.5], 1.0, 0.5), ([0.5, 1.0], 0.0, 0.5)] {
            let d = held_both_ways(&c, [0.0, 1.0], &c, part);
            assert!(d >= at(far).distance(at(common)), "{d}");
        }
        // a polyline through its points at quarters: past the middle out to x = 6 and back to
        // 0.1, its far end 0.1 from its middle
        let back = spline(
            &[
                [-2.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
                [0.1, 0.0, 0.0],
            ],
            1,
        );
        let ends = back
            .eval(1.0, Side::Left)
            .unwrap()
            .distance(back.eval(0.5, Side::Left).unwrap());
        let d = held_both_ways(&back, [0.0, 1.0], &back, [0.0, 0.5]);
        assert!(d > 2.0 * ends, "{d} against the ends' {ends}");
        let quadratic = spline(&WAVE, 2);
        let cubic = quadratic.elevate_degree(1).unwrap();
        let d = held_both_ways(&quadratic, [0.0, 1.0], &cubic, [0.0, 1.0]);
        assert!(d < 1e-12, "{d}");
        held_both_ways(&quadratic, [0.0, 1.0], &cubic, [0.25, 0.75]);
        for (ia, ib) in [
            ([0.0, 0.5], [0.5, 1.0]),
            ([0.0, 1.0], [0.5, 1.5]),
            ([0.6, 0.4], [0.0, 1.0]),
            ([0.0, f64::NAN], [0.0, 1.0]),
        ] {
            assert!(matches!(
                certified_hausdorff(&c, ia, &c, ib),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }

    /// The bound asks its poll at least once for each Bezier piece of each curve, and an error of
    /// the poll, at whichever of them it comes, ends it with that error; left alone, the bound is
    /// `certified_hausdorff`'s to the bit. The curves have three spans each, their inner knots
    /// 1/3 and 2/3 and one of them also cut at 1/2, so eight pieces in all, and the lower degree
    /// is raised.
    #[test]
    fn a_stop_during_the_hausdorff_bound_is_its_error() {
        use std::cell::Cell;
        let a = spline(&WAVE, 3);
        let b = a.elevate_degree(1).unwrap().insert_knot(0.5, 1).unwrap();
        let whole = [0.0, 1.0];
        let run = |stop: usize| {
            let asked = Cell::new(0_usize);
            let bound = certified_hausdorff_with_poll(&a, whole, &b, whole, || {
                asked.set(asked.get() + 1);
                if asked.get() == stop {
                    return Err(SolidError::Cancelled { operation: "test" });
                }
                Ok(())
            });
            (bound, asked.get())
        };
        let (bound, asked) = run(usize::MAX);
        let plain = certified_hausdorff(&a, whole, &b, whole).unwrap();
        assert_eq!(bound.unwrap().to_bits(), plain.to_bits());
        assert!(asked >= 8, "{asked}");
        for stop in 1..=asked {
            let (stopped, last) = run(stop);
            assert!(
                matches!(stopped, Err(SolidError::Cancelled { operation: "test" })),
                "{stop}: {stopped:?}"
            );
            assert_eq!(last, stop);
        }
    }

    #[test]
    fn rational_or_other_domains_are_refused() {
        let c = spline(&WAVE, 3);
        let mut other = c.clone();
        other
            .reparam_to_interval(crate::nurbs::geom::Interval { ul: 0.0, ur: 2.0 })
            .unwrap();
        assert!(matches!(
            certified_distance(&c, &other),
            Err(SolidError::InvalidInput { .. })
        ));
        let mut rational = c.clone();
        rational.non_rat_to_rat();
        assert!(matches!(
            certified_distance(&c, &rational),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// A line in two pieces that do not meet, x 0 to 4 and 6 to 10, joined at a knot of
    /// multiplicity above the degree: its outer ends are the segment's and every control point
    /// lies on it, but the segment's middle (5, 0, 0) is 1 from the curve. Both bounds that
    /// compare only the outer ends of the pieces refuse it; a 2D rational curve is refused
    /// before its weights are divided out, which would hide the 2D marker.
    #[test]
    fn a_curve_in_pieces_that_do_not_meet_or_a_2d_rational_one_is_refused() {
        let pw = [0.0, 4.0, 6.0, 10.0]
            .iter()
            .map(|&x| CPoint::from_point(Vec3::new(x, 0.0, 0.0)))
            .collect();
        let broken = Curve::new(pw, 1, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0]).unwrap();
        let seg = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        let e = certified_segment_hausdorff(seg, 0.0, &broken, [0.0, 1.0]).unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e}");
        let line = spline(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], 1);
        let e = certified_chain_hausdorff(&line, [0.0, 1.0], &broken, [0.0, 1.0]).unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e}");
        // the same line in one piece is within rounding of the segment
        let whole = spline(&[[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [10.0, 0.0, 0.0]], 1);
        let d = certified_segment_hausdorff(seg, 0.0, &whole, [0.0, 1.0]).unwrap();
        assert!(d < 1e-12, "{d}");
        let flat = WAVE
            .iter()
            .map(|&[x, y, _]| CPoint::new(2.0 * x, 2.0 * y, NOZ, 2.0))
            .collect();
        let flat = Curve::new(flat, 3, clamped_uniform(6, 3).unwrap()).unwrap();
        let e = unweighted(&flat).unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e}");
    }

    /// `WAVE` with the weights `w`, each point `(w x, w y, w z, w)`.
    fn weighted(w: [f64; 6]) -> Curve {
        let pw = WAVE
            .iter()
            .zip(w)
            .map(|(&[x, y, z], w)| CPoint::new(w * x, w * y, w * z, w))
            .collect();
        Curve::new(pw, 3, clamped_uniform(6, 3).unwrap()).unwrap()
    }

    /// A rational curve is within `unweighted`'s bound of its non-rational twin at every
    /// parameter, whether its weights are a hair off equal (a STEP straight edge written as a
    /// rational spline) or far apart; a non-rational curve is its own twin at no distance,
    /// and a weight not positive has no twin.
    #[test]
    fn a_rational_curve_is_within_its_bound_of_its_unweighted_twin() {
        let c = spline(&WAVE, 3);
        let (same, d) = unweighted(&c).unwrap();
        assert_eq!((same, d), (c, 0.0));
        let hair = 1.0 - 3e-11;
        for w in [
            [1.0, hair, hair, 1.0, hair, 1.0],
            [1.0, 1.3, 0.7, 2.0, 1.0, 0.9],
        ] {
            let r = weighted(w);
            let (plain, d) = unweighted(&r).unwrap();
            assert!(plain.cpts().iter().all(|p| p.w == NOW));
            let mut largest = 0.0_f64;
            for i in 0..=400 {
                let t = f64::from(i) / 400.0;
                let (p, q) = (
                    r.eval(t, Side::Left).unwrap(),
                    plain.eval(t, Side::Left).unwrap(),
                );
                let gap = p.distance(q);
                assert!(gap <= d, "at {t}: {gap} > {d}");
                largest = largest.max(gap);
            }
            // a hair's spread of the weights gives a hair's bound
            assert!(w[1] != hair || d < 1e-9, "{d} for a largest gap {largest}");
        }
        assert!(d_of(&weighted([1.0, 1.0, 0.0, 1.0, 1.0, 1.0])).is_err());
        assert!(d_of(&weighted([1.0, 1.0, -1.0, 1.0, 1.0, 1.0])).is_err());
    }

    /// Two edges along one curve written over unrelated parameter ranges, one lifted by `h`
    /// off the other's plane (their Hausdorff distance is `h`): the pairing of equal parameters
    /// has no bound for them, the chain's is `h` and a little bend, either way round and with
    /// one reversed. An edge running along half the other is as far as the other's far end;
    /// numbers not finite and intervals outside the domain are refused.
    #[test]
    fn edges_along_one_curve_over_unrelated_ranges_are_bounded_by_their_gap() {
        let h = 1e-4;
        let bow = [
            [0.0, 0.0, 0.0],
            [1.0, 0.3, 0.0],
            [2.0, 0.3, 0.0],
            [3.0, 0.0, 0.0],
        ];
        let a = spline(&bow, 3);
        let over = |points: &[[f64; 3]], lo: f64, hi: f64| {
            let pw = points
                .iter()
                .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z + h)))
                .collect();
            let knots = [lo, lo, lo, lo, hi, hi, hi, hi].to_vec();
            Curve::new(pw, 3, knots).unwrap()
        };
        let b = over(&bow, 2.656, 2.957);
        let mut back = bow;
        back.reverse();
        let r = over(&back, 2.656, 2.957);
        let (ia, ib) = ([0.0, 1.0], [2.656, 2.957]);
        assert!(certified_hausdorff(&a, ia, &b, ib).is_err());
        for (x, ix, y, iy) in [
            (&a, ia, &b, ib),
            (&b, ib, &a, ia),
            (&a, ia, &r, ib),
            (&r, ib, &a, ia),
        ] {
            let d = certified_chain_hausdorff(x, ix, y, iy).unwrap();
            assert!((h..=1.05 * h).contains(&d), "{d}");
        }
        // `b` over its first half ends at (1.5, 0.225, h): `a`'s end is 1.5 and more from it,
        // so a bound, if any (`a`'s far points project past `b`'s end: none), is no less
        let half = certified_chain_hausdorff(&a, ia, &b, [2.656, 2.8065]);
        assert!(half.as_ref().map_or(true, |&d| d >= 1.5), "{half:?}");
        for bad in [[f64::NAN, 1.0], [0.0, 2.0], [0.5, 0.5], [1.0, 0.0]] {
            assert!(certified_chain_hausdorff(&a, bad, &b, ib).is_err());
        }
    }

    fn d_of(c: &Curve) -> Result<f64> {
        unweighted(c).map(|(_, d)| d)
    }

    /// The pairs of curves the tests above compare, and pairs of other degrees and knots on
    /// one domain.
    fn pairs() -> Vec<(Curve, Curve)> {
        let c = spline(&WAVE, 3);
        let mut moved = WAVE;
        moved[2][2] += 1.0;
        let far: Vec<[f64; 3]> = WAVE.iter().map(|&[x, y, z]| [x + 1e9, y, z]).collect();
        let far = spline(&far, 3);
        let polyline = spline(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0].map(|x| [x, 0.0, 0.0]), 1);
        let line = spline(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]], 1);
        let bent = spline(&[[0.0, 0.0, 0.0], [2.5, 4.0, 0.0], [5.0, 0.0, 0.0]], 2);
        let tiny = spline(&[[0.0, 0.0, 0.0], [1e-200, 0.0, 0.0]], 1);
        let beside = spline(&[[0.0, 1e-200, 0.0], [1e-200, 1e-200, 0.0]], 1);
        let quadratic = spline(&WAVE, 2);
        // the wave's points on knots that are not the uniform ones
        let uneven = Curve::new(
            c.cpts().to_vec(),
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.1, 0.75, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let more = c.insert_knot(0.3, 2).unwrap();
        let higher = c.elevate_degree(2).unwrap();
        vec![
            (c.clone(), c.clone()),
            (c.clone(), more.clone()),
            (more, c.clone()),
            (c.clone(), higher.clone()),
            (higher, c.clone()),
            (c.clone(), spline(&moved, 3)),
            (polyline.clone(), line.clone()),
            (polyline.clone(), line.elevate_degree(2).unwrap()),
            (polyline.clone(), bent.clone()),
            (bent, polyline),
            (far.clone(), far.elevate_degree(1).unwrap()),
            (tiny, beside),
            (quadratic.clone(), quadratic.elevate_degree(1).unwrap()),
            (c.clone(), quadratic.clone()),
            (quadratic, uneven.clone()),
            (c, uneven.clone()),
            (spline(&WAVE[..4], 1), uneven),
        ]
    }

    /// The whole curves' bound formed as it was formed before the spans: one largest
    /// difference over every pair of pieces, then one bound from it.
    fn bound_of_the_largest_gap(a: &Curve, b: &Curve) -> f64 {
        let (a, b) = in_own_frame(a, b, OP).unwrap();
        let q = a.degree().max(b.degree());
        let size = largest_coordinate(&a).max(largest_coordinate(&b));
        let moved = gamma(2) * size;
        let (pa, ea) = pieces(&a, &b, &[], q, size, OP, || Ok(())).unwrap();
        let (pb, eb) = pieces(&b, &a, &[], q, size, OP, || Ok(())).unwrap();
        let (ea, eb) = (ea + moved, eb + moved);
        let mut largest = 0.0_f64;
        for (x, y) in pa.iter().zip(&pb) {
            for (p, r) in x.cpts().iter().zip(y.cpts()) {
                largest = largest.max(norm_up(p.x - r.x, p.y - r.y, p.z - r.z).unwrap());
            }
        }
        (largest + 2.0 * (ea + eb)) * (1.0 + gamma(2))
    }

    /// The largest span bound is the whole curves' bound to the bit, by both routes: the one
    /// `certified_distance` takes now, and the largest difference first, as it was formed
    /// before. Rounding is monotone, so the span of the largest difference has the largest
    /// bound, and it is formed by the same operations on the same numbers.
    #[test]
    fn the_largest_span_bound_is_the_certified_distance_bit_for_bit() {
        for (a, b) in pairs() {
            let whole = certified_distance(&a, &b).unwrap();
            let spans = certified_distance_by_span(&a, &b).unwrap();
            let largest = spans
                .iter()
                .map(|s| s.bound)
                .fold(f64::NEG_INFINITY, f64::max);
            assert_eq!(
                largest.to_bits(),
                whole.to_bits(),
                "{largest} against {whole}"
            );
            let before = bound_of_the_largest_gap(&a, &b);
            assert_eq!(
                whole.to_bits(),
                before.to_bits(),
                "{whole} against {before}"
            );
        }
    }

    /// The spans are the spans of the union of the two curves' breakpoints, in order, each
    /// once: they start at the domain's start, end at its end and chain without a gap.
    #[test]
    fn the_spans_are_the_union_of_the_breakpoints_in_order() {
        for (a, b) in pairs() {
            let spans = certified_distance_by_span(&a, &b).unwrap();
            let mut breaks: Vec<f64> = a.knots().iter().chain(b.knots()).copied().collect();
            breaks.sort_by(f64::total_cmp);
            breaks.dedup();
            assert_eq!(spans.len(), breaks.len() - 1);
            for (s, w) in spans.iter().zip(breaks.windows(2)) {
                assert_eq!((s.from, s.to), (w[0], w[1]));
            }
            assert_eq!(spans[0].from, a.knots()[0]);
            assert_eq!(spans[spans.len() - 1].to, a.knots()[a.knots().len() - 1]);
            for w in spans.windows(2) {
                assert_eq!(w[0].to, w[1].from);
                assert!(w[0].from < w[0].to);
            }
        }
    }

    /// `|a(t) - b(t)|` as computed at `t` (each point by the general basis, as
    /// `interpolation_bound` evaluates), and what the two evaluations and the distance may
    /// round past the curves' own difference: each coordinate of a point carries
    /// `γ_(12 q + 4)` of the nets' largest coordinate `M` (module docs), so each point moves by
    /// at most twice that and the two by four times.
    fn sampled_gap(a: &Curve, b: &Curve, t: f64) -> (f64, f64) {
        let pa = a.derivs(t, Side::Left, 0).unwrap()[0];
        let pb = b.derivs(t, Side::Left, 0).unwrap()[0];
        let q = a.degree().max(b.degree());
        let size = largest_coordinate(a).max(largest_coordinate(b));
        (pa.distance(pb), 4.0 * gamma(12 * q + 4) * size)
    }

    /// Whether a sampled gap is within a bound: the computed distance (squares, a sum and a
    /// root) rounds by `γ_4` and the sum and product here by two more roundings, so the bound
    /// plus the evaluations' slack, grown by `γ_8`, holds it.
    fn held(gap: f64, slack: f64, bound: f64) -> bool {
        gap <= (bound + slack) * (1.0 + gamma(8))
    }

    #[test]
    fn each_span_bound_holds_the_gaps_sampled_in_its_span() {
        for (a, b) in pairs() {
            for s in certified_distance_by_span(&a, &b).unwrap() {
                for i in 0..=16 {
                    // held inside the span: the sum may round past its end
                    let t = (s.from + (s.to - s.from) * f64::from(i) / 16.0).clamp(s.from, s.to);
                    let (gap, slack) = sampled_gap(&a, &b, t);
                    assert!(
                        held(gap, slack, s.bound),
                        "at {t} in [{}, {}]: {gap} past {}",
                        s.from,
                        s.to,
                        s.bound
                    );
                }
            }
        }
    }

    /// The pair of `a_gap_near_the_bottom_of_the_floating_range_is_not_lost_to_underflow`,
    /// span by span: the curves are 1e-200 apart at every parameter. The square of that
    /// underflows, so a distance sampled with squares reads 0 and holds under any bound; the
    /// span's bound itself still has to enclose the gap, and not by much.
    #[test]
    fn a_span_bound_near_the_bottom_of_the_floating_range_is_not_lost_to_underflow() {
        let tiny = spline(&[[0.0, 0.0, 0.0], [1e-200, 0.0, 0.0]], 1);
        let beside = spline(&[[0.0, 1e-200, 0.0], [1e-200, 1e-200, 0.0]], 1);
        let spans = certified_distance_by_span(&tiny, &beside).unwrap();
        assert_eq!(spans.len(), 1);
        assert!(spans[0].bound >= 1e-200, "{}", spans[0].bound);
        assert!(spans[0].bound <= 1.0001e-200, "{}", spans[0].bound);
    }

    /// No bound is below the floor of the first curve, for the whole curves and for every
    /// span. A curve of one span against itself has the floor as its bound, to the bit: no
    /// knot is inserted, nothing is raised and no control point differs, so the bound is the
    /// rounding terms alone, formed as the floor forms them. The floor follows the curve's
    /// size in its own frame, not its place.
    #[test]
    fn no_bound_is_below_the_floor_of_the_first_curve() {
        for (a, b) in pairs() {
            let floor = certified_distance_floor(&a).unwrap();
            assert!(floor >= 0.0 && floor.is_finite(), "{floor}");
            for s in certified_distance_by_span(&a, &b).unwrap() {
                assert!(s.bound >= floor, "{} below the floor {floor}", s.bound);
            }
            assert!(certified_distance(&a, &b).unwrap() >= floor);
        }
        let line = spline(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]], 1);
        let cubic = spline(&WAVE[..4], 3);
        for c in [&line, &cubic] {
            assert_eq!(
                certified_distance(c, c).unwrap().to_bits(),
                certified_distance_floor(c).unwrap().to_bits()
            );
        }
        let far: Vec<[f64; 3]> = WAVE[..4].iter().map(|&[x, y, z]| [x + 1e9, y, z]).collect();
        let far = spline(&far, 3);
        let (here, there) = (
            certified_distance_floor(&cubic).unwrap(),
            certified_distance_floor(&far).unwrap(),
        );
        assert!(there <= here * 1.0001, "{there} against {here}");
        // what the bound refuses, the floor refuses under its own name
        let mut rational = cubic.clone();
        rational.non_rat_to_rat();
        let e = certified_distance_floor(&rational).unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e}");
        assert_eq!(e.operation(), OP_FLOOR);
    }

    /// The wave against a copy with its last control point raised by 1 in z. That point's
    /// basis function is zero before its first knot (The NURBS Book, P2.1: `N_(i,p)` is zero
    /// outside `[u_i, u_(i+p+1))`), and the Bézier extraction forms each piece from the
    /// control points of its own span only, so the pieces before that knot are equal and
    /// their difference is 0. The largest coordinate of both nets in the first's frame is
    /// still the wave's (5, the last point's x), so the rounding terms are the wave's against
    /// itself: those spans' bound is `certified_distance` of the wave and itself, to the bit.
    /// The span inside the support holds the sampled gaps, and at its end, where both curves
    /// end on their last control points 1 apart, it holds 1.
    #[test]
    fn spans_outside_a_moved_control_points_support_are_at_rounding_level() {
        let c = spline(&WAVE, 3);
        let mut raised = WAVE;
        raised[5][2] += 1.0;
        let m = spline(&raised, 3);
        let alone = certified_distance(&c, &c).unwrap();
        let start = c.knots()[5];
        let spans = certified_distance_by_span(&c, &m).unwrap();
        let (outside, inside): (Vec<SpanDistance>, Vec<SpanDistance>) =
            spans.iter().partition(|s| s.to <= start);
        // six points of a cubic: interior knots 1/3 and 2/3, the support from 2/3 on
        assert_eq!(outside.len(), 2);
        assert_eq!(inside.len(), 1);
        for s in &outside {
            assert_eq!(
                s.bound.to_bits(),
                alone.to_bits(),
                "{} against {alone}",
                s.bound
            );
        }
        for s in &inside {
            assert!(s.bound > alone, "{} against {alone}", s.bound);
            for i in 0..=16 {
                let t = (s.from + (s.to - s.from) * f64::from(i) / 16.0).clamp(s.from, s.to);
                let (gap, slack) = sampled_gap(&c, &m, t);
                assert!(held(gap, slack, s.bound), "at {t}: {gap} past {}", s.bound);
            }
        }
        assert!(spans[spans.len() - 1].bound >= 1.0);
    }

    /// The refusals are `certified_distance`'s, in its order, under the new function's own
    /// name; `certified_distance` keeps its name.
    #[test]
    fn span_bounds_refuse_what_the_distance_refuses_under_their_own_name() {
        let c = spline(&WAVE, 3);
        let mut nan = WAVE;
        nan[2][0] = f64::NAN;
        let mut infinite = WAVE;
        infinite[3][1] = f64::INFINITY;
        let mut other = c.clone();
        other
            .reparam_to_interval(crate::nurbs::geom::Interval { ul: 0.0, ur: 2.0 })
            .unwrap();
        let mut rational = c.clone();
        rational.non_rat_to_rat();
        let flat_points = WAVE
            .iter()
            .map(|&[x, y, _]| CPoint::new(x, y, NOZ, NOW))
            .collect();
        let flat = Curve::new(flat_points, 3, c.knots().to_vec()).unwrap();
        let square = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        let pw = square
            .iter()
            .chain(&square[..3])
            .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)))
            .collect();
        let periodic = crate::nurbs::knots::periodic_uniform(4, 3).unwrap();
        let closed = Curve::new(pw, 3, periodic).unwrap();
        let wild = Curve::new(c.cpts().to_vec(), usize::MAX, c.knots().to_vec()).unwrap();
        for bad in [
            spline(&nan, 3),
            spline(&infinite, 3),
            other,
            rational,
            flat,
            closed,
            wild,
        ] {
            for (x, y) in [(&c, &bad), (&bad, &c)] {
                let e = certified_distance_by_span(x, y).unwrap_err();
                assert!(matches!(e, SolidError::InvalidInput { .. }), "{e}");
                assert_eq!(e.operation(), OP_BY_SPAN);
                let e = certified_distance(x, y).unwrap_err();
                assert!(matches!(e, SolidError::InvalidInput { .. }), "{e}");
                assert_eq!(e.operation(), OP);
            }
        }
        // too far apart: each difference finite, its length not
        let a = spline(&[[8e307, 8e307, 0.0], [8e307, 8e307, 1.0]], 1);
        let b = spline(&[[-8e307, -8e307, 0.0], [-8e307, -8e307, 1.0]], 1);
        let e = certified_distance_by_span(&a, &b).unwrap_err();
        assert_eq!(
            e.query_failure(),
            Some(&QueryFailure::BoundOverflows),
            "{e}"
        );
        assert_eq!(e.operation(), OP_BY_SPAN);
        let e = certified_distance(&a, &b).unwrap_err();
        assert_eq!(
            e.query_failure(),
            Some(&QueryFailure::BoundOverflows),
            "{e}"
        );
        assert_eq!(e.operation(), OP);
    }

    /// Hostile numbers give an answer or an error, never a panic; an answer's spans chain and
    /// its bounds are finite and not negative.
    #[test]
    fn hostile_numbers_never_panic_the_span_bounds() {
        let big = f64::MAX;
        let tiny = f64::from_bits(1);
        let nets: [[[f64; 3]; 2]; 6] = [
            [[big, big, big], [-big, -big, -big]],
            [[big, 0.0, 0.0], [big, 0.0, 0.0]],
            [[tiny, -tiny, 0.0], [0.0, tiny, tiny]],
            [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
            [[1e300, -1e300, 1e300], [-1e-300, 1e-300, 0.0]],
            [[f64::NEG_INFINITY, 0.0, 0.0], [0.0, f64::NAN, 0.0]],
        ];
        let curves: Vec<Curve> = nets.iter().map(|n| spline(n, 1)).collect();
        let knots = [
            vec![0.0, 0.0, 1.0, 1.0],
            vec![big, big, big, big],
            vec![-big, -big, big, big],
            vec![1.0, 1.0, 0.0, 0.0],
            vec![0.0, 0.0, tiny, tiny],
            vec![0.0, 0.0],
            vec![f64::NAN, f64::NAN, 1.0, 1.0],
        ];
        let line = spline(&[[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]], 1);
        let mut all = curves;
        for k in knots {
            all.push(Curve::new(line.cpts().to_vec(), 1, k).unwrap());
        }
        for x in &all {
            for y in &all {
                let Ok(spans) = certified_distance_by_span(x, y) else {
                    continue;
                };
                for s in &spans {
                    assert!(s.bound.is_finite() && s.bound >= 0.0, "{}", s.bound);
                }
                for w in spans.windows(2) {
                    assert_eq!(w[0].to, w[1].from);
                }
            }
        }
    }

    /// The clamped curve on `[0, w]` with the interior knots `w` times `inner`.
    fn on_length(w: f64, inner: &[f64], points: &[[f64; 3]], degree: usize) -> Curve {
        let mut knots = vec![0.0; degree + 1];
        knots.extend(inner.iter().map(|k| w * k));
        knots.extend(vec![w; degree + 1]);
        let pw = points
            .iter()
            .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)))
            .collect();
        Curve::new(pw, degree, knots).unwrap()
    }

    /// Dyadic knots times 49 are exact, and 1/49 is not: the mapped knots round. The bound holds
    /// the gap between the mapped curve and the curve on the dyadic knots themselves, sampled at
    /// the knots and between them (but for the evaluation's own rounding), for a pair of knots
    /// `2^-30` apart. Degree 1, by hand: a leg from (2, 0) to (3, 1) runs between the two, and
    /// the knot 24.5 becomes `1/2 - 2^-54`, so at 1/2 the mapped curve is `2^-54 / 2^-30 = 2^-24`
    /// of that leg's √2 along it (8.4e-8) where the exact one has not begun it. The bound counts
    /// `γ_4 / 2^-30 = 2^-21` of it (6.7e-7).
    #[test]
    fn the_rounding_of_mapped_knots_is_bounded() {
        let near = 0.5 + det::powi(2.0_f64, -30);
        for degree in 1..=5_usize {
            let inner = [0.25, 0.5, near, 0.75];
            let points: Vec<[f64; 3]> = (0_u32..)
                .take(degree + 5)
                .map(|i| [f64::from(i), f64::from(i % 2), 0.0])
                .collect();
            let exact = on_length(1.0, &inner, &points, degree);
            let long = on_length(49.0, &inner, &points, degree);
            let (unit, bound) = onto_unit_interval(&long, 0.0).unwrap().unwrap();
            assert_eq!(unit.cpts(), exact.cpts());
            assert_ne!(unit.knots(), exact.knots(), "a rounding to bound");
            let mut largest = 0.0_f64;
            for t in (0..=64)
                .map(|i| f64::from(i) / 64.0)
                .chain([near, (0.5 + near) / 2.0])
            {
                let (p, q) = (
                    unit.eval(t, Side::Left).unwrap(),
                    exact.eval(t, Side::Left).unwrap(),
                );
                largest = largest.max(p.distance(q));
            }
            assert!(
                largest <= bound + 1e-13,
                "degree {degree}: {largest} past {bound}"
            );
            if degree == 1 {
                assert!(
                    largest > 8e-8 && largest <= bound && bound < 7e-7,
                    "{largest} {bound}"
                );
            }
            // what the curve was within is added to
            let (_, more) = onto_unit_interval(&long, 1.0).unwrap().unwrap();
            assert!(more >= 1.0 + bound, "{more}");
        }
    }

    /// Nothing is added where nothing rounds: a curve on `[0, 1]` and one of a single span.
    /// A knot that `[0, 1]` cannot keep apart from the end, and a domain whose length has no
    /// reciprocal, give no curve; what [`certified_distance`] refuses is refused.
    #[test]
    fn a_mapping_that_does_not_round_adds_nothing_and_one_that_loses_a_span_is_none() {
        let within = 0.125;
        let on_unit = spline(&WAVE, 3);
        assert_eq!(
            onto_unit_interval(&on_unit, within).unwrap(),
            Some((on_unit.clone(), within))
        );
        let one_span = on_length(49.0, &[], &WAVE[..4], 3);
        let (unit, bound) = onto_unit_interval(&one_span, within).unwrap().unwrap();
        assert_eq!((unit.knots().last(), bound), (Some(&1.0), within));
        let pw = |n: usize| -> Vec<CPoint> {
            WAVE[..n]
                .iter()
                .map(|&[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)))
                .collect()
        };
        let last = 1.0 - f64::EPSILON / 2.0;
        let lost = Curve::new(pw(3), 1, vec![-1.0, -1.0, last, 1.0, 1.0]).unwrap();
        assert_eq!(onto_unit_interval(&lost, within).unwrap(), None);
        let far = f64::MAX;
        let endless = Curve::new(pw(3), 1, vec![-far, -far, 0.0, far, far]).unwrap();
        assert_eq!(onto_unit_interval(&endless, within).unwrap(), None);
        let unclamped = Curve::new(pw(3), 1, vec![0.0, 1.0, 2.0, 3.0, 4.0]).unwrap();
        assert!(onto_unit_interval(&unclamped, within).is_err());
        // What is no bound is refused, also where nothing would have been added to it.
        for no_bound in [f64::NAN, f64::INFINITY, -1e-9] {
            for c in [&on_unit, &one_span, &lost] {
                let refused = onto_unit_interval(c, no_bound);
                assert!(
                    matches!(refused, Err(SolidError::InvalidInput { .. })),
                    "{no_bound}: {refused:?}"
                );
            }
        }
    }
}
