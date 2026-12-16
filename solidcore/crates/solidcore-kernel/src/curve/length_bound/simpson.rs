//! The length of a regular Bézier piece of any degree up to [`MAX_DEGREE`], rational or not,
//! enclosed by Simpson's rule.
//!
//! Upstream: none. The three rounded samples and the whole-piece derivative bound
//! together enclose the integral (NIST DLMF §3.5(ii), equation 3.5.6).
//! Deviations: no recursion or quadrature estimate used as a certificate.
//!
//! **The hodograph's numerator.** With `C = A / W` of degree `p`, `A = Σ A_i B_i^p` and
//! `W = Σ w_i B_i^p`, `C' = N / W²` for `N = A'W - AW'`. From `B_i^p' = B_i^p (i / t - (p - i)
//! / (1 - t))`, `B_i^p' B_j^p - B_i^p B_j^p' = (i - j) B_i^p B_j^p / (t (1 - t))`, and
//! `B_i^p B_j^p / (t (1 - t)) = C(p, i) C(p, j) / C(2p - 2, i + j - 1) B_(i+j-1)^(2p-2)`
//! wherever `1 <= i + j <= 2p - 1` (the pairs outside that, `i = j = 0` and `i = j = p`, carry
//! `i - j = 0`). Pairing `(i, j)` with `(j, i)`, `N`'s coefficients in degree `2p - 2` are
//! `N_k = Σ_(i > j, i + j = k + 1) (i - j) C(p, i) C(p, j) / C(2p - 2, k) (A_i w_j - A_j w_i)`.
//! For `p = 2` these are `2 (A_1 w_0 - A_0 w_1)`, `A_2 w_0 - A_0 w_2` and `2 (A_2 w_1 - A_1 w_2)`.
//!
//! **Taylor coefficients.** For a polynomial of degree `m` with Bernstein coefficients `b_i`,
//! `p^(k)(τ) / k! = C(m, k) Σ Δ^k b_i B_i^(m-k)(τ)`, and the basis is non-negative and sums to
//! one, so its `k`-th Taylor coefficient about every `τ` in the piece lies in `C(m, k)` times the
//! hull of the `k`-th differences. Only the first five are needed: the remainder takes the
//! speed's fourth derivative.

use super::H;
use cad_geom::interval::Ivl;

/// The highest degree enclosed here. Every binomial and pair factor formed is an integer below
/// `2^53` up to it (the largest, `(i - j) C(p, i) C(p, j)`, is below `p C(p, p / 2)²`, 2.7e9 at
/// 16), so each is exact as a double; a piece of a higher degree is left to the tangent cone.
const MAX_DEGREE: usize = 16;

/// The Taylor coefficients kept: up to the speed's fourth derivative, the remainder's.
const TERMS: usize = 5;

/// `C(n, k)`, multiplied then divided step by step: each step an integer, so exact while the
/// products stay below `2^53` (every one this module forms, [`MAX_DEGREE`]).
fn binomial(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let mut v = 1.0_f64;
    for i in 0..k.min(n - k) {
        v *= (n - i) as f64;
        v /= (i + 1) as f64;
    }
    v
}

/// `x` scaled by `s`, untouched where `s` is 1 (a scaling rounds outward even then).
fn scaled(x: Ivl, s: f64) -> Ivl {
    if s == 1.0 {
        x
    } else {
        x.mul_f64(s)
    }
}

/// The sum of `terms`, from its first (a sum from zero rounds outward once more); `None` for
/// none.
fn sum(terms: impl IntoIterator<Item = Ivl>) -> Option<Ivl> {
    terms.into_iter().reduce(|s, t| s + t)
}

/// A polynomial in Bernstein form on the unit interval.
struct Bernstein(Vec<Ivl>);

impl Bernstein {
    /// Its degree.
    fn degree(&self) -> usize {
        self.0.len().saturating_sub(1)
    }

    /// Its values at the three Simpson nodes: its end coefficients, and at 1/2
    /// `Σ C(m, i) b_i / 2^m` (each binomial an integer, the power of two exact).
    fn samples(&self) -> Option<[Ivl; 3]> {
        let (&first, &last) = (self.0.first()?, self.0.last()?);
        let m = self.degree();
        let total = sum(self
            .0
            .iter()
            .enumerate()
            .map(|(i, &b)| scaled(b, binomial(m, i))))?;
        let half_power = (0..m).fold(1.0_f64, |h, _| h * 0.5);
        Some([first, scaled(total, half_power), last])
    }

