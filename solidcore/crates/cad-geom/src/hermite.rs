//! Blend curves by Hermite interpolation: one Bézier that joins two curves and agrees with each
//! through its k-th derivative where it meets it. The same maths serves the sketch plane
//! ([`cad_values::Vec2`]) and space ([`cad_values::Vec3`]).
//!
//! [`hermite_bezier`] takes the blend's own derivatives at its two ends and gives the control
//! points. [`unit_speed_derivatives`] turns a curve's derivatives in its own parameter into its
//! derivatives along its arc length (the unit tangent, the curvature vector `κN`, its rate
//! `−κ²T + κ'N + κτB`, ...), which depend on the curve's shape alone. [`blend_bezier`] puts them
//! together: the blend whose arc-length derivatives at each end are the curve's there, so it
//! meets each curve with G1 to G4 continuity whatever either curve's parameterisation.
//! [`arriving_along`] turns a cubic's end onto a line it runs on into.

use std::ops::{Add, Mul, Sub};

use cad_values::{Vec2, Vec3};

use crate::profile::{MAX_DERIVATIVE_ORDER, binom};
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// A vector the blend maths works on: a point or direction in the plane or in space.
pub trait JetVector:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<f64, Output = Self>
{
    /// The zero vector.
    const ZERO: Self;
    /// The dot product.
    fn inner(self, o: Self) -> f64;
    /// Whether every component is finite.
    fn finite(self) -> bool;
}

impl JetVector for Vec2 {
    const ZERO: Self = Vec2::ZERO;
    fn inner(self, o: Self) -> f64 {
        self.dot(o)
    }
    fn finite(self) -> bool {
        self.is_finite()
    }
}

impl JetVector for Vec3 {
    const ZERO: Self = Vec3::ZERO;
    fn inner(self, o: Self) -> f64 {
        self.dot(o)
    }
    fn finite(self) -> bool {
        self.is_finite()
    }
}

/// `(−1)^(m + 1)`: the sign an m-th difference expansion carries in a Bézier's endpoint identity.
fn odd_sign(m: usize) -> f64 {
    if m % 2 == 1 { 1.0 } else { -1.0 }
}

/// The cubic Bézier `p` turned at its end to arrive along `way`, so that it runs on without a corner
/// into a straight line that goes that way. Its ends, the way it starts and the length of its last leg
/// stay. `None` when `way` has no direction or a value is not finite.
#[must_use]
pub fn arriving_along(p: [Vec2; 4], way: Vec2) -> Option<[Vec2; 4]> {
    let [start, out, before, end] = p;
    let turned = [start, out, end - way.normalized()? * before.dist(end), end];
    turned.iter().all(|q| q.is_finite()).then_some(turned)
}

