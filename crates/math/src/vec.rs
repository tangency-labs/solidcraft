//! The geometry of vectors and points ([`Vec2`], [`Vec3`], plain data in the record): dot and
//! cross products, lengths, distances, directions and interpolation.
use cad_values::{Vec2, Vec3};

use crate::UnitVec3;

/// The geometry of a 2D vector or point.
// `len` is the vector's length, not a count.
#[allow(clippy::len_without_is_empty)]
pub trait Vec2Geom {
    fn dot(self, o: Vec2) -> f64;
    /// z component of the 3D cross product.
    fn cross(self, o: Vec2) -> f64;
    fn len(self) -> f64;
    fn len2(self) -> f64;
    fn dist(self, o: Vec2) -> f64;
    fn normalized(self) -> Option<Vec2>;
    /// Rotated +90°.
    fn perp(self) -> Vec2;
    fn angle(self) -> f64;
    fn from_angle(a: f64) -> Vec2;
    fn lerp(self, o: Vec2, t: f64) -> Vec2;
    /// The length as the square root of the summed squares, `sqrt(x² + y²)`. [`Vec2Geom::len`]
    /// is `hypot`, which can differ from this in the last bit: code written with this form
    /// keeps it, so its results do not move.
    fn length(self) -> f64;
    /// The distance to `o`, as [`Vec2Geom::length`] of the difference.
    fn distance(self, o: Vec2) -> f64;
    /// The unit vector by [`Vec2Geom::length`]: `None` where the squared length is below
    /// [`UNIT_ZERO_SQ`], the vector itself where its squared length is within that of 1.
    fn unitized(self) -> Option<Vec2>;
}

impl Vec2Geom for Vec2 {
    fn dot(self, o: Vec2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    fn cross(self, o: Vec2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    fn len2(self) -> f64 {
        self.dot(self)
    }
    fn dist(self, o: Vec2) -> f64 {
        (self - o).len()
    }
    fn normalized(self) -> Option<Vec2> {
        let l = self.len();
        (l > crate::EPS && l.is_finite()).then(|| self / l)
    }
    fn perp(self) -> Vec2 {
        Vec2::new(-self.y, self.x)
    }
    fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }
    fn from_angle(a: f64) -> Vec2 {
        Vec2::new(a.cos(), a.sin())
    }
    fn lerp(self, o: Vec2, t: f64) -> Vec2 {
        self + (o - self) * t
    }
    fn length(self) -> f64 {
        ((self.x * self.x) + (self.y * self.y)).sqrt()
    }
    fn distance(self, o: Vec2) -> f64 {
        (self - o).length()
    }
    fn unitized(self) -> Option<Vec2> {
        let len_sq = (self.x * self.x) + (self.y * self.y);
        if len_sq < UNIT_ZERO_SQ {
            return None;
        }
        if (len_sq - 1.0).abs() > UNIT_ZERO_SQ {
            let len = len_sq.sqrt();
            return Some(Vec2::new(self.x / len, self.y / len));
        }
        Some(self)
    }
}

/// The squared length below which a vector has no direction for [`Vec2Geom::unitized`] and
/// [`Vec3Geom::unitized`], and how far from 1 a squared length may be and still be a unit's.
pub const UNIT_ZERO_SQ: f64 = 1.0e-24;

/// The geometry of a 3D vector or point.
// `len` is the vector's length, not a count.
#[allow(clippy::len_without_is_empty)]
pub trait Vec3Geom {
    /// Takes a [`Vec3`] or a [`UnitVec3`](crate::UnitVec3).
    fn dot(self, o: impl Into<Vec3>) -> f64;
    /// Takes a [`Vec3`] or a [`UnitVec3`](crate::UnitVec3).
    fn cross(self, o: impl Into<Vec3>) -> Vec3;
    fn len(self) -> f64;
    fn len2(self) -> f64;
    fn dist(self, o: Vec3) -> f64;
    fn normalized(self) -> Option<Vec3>;
    fn lerp(self, o: Vec3, t: f64) -> Vec3;
    fn min(self, o: Vec3) -> Vec3;
    fn max(self, o: Vec3) -> Vec3;
    /// Any unit vector perpendicular to `self` (which should be non-zero).
    fn any_perp(self) -> Vec3;
    /// Distance from this point to the segment `a`–`b`.
    fn dist_to_segment(self, a: Vec3, b: Vec3) -> f64;
    /// This vector scaled to length 1 ([`UnitVec3::new`]).
    fn unit(self) -> Option<UnitVec3>;
    /// The length, [`Vec3Geom::len`] under the name code ported from a kernel wrote it with.
    fn length(self) -> f64;
    /// The distance to `o`, as the square root of the squared distance.
    fn distance(self, o: Vec3) -> f64;
    /// The unit vector: `None` where the squared length is below [`UNIT_ZERO_SQ`], the vector
    /// itself where its squared length is within that of 1.
    fn unitized(self) -> Option<Vec3>;
}

impl Vec3Geom for Vec3 {
    fn dot(self, o: impl Into<Vec3>) -> f64 {
        let o = o.into();
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn cross(self, o: impl Into<Vec3>) -> Vec3 {
        let o = o.into();
        Vec3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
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
        (l > crate::EPS && l.is_finite()).then(|| self / l)
    }
    fn lerp(self, o: Vec3, t: f64) -> Vec3 {
        self + (o - self) * t
    }
    fn min(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    fn max(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    fn any_perp(self) -> Vec3 {
        let a = if self.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        self.cross(a).normalized().unwrap_or(Vec3::Z)
    }
    fn dist_to_segment(self, a: Vec3, b: Vec3) -> f64 {
        let ab = b - a;
        let l2 = ab.len2();
        let t = if l2 > 0.0 { ((self - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
        self.dist(a + ab * t)
    }
    fn unit(self) -> Option<UnitVec3> {
        UnitVec3::new(self)
    }
    fn length(self) -> f64 {
        ((self.x * self.x) + (self.y * self.y) + (self.z * self.z)).sqrt()
    }
    fn distance(self, o: Vec3) -> f64 {
        let d = self - o;
        ((d.x * d.x) + (d.y * d.y) + (d.z * d.z)).sqrt()
    }
    fn unitized(self) -> Option<Vec3> {
        let len_sq = (self.x * self.x) + (self.y * self.y) + (self.z * self.z);
        if len_sq < UNIT_ZERO_SQ {
            return None;
        }
        if (len_sq - 1.0).abs() > UNIT_ZERO_SQ {
            let len = len_sq.sqrt();
            return Some(Vec3::new(self.x / len, self.y / len, self.z / len));
        }
        Some(self)
    }
}
