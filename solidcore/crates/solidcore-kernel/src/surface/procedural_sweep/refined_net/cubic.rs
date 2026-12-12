//! Cubic axial lift with the original chart's exact rational rotation.
//!
//! In a parent arc, put `r = tau (2u - 1)` and `W = (1 + r²)/(1 + tau²)`.
//! For the subarc's midpoint put `m = tan((atan r_a + atan r_b)/2)`.
//! Then `q = K/L`, with affine `K = r - m`, `L = 1 + r m`, is the tangent of
//! half the angle from the midpoint. Multiplying the parent angular coordinates and
//! their denominator by positive `L` preserves their values. As
//! `K² + L² = (1 + m²)(1 + r²)`, the numerator for
//! `2(q - q³/3)` over that same denominator is a cubic polynomial.
//!
//! The subarc scale makes `scale * L = sqrt((1+r²)/(1+tau²))` at each
//! endpoint by symmetry about the midpoint. Thus adjacent arcs agree on the
//! original homogeneous angular chart after a common endpoint scaling.
//! An affine numerator correction restores the endpoint lifts exactly.
//! The alternating-series error is at most `2 |q|⁵/5`. The uncorrected
//! weight is at most one at the ends, and the weight everywhere is at least
//! `(1+tau²)^(-3/2)` because `scale * L` is affine and positive.
//! This gives `turn_bound`, including the correction.

use super::{atan, bad, Ivl, Result};
use crate::blend::fillet_section::interval::{sin_cos_certified, tan_certified};

#[derive(Clone, Copy)]
pub(super) struct Column {
    pub(super) cos: Ivl,
    pub(super) sin: Ivl,
    pub(super) weight: Ivl,
    pub(super) lift: Ivl,
}

type Poly = [Ivl; 4];

fn linear(a: Ivl, b: Ivl) -> [Ivl; 2] {
    [a, b - a]
}

fn multiply_linears([a, b]: [Ivl; 2], [c, d]: [Ivl; 2]) -> [Ivl; 3] {
    [a * c, a * d + b * c, b * d]
}

fn multiply_quadratic_by_linear([a, b, c]: [Ivl; 3], [d, e]: [Ivl; 2]) -> Poly {
    [a * d, a * e + b * d, b * e + c * d, c * e]
}

fn scale(a: Poly, by: Ivl) -> Poly {
    a.map(|x| x * by)
}

fn add([a, b, c, d]: Poly, [e, f, g, h]: Poly) -> Poly {
    [a + e, b + f, c + g, d + h]
}

fn bernstein([a, b, c, d]: Poly) -> Poly {
    let third = Ivl::from(1.0) / Ivl::from(3.0);
    [a, a + b * third, a + (b + b + c) * third, a + b + c + d]
}

pub(super) fn turn_bound(parent_tau: Ivl, rho: Ivl) -> Ivl {
    let one = Ivl::from(1.0);
    let scale = one + parent_tau.square();
    let denom_reciprocal = scale * scale.sqrt();
    (Ivl::from(2.0) * rho.square() * rho.square() * rho / Ivl::from(5.0)) * (one + denom_reciprocal)
}

pub(super) fn subdivisions(
    taus: &[f64],
    pitch: f64,
    max_spans: usize,
    budget: f64,
) -> Result<usize> {
    let max_pieces = max_spans
        .checked_div(taus.len())
        .ok_or_else(|| bad("missing station spans"))?;
    let tau = Ivl::from(taus.iter().copied().fold(0.0, f64::max));
    let rise = Ivl::from(pitch.abs()) / Ivl::from(std::f64::consts::TAU);
    for n in 1..=max_pieces {
        let rho = tan_certified(tau / Ivl::from(n as f64));
        if (rise * turn_bound(tau, rho)).hi <= budget {
            return Ok(n);
        }
    }
    Err(bad("cubic screw refinement exceeds the station budget"))
}

