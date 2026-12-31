//! Exact signs on analytic surfaces, with no tolerance: which side of a plane, sphere, cone
//! (cylinders included) or torus a point lies on ([`plane_side`], [`sphere_side`],
//! [`cone_side`], [`torus_side`]).
//!
//! Each answer is the exact sign of a polynomial in the stored doubles, so two calls that
//! ask the same question never disagree, and a point a millionth of a model tolerance off a
//! surface is told from one on it. A test first evaluates its polynomial in doubles beside a
//! bound on that evaluation's rounding error (a semi-static filter); when the value clears
//! the bound, its sign is the exact sign. Only when it does not is the polynomial evaluated
//! again exactly, in expansions ([`super::expansion`]), and its sign read off. The filter
//! costs a few more multiplications than the plain double evaluation, and it decides every
//! point that is not within about `1e-13` (relative) of the surface.
//!
//! **The filter's bound.** Every operation is counted along each path through the
//! evaluation: an input counts 0, a difference of two inputs 1, a sum or difference one more
//! than its deeper operand, a product one more than both operands together. With `n` the
//! count of the whole polynomial and no underflow or overflow, the computed value is within
//! `gamma_n A` of the exact one (Higham, *Accuracy and Stability of Numerical Algorithms*,
//! 2nd ed., §3.1, `gamma_n = n u / (1 - n u)`, `u = 2^-53`), where `A` is the same polynomial
//! evaluated on the absolute values of its terms. The test evaluates `A` beside the value;
//! the computed `A` is at least `(1 - u)^n` of the exact one, and multiplying it by
//! `(n + 1) u` and rounding gives a bound at least `gamma_n` times the exact `A` for every
//! `n` below a million. A value strictly larger than that bound has its exact sign.
//!
//! **Inputs.** The rounded differences `x - o` and every other datum (normal, axis, radius,
//! slope) must be zero or of magnitude between `2^-64` and `2^64` (`in_window`). Then each
//! is a multiple of `2^-116`, every value the polynomials form (of degree at most 8) is zero
//! or a multiple of `2^-928`, so no step underflows (a difference of two doubles never
//! has an underflow error), and none comes near overflow. Outside that window, and for a
//! non-finite input, a test answers `None`: the caller keeps its own decision. Inside it the
//! filter's bound holds; the exact evaluation answers `None` only for an exact product out
//! of range, which needs a point and an origin of very different magnitudes (one under
//! `2^-64` of the other), and the caller then keeps its own decision too.
//!
//! **The polynomials** read the stored data as written, with no normalising:
//! - plane through `o` with normal `n` (any length): `n . (x - o)`;
//! - sphere: `|x - c|^2 - r^2`;
//! - cone about the axis `a` through `o`, of radius `r + t h` at height `h = (x - o) . a`
//!   (a cylinder for `t = 0`): `|x - o|^2 - h^2 - (r + t h)^2`, and outside wherever
//!   `r + t h < 0`. This reads `a` as the unit axis its stored components round
//!   ([`Implicit::Cone`]'s own convention); a stored axis is unit to rounding, so the
//!   surface it describes moves by about `1e-16` of its size, far below any model tolerance;
//! - ring torus (major radius `R` above minor radius `r > 0`), same axis convention:
//!   `(|x - c|^2 + R^2 - r^2)^2 - 4 R^2 (|x - c|^2 - h^2)`, whose sign is the side because
//!   the second factor of `((rho - R)^2 + h^2 - r^2)((rho + R)^2 + h^2 - r^2)` is positive.
//!
//! The sign convention is [`Implicit::signed_distance`]'s: `Greater` on the side the data's
//! normal points to (a plane's normal; away from a cone's axis or a torus's circle; out of
//! a sphere), `Less` on the other, `Equal` on the surface.
//!
//! **Proofs.** The filters and exact evaluations are transcribed into Lean against the
//! Anneal pilot's IEEE model, beside its proofs of the expansion arithmetic they reuse
//! (`two_sum`, `product_pair`, `grow_into`); a drift hash fails the nightly check when this
//! file changes under them.
//!
//! Upstream: none (Shewchuk, "Adaptive Precision Floating-Point Arithmetic and Fast Robust
//! Geometric Predicates", 1997, for the filter-then-expansion scheme).
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! [`Implicit::Cone`]: crate::surface::implicit::Implicit::Cone
//! [`Implicit::signed_distance`]: crate::surface::implicit::Implicit::signed_distance

