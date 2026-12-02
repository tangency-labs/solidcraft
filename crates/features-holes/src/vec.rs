//! The vector arithmetic the hole maths computes with: points and directions in the plane
//! ([`Vec2`]) and in space ([`Vec3`]), with their sums, products, lengths, distances, unit
//! directions and the test of two directions for parallel.
//!
//! Each formula is the one the crate computed with before it left the kernel (solidcore's vector
//! types and the evaluator's vector measures), written in the same operation order and with the
//! same guards, so every result keeps its bits.

use std::f64::consts::PI;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// A number this small (squared) is zero (`SM_EFF_ZERO_SQ`).
pub(crate) const EFF_ZERO_SQ: f64 = 1.0e-24;
/// A number this small is zero, relative to another (`SM_EFF_ZERO`).
const EFF_ZERO: f64 = 1.0e-12;
/// A length this small has no direction ([`Vec3::normalized`]).
const UNIT_EPS: f64 = 1e-9;

/// `√x`, `0` for every `x` not above zero.
fn sqrt(x: f64) -> f64 {
    if x <= 0.0 { 0.0 } else { x.sqrt() }
}

/// `acos x`, `0` from `1` up and `π` from `-1` down.
fn acos(x: f64) -> f64 {
    if x >= 1.0 {
        return 0.0;
    }
    if x <= -1.0 {
        return PI;
    }
    x.acos()
}

/// `asin x`, `±π/2` past `±1`.
fn asin(x: f64) -> f64 {
    if x >= 1.0 {
        return PI / 2.0;
    }
    if x <= -1.0 {
        return -PI / 2.0;
    }
    x.asin()
}

/// A point or direction in space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
    /// z.
    pub z: f64,
}

/// A point in space.
pub type Point3 = Vec3;