pub(super) fn subarc(
    a: Ivl,
    b: Ivl,
    parent: Ivl,
    tau: Ivl,
    lambda: Ivl,
) -> Result<([Column; 4], f64)> {
    let one = Ivl::from(1.0);
    let zero = Ivl::from(0.0);
    let two = Ivl::from(2.0);
    let turn_a = tau * (two * a - one);
    let turn_b = tau * (two * b - one);
    let norm = |r: Ivl| (one + r.square()).sqrt();
    let inv_a = one / norm(turn_a);
    let inv_b = one / norm(turn_b);
    // tan((atan(turn_a)+atan(turn_b))/2), giving equal end angles.
    let m = (turn_a * inv_a + turn_b * inv_b) / (inv_a + inv_b);
    let ell_at = |r: Ivl| one + m * r;
    let ell_a = ell_at(turn_a);
    let ell_b = ell_at(turn_b);
    if !(ell_a.lo > 0.0 && ell_b.lo > 0.0) {
        return Err(bad(
            "cubic screw subarc must have a positive angular denominator",
        ));
    }
    let normalizer = norm(turn_a) / (ell_a * norm(tau));
    let r = linear(turn_a, turn_b);
    let ell = linear(ell_a, ell_b);
    let k = linear(turn_a - m, turn_b - m);
    let [r00, r01, r11] = multiply_linears(r, r);
    let [r0, r1] = r;
    let denominator = one + tau.square();
    let w = [one + r00, r01, r11].map(|x| x / denominator);
    let cos_num = [one - r00, zero - r01, zero - r11].map(|x| x / denominator);
    let sin_num = [r0, r1, zero].map(|x| two * x / denominator);
    let a_poly = |p| scale(multiply_quadratic_by_linear(p, ell), normalizer);
    let weight = a_poly(w);
    let cos_local = a_poly(cos_num);
    let sin_local = a_poly(sin_num);
    let (parent_sin, parent_cos) = sin_cos_certified(parent);
    let cos = bernstein(add(
        scale(cos_local, parent_cos),
        scale(sin_local, zero - parent_sin),
    ));
    let sin = bernstein(add(
        scale(cos_local, parent_sin),
        scale(sin_local, parent_cos),
    ));

    let ell2 = multiply_linears(ell, ell);
    let k2 = multiply_linears(k, k);
    let centre = parent + two * atan(m);
    let constant = two * normalizer / ((one + m.square()) * denominator);
    let lift = add(
        scale(weight, centre),
        scale(
            add(
                multiply_quadratic_by_linear(ell2, k),
                scale(multiply_quadratic_by_linear(k2, k), two / Ivl::from(3.0)),
            ),
            constant,
        ),
    );

    // The correction forces exact height at both ends. The homogeneous weights
    // are equal on either side of a subarc boundary by the angle symmetry above.
    let correction = |r: Ivl, ell: Ivl| {
        let q = (r - m) / ell;
        let actual = parent + two * atan(r);
        let approx = centre + two * (q - q.square() * q / Ivl::from(3.0));
        let end_weight = (one + r.square()) / denominator * normalizer * ell;
        (actual - approx) * end_weight
    };
    let [correction_start, correction_slope] =
        linear(correction(turn_a, ell_a), correction(turn_b, ell_b));
    let corrected = add(lift, [correction_start, correction_slope, zero, zero]);
    let lift = bernstein(scale(corrected, lambda));
    let weight = bernstein(weight);
    if weight.iter().any(|w| !w.is_finite() || w.lo <= 0.0) {
        return Err(bad("cubic screw subarc has an uncertified control weight"));
    }
    let rho = ((turn_a - m) / ell_a)
        .mag()
        .max(((turn_b - m) / ell_b).mag());
    if !rho.is_finite() || rho > 0.5 {
        return Err(bad("cubic screw lift requires a short angular interval"));
    }
    let [c0, c1, c2, c3] = cos;
    let [s0, s1, s2, s3] = sin;
    let [w0, w1, w2, w3] = weight;
    let [h0, h1, h2, h3] = lift;
    Ok((
        [
            Column {
                cos: c0,
                sin: s0,
                weight: w0,
                lift: h0,
            },
            Column {
                cos: c1,
                sin: s1,
                weight: w1,
                lift: h1,
            },
            Column {
                cos: c2,
                sin: s2,
                weight: w2,
                lift: h2,
            },
            Column {
                cos: c3,
                sin: s3,
                weight: w3,
                lift: h3,
            },
        ],
        turn_bound(tau, Ivl::from(rho)).hi,
    ))
}
