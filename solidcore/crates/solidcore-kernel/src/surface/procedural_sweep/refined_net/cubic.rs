//! Cubic axial lift with the original chart's exact rational rotation.
//!
//! In a parent arc, put `r = tau (2u - 1)` and `W = (1 + r²)/(1 + tau²)`.
//! For the subarc's midpoint put `m = tan((atan r_a + atan r_b)/2)`.
//! Then `q = K/L`, with affine `K = r - m`, `L = 1 + r m`, is the tangent of
//! half the angle from the midpoint. Multiplying the parent angular coordinates and
//! their denominator by positive `L` preserves their values. As
//! `K² + L² = (1 + m²)(1 + r²)`, the homogeneous numerator of the lift
//! about the midpoint is proportional to `2 L² K + (4/3 + a) K³`.
//! This approximates `2 atan(q)` by `(2 q + (4/3 + a) q³)/(1 + q²)`.
//!
//! The subarc scale makes `scale * L = sqrt((1+r²)/(1+tau²))` at each
//! endpoint by symmetry about the midpoint. Thus adjacent arcs agree on the
//! original homogeneous angular chart after a common endpoint scaling.
//! Interpolating the endpoint numerator errors makes the endpoint lifts exact.
//! The cubic coefficient adjustment `a = -2 rho²/5`, for `rho >= |q|`,
//! reduces the error after that interpolation. The Taylor remainder bounds
//! the uncorrected turn error by `2 rho⁵/5`. The weight is at most one at
//! either end and at least `(1+tau²)^(-3/2)` throughout. For short subarcs,
//! bounding the corrected numerator directly also captures cancellation.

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

/// Geometry of one subarc in the original angular chart.
struct Arc {
    tau: Ivl,
    left: Ivl,
    right: Ivl,
    middle: Ivl,
    scale: Ivl,
    radius: f64,
    adjustment: Ivl,
}

impl Arc {
    fn new(tau: Ivl, left: Ivl, right: Ivl) -> Option<Self> {
        let one = Ivl::from(1.0);
        let norm = |r: Ivl| (one + r.square()).sqrt();
        let il = one / norm(left);
        let ir = one / norm(right);
        // Equal endpoint angles about the midpoint.
        let middle = (left * il + right * ir) / (il + ir);
        let ll = one + middle * left;
        let lr = one + middle * right;
        if !(ll.lo > 0.0 && lr.lo > 0.0) {
            return None;
        }
        let radius = ((left - middle) / ll)
            .mag()
            .max(((right - middle) / lr).mag());
        if !(radius.is_finite() && radius <= 0.5) {
            return None;
        }
        let scale = norm(left) / (ll * norm(tau));
        let adjustment = Ivl::from(-2.0) / Ivl::from(5.0) * Ivl::from(radius).square();
        Some(Self {
            tau,
            left,
            right,
            middle,
            scale,
            radius,
            adjustment,
        })
    }

    fn ell(&self, r: Ivl) -> Ivl {
        Ivl::from(1.0) + r * self.middle
    }

    fn weight(&self, r: Ivl, ell: Ivl) -> Ivl {
        let one = Ivl::from(1.0);
        self.scale * ell * (one + r.square()) / (one + self.tau.square())
    }

    /// Outward enclosure of the exact lift numerator minus its cubic approximation.
    /// Multiplying the alternating series for `2 atan(q)` by `1+q²` yields
    /// `2q + 4q³/3 - 4q⁵(1/15 - q²/35 + q⁴/63 - ...)`. The exact weight identity
    /// cancels `1+q²`; the remaining cubic factor is `-K³`.
    fn numerator_error(&self, k: Ivl, q: Ivl) -> Ivl {
        let one = Ivl::from(1.0);
        let q2 = q.square();
        let lower = one / Ivl::from(15.0) - q2 / Ivl::from(35.0);
        let upper = lower + q2.square() / Ivl::from(63.0);
        let series = Ivl::new(lower.lo, upper.hi);
        let scale = self.scale / ((one + self.middle.square()) * (one + self.tau.square()));
        (Ivl::from(0.0) - k * k.square()) * (Ivl::from(4.0) * q2 * series + self.adjustment) * scale
    }

    fn correction(&self, r: Ivl) -> Ivl {
        let one = Ivl::from(1.0);
        let two = Ivl::from(2.0);
        let ell = self.ell(r);
        let q = (r - self.middle) / ell;
        let q2 = q.square();
        let approximation =
            q * (two + (Ivl::from(4.0) / Ivl::from(3.0) + self.adjustment) * q2) / (one + q2);
        // Evaluate the point error with the full certified atan series. The
        // truncated range series is used only to bound the intervening arc.
        self.weight(r, ell) * (two * atan(q) - approximation)
    }