impl Vec3 {
    /// The zero vector.
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    /// The x axis.
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    /// The y axis.
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    /// The z axis.
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    /// The vector of `x`, `y`, `z`.
    #[must_use]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    /// The vector of `a`.
    #[must_use]
    pub const fn from_array(a: [f64; 3]) -> Self {
        Self::new(a[0], a[1], a[2])
    }
    /// Its coordinates.
    #[must_use]
    pub const fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    /// `self · o`.
    #[must_use]
    pub fn dot(self, o: Self) -> f64 {
        (self.x * o.x) + (self.y * o.y) + (self.z * o.z)
    }
    /// `self × o`.
    #[must_use]
    pub fn cross(self, o: Self) -> Self {
        Self::new((self.y * o.z) - (self.z * o.y), (self.z * o.x) - (self.x * o.z), (self.x * o.y) - (self.y * o.x))
    }
    /// `|self|²`.
    #[must_use]
    pub fn length_squared(self) -> f64 {
        (self.x * self.x) + (self.y * self.y) + (self.z * self.z)
    }
    /// `|self|`.
    #[must_use]
    pub fn length(self) -> f64 {
        sqrt(self.length_squared())
    }
    /// `|self - o|`.
    #[must_use]
    pub fn distance(self, o: Self) -> f64 {
        sqrt((self.x - o.x) * (self.x - o.x) + (self.y - o.y) * (self.y - o.y) + (self.z - o.z) * (self.z - o.z))
    }
    /// `|self|²` as the dot product with itself.
    #[must_use]
    pub fn len2(self) -> f64 {
        self.dot(self)
    }
    /// `|self|`, from [`Vec3::len2`].
    #[must_use]
    pub fn len(self) -> f64 {
        self.len2().sqrt()
    }
    /// `|self - o|`, from [`Vec3::len`].
    #[must_use]
    pub fn dist(self, o: Self) -> f64 {
        (self - o).len()
    }
    /// `self` scaled to length one; `None` for a length of `1e-9` or less, or not finite.
    #[must_use]
    pub fn normalized(self) -> Option<Self> {
        let l = self.len();
        (l > UNIT_EPS && l.is_finite()).then(|| self / l)
    }
    /// Whether every coordinate is finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
    /// The angle between `self` and `o` (radians), `None` when either has zero length.
    fn angle_between(self, o: Self) -> Option<f64> {
        let v1_len_sq = self.length_squared();
        let v2_len_sq = o.length_squared();
        if v1_len_sq.abs() <= EFF_ZERO_SQ || v2_len_sq.abs() <= EFF_ZERO_SQ {
            return None;
        }
        let dot_prep = self.dot(o);
        let dot_sign = if dot_prep < 0.0 { -1.0 } else { 1.0 };
        let dot_squared = (dot_prep * dot_prep) / v1_len_sq / v2_len_sq;
        let dot = dot_sign * sqrt(dot_squared);
        if dot_squared < 0.81 {
            Some(acos(dot))
        } else {
            let crs = self.cross(o);
            let crs_norm = crs.length_squared();
            let mag = sqrt(crs_norm / v1_len_sq / v2_len_sq);
            Some(if dot < 0.0 { PI - asin(mag) } else { asin(mag) })
        }
    }
    /// Whether `self` and `o` are parallel within `ang_tol_deg` degrees either way, and, when
    /// neither has zero length, whether they point more than a right angle apart.
    #[must_use]
    pub fn parallel_sense(self, o: Self, ang_tol_deg: f64) -> (bool, Option<bool>) {
        let mut parallel = false;
        let mut anti = None;
        if self.length_squared() > EFF_ZERO_SQ && o.length_squared() > EFF_ZERO_SQ {
            let mut ang = self.angle_between(o).unwrap_or(0.0);
            if ang > PI / 2.0 {
                ang = PI - ang;
                anti = Some(true);
            } else {
                anti = Some(false);
            }
            if ang < ang_tol_deg * (PI / 180.0) {
                parallel = true;
            }
        }
        (parallel, anti)
    }
    /// `(self - origin) · direction`: how far `self` lies from `origin` along `direction`.
    #[must_use]
    pub fn distance_along(self, origin: Self, direction: Self) -> f64 {
        (self - origin).dot(direction)
    }
    /// The point moved along the unit `plane_normal` onto the plane through `plane_point`.
    #[must_use]
    pub fn project_point_to_plane(self, plane_point: Point3, plane_normal: Self) -> Point3 {
        let diff = self - plane_point;
        self - plane_normal * diff.dot(plane_normal)
    }
    /// The largest absolute coordinate.
    fn max_dimension(self) -> f64 {
        let mut d = if self.x.abs() > self.y.abs() { self.x.abs() } else { self.y.abs() };
        if self.z.abs() > d {
            d = self.z.abs();
        }
        d
    }
    /// `self` divided by its length, given its squared length `len_sq`; unchanged when that is
    /// one to within `EFF_ZERO_SQ`.
    fn unitize_nonzero(self, len_sq: f64) -> Self {
        if (len_sq - 1.0).abs() > EFF_ZERO_SQ {
            let len = sqrt(len_sq);
            Self::new(self.x / len, self.y / len, self.z / len)
        } else {
            self
        }
    }
    /// `self` made unit, or the z axis for a vector of no length.
    #[must_use]
    pub fn unitize_or_z(self) -> Self {
        let len_sq = self.length_squared();
        if len_sq < EFF_ZERO_SQ { Self::Z } else { self.unitize_nonzero(len_sq) }
    }
    /// The length and the unit direction of a vector of any finite length, taken after dividing
    /// by its largest coordinate; `None` for a coordinate that is not finite or the zero vector.
    #[must_use]
    pub fn length_and_unit(self) -> Option<(f64, Self)> {
        let finite = self.x.is_finite() && self.y.is_finite() && self.z.is_finite();
        let scale = self.max_dimension();
        if !(finite && scale > 0.0) {
            return None;
        }
        let scaled = self / scale;
        let len_sq = scaled.length_squared();
        Some((scale * sqrt(len_sq), scaled.unitize_nonzero(len_sq)))
    }
    /// Whether `self` and `o` are parallel within `ang_tol_deg` degrees either way.
    #[must_use]
    pub fn is_parallel_to(self, o: Self, ang_tol_deg: f64) -> bool {
        self.parallel_sense(o, ang_tol_deg).0
    }
}

