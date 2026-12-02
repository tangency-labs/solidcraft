//! The vector arithmetic the paper maths needs on the kernel interface's plain [`Vec2`] and
//! [`Vec3`]: lengths, dot and cross products, distances and distances along a direction.
//!
//! Each formula is written in the operation order the crate computed with before it left the
//! kernel (solidcore's vector types), so every result keeps its bits. `crates/geom`'s
//! `Vec2Geom::len` takes `hypot`, which can round differently in the last place, so the crate
//! keeps its own.

use solidcraft_kernel_api::{Vec2, Vec3};

/// The vector arithmetic of a paper or model point.
pub(crate) trait PaperVec: Copy + std::ops::Sub<Output = Self> {
    /// The vector from its coordinates.
    fn from_array(a: Self::Array) -> Self;
    /// Its coordinates.
    fn to_array(self) -> Self::Array;
    /// The coordinates as an array.
    type Array;
    /// `self · o`.
    fn dot(self, o: Self) -> f64;
    /// `|self|²`.
    fn length_squared(self) -> f64 {
        self.dot(self)
    }
    /// `|self|`.
    fn length(self) -> f64 {
        self.length_squared().sqrt()
    }
    /// `|self - o|`.
    fn distance(self, o: Self) -> f64 {
        (self - o).length()
    }
    /// How far `self` lies from `origin` along `direction`: `(self - origin) · direction`.
    fn distance_along(self, origin: Self, direction: Self) -> f64 {
        (self - origin).dot(direction)
    }
}

impl PaperVec for Vec2 {
    type Array = [f64; 2];
    fn from_array(a: [f64; 2]) -> Self {
        Vec2::new(a[0], a[1])
    }
    fn to_array(self) -> [f64; 2] {
        [self.x, self.y]
    }
    fn dot(self, o: Self) -> f64 {
        (self.x * o.x) + (self.y * o.y)
    }
}

impl PaperVec for Vec3 {
    type Array = [f64; 3];
    fn from_array(a: [f64; 3]) -> Self {
        Vec3::new(a[0], a[1], a[2])
    }
    fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    fn dot(self, o: Self) -> f64 {
        (self.x * o.x) + (self.y * o.y) + (self.z * o.z)
    }
}

/// `a × b`.
pub(crate) fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new((a.y * b.z) - (a.z * b.y), (a.z * b.x) - (a.x * b.z), (a.x * b.y) - (a.y * b.x))
}