use std::cmp::Ordering;

use super::expansion::{add_mul_into, grow_into_checked, sign};
use crate::math::Vec3;

/// `2^-64`: the least nonzero input magnitude the filters take.
const WINDOW_LO: f64 = 5.421_010_862_427_522e-20;
/// `2^64`: the largest input magnitude the filters take.
const WINDOW_HI: f64 = 18_446_744_073_709_551_616.0;
/// `u = 2^-53`, the unit roundoff of a double.
const U: f64 = 1.110_223_024_625_156_5e-16;

/// The filter's factor for an evaluation of count `n`: `(n + 1) u`.
pub(super) const fn err(n: u32) -> f64 {
    #[allow(clippy::cast_lossless)]
    let k = (n + 1) as f64;
    k * U
}

/// Whether `x` is zero or of magnitude in `[2^-64, 2^64]` (false for NaN and infinities).
#[inline]
pub(super) fn in_window(x: f64) -> bool {
    let a = x.abs();
    x == 0.0 || (WINDOW_LO..=WINDOW_HI).contains(&a)
}

#[inline]
pub(super) fn vec_in_window(v: Vec3) -> bool {
    in_window(v.x) && in_window(v.y) && in_window(v.z)
}

/// The sign of a filtered value `f` against its error `bound`, or `None` when `f` does not
/// clear it. One well-predicted test, and the sign a select: a branch on the side itself
/// mispredicts on points that fall either side at random.
#[inline]
pub(super) fn decide(f: f64, bound: f64) -> Option<Ordering> {
    let side = if f > 0.0 {
        Ordering::Greater
    } else {
        Ordering::Less
    };
    (f.abs() > bound).then_some(side)
}

/// Adds every component of `e`, negated when `negate`, into `acc` (checked grow-expansion).
#[inline]
fn grow_all(acc: &mut Vec<f64>, e: &[f64], negate: bool) -> Option<()> {
    for &c in e {
        grow_into_checked(acc, if negate { -c } else { c })?;
    }
    Some(())
}

/// `e + f` as a nonoverlapping expansion, grown from empty.
pub(super) fn x_sum(e: &[f64], f: &[f64]) -> Option<Vec<f64>> {
    let mut acc = Vec::new();
    grow_all(&mut acc, e, false)?;
    grow_all(&mut acc, f, false)?;
    Some(acc)
}

/// `e - f` as a nonoverlapping expansion, grown from empty.
pub(super) fn x_diff(e: &[f64], f: &[f64]) -> Option<Vec<f64>> {
    let mut acc = Vec::new();
    grow_all(&mut acc, e, false)?;
    grow_all(&mut acc, f, true)?;
    Some(acc)
}

/// `e f` as a nonoverlapping expansion, grown from empty; `None` for a product out of the
/// exact product's range.
pub(super) fn x_mul(e: &[f64], f: &[f64]) -> Option<Vec<f64>> {
    let mut acc = Vec::new();
    add_mul_into(&mut acc, e, f)?;
    Some(acc)
}

/// The exact sign of an expansion built by the helpers above.
#[inline]
pub(super) fn x_sign(e: &[f64]) -> Ordering {
    sign(e).cmp(&0)
}

/// `x - o`, each component an exact expansion.
pub(super) fn x_diff3(x: Vec3, o: Vec3) -> Option<[Vec<f64>; 3]> {
    Some([
        x_diff(&[x.x], &[o.x])?,
        x_diff(&[x.y], &[o.y])?,
        x_diff(&[x.z], &[o.z])?,
    ])
}

/// `u . v` for expansions `u` and doubles `v`, exactly.
pub(super) fn x_dot(u: &[Vec<f64>; 3], v: Vec3) -> Option<Vec<f64>> {
    let [ux, uy, uz] = u;
    let s = x_sum(&x_mul(ux, &[v.x])?, &x_mul(uy, &[v.y])?)?;
    x_sum(&s, &x_mul(uz, &[v.z])?)
}