impl From<[f64; 3]> for Vec3 {
    fn from(a: [f64; 3]) -> Self {
        Self::from_array(a)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, d: f64) -> Self {
        Self::new(self.x * d, self.y * d, self.z * d)
    }
}

impl Mul<Vec3> for f64 {
    type Output = Vec3;
    fn mul(self, v: Vec3) -> Vec3 {
        Vec3::new(v.x * self, v.y * self, v.z * self)
    }
}

impl Div<f64> for Vec3 {
    type Output = Self;
    fn div(self, d: f64) -> Self {
        Self::new(self.x / d, self.y / d, self.z / d)
    }
}

/// A point or direction in the plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
}

impl Vec2 {
    /// The vector of `x`, `y`.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    /// The vector of `a`.
    #[must_use]
    pub const fn from_array(a: [f64; 2]) -> Self {
        Self::new(a[0], a[1])
    }
    /// `self · o`.
    #[must_use]
    pub fn dot(self, o: Self) -> f64 {
        (self.x * o.x) + (self.y * o.y)
    }
    /// `|self|²`.
    #[must_use]
    pub fn length_squared(self) -> f64 {
        (self.x * self.x) + (self.y * self.y)
    }
    /// `|self|`.
    #[must_use]
    pub fn length(self) -> f64 {
        sqrt((self.x * self.x) + (self.y * self.y))
    }
    /// `|self - o|`.
    #[must_use]
    pub fn distance(self, o: Self) -> f64 {
        (self - o).length()
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

impl Mul<f64> for Vec2 {
    type Output = Self;
    fn mul(self, d: f64) -> Self {
        Self::new(self.x * d, self.y * d)
    }
}

impl Div<f64> for Vec2 {
    type Output = Self;
    fn div(self, d: f64) -> Self {
        if d.abs() < self.x.abs() * EFF_ZERO {
            return self;
        }
        if d.abs() < self.y.abs() * EFF_ZERO {
            return self;
        }
        Self::new(self.x / d, self.y / d)
    }
}

/// How far `test_point` is from the line through `line_pnt` along `line_vec`, and the line's
/// parameter of its nearest point (`0` for a line of no length).
#[must_use]
pub fn line_point_distance(line_pnt: Point3, line_vec: Vec3, test_point: Point3) -> (f64, f64) {
    let line_vec_length_squared = line_vec.length_squared();
    let param = if line_vec_length_squared < EFF_ZERO_SQ { 0.0 } else { (test_point - line_pnt).dot(line_vec) / line_vec_length_squared };
    let pnt = line_pnt + param * line_vec;
    let distance = pnt.distance(test_point);
    (distance, param)
}

/// The transcendental functions, each the `std` method of the same name (as the kernel's `det`
/// module calls them), so a call reads the same as it did there.
pub(crate) mod det {
    /// `sin x`.
    pub(crate) fn sin(x: f64) -> f64 {
        x.sin()
    }
    /// `cos x`.
    pub(crate) fn cos(x: f64) -> f64 {
        x.cos()
    }
    /// `(sin x, cos x)`.
    pub(crate) fn sin_cos(x: f64) -> (f64, f64) {
        x.sin_cos()
    }
    /// `tan x`.
    pub(crate) fn tan(x: f64) -> f64 {
        x.tan()
    }
    /// `asin x`.
    pub(crate) fn asin(x: f64) -> f64 {
        x.asin()
    }
    /// `acos x`.
    pub(crate) fn acos(x: f64) -> f64 {
        x.acos()
    }
    /// `atan2(y, x)`.
    pub(crate) fn atan2(y: f64, x: f64) -> f64 {
        y.atan2(x)
    }
    /// `√(x² + y²)` without overflow.
    pub(crate) fn hypot(x: f64, y: f64) -> f64 {
        x.hypot(y)
    }
}
