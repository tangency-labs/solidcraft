//! The values the frame maths computes with: points and directions in space ([`Vec3`]) and in a
//! plane ([`Vec2`]), a plane's frame ([`Frame`]) and the moves between its coordinates and the
//! world's, a stock path's line or arc ([`Segment`]), the turn of a vector about an axis
//! ([`rodrigues`]), an affine map ([`Transform`]), and the ends of a profile segment.
//!
//! Each formula is the one the crate computed with before it left the kernel (solidcore's vector,
//! frame, profile and path values), written in the same operation order and with the same guards,
//! so every result keeps its bits; [`det`] forwards to `std` as the kernel's does.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

use solidcraft_kernel_api::Seg2;

/// A number this small (squared) is zero (`SM_EFF_ZERO_SQ`).
const EFF_ZERO_SQ: f64 = 1.0e-24;
/// A number this small is zero, relative to another (`SM_EFF_ZERO`).
const EFF_ZERO: f64 = 1.0e-12;

/// `√x`, `0` for every `x` not above zero.
#[must_use]
pub fn sqrt(x: f64) -> f64 {
    if x <= 0.0 { 0.0 } else { x.sqrt() }
}

/// The transcendental functions, each the `std` method of the same name (as the kernel's `det`
/// module calls them), so a call reads the same as it did there.
pub mod det {
    /// `sin x`.
    #[must_use]
    pub fn sin(x: f64) -> f64 {
        x.sin()
    }
    /// `cos x`.
    #[must_use]
    pub fn cos(x: f64) -> f64 {
        x.cos()
    }
    /// `atan2(y, x)`.
    #[must_use]
    pub fn atan2(y: f64, x: f64) -> f64 {
        y.atan2(x)
    }
}

/// A vector of no length has no unit direction ([`Vec3::unitize`]): the kernel's refusal, its
/// routine and reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZeroLength;

impl ZeroLength {
    /// The routine that refused, as the kernel named it.
    pub const OPERATION: &'static str = "geom::vector3d::Vec3::unitize";
    /// Why, as the kernel said it.
    pub const REASON: &'static str = "zero-length vector";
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
    /// `self` made unit: unchanged when its squared length is one to within `EFF_ZERO_SQ`.
    ///
    /// # Errors
    /// [`ZeroLength`] for a squared length under `EFF_ZERO_SQ`.
    pub fn unitize(self) -> Result<Self, ZeroLength> {
        let len_sq = self.length_squared();
        if len_sq < EFF_ZERO_SQ {
            return Err(ZeroLength);
        }
        Ok(if (len_sq - 1.0).abs() > EFF_ZERO_SQ {
            let len = sqrt(len_sq);
            Self::new(self.x / len, self.y / len, self.z / len)
        } else {
            self
        })
    }
}

impl From<[f64; 3]> for Vec3 {
    fn from(a: [f64; 3]) -> Self {
        Self::new(a[0], a[1], a[2])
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

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Self) {
        self.x += o.x;
        self.y += o.y;
        self.z += o.z;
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

/// A point or direction in a plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
}

/// A point in a plane.
pub type Point2 = Vec2;

/// The coordinate an unset point carries.
const UNDEF_DOUBLE: f64 = 1.23456e-61;

impl Vec2 {
    /// The zero vector.
    pub const ZERO: Self = Self::new(0.0, 0.0);
    /// An unset point.
    pub const UNDEF: Self = Self::new(UNDEF_DOUBLE, UNDEF_DOUBLE);