/// `|u|^2` for expansions `u`, exactly.
pub(super) fn x_norm2(u: &[Vec<f64>; 3]) -> Option<Vec<f64>> {
    let [ux, uy, uz] = u;
    let s = x_sum(&x_mul(ux, ux)?, &x_mul(uy, uy)?)?;
    x_sum(&s, &x_mul(uz, uz)?)
}

/// Which side of the plane through `origin` with normal `normal` (any nonzero length) the
/// point `x` lies on: the exact sign of `normal . (x - origin)`. `None` for an input outside
/// the window.
#[must_use]
pub fn plane_side(x: Vec3, origin: Vec3, normal: Vec3) -> Option<Ordering> {
    // count: differences 1, products 2, sums 3 and 4
    let (dx, dy, dz) = (x.x - origin.x, x.y - origin.y, x.z - origin.z);
    if !(in_window(dx) && in_window(dy) && in_window(dz) && vec_in_window(normal)) {
        return None;
    }
    let (tx, ty, tz) = (normal.x * dx, normal.y * dy, normal.z * dz);
    let f = (tx + ty) + tz;
    let a = (tx.abs() + ty.abs()) + tz.abs();
    if let Some(side) = decide(f, err(4) * a) {
        return Some(side);
    }
    plane_side_exact(x, origin, normal)
}

fn plane_side_exact(x: Vec3, origin: Vec3, normal: Vec3) -> Option<Ordering> {
    let d = x_diff3(x, origin)?;
    Some(x_sign(&x_dot(&d, normal)?))
}

/// Which side of the sphere about `centre` of radius `radius` the point `x` lies on: the exact
/// sign of `|x - centre|^2 - radius^2` (`Greater` outside). `None` for an input outside the
/// window.
#[must_use]
pub fn sphere_side(x: Vec3, centre: Vec3, radius: f64) -> Option<Ordering> {
    // count: differences 1, squares 3, sums 4 and 5, radius squared 1, difference 6
    let (dx, dy, dz) = (x.x - centre.x, x.y - centre.y, x.z - centre.z);
    if !(in_window(dx) && in_window(dy) && in_window(dz) && in_window(radius)) {
        return None;
    }
    let s = (dx * dx + dy * dy) + dz * dz;
    let rr = radius * radius;
    let f = s - rr;
    let a = s + rr;
    if let Some(side) = decide(f, err(6) * a) {
        return Some(side);
    }
    sphere_side_exact(x, centre, radius)
}

fn sphere_side_exact(x: Vec3, centre: Vec3, radius: f64) -> Option<Ordering> {
    let d = x_diff3(x, centre)?;
    let f = x_diff(&x_norm2(&d)?, &x_mul(&[radius], &[radius])?)?;
    Some(x_sign(&f))
}

/// Which side of the cone about `axis` (read as unit) through `origin`, of radius
/// `radius + tan_angle h` at height `h = (x - origin) . axis`, the point `x` lies on: the
/// exact sign of `|x - origin|^2 - h^2 - (radius + tan_angle h)^2` where
/// `radius + tan_angle h >= 0`, and `Greater` where it is negative (past the apex). A cylinder
/// is `tan_angle = 0`. `None` for an input outside the window.
#[must_use]
pub fn cone_side(
    x: Vec3,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
) -> Option<Ordering> {
    let (dx, dy, dz) = (x.x - origin.x, x.y - origin.y, x.z - origin.z);
    if !(in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && vec_in_window(axis)
        && in_window(radius)
        && in_window(tan_angle))
    {
        return None;
    }
    // h: products 2, sums 3 and 4; |d|^2: squares 3, sums 4 and 5
    let (px, py, pz) = (dx * axis.x, dy * axis.y, dz * axis.z);
    let h = (px + py) + pz;
    let ha = (px.abs() + py.abs()) + pz.abs();
    let dd = (dx * dx + dy * dy) + dz * dz;
    // the local radius: t h 5, sum 6
    let rad = radius + tan_angle * h;
    let rad_a = radius.abs() + tan_angle.abs() * ha;
    let rad_side = match decide(rad, err(6) * rad_a) {
        Some(side) => side,
        None => cone_radius_exact(x, origin, axis, radius, tan_angle)?,
    };
    if rad_side == Ordering::Less {
        return Some(Ordering::Greater);
    }
    // h^2 9, |d|^2 - h^2 10, radius squared 13, difference 14
    let rho2 = dd - h * h;
    let f = rho2 - rad * rad;
    let rho2_a = dd + ha * ha;
    let a = rho2_a + rad_a * rad_a;
    if let Some(side) = decide(f, err(14) * a) {
        return Some(side);
    }
    cone_side_exact(x, origin, axis, radius, tan_angle)
}

