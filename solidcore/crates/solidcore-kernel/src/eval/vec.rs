//! The vector measures the evaluator works with, on [`Vec3`]: the plan evaluator's
//! (`solidcore_nurbs::plan::vec`), so the kernel's vector and the plain value vector measure
//! with one implementation.

use crate::math::Vec3;
use solidcore_nurbs::plan::vec::VecExt as Plain;

/// Lengths, distances and directions of a [`Vec3`], as the evaluator takes them.
#[allow(clippy::len_without_is_empty)] // a vector's length, not a count
pub trait VecExt: Sized {
    /// The squared length.
    fn len2(self) -> f64;
    /// The length.
    fn len(self) -> f64;
    /// The distance to `o`.
    fn dist(self, o: Self) -> f64;
    /// The unit vector, `None` when shorter than 1e-9 or not finite.
    fn normalized(self) -> Option<Self>;
    /// Every coordinate is finite.
    #[allow(clippy::wrong_self_convention)] // a copy type, as `f64::is_finite`
    fn is_finite(self) -> bool;
}

impl VecExt for Vec3 {
    #[inline]
    fn len2(self) -> f64 {
        cad_values::Vec3::from(self).len2()
    }
    #[inline]
    fn len(self) -> f64 {
        cad_values::Vec3::from(self).len()
    }
    #[inline]
    fn dist(self, o: Vec3) -> f64 {
        cad_values::Vec3::from(self).dist(o.into())
    }
    #[inline]
    fn normalized(self) -> Option<Vec3> {
        cad_values::Vec3::from(self).normalized().map(Vec3::from)
    }
    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// `[x, y, z]` as a [`Vec3`].
#[must_use]
pub fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// A point and two derivatives from the plan evaluator (`solidcore_nurbs::plan`, on the plain
/// value vector) as the kernel's vectors, field by field.
#[must_use]
pub fn from_plain3(
    (a, b, c): (cad_values::Vec3, cad_values::Vec3, cad_values::Vec3),
) -> (Vec3, Vec3, Vec3) {
    (a.into(), b.into(), c.into())
}