    fn tight_bound(&self, endpoints: [Ivl; 2]) -> Option<f64> {
        const CELLS: u32 = 32;
        let [start, end] = endpoints;
        let slope = end - start;
        let mut bound = 0.0_f64;
        for i in 0..CELLS {
            let t = Ivl::new(
                f64::from(i) / f64::from(CELLS),
                f64::from(i + 1) / f64::from(CELLS),
            );
            let r = self.left + t * (self.right - self.left);
            let ell = self.ell(r);
            let weight = self.weight(r, ell);
            if !(weight.is_finite() && weight.lo > 0.0 && ell.lo > 0.0) {
                return None;
            }
            // q is increasing in r. Intersect its interval evaluation with the
            // already certified range before using the alternating expansion.
            let k = r - self.middle;
            let q = k / ell;
            let q = Ivl::new(q.lo.max(-self.radius), q.hi.min(self.radius));
            let numerator_error = self.numerator_error(k, q);
            bound = bound.max(((numerator_error - (start + t * slope)) / weight).mag());
        }
        bound.is_finite().then_some(bound)
    }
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
    let mut distinct = Vec::new();
    distinct
        .try_reserve_exact(taus.len())
        .map_err(|_| bad("cannot allocate screw subdivision inputs"))?;
    distinct.extend_from_slice(taus);
    cad_geom::sort::f64_total(&mut distinct);
    distinct.dedup();
    // Larger parent arcs usually provide the limiting bound, so test them first.
    for n in 1..=max_pieces {
        let rho = tan_certified(tau / Ivl::from(n as f64));
        if (rise * turn_bound(tau, rho)).hi <= budget {
            return Ok(n);
        }
        let fits = |tau| {
            let tau = Ivl::from(tau);
            let turn = |i| {
                tau * (Ivl::from(2.0) * (Ivl::from(i as f64) / Ivl::from(n as f64))
                    - Ivl::from(1.0))
            };
            (0..n).all(|i| {
                Arc::new(tau, turn(i), turn(i + 1)).is_some_and(|arc| {
                    let ends = [arc.correction(arc.left), arc.correction(arc.right)];
                    arc.tight_bound(ends)
                        .is_some_and(|bound| (rise * Ivl::from(bound)).hi <= budget)
                })
            })
        };
        if distinct.iter().copied().rev().all(fits) {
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
    let arc = Arc::new(tau, turn_a, turn_b)
        .ok_or_else(|| bad("cubic screw lift requires a short regular angular interval"))?;
    let m = arc.middle;
    let ell_a = arc.ell(turn_a);
    let ell_b = arc.ell(turn_b);
    let normalizer = arc.scale;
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
    let constant = normalizer / ((one + m.square()) * denominator);
    let lift = add(
        scale(weight, centre),
        scale(
            add(
                scale(multiply_quadratic_by_linear(ell2, k), two),
                scale(
                    multiply_quadratic_by_linear(k2, k),
                    Ivl::from(4.0) / Ivl::from(3.0) + arc.adjustment,
                ),
            ),
            constant,
        ),
    );

    // Correct the very rational lift represented by the control columns.
    let endpoints @ [start, end] = [arc.correction(turn_a), arc.correction(turn_b)];
    let [correction_start, correction_slope] = linear(start, end);
    let corrected = add(lift, [correction_start, correction_slope, zero, zero]);
    let lift = bernstein(scale(corrected, lambda));
    let weight = bernstein(weight);
    if weight.iter().any(|w| !w.is_finite() || w.lo <= 0.0) {
        return Err(bad("cubic screw subarc has an uncertified control weight"));
    }
    let coarse = turn_bound(tau, Ivl::from(arc.radius)).hi;
    let bound = arc
        .tight_bound(endpoints)
        .map_or(coarse, |tight| tight.min(coarse));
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
        bound,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_lift_matches_the_screw_at_both_ends() {
        let tau = Ivl::from(0.2);
        let left = Ivl::from(0.2);
        let right = Ivl::from(0.6);
        let parent = Ivl::from(0.7);
        let rise = Ivl::from(-0.9);
        let two = Ivl::from(2.0);
        let ([first, _, _, last], _) = subarc(left, right, parent, tau, rise).unwrap();
        for (u, column) in [(left, first), (right, last)] {
            let expected = rise * (parent + two * atan(tau * (two * u - Ivl::from(1.0))));
            assert!((column.lift / column.weight - expected).mag() < 1e-12);
        }
    }
}