/// `radius + tan_angle ((x - origin) . axis)`, exactly.
fn cone_radius_x(
    x: Vec3,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
) -> Option<(Vec<f64>, Vec<f64>, Vec<f64>)> {
    let d = x_diff3(x, origin)?;
    let h = x_dot(&d, axis)?;
    let rad = x_sum(&[radius], &x_mul(&[tan_angle], &h)?)?;
    let dd = x_norm2(&d)?;
    Some((h, rad, dd))
}

fn cone_radius_exact(
    x: Vec3,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
) -> Option<Ordering> {
    let (_, rad, _) = cone_radius_x(x, origin, axis, radius, tan_angle)?;
    Some(x_sign(&rad))
}

fn cone_side_exact(
    x: Vec3,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
) -> Option<Ordering> {
    let (h, rad, dd) = cone_radius_x(x, origin, axis, radius, tan_angle)?;
    let rho2 = x_diff(&dd, &x_mul(&h, &h)?)?;
    let f = x_diff(&rho2, &x_mul(&rad, &rad)?)?;
    Some(x_sign(&f))
}

/// Which side of the ring torus about `axis` (read as unit) through `centre`, of major radius
/// `major` and minor radius `minor`, the point `x` lies on: the exact sign of
/// `(|x - centre|^2 + major^2 - minor^2)^2 - 4 major^2 (|x - centre|^2 - h^2)`, `h` the height
/// `(x - centre) . axis` (`Greater` outside the tube). `None` unless
/// `major > minor > 0`, and for an input outside the window.
#[must_use]
pub fn torus_side(x: Vec3, centre: Vec3, axis: Vec3, major: f64, minor: f64) -> Option<Ordering> {
    let (dx, dy, dz) = (x.x - centre.x, x.y - centre.y, x.z - centre.z);
    if !(minor > 0.0
        && major > minor
        && in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && vec_in_window(axis)
        && in_window(major)
        && in_window(minor))
    {
        return None;
    }
    // h: 4, |d|^2: 5, h^2: 9, rho^2 = |d|^2 - h^2: 10
    let (px, py, pz) = (dx * axis.x, dy * axis.y, dz * axis.z);
    let h = (px + py) + pz;
    let ha = (px.abs() + py.abs()) + pz.abs();
    let dd = (dx * dx + dy * dy) + dz * dz;
    let rho2 = dd - h * h;
    let rho2_a = dd + ha * ha;
    // R^2, r^2: 1; s = |d|^2 + R^2 - r^2: 6, 7; s^2: 15
    let (mm, nn) = (major * major, minor * minor);
    let s = (dd + mm) - nn;
    let s_a = (dd + mm) + nn;
    // 4 R^2: 2; times rho^2: 13; f: 16
    let q = (4.0 * mm) * rho2;
    let q_a = (4.0 * mm) * rho2_a;
    let f = s * s - q;
    let a = s_a * s_a + q_a;
    if let Some(side) = decide(f, err(16) * a) {
        return Some(side);
    }
    torus_side_exact(x, centre, axis, major, minor)
}

fn torus_side_exact(x: Vec3, centre: Vec3, axis: Vec3, major: f64, minor: f64) -> Option<Ordering> {
    let d = x_diff3(x, centre)?;
    let h = x_dot(&d, axis)?;
    let dd = x_norm2(&d)?;
    let rho2 = x_diff(&dd, &x_mul(&h, &h)?)?;
    let mm = x_mul(&[major], &[major])?;
    let s = x_diff(&x_sum(&dd, &mm)?, &x_mul(&[minor], &[minor])?)?;
    let q = x_mul(&x_mul(&[4.0], &mm)?, &rho2)?;
    let f = x_diff(&x_mul(&s, &s)?, &q)?;
    Some(x_sign(&f))
}

#[cfg(test)]
#[path = "analytic_sign_tests.rs"]
mod tests;
