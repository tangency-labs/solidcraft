//! The exact pcurve along a patch's boundary for a rational edge that is the boundary's own curve
//! at another pace: a rim read as a circle, on a face whose net writes that circle as arcs.
//!
//! Two rational Bézier forms of one conic arc differ by a Möbius map of the parameter and nothing
//! else. So on every piece that lies in one span of both curves the boundary's parameter is a
//! ratio of two linear functions of the edge's, and the pcurve is a rational spline of degree 1
//! with a point at each knot of either curve. Nothing is fitted, however uneven the pace: a net
//! that turns 11° in one span and 5·10⁻⁶ rad in the next has the same few points as an even one.
//!
//! **The lift.** Let the boundary on a piece have the Bézier points `Q_i` and weights `β_i > 0`,
//! `i = 0 … p`, in the local parameter `λ`, and let the pcurve take `s` in `[0, 1]` to
//! `λ = r s / ((1 − s) + r s)`, `r > 0`. Substituting in `Σ C(p, i) λ^i (1 − λ)^(p−i) β_i Q_i` and
//! clearing `((1 − s) + r s)^p`, the lift has the same points and the weights `b_i = β_i r^i`. As a
//! parameter of the whole boundary, `γ_a (1 − λ) + γ_b λ` is the degree-1 rational segment from
//! `γ_a` to `γ_b` with weights `1 : r`; pieces chain because only that ratio matters.
//!
//! **The bound.** Let the edge on the piece have points `P_i` and weights `a_i > 0`, `R^a_i` and
//! `R^b_i` the rational basis functions of the two sets of weights. Both sum to 1, so
//! `E − B = Σ R^a_i (P_i − Q_i) + Σ (R^a_i − R^b_i)(Q_i − Q_0)`. With `m ≤ a_i / b_i ≤ M`,
//! `R^a_i / R^b_i = (a_i / b_i) / (Σ N_j a_j / Σ N_j b_j)` lies in `[m / M, M / m]`, so
//! `|R^a_i − R^b_i| ≤ (M / m − 1) R^b_i` and
//!
//! `|E − B| ≤ max |P_i − Q_i| + (M / m − 1) max |Q_i − Q_0|`.
//!
//! It holds for any `r`, and any breakpoints: those are found by a search nothing here trusts, and
//! one that does not fit gives a large bound, which the caller's cap declines.
//!
//! **Rounding** (docs/definitions-and-certificates.md §4.4).
//!
//! 1. The Bézier decomposition carries `2 γ_(12 (I + 1))` of the largest number of its kind for
//!    `I` knots inserted, and the restriction to a piece `γ_(8 p² + 8)` (`boundary_reparam`, 1
//!    and 3); each coordinate and the weight are formed on their own, so with `c` the sum a
//!    weighted coordinate is off by `c X`, `X` the largest of the curve, and a weight by `c W`,
//!    `W` the largest weight. A weight, a convex combination of positive ones, is then off by at
//!    most `η = c W / w` of itself, `w` the least of the piece, and a point `x / w` by at most
//!    `2 (c X / w + S η)` a coordinate, `S` its largest (`η` at most a millionth, checked). The
//!    two are kept apart: a face metres from the origin has coordinates in the thousands beside
//!    weights of 1, and what the weights' error does is over the piece's own size only.
//! 2. A local parameter of a piece's end is off by at most `δ = γ₂`. That moves the curve by at
//!    most `δ` times its speed on the span, at most `2 p (w_max / w_min) max |P_i − P_j|`: from
//!    `C = Σ N_i w_i P_i / D`, `C' = Σ N_i' w_i (P_i − C) / D`, `Σ |N_i'| ≤ 2 p`, `D ≥ w_min`, and
//!    `C` is a convex combination of the `P_i`.
//! 3. The powers `r^i`, the quotients and their extremes are at most `4 p + 8` operations, so the
//!    computed `M / m` is taken up by `γ_(8 p + 16) + 8 η`.
//!
//! This bounds the edge against the lift of the map at the breaks `γ_k` themselves. The pcurve
//! stores products `h = fl(γ_k w_k)`, which stand for `h / w_k`, off `γ_k` by `ε`: `super::pcurve`
//! adds what that moves the lift, `ε` times [`Mobius::pace`] (its `rational_along`).

