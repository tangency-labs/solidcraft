//! The vector methods the isolated calls use on [`solidcore_record::Vec3`], with the arithmetic
//! they have always had (`len` is the square root of the dot product, summed x, y, z).

use solidcore_record::Vec3;

/// Smallest length a vector may have and still give a direction.
const DIRECTION_EPS: f64 = 1e-9;

/// Dot, cross, length and direction of a 3D vector.
// `len` is the vector's length, not a count.
#[allow(clippy::len_without_is_empty)]
pub trait Vec3Geom {
    fn dot(self, o: impl Into<Vec3>) -> f64;
    fn cross(self, o: impl Into<Vec3>) -> Vec3;
    fn len(self) -> f64;
    fn len2(self) -> f64;
    fn dist(self, o: Vec3) -> f64;
    /// The unit vector; `None` where the length is not above [`DIRECTION_EPS`] or not finite.
    fn normalized(self) -> Option<Vec3>;
}

impl Vec3Geom for Vec3 {
    fn dot(self, o: impl Into<Vec3>) -> f64 {
        let o = o.into();
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn cross(self, o: impl Into<Vec3>) -> Vec3 {
        let o = o.into();
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    fn len(self) -> f64 {
        self.len2().sqrt()
    }
    fn len2(self) -> f64 {
        self.dot(self)
    }
    fn dist(self, o: Vec3) -> f64 {
        (self - o).len()
    }
    fn normalized(self) -> Option<Vec3> {
        let l = self.len();
        (l > DIRECTION_EPS && l.is_finite()).then(|| self / l)
    }
}