    /// The ranges of its Taylor coefficients `p^(k) / k!`, `k < TERMS`, about every parameter
    /// in the piece (module docs): `C(m, k)` times the hull of the `k`-th differences. The
    /// coefficients past its degree are zero and left out, so the result holds `min(m + 1,
    /// TERMS)` of them.
    fn coefficients(&self) -> Vec<Ivl> {
        let m = self.degree();
        let mut out = Vec::with_capacity(TERMS);
        let mut differences = self.0.clone();
        for k in 0..TERMS {
            let Some((&first, rest)) = differences.split_first() else {
                break;
            };
            let hull = rest.iter().fold(first, |h, &x| h.hull(x));
            out.push(scaled(hull, binomial(m, k)));
            differences = differences
                .windows(2)
                .filter_map(|w| match w {
                    [x, y] => Some(*y - *x),
                    _ => None,
                })
                .collect();
        }
        out
    }
}

/// The terms of `Σ_(i + j = k, lo <= i, j) s_i s_j` as a square's: one per `i <= j`, the middle
/// squared and the others doubled, from the smallest `i`.
fn square_terms(s: &[Ivl], k: usize, lo: usize) -> Vec<Ivl> {
    (lo..=k / 2)
        .filter_map(|i| {
            let j = k.checked_sub(i).filter(|&j| j >= lo)?;
            let (si, sj) = (*s.get(i)?, *s.get(j)?);
            Some(if i == j {
                si.square()
            } else {
                (si * sj).mul_f64(2.0)
            })
        })
        .collect()
}

