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
//! | [`proved_farther_than`]        | none     |
//! | [`tried_farther_than`]         | none     |
//! | [`certified_rational_distance_by_span`] | none |
//! | [`interpolation_bound`]        | none     |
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
//! [`proved_farther_than`] proves the opposite of nearness, and without comparing the curves
//! at equal parameters: that some point of one curve is farther than a tolerance from every
//! point of the other, whatever the two parameterisations. The point is the curve's at a
//! parameter tried; the other curve's Bézier pieces are halved (de Casteljau at 1/2) until
//! the box of each piece's control points, which holds the piece (the convex hull property),
//! is farther than the tolerance from the point. Rounding: the point's coordinates carry the
//! evaluation's `γ_(12 p + 4)` of `M`; a piece's control points carry the refinement's error
//! (as above) and, each a convex combination of two with the weights 1/2 (exact products, one
//! sum) at each of the `p` levels of a halving, `γ_(p h)` of `M` after `h` halvings; a
//! coordinate error `e` moves a point by at most `2 e`; the distance to the box is one
//! subtraction a coordinate and a norm, which a factor `1 + γ_16` on the distance to pass
//! covers. Both curves are read in the first one's frame (moved by minus its first control
//! point, one rounding a coordinate, `γ_2` of `M` for each curve), so `M` is their size and
//! not their distance from the origin; a norm whose squares overflow is at least its
//! largest component, which then decides.
//! [`certified_rational_distance_by_span`] is the span bound for two rational curves, formed
//! from the bounds of their homogeneous points and of their weights (its docs).
//!
//! Deviations: none (no upstream counterpart). Non-rational 3D curves only, of degree 1 to
//! [`MAX_DEGREE`], but for [`certified_rational_distance_by_span`] (rational 3D curves with
//! positive weights); their knot vectors clamped, on one domain for [`certified_distance`],
//! [`certified_distance_by_span`] and [`certified_rational_distance_by_span`].

use crate::error::query::QueryFailure;
use crate::error::{Result, SolidError};
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::knots::{Side, MAX_DEGREE};
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};

const OP: &str = "nurbs::crv_deviation::certified_distance";
const OP_BY_SPAN: &str = "nurbs::crv_deviation::certified_distance_by_span";
const OP_FLOOR: &str = "nurbs::crv_deviation::certified_distance_floor";
const OP_HAUSDORFF: &str = "nurbs::crv_deviation::certified_hausdorff";
const OP_FIT: &str = "nurbs::crv_deviation::interpolation_bound";
const OP_FARTHER: &str = "nurbs::crv_deviation::proved_farther_than";

/// The halvings of one Bézier piece [`proved_farther_than`] makes before a point proves
/// nothing: a piece of a curve of size 1 is then 1e-9 long.
const FARTHER_HALVINGS: usize = 30;
/// The boxes [`proved_farther_than`] tests for one point before the point proves nothing.
const FARTHER_BOXES: usize = 4096;
/// The parameters tried in each span of the first curve's breakpoints, as fractions of the
/// span: inside it, where two curves that agree at the breakpoints are apart.
const FARTHER_FRACTIONS: [f64; 4] = [0.125, 0.375, 0.625, 0.875];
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
    let (pa, ea) = pieces(a, b, &[], q, size, op)?;
    let (pb, eb) = pieces(b, a, &[], q, size, op)?;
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
    let (pa, ea) = pieces(a, b, &ends, q, size, OP_HAUSDORFF)?;
    let (pb, eb) = pieces(b, a, &ends, q, size, OP_HAUSDORFF)?;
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

