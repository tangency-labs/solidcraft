//! Green's term of a rational Bézier span, `1/2 ∫ x dy - y dx` over its parameter range, with a
//! proved bound on its error.
//!
//! Upstream: none. Not a quadrature estimate: the bound below holds for the computed value.
//!
//! **The integrand.** With homogeneous controls `(X_i, Y_i, w_i)` of degree `n`, `x = X / k`,
//! `y = Y / k` and `k = Σ w_i B_i`, the `k'` terms cancel: `x y' - y x' = (X Y' - Y X') / k²`.
//! So the term is `1/2 ∫_0^1 N / K dt` with the polynomials `N = X Y' - Y X'` (degree `2n - 1`)
//! and `K = k²` (degree `2n`).
//!
//! **A lower bound on `k`.** The Bernstein basis is non-negative and sums to one, so `k(t)` is a
//! convex combination of the weights and `k >= min_i w_i` all along `[0, 1]`. On a piece
//! `|s| <= r` about `c` (`s = t - c`) also `k >= k_0 - Σ_(j >= 1) |k_j| r^j`, `k_j` its Taylor
//! coefficients about `c`. With `k_low` the larger of the two (positive weights make it
//! positive), `K >= k_low²` on the piece.
//!
//! **One piece, exactly.** For any polynomial `q`, `N / K = q + g / K` with `g = N - q K`, an
//! identity: so `∫ N / K = ∫ q + ∫ g / K` over the piece whatever `q` is. `∫_(-r)^r q = Σ_(l
//! even) q_l 2 r^(l+1) / (l + 1)`, and `|∫ g / K| <= Σ_l |g_l| ∫ |s|^l ds / k_low² = Σ_l |g_l| 2
//! r^(l+1) / (l + 1) / k_low²`. The Taylor coefficients of a Bernstein polynomial `b` of degree
//! `n` about `c` are `C(n, j) (Δ^j b)(c)`, `Δ^j b` the `j`-th differences read as a Bernstein
//! polynomial of degree `n - j` (de Casteljau at `c`). Every number past the stored controls
//! and weights is an outward-rounded interval ([`Ivl`]), the homogeneous products `w x`, `w y`
//! too, so each piece's enclosure holds its integral exactly, and the sum over the pieces holds
//! the term.
//!
//! **The choice of `q`.** `q` is the quotient `N / K` as a power series about `c`, to degree
//! [`QUOTIENT_DEGREE`], read at its intervals' middles (its coefficients are plain doubles; how
//! they rounded does not matter, the identity holds for every `q`). It makes `g`'s coefficients
//! through that degree vanish but for rounding, so the bound falls as `(r / ρ)^(D + 1)`, `ρ` the
//! distance from the piece to the nearest complex zero of `k`. The pieces are quartered (from
//! 4, [`PIECES`]) until the bound is within [`target`] of the term's size (or of its controls'
//! reach squared, for a term of nearly no area), or until a finer level no longer halves it
//! (rounding, not the series, then rules it); the least bound met is returned, proved at every
//! level, only wider at a coarse one.
//!
//! **Weights far apart.** They crowd the curve into slivers of its parameter that equal pieces
//! would have to reach one by one: with weights 1, 10⁴, 10⁴, 1 the 1024 pieces still left a bound
//! above the area. So the span is first cut into parts whose weights lie within
//! [`EVEN_WEIGHTS`] of each other ([`even_parts`]), and the term is the sum of theirs. Scaling
//! control `i` by `λⁱ` is the Möbius map `t = λ u / (1 - u + λ u)` of `[0, 1]` onto itself, times a
//! common factor: the same curve, and the term is the curve's, whatever its parameter. `λ` is a
//! power of two, so the scaling is exact, chosen to bring the end weights together; a halving
//! (de Casteljau at 1/2, on the enclosures) then cuts the crowding, which lies inside the part.

use cad_geom::det;
use cad_geom::interval::{gamma, round_up, Ivl};

/// The degree of the power-series quotient `q` on each piece.
const QUOTIENT_DEGREE: usize = 16;

/// The piece counts tried, each a power of two so that every piece's centre, half-width and
/// their powers are exact doubles.
const PIECES: [u32; 5] = [4, 16, 64, 256, 1024];

/// How far apart (largest over least) the weights of a part may lie for equal pieces of its
/// parameter to follow it ([`even_parts`]).
const EVEN_WEIGHTS: f64 = 4.0;

