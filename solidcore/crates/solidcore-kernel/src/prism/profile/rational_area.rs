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

use cad_geom::interval::{gamma, round_up, Ivl};

/// The degree of the power-series quotient `q` on each piece.
const QUOTIENT_DEGREE: usize = 16;

/// The piece counts tried, each a power of two so that every piece's centre, half-width and
/// their powers are exact doubles.
const PIECES: [u32; 5] = [4, 16, 64, 256, 1024];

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
    let mut last: Option<(f64, f64)> = None;
    for pieces in PIECES {
        let (total, size) = pieces_sum(&span, pieces, low)?;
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