    /// The vector of `x`, `y`.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    /// `self · o`.
    #[must_use]
    pub fn dot(self, o: Self) -> f64 {
        (self.x * o.x) + (self.y * o.y)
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

impl Mul<f64> for Vec2 {
    type Output = Self;
    fn mul(self, d: f64) -> Self {
        Self::new(self.x * d, self.y * d)
    }
}

impl Div<f64> for Vec2 {
    type Output = Self;
    fn div(self, d: f64) -> Self {
        if d.abs() < self.x.abs() * EFF_ZERO || d.abs() < self.y.abs() * EFF_ZERO {
            return self;
        }
        Self::new(self.x / d, self.y / d)
    }
}

/// The point of the interface's plane values.
#[must_use]
pub fn v2(p: solidcraft_kernel_api::Vec2) -> Vec2 {
    Vec2::new(p.x, p.y)
}

/// The interface's plane point of `p`.
#[must_use]
pub fn record_v2(p: Vec2) -> solidcraft_kernel_api::Vec2 {
    solidcraft_kernel_api::Vec2::new(p.x, p.y)
}

/// The point of the interface's space values.
#[must_use]
pub fn v3(p: solidcraft_kernel_api::Vec3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// The interface's space point of `p`.
#[must_use]
pub fn record_v3(p: Vec3) -> solidcraft_kernel_api::Vec3 {
    solidcraft_kernel_api::Vec3::new(p.x, p.y, p.z)
}

/// A plane's frame: its origin and its in-plane axes, as given (unit and square when made so).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// Its origin.
    pub origin: [f64; 3],
    /// Its first axis.
    pub x_axis: [f64; 3],
    /// Its second axis.
    pub y_axis: [f64; 3],
}

impl Frame {
    /// The frame of the interface's plane, as given.
    #[must_use]
    pub fn of(p: &solidcraft_kernel_api::Plane) -> Self {
        Self { origin: p.origin.into(), x_axis: p.x.into(), y_axis: p.y.into() }
    }

    /// The interface's plane of this frame, as given.
    #[must_use]
    pub fn plane(&self) -> solidcraft_kernel_api::Plane {
        solidcraft_kernel_api::Plane { origin: self.origin.into(), x: self.x_axis.into(), y: self.y_axis.into() }
    }
}

/// A frame's origin, axes and normal `x × y`.
#[must_use]
pub fn axes(frame: &Frame) -> (Point3, Vec3, Vec3, Vec3) {
    let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
    (Vec3::from(frame.origin), x, y, x.cross(y))
}

/// The point `(p, level)` of `frame` in the world: `origin + p.x x + p.y y + level n`.
#[must_use]
pub fn to_world(frame: &Frame, p: Point2, level: f64) -> Point3 {
    let (o, x, y, n) = axes(frame);
    o + x * p.x + y * p.y + n * level
}

/// `q` in `frame`'s coordinates: `((q - o).x, (q - o).y)`.
#[must_use]
pub fn to_local(frame: &Frame, q: Point3) -> Point2 {
    let (o, x, y, _) = axes(frame);
    let d = q - o;
    Vec2::new(d.dot(x), d.dot(y))
}

/// `point` moved along `plane_norm` onto the plane through `plane_pnt` square to it.
#[must_use]
pub fn point_project_to_plane(point: Point3, plane_pnt: Point3, plane_norm: Vec3) -> Point3 {
    let k = ((point.x - plane_pnt.x) * plane_norm.x + (point.y - plane_pnt.y) * plane_norm.y + (point.z - plane_pnt.z) * plane_norm.z)
        / plane_norm.dot(plane_norm);
    point - k * plane_norm
}

/// `v` turned by `angle` right-handed about the unit `axis` (Rodrigues' formula).
#[must_use]
pub fn rodrigues(v: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    v * det::cos(angle) + axis.cross(v) * det::sin(angle) + axis * (axis.dot(v) * (1.0 - det::cos(angle)))
}

/// One piece of a stock path, from its start point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    /// A line from `start` to `end`.
    Line {
        /// Its start.
        start: Point3,
        /// Its end.
        end: Point3,
    },
    /// An arc from `start`, turning `angle` (radians, positive) right-handed about the `axis`
    /// through `centre`.
    Arc {
        /// Its start.
        start: Point3,
        /// A point of the axis.
        centre: Point3,
        /// The axis.
        axis: Vec3,
        /// The turn.
        angle: f64,
    },
}

/// An affine map in the row-vector convention: rows 0-2 the images of x, y and z, row 3 the
/// translation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// The 4×4 matrix, `m[row][col]`.
    pub m: [[f64; 4]; 4],
}

impl Transform {
    /// The map that changes nothing.
    pub const IDENTITY: Self = Self { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] };

    fn row(&self, i: usize) -> Vec3 {
        let r = self.m[i];
        Vec3::new(r[0], r[1], r[2])
    }

    /// `p` under the map.
    #[must_use]
    pub fn transform_point(&self, p: Point3) -> Point3 {
        let (tx, ty, tz, td) = (self.row(0), self.row(1), self.row(2), self.row(3));
        Vec3::new(
            td.x + p.x * tx.x + p.y * ty.x + p.z * tz.x,
            td.y + p.x * tx.y + p.y * ty.y + p.z * tz.y,
            td.z + p.x * tx.z + p.y * ty.z + p.z * tz.z,
        )
    }

    /// `v` under the map's linear part.
    #[must_use]
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        let (tx, ty, tz) = (self.row(0), self.row(1), self.row(2));
        Vec3::new(v.x * tx.x + v.y * ty.x + v.z * tz.x, v.x * tx.y + v.y * ty.y + v.z * tz.y, v.x * tx.z + v.y * ty.z + v.z * tz.z)
    }
}

/// The unit vector at `angle`.
fn polar(angle: f64) -> Vec2 {
    Vec2::new(det::cos(angle), det::sin(angle))
}

/// Where `s` starts.
#[must_use]
pub fn seg_start(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { a, .. } | Seg2::Conic { a, .. } => v2(a),
        Seg2::Arc { center, radius, start, .. } => v2(center) + polar(start) * radius,
        Seg2::Cubic { p0, .. } => v2(p0),
        Seg2::Bezier { p, .. } => v2(p[0]),
    }
}

/// Where `s` ends.
#[must_use]
pub fn seg_end(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { b, .. } | Seg2::Conic { b, .. } => v2(b),
        Seg2::Arc { center, radius, start, sweep } => v2(center) + polar(start + sweep) * radius,
        Seg2::Cubic { p3, .. } => v2(p3),
        Seg2::Bezier { n, p } => p.get(usize::from(n)).copied().map_or(Vec2::UNDEF, v2),
    }
}

/// `s` run the other way.
#[must_use]
pub fn seg_reversed(s: &Seg2) -> Seg2 {
    match *s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: p3, p1: p2, p2: p1, p3: p0 },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: b, apex, b: a, w },
        Seg2::Bezier { n, mut p } => {
            if let Some(used) = p.get_mut(..=usize::from(n)) {
                used.reverse();
            }
            Seg2::Bezier { n, p }
        }
    }
}

/// `lp` run the other way.
#[must_use]
pub fn loop_reversed(lp: &solidcraft_kernel_api::Loop2) -> solidcraft_kernel_api::Loop2 {
    solidcraft_kernel_api::Loop2 { segs: lp.segs.iter().rev().map(seg_reversed).collect() }
}
