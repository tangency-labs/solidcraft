//! Not upstream (#22930, #24801, #17740): the composed bound of a curve against a trim's image
//! on a net of rational Bézier patches, at equal parameters ([`composed_gap_bound`]): the curve,
//! the trim and the patch in Bernstein form, multiplied out, bound the gap by the ratio of two
//! polynomials' coefficients.
//!
//! Moved from `query::curve_surface_gap`, which keeps its own names for it
//! (`composed_trim_gap_bound`, `composed_trim_gap_bound_with`), so that the geometry layer can
//! call it too: the importer's pcurve along a rational boundary at a pace of its own
//! (`eval::boundary_reparam`) is bounded by it. What the move changed is only how it is called:
//! it polls the cancel token itself (`Kernel::check_cancelled` polls the kernel's), and the
//! surface past the net's end is read by the caller ([`PastEnd`]), the B-rep query by its
//! bisection's enclosure as before. The errors keep the operation name they had there.

use cad_geom::interval::{next_down, next_up};

use super::trim_row_gap::{bezier_chain, minus, norm_lower, norm_upper, point_of};
use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::Nurbs;
use crate::kernel::CancelToken;
use crate::Result;

// Keep the operation name reported by the existing B-rep query on cancellation.
const OP: &str = "query::curve_surface_gap";

/// Not upstream (#22930): the largest degree of the difference [`composed_gap_bound`]
/// composes (its work grows with the square of it).
const COMPOSED_MAX_DEGREE: usize = 32;

/// Not upstream (#36256): [`COMPOSED_MAX_DEGREE`] for `trim_same_parameter_gap_bound_near`,
/// whose pairs are bisected at far more work where no composed bound answers: a cubic trim on a
/// fitted surface of degree 6 by 10 composes to degree 51. No product goes past it: it is the
/// largest degree whose binomials are all exact as an `f64` ([`BINOMIALS`]).
pub(crate) const NEAR_MAX_DEGREE: usize = 56;

/// Not upstream (#17740): the most parts [`refined_ratio_bound`] cuts one piece of the
/// composition into for a caller that takes a bound within a floor of the gap as readily as the
/// tightest (the B-rep query's `trim_same_parameter_gap_bound_near`, the importer's boundary
/// map).
pub(crate) const NEAR_RATIO_PIECES: usize = 64;

/// How far the surface past the net's end, over the parameter box `u` by `v` (enclosed), can be
/// from the surface at the clamped point, as the caller reads the surface there
/// ([`past_end_slack`]); `None` where the caller has no reading there, and no bound.
pub(crate) type PastEnd = fn(&Nurbs, Ivl, Ivl) -> Option<f64>;

/// Not upstream (#36256): a bound [`composed_gap_bound`] proves and a gap it shows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ComposedGap {
    /// At least the largest gap over the range.
    pub(crate) bound: f64,
    /// At most the largest gap over the range: the largest value the ends of the refined
    /// pieces show ([`refined_ratio_bound`]), 0 where nothing was refined.
    pub(crate) shown: f64,
}

/// Not upstream (#17740): how far [`composed_piece_bound`] refines the ratio `G / D` of
/// each piece ([`refined_ratio_bound`]): until the bound is at most `target`, or within `floor`
/// of the largest gap the pieces' ends show, or after `pieces` pieces.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Refine {
    /// The bound below which no piece is cut further.
    pub(crate) target: f64,
    /// How far above the largest end value a bound may stay.
    pub(crate) floor: f64,
    /// The most pieces one piece of the composition is cut into.
    pub(crate) pieces: usize,
}