/// The most parts a span is cut into; past it a part is taken as it is, its bound proved but
/// wide. The most met among 4000 random sets of weights 10⁻⁹ and 10⁹, the furthest apart a profile
/// takes, was 100.
const MAX_PARTS: usize = 256;

/// The relative bound at which the pieces stop being quartered: a few hundred roundings of the
/// term's size, the size every other segment kind's term is bounded to.
fn target() -> f64 {
    gamma(1024)
}

/// Green's term of the piece with control points and weights `controls` (each `[x, y, w]`,
/// degree 1 ..= 16) and a proved bound on its error (module docs). The homogeneous controls
/// `(w x, w y, w)` are formed as enclosures, so the bound holds for the piece as stored. `None`
/// for a weight that is not positive, a control that is not finite, or an enclosure that is not
/// finite.
pub(super) fn green(controls: &[[f64; 3]]) -> Option<(f64, f64)> {
    let finite = controls.iter().flatten().all(|v| v.is_finite());
    let low = controls.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min);
    if !(finite && low > 0.0 && (2..=17).contains(&controls.len())) {
        return None;
    }
    let span: Vec<[Ivl; 3]> = controls
        .iter()
        .map(|q| {
            let w = Ivl::from(q[2]);
            [Ivl::from(q[0]) * w, Ivl::from(q[1]) * w, w]
        })
        .collect();
    // the scale below which the term is rounding: its controls' reach squared (the size every
    // other segment kind's term is bounded against, a term of nearly no area included)
    let reach = controls
        .iter()
        .map(|q| q[0].abs().max(q[1].abs()))
        .fold(0.0, f64::max);
    let parts = even_parts(span);
    if let [whole] = parts.as_slice() {
        return part_term(whole, reach);
    }
    let (mut value, mut bound) = (p_zero(), 0.0);
    for part in &parts {
        let (v, b) = part_term(part, reach)?;
        value = value + Ivl::from(v);
        bound = round_up(bound + b);
    }
    // the sum's own rounding, half its enclosure's width, on top of the parts' bounds
    let mid = value.mid();
    let bound = round_up(bound + round_up(value.hi - mid).max(round_up(mid - value.lo)));
    (mid.is_finite() && bound.is_finite()).then_some((mid, bound))
}

/// The least and the largest of a span's (enclosed) weights.
fn weight_range(span: &[[Ivl; 3]]) -> (f64, f64) {
    span.iter()
        .fold((f64::INFINITY, 0.0_f64), |(low, top), [_, _, w]| {
            (low.min(w.lo), top.max(w.hi))
        })
}

/// `span` cut into parts, in order, whose weights lie within [`EVEN_WEIGHTS`] of each other
/// (module docs, "Weights far apart"): a part whose weights lie further apart has its end weights
/// brought together ([`ends_level`]) and is halved while they still do. The parts together are
/// the same curve, each its own parameter. A span of even weights is itself, untouched.
fn even_parts(span: Vec<[Ivl; 3]>) -> Vec<Vec<[Ivl; 3]>> {
    let uneven = |part: &[[Ivl; 3]]| {
        let (low, top) = weight_range(part);
        top > EVEN_WEIGHTS * low
    };
    let (mut parts, mut todo) = (Vec::new(), vec![span]);
    while let Some(part) = todo.pop() {
        if !uneven(&part) {
            parts.push(part);
            continue;
        }
        let part = ends_level(part);
        if !uneven(&part) || parts.len() + todo.len() >= MAX_PARTS {
            parts.push(part);
            continue;
        }
        let (before, after) = halves(part);
        todo.push(after);
        todo.push(before);
    }
    parts
}

/// The same curve with control `i` scaled by `λⁱ`, `λ` the power of two nearest the one that makes
/// the end weights equal, `(w_0 / w_n)^(1/n)`. As it is where a scale or a weight would leave the
/// normal doubles, in which the scaling is exact.
fn ends_level(span: Vec<[Ivl; 3]>) -> Vec<[Ivl; 3]> {
    let (Some(first), Some(last)) = (span.first(), span.last()) else {
        return span;
    };
    #[allow(clippy::cast_precision_loss)]
    let n = span.len().saturating_sub(1).max(1) as f64;
    let doublings =
        ((det::ln(first[2].mid()) - det::ln(last[2].mid())) / (n * std::f64::consts::LN_2)).round();
    if doublings == 0.0 || !doublings.is_finite() {
        return span;
    }
    let step = if doublings > 0.0 { 2.0 } else { 0.5 };
    // λ by its doublings, exact while it is a normal double
    let mut lambda = 1.0_f64;
    let mut left = doublings.abs();
    while left > 0.0 && lambda.is_normal() {
        lambda *= step;
        left -= 1.0;
    }
    let mut scale = 1.0_f64;
    let scaled: Option<Vec<[Ivl; 3]>> = span
        .iter()
        .map(|q| {
            let at = scale;
            scale *= lambda;
            let q = q.map(|v| v.mul_f64(at));
            (at.is_normal() && q[2].lo.is_normal() && q[2].hi.is_finite()).then_some(q)
        })
        .collect();
    scaled.unwrap_or(span)
}

