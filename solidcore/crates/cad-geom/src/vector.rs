//! Points and directions as `[x, y, z]`.

/// `a - b`, component by component.
#[must_use]
#[inline]
pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a + b`, component by component.
#[must_use]
#[inline]
pub(crate) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// The dot product, summed x, y, z in that order.
#[must_use]
#[inline]
pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0]) + (a[1] * b[1]) + (a[2] * b[2])
}

/// `a · (b × c)`: the signed volume of the box the three span.
#[must_use]
#[inline]
pub fn triple_product(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    a[0] * ((b[1] * c[2]) - (b[2] * c[1]))
        + a[1] * ((b[2] * c[0]) - (b[0] * c[2]))
        + a[2] * ((b[0] * c[1]) - (b[1] * c[0]))
}

/// How far `point` lies along `direction` from `origin`: `(point - origin) · direction` (the
/// distance itself for a unit `direction`).
#[must_use]
#[inline]
pub fn distance_along(point: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> f64 {
    dot(sub(point, origin), direction)
}

/// Squared length, summed x, y, z in that order.
#[must_use]
#[inline]
pub fn length_squared(v: [f64; 3]) -> f64 {
    (v[0] * v[0]) + (v[1] * v[1]) + (v[2] * v[2])
}

/// The largest absolute coordinate.
#[must_use]
#[inline]
pub fn max_dimension(v: [f64; 3]) -> f64 {
    let mut d = if v[0].abs() > v[1].abs() {
        v[0].abs()
    } else {
        v[1].abs()
    };
    if v[2].abs() > d {
        d = v[2].abs();
    }
    d
}

/// The cross product `a × b`.
#[must_use]
#[inline]
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        (a[1] * b[2]) - (a[2] * b[1]),
        (a[2] * b[0]) - (a[0] * b[2]),
        (a[0] * b[1]) - (a[1] * b[0]),
    ]
}

/// `v * d`, component by component.
#[must_use]
#[inline]
pub(crate) fn scaled(v: [f64; 3], d: f64) -> [f64; 3] {
    [v[0] * d, v[1] * d, v[2] * d]
}

/// A squared length within this of zero is no length: [`unit`] refuses it.
pub const EFF_ZERO_SQ: f64 = 1.0e-24;

/// The square root, with every input not above zero giving `0.0`.
#[must_use]
#[inline]
pub fn non_negative_sqrt(x: f64) -> f64 {
    if x <= 0.0 { 0.0 } else { crate::det::sqrt(x) }
}

/// `v` divided by `sqrt(len_sq)`, its squared length; `v` itself when that is already 1 to within
/// [`EFF_ZERO_SQ`].
#[inline]
fn unit_of_nonzero(v: [f64; 3], len_sq: f64) -> [f64; 3] {
    if (len_sq - 1.0).abs() > EFF_ZERO_SQ {
        let len = non_negative_sqrt(len_sq);
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        v
    }
}

/// `v` made unit; `None` for a squared length below [`EFF_ZERO_SQ`].
#[must_use]
pub fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let len_sq = length_squared(v);
    if len_sq < EFF_ZERO_SQ {
        return None;
    }
    Some(unit_of_nonzero(v, len_sq))
}

/// `v`'s length and its unit, however large or small `v` is: it is scaled by its largest
/// coordinate first. `None` for a vector that is zero or not finite.
#[must_use]
pub fn length_and_unit(v: [f64; 3]) -> Option<(f64, [f64; 3])> {
    let finite = v[0].is_finite() && v[1].is_finite() && v[2].is_finite();
    let scale = max_dimension(v);
    if !(finite && scale > 0.0) {
        return None;
    }
    let scaled = [v[0] / scale, v[1] / scale, v[2] / scale];
    let len_sq = length_squared(scaled);
    Some((
        scale * non_negative_sqrt(len_sq),
        unit_of_nonzero(scaled, len_sq),
    ))
}

/// The length, `sqrt` of [`length_squared`] (no scaling: see [`length_and_unit`] for that).
#[must_use]
#[inline]
pub fn length(v: [f64; 3]) -> f64 {
    non_negative_sqrt(length_squared(v))
}
