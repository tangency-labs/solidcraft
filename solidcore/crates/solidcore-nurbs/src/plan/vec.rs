//! The vector measures the evaluator works with, on the plain value vector [`Vec3`]. The kernel's
//! own vector takes the same measures from here (`solidcore::eval::vec`), so both evaluate with
//! one implementation.

use cad_values::Vec3;

/// Below this length a vector has no direction ([`VecExt::normalized`]).
const EPS: f64 = 1e-9;

/// Products, lengths, distances and directions of a [`Vec3`], as the evaluator takes them.
#[allow(clippy::len_without_is_empty)] // a vector's length, not a count
pub trait VecExt: Sized {
    /// The dot product, `x·x' + y·y' + z·z'` summed in that order.
    fn dot(self, o: Self) -> f64;
    /// The cross product ([`cad_geom::vector::cross`]).
    fn cross(self, o: Self) -> Self;
    /// The squared length.
    fn len2(self) -> f64;
    /// The length.
    fn len(self) -> f64;
    /// The distance to `o`.
    fn dist(self, o: Self) -> f64;
    /// The unit vector, `None` when shorter than 1e-9 or not finite.
    fn normalized(self) -> Option<Self>;
}

impl VecExt for Vec3 {
    #[inline]
    fn dot(self, o: Vec3) -> f64 {
        (self.x * o.x) + (self.y * o.y) + (self.z * o.z)
    }
    #[inline]
    fn cross(self, o: Vec3) -> Vec3 {
        let [x, y, z] = cad_geom::vector::cross([self.x, self.y, self.z], [o.x, o.y, o.z]);
        Vec3::new(x, y, z)
    }
    #[inline]
    fn len2(self) -> f64 {
        self.dot(self)
    }
    #[inline]
    fn len(self) -> f64 {
        self.len2().sqrt()
    }
    #[inline]
    fn dist(self, o: Vec3) -> f64 {
        (self - o).len()
    }
    #[inline]
    fn normalized(self) -> Option<Vec3> {
        let l = self.len();
        (l > EPS && l.is_finite()).then(|| self / l)
    }
}