/// The two halves of a span's parameter, by de Casteljau at 1/2 on its enclosed controls.
fn halves(span: Vec<[Ivl; 3]>) -> (Vec<[Ivl; 3]>, Vec<[Ivl; 3]>) {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let mut row = span;
    while let (Some(first), Some(last)) = (row.first(), row.last()) {
        before.push(*first);
        after.push(*last);
        row = row
            .windows(2)
            .filter_map(|q| match q {
                [a, b] => {
                    let mut middle = *a;
                    for (m, v) in middle.iter_mut().zip(b) {
                        *m = (*m + *v).mul_f64(0.5);
                    }
                    Some(middle)
                }
                _ => None,
            })
            .collect();
    }
    after.reverse();
    (before, after)
}

/// The term of one part (module docs) and its proved bound, `reach` the largest coordinate of the
/// whole span's controls. `None` for an enclosure that is not finite.
fn part_term(span: &[[Ivl; 3]], reach: f64) -> Option<(f64, f64)> {
    let (low, _) = weight_range(span);
    let mut last: Option<(f64, f64)> = None;
    for pieces in PIECES {
        let (total, size) = pieces_sum(span, pieces, low)?;
        let value = total.mid();
        let bound = round_up(total.hi - value).max(round_up(value - total.lo));
        if !(value.is_finite() && bound.is_finite()) {
            return None;
        }
        // halving is exact (but for subnormals, rounded up then): the term is half the
        // integral, and so is its bound
        let next = (value * 0.5, round_up(bound * 0.5));
        // a finer level that no longer halves the bound has met its rounding: keep the better
        let stalled = last.is_some_and(|(_, b)| next.1 > 0.5 * b);
        if last.is_none_or(|(_, b)| next.1 < b) {
            last = Some(next);
        }
        if bound <= target() * size.max(reach * reach) || stalled {
            break;
        }
    }
    last
}

/// `C(n, k)` for `n` at most 34: each step an integer, exact below `2^53`.
fn binomial(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    (0..k.min(n - k)).fold(1.0, |v, i| v * (n - i) as f64 / (i + 1) as f64)
}

/// The Taylor coefficients about `c` of the Bernstein polynomial with (enclosed) coefficients
/// `b`: `C(n, j) (Δ^j b)(c)` for `j` in `0..=n`, enclosed.
fn taylor(b: impl Iterator<Item = Ivl>, c: Ivl) -> Vec<Ivl> {
    let mut diff: Vec<Ivl> = b.collect();
    let n = diff.len().saturating_sub(1);
    let u = Ivl::from(1.0) - c;
    let mut out = Vec::new();
    for j in 0..=n {
        // de Casteljau of the j-th differences at c
        let mut a = diff.clone();
        while a.len() > 1 {
            a = a
                .windows(2)
                .map(|w| match *w {
                    [p, q] => p * u + q * c,
                    _ => p_zero(),
                })
                .collect();
        }
        out.push(
            a.first()
                .copied()
                .unwrap_or_else(p_zero)
                .mul_f64(binomial(n, j)),
        );
        diff = diff
            .windows(2)
            .map(|w| match *w {
                [p, q] => q - p,
                _ => p_zero(),
            })
            .collect();
    }
    out
}

/// Exactly zero.
fn p_zero() -> Ivl {
    Ivl::from(0.0)
}

/// The coefficient `l` of a power series, zero past its end.
fn coef(a: &[Ivl], l: usize) -> Ivl {
    a.get(l).copied().unwrap_or_else(p_zero)
}

/// The product of two power series.
fn times(a: &[Ivl], b: &[Ivl]) -> Vec<Ivl> {
    let len = (a.len() + b.len()).saturating_sub(1);
    (0..len)
        .map(|l| {
            a.iter()
                .enumerate()
                .filter_map(|(i, &x)| Some(x * *b.get(l.checked_sub(i)?)?))
                .fold(p_zero(), |s, t| s + t)
        })
        .collect()
}