/// `|C'| = sqrt(N · N) / W²`, where `C = A / W` and `N = A'W - AW'` (module docs). The
/// Bernstein hulls of `N` (degree `2p - 2`) and `W` (degree `p`) give intervals of their
/// Taylor coefficients at every parameter. Recover the coefficients of `s = sqrt(N · N)` by
/// equating powers in `s² = N · N`, then divide twice by `W` by equating powers again. The
/// fifth coefficient encloses `|C'|'''' / 24`. Simpson's rule on `[0, 1]` gives
/// `length = (speed(0) + 4 speed(1/2) + speed(1)) / 6 - |C'|''''(ξ) / 2880`.
/// The returned pair contains the length interval and the width of the remainder term.
/// Every interval includes the blossom's rounding and each later operation's rounding.
/// `None` for a degree of 0 or past [`MAX_DEGREE`], a weight or speed not proved positive over
/// the whole piece, and numbers not finite.
pub(super) fn length(points: &[H], point_error: f64, weight_error: f64) -> Option<(Ivl, f64)> {
    let p = points.len().checked_sub(1)?;
    if p == 0 || p > MAX_DEGREE {
        return None;
    }
    let around = |value: f64, error: f64| Ivl::checked(value - error, value + error);
    let w: Vec<Ivl> = points.iter().map(|h| around(h.w, weight_error)).collect();
    let weights = Bernstein(w.clone());
    let wc = weights.coefficients();
    let w0 = *wc.first()?;
    if !w0.is_positive() {
        return None;
    }

    // N's coefficients: per k, the pairs i > j with i + j = k + 1, each scaled by its integer
    // factor over C(2p - 2, k) (by the quotient itself where that is an integer, so exact)
    let m = 2 * p - 2;
    let numerator = |a: &[Ivl]| -> Option<Bernstein> {
        let mut coefficients = Vec::with_capacity(m + 1);
        for k in 0..=m {
            let norm = binomial(m, k);
            let terms = (0..=p).filter_map(|i| {
                let j = (k + 1).checked_sub(i).filter(|&j| j < i)?;
                let pair = *a.get(i)? * *w.get(j)? - *a.get(j)? * *w.get(i)?;
                let factor = (i - j) as f64 * binomial(p, i) * binomial(p, j);
                let quotient = factor / norm;
                Some(if quotient.fract() == 0.0 {
                    scaled(pair, quotient)
                } else {
                    scaled(pair, factor) / Ivl::from(norm)
                })
            });
            coefficients.push(sum(terms)?);
        }
        Some(Bernstein(coefficients))
    };

    let zero = Ivl::from(0.0);
    let mut q = [zero; TERMS];
    let mut node_squares = [zero; 3];
    for axis in 0..3 {
        let a: Vec<Ivl> = points
            .iter()
            .map(|h| {
                around(
                    h.x.to_array().get(axis).copied().unwrap_or(0.0),
                    point_error,
                )
            })
            .collect();
        let numerator = numerator(&a)?;
        let n = numerator.coefficients();
        // (each term added on its own, from the middle out)
        for (k, qk) in q.iter_mut().enumerate() {
            for term in square_terms(&n, k, 0).into_iter().rev() {
                *qk = *qk + term;
            }
        }
        for (total, n) in node_squares.iter_mut().zip(numerator.samples()?) {
            *total = *total + n.square();
        }
    }
    let [q0, ..] = q;
    if !q0.is_positive() {
        return None;
    }
    // s² = Q: s_0 = sqrt(q_0), s_k = (q_k - Σ_(i + j = k, 1 <= i, j) s_i s_j) / (2 s_0)
    let half_over_s0 = Ivl::from(0.5) / q0.sqrt();
    let mut s = vec![q0.sqrt()];
    for (k, &qk) in q.iter().enumerate().skip(1) {
        let rest = square_terms(&s, k, 1).into_iter().fold(qk, |r, t| r - t);
        s.push(rest * half_over_s0);
    }

    // u W = a: u_k = (a_k - Σ_(1 <= i <= k) w_i u_(k-i)) / w_0
    let divide_by_weight = |a: &[Ivl]| -> Vec<Ivl> {
        let mut u: Vec<Ivl> = Vec::with_capacity(TERMS);
        for (k, &ak) in a.iter().enumerate() {
            let mut numerator = ak;
            for i in 1..=k {
                if let (Some(&wi), Some(&uk)) = (wc.get(i), u.get(k - i)) {
                    numerator = numerator - wi * uk;
                }
            }
            u.push(numerator / w0);
        }
        u
    };
    let fourth = *divide_by_weight(&divide_by_weight(&s)).get(4)?;
    let remainder = fourth / Ivl::from(120.0);
    let [start, middle, end] = node_squares.map(Ivl::sqrt);
    let [wa, wm, wz] = weights.samples()?;
    let simpson = (start / wa.square() + (middle / wm.square()).mul_f64(4.0) + end / wz.square())
        / Ivl::from(6.0);
    let length = simpson - remainder;
    length
        .is_finite()
        .then_some((length, remainder.hi - remainder.lo))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pair factors over their binomials, for the cubic: `N`'s degree-4 coefficients are
    /// `3 (A_1 w_0 - A_0 w_1)`, `3/2 (A_2 w_0 - A_0 w_2)`,
    /// `(A_3 w_0 - A_0 w_3) / 2 + 3/2 (A_2 w_1 - A_1 w_2)`, `3/2 (A_3 w_1 - A_1 w_3)` and
    /// `3 (A_3 w_2 - A_2 w_3)`, which at the start give `N(0) = 3 (A_1 w_0 - A_0 w_1)`, the
    /// hodograph's numerator there from `A'(0) = 3 (A_1 - A_0)` and `W'(0) = 3 (w_1 - w_0)`.
    #[test]
    fn the_cubic_numerator_factors() {
        let factor = |i: usize, j: usize| {
            (i - j) as f64 * binomial(3, i) * binomial(3, j) / binomial(4, i + j - 1)
        };
        assert_eq!(factor(1, 0), 3.0);
        assert_eq!(factor(2, 0), 1.5);
        assert_eq!(factor(3, 0), 0.5);
        assert_eq!(factor(2, 1), 1.5);
        assert_eq!(factor(3, 1), 1.5);
        assert_eq!(factor(3, 2), 3.0);
    }

    /// The Taylor coefficients of `t³` in Bernstein form `[0, 0, 0, 1]` hold its derivatives over
    /// `k!` at every parameter in `[0, 1]`: `t³` in `[0, 1]`, `3t²` in `[0, 3]`, `3t` in `[0, 3]`,
    /// `1`, and nothing past the degree.
    #[test]
    fn a_cube_s_taylor_coefficients_hold_its_derivatives() {
        let b = Bernstein([0.0, 0.0, 0.0, 1.0].map(Ivl::from).to_vec());
        let c = b.coefficients();
        assert_eq!(c.len(), 4);
        let holds = |x: Ivl, lo: f64, hi: f64| x.lo <= lo && hi <= x.hi;
        assert!(holds(c[0], 0.0, 1.0) && holds(c[1], 0.0, 3.0), "{c:?}");
        assert!(holds(c[2], 0.0, 3.0) && holds(c[3], 1.0, 1.0), "{c:?}");
        let [s0, s1, s2] = b.samples().unwrap();
        assert!(holds(s0, 0.0, 0.0) && holds(s1, 0.125, 0.125) && holds(s2, 1.0, 1.0));
    }
}
