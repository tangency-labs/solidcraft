//! Affine maps as the row-vector 4×4 matrix `m[row][col]`: a point `p` maps to
//! `[p.x p.y p.z 1] · m`. Rows 0..3 are the images of the X, Y and Z axes; row 3 is the
//! translation.

use crate::Refused;
use crate::vector;

/// An affine map, `m[row][col]`, in the row-vector convention above.
pub type Matrix = [[f64; 4]; 4];

/// The identity map.
pub const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// The images of the X, Y and Z axes, and the translation.
#[inline]
fn rows(m: &Matrix) -> [[f64; 3]; 4] {
    [
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
        [m[3][0], m[3][1], m[3][2]],
    ]
}

/// Signed volume scale of the linear part (translation ignored); a reflection reverses its sign.
#[must_use]
#[inline]
pub fn linear_determinant(m: &Matrix) -> f64 {
    let [x, y, z, _] = rows(m);
    vector::triple_product(x, y, z)
}

/// A pure translation by `d`, whatever its numbers.
#[must_use]
#[inline]
pub const fn translation_of(d: [f64; 3]) -> Matrix {
    let mut m = IDENTITY;
    m[3] = [d[0], d[1], d[2], 1.0];
    m
}

/// The translation by `by`.
///
/// # Errors
/// [`Refused`] for a displacement that is not finite.
pub fn translation(by: [f64; 3]) -> Result<Matrix, Refused> {
    if !finite(&by) {
        return Err(Refused);
    }
    Ok(translation_of(by))
}

/// The translation that brings `from` to `to`.
///
/// # Errors
/// [`Refused`] for a displacement (`to - from`) that is not finite.
pub fn translation_between(from: [f64; 3], to: [f64; 3]) -> Result<Matrix, Refused> {
    let displacement = vector::sub(to, from);
    if !finite(&displacement) {
        return Err(Refused);
    }
    Ok(translation_of(displacement))
}

/// `point` carried by the displacement `by` in the same frame.
#[must_use]
#[inline]
pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    vector::add(point, by)
}

/// `a · b`: apply `a`, then `b`. Each entry sums `0.0 + a[i][0] b[0][j] + … + a[i][3] b[3][j]`
/// in that order.
#[must_use]
#[inline]
pub fn concat(a: &Matrix, b: &Matrix) -> Matrix {
    let mut r = [[0.0; 4]; 4];
    for (r_row, a_row) in r.iter_mut().zip(a.iter()) {
        for (a_val, b_row) in a_row.iter().zip(b.iter()) {
            for (r_val, b_val) in r_row.iter_mut().zip(b_row.iter()) {
                *r_val += a_val * b_val;
            }
        }
    }
    r
}

/// Apply `first`, then `second`, as one map.
///
/// # Errors
/// [`Refused`] when either map, or the map they make, has a number that is not finite.
pub fn then(first: &Matrix, second: &Matrix) -> Result<Matrix, Refused> {
    if !finite(first.as_flattened()) || !finite(second.as_flattened()) {
        return Err(Refused);
    }
    let both = concat(first, second);
    if !finite(both.as_flattened()) {
        return Err(Refused);
    }
    Ok(both)
}

/// `p` under `m`: `t + x a + y b + z c` per coordinate, summed in that order (`a`, `b`, `c` the
/// axes' images, `t` the translation).
#[must_use]
#[inline]
pub fn apply_point(m: &Matrix, p: [f64; 3]) -> [f64; 3] {
    let [tx, ty, tz, td] = rows(m);
    [
        td[0] + p[0] * tx[0] + p[1] * ty[0] + p[2] * tz[0],
        td[1] + p[0] * tx[1] + p[1] * ty[1] + p[2] * tz[1],
        td[2] + p[0] * tx[2] + p[1] * ty[2] + p[2] * tz[2],
    ]
}

/// How far `point` lies along `direction` from `origin` ([`vector::distance_along`]).
#[must_use]
#[inline]
pub fn distance_along(origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
    vector::distance_along(point, origin, direction)
}