/// The derivative of a power series.
fn deriv(a: &[Ivl]) -> Vec<Ivl> {
    a.iter()
        .enumerate()
        .skip(1)
        .map(|(j, &x)| x.mul_f64(j as f64))
        .collect()
}

/// The enclosure of `∫_0^1 N / K dt` summed over `pieces` equal pieces, and the sum of the
/// pieces' magnitudes (module docs); `low` the least weight.
fn pieces_sum(span: &[[Ivl; 3]], pieces: u32, low: f64) -> Option<(Ivl, f64)> {
    let r = 0.5 / f64::from(pieces);
    let mut total = p_zero();
    let mut size = 0.0;
    for i in 0..pieces {
        let c = Ivl::from((2.0 * f64::from(i) + 1.0) * r);
        let x = taylor(span.iter().map(|q| q[0]), c);
        let y = taylor(span.iter().map(|q| q[1]), c);
        let k = taylor(span.iter().map(|q| q[2]), c);
        let (xy, yx) = (times(&x, &deriv(&y)), times(&y, &deriv(&x)));
        let num: Vec<Ivl> = (0..xy.len().max(yx.len()))
            .map(|l| coef(&xy, l) - coef(&yx, l))
            .collect();
        let den = times(&k, &k);
        let den0 = coef(&den, 0);
        // the quotient's coefficients, read at their middles
        let mut q: Vec<f64> = Vec::new();
        for l in 0..=QUOTIENT_DEGREE {
            let known = q.iter().enumerate().fold(coef(&num, l), |acc, (j, &qj)| {
                acc - coef(&den, l - j).mul_f64(qj)
            });
            let next = (known / den0).mid();
            q.push(if next.is_finite() { next } else { 0.0 });
        }
        // g = N - q K, all its coefficients
        let top = num.len().max(den.len() + QUOTIENT_DEGREE);
        let q_den = times(&q.iter().map(|&v| Ivl::from(v)).collect::<Vec<_>>(), &den);
        let mut rest = p_zero();
        let mut poly = p_zero();
        let mut power = Ivl::from(r);
        for l in 0..top {
            // ∫_(-r)^r |s|^l ds = 2 r^(l+1) / (l + 1); `power` is r^(l+1), exact
            let moment = (power.mul_f64(2.0)) / Ivl::from((l + 1) as f64);
            let g = coef(&num, l) - coef(&q_den, l);
            rest = rest + moment.mul_f64(g.mag());
            if l & 1 == 0 {
                if let Some(&ql) = q.get(l) {
                    poly = poly + moment.mul_f64(ql);
                }
            }
            power = power.mul_f64(r);
        }
        // k_low: the least weight, or k_0 less the rest of k's series on the piece
        let mut spread = p_zero();
        let mut rj = Ivl::from(r);
        for kj in k.iter().skip(1) {
            spread = spread + rj.mul_f64(kj.mag());
            rj = rj.mul_f64(r);
        }
        let k_low = low.max((coef(&k, 0) - spread).lo);
        let k_min = Ivl::from(k_low).square().lo;
        if !(k_min > 0.0) {
            return None;
        }
        let err = (rest / Ivl::from(k_min)).hi;
        if !(err.is_finite() && poly.is_finite()) {
            return None;
        }
        total = total + poly + Ivl::new(-err, err);
        size += poly.mag() + err;
    }
    Some((total, size))
}

#[cfg(test)]
mod tests {
    use super::green;

