//! Vector arithmetic on three outward-rounded component intervals.

use super::Ivl;

/// An enclosure of the three components of a vector.
pub type Box3 = [Ivl; 3];

/// Enclose a point or vector given by its three exact coordinates.
#[inline]
#[must_use]
pub fn boxed(coordinates: [f64; 3]) -> Box3 {
    coordinates.map(Ivl::from)
}

/// Enclose the componentwise sum.
#[inline]
#[must_use]
pub fn add([x, y, z]: Box3, [u, v, w]: Box3) -> Box3 {
    [x + u, y + v, z + w]
}

/// Enclose the componentwise difference.
#[inline]
#[must_use]
pub fn subtract([x, y, z]: Box3, [u, v, w]: Box3) -> Box3 {
    [x - u, y - v, z - w]
}

/// Enclose the product with a scalar.
#[inline]
#[must_use]
pub fn scale(vector: Box3, scalar: Ivl) -> Box3 {
    vector.map(|component| component * scalar)
}

/// Enclose the dot product of two vectors.
#[inline]
#[must_use]
pub fn dot([x, y, z]: Box3, [u, v, w]: Box3) -> Ivl {
    x * u + y * v + z * w
}

/// Enclose the cross product of two vectors.
#[inline]
#[must_use]
pub fn cross([x, y, z]: Box3, [u, v, w]: Box3) -> Box3 {
    [y * w - z * v, z * u - x * w, x * v - y * u]
}

/// Enclose the squared length. Each component is squared over its own interval.
#[inline]
#[must_use]
pub fn norm_squared(vector: Box3) -> Ivl {
    let [x, y, z] = vector.map(Ivl::square);
    let sum = x + y + z;
    Ivl::new(sum.lo.max(0.0), sum.hi)
}

/// Enclose the length.
#[inline]
#[must_use]
pub fn norm(vector: Box3) -> Ivl {
    norm_squared(vector).sqrt()
}