use super::boundary_reparam::{nearest, point, samples_over};
use crate::geom::tol::scaled_zero2;
use crate::math::{det, Vec3};
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::crv_deviation::norm_up;
use crate::nurbs::knots::MAX_DEGREE;
use crate::nurbs::math::{gamma, NOW};

/// The most points of the pcurve (a spline of the portable B-rep record has at most 4096).
const MOST_POINTS: usize = 4096;
/// A knot of the edge this near (of its interval) to where one of the boundary's falls on it is
/// taken as the same break.
const SAME_BREAK: f64 = 1e-10;
/// The largest relative error of a weight the rounding terms are formed for.
const MOST_ERROR: f64 = 1e-6;

/// The map from the edge's parameter to the boundary's, and the bound of the pcurve it gives.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Mobius {
    /// The edge's parameters at the breaks, increasing, from the interval's start to its end.
    pub(super) params: Vec<f64>,
    /// The boundary's parameters there, strictly monotone, from one of its ends to the other.
    pub(super) iso: Vec<f64>,
    /// The pcurve's weights there.
    pub(super) weights: Vec<f64>,
    /// A bound of the edge's distance, at every parameter, from the lift of the map with exactly
    /// these numbers: how a pcurve rounds them is not in it.
    pub(super) gap: f64,
    /// The most the boundary moves (mm) per unit of its own parameter.
    pub(super) pace: f64,
}

/// The proved map and gap of `edge` over `[t0, t1]` (the whole of its domain or a part of it)
/// against the whole boundary curve `iso`, or `None`
/// where the two have no such map (another degree, breaks that do not run in order). `reversed`
/// means the edge runs from the boundary's end to its start. The caller compares the gap with
/// what it allows.
pub(super) fn mobius(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    [t0, t1]: [f64; 2],
) -> Option<Mobius> {
    let p = iso.degree();
    if p == 0 || p > MAX_DEGREE || edge.degree() != p {
        return None;
    }
    let (on_edge, on_iso) = (Spans::of(edge)?, Spans::of(iso)?);
    let (params, values) = breaks(edge, iso, &on_edge, &on_iso, reversed, [t0, t1])?;
    if params.len() > MOST_POINTS {
        return None;
    }
    let mut weights = vec![1.0_f64];
    let mut gap = 0.0_f64;
    for (t, g) in params.windows(2).zip(values.windows(2)) {
        let (a, ea) = on_edge.piece([*t.first()?, *t.get(1)?])?;
        let (b, eb) = on_iso.piece([*g.first()?, *g.get(1)?])?;
        let (ratio, bound) = piece_gap(&a, &b, [ea[0].max(eb[0]), ea[1].max(eb[1])])?;
        gap = gap.max(bound + on_edge.shift + on_iso.shift);
        let next = weights.last()? * ratio;
        if !(next.is_finite() && next > 0.0) {
            return None;
        }
        weights.push(next);
    }
    let gap = gap * (1.0 + gamma(8));
    gap.is_finite().then_some(Mobius {
        params,
        iso: values,
        weights,
        gap,
        pace: on_iso.pace,
    })
}