/// Control points of the Bézier of degree `2k + 1`, `k = d0.len()`, that starts at `p0` with
/// derivatives `d0` and ends at `p1` with derivatives `d1`, all with respect to its own parameter
/// on [0, 1]. The derivative vectors are oriented the way the blend runs through each joint, so
/// the blend agrees with that data through its k-th derivative.
///
/// The two ends fix exactly half of the controls each: a Bézier's j-th forward difference is
/// `P⁽ʲ⁾(0)·(n − j)!/n!`, so the first `k + 1` controls follow from the start data and the last
/// `k + 1` from the end data, which meet exactly at the middle control. `None` when the ends
/// disagree on the order, the order is above [`MAX_DERIVATIVE_ORDER`], or a value is not finite.
#[must_use]
pub fn hermite_bezier<V: JetVector>(p0: V, p1: V, d0: &[V], d1: &[V]) -> Option<Vec<V>> {
    let k = d0.len();
    if k != d1.len()
        || k > MAX_DERIVATIVE_ORDER
        || !p0.finite()
        || !p1.finite()
        || d0.iter().chain(d1).any(|d| !d.finite())
    {
        return None;
    }
    let n = 2 * k + 1;
    // Forward differences scale as `(n − j)!/n!`.
    let scale = |j: usize| 1.0 / (0..j).fold(1.0, |acc, i| acc * (n - i) as f64);
    let mut head: Vec<V> = vec![p0];
    for (j, d) in (1..=k).zip(d0) {
        // `Δʲp₀ = P⁽ʲ⁾(0)·(n − j)!/n!`, and solving it for `pⱼ` puts `(−1)^(j − i + 1)` on every
        // control already known.
        let value = head.iter().enumerate().fold(*d * scale(j), |acc, (i, p)| {
            acc + *p * (odd_sign(j - i) * binom(j, i))
        });
        head.push(value);
    }
    // The same at the far end, reading the controls backwards: `Σᵢ(−1)ⁱ·C(j,i)·pₙ₋ᵢ` is
    // `P⁽ʲ⁾(1)·(n − j)!/n!`, and solving that for `pₙ₋ⱼ` puts `(−1)^(j + i + 1)` on every control
    // already known. `tail` holds the controls from the last one backwards.
    let mut tail: Vec<V> = vec![p1];
    for (j, d) in (1..=k).zip(d1) {
        let value = tail
            .iter()
            .enumerate()
            .fold(*d * (scale(j) * odd_sign(j + 1)), |acc, (i, p)| {
                acc + *p * (odd_sign(j + i) * binom(j, i))
            });
        tail.push(value);
    }
    head.extend(tail.into_iter().rev());
    head.iter().all(|p| p.finite()).then_some(head)
}

/// The power series `f / σ` to as many terms as `f` has, `σ` a scalar series whose first term is
/// not zero: `q_m = (f_m − Σ_{i=1..m} σ_i q_{m−i}) / σ_0`.
fn divided<V: JetVector>(f: &[V], sigma: &[f64]) -> Option<Vec<V>> {
    let s0 = *sigma.first()?;
    let mut q: Vec<V> = Vec::new();
    for (m, fm) in f.iter().enumerate() {
        let lower = q
            .iter()
            .rev()
            .zip(sigma.iter().skip(1))
            .take(m)
            .fold(V::ZERO, |acc, (qi, si)| acc + *qi * *si);
        q.push((*fm - lower) * (1.0 / s0));
    }
    Some(q)
}

/// A curve's derivatives along its arc length at a point, from its derivatives `d` (the first,
/// second, ... `k`-th, `k = d.len()`) in its own parameter there: the unit tangent `T`, the
/// curvature vector `κN`, `−κ²T + κ'N + κτB`, and the next, as far as `d` goes, each measured the
/// way the parameter runs.
///
/// By power series in the parameter step `h`: the velocity `v(h) = r'(u + h)`, its speed
/// `σ = √(v·v)`, then `T = v/σ` and each next derivative `(dX/dh)/σ` (as `ds = σ dh`), each
/// series one term shorter than the last; the values are the series' first terms. `None` where
/// the curve has no tangent (`r' = 0`), for more than [`MAX_DERIVATIVE_ORDER`] derivatives, or
/// a value that is not finite.
#[must_use]
pub fn unit_speed_derivatives<V: JetVector>(d: &[V]) -> Option<Vec<V>> {
    let k = d.len();
    if k == 0 || k > MAX_DERIVATIVE_ORDER || d.iter().any(|x| !x.finite()) {
        return None;
    }
    // The velocity's Taylor coefficients: `v_m = r⁽ᵐ⁺¹⁾/m!`.
    let mut factorial = 1.0;
    let mut v: Vec<V> = Vec::new();
    for (m, x) in d.iter().enumerate() {
        if m > 0 {
            factorial *= m as f64;
        }
        v.push(*x * (1.0 / factorial));
    }
    // The speed squared, `q = v·v`, and its square root `σ`: `σ_0 = √q_0`,
    // `σ_m = (q_m − Σ_{i=1..m−1} σ_i σ_{m−i}) / (2σ_0)`.
    let q: Vec<f64> = (0..k)
        .map(|m| {
            v.iter()
                .take(m + 1)
                .zip(v.iter().take(m + 1).rev())
                .map(|(a, b)| a.inner(*b))
                .sum()
        })
        .collect();
    let s0 = q.first()?.sqrt();
    if !(s0 > 0.0 && s0.is_finite()) {
        return None;
    }
    let mut sigma: Vec<f64> = vec![s0];
    for qm in q.iter().skip(1) {
        let m = sigma.len();
        let cross: f64 = sigma
            .iter()
            .skip(1)
            .zip(sigma.iter().skip(1).rev())
            .take(m - 1)
            .map(|(a, b)| a * b)
            .sum();
        sigma.push((qm - cross) / (2.0 * s0));
    }
    let mut out = Vec::new();
    let mut e = divided(&v, &sigma)?;
    out.push(*e.first()?);
    for _ in 1..k {
        let de: Vec<V> = e
            .iter()
            .enumerate()
            .skip(1)
            .map(|(m, x)| *x * m as f64)
            .collect();
        e = divided(&de, &sigma)?;
        out.push(*e.first()?);
    }
    out.iter().all(|x| x.finite()).then_some(out)
}