    /// The quarter circle of radius 5 about the origin from (5, 0) to (0, 5), its conic
    /// (`a`, apex (5, 5), `b`, weight `w = 1/√2`) raised to degree 3: controls `a`, `(a + 2w
    /// apex) / (1 + 2w)`, `(2w apex + b) / (1 + 2w)`, `b` with weights `1, (1 + 2w) / 3, (1 +
    /// 2w) / 3, 1`. Its term is the sector's area, `r² θ / 2 = 25π / 4`.
    #[test]
    fn a_raised_quarter_circle_has_its_sectors_area() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let m = (1.0 + 2.0 * w) / 3.0;
        let (a, apex, b) = ([5.0, 0.0], [5.0, 5.0], [0.0, 5.0]);
        let mid = |p: [f64; 2], q: [f64; 2]| {
            [
                (p[0] + 2.0 * w * q[0]) / (1.0 + 2.0 * w),
                (p[1] + 2.0 * w * q[1]) / (1.0 + 2.0 * w),
            ]
        };
        let (p1, p2) = (mid(a, apex), mid(b, apex));
        let span = [
            [a[0], a[1], 1.0],
            [p1[0], p1[1], m],
            [p2[0], p2[1], m],
            [b[0], b[1], 1.0],
        ];
        let (value, bound) = green(&span).unwrap();
        let exact = 25.0 * std::f64::consts::PI / 4.0;
        // the controls themselves are rounded (w, the middles): a few ulps of the radius
        assert!(
            (value - exact).abs() <= bound + 1e-13,
            "{value} vs {exact} ± {bound}"
        );
        assert!(bound <= 1e-12, "bound {bound}");
    }

    /// The issue's spline (#34064): controls (0, 0), (10, 10), (20, 10), (30, 0) with weights
    /// 1, 2, 2, 1. Homogeneously `X = 60t - 30t³`, `Y = 60t - 60t²`, `k = 1 + 3t - 3t²`, so
    /// `X Y' - Y X' = -1800 t² (t² - 2t + 2)` and the term is `-900 I`, `I = ∫_0^1 t² (t² - 2t +
    /// 2) / D² dt` with `D = 3t² - 3t - 1` (`D² = k²`). Dividing, `t⁴ - 2t³ + 2t² = D² / 9 + 5D /
    /// 9 + D' / 6 + 17/18`; `∫ D' / (6 D²) = -1 / (6D)` vanishes between the ends (`D = -1` at
    /// both); `∫ dt / D² = -(6t - 3) / (21 D) - (2/7) ∫ dt / D` (discriminant 21) gives `2/7 -
    /// (2/7) J`; and `J = ∫_0^1 dt / D = (2 / √21) ln((5 - √21) / 2)`. So `I = 8/21 + (2/7) J`.
    #[test]
    fn the_issues_rational_cubic_has_its_closed_form_term() {
        let span = [
            [0.0, 0.0, 1.0],
            [10.0, 10.0, 2.0],
            [20.0, 10.0, 2.0],
            [30.0, 0.0, 1.0],
        ];
        let (value, bound) = green(&span).unwrap();
        let r = 21f64.sqrt();
        let j = 2.0 / r * cad_geom::det::ln((5.0 - r) / 2.0);
        let exact = -900.0 * (8.0 / 21.0 + 2.0 / 7.0 * j);
        assert!(
            (value - exact).abs() <= bound + 1e-12,
            "{value} vs {exact} ± {bound}"
        );
        assert!(bound <= 1e-10, "bound {bound}");
    }

    /// Equal weights (3) give the polynomial cubic over (0, 0), (10, 10), (20, 10), (30, 0):
    /// `x = 30t`, `y = 30t - 30t²`, so `x y' - y x' = 30t (30 - 60t) - 30 (30t - 30t²) =
    /// -900t²` and the term is `-150`.
    #[test]
    fn equal_weights_give_the_polynomial_term() {
        let span = [
            [0.0, 0.0, 3.0],
            [10.0, 10.0, 3.0],
            [20.0, 10.0, 3.0],
            [30.0, 0.0, 3.0],
        ];
        let (value, bound) = green(&span).unwrap();
        assert!((value + 150.0).abs() <= bound, "{value} ± {bound}");
        assert!(bound <= 1e-11, "bound {bound}");
    }

    /// A piece along the x axis (y = 0 throughout) has no area: its term is 0, bounded by the
    /// rounding of its controls' reach squared at the first level, not refined to the last.
    #[test]
    fn a_term_of_no_area_is_zero_at_once() {
        let span = [
            [0.0, 0.0, 1.0],
            [10.0, 0.0, 2.0],
            [20.0, 0.0, 5.0],
            [30.0, 0.0, 1.0],
        ];
        let (value, bound) = green(&span).unwrap();
        assert!(value.abs() <= bound && bound <= 1e-10, "{value} ± {bound}");
    }

    /// Inner weights `W` times the ends': the cubic over (0, 0), (10, 10), (20, 10), (30, 0) with
    /// weights 1, W, W, 1. Homogeneously `X = 30 (W t + (1 - W) t³)`, `Y = 30 W (t - t²)` and
    /// `k = 1 + 3 (W - 1) (t - t²)`, so `X Y' - Y X' = -900 W (W t² + (W - 1) (t⁴ - 2t³))`. With
    /// `v = W - 1` and `s = t - t²` (`t⁴ - 2t³ = s² - t²`) the bracket is `t² + v s²`, and as `k` is
    /// the same at `1 - t`, `t²` can be read as `(t² + (1 - t)²) / 2 = 1/2 - s`. With
    /// `s = (k - 1) / (3v)` that is `k² / (9v) - 5k / (9v) + (9v + 8) / (18v)`, so the term is
    /// `-450 W (1 / (9v) - 5 J₁ / (9v) + (9v + 8) J₂ / (18v))`, `J₁ = ∫ dt / k = ln(a (ρ + 1/2)²) /
    /// (a ρ)`, `a = 3v`, `ρ² = 1/a + 1/4`, and `J₂ = ∫ dt / k² = 2 (1 + J₁) / (4 + a)`. (`W = 2` is
    /// the issue's term above.) It nears -200, the trapezium of the controls, as `W` grows.
    fn heavy_middle(w: f64) -> f64 {
        let (v, a) = (w - 1.0, 3.0 * (w - 1.0));
        let r = (1.0 / a + 0.25).sqrt();
        let j1 = cad_geom::det::ln(a * (r + 0.5) * (r + 0.5)) / (a * r);
        let j2 = 2.0 * (1.0 + j1) / (4.0 + a);
        -450.0 * w * (1.0 / (9.0 * v) - 5.0 / (9.0 * v) * j1 + (9.0 * v + 8.0) / (18.0 * v) * j2)
    }

    /// Weights far apart keep a tight bound, so a loop's turning is decided: the inner weights 10
    /// to 10⁹ times the ends' ([`heavy_middle`]), and 10¹⁸ times (10⁻⁹ and 10⁹). In equal pieces
    /// of the parameter alone the bound at 10⁴ was over 2000, more than the term. The same curves
    /// with weight `i` scaled by 10⁻³ⁱ, which crowds them into the end of their parameter, have the
    /// same term. The formula's own rounding is a few ulps of 200.
    #[test]
    fn weights_far_apart_keep_the_bound_tight() {
        let at = [[0.0, 0.0], [10.0, 10.0], [20.0, 10.0], [30.0, 0.0]];
        for (ends, inner) in [
            (1.0, 10.0),
            (1.0, 1e2),
            (1.0, 1e4),
            (1.0, 1e6),
            (1.0, 1e9),
            (1e-9, 1e9),
        ] {
            let exact = heavy_middle(inner / ends);
            for r in [1.0, 1e-3] {
                let weights = [ends, inner * r, inner * r * r, ends * r * r * r];
                let span: Vec<[f64; 3]> = at
                    .iter()
                    .zip(weights)
                    .map(|(q, w)| [q[0], q[1], w])
                    .collect();
                let (value, bound) = green(&span).unwrap();
                assert!(
                    (value - exact).abs() <= bound + 1e-10,
                    "{ends} {inner} {r}: {value} vs {exact} ± {bound}"
                );
                assert!(bound <= 1e-6, "{ends} {inner} {r}: bound {bound}");
            }
        }
        // the issue's weights by both closed forms
        let r = 21f64.sqrt();
        let j = 2.0 / r * cad_geom::det::ln((5.0 - r) / 2.0);
        let issue = -900.0 * (8.0 / 21.0 + 2.0 / 7.0 * j);
        assert!((heavy_middle(2.0) - issue).abs() < 1e-11);
    }

    /// Weights 10⁻⁹ and 10⁹ in turn at degree 9, the furthest apart and the most often a profile
    /// takes them. The heavy controls all lie on the x axis, the light ones up to 2 off it, so
    /// `y <= 2 Σ_(light) w_i B_i / Σ w_i B_i` is nearly nothing and the term is 0 to 1e-15.
    #[test]
    fn weights_in_turn_far_apart_are_bounded_too() {
        let span: Vec<[f64; 3]> = (0..10)
            .map(|i| {
                let x = f64::from(i);
                if i % 2 == 0 {
                    [x, f64::from(i % 4), 1e-9]
                } else {
                    [x, 0.0, 1e9]
                }
            })
            .collect();
        let (value, bound) = green(&span).unwrap();
        assert!(
            bound <= 1e-6 && value.abs() <= bound + 1e-12,
            "{value} ± {bound}"
        );
    }

    /// A weight that is not positive has no term.
    #[test]
    fn a_weight_that_is_not_positive_is_refused() {
        let span = [
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            [2.0, 0.0, 1.0],
            [3.0, 0.0, 1.0],
        ];
        assert!(green(&span).is_none());
    }
}