/// The breaks of the map: the interval's ends, each interior knot of the boundary at the nearest
/// point of the edge, and each interior knot of the edge at the nearest point of the boundary.
/// `None` where they do not run strictly in order along both.
fn breaks(
    edge: &NlCurve,
    iso: &NlCurve,
    on_edge: &Spans,
    on_iso: &Spans,
    reversed: bool,
    [t0, t1]: [f64; 2],
) -> Option<(Vec<f64>, Vec<f64>)> {
    let (first, last) = (on_iso.start()?, on_iso.end()?);
    let mut found: Vec<(f64, f64)> = Vec::new();
    let samples = samples_over(edge, on_edge.ranges(), false)?;
    for kappa in on_iso.inside() {
        let (t, _) = nearest(edge, &samples, 0..samples.len(), point(iso, kappa)?)?;
        found.push((t, kappa));
    }
    let samples = samples_over(iso, on_iso.ranges(), false)?;
    let near = SAME_BREAK * (t1 - t0);
    for tau in on_edge.inside().filter(|tau| *tau > t0 && *tau < t1) {
        if let Some(same) = found.iter_mut().find(|(t, _)| (*t - tau).abs() <= near) {
            same.0 = tau;
            continue;
        }
        let (g, _) = nearest(iso, &samples, 0..samples.len(), point(edge, tau)?)?;
        found.push((tau, g));
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (start, end) = if reversed {
        (last, first)
    } else {
        (first, last)
    };
    let mut params = vec![t0];
    let mut values = vec![start];
    let (apart, apart_iso) = (scaled_zero2(&t0, &t1), scaled_zero2(&first, &last));
    for (t, g) in found.into_iter().chain([(t1, end)]) {
        let (before, was) = (*params.last()?, *values.last()?);
        let step = if reversed { was - g } else { g - was };
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
        if !(t - before >= apart && step >= apart_iso) {
            return None;
        }
        params.push(t);
        values.push(g);
    }
    Some((params, values))
}

/// A curve's Bézier spans in weighted coordinates, and the rounding they carry.
struct Spans {
    /// Each span: its parameter range and its points `[w x, w y, w z, w]`.
    pieces: Vec<([f64; 2], Vec<[f64; 4]>)>,
    /// The rounding of a restriction's weighted coordinates and of its weights (module docs, 1).
    error: [f64; 2],
    /// How far rounding a piece's ends moves the curve (module docs, 2).
    shift: f64,
    /// The largest speed (module docs, 2) per unit of the curve's parameter: over its span's width.
    pace: f64,
}

impl Spans {
    fn of(c: &NlCurve) -> Option<Self> {
        let p = c.degree();
        let mut pieces = Vec::new();
        let (mut size, mut heaviest) = (0.0_f64, 0.0_f64);
        let (mut speed, mut pace) = (0.0_f64, 0.0_f64);
        for piece in c.decompose_bez().ok()? {
            let k = piece.knots();
            let range = [*k.first()?, *k.last()?];
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
            if !(range[0] < range[1]) {
                continue;
            }
            let points: Vec<[f64; 4]> = piece
                .cpts()
                .iter()
                .map(|q| [q.x, q.y, q.z, if q.w == NOW { 1.0 } else { q.w }])
                .collect();
            if points.len() != p + 1
                || points.iter().flatten().any(|x| !x.is_finite())
                || points.iter().any(|q| q[3] <= 0.0)
            {
                return None;
            }
            for [x, y, z, _] in &points {
                size = size.max(x.abs()).max(y.abs()).max(z.abs());
            }
            let (least, most) = weight_range(&points);
            heaviest = heaviest.max(most);
            let places: Vec<Vec3> = points.iter().map(place).collect();
            let mut across = 0.0_f64;
            for (i, a) in places.iter().enumerate() {
                for b in places.iter().skip(i + 1) {
                    across = across.max(between(*a, *b)?);
                }
            }
            let here = 2.0 * p as f64 * (most / least) * across;
            speed = speed.max(here);
            pace = pace.max(here / (range[1] - range[0]) * (1.0 + gamma(16)));
            pieces.push((range, points));
        }
        if pieces.is_empty() {
            return None;
        }
        // The knots of the joined pieces past the curve's own.
        let joined = (pieces.len() - 1)
            .saturating_mul(p)
            .saturating_add(2 * (p + 1));
        let inserted = joined.saturating_sub(c.knots().len());
        let c = 2.0 * gamma(inserted.saturating_add(1).saturating_mul(12)) + gamma(8 * p * p + 8);
        Some(Self {
            pieces,
            error: [c * size, c * heaviest],
            shift: 2.0 * gamma(2) * speed,
            pace,
        })
    }

    fn ranges(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.pieces.iter().map(|(r, _)| *r)
    }

    fn start(&self) -> Option<f64> {
        self.pieces.first().map(|(r, _)| r[0])
    }

    fn end(&self) -> Option<f64> {
        self.pieces.last().map(|(r, _)| r[1])
    }

    /// The knots between the spans.
    fn inside(&self) -> impl Iterator<Item = f64> + '_ {
        self.ranges().skip(1).map(|r| r[0])
    }

    /// The curve's points on `[from, to]` (either order), which lies in one span, and the largest
    /// error there of a weighted coordinate over its weight, `c X / w`, and of a weight, `η`.
    fn piece(&self, [from, to]: [f64; 2]) -> Option<(Vec<[f64; 4]>, [f64; 2])> {
        let (lo, hi) = (from.min(to), from.max(to));
        let ([a, b], points) = self.pieces.iter().find(|(r, _)| r[0] <= lo && hi <= r[1])?;
        let local = |x: f64| ((x - a) / (b - a)).clamp(0.0, 1.0);
        let out = sub_range(points, local(from), local(to))?;
        let least = weight_range(&out).0;
        let relative = self.error.map(|e| e / least);
        (relative[1] <= MOST_ERROR).then_some((out, relative))
    }
}

