//! A pcurve along a patch's boundary for an edge that lies on the boundary but runs at a pace of
//! its own: the straight line `(u₀, g(t))` with `g` a monotone piecewise-linear map from the
//! edge's parameter to the boundary's, and a certified bound of how far the edge is from where
//! that pcurve puts it.
//!
//! The map is found by projecting points of the edge onto the boundary (a search: nothing here
//! trusts it). The bound does not depend on how `g` was found. With `g` linear on `[τ_k, τ_{k+1}]`
//! and `g(τ_k) = γ_k`, the lift of the pcurve there is `B(g(t))`, the boundary `B` on
//! `[γ_k, γ_{k+1}]` at an affine pace. A polynomial's restriction to an interval is a polynomial
//! of the same degree whose Bézier points do not depend on the pace, so on a span of `B`
//! containing the interval they are the blossom of the span's Bézier points at the interval's
//! ends. The pieces over `k` joined at their shared ends are a spline `R` of degree `p` (knots
//! `τ_k` of multiplicity `p`) that is *exactly* the lift, and the edge is compared with `R` at
//! equal parameter: [`certified_distance`] and the extraction's rounding.
//!
//! Every piece must lie in one span of `B`, so the breakpoints include the parameter of each
//! interior knot of `B` that `g` passes (a piece over a knot would have a knot at an unknown
//! parameter of `t`); where that cannot be arranged there is no proof.
//!
//! Rounding (docs/definitions-and-certificates.md §4.4). `M` is the largest coordinate of the
//! boundary's and the edge's control points.
//!
//! 1. The boundary's Bézier decomposition: as [`certified_distance`] counts a refinement, `I`
//!    insertions carry `γ_(12 (I + 1))` of `2 M` per coordinate.
//! 2. A local parameter `λ = fl(fl(γ − κ_j) / fl(κ_{j+1} − κ_j))` is off its exact value by at
//!    most `δ = γ₂` (`λ` in `[0, 1]`, two roundings). The sub-extraction at the computed `λ` is
//!    then the exact sub-extraction at a parameter within `δ` of the intended one, which moves
//!    each point of the piece by at most `δ` times the largest derivative of the span's Bézier
//!    curve, `p` times its largest control difference `D`: `δ p D`.
//! 3. The blossom at the computed parameters: each of the `p` levels forms `fl((1 − λ) x + λ y)`
//!    with `fl(1 − λ)` one rounding (`λ` and `fl(1 − λ)` sum to within `u` of 1), an error of at
//!    most `γ₃` of the larger magnitude, which is at most `M` (a convex combination does not grow
//!    it); the levels add, and each earlier error is passed on whole: `p γ_(3 p + 3) M ≤
//!    γ_(8 p² + 8) M` per coordinate, with room.
//!
//! The control points of `R` are then within `e = (1) + (3)` per coordinate, which moves a point
//! by at most `2 e` and so the spline by at most `2 e` (every point of `R` is a convex
//! combination of its control points). The bound is `(certified + 2 e + δ p D) (1 + γ₈)`.
//!
//! A rational edge or boundary (a circle's quarter along a loft's rational end row) is mapped
//! the same way, and its bound is the composed bound of the edge against the pcurve on the
//! boundary held as a patch of two equal rows, `S(u, v) = B(v)` ([`composed_gap_bound`], every
//! rounding included there, the proof the B-rep query's same-parameter bound takes first):
//! `S(0, g(t))` is `B(g(t))`, the lift on the face, whose boundary row the pcurve runs on is
//! that same copy of a row of its net. On each piece the edge's Bézier segment `X / X_w` and the
//! row's `H / H_w` at the pcurve are multiplied out, and the gap there is at most the largest
//! coefficient of `X H_w - H X_w` over the least of `X_w H_w` (both in Bernstein form, the
//! weights positive). The composition reads the net as Bézier patches: where the boundary is no
//! chain of Bézier segments (a loft's row of two C¹ spans), the edge is held as the patch instead
//! (a circle's arc is a chain), and the boundary is compared with it at the inverse map, which
//! pairs the same points. The certificate of the steps above, which compares two polynomial
//! curves at equal parameter, does not apply to two rational curves of other weights.
//!
//! Two rational curves of one degree get the exact Möbius map instead
//! ([`super::boundary_mobius`]), and never this one: this module maps every other pair.
//!
//! 3D curves of degree 1 to [`MAX_DEGREE`], with positive weights where they are rational, the
//! boundary clamped, only.

use super::vec::VecExt;
use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::geom::tol::scaled_zero2;
use crate::kernel::CancelToken;
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::crv_deviation::{certified_distance, norm_up};
use crate::nurbs::knots::{Side, MAX_DEGREE};
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::surface::surface::composed_trim_gap::{composed_gap_bound, Refine, NEAR_RATIO_PIECES};
use crate::surface::surface::trim_row_gap::bezier_chain;

