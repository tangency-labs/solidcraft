//! On which side of a line in a plane a point lies.

use cad_values::Vec2;

/// `(b - from) x (c - from)`: above 0 where `c` lies to the left of the way from `from` to `b`.
#[must_use]
pub fn cross2(from: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b.x - from.x) * (c.y - from.y) - (b.y - from.y) * (c.x - from.x)
}
