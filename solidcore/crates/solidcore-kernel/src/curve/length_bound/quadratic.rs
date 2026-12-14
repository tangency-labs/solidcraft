//! The length of a regular quadratic Bézier piece, enclosed by Simpson's rule.
//!
//! Upstream: none. The three rounded samples and the whole-piece derivative bound
//! together enclose the integral (NIST DLMF §3.5(ii), equation 3.5.6).
//! Deviations: no recursion or quadrature estimate used as a certificate.

use super::H;
use cad_geom::interval::Ivl;

/// A quadratic in Bernstein form on the unit interval.
struct Quadratic([Ivl; 3]);

impl Quadratic {
    /// Its values at the three Simpson nodes.
    fn samples(&self) -> [Ivl; 3] {
        let [a, b, c] = self.0;
        [a, (a + b.mul_f64(2.0) + c).mul_f64(0.25), c]
    }

    /// The ranges of the Taylor coefficients `p`, `p'`, and `p'' / 2` about every
    /// parameter in the piece, from the convex hulls of the corresponding control nets.
    fn coefficients(&self) -> [Ivl; 3] {
        let [a, b, c] = self.0;
        let (left, right) = (b - a, c - b);
        [
            a.hull(b).hull(c),
            left.hull(right).mul_f64(2.0),
            right - left,
        ]
    }
}

/// `|C'| = sqrt(N · N) / W²`, where `C = A / W` and `N = A'W - AW'`.
/// Both `N` and `W` are quadratic. Their Bernstein hulls give intervals of their
/// Taylor coefficients at every parameter. Recover the coefficients of `s = sqrt(N · N)`
/// by equating powers in `s² = N · N`, then divide twice by `W` by equating powers again.
/// The fourth coefficient encloses `|C'|'''' / 24`. Simpson's rule on `[0, 1]` gives
/// `length = (speed(0) + 4 speed(1/2) + speed(1)) / 6 - |C'|''''(ξ) / 2880`.
/// The returned pair contains the length interval and the width of the remainder term.
/// Every interval includes the blossom's rounding and each later operation's rounding.
pub(super) fn length(points: &[H], point_error: f64, weight_error: f64) -> Option<(Ivl, f64)> {
    let &[a, b, c] = points else { return None };
    let around = |value: f64, error: f64| Ivl::checked(value - error, value + error);
    let (wa, wb, wc) = (
        around(a.w, weight_error),
        around(b.w, weight_error),
        around(c.w, weight_error),
    );
    let weights = Quadratic([wa, wb, wc]);
    let [w0, w1, w2] = weights.coefficients();
    if !w0.is_positive() {
        return None;
    }

    let zero = Ivl::from(0.0);
    let [mut q0, mut q1, mut q2, mut q3, mut q4] = [zero; 5];
    let mut node_squares = [zero; 3];
    for ((a, b), c) in
        a.x.to_array()
            .into_iter()
            .zip(b.x.to_array())
            .zip(c.x.to_array())
    {
        let (a, b, c) = (
            around(a, point_error),
            around(b, point_error),
            around(c, point_error),
        );
        let numerator = Quadratic([
            (b * wa - a * wb).mul_f64(2.0),
            c * wa - a * wc,
            (c * wb - b * wc).mul_f64(2.0),
        ]);
        let [n0, n1, n2] = numerator.coefficients();
        q0 = q0 + n0.square();
        q1 = q1 + (n0 * n1).mul_f64(2.0);
        q2 = q2 + n1.square() + (n0 * n2).mul_f64(2.0);
        q3 = q3 + (n1 * n2).mul_f64(2.0);
        q4 = q4 + n2.square();
        for (sum, n) in node_squares.iter_mut().zip(numerator.samples()) {
            *sum = *sum + n.square();
        }
    }
    if !q0.is_positive() {
        return None;
    }
    let s0 = q0.sqrt();
    let half_over_s0 = Ivl::from(0.5) / s0;
    let s1 = q1 * half_over_s0;
    let s2 = (q2 - s1.square()) * half_over_s0;
    let s3 = (q3 - (s1 * s2).mul_f64(2.0)) * half_over_s0;
    let s4 = (q4 - (s1 * s3).mul_f64(2.0) - s2.square()) * half_over_s0;

    let divide_by_weight = |[a, b, c, d, e]: [Ivl; 5]| {
        let u0 = a / w0;
        let u1 = (b - w1 * u0) / w0;
        let u2 = (c - w1 * u1 - w2 * u0) / w0;
        let u3 = (d - w1 * u2 - w2 * u1) / w0;
        let u4 = (e - w1 * u3 - w2 * u2) / w0;
        [u0, u1, u2, u3, u4]
    };
    let [_, _, _, _, fourth] = divide_by_weight(divide_by_weight([s0, s1, s2, s3, s4]));
    let remainder = fourth / Ivl::from(120.0);
    let [start, middle, end] = node_squares.map(Ivl::sqrt);
    let [wa, wm, wc] = weights.samples();
    let simpson = (start / wa.square() + (middle / wm.square()).mul_f64(4.0) + end / wc.square())
        / Ivl::from(6.0);
    let length = simpson - remainder;
    length
        .is_finite()
        .then_some((length, remainder.hi - remainder.lo))
}