/// The least and the largest weight.
fn weight_range(points: &[[f64; 4]]) -> (f64, f64) {
    points.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), q| {
        (a.min(q[3]), b.max(q[3]))
    })
}

fn place(q: &[f64; 4]) -> Vec3 {
    Vec3::new(q[0] / q[3], q[1] / q[3], q[2] / q[3])
}

/// The distance between two points, rounded up.
fn between(a: Vec3, b: Vec3) -> Option<f64> {
    norm_up(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// The ratio `r` of the pcurve's weights over a piece, which makes the lift's end weights stand to
/// each other as the edge's do, and the bound of the piece (module docs). `places`
/// is the larger of the two curves' `c X / w` and `error` that of their `η`.
fn piece_gap(edge: &[[f64; 4]], iso: &[[f64; 4]], [places, error]: [f64; 2]) -> Option<(f64, f64)> {
    let p = edge.len().checked_sub(1)?;
    let ends = |c: &[[f64; 4]]| Some(c.last()?[3] / c.first()?[3]);
    let ratio = det::exp(det::ln(ends(edge)? / ends(iso)?) / p as f64);
    let origin = place(iso.first()?);
    let (mut apart, mut across, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut least, mut most, mut power) = (f64::INFINITY, 0.0_f64, 1.0_f64);
    for (a, b) in edge.iter().zip(iso) {
        let (pa, pb) = (place(a), place(b));
        apart = apart.max(between(pa, pb)?);
        across = across.max(between(pb, origin)?);
        for x in [pa.x, pa.y, pa.z, pb.x, pb.y, pb.z] {
            size = size.max(x.abs());
        }
        let quotient = a[3] / (b[3] * power);
        (least, most) = (least.min(quotient), most.max(quotient));
        power *= ratio;
    }
    // Each point is off by at most `2 (c X / w + S η)` a coordinate: twice that as a distance, for each
    // of the two points of a difference; the points' and differences' own roundings beside it.
    let off = 8.0 * (places + error * size) + 8.0 * gamma(2) * size;
    let uneven = most / least * (1.0 + gamma(8 * p + 16) + 8.0 * error) - 1.0;
    let bound = apart + off + uneven * (across + off);
    (ratio.is_finite() && ratio > 0.0 && bound.is_finite()).then_some((ratio, bound))
}

/// The weighted Bézier points of a restriction to `[la, lb]` (local parameters, either order), by
/// the blossom at its ends.
fn sub_range(bez: &[[f64; 4]], la: f64, lb: f64) -> Option<Vec<[f64; 4]>> {
    let p = bez.len().checked_sub(1)?;
    let mut out = Vec::new();
    for i in 0..=p {
        let mut d = bez.to_vec();
        for r in 1..=p {
            // The first `p - i` levels at `la`, the last `i` at `lb`.
            let u = if r <= p - i { la } else { lb };
            for j in 0..=(p - r) {
                let y = *d.get(j + 1)?;
                for (x, y) in d.get_mut(j)?.iter_mut().zip(y) {
                    *x = (1.0 - u) * *x + u * y;
                }
            }
        }
        out.push(*d.first()?);
    }
    Some(out)
}