/// Whether some point of `a` over `ia` is proved farther than `tol` from every point of `b`
/// over `ib`, every rounding of proving it included (module docs): `a` over `ia` then does not
/// lie within `tol` of `b` over `ib`, however the two are parameterised. `false` proves
/// nothing: no point tried is that far, a point's search ran out of its halvings
/// ([`FARTHER_HALVINGS`]) or boxes ([`FARTHER_BOXES`]), or the curves are not ones the proof
/// reads (rational, 2D, not clamped, not finite, an interval not inside its curve's domain or
/// reversed, a tolerance not finite or negative).
///
/// The points tried are `a`'s at four parameters inside each span of its breakpoints within
/// `ia` (at 1/8, 3/8, 5/8 and 7/8 of the span): finitely many, each a proof on its own, so a curve that is
/// far only between them is not found, and the answer stays `false`.
///
/// # Errors
///
/// Those of the refinement, the extraction, the evaluation and the halving.
pub fn proved_farther_than(
    a: &Curve,
    ia: [f64; 2],
    b: &Curve,
    ib: [f64; 2],
    tol: f64,
) -> Result<bool> {
    if !farther_reads(a, ia, b, ib, tol) {
        return Ok(false);
    }
    // in the curves' own frame, as [`certified_hausdorff`] takes them: the rounding counted
    // follows their size, not their distance from the origin (a pair proved apart is proved
    // apart wherever it lies). A frame the coordinates overflow in proves nothing.
    let (a_local, b_local) = in_own_frame(a, b, OP_FARTHER)?;
    if !(finite(&a_local) && finite(&b_local)) {
        return Ok(false);
    }
    let (a, b) = (&a_local, &b_local);
    let size = largest_coordinate(a).max(largest_coordinate(b));
    let moved = gamma(2) * size;
    let p = b.degree();
    // `b`'s Bézier pieces over `ib` (cut at its ends), with their coordinates' error
    let (all, cut_err) = pieces(b, b, &ib, p, size, OP_FARTHER)?;
    let over: Vec<Vec<CPoint>> = all
        .iter()
        .filter(|x| {
            x.knots().first().is_some_and(|&k| ib[0] <= k)
                && x.knots().last().is_some_and(|&k| k <= ib[1])
        })
        .map(|x| x.cpts().to_vec())
        .collect();
    if over.is_empty() {
        return Ok(false);
    }
    let eval_err = gamma(a.degree().saturating_mul(12).saturating_add(4)) * size;
    let halved_err = gamma(p.saturating_mul(FARTHER_HALVINGS)) * size;
    let need = (tol + 2.0 * (eval_err + cut_err + halved_err + 2.0 * moved)) * (1.0 + gamma(16));
    for t in farther_parameters(a, ia) {
        let Some(&at) = a.derivs(t, Side::Left, 0)?.first() else {
            continue;
        };
        if farther_than_every_piece(Vec3::new(at.x, at.y, at.z), &over, p, need)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The parameters of the points of `a` over `ia` that [`proved_farther_than`] tries against
/// `b` over `ib` at `tol`, in its order: four inside each span of `a`'s breakpoints within
/// `ia`, at 1/8, 3/8, 5/8 and 7/8 of the span. None for a pair the proof does not read (as
/// there: a curve rational, 2D, not clamped or not finite, an interval not inside its curve's
/// domain or reversed, a tolerance not finite or negative). For a caller that reads the same
/// points without the proof: a distance measured at each says where the curves are seen apart,
/// and proves nothing.
#[must_use]
pub fn tried_farther_than(a: &Curve, ia: [f64; 2], b: &Curve, ib: [f64; 2], tol: f64) -> Vec<f64> {
    if farther_reads(a, ia, b, ib, tol) {
        farther_parameters(a, ia)
    } else {
        Vec::new()
    }
}

/// Whether [`proved_farther_than`] reads `a` over `ia` against `b` over `ib` at `tol`: both
/// curves ones [`check`] takes, each interval inside its curve's domain and not reversed, the
/// tolerance finite and not negative.
fn farther_reads(a: &Curve, ia: [f64; 2], b: &Curve, ib: [f64; 2], tol: f64) -> bool {
    let inside = |c: &Curve, [lo, hi]: [f64; 2]| {
        lo.is_finite()
            && hi.is_finite()
            && lo < hi
            && c.knots().first().is_some_and(|&k| k <= lo)
            && c.knots().last().is_some_and(|&k| hi <= k)
    };
    check(a, OP_FARTHER).is_ok()
        && check(b, OP_FARTHER).is_ok()
        && inside(a, ia)
        && inside(b, ib)
        && tol.is_finite()
        && tol >= 0.0
}

/// The parameters [`proved_farther_than`] tries on `a` over `ia`: [`FARTHER_FRACTIONS`] of
/// each span of `a`'s breakpoints within `ia`, its ends included, in order.
fn farther_parameters(a: &Curve, ia: [f64; 2]) -> Vec<f64> {
    let mut breaks: Vec<f64> = std::iter::once(ia[0])
        .chain(
            a.knots()
                .iter()
                .copied()
                .filter(|&u| u > ia[0] && u < ia[1]),
        )
        .chain(std::iter::once(ia[1]))
        .collect();
    breaks.dedup();
    let mut tried = Vec::new();
    for span in breaks.windows(2) {
        let (Some(&lo), Some(&hi)) = (span.first(), span.get(1)) else {
            continue;
        };
        tried.extend(FARTHER_FRACTIONS.map(|f| lo + f * (hi - lo)));
    }
    tried
}

/// Whether the point `at` is farther than `need` from the box of the control points of every
/// one of the Bézier `pieces` of degree `p`, each halved until its box is that far (its
/// halves' boxes hold the halves): `false` once a piece is not that far after
/// [`FARTHER_HALVINGS`] halvings or [`FARTHER_BOXES`] boxes were tested. The distances are as
/// computed; the caller's `need` carries their rounding.
fn farther_than_every_piece(at: Vec3, pieces: &[Vec<CPoint>], p: usize, need: f64) -> Result<bool> {
    let mut stack: Vec<(Vec<CPoint>, usize)> = pieces.iter().map(|x| (x.clone(), 0)).collect();
    let mut boxes = 0_usize;
    while let Some((piece, halvings)) = stack.pop() {
        boxes = boxes.saturating_add(1);
        if boxes > FARTHER_BOXES {
            return Ok(false);
        }
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for c in &piece {
            for ((lo, hi), x) in low.iter_mut().zip(high.iter_mut()).zip([c.x, c.y, c.z]) {
                *lo = lo.min(x);
                *hi = hi.max(x);
            }
        }
        // the distance from `at` to the box: a coordinate inside its range adds nothing
        let mut off = [0.0_f64; 3];
        for (((d, lo), hi), x) in off.iter_mut().zip(low).zip(high).zip([at.x, at.y, at.z]) {
            *d = (lo - x).max(x - hi).max(0.0);
        }
        let [dx, dy, dz] = off;
        // (written so that a distance that is not a number is not far; where the squares
        // overflow, the distance is at least its largest component, which decides alone: an
        // infinite sum says nothing of a tolerance near the largest number)
        let squares = dx * dx + dy * dy + dz * dz;
        let far = if squares.is_finite() {
            squares.sqrt() > need
        } else {
            squares == f64::INFINITY && dx.max(dy).max(dz) > need
        };
        if far {
            continue;
        }
        if halvings >= FARTHER_HALVINGS {
            return Ok(false);
        }
        let (left, right) = crate::nurbs::bezier::split(&piece, p, 0.5)?;
        stack.push((left, halvings + 1));
        stack.push((right, halvings + 1));
    }
    Ok(true)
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

/// The largest absolute coordinate of `c`'s control points.
fn largest_coordinate(c: &Curve) -> f64 {
    c.cpts().iter().fold(0.0_f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
    })
}

/// The Bézier pieces of `c` over the union of its breakpoints, `other`'s and `ends`, each
/// raised to degree `q`, and the error each of their coordinates may carry (module docs),
/// `size` the largest coordinate of both nets.
fn pieces(
    c: &Curve,
    other: &Curve,
    ends: &[f64],
    q: usize,
    size: f64,
    op: &'static str,
) -> Result<(Vec<Curve>, f64)> {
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
    let pieces = refined.decompose_bez()?;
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
        .map(|piece| piece.elevate_degree(raise))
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

    /// The segment from `(0, 0, 0)` to `(1, 0, 0)` as a cubic of four Bezier pieces whose
    /// control points are a third of a quarter apart (so at unit speed), each piece bowed to
    /// `y = 3 a s (1 - s)` over its own parameter `s` (control points `0, a, a, 0`).
    fn bowed(a: f64) -> Curve {
        let pw = (0..=12)
            .map(|i| {
                let y = if i % 3 == 0 { 0.0 } else { a };
                CPoint::from_point(Vec3::new(f64::from(i) / 12.0, y, 0.0))
            })
            .collect();
        let mut knots = vec![0.0; 4];
        for station in [0.25, 0.5, 0.75] {
            knots.extend([station; 3]);
        }
        knots.extend([1.0; 4]);
        Curve::new(pw, 3, knots).unwrap()
    }

    /// Two curves that agree at their ends and at a quarter, a half and three quarters and
    /// bow `3 a / 4` apart between are proved apart at a tolerance below that, either way
    /// round: the point tried at 3/8 of the first quarter is `3 a (3/8)(5/8) = 45 a / 64`
    /// from the segment (2.8125e-3 for `a` = 4e-3). Bowed by less than the tolerance, or the
    /// same segment run at another speed (0.2625 apart at equal parameters, on one line),
    /// nothing is proved.
    #[test]
    fn curves_that_bow_apart_between_shared_points_are_proved_apart() {
        let whole = [0.0, 1.0];
        let (straight, far) = (bowed(0.0), bowed(4.0e-3));
        assert!(proved_farther_than(&far, whole, &straight, whole, 2.8e-3).unwrap());
        assert!(proved_farther_than(&straight, whole, &far, whole, 1.0e-5).unwrap());
        assert!(proved_farther_than(&far, whole, &straight, whole, 1.0e-5).unwrap());
        // past the largest gap, 3e-3, no point is that far
        assert!(!proved_farther_than(&far, whole, &straight, whole, 3.0e-3).unwrap());
        // bowed by 7.5e-7 only
        let near = bowed(1.0e-6);
        assert!(!proved_farther_than(&near, whole, &straight, whole, 1.0e-5).unwrap());
        assert!(!proved_farther_than(&straight, whole, &near, whole, 1.0e-5).unwrap());
        // the same segment at another speed: its point at 1/2 is at x = 0.2375
        let slow = spline(&[0.0, 0.1, 0.2, 1.0].map(|x| [x, 0.0, 0.0]), 3);
        let at = slow.eval(0.5, Side::Left).unwrap();
        assert!((at.x - 0.2375).abs() < 1e-15, "{}", at.x);
        assert!(certified_hausdorff(&straight, whole, &slow, whole).unwrap() >= 0.2625);
        assert!(!proved_farther_than(&straight, whole, &slow, whole, 1.0e-5).unwrap());
        assert!(!proved_farther_than(&slow, whole, &straight, whole, 1.0e-5).unwrap());
        // over other stretches: the first quarter is at least 1/4 from the second half
        assert!(proved_farther_than(&straight, [0.0, 0.25], &straight, [0.5, 1.0], 0.24).unwrap());
        assert!(!proved_farther_than(&straight, [0.0, 0.25], &straight, [0.0, 1.0], 0.0).unwrap());
        // the same pair 1e12 along x from the origin (coordinates there are 1.2e-4 apart, the
        // bow of 2.8125e-3 at the point tried is twenty-three of those): proved apart all the
        // same, the rounding counted in the curves' own frame
        let away = |c: &Curve| {
            let pw = c
                .cpts()
                .iter()
                .map(|p| CPoint::from_point(Vec3::new(p.x + 1.0e12, p.y, p.z)))
                .collect();
            Curve::new(pw, 3, c.knots().to_vec()).unwrap()
        };
        let (straight_away, far_away) = (away(&straight), away(&far));
        assert!(proved_farther_than(&far_away, whole, &straight_away, whole, 1.0e-5).unwrap());
        assert!(proved_farther_than(&straight_away, whole, &far_away, whole, 1.0e-5).unwrap());
        assert!(!proved_farther_than(&far_away, whole, &straight_away, whole, 3.0e-3).unwrap());
        // nothing is proved of a tolerance that is not a number, nor of a rational curve
        assert!(!proved_farther_than(&far, whole, &straight, whole, f64::NAN).unwrap());
        let mut pw = far.cpts().to_vec();
        pw[1].w = 2.0;
        let rational = Curve::new(pw, 3, far.knots().to_vec()).unwrap();
        assert!(!proved_farther_than(&rational, whole, &straight, whole, 1.0e-5).unwrap());
    }

    /// The points the proof tries are four inside each span of the first curve's breakpoints
    /// within its interval: over `[0, 1]` with breakpoints at the quarters, the odd
    /// thirty-seconds; over `[1/8, 1/2]`, the spans `[1/8, 1/4]` and `[1/4, 1/2]`, an eighth
    /// and a quarter long. None for a pair the proof does not read.
    #[test]
    fn the_points_tried_are_four_inside_each_span_of_the_first_curves_breakpoints() {
        let whole = [0.0, 1.0];
        let (straight, far) = (bowed(0.0), bowed(4.0e-3));
        let odd: Vec<f64> = (0..16).map(|i| f64::from(2 * i + 1) / 32.0).collect();
        assert_eq!(
            tried_farther_than(&far, whole, &straight, whole, 1.0e-5),
            odd
        );
        assert_eq!(
            tried_farther_than(&far, [0.125, 0.5], &straight, whole, 1.0e-5),
            [0.140_625, 0.171_875, 0.203_125, 0.234_375, 0.281_25, 0.343_75, 0.406_25, 0.468_75]
        );
        // one span: a segment's own
        let segment = spline(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 1);
        assert_eq!(
            tried_farther_than(&segment, whole, &far, whole, 0.0),
            [0.125, 0.375, 0.625, 0.875]
        );
        // not read: a tolerance that is not a number, an interval past the curve's domain or
        // reversed, a rational curve on either side
        assert!(tried_farther_than(&far, whole, &straight, whole, f64::NAN).is_empty());
        assert!(tried_farther_than(&far, [0.0, 1.5], &straight, whole, 1.0e-5).is_empty());
        assert!(tried_farther_than(&far, [0.5, 0.25], &straight, whole, 1.0e-5).is_empty());
        let mut pw = far.cpts().to_vec();
        pw[1].w = 2.0;
        let rational = Curve::new(pw, 3, far.knots().to_vec()).unwrap();
        assert!(tried_farther_than(&rational, whole, &straight, whole, 1.0e-5).is_empty());
        assert!(tried_farther_than(&straight, whole, &rational, whole, 1.0e-5).is_empty());
    }

    /// Two parallel segments `d` apart are proved apart below `d` and not above it, also
    /// where `d * d` overflows: 1e155 apart, every point of the one is within 1.5e155 of the
    /// other (the sum of squares is infinite, which is no distance), and farther than 1e150
    /// from it (the largest component alone, 1e155, is).
    #[test]
    fn parallel_segments_are_proved_apart_below_their_distance_only() {
        let whole = [0.0, 1.0];
        let at = |y: f64| spline(&[[0.0, y, 0.0], [0.0, y, 1.0]], 1);
        let base = at(0.0);
        assert!(proved_farther_than(&base, whole, &at(1.0), whole, 0.5).unwrap());
        assert!(!proved_farther_than(&base, whole, &at(1.0), whole, 1.5).unwrap());
        assert!(proved_farther_than(&base, whole, &at(1.0e155), whole, 1.0e150).unwrap());
        assert!(!proved_farther_than(&base, whole, &at(1.0e155), whole, 1.5e155).unwrap());
        assert!(!proved_farther_than(&at(1.0e155), whole, &base, whole, 1.5e155).unwrap());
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
        let (pa, ea) = pieces(&a, &b, &[], q, size, OP).unwrap();
        let (pb, eb) = pieces(&b, &a, &[], q, size, OP).unwrap();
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
}