/// The most points of the pcurve: a spline of the portable B-rep record has at most 4096
/// (`solidcore_record::brep`), the breakpoints at the boundary's knots included.
const MOST_POINTS: usize = 4096;
/// The most pieces of the map before the knots of the boundary are added to its breakpoints. The
/// straight pieces leave an error that falls with the square of their length and grows with the
/// boundary's speed (mm per unit of parameter), so a long boundary at an uneven pace needs
/// thousands: a 400 mm one with an edge at a rough pace takes about 3300 to bring the bound to
/// 2e-4 mm.
const MOST_PIECES: usize = 3900;
/// The map is not refined further once its bound is within this fraction of the cap (a tenth).
const SETTLED: f64 = 10.0;
/// Pieces of the first, even, try.
const FIRST_PIECES: usize = 8;
/// Samples of the boundary per span for the first guess of a projection.
const PER_SPAN: usize = 24;
/// How many caps the edge may miss the boundary by at a sampled point before it is no boundary's.
const MISS: f64 = 4.0;
/// How far (in samples) either way a projection looks from where the map says it should be.
const WINDOW: usize = 3 * PER_SPAN;

/// The map `g` and the bound of the pcurve it gives.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Reparam {
    /// The edge's parameters `τ_k`, increasing, from the interval's start to its end.
    pub(super) params: Vec<f64>,
    /// The boundary's parameters `γ_k = g(τ_k)`, monotone (increasing, or decreasing where the
    /// edge runs against the boundary), from one end of the boundary to the other.
    pub(super) iso: Vec<f64>,
    /// A bound of the edge's distance from the lift of the pcurve at every parameter.
    pub(super) gap: f64,
}