/// The blend's derivatives at one joint from the curve's own there: its arc-length derivatives
/// ([`unit_speed_derivatives`]) at the speed `reach`, so the j-th is `reach^j` times the curve's,
/// and the odd ones turned round where the curve's parameter runs against the blend (`flip`).
fn joint<V: JetVector>(d: &[V], reach: f64, flip: bool) -> Option<Vec<V>> {
    let e = unit_speed_derivatives(d)?;
    let mut power = 1.0;
    Some(
        e.into_iter()
            .enumerate()
            .map(|(i, x)| {
                power *= reach;
                // The (i + 1)-th derivative: odd when `i` is even.
                x * if flip && i % 2 == 0 { -power } else { power }
            })
            .collect(),
    )
}

/// The control points of the blend from `p0` to `p1` that agrees with a curve at each end through
/// its k-th derivative along its arc length, `k = d0.len()` (G1 to G4): a Bézier of degree
/// `2k + 1` ([`hermite_bezier`]).
///
/// `d0` are the first curve's derivatives at `p0` in its own parameter, and `flip0` says that
/// parameter runs against the blend there (towards the curve, where the blend runs away from
/// it); `d1` and `flip1` the same for the second curve at `p1` (where the blend runs into the
/// curve). At each joint the blend moves at the speed `L`, the distance from `p0` to `p1`, with
/// no acceleration along its tangent: its j-th derivative is `L^j` times the curve's j-th along
/// its arc length. So the result depends on the curves' shapes alone, scales with the figure, and
/// at G1 is the cubic `p0, p0 + T₀L/3, p1 − T₁L/3, p1` with `T` each joint's tangent the way the
/// blend runs. `None` where the ends are at one place, either curve has no tangent at its end,
/// the orders differ, or a value is not finite.
#[must_use]
pub fn blend_bezier<V: JetVector>(
    p0: V,
    d0: &[V],
    flip0: bool,
    p1: V,
    d1: &[V],
    flip1: bool,
) -> Option<Vec<V>> {
    let chord = p1 - p0;
    let reach = chord.inner(chord).sqrt();
    if !(reach > 0.0 && reach.is_finite()) || d0.len() != d1.len() {
        return None;
    }
    let (d0, d1) = (joint(d0, reach, flip0)?, joint(d1, reach, flip1)?);
    // Each half of the control points is made about its own end, so the binomial sums cancel
    // over the chord and not over where the curve is: far from the origin the end derivatives
    // keep their digits. The first half hangs on `p0`, the second on `p1`, both exactly.
    let start = hermite_bezier(V::ZERO, chord, &d0, &d1)?;
    let end = hermite_bezier(V::ZERO - chord, V::ZERO, &d0, &d1)?;
    let half = start.len() / 2;
    Some(
        start
            .iter()
            .take(half)
            .map(|q| *q + p0)
            .chain(end.iter().skip(half).map(|q| *q + p1))
            .collect(),
    )
}

#[cfg(test)]
#[path = "hermite_tests.rs"]
mod tests;
