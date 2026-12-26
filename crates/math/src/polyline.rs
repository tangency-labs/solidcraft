//! A point against a segment in the plane (main's `cad_geom::polyline`; the points along a
//! polyline by length are the kernel's, `solidcraft_kernel::point_path`).

use solidcraft_values::Vec2;

use crate::vec::Vec2Geom;

/// The distance from `p` to the segment from `a` to `b`.
#[must_use]
pub fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let l2 = ab.len2();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).len()
}

/// 1 when `p` is on the left of the segment from `a` to `b` or in line with it, else -1.
#[must_use]
pub fn segment_side(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    if (b - a).cross(p - a) >= 0.0 { 1.0 } else { -1.0 }
}