/// Not upstream (#22930): the third case of the B-rep query's structured bound
/// (`query::curve_surface_gap`'s `structured_trim_gap_bound_as`), a bound at equal
/// parameters, `max |C(s) - S(W(s))|` over `range` (with `ψ` the identity, also one of the
/// trim image gap), for a curve and a trim that are chains of rational Bézier segments over
/// the same range ([`bezier_chain`]), on a net that is a chain of rational Bézier patches in
/// both directions, every weight positive. A screw sweep's path on its cylinder piece is one:
/// its trim is the path taken back through the cylinder's net exactly, some 1e-13 from it,
/// where the bisection bounds it under 1e-5 only after some 3000 pieces.
///
/// The bound is taken span by span over the union of the curve's and the trim's breakpoints
/// (#24801: a boolean's trim on a bore's cylinder has 110 segments against its edge curve's
/// 39), each span's part of the curve's segment and of the trim's cut out over it
/// ([`bezier_part`]). On the span `[t_j, t_j+1]` (`s` its fraction), let the trim be
/// `W = (U, V) / Ω` and the patch it lies in `[u_a, u_b] x [v_a, v_b]`, of degrees `p` and
/// `q`, with control points `P_ik` and weights `w_ik`. With `A = U - u_a Ω`, `B = u_b Ω - U`,
/// `E = V - v_a Ω` and `F = v_b Ω - V` (polynomials of the trim's degree `r`), the patch's
/// basis at `W` is `b_ik / ((u_b - u_a)^p (v_b - v_a)^q Ω^(p+q))`, `b_ik = C(p, i) A^i B^(p-i)
/// C(q, k) E^k F^(q-k)`. The common factor cancels, so `S(W) = H / H_w`, `H = Σ w_ik P_ik
/// b_ik`, `H_w = Σ w_ik b_ik`: polynomials of degree `r (p + q)`, in Bernstein form from
/// products of Bernstein forms. With the curve's segment `X / X_w` of degree `d`, `C - S(W) =
/// G / D`, `G = X H_w - H X_w` and `D = X_w H_w`, of degree `d + r (p + q)`. The Bernstein
/// basis is non-negative with sum 1, so `|G| <= max_m |G_m|` and `D >= min_m D_m` over their
/// coefficients, and the gap is at most `max_m |G_m| / min_m D_m` where that minimum is
/// positive. Every coefficient is enclosed in outward-rounded interval arithmetic from the
/// stored data, every point first moved by the segment's first point of the curve (which
/// changes no difference, and keeps the sums small far from the origin).
///
/// The trim's control points must lie in one patch, so that its segment does (convex hull).
/// Where they pass the patch's knots by a rounding (the trim's ends sit on the knots), the
/// segment is bounded for the trim scaled into the patch about its middle `m`,
/// `W~ = m + λ (W - m)` with `λ < 1` (the same weights), plus
/// `|S(W) - S(W~)| <= L_u |u - u~| + L_v |v - v~|`, where `|u - u~| <= (1 - λ) max |u_i - m|`:
/// `u~` lies between `u` and `m`, so the move runs through the spans from the trim's hull to
/// the patch's; the net is continuous across its knots, and `L_u`, `L_v` bound its speed over
/// those patches ([`patch_speeds`]). Only a hull within the patch's neighbours is moved, so
/// that the speeds are taken over a few patches. A trim may pass the net's first or last knot
/// by a rounding only ([`COMPOSED_CUT_PAST`] of the end span; a boolean's trim on a bore's
/// cylinder passes it by an ulp). Its clamped point `W^` lies between `W` and `W~` in the end
/// span, so `|S(W^) - S(W~)| <= L_u |u - u~|` with the end patch's speed; past the end the
/// evaluation runs the end span's polynomial on (`S~`), and `sup |S~(W) - S(W^)|` over the
/// trim's hull is added ([`past_end_slack`], as the caller reads the surface there, [`PastEnd`]:
/// the B-rep query adds the slack its bisection adds for the same box), so the bound holds for
/// the point run on and for the clamped one. Further past, a trim is not bounded. With `refine`,
/// a hull that passes a knot by a rounding is not moved: the composition is of the patch's
/// polynomial run on past the knot, and only its difference from the next patch there is added
/// ([`run_on_slack`]).
///
/// With `refine` (#17740) each piece's ratio is cut down ([`refined_ratio_bound`]) and the
/// largest gap the cuts show is kept beside the bound, over the whole range: past
/// `refine.target`, a piece is cut no further than to within `refine.floor` of the largest gap
/// it or any piece before it showed. `None` is the bound above bit for bit.
///
/// `Ok(None)` (the B-rep query then bisects) for any other structure, a degree past
/// [`COMPOSED_MAX_DEGREE`], or a bound not enclosed.
///
/// # Errors
///
/// The stop of `cancel` (cancelled, or out of fuel), polled on each span as
/// `Kernel::check_cancelled` polls the kernel's token.
pub(crate) fn composed_gap_bound(
    cancel: Option<&CancelToken>,
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    range: [f64; 2],
    refine: Option<Refine>,
    past_end: PastEnd,
) -> Result<Option<ComposedGap>> {
    let joined = without_empty_rows(net);
    let (net, off) = joined.as_ref().map_or((net, 0.0), |(n, off)| (n, *off));
    let Some((chains, knots)) = composed_inputs(cn, wn, net, range, refine.is_some()) else {
        return Ok(None);
    };
    // (whether each is a Bézier chain, whose segments are its own points, exactly; else
    // [`composed_inputs`] took it clamped, and each span's segment is worked out when the span
    // comes, [`bezier_segment`])
    let curves = [
        (cn, bezier_chain(&cn.u, cn.p, cn.n)),
        (wn, bezier_chain(&wn.u, wn.p, wn.n)),
    ];
    let [curve, trim] = &chains;
    let [lo, hi] = range;
    let same_ends = curve.first() == trim.first() && curve.last() == trim.last();
    let mut breaks: Vec<f64> = curve.iter().chain(trim).copied().collect();
    // (for unequal outer domains, which both cover `range`, and on the near path (#17740),
    // the spans are cut to `[lo, hi]`; for equal ones, the spans meeting `range` are kept)
    if refine.is_some() || !same_ends {
        breaks.retain(|&x| lo < x && x < hi);
        breaks.extend([lo, hi]);
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut worst = 0.0_f64;
    let mut shown = 0.0_f64;
    let mut any = false;
    for ends in breaks.windows(2) {
        let &[a, b] = ends else {
            return Ok(None);
        };
        // (only the spans that meet `range`: after a cut, every one)
        if !(a < hi && lo < b) {
            continue;
        }
        if let Some(token) = cancel {
            token.check(OP)?;
        }
        let Some(bound) = composed_segment_bound(
            net,
            &knots,
            &chains,
            curves,
            [a, b],
            refine,
            &mut shown,
            past_end,
        ) else {
            return Ok(None);
        };
        worst = worst.max(bound);
        any = true;
    }
    // (the rows left out can move the surface's very end by `off`, either way)
    if off > 0.0 {
        worst = (Ivl::from(worst) + Ivl::from(off)).hi;
        shown = (Ivl::from(shown) - Ivl::from(off)).lo.max(0.0);
    }
    Ok((any && worst.is_finite()).then_some(ComposedGap {
        bound: worst,
        shown,
    }))
}

/// Not upstream (#41474): a net whose first or last knots are more than its degree and one more,
/// without the rows of points no parameter reaches, and how far the last of those stand from the
/// rows kept beside them. The kernel makes knots within its scaled zero one
/// ([`crate::nurbs::nurbs_crv::fixup_knot_vector`]), so a net that ends in a shorter span (1e-10
/// past a knot of 160) keeps that span's points with no span to them, and is no chain of Bézier
/// patches as it stands. Such a row's basis is zero on the whole domain, as
/// [`crate::nurbs::nurbs_crv::drop_empty_basis`] shows for a curve's point, so the net without it
/// is the same surface inside its domain; at the very end an evaluation may give the last row
/// itself. With the weights of each row equal, two rows' curves differ by at most the largest
/// distance between their points, which the bound adds. `None` for a net with no such row, for
/// weights that differ along one, or for data that do not agree.
pub(crate) fn without_empty_rows(net: &Nurbs) -> Option<(Nurbs, f64)> {
    let empty = |k: &[f64], p: usize, i: usize| {
        k.get(i..=i + p + 1)
            .is_some_and(|w| w.iter().all(|x| Some(x) == w.first()))
    };
    let end_runs = |k: &[f64], p: usize| {
        let run = |end: Option<&f64>| k.iter().filter(|&x| Some(x) == end).count();
        run(k.first()) > p + 1 || run(k.last()) > p + 1
    };
    if !(end_runs(&net.u, net.p) || end_runs(&net.v, net.q)) {
        return None;
    }
    if net.u.len() != net.nu + net.p + 1
        || net.v.len() != net.nv + net.q + 1
        || net.pw.len() != 4 * net.nu.checked_mul(net.nv)?
    {
        return None;
    }
    let kept = |k: &[f64], p: usize, n: usize| -> Vec<usize> {
        (0..n).filter(|&i| !empty(k, p, i)).collect()
    };
    let (us, vs) = (kept(&net.u, net.p, net.nu), kept(&net.v, net.q, net.nv));
    if us.len() <= net.p || vs.len() <= net.q {
        return None;
    }
    let knots = |k: &[f64], p: usize, n: usize| -> Vec<f64> {
        k.iter()
            .enumerate()
            .filter(|&(i, _)| i >= n || !empty(k, p, i))
            .map(|(_, &x)| x)
            .collect()
    };
    let at = |i: usize, k: usize| -> Option<[f64; 4]> {
        let first = 4 * (i * net.nv + k);
        net.pw.get(first..first + 4)?.try_into().ok()
    };
    // (the dropped lines of points against the kept one nearest: `point(i, k)` the `k`-th point
    // of line `i` of `n`, each of `across` points)
    let moved = |n: usize,
                 across: usize,
                 kept: &[usize],
                 point: &dyn Fn(usize, usize) -> Option<[f64; 4]>|
     -> Option<f64> {
        let mut most = 0.0_f64;
        for i in (0..n).filter(|i| kept.binary_search(i).is_err()) {
            let after = kept.partition_point(|&x| x < i);
            let near = *kept.get(after.min(kept.len().checked_sub(1)?))?;
            let (w, w_near) = (point(i, 0)?[3], point(near, 0)?[3]);
            for k in 0..across {
                let (a, b) = (point(i, k)?, point(near, k)?);
                if a[3] != w || b[3] != w_near {
                    return None;
                }
                most = most.max(norm_upper(minus(point_of(a)?, point_of(b)?))?);
            }
        }
        Some(most)
    };
    let off = moved(net.nu, net.nv, &us, &at)?.max(moved(net.nv, net.nu, &vs, &|k, i| at(i, k))?);
    let mut pw = Vec::new();
    for &i in &us {
        for &k in &vs {
            pw.extend(at(i, k)?);
        }
    }
    let made = Nurbs {
        p: net.p,
        q: net.q,
        nu: us.len(),
        nv: vs.len(),
        u: knots(&net.u, net.p, net.nu),
        v: knots(&net.v, net.q, net.nv),
        pw,
    };
    Some((made, off))
}

/// Two lists of distinct breakpoints: a curve's and a trim's, or a net's knots in `u` and `v`.
type BreakpointPair = [Vec<f64>; 2];

/// The structure [`composed_gap_bound`] asks of its data: the curve's breakpoints and
/// the trim's, sharing endpoints or both covering `[lo, hi]`, and the net's distinct knots in
/// `u` and `v`, or `None` where it does not apply. With `any_spline` (#17740:
/// `trim_same_parameter_gap_bound_near`, up to [`NEAR_MAX_DEGREE`]) a curve or a
/// trim that is not a chain of Bézier segments is taken too ([`clamped`], [`bezier_segment`]
/// works out its segments), and both must cover `[lo, hi]`; so is a net that is not a chain of
/// Bézier patches in `u` or `v` (#36256: a fitted spline surface, [`net_patch`] works out its
/// patches).
pub(crate) fn composed_inputs(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    [lo, hi]: [f64; 2],
    any_spline: bool,
) -> Option<(BreakpointPair, BreakpointPair)> {
    let degree =
        wn.p.checked_mul(net.p.checked_add(net.q)?)?
            .checked_add(cn.p)?;
    let most = if any_spline {
        NEAR_MAX_DEGREE
    } else {
        COMPOSED_MAX_DEGREE
    };
    if degree > most || !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    if cn.pw.len() != 4 * cn.n
        || wn.pw.len() != 4 * wn.n
        || net.pw.len() != 4 * net.nu.checked_mul(net.nv)?
    {
        return None;
    }
    let chain =
        |u: &[f64], p: usize, n: usize| bezier_chain(u, p, n) || (any_spline && clamped(u, p, n));
    if !(chain(&cn.u, cn.p, cn.n)
        && chain(&wn.u, wn.p, wn.n)
        && chain(&net.u, net.p, net.nu)
        && chain(&net.v, net.q, net.nv))
    {
        return None;
    }
    let (curve, trim) = (distinct_knots(&cn.u), distinct_knots(&wn.u));
    // (#17740: with `any_spline`, each must cover `[lo, hi]`: an edge on part of its arc's
    // NURBS, whose trim runs over the edge's range only; the spans are then cut to the range,
    // [`composed_gap_bound`])
    let covers =
        |b: &[f64]| matches!((b.first(), b.last()), (Some(&d0), Some(&d1)) if d0 <= lo && hi <= d1);
    let covered = covers(&curve) && covers(&trim);
    let same_ends = curve.first() == trim.first() && curve.last() == trim.last();
    if !(covered || (same_ends && !any_spline)) {
        return None;
    }
    let positive = |pw: &[f64]| {
        pw.chunks_exact(4)
            .all(|c| c.iter().all(|x| x.is_finite()) && c.get(3).is_some_and(|&w| w > 0.0))
    };
    if !(positive(&cn.pw) && positive(&wn.pw) && positive(&net.pw)) {
        return None;
    }
    Some((
        [curve, trim],
        [distinct_knots(&net.u), distinct_knots(&net.v)],
    ))
}

/// Not upstream (#17740): whether the knots `u` of a curve of degree `p` with `n` points are
/// clamped, finite and non-decreasing, with every interior knot of multiplicity at most `p`:
/// the curve is continuous, and each span with `u_k < u_(k+1)` is one Bézier segment set by
/// the points `k - p ..= k` ([`bezier_segment`]).
pub(crate) fn clamped(u: &[f64], p: usize, n: usize) -> bool {
    if p == 0 || n <= p || n.checked_add(p).and_then(|m| m.checked_add(1)) != Some(u.len()) {
        return false;
    }
    let mut runs: Vec<(f64, usize)> = Vec::new();
    for &x in u {
        if !x.is_finite() {
            return false;
        }
        match runs.last_mut() {
            Some((y, m)) if *y == x => *m += 1,
            Some((y, _)) if *y > x => return false,
            _ => runs.push((x, 1)),
        }
    }
    let Some((&(_, first), rest)) = runs.split_first() else {
        return false;
    };
    let Some((&(_, last), interior)) = rest.split_last() else {
        return false;
    };
    first == p + 1 && last == p + 1 && interior.iter().all(|&(_, m)| m <= p)
}

/// Not upstream (#17740): the Bézier segment of a curve over its knot span that starts at the
/// distinct knot `a`, as enclosures of its homogeneous points. The curve is a Bézier chain
/// (`chain`), whose segment is its own points, exactly, or else [`clamped`] (the caller
/// checks it once). The span `[a, b]` is `[u_k, u_(k+1)]` with `k` the last knot at `a`, and
/// its segment's `m`-th point is the curve's blossom at `p - m` copies of `a` and `m` of `b`
/// (Piegl and Tiller, The NURBS Book, 5.2: the points knot insertion gives), worked out from
/// the span's `p + 1` points by de Boor's recursion with the `r`-th argument at its `r`-th
/// level. Each step is `α d_i + (1 - α) d_(i-1)` with `α = (t - u_i) / (u_(i+p+1-r) - u_i)`
/// in `[0, 1]` (`t` in the span), enclosed, cut to `[0, 1]` and the result cut to the hull of
/// its two points, so each point is a convex combination of enclosures and is enclosed, and a
/// coordinate the points share (a weight of 1) stays exact. Taken span by span, no rounding
/// carries from one segment to the next: knot insertion along the curve (A5.6) hands each
/// segment's points on to the next, and on a trim of a thousand segments their enclosures grow
/// past what [`fit_in_span`] keeps clear of a knot; and only the spans the bound visits are
/// worked out, after its cancel check. `None` for data not of that shape, or an enclosure not
/// finite.
pub(crate) fn bezier_segment(c: &NurbsCurve, chain: bool, a: f64) -> Option<Vec<[Ivl; 4]>> {
    let (p, n, u) = (c.p, c.n, &c.u);
    let point = |i: usize| -> Option<[Ivl; 4]> {
        let s = c.pw.get(4 * i..4 * i + 4)?;
        Some([*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?].map(Ivl::from))
    };
    let knot = |i: usize| u.get(i).copied();
    let k = u.partition_point(|&x| x <= a).checked_sub(1)?;
    let b = knot(k + 1)?;
    if !(p <= k && k < n && knot(k)? == a && a < b) {
        return None;
    }
    let points: Vec<[Ivl; 4]> = (k - p..=k).map(point).collect::<Option<_>>()?;
    if chain {
        return Some(points);
    }
    span_points(&points, u, k, [a, b])
}

/// Not upstream (#17740): [`bezier_segment`]'s blossoms: the Bézier points over the span
/// `[a, b] = [u_k, u_(k+1)]` of the clamped knots `u`, from the span's `p + 1` points `points`
/// (a curve's, or of a net one row's or column's: [`net_patch`]).
fn span_points(
    points: &[[Ivl; 4]],
    u: &[f64],
    k: usize,
    [a, b]: [f64; 2],
) -> Option<Vec<[Ivl; 4]>> {
    let p = points.len().checked_sub(1)?;
    let first = k.checked_sub(p)?;
    let knot = |i: usize| u.get(i).copied();
    // (`α x + (1 - α) y`, each coordinate cut to the hull of the two; `x` or `y` itself, as it is
    // stored, for an `α` of exactly 1 or 0 (#37028): the arithmetic would round it at each level,
    // 1.75e-11 mm at 1200 mm on a net of degree 12 whose points are its patch's but for one)
    let blend = |x: [Ivl; 4], y: [Ivl; 4], t: Ivl| -> [Ivl; 4] {
        if t == Ivl::from(1.0) {
            return x;
        }
        if t == Ivl::from(0.0) {
            return y;
        }
        let rest = Ivl::from(1.0) - t;
        let mut out = x;
        for ((z, x), y) in out.iter_mut().zip(x).zip(y) {
            let s = t * x + rest * y;
            *z = Ivl {
                lo: s.lo.max(x.lo.min(y.lo)),
                hi: s.hi.min(x.hi.max(y.hi)),
            };
        }
        out
    };
    let mut segment = Vec::new();
    for m in 0..=p {
        let mut d = points.to_vec();
        for r in 1..=p {
            let t = Ivl::from(if r <= p - m { a } else { b });
            for i in (r..=p).rev() {
                let (lo, hi) = (knot(first + i)?, knot(k + 1 + i - r)?);
                let den = Ivl::from(hi) - Ivl::from(lo);
                if !den.is_positive() {
                    return None;
                }
                // (at a knot of the span exactly 0 or 1: the quotient would be a rounding off)
                let al = if t == Ivl::from(lo) {
                    Ivl::from(0.0)
                } else if t == Ivl::from(hi) {
                    Ivl::from(1.0)
                } else {
                    let al = (t - Ivl::from(lo)) / den;
                    Ivl::new(al.lo.max(0.0), al.hi.min(1.0))
                };
                *d.get_mut(i)? = blend(*d.get(i)?, *d.get(i - 1)?, al);
            }
        }
        segment.push(*d.get(p)?);
    }
    segment
        .iter()
        .all(|x| {
            x.iter()
                .all(|c| c.lo.is_finite() && c.hi.is_finite() && c.lo <= c.hi)
        })
        .then_some(segment)
}

/// Not upstream (#36256): the Bézier patch of the net `net` over the span `a` of its distinct
/// `u` knots by the span `b` of its distinct `v` knots (`knots`), as enclosures of its
/// homogeneous points, `(p + 1) (q + 1)` of them, `u`-major. In a direction whose span is a
/// Bézier segment as it stands (the knots round it `p` times `a` and `p` times `b`: every span
/// of a [`bezier_chain`]) they are the net's own points, exactly; else each row, then each
/// column, is taken to its span's Bézier points ([`span_points`]). The surface over the patch
/// is the tensor product of its rows' and columns' curves, so taking its rows, then the
/// columns of what they give, gives the patch's points (Piegl and Tiller, The NURBS Book, 5.3).
/// `None` for knots that are not clamped, or an enclosure not finite. (The patches of
/// [`crate::surface::distance_bound::BezierPatches`] are rounded points with one error for the
/// whole surface, which would end the exactness of an arc's stored points here.)
pub(crate) fn net_patch(
    net: &Nurbs,
    [ku, kv]: &[Vec<f64>; 2],
    a: usize,
    b: usize,
) -> Option<Vec<[Ivl; 4]>> {
    // (the span's last knot index, its ends, and whether it is a Bézier segment as it stands)
    let span = |u: &[f64], p: usize, n: usize, breaks: &[f64], j: usize| {
        let ends = [*breaks.get(j)?, *breaks.get(j + 1)?];
        let k = u.partition_point(|&x| x <= ends[0]).checked_sub(1)?;
        if !(p <= k && k < n && ends[0] < ends[1]) {
            return None;
        }
        let bezier = u.get(k + 1 - p..=k)?.iter().all(|&x| x == ends[0])
            && u.get(k + 1..=k + p)?.iter().all(|&x| x == ends[1]);
        Some((k, ends, bezier))
    };
    let (p, q) = (net.p, net.q);
    let (iu, u_ends, u_bezier) = span(&net.u, p, net.nu, ku, a)?;
    let (iv, v_ends, v_bezier) = span(&net.v, q, net.nv, kv, b)?;
    let mut rows: Vec<Vec<[Ivl; 4]>> = Vec::new();
    for i in iu - p..=iu {
        let at = 4 * i.checked_mul(net.nv)?.checked_add(iv - q)?;
        let row: Vec<[Ivl; 4]> = net
            .pw
            .get(at..at + 4 * (q + 1))?
            .chunks_exact(4)
            .map(|c| Some([*c.first()?, *c.get(1)?, *c.get(2)?, *c.get(3)?].map(Ivl::from)))
            .collect::<Option<_>>()?;
        rows.push(if v_bezier {
            row
        } else {
            span_points(&row, &net.v, iv, v_ends)?
        });
    }
    if !u_bezier {
        for j in 0..=q {
            let column: Vec<[Ivl; 4]> = rows
                .iter()
                .map(|r| r.get(j).copied())
                .collect::<Option<_>>()?;
            let made = span_points(&column, &net.u, iu, u_ends)?;
            for (row, x) in rows.iter_mut().zip(made) {
                *row.get_mut(j)? = x;
            }
        }
    }
    Some(rows.concat())
}

/// The distinct values of the (non-decreasing) knots `k`.
pub(crate) fn distinct_knots(k: &[f64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for &x in k {
        if out.last() != Some(&x) {
            out.push(x);
        }
    }
    out
}

/// [`composed_gap_bound`] on the span `[a, b]` of the union of the curve's and the trim's
/// breakpoints `chains`, `knots` the net's distinct knots in `u` and `v`: the parts of the
/// curve's segment and of the trim's over it ([`bezier_part`]), each segment worked out from
/// its curve and whether that is a Bézier chain ([`bezier_segment`]).
///
/// A trim part that crosses a knot line of the net (a trim running round a cylinder
/// crosses its quarter lines) is first cut where it crosses, and the curve's part at the
/// same parameter ([`split_bezier`]), so that each piece lies in one patch: scaling the whole
/// part into one patch instead adds the net's speed times the scaling's move, which for a
/// part well past the knot is far above any tolerance (about 0.2 for the trims of a ring
/// of bores in a drum, whose gap is 5e-6, so each was bisected instead). At most
/// [`COMPOSED_MAX_CUTS`] cuts per span; a piece left across a knot is scaled into its patch
/// as before.
#[allow(clippy::too_many_arguments)]
fn composed_segment_bound(
    net: &Nurbs,
    knots: &[Vec<f64>; 2],
    [curve, trim]: &[Vec<f64>; 2],
    [(cn, c_chain), (wn, w_chain)]: [(&NurbsCurve, bool); 2],
    [a, b]: [f64; 2],
    refine: Option<Refine>,
    shown: &mut f64,
    past_end: PastEnd,
) -> Option<f64> {
    // (the segment of a chain on the breakpoints `breaks` that holds the span: the last one
    // that starts at or below `a`, the union holding every breakpoint of both)
    let segment = |breaks: &[f64]| -> Option<[f64; 2]> {
        let j = breaks.partition_point(|&x| x <= a).checked_sub(1)?;
        Some([*breaks.get(j)?, *breaks.get(j + 1)?])
    };
    let (c_span, w_span) = (segment(curve)?, segment(trim)?);
    // (the curve's segment, homogeneous, and the trim's, `(U, V, Ω)`)
    let cw = bezier_segment(cn, c_chain, c_span[0])?;
    let tw: Vec<[Ivl; 3]> = bezier_segment(wn, w_chain, w_span[0])?
        .iter()
        .map(|&[x, y, _, w]| [x, y, w])
        .collect();
    // (the reference point: the curve segment's first point, for every piece of it)
    let reference = first_point(&cw)?;
    let cw = bezier_part(&cw, c_span, [a, b])?;
    let tw = bezier_part(&tw, w_span, [a, b])?;
    let mut cuts = COMPOSED_MAX_CUTS;
    composed_piece_bound(
        &cw, tw, net, knots, reference, &mut cuts, refine, shown, past_end,
    )
}

/// Not upstream (#24801): for [`composed_segment_bound`], the part over the parameters
/// `[a, b]` of the Bézier segment `pts` (homogeneous, enclosed) over `[t0, t1]`, as
/// enclosures of the exact points of that part over `[0, 1]`: cut at `b`'s fraction of
/// `[t0, t1]`, then at `a`'s fraction of `[t0, b]` ([`split_bezier`]). The fractions are
/// enclosed, not rounded: one breakpoint has different fractions on the curve's segment and
/// on the trim's, so parts cut at rounded fractions would not run over the same parameters.
/// `None` unless `t0 <= a < b <= t1`.
pub(crate) fn bezier_part<const N: usize>(
    pts: &[[Ivl; N]],
    [t0, t1]: [f64; 2],
    [a, b]: [f64; 2],
) -> Option<Vec<[Ivl; N]>> {
    if !(t0 <= a && a < b && b <= t1) {
        return None;
    }
    let fraction =
        |x: f64, end: f64| (Ivl::from(x) - Ivl::from(t0)) / (Ivl::from(end) - Ivl::from(t0));
    let mut part = pts.to_vec();
    if b < t1 {
        part = split_bezier(&part, fraction(b, t1)).0;
    }
    if t0 < a {
        part = split_bezier(&part, fraction(a, b)).1;
    }
    Some(part)
}

/// Not upstream: the most cuts [`composed_segment_bound`] makes in one span.
const COMPOSED_MAX_CUTS: usize = 16;

/// Not upstream: how far (a share of the span) a trim piece's hull may pass the span it lies
/// in before [`composed_piece_bound`] cuts it rather than scale it into the span: the hull of
/// a piece cut at a knot passes it by a few roundings. Also how far (a share of the end span)
/// a hull may pass the net's first or last knot before [`fit_in_span`] refuses it: a boolean's
/// trim on its net's end passes it by an ulp (1e-16 to 1e-15 of the net's range on a bore's
/// cylinder). The bound holds at any distance, the run past the end counted by
/// [`past_end_slack`]; the share only keeps a hull that leaves the face refused, as the
/// bisection refuses one past a share of its net.
const COMPOSED_CUT_PAST: f64 = 1.0e-10;

/// [`composed_segment_bound`] on one piece of a segment: the curve's homogeneous points `cw`
/// and the trim's `tw` (enclosures of the exact points), cut where the trim crosses a knot
/// line of the net while `cuts` lasts, each part bounded and the larger bound kept.
/// With `refine` the ratio `G / D` is cut down ([`refined_ratio_bound`]), and `shown`, a lower
/// bound on the largest gap from the pieces before, raised to what this piece shows; and a piece a
/// rounding past its patch is composed with the patch run on ([`run_on_slack`]), not moved into it.
///
/// #41474: on a piece in a patch whose span is far shorter than its knots are large, the rounding of
/// a distance to a point of the whole segment is a share of it (1e-6 of it in a span of 1e-8 at
/// knots of 80) and can pass the target alone; from the piece's own first point it does not.
#[allow(clippy::too_many_arguments)]
pub(crate) fn composed_piece_bound(
    cw: &[[Ivl; 4]],
    mut tw: Vec<[Ivl; 3]>,
    net: &Nurbs,
    knots: &[Vec<f64>; 2],
    reference: [Ivl; 3],
    cuts: &mut usize,
    refine: Option<Refine>,
    shown: &mut f64,
    past_end: PastEnd,
) -> Option<f64> {
    if *cuts > 0 {
        if let Some(s) = knot_crossing(&tw, knots) {
            *cuts -= 1;
            let (c0, c1) = split_bezier(cw, s);
            let (t0, t1) = split_bezier(&tw, s);
            // (where a part is not bounded, the piece is bounded uncut, as without the cut)
            if let Some(b0) = composed_piece_bound(
                &c0, t0, net, knots, reference, cuts, refine, shown, past_end,
            ) {
                if let Some(b1) = composed_piece_bound(
                    &c1, t1, net, knots, reference, cuts, refine, shown, past_end,
                ) {
                    return Some(b0.max(b1));
                }
            }
        }
    }
    // (#37028: with `refine`, the points are taken from the piece's own first point. The rounding
    // of a difference grows with the distance to the reference, up to a quarter circle for the
    // segment's first point: 5e-11 mm at 1200 mm, against 1e-11)
    let reference = if refine.is_some() {
        first_point(cw)?
    } else {
        reference
    };
    let (p, q) = (net.p, net.q);
    let r = tw.len().checked_sub(1)?;
    let [ku, kv] = knots;
    // (#24801: taken before the points are scaled, on the hull as it stands)
    let past = past_end_slack(&tw, net, knots, past_end)?;
    let run_on = refine.and_then(|_| run_on_slack(&tw, net, knots, reference));
    let (a, b, moved) = if let Some(run_on) = run_on {
        run_on
    } else {
        let (a, u_reach, u_shift) = fit_in_span(&mut tw, 0, ku)?;
        let (b, v_reach, v_shift) = fit_in_span(&mut tw, 1, kv)?;
        let moved = if u_shift > 0.0 || v_shift > 0.0 {
            let (lu, lv) = patch_speeds(net, knots, u_reach, v_reach)?;
            (Ivl::from(lu) * Ivl::from(u_shift) + Ivl::from(lv) * Ivl::from(v_shift)).hi
        } else {
            0.0
        };
        (a, b, moved)
    };
    let (ua, ub) = (Ivl::from(*ku.get(a)?), Ivl::from(*ku.get(a + 1)?));
    let (va, vb) = (Ivl::from(*kv.get(b)?), Ivl::from(*kv.get(b + 1)?));
    // (`A`, `B`, `E` and `F` of [`composed_gap_bound`])
    let (mut ea, mut eb, mut ee, mut ef) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for &[u, v, w] in &tw {
        ea.push(u - ua * w);
        eb.push(ub * w - u);
        ee.push(v - va * w);
        ef.push(vb * w - v);
    }
    let (pa, pb) = (bernstein_powers(&ea, p)?, bernstein_powers(&eb, p)?);
    let (pe, pf) = (bernstein_powers(&ee, q)?, bernstein_powers(&ef, q)?);
    let moved_point = |h: [Ivl; 4]| from_reference(h, reference);
    let patch = net_patch(net, knots, a, b)?;
    let composed = r.checked_mul(p + q)?;
    let mut h = vec![vec![Ivl::from(0.0); composed + 1]; 4];
    // The v polynomials depend only on k. Reuse exactly the same interval
    // coefficients for each u basis product on this knot cell.
    let mut v_polynomials = Vec::new();
    v_polynomials.try_reserve_exact(q.checked_add(1)?).ok()?;
    for k in 0..=q {
        v_polynomials.push(bernstein_product(pe.get(k)?, pf.get(q - k)?)?);
    }
    for i in 0..=p {
        let bu = bernstein_product(pa.get(i)?, pb.get(p - i)?)?;
        let cu = Ivl::from(binomial(p, i)?);
        for (k, bv) in v_polynomials.iter().enumerate() {
            let c = cu * Ivl::from(binomial(q, k)?);
            let basis = bernstein_product(&bu, bv)?;
            let point = moved_point(*patch.get(i * (q + 1) + k)?);
            for (hd, &coord) in h.iter_mut().zip(point.iter()) {
                let coord = coord * c;
                for (slot, &x) in hd.iter_mut().zip(basis.iter()) {
                    *slot = *slot + coord * x;
                }
            }
        }
    }
    let mut x: Vec<Vec<Ivl>> = (0..4).map(|_| Vec::new()).collect();
    for &h in cw {
        let point = moved_point(h);
        for (xd, &coord) in x.iter_mut().zip(point.iter()) {
            xd.push(coord);
        }
    }
    let (hw, xw) = (h.get(3)?, x.get(3)?);
    let mut g: Vec<Vec<Ivl>> = Vec::with_capacity(3);
    for dim in 0..3 {
        let left = bernstein_product(x.get(dim)?, hw)?;
        let right = bernstein_product(h.get(dim)?, xw)?;
        g.push(
            left.iter()
                .zip(right.iter())
                .map(|(&l, &r)| l - r)
                .collect(),
        );
    }
    let den = bernstein_product(xw, hw)?;
    let ratio = if let Some(refine) = refine {
        // (the moves are added to the ratio's bound: its own target is what they leave. The gap
        // is at least the ratio less the moves, so the ratio may stay above what a gap shown
        // asks of it by `floor` less the moves on both sides)
        let slack = Ivl::from(moved) + Ivl::from(past);
        let target = (Ivl::from(refine.target) - slack).lo;
        let floor = (Ivl::from(refine.floor) - slack - slack).lo;
        let mut ratio_shown = (Ivl::from(*shown) + slack).lo;
        let refine = Refine {
            target,
            floor,
            ..refine
        };
        let ratio = refined_ratio_bound(&g, &den, refine, &mut ratio_shown)?;
        *shown = shown.max((Ivl::from(ratio_shown) - slack).lo);
        ratio
    } else {
        let least = den.iter().map(|c| c.lo).fold(f64::INFINITY, f64::min);
        if !(least > 0.0 && least.is_finite()) {
            return None;
        }
        let (gx, gy, gz) = (g.first()?, g.get(1)?, g.get(2)?);
        let mut most = 0.0_f64;
        for ((&x, &y), &z) in gx.iter().zip(gy.iter()).zip(gz.iter()) {
            most = most.max(norm_upper(V3 { x, y, z })?);
        }
        (Ivl::from(most) / Ivl::from(least)).hi
    };
    let bound = (Ivl::from(ratio) + Ivl::from(moved) + Ivl::from(past)).hi;
    bound.is_finite().then_some(bound)
}

/// Not upstream (#17740): a bound on `max |G(σ)| / D(σ)` over `σ` in `[0, 1]`, for the
/// polynomials `G` (three coordinates) and `D` in Bernstein form (enclosed coefficients, `D`
/// positive), refined where [`composed_piece_bound`]'s bound `max_m |G_m| / min_m D_m` is
/// loose. The bound of a part of `[0, 1]` is `L = max_m (|G_m| / D_m)` over the part's
/// coefficients (de Casteljau at the part's middle, [`split_bezier`], each coefficient a convex
/// combination of the ones before, enclosed); the part with the largest bound is cut in two
/// until that bound
/// is at most `refine.target`, or, once the largest value at an end of a part is past the
/// target (the end coefficients are the polynomials' values there: `|G_0| / D_0` is the ratio
/// at the part's start, a lower bound on its largest value), within `refine.floor` of that
/// value, or `refine.pieces` parts are made. `shown` is that largest value: it starts at what
/// the caller has seen of the ratio elsewhere on the range it bounds, and is raised to what
/// the parts' ends show here. The answer is the largest bound of the parts, so
/// it holds over `[0, 1]` whichever stop ends it: the Bernstein basis `B_m` of each part is
/// non-negative over that part, so there `|G| <= Σ |G_m| B_m <= L Σ D_m B_m = L D` (#36256: a
/// gap that stays the same while the weights change along the part, as along an arc, is met at
/// once, where the largest `|G_m|` over the least `D_m` is above it by the weights' spread).
/// A coefficient's bound closes on the polynomial's range with the square of
/// the part's length, so a few cuts bring the bound to the largest gap where the bound over
/// `[0, 1]` overshoots it many times. A part whose `D` coefficients do not all show positive
/// is cut like any other (its bound is infinite); `None` if one is left at the end or a bound
/// is not finite.
pub(crate) fn refined_ratio_bound(
    g: &[Vec<Ivl>],
    den: &[Ivl],
    refine: Refine,
    shown: &mut f64,
) -> Option<f64> {
    let (gx, gy, gz) = (g.first()?, g.get(1)?, g.get(2)?);
    if !(gx.len() == den.len() && gy.len() == den.len() && gz.len() == den.len()) {
        return None;
    }
    let first: Vec<[Ivl; 4]> = (0..den.len())
        .map(|m| Some([*gx.get(m)?, *gy.get(m)?, *gz.get(m)?, *den.get(m)?]))
        .collect::<Option<_>>()?;
    // (a part's bound, and the larger of the ratios at its two ends)
    let measure = |c: &[[Ivl; 4]]| -> Option<(f64, f64)> {
        let mut upper = 0.0_f64;
        for x in c {
            let size = norm_upper(V3 {
                x: x[0],
                y: x[1],
                z: x[2],
            })?;
            let d = x[3].lo;
            upper = upper.max(if d > 0.0 && d.is_finite() {
                (Ivl::from(size) / Ivl::from(d)).hi
            } else {
                f64::INFINITY
            });
        }
        let mut lower = 0.0_f64;
        for x in [c.first()?, c.last()?] {
            let d = x[3].hi;
            if d > 0.0 && d.is_finite() {
                let size = norm_lower(V3 {
                    x: x[0],
                    y: x[1],
                    z: x[2],
                })?;
                lower = lower.max((Ivl::from(size) / Ivl::from(d)).lo);
            }
        }
        Some((upper, lower))
    };
    let (upper, lower) = measure(&first)?;
    *shown = shown.max(lower);
    let mut parts: Vec<(Vec<[Ivl; 4]>, f64)> = vec![(first, upper)];
    loop {
        let (at, worst) = parts
            .iter()
            .enumerate()
            .map(|(i, (_, b))| (i, *b))
            .fold((0, f64::NEG_INFINITY), |a, b| if b.1 > a.1 { b } else { a });
        // (within `floor` of a gap shown past the target: no cut decides more)
        let close = worst.is_finite()
            && *shown > refine.target
            && (Ivl::from(worst) - Ivl::from(*shown)).hi <= refine.floor;
        if worst <= refine.target || close || parts.len() >= refine.pieces {
            break;
        }
        // (the worst part's left half takes its place, its right half goes last)
        let slot = parts.get_mut(at)?;
        let (left, right) = split_bezier(&slot.0, 0.5);
        let (left_bound, left_lower) = measure(&left)?;
        let (right_bound, right_lower) = measure(&right)?;
        *shown = shown.max(left_lower).max(right_lower);
        *slot = (left, left_bound);
        parts.push((right, right_bound));
    }
    let worst = parts.iter().map(|(_, b)| *b).fold(0.0_f64, f64::max);
    worst.is_finite().then_some(worst)
}

/// Not upstream (#24801): for [`composed_piece_bound`], how far the surface at a trim point
/// past the net's end can be from the surface at the clamped point, over the hull of the trim
/// piece's points `tw`: 0 for a hull in the net. Past the end, the evaluation runs the end
/// span's polynomial on (`S~`), while the B-rep query's bisection reads the surface at the
/// clamped point `W^` with a slack; the composed bound with the move into the span is one on
/// `|C - S(W^)|`, and with this slack, `sup |S~(W) - S(W^)|` over the hull as the caller reads
/// it (`past_end`: the B-rep query from the first partials of `S~` enclosed over the hull), it is
/// one on `|C - S~(W)|` too, whichever reading a caller takes. `None` where the hull is not
/// enclosed (a weight running to zero past the end) or the caller has no reading past the end:
/// no bound.
fn past_end_slack(
    tw: &[[Ivl; 3]],
    net: &Nurbs,
    [ku, kv]: &[Vec<f64>; 2],
    past_end: PastEnd,
) -> Option<f64> {
    let (u, v) = (hull_along(tw, 0)?, hull_along(tw, 1)?);
    let inside =
        |x: Ivl, k: &[f64]| -> Option<bool> { Some(*k.first()? <= x.lo && x.hi <= *k.last()?) };
    if inside(u, ku)? && inside(v, kv)? {
        return Some(0.0);
    }
    past_end(net, u, v)
}

/// The hull of the coordinate `c` (0 for `u`, 1 for `v`) of a trim piece's points `tw`; `None`
/// unless finite.
fn hull_along(tw: &[[Ivl; 3]], c: usize) -> Option<Ivl> {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for t in tw {
        let x = coordinate(*t.get(c)?, *t.get(2)?);
        lo = lo.min(x.lo);
        hi = hi.max(x.hi);
    }
    (lo.is_finite() && hi.is_finite() && lo <= hi).then(|| Ivl::new(lo, hi))
}

/// The first point of a curve's homogeneous points `cw`, for [`from_reference`]: a stored
/// point's own numbers, else a point of its enclosure; any point will do, the move changes no
/// difference.
fn first_point(cw: &[[Ivl; 4]]) -> Option<[Ivl; 3]> {
    let [x, y, z, w] = cw.first()?.map(|c| c.lo);
    Some([x / w, y / w, z / w].map(Ivl::from))
}

/// The homogeneous point `h` taken from the point `reference`: `(x - r w, w)`.
fn from_reference(h: [Ivl; 4], reference: [Ivl; 3]) -> [Ivl; 4] {
    let [x, y, z, w] = h;
    let [rx, ry, rz] = reference;
    [x - rx * w, y - ry * w, z - rz * w, w]
}

/// Not upstream (#37028): for [`composed_piece_bound`], the patch a trim piece `tw` is composed
/// with as it stands, a rounding past a knot or not (its spans in `u` and `v`), and how far the
/// surface can be from that patch's polynomial run on past the knot, over the piece's hull.
///
/// A piece cut at a knot passes it by the roundings of the cut. Moving it into its patch
/// ([`fit_in_span`]) moves all of it by [`FIT_MARGIN`] of the span, and that costs the surface's
/// speed: 2.9e-8 mm on a cone of radius 1200 whose rim may lie 5e-8 mm off. The composition does
/// not need the piece in the patch: `H` and `H_w` are the patch's polynomials wherever the trim
/// runs, and their Bernstein coefficients bound them over the piece whatever their signs. Past a
/// knot inside the net the surface is the next patch, which meets this one at the knot, so the two
/// part there only with the step in their slope times the overshoot ([`run_on_difference`]).
/// Past the net's own ends there is no next patch: the evaluation runs this one on, and
/// [`past_end_slack`] counts the clamped reading.
///
/// `None` (the piece is moved instead) for a hull more than [`COMPOSED_CUT_PAST`] of its span past
/// it, or one that passes a knot inside the net while its other coordinate leaves its own span.
pub(crate) fn run_on_slack(
    tw: &[[Ivl; 3]],
    net: &Nurbs,
    knots: &[Vec<f64>; 2],
    reference: [Ivl; 3],
) -> Option<(usize, usize, f64)> {
    let mut at = [0_usize; 2];
    let mut inside = [true; 2];
    // (the direction, whether past the span's upper end, how far)
    let mut crossed: Vec<(usize, bool, f64)> = Vec::new();
    for (c, k) in knots.iter().enumerate() {
        let hull = hull_along(tw, c)?;
        let spans = k.len().checked_sub(1)?;
        let middle = 0.5 * hull.lo + 0.5 * hull.hi;
        let a = k
            .get(..spans)?
            .partition_point(|&x| x <= middle)
            .saturating_sub(1);
        let (ka, kb) = (*k.get(a)?, *k.get(a + 1)?);
        let most = COMPOSED_CUT_PAST * (kb - ka);
        let below = (Ivl::from(ka) - Ivl::from(hull.lo)).hi;
        let above = (Ivl::from(hull.hi) - Ivl::from(kb)).hi;
        if hull.lo < ka {
            if below.is_nan() || below > most {
                return None;
            }
            if a > 0 {
                crossed.push((c, false, below));
            }
        }
        if hull.hi > kb {
            if above.is_nan() || above > most {
                return None;
            }
            if a + 1 < spans {
                crossed.push((c, true, above));
            }
        }
        *at.get_mut(c)? = a;
        *inside.get_mut(c)? = ka <= hull.lo && hull.hi <= kb;
    }
    let mut slack = 0.0_f64;
    for (c, upper, over) in crossed {
        if !*inside.get(1 - c)? {
            return None;
        }
        slack = slack.max(run_on_difference(
            net,
            knots,
            reference,
            at,
            (c, upper),
            over,
        )?);
    }
    let [a, b] = at;
    Some((a, b, slack))
}

/// Not upstream (#37028): for [`run_on_slack`], a bound on how far the polynomial of the net's
/// patch `at`, run on by at most `over` past the end of its span in the direction `c` (its upper
/// end where `upper`), is from the next patch there, over the patch's span in the other direction.
///
/// Along each line of points across the knot, let `A` and `B` be the two patches' homogeneous
/// curves of degree `n` over spans `h_A` and `h_B`, their points `A_i` and `B_i` counted from the
/// knot. The net is continuous, so `A_0 = B_0`, and at a distance `s <= over` past the knot
/// `|A - B| <= s max |A' - B'|`. At the knot `A' - B' = -(n / h_A (A_1 - A_0) + n / h_B (B_1 -
/// B_0))`, and each slope changes by at most `s` times its second derivative's bound, `n (n - 1) /
/// h^2` times the largest `|X_i - 2 X_(i+1) + X_(i+2)|`: for `B` within its span the Bernstein sum
/// is 1, for `A` past its own it is at most `(1 + 2 over / h_A)^(n - 2)`. The surface is an average
/// of the lines, so with `e` the largest such bound on the points `(x, y, z)` and `ω` that on the
/// weights, and `S_B = B / B_w` no further than `r` (the next patch's points' largest distance)
/// from `reference`, `A / A_w - B / B_w = ((A - B) - S_B (A_w - B_w)) / A_w` is at most
/// `(e + r ω) / (w_min - ω)`, `w_min` the next patch's least weight. A net with one slope on both
/// sides of its knot is off by the overshoot squared.
///
/// `None` past the next span, for a weight not shown positive or a bound that is not finite.
pub(crate) fn run_on_difference(
    net: &Nurbs,
    knots: &[Vec<f64>; 2],
    reference: [Ivl; 3],
    at: [usize; 2],
    (c, upper): (usize, bool),
    over: f64,
) -> Option<f64> {
    let (n, across) = if c == 0 {
        (net.p, net.q)
    } else {
        (net.q, net.p)
    };
    let mut next = at;
    let slot = next.get_mut(c)?;
    *slot = if upper {
        slot.checked_add(1)?
    } else {
        slot.checked_sub(1)?
    };
    let k = knots.get(c)?;
    let width = |j: usize| -> Option<Ivl> {
        let h = Ivl::from(*k.get(j + 1)?) - Ivl::from(*k.get(j)?);
        h.is_positive().then_some(h)
    };
    let (h_own, h_next) = (width(*at.get(c)?)?, width(*next.get(c)?)?);
    if over.is_nan() || over > h_next.lo {
        return None;
    }
    let patch = |[a, b]: [usize; 2]| -> Option<Vec<[Ivl; 4]>> {
        let points = net_patch(net, knots, a, b)?;
        Some(
            points
                .into_iter()
                .map(|h| from_reference(h, reference))
                .collect(),
        )
    };
    let (own, next) = (patch(at)?, patch(next)?);
    // (the `i`-th point from the knot of the line `j`)
    let point = |points: &[[Ivl; 4]], from_end: bool, i: usize, j: usize| {
        let i = if from_end { n.checked_sub(i)? } else { i };
        let (row, column) = if c == 0 { (i, j) } else { (j, i) };
        points.get(row * (net.q + 1) + column).copied()
    };
    let sizes = |v: [Ivl; 4]| -> Option<[Ivl; 2]> {
        let [x, y, z, w] = v;
        Some([Ivl::from(norm_upper(V3 { x, y, z })?), Ivl::from(w.mag())])
    };
    let degree = Ivl::from(n as f64);
    let over = Ivl::from(over);
    let mut run_on = Ivl::from(1.0);
    for _ in 2..n {
        run_on = run_on * (Ivl::from(1.0) + Ivl::from(2.0) * over / h_own);
    }
    let mut off = [0.0_f64; 2];
    for j in 0..=across {
        let mut step = [Ivl::from(0.0); 4];
        let mut bend = [Ivl::from(0.0); 2];
        for (points, from_end, h, sum) in [
            (&own, upper, h_own, run_on),
            (&next, !upper, h_next, Ivl::from(1.0)),
        ] {
            let slope = degree / h;
            let (first, second) = (
                point(points, from_end, 0, j)?,
                point(points, from_end, 1, j)?,
            );
            for (s, (x0, x1)) in step.iter_mut().zip(first.into_iter().zip(second)) {
                *s = *s + slope * (x1 - x0);
            }
            let mut most = [0.0_f64; 2];
            for i in 2..=n {
                let (x, y, z) = (
                    point(points, from_end, i - 2, j)?,
                    point(points, from_end, i - 1, j)?,
                    point(points, from_end, i, j)?,
                );
                let mut second = x;
                for (s, (y, z)) in second.iter_mut().zip(y.into_iter().zip(z)) {
                    *s = *s - Ivl::from(2.0) * y + z;
                }
                for (m, size) in most.iter_mut().zip(sizes(second)?) {
                    *m = m.max(size.hi);
                }
            }
            let curved = slope * (degree - Ivl::from(1.0)) / h * sum;
            for (b, m) in bend.iter_mut().zip(most) {
                *b = *b + curved * Ivl::from(m);
            }
        }
        for (most, (step, bend)) in off.iter_mut().zip(sizes(step)?.into_iter().zip(bend)) {
            *most = most.max((over * (step + over * bend)).hi);
        }
    }
    let (mut least, mut reach) = (f64::INFINITY, 0.0_f64);
    for &[x, y, z, w] in &next {
        if !w.is_positive() {
            return None;
        }
        least = least.min(w.lo);
        reach = reach.max((Ivl::from(norm_upper(V3 { x, y, z })?) / w).hi);
    }
    let [e, omega] = off.map(Ivl::from);
    let weight = Ivl::from(least) - omega;
    if !weight.is_positive() {
        return None;
    }
    let slack = ((e + Ivl::from(reach) * omega) / weight).hi;
    slack.is_finite().then_some(slack)
}

/// Not upstream: for [`composed_piece_bound`], the parameter in `(0, 1)` at which to cut a
/// trim piece (homogeneous `(U, V, Ω)` points `tw`) whose hull passes the span of the net's
/// distinct knots `knots` it mostly lies in by more than [`COMPOSED_CUT_PAST`] of that span
/// (and more than [`knot_roundings`]), in `u` first, then in `v`: where the piece's coordinate meets the knot it passes, found by
/// bisection on the points' midpoints, or the middle where its ends do not straddle the knot.
/// Any cut is sound (each part is bounded as it is); this one leaves the parts on either side
/// of the knot. `None` where the hull passes no knot by that much.
fn knot_crossing(tw: &[[Ivl; 3]], knots: &[Vec<f64>; 2]) -> Option<f64> {
    for (c, k) in knots.iter().enumerate() {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for t in tw {
            let x = coordinate(*t.get(c)?, *t.get(2)?);
            lo = lo.min(x.lo);
            hi = hi.max(x.hi);
        }
        if !(lo.is_finite() && hi.is_finite()) {
            return None;
        }
        let spans = k.len().checked_sub(1)?;
        let middle = 0.5 * lo + 0.5 * hi;
        let a = k
            .get(..spans)?
            .partition_point(|&x| x <= middle)
            .saturating_sub(1);
        let (ka, kb) = (*k.get(a)?, *k.get(a + 1)?);
        // (#41474: a cut only finds the knot to its roundings, so past it by those there is
        // nothing to cut, however short the span is)
        let slack = (COMPOSED_CUT_PAST * (kb - ka)).max(knot_roundings(ka, kb));
        let knot = if lo < ka - slack {
            ka
        } else if hi > kb + slack {
            kb
        } else {
            continue;
        };
        // (the coordinate at `s` on the points' midpoints, by de Casteljau)
        let at = |s: f64| -> Option<f64> {
            let mut pts: Vec<[f64; 2]> = tw
                .iter()
                .map(|t| Some([t.get(c)?.mid(), t.get(2)?.mid()]))
                .collect::<Option<_>>()?;
            for level in 1..pts.len() {
                for i in 0..pts.len() - level {
                    let (x0, x1) = (*pts.get(i)?, *pts.get(i + 1)?);
                    *pts.get_mut(i)? = [
                        (1.0 - s).mul_add(x0[0], s * x1[0]),
                        (1.0 - s).mul_add(x0[1], s * x1[1]),
                    ];
                }
            }
            let [x, w] = *pts.first()?;
            Some(x / w - knot)
        };
        let (f0, f1) = (at(0.0)?, at(1.0)?);
        let mut s = 0.5;
        if f0.is_finite() && f1.is_finite() && (f0 < 0.0) != (f1 < 0.0) {
            let (mut a0, mut a1) = (0.0_f64, 1.0_f64);
            for _ in 0..60 {
                let m = 0.5 * (a0 + a1);
                if (at(m)? < 0.0) == (f0 < 0.0) {
                    a0 = m;
                } else {
                    a1 = m;
                }
            }
            s = 0.5 * (a0 + a1);
        }
        return (s > 0.0 && s < 1.0).then_some(s);
    }
    None
}

/// Not upstream: the Bézier points `pts` (homogeneous, enclosed) cut at `s` in `(0, 1)` by de
/// Casteljau, as enclosures of the exact points of the two parts, each over `[0, 1]`: the part
/// over `[0, s]`, then the part over `[s, 1]`. `s` is an enclosure of the exact cut parameter
/// ([`bezier_part`]'s fractions) or that parameter itself. Each new coordinate is a convex
/// combination of the two it comes from, so its enclosure is cut to their hull: a coordinate the
/// points share stays exact (a trim along its net's end row stays on it). It is the narrower of
/// two forms of it, each an enclosure, so their common part is one too: `x0 + s (x1 - x0)`
/// rounds the small difference of near points, but counts `x0`'s width twice, doubling it a
/// level at a half (a piece of degree 17 or 51 comes out as wide as its points lie apart);
/// `(1 - s) x0 + s x1` (#36256) keeps the mean of the two widths, but rounds products of the
/// coordinates' own size.
pub(crate) fn split_bezier<const N: usize>(
    pts: &[[Ivl; N]],
    s: impl Into<Ivl>,
) -> (Vec<[Ivl; N]>, Vec<[Ivl; N]>) {
    let t = s.into();
    let rest = Ivl::from(1.0) - t;
    let mut work: Vec<[Ivl; N]> = pts.to_vec();
    let n = work.len();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for level in 0..n {
        left.extend(work.first().copied());
        right.extend(work.get(n - 1 - level).copied());
        for i in 0..n - 1 - level {
            if let (Some(&x0), Some(&x1)) = (work.get(i), work.get(i + 1)) {
                if let Some(slot) = work.get_mut(i) {
                    *slot = core::array::from_fn(|c| {
                        let (a, b) = (x0.get(c).copied(), x1.get(c).copied());
                        let (Some(a), Some(b)) = (a, b) else {
                            return Ivl::from(f64::NAN);
                        };
                        let (x, y) = (a + t * (b - a), rest * a + t * b);
                        Ivl {
                            lo: x.lo.max(y.lo).max(a.lo.min(b.lo)),
                            hi: x.hi.min(y.hi).min(a.hi.max(b.hi)),
                        }
                    });
                }
            }
        }
    }
    right.reverse();
    (left, right)
}

/// The share of a span [`fit_in_span`] keeps clear at each end: a few thousand roundings, so
/// the scaled points' enclosures lie inside, and a move of at most this share of the span
/// added to the bound.
const FIT_MARGIN: f64 = 1.0e-12;

/// Not upstream (#41474): the roundings of a parameter near the knots `ka` and `kb`, a few of
/// them: how wide the enclosure of a coordinate there is after a cut or a scaling. On a span far
/// shorter than its knots are large (the last piece of an edge that ends a hair past a knot),
/// this is more than the shares [`FIT_MARGIN`] and [`COMPOSED_CUT_PAST`] of the span.
fn knot_roundings(ka: f64, kb: f64) -> f64 {
    16.0 * f64::EPSILON * ka.abs().max(kb.abs())
}

/// For [`composed_segment_bound`]: the span of the distinct knots `k` the trim segment's
/// coordinate `c` (0 for `u`, 1 for `v`) lies in, the first and last span its control points
/// reach, and how far at most they were moved into it (0 where they lie in it). Points past it
/// are scaled into it about its middle `m`, `x~ = m + λ (x - m)` in each homogeneous point
/// (`λ` rounded down, the result checked in the span), which moves each point of the segment
/// by `(1 - λ) |x - m|`, at most `(1 - λ) max_i |x_i - m|`, through the spans between the
/// points and the span. A point past the net's end by at most [`COMPOSED_CUT_PAST`] of the end
/// span is scaled the same way; its clamped point is no further from its scaled point than
/// itself, within the end span (the rest of its move, past the end, is
/// [`past_end_slack`]'s). `None` further past the
/// net's ends, where the points reach past the span's neighbours (the move would run through
/// spans whose speed is not taken), or where the scaled points are not shown in the span.
pub(crate) fn fit_in_span(
    tw: &mut [[Ivl; 3]],
    c: usize,
    k: &[f64],
) -> Option<(usize, [usize; 2], f64)> {
    let (&first, &last) = (k.first()?, k.last()?);
    let spans = k.len().checked_sub(1)?;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for t in tw.iter() {
        let x = coordinate(*t.get(c)?, *t.get(2)?);
        lo = lo.min(x.lo);
        hi = hi.max(x.hi);
    }
    // (#24801: past the net's ends only by a rounding, [`COMPOSED_CUT_PAST`] of the end span;
    // the ends themselves always, where that share is under a rounding of a knot)
    let first_span = Ivl::from(*k.get(1)?) - Ivl::from(first);
    let last_span = Ivl::from(last) - Ivl::from(*k.get(spans.checked_sub(1)?)?);
    // (#41474: or by the distance at which the kernel makes two knots one: an edge that runs that
    // far past a knot is on a net that ends there)
    let one = crate::geom::tol::scaled_zero2(&first, &last);
    let floor = (Ivl::from(first) - Ivl::from(COMPOSED_CUT_PAST) * first_span)
        .hi
        .min(first - one);
    let ceiling = (Ivl::from(last) + Ivl::from(COMPOSED_CUT_PAST) * last_span)
        .lo
        .max(last + one);
    if !(floor <= lo && hi <= ceiling) {
        return None;
    }
    let middle = 0.5 * (lo + hi);
    // (the last span that starts at or below the middle: the knots are distinct and ascending;
    // the first span for a hull wholly a rounding below the net's first knot)
    let a = k
        .get(..spans)?
        .partition_point(|&x| x <= middle)
        .saturating_sub(1);
    let (ka, kb) = (*k.get(a)?, *k.get(a + 1)?);
    // (a point past the net's end moves within the end span, from the net's end inwards)
    let reach = [
        if lo < ka && a > 0 { a - 1 } else { a },
        if hi > kb && a + 1 < spans { a + 1 } else { a },
    ];
    // (every point moves between where it is and the span, so the hull must lie in the spans
    // `reach` names, whose speeds bound the move, or past the net's end next to them)
    if lo.max(first) < *k.get(reach[0])? || hi.min(last) > *k.get(reach[1] + 1)? {
        return None;
    }
    if ka <= lo && hi <= kb {
        return Some((a, reach, 0.0));
    }
    let m = Ivl::from(0.5 * ka + 0.5 * kb);
    let mut far = 0.0_f64;
    for t in tw.iter() {
        far = far.max((coordinate(*t.get(c)?, *t.get(2)?) - m).mag());
    }
    // (the scaled points are aimed a little inside the span, [`FIT_MARGIN`] of its size, so
    // that their enclosures, a few roundings wide, are shown in it; #41474: on a span so short
    // that this share is under those roundings, by the roundings themselves)
    let half = (m - Ivl::from(ka)).lo.min((Ivl::from(kb) - m).lo);
    for margin in [
        Ivl::from(FIT_MARGIN) * Ivl::from(half),
        Ivl::from(knot_roundings(ka, kb)),
    ] {
        let aim = (Ivl::from(half) - margin).lo;
        let lambda = (Ivl::from(aim) / Ivl::from(far)).lo;
        if !(lambda > 0.0 && lambda < 1.0) {
            return None;
        }
        let lambda = Ivl::from(lambda);
        let scaled: Option<Vec<Ivl>> = tw
            .iter()
            .map(|t| {
                let (x, w) = (*t.get(c)?, *t.get(2)?);
                let x = m * w + lambda * (x - m * w);
                let at = coordinate(x, w);
                (ka <= at.lo && at.hi <= kb).then_some(x)
            })
            .collect();
        if let Some(scaled) = scaled {
            for (t, x) in tw.iter_mut().zip(scaled) {
                *t.get_mut(c)? = x;
            }
            let shift = ((Ivl::from(1.0) - lambda) * Ivl::from(far)).hi;
            return shift.is_finite().then_some((a, reach, shift));
        }
    }
    None
}

/// The coordinate `x / w` of a homogeneous point, enclosed: `x` itself for a weight of exactly 1
/// (an interval quotient would widen it by a rounding, and a point on the net's end would seem
/// past it).
pub(crate) fn coordinate(x: Ivl, w: Ivl) -> Ivl {
    if w.lo == 1.0 && w.hi == 1.0 {
        x
    } else {
        x / w
    }
}

/// Upper bounds `(L_u, L_v)` on the speed of the net `net` along `u` and along `v` over the
/// patches of the spans `u_reach` by `v_reach` (first and last, of the distinct `knots`). Each
/// iso curve of a rational Bézier patch has points that are its own averaged (weights between
/// the patch's least and largest), so its speed is at most `2 p w_max diam / (h w_min)`, as
/// [`row_lipschitz`](super::trim_row_gap::row_lipschitz) bounds a row's; the net is continuous across its knots, so the largest
/// over the patches bounds it across them.
///
/// #41474: where the weights do not change across the iso curves (every weight of a row of points
/// across them is one, as on an extrusion's or a ruled band's net), an iso curve's points are the
/// rows' own averages with the same shares for each, so two of them differ by an average of the
/// differences between the rows' points at one place: `diam` is then the largest of those only. On
/// a patch far longer across than along (a flat band's very short last span), the patch's own
/// size over that short span would be a speed millions of times the net's.
fn patch_speeds(
    net: &Nurbs,
    knots: &[Vec<f64>; 2],
    u_reach: [usize; 2],
    v_reach: [usize; 2],
) -> Option<(f64, f64)> {
    let (p, q) = (net.p, net.q);
    let [ku, kv] = knots;
    let (mut lu, mut lv) = (0.0_f64, 0.0_f64);
    for a in u_reach[0]..=u_reach[1] {
        for b in v_reach[0]..=v_reach[1] {
            let (mut points, mut weights): (Vec<V3<Ivl>>, Vec<Ivl>) = Default::default();
            let (mut w_max, mut w_min) = (0.0_f64, f64::INFINITY);
            for [x, y, z, w] in net_patch(net, knots, a, b)? {
                w_max = w_max.max(w.hi);
                w_min = w_min.min(w.lo);
                if w_min.is_nan() || w_min <= 0.0 {
                    return None;
                }
                points.push(V3 {
                    x: x / w,
                    y: y / w,
                    z: z / w,
                });
                weights.push(w);
            }
            let mut diam = 0.0_f64;
            for x in &points {
                for y in &points {
                    diam = diam.max(norm_upper(minus(*x, *y))?);
                }
            }
            // (the points at `(i, k)`, row by row; the largest difference along `i`, then `k`)
            let place = |i: usize, k: usize| i * (q + 1) + k;
            // (weights known exactly, and the same)
            let same = |a: &Ivl, b: &Ivl| a.lo == a.hi && b.lo == b.hi && a.lo == b.lo;
            let along = |n: usize, across: usize, at: &dyn Fn(usize, usize) -> usize| {
                let mut most = 0.0_f64;
                for c in 0..=across {
                    for i in 0..=n {
                        if !same(weights.get(at(i, c))?, weights.get(at(i, 0))?) {
                            return Some(diam);
                        }
                        for j in 0..i {
                            let gap = minus(*points.get(at(i, c))?, *points.get(at(j, c))?);
                            most = most.max(norm_upper(gap)?);
                        }
                    }
                }
                Some(most)
            };
            let along_u = along(p, q, &|i, c| place(i, c))?;
            let along_v = along(q, p, &|k, c| place(c, k))?;
            let hu = Ivl::from(*ku.get(a + 1)?) - Ivl::from(*ku.get(a)?);
            let hv = Ivl::from(*kv.get(b + 1)?) - Ivl::from(*kv.get(b)?);
            if !(hu.is_positive() && hv.is_positive()) {
                return None;
            }
            let ratio = |diam: f64| Ivl::from(w_max) * Ivl::from(diam) / Ivl::from(w_min);
            lu = lu.max((Ivl::from(2.0 * p as f64) * ratio(along_u) / hu).hi);
            lv = lv.max((Ivl::from(2.0 * q as f64) * ratio(along_v) / hv).hi);
        }
    }
    (lu.is_finite() && lv.is_finite()).then_some((lu, lv))
}

/// Pascal's triangle up to [`NEAR_MAX_DEGREE`] (0 past each row's end), made once. Each
/// `C(n, k)` is the product `Π_{i=1..k} (n - k + i) / i` in integers: after `i` factors it is
/// `C(n - k + i, i)`, so each division is exact, and the largest value before one,
/// `i C(n - k + i, i)`, is at most `56 C(56, 28)`, far below `2^64`. The largest entry,
/// `C(56, 28) = 7648690600760440`, is below `2^53`, so each is exact as an `f64`.
static BINOMIALS: std::sync::LazyLock<[[f64; NEAR_MAX_DEGREE + 1]; NEAR_MAX_DEGREE + 1]> =
    std::sync::LazyLock::new(|| {
        core::array::from_fn(|n| {
            core::array::from_fn(|k| {
                if k > n {
                    return 0.0;
                }
                (1..=k).fold(1_u64, |c, i| c * (n - k + i) as u64 / i as u64) as f64
            })
        })
    });

/// `C(n, k)`, exactly; `None` past [`NEAR_MAX_DEGREE`] or for `k > n`.
pub(crate) fn binomial(n: usize, k: usize) -> Option<f64> {
    if k > n {
        return None;
    }
    BINOMIALS.get(n)?.get(k).copied()
}

/// The Bernstein coefficients over `[0, 1]` of the product of two polynomials given by
/// theirs, enclosed: `c_m = Σ_{i+k=m} C(a, i) C(b, k) / C(a + b, m) x_i y_k`.
pub(crate) fn bernstein_product(x: &[Ivl], y: &[Ivl]) -> Option<Vec<Ivl>> {
    let (a, b) = (x.len().checked_sub(1)?, y.len().checked_sub(1)?);
    let degree = a.checked_add(b)?;
    if degree > NEAR_MAX_DEGREE {
        return None;
    }
    let mut out = vec![Ivl::from(0.0); degree + 1];
    for (i, &xi) in x.iter().enumerate() {
        let ci = binomial(a, i)?;
        for (k, &yk) in y.iter().enumerate() {
            let denominator = binomial(degree, i + k)?;
            // Each positive integer product is at most its denominator by
            // Vandermonde's identity. All these integers are below 2^53,
            // so the multiplication is exact. Enclose the rounded quotient.
            let numerator = ci * binomial(b, k)?;
            let c = if numerator == denominator {
                Ivl::from(1.0)
            } else {
                let fraction = numerator / denominator;
                Ivl::new(next_down(fraction), next_up(fraction))
            };
            let slot = out.get_mut(i + k)?;
            *slot = *slot + c * xi * yk;
        }
    }
    Some(out)
}

/// The Bernstein coefficients of `x^0, ..., x^n` for the polynomial with coefficients `x`
/// (`x^0` the constant 1, of degree 0).
fn bernstein_powers(x: &[Ivl], n: usize) -> Option<Vec<Vec<Ivl>>> {
    let mut out = vec![vec![Ivl::from(1.0)]];
    for _ in 0..n {
        let next = bernstein_product(out.last()?, x)?;
        out.push(next);
    }
    Some(out)
}