thread_local! {
    /// The last few answers, by every number of their question: the importer asks the same one of
    /// an edge more than once (to raise its tolerance, to take the line, to check it).
    static ANSWERS: std::cell::RefCell<Vec<(Vec<u64>, Option<Reparam>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// How many answers are kept.
const KEPT: usize = 16;

/// [`compute`], remembering the answer to this question: exactly the same numbers give exactly
/// the same answer, so a hit is no weaker than a new run (the key is every bit of the question,
/// not a hash of it). A run `cancel` stopped leaves no answer.
///
/// # Errors
///
/// The stop of `cancel` (cancelled, or out of fuel), polled as the proof of a rational pair runs.
pub(super) fn reparametrised(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    interval: [f64; 2],
    cap: f64,
    cancel: Option<&CancelToken>,
) -> crate::Result<Option<Reparam>> {
    let mut key: Vec<u64> = vec![
        u64::from(reversed),
        cap.to_bits(),
        interval[0].to_bits(),
        interval[1].to_bits(),
    ];
    for c in [edge, iso] {
        key.push(c.degree() as u64);
        key.extend(c.knots().iter().map(|k| k.to_bits()));
        key.push(u64::MAX);
        key.extend(
            c.cpts()
                .iter()
                .flat_map(|p| [p.x, p.y, p.z, p.w])
                .map(f64::to_bits),
        );
        key.push(u64::MAX);
    }
    let hit = ANSWERS.with(|a| {
        a.borrow()
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    });
    if let Some(answer) = hit {
        return Ok(answer);
    }
    let answer = compute(edge, iso, reversed, interval, cap, cancel, &mut 0)?;
    ANSWERS.with(|a| {
        let mut a = a.borrow_mut();
        if a.len() >= KEPT {
            a.clear();
        }
        a.push((key, answer.clone()));
    });
    Ok(answer)
}

/// The proved map and gap for `edge` against the boundary curve `iso` over `[t0, t1]`, the
/// bound within `cap`, or `None`. `reversed` means the edge runs from the boundary's end to its
/// start. The edge's knots exactly on `[t0, t1]`.
///
/// The map is refined where the straight piece between two of its points misses the projection of
/// the edge's midpoint by more than a target, which is made a tenth of the cap, then smaller,
/// while the bound keeps falling: it is the edge's own distance from the boundary, plus what the
/// straight pieces leave, which falls with the square of their length. A bound well past the cap
/// after the first try is the edge's own distance, and no refinement lowers it.
///
/// # Errors
///
/// The stop of `cancel`, polled by the proof of a rational pair ([`certify_rational`]).
fn compute(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    [t0, t1]: [f64; 2],
    cap: f64,
    cancel: Option<&CancelToken>,
    tested: &mut usize,
) -> crate::Result<Option<Reparam>> {
    if !(cap.is_finite() && cap > 0.0 && t0.is_finite() && t1.is_finite() && t0 < t1) {
        return Ok(None);
    }
    // A rational curve's weights are positive and finite (a polynomial one has none).
    let rational = edge.is_rational() || iso.is_rational();
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if edge
        .cpts()
        .iter()
        .chain(iso.cpts())
        .any(|p| p.w != NOW && !(p.w.is_finite() && p.w > 0.0))
    {
        return Ok(None);
    }
    let p = iso.degree();
    if p == 0 || p > MAX_DEGREE || edge.degree() == 0 || edge.degree() > MAX_DEGREE {
        return Ok(None);
    }
    let Some(spans) = Spans::of(iso) else {
        return Ok(None);
    };
    let k = iso.knots();
    let (Some(samples), Some(&first), Some(&last)) =
        (spans.samples(iso, reversed), k.first(), k.last())
    else {
        return Ok(None);
    };
    let Some((mut params, mut values)) = first_map(edge, iso, reversed, [t0, t1], cap, &samples)
    else {
        return Ok(None);
    };
    let mut best: Option<Reparam> = None;
    for target in [cap / 10.0, cap / 100.0, cap / 1000.0, cap / 10_000.0] {
        let refined = refine(
            edge,
            iso,
            &samples,
            [first, last],
            [target, MISS * cap],
            !reversed,
            &mut params,
            &mut values,
            tested,
        );
        if refined.is_none() {
            return Ok(None);
        }
        let (mut ps, mut vs) = (params.clone(), values.clone());
        let crossed =
            cross_knots(iso, reversed, &mut ps, &mut vs).filter(|()| ps.len() <= MOST_POINTS);
        let found = match crossed {
            None => None,
            // Within a tenth of the bound at which the map is settled: what is finer changes
            // none of the choices below.
            Some(()) if rational => {
                certify_rational(edge, iso, &ps, &vs, [t0, t1], cap / SETTLED / 10.0, cancel)?
            }
            Some(()) => certify(edge, iso, &spans, &ps, &vs, [t0, t1]),
        };
        let Some(gap) = found else {
            return Ok(best.filter(|b| b.gap <= cap));
        };
        if best.is_none() && gap > 2.0 * cap {
            return Ok(None);
        }
        let improved = best.as_ref().is_none_or(|b| gap < 0.9 * b.gap);
        if improved {
            best = Some(Reparam {
                params: ps,
                iso: vs,
                gap,
            });
        } else {
            break;
        }
        // Well inside the cap: more pieces only shave micrometres off a bound the importer
        // raises the tolerance by, and each costs a point of the exported pcurve.
        if gap <= cap / SETTLED {
            break;
        }
        if params.len() >= MOST_PIECES {
            break;
        }
    }
    Ok(best.filter(|b| b.gap <= cap))
}

/// The first, even, map of `compute`: [`FIRST_PIECES`] pieces of the edge's interval, each end
/// at the projection of the edge's point there, kept monotone. `None` where a point of the edge
/// is well past the cap from the boundary: no boundary's.
fn first_map(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    [t0, t1]: [f64; 2],
    cap: f64,
    samples: &[(f64, Vec3)],
) -> Option<(Vec<f64>, Vec<f64>)> {
    let k = iso.knots();
    let (first, last) = (*k.first()?, *k.last()?);
    let (start, end) = if reversed {
        (last, first)
    } else {
        (first, last)
    };
    let mut params = vec![t0];
    let mut values = vec![start];
    let mut from = 0;
    for i in 1..FIRST_PIECES {
        let t = t0 + (t1 - t0) * (i as f64 / FIRST_PIECES as f64);
        if !(t > *params.last()? && t < t1) {
            continue;
        }
        let on_edge = point(edge, t)?;
        let (s, at) = nearest(iso, samples, from..samples.len(), on_edge)?;
        from = at;
        // The edge's own distance from the boundary: no map and no refinement lowers it, so a
        // point of the edge well past the cap (with room for a search that settles short) is
        // no boundary's.
        if point(iso, s)?.dist(on_edge) > MISS * cap {
            return None;
        }
        let prev = *values.last()?;
        params.push(t);
        values.push(if reversed {
            s.min(prev).max(first)
        } else {
            s.max(prev).min(last)
        });
    }
    params.push(t1);
    values.push(end);
    Some((params, values))
}

/// Splits each piece of the map whose midpoint's projection is more than `target` mm (by the
/// boundary's speed) from the straight piece, until none is or there are [`MOST_PIECES`].
/// `None` where a projection fails.
///
/// Whether a piece is split depends on its own two points alone, so a piece found no worse than
/// the target stays so: it is tested once, and only the halves of a split are tested again.
/// `tested` counts the pieces tested.
#[allow(clippy::too_many_arguments)]
fn refine(
    edge: &NlCurve,
    iso: &NlCurve,
    samples: &[(f64, Vec3)],
    [first, last]: [f64; 2],
    [target, limit]: [f64; 2],
    increasing: bool,
    params: &mut Vec<f64>,
    values: &mut Vec<f64>,
    tested: &mut usize,
) -> Option<()> {
    // Per piece: whether it is tested and found within the target.
    let mut settled = vec![false; params.len().checked_sub(1)?];
    loop {
        let mut split: Vec<(usize, f64, f64)> = Vec::new();
        for i in 0..params.len().checked_sub(1)? {
            if *settled.get(i)? {
                continue;
            }
            let (ta, tb) = (*params.get(i)?, *params.get(i + 1)?);
            let (ga, gb) = (*values.get(i)?, *values.get(i + 1)?);
            let tm = 0.5 * (ta + tb);
            if !(tm > ta && tm < tb) {
                *settled.get_mut(i)? = true;
                continue;
            }
            *tested = tested.saturating_add(1);
            // The straight piece is tested at several points, none of them a dyadic fraction of
            // the edge's parameter: an edge whose pace repeats on such a grid has its
            // straight-line error exactly zero at every midpoint the halving produces (the
            // 2-point Gauss-Legendre nodes are far from any simple fraction).
            let mut off = false;
            let mut mid_s = None;
            for f in [0.5, 0.2113, 0.7887] {
                let tf = ta + (tb - ta) * f;
                let lin = ga + (gb - ga) * f;
                // The samples run monotonically in the boundary's parameter, either way.
                let hint = if increasing {
                    samples.partition_point(|x| x.0 < lin)
                } else {
                    samples.partition_point(|x| x.0 > lin)
                }
                .min(samples.len().saturating_sub(1));
                let window = hint.saturating_sub(WINDOW)..(hint + WINDOW).min(samples.len());
                let on_edge = point(edge, tf)?;
                let (s, _) = nearest(iso, samples, window, on_edge)?;
                let s = s.max(first).min(last);
                if point(iso, s)?.dist(on_edge) > limit {
                    return None;
                }
                let speed = norm_up_of(derivs(iso, s)?[1])?;
                if (s - lin).abs() * speed > target {
                    off = true;
                }
                if f == 0.5 {
                    mid_s = Some(s);
                }
            }
            if off {
                // Inside the piece's range, so it stays monotone.
                let s = mid_s?.max(ga.min(gb)).min(ga.max(gb));
                split.push((i, tm, s));
            } else {
                *settled.get_mut(i)? = true;
            }
        }
        if split.is_empty() || params.len() + split.len() > MOST_PIECES {
            return Some(());
        }
        let (mut new_params, mut new_values) = (Vec::new(), Vec::new());
        let mut new_settled = Vec::new();
        let mut pending = split.into_iter().peekable();
        for (i, (t, g)) in params.iter().zip(values.iter()).enumerate() {
            new_params.push(*t);
            new_values.push(*g);
            if let Some((_, tm, s)) = pending.next_if(|(at, _, _)| *at == i) {
                new_params.push(tm);
                new_values.push(s);
                // Both halves are new pieces.
                new_settled.extend([false, false]);
            } else if let Some(done) = settled.get(i) {
                new_settled.push(*done);
            }
        }
        *params = new_params;
        *values = new_values;
        settled = new_settled;
    }
}

fn norm_up_of(v: Vec3) -> Option<f64> {
    norm_up(v.x, v.y, v.z)
}

/// The spans of the boundary: its Bézier decomposition, and the size of its net.
struct Spans {
    /// Each span: its parameter range and its Bézier points.
    pieces: Vec<([f64; 2], Vec<Vec3>)>,
    /// The largest coordinate of the boundary's net.
    size: f64,
    /// The rounding of the decomposition, per coordinate (module docs, 1).
    decomposition: f64,
    /// The largest difference of two consecutive Bézier points of any span (`D`).
    largest_step: f64,
}

impl Spans {
    fn of(iso: &NlCurve) -> Option<Self> {
        let p = iso.degree();
        let size = iso.cpts().iter().fold(0.0_f64, |m, c| {
            m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
        });
        if !size.is_finite() {
            return None;
        }
        let mut pieces = Vec::new();
        let mut largest_step = 0.0_f64;
        for piece in iso.decompose_bez().ok()? {
            let k = piece.knots();
            let range = [*k.first()?, *k.last()?];
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
            if !(range[0] < range[1]) {
                continue;
            }
            let pts: Vec<Vec3> = piece
                .cpts()
                .iter()
                .map(|c| Vec3::new(c.x, c.y, c.z))
                .collect();
            if pts.len() != p + 1 {
                return None;
            }
            for pair in pts.windows(2) {
                let (a, b) = (pair.first()?, pair.get(1)?);
                largest_step = largest_step.max(norm_up(b.x - a.x, b.y - a.y, b.z - a.z)?);
            }
            pieces.push((range, pts));
        }
        if pieces.is_empty() {
            return None;
        }
        // Knots inserted: those of the pieces' joined knot vector past the boundary's.
        let joined = pieces
            .len()
            .saturating_sub(1)
            .saturating_mul(p)
            .saturating_add(2 * (p + 1));
        let inserted = joined.saturating_sub(iso.knots().len());
        let decomposition = gamma(inserted.saturating_add(1).saturating_mul(12)) * 2.0 * size;
        Some(Self {
            pieces,
            size,
            decomposition,
            largest_step,
        })
    }

    /// Points of the boundary by parameter, in the order of travel, for first guesses.
    fn samples(&self, iso: &NlCurve, reversed: bool) -> Option<Vec<(f64, Vec3)>> {
        samples_over(iso, self.pieces.iter().map(|(r, _)| *r), reversed)
    }
}

/// Points of a curve by parameter over its spans' `ranges`, in order, or from its end where
/// `reversed`: the first guesses [`nearest`] starts from.
pub(super) fn samples_over(
    c: &NlCurve,
    ranges: impl Iterator<Item = [f64; 2]>,
    reversed: bool,
) -> Option<Vec<(f64, Vec3)>> {
    let mut out = Vec::new();
    let mut end = None;
    for [a, b] in ranges {
        for i in 0..PER_SPAN {
            let s = a + (b - a) * (i as f64 / PER_SPAN as f64);
            out.push((s, point(c, s)?));
        }
        end = Some(b);
    }
    let last = end?;
    out.push((last, point(c, last)?));
    if reversed {
        out.reverse();
    }
    Some(out)
}

pub(super) fn point(c: &NlCurve, u: f64) -> Option<Vec3> {
    c.derivs(u, Side::Left, 0).ok()?.first().copied()
}

/// The point and the first two derivatives of a curve at `u`.
fn derivs(c: &NlCurve, u: f64) -> Option<[Vec3; 3]> {
    let d = c.derivs(u, Side::Left, 2).ok()?;
    Some([*d.first()?, *d.get(1)?, *d.get(2)?])
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn minus(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// The boundary's parameter nearest to `target` among the samples of `window` (the map is
/// monotone), refined by Newton's method inside the neighbouring samples, and the sample reached.
pub(super) fn nearest(
    iso: &NlCurve,
    samples: &[(f64, Vec3)],
    window: std::ops::Range<usize>,
    target: Vec3,
) -> Option<(f64, usize)> {
    let (mut best, mut at) = (f64::INFINITY, window.start);
    for (i, (_, q)) in samples
        .iter()
        .enumerate()
        .take(window.end)
        .skip(window.start)
    {
        let d = dot(minus(*q, target), minus(*q, target));
        if d < best {
            (best, at) = (d, i);
        }
    }
    let here = samples.get(at)?.0;
    let lo = samples.get(at.saturating_sub(1))?.0;
    let hi = samples.get(at + 1).map_or(here, |s| s.0);
    let (lo, hi) = (lo.min(hi).min(here), lo.max(hi).max(here));
    let mut s = here;
    for _ in 0..6 {
        let [b, d1, d2] = derivs(iso, s)?;
        let r = minus(b, target);
        let (f, df) = (dot(r, d1), dot(d1, d1) + dot(r, d2));
        if !(df > 0.0 && f.is_finite()) {
            break;
        }
        let next = (s - f / df).max(lo).min(hi);
        let done = (next - s).abs() <= 1e-15 * (1.0 + s.abs());
        s = next;
        if done {
            break;
        }
    }
    Some((s, at))
}

/// Breakpoints at the parameters where `g` passes an interior knot of the boundary, so that no
/// piece holds one: the point `(τ, κ)` on the segment of `g` that crosses `κ`. If a crossing is
/// within the kernel's knot resolution of a projected sample, keep the crossing. The resulting
/// map still has to pass `certify`. Return `None` if the required breaks cannot be kept distinct.
fn cross_knots(
    iso: &NlCurve,
    reversed: bool,
    params: &mut Vec<f64>,
    values: &mut Vec<f64>,
) -> Option<()> {
    let mut knots: Vec<f64> = iso.knots().to_vec();
    knots.dedup();
    let (first, last) = (*knots.first()?, *knots.last()?);
    let interior: Vec<f64> = knots
        .into_iter()
        .filter(|k| *k > first && *k < last)
        .collect();
    let (start, end) = (*params.first()?, *params.last()?);
    let spacing = scaled_zero2(&start, &end);
    let mut new_params = vec![start];
    let mut new_values = vec![*values.first()?];
    for (tw, gw) in params.windows(2).zip(values.windows(2)) {
        let (ta, tb) = (*tw.first()?, *tw.get(1)?);
        let (ga, gb) = (*gw.first()?, *gw.get(1)?);
        // Defer this sample until we know the next crossing is far enough from it.
        let mut sample =
            (ta - *new_params.last()? >= spacing && end - ta >= spacing).then_some((ta, ga));
        let (lo, hi) = (ga.min(gb), ga.max(gb));
        // The knots strictly inside the segment's range, in the order the segment meets them.
        let mut inside: Vec<f64> = interior
            .iter()
            .copied()
            .filter(|k| *k > lo && *k < hi)
            .collect();
        if reversed {
            inside.reverse();
        }
        for kappa in inside {
            let t = ta + (kappa - ga) / (gb - ga) * (tb - ta);
            if !(ta <= t && t <= tb) {
                return None;
            }
            if let Some((at, value)) = sample.take().filter(|(at, _)| t - at >= spacing) {
                new_params.push(at);
                new_values.push(value);
            }
            if t - *new_params.last()? < spacing {
                return None;
            }
            new_params.push(t);
            new_values.push(kappa);
        }
        if let Some((at, value)) = sample {
            new_params.push(at);
            new_values.push(value);
        }
    }
    if end - *new_params.last()? < spacing {
        return None;
    }
    new_params.push(end);
    new_values.push(*values.last()?);
    *params = new_params;
    *values = new_values;
    Some(())
}

/// The spline `R` of the pieces, and the bound (module docs).
fn certify(
    edge: &NlCurve,
    iso: &NlCurve,
    spans: &Spans,
    params: &[f64],
    values: &[f64],
    [t0, t1]: [f64; 2],
) -> Option<f64> {
    let p = iso.degree();
    let size = spans.size.max(edge.cpts().iter().fold(0.0_f64, |m, c| {
        m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    }));
    let delta = gamma(2);
    let mut net: Vec<CPoint> = Vec::new();
    let mut knots: Vec<f64> = vec![t0; p + 1];
    let count = params.len().checked_sub(1)?;
    for (k, (t, g)) in params.windows(2).zip(values.windows(2)).enumerate() {
        let (ga, gb) = (*g.first()?, *g.get(1)?);
        let (lo, hi) = (ga.min(gb), ga.max(gb));
        let (range, bez) = spans
            .pieces
            .iter()
            .find(|([a, b], _)| *a <= lo && hi <= *b)?;
        let width = range[1] - range[0];
        let local = |x: f64| ((x - range[0]) / width).clamp(0.0, 1.0);
        let (la, lb) = (local(ga), local(gb));
        let points = sub_range(bez, la, lb)?;
        if !points
            .iter()
            .all(|q| q.x.is_finite() && q.y.is_finite() && q.z.is_finite())
        {
            return None;
        }
        // The first point of a piece is the last of the one before.
        let skip = usize::from(!net.is_empty());
        for q in points.into_iter().skip(skip) {
            net.push(CPoint::new(q.x, q.y, q.z, NOW));
        }
        if k + 1 < count {
            knots.extend(std::iter::repeat_n(*t.get(1)?, p));
        }
    }
    knots.extend(std::iter::repeat_n(t1, p + 1));
    let r = NlCurve::new(net, p, knots).ok()?;
    let certified = certified_distance(edge, &r).ok()?;
    let sub = gamma(8 * p * p + 8) * size;
    let e = spans.decomposition + sub;
    let shift = delta * (p as f64) * spans.largest_step;
    let bound = (certified + 2.0 * e + shift) * (1.0 + gamma(8));
    bound.is_finite().then_some(bound)
}

/// The bound of the pcurve `(0, g(t))` (`g` the map through `params`, `values`) for a rational
/// edge or boundary (module docs): the composed bound ([`composed_gap_bound`]) of the edge against
/// the boundary at the map, each piece's ratio refined until its bound is within `floor`, or
/// within `floor` of the largest gap its parts' ends show, or cut into [`NEAR_RATIO_PIECES`]
/// parts (whichever stops it, the bound holds). The composition reads its net as rational Bézier
/// patches, so the net is the boundary, held as a patch of two equal rows, where it is a chain of
/// Bézier segments (the pcurve its trim); else the edge, held so, where it is one (a circle's arc
/// is, a loft's row of two C¹ spans is not), and the boundary its curve, at the inverse map
/// `g⁻¹`, which pairs the same points (`g` is strictly monotone from one end of the boundary to
/// the other, or it has no inverse and no bound). `Ok(None)` where it does not enclose the gap:
/// neither curve a chain, a degree past the composition's most, or a curve the composition does
/// not take.
///
/// # Errors
///
/// The stop of `cancel`, polled on each piece.
fn certify_rational(
    edge: &NlCurve,
    iso: &NlCurve,
    params: &[f64],
    values: &[f64],
    [t0, t1]: [f64; 2],
    floor: f64,
    cancel: Option<&CancelToken>,
) -> crate::Result<Option<f64>> {
    // The homogeneous points as the curves hold them, a polynomial one's weights 1.
    let homogeneous = |c: &NlCurve| -> Option<Vec<f64>> {
        let rational = c.is_rational();
        let mut pw = Vec::new();
        for q in c.cpts() {
            if q.z == NOZ {
                return None;
            }
            pw.extend([q.x, q.y, q.z, if rational { q.w } else { 1.0 }]);
        }
        Some(pw)
    };
    let curve = |c: &NlCurve| -> Option<NurbsCurve> {
        Some(NurbsCurve {
            p: c.degree(),
            n: c.cpts().len(),
            u: c.knots().to_vec(),
            pw: homogeneous(c)?,
        })
    };
    // A curve as a patch of two equal rows, u-major.
    let rows = |c: &NlCurve| -> Option<Nurbs> {
        let row = homogeneous(c)?;
        Some(Nurbs {
            p: 1,
            q: c.degree(),
            nu: 2,
            nv: c.cpts().len(),
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: c.knots().to_vec(),
            pw: [row.as_slice(), row.as_slice()].concat(),
        })
    };
    // The map as a pcurve on that patch, as the record keeps it: degree 1 from `(0, to[0])` at
    // `at[0]`, a knot at each inner point.
    let line = |at: &[f64], to: &[f64]| -> Option<NurbsCurve> {
        let mut knots = vec![*at.first()?];
        knots.extend(at.iter().copied());
        knots.push(*at.last()?);
        Some(NurbsCurve {
            p: 1,
            n: to.len(),
            u: knots,
            pw: to.iter().flat_map(|x| [0.0, *x, 0.0, 1.0]).collect(),
        })
    };
    let chain = |c: &NlCurve| bezier_chain(c.knots(), c.degree(), c.cpts().len());
    let found = if chain(iso) {
        curve(edge)
            .zip(line(params, values))
            .zip(rows(iso))
            .map(|((cn, wn), net)| (cn, wn, net, [t0, t1]))
    } else if chain(edge) {
        // The inverse map runs over the boundary's parameter, rising.
        let mut nodes: Vec<(f64, f64)> =
            values.iter().copied().zip(params.iter().copied()).collect();
        if values.first() > values.last() {
            nodes.reverse();
        }
        if !nodes.windows(2).all(|w| matches!(w, [a, b] if a.0 < b.0)) {
            return Ok(None);
        }
        let (at, to): (Vec<f64>, Vec<f64>) = nodes.into_iter().unzip();
        let range = at
            .first()
            .copied()
            .zip(at.last().copied())
            .map(|(a, b)| [a, b]);
        curve(iso)
            .zip(line(&at, &to))
            .zip(rows(edge))
            .zip(range)
            .map(|(((cn, wn), net), range)| (cn, wn, net, range))
    } else {
        None
    };
    let Some((cn, wn, net, range)) = found else {
        return Ok(None);
    };
    let refine = Refine {
        target: floor,
        floor,
        pieces: NEAR_RATIO_PIECES,
    };
    let bound = composed_gap_bound(cancel, &cn, &wn, &net, range, Some(refine), past_the_net)?;
    Ok(bound.map(|g| g.bound).filter(|b| b.is_finite()))
}

/// The curve held as a net, past its ends, for [`composed_gap_bound`]: not read here, so a pcurve
/// whose hull passes them has no bound. None does: the map's values lie in the net's parameter
/// range (the boundary's, or the edge's interval, on which its knots are), and a cut keeps each
/// part's points in the hull of the points it cuts.
fn past_the_net(_: &Nurbs, _: Ivl, _: Ivl) -> Option<f64> {
    None
}

/// The Bézier points of a Bézier curve's restriction to `[la, lb]` (local parameters, either
/// order: the points then run from `la` to `lb`), by the blossom at the ends.
fn sub_range(bez: &[Vec3], la: f64, lb: f64) -> Option<Vec<Vec3>> {
    let p = bez.len().checked_sub(1)?;
    let mut out = Vec::new();
    for i in 0..=p {
        let mut d: Vec<Vec3> = bez.to_vec();
        for r in 1..=p {
            // The first `p - i` levels at `la`, the last `i` at `lb`.
            let u = if r <= p - i { la } else { lb };
            for j in 0..=(p - r) {
                let (x, y) = (*d.get(j)?, *d.get(j + 1)?);
                let v = 1.0 - u;
                *d.get_mut(j)? = Vec3::new(v * x.x + u * y.x, v * x.y + u * y.y, v * x.z + u * y.z);
            }
        }
        out.push(*d.first()?);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`refine`] as it was: every piece tested again in every pass. Returns the pieces tested.
    #[allow(clippy::too_many_arguments)]
    fn refine_every_piece(
        edge: &NlCurve,
        iso: &NlCurve,
        samples: &[(f64, Vec3)],
        [first, last]: [f64; 2],
        [target, limit]: [f64; 2],
        increasing: bool,
        params: &mut Vec<f64>,
        values: &mut Vec<f64>,
    ) -> Option<usize> {
        let mut tested = 0;
        loop {
            let mut split: Vec<(usize, f64, f64)> = Vec::new();
            for i in 0..params.len().checked_sub(1)? {
                let (ta, tb) = (*params.get(i)?, *params.get(i + 1)?);
                let (ga, gb) = (*values.get(i)?, *values.get(i + 1)?);
                let tm = 0.5 * (ta + tb);
                if !(tm > ta && tm < tb) {
                    continue;
                }
                tested += 1;
                let mut off = false;
                let mut mid_s = None;
                for f in [0.5, 0.2113, 0.7887] {
                    let tf = ta + (tb - ta) * f;
                    let lin = ga + (gb - ga) * f;
                    let hint = if increasing {
                        samples.partition_point(|x| x.0 < lin)
                    } else {
                        samples.partition_point(|x| x.0 > lin)
                    }
                    .min(samples.len().saturating_sub(1));
                    let window = hint.saturating_sub(WINDOW)..(hint + WINDOW).min(samples.len());
                    let on_edge = point(edge, tf)?;
                    let (s, _) = nearest(iso, samples, window, on_edge)?;
                    let s = s.max(first).min(last);
                    if point(iso, s)?.dist(on_edge) > limit {
                        return None;
                    }
                    let speed = norm_up_of(derivs(iso, s)?[1])?;
                    if (s - lin).abs() * speed > target {
                        off = true;
                    }
                    if f == 0.5 {
                        mid_s = Some(s);
                    }
                }
                if off {
                    let s = mid_s?.max(ga.min(gb)).min(ga.max(gb));
                    split.push((i, tm, s));
                }
            }
            if split.is_empty() || params.len() + split.len() > MOST_PIECES {
                return Some(tested);
            }
            let (mut new_params, mut new_values) = (Vec::new(), Vec::new());
            let mut pending = split.into_iter().peekable();
            for (i, (t, g)) in params.iter().zip(values.iter()).enumerate() {
                new_params.push(*t);
                new_values.push(*g);
                if let Some((_, tm, s)) = pending.next_if(|(at, _, _)| *at == i) {
                    new_params.push(tm);
                    new_values.push(s);
                }
            }
            *params = new_params;
            *values = new_values;
        }
    }

    /// A straight edge of `length` mm on a boundary that runs at an uneven pace (control points
    /// at 0, 1/10, 9/10 and 1 of its length): the map of the edge's parameter onto the
    /// boundary's is far from linear, so it takes many pieces.
    fn uneven_boundary(length: f64) -> (NlCurve, NlCurve) {
        let iso = NlCurve::new(
            [0.0, 0.1, 0.9, 1.0]
                .map(|x| CPoint::new(x * length, 0.0, 0.0, NOW))
                .to_vec(),
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let edge = NlCurve::new(
            [0.0, 1.0]
                .map(|x| CPoint::new(x * length, 0.0, 0.0, NOW))
                .to_vec(),
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        (edge, iso)
    }

    #[test]
    fn a_piece_found_within_the_target_is_not_tested_again_and_the_map_is_the_same() {
        const CAP: f64 = 1e-3;
        for length in [10.0, 100.0, 1000.0] {
            let (edge, iso) = uneven_boundary(length);
            let spans = Spans::of(&iso).unwrap();
            let samples = spans.samples(&iso, false).unwrap();
            let first = first_map(&edge, &iso, false, [0.0, 1.0], CAP, &samples).unwrap();
            for target in [CAP / 10.0, CAP / 100.0] {
                let (mut params, mut values) = first.clone();
                let (mut was_params, mut was_values) = first.clone();
                let mut tested = 0;
                refine(
                    &edge,
                    &iso,
                    &samples,
                    [0.0, 1.0],
                    [target, MISS * CAP],
                    true,
                    &mut params,
                    &mut values,
                    &mut tested,
                )
                .unwrap();
                let was = refine_every_piece(
                    &edge,
                    &iso,
                    &samples,
                    [0.0, 1.0],
                    [target, MISS * CAP],
                    true,
                    &mut was_params,
                    &mut was_values,
                )
                .unwrap();
                assert_eq!(params, was_params, "length {length}, target {target}");
                assert_eq!(values, was_values, "length {length}, target {target}");
                // Each piece of the final map was tested at most once, and each piece that was
                // split too: the pieces of the map and the splits that made them.
                let made = 2 * params.len();
                assert!(tested <= made, "{tested} tested, {} pieces", params.len());
                eprintln!(
                    "length {length} target {target:e}: {} pieces, tested {tested}, was {was}",
                    params.len()
                );
            }
        }
    }

    #[test]
    fn a_boundary_knot_replaces_only_a_sample_within_knot_resolution() {
        let iso = NlCurve::new(
            [0.0, 0.5, 1.0]
                .map(|x| CPoint::new(x, 0.0, 0.0, NOW))
                .to_vec(),
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        )
        .unwrap();
        for (start, end) in [(0.0, 1.0), (1.0, 0.0)] {
            for offset in [-1e-8, -8.0 * f64::EPSILON, 8.0 * f64::EPSILON, 1e-8] {
                let mut params = vec![0.0, 0.5, 1.0];
                let mut values = vec![start, 0.5 + offset, end];
                cross_knots(&iso, start > end, &mut params, &mut values).unwrap();

                assert_eq!(params.len(), if offset.abs() < 1e-12 { 3 } else { 4 });
                assert_eq!(values.iter().filter(|&&v| v == 0.5).count(), 1);
                assert_eq!(params.first(), Some(&0.0));
                assert_eq!(params.last(), Some(&1.0));
                assert_eq!(values.first(), Some(&start));
                assert_eq!(values.last(), Some(&end));
            }
        }
    }
}
