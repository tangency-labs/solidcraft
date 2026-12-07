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
