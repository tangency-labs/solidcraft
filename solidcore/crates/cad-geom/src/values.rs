//! The value types placement maths answers with, shared by kernels and the applications on them:
//! a unit vector ([`UnitVec3`]) and an axis-aligned box ([`Aabb3`]) over `cad-values`' points.
//! They moved here unchanged from the application's maths and geometry crates, which re-export
//! them under their own paths, so a kernel's interface can name them without naming either.
//! Their arithmetic is the one those crates ran, operation for operation (`len` is the square
//! root of the summed squares, `normalized` divides by it above `EPS`), so values are
//! bit-identical.

use std::ops::{Add, Deref, Mul, Neg, Sub};

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

/// The smallest length a vector made unit may have: the application's maths' `EPS`.
const EPS: f64 = 1e-9;

/// `v`'s length: the square root of its summed squares, as the application's `Vec3Geom::len`.
fn len(v: Vec3) -> f64 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

/// `v` scaled to length 1 when its length is above [`EPS`] and finite, as the application's
/// `Vec3Geom::normalized`.
fn normalized(v: Vec3) -> Option<Vec3> {
    let l = len(v);
    (l > EPS && l.is_finite()).then(|| v / l)
}

/// The smaller of each coordinate.
fn min(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

/// The larger of each coordinate.
fn max(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}

/// A unit vector: length 1 up to rounding. Made only from a vector with a length
/// ([`UnitVec3::new`]), so a function taking one need not normalise it or handle a zero vector
/// again. It reads as the [`Vec3`] it holds (`d.dot(v)`, `*d`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(into = "Vec3", try_from = "Vec3")]
pub struct UnitVec3(Vec3);

impl UnitVec3 {
    /// The x axis.
    pub const X: UnitVec3 = UnitVec3(Vec3::X);
    /// The y axis.
    pub const Y: UnitVec3 = UnitVec3(Vec3::Y);
    /// The z axis.
    pub const Z: UnitVec3 = UnitVec3(Vec3::Z);

    /// `v` scaled to length 1; `None` when it has no length (or is not finite).
    pub fn new(v: Vec3) -> Option<UnitVec3> {
        normalized(v).map(UnitVec3)
    }
    /// `v` as it is when its length is 1 within a few roundings (a unit vector another kernel
    /// gave, kept bit for bit), else `v` scaled to length 1 ([`UnitVec3::new`]); `None` when it
    /// has no length (or is not finite).
    pub fn from_unit(v: Vec3) -> Option<UnitVec3> {
        let finite = v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if finite && (v.x * v.x + v.y * v.y + v.z * v.z - 1.0).abs() <= 8.0 * f64::EPSILON {
            Some(UnitVec3(v))
        } else {
            UnitVec3::new(v)
        }
    }

    /// The vector it holds.
    pub fn vec(self) -> Vec3 {
        self.0
    }
}

impl Deref for UnitVec3 {
    type Target = Vec3;
    fn deref(&self) -> &Vec3 {
        &self.0
    }
}

impl From<UnitVec3> for Vec3 {
    fn from(d: UnitVec3) -> Vec3 {
        d.0
    }
}

impl TryFrom<Vec3> for UnitVec3 {
    type Error = &'static str;
    fn try_from(v: Vec3) -> Result<UnitVec3, Self::Error> {
        UnitVec3::new(v).ok_or("a unit vector needs a finite vector with a length")
    }
}

impl From<&UnitVec3> for Vec3 {
    fn from(d: &UnitVec3) -> Vec3 {
        d.0
    }
}

impl Neg for UnitVec3 {
    type Output = UnitVec3;
    fn neg(self) -> UnitVec3 {
        UnitVec3(-self.0)
    }
}

/// `+` and `-` with a [`Vec3`] or another unit vector, giving a [`Vec3`].
macro_rules! sum_ops {
    ($($l:ty, $r:ty);*) => {$(
        impl Add<$r> for $l {
            type Output = Vec3;
            fn add(self, o: $r) -> Vec3 {
                Vec3::from(self) + Vec3::from(o)
            }
        }
        impl Sub<$r> for $l {
            type Output = Vec3;
            fn sub(self, o: $r) -> Vec3 {
                Vec3::from(self) - Vec3::from(o)
            }
        }
    )*};
}
sum_ops!(UnitVec3, Vec3; Vec3, UnitVec3; UnitVec3, UnitVec3);

impl Mul<f64> for UnitVec3 {
    type Output = Vec3;
    fn mul(self, s: f64) -> Vec3 {
        self.0 * s
    }
}

/// Axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb3 {
    /// The least corner.
    pub min: Vec3,
    /// The greatest corner.
    pub max: Vec3,
}

impl Default for Aabb3 {
    fn default() -> Self {
        Aabb3::EMPTY
    }
}

impl Aabb3 {
    /// Can points of either box reach farther than `tol` inside the other?
    /// If one interval contains the other, retain the pair. Otherwise the
    /// width of their overlap bounds the depth through the facing ends.
    #[must_use]
    pub fn may_penetrate(&self, other: &Self, tol: f64) -> bool {
        let shallow = |lo_a: f64, hi_a: f64, lo_b: f64, hi_b: f64| {
            lo_a <= lo_b && hi_a <= hi_b && crate::interval::round_up(hi_a - lo_b) <= tol
        };
        ![
            (self.min.x, self.max.x, other.min.x, other.max.x),
            (self.min.y, self.max.y, other.min.y, other.max.y),
            (self.min.z, self.max.z, other.min.z, other.max.z),
        ]
        .into_iter()
        .any(|(a0, a1, b0, b1)| shallow(a0, a1, b0, b1) || shallow(b0, b1, a0, a1))
    }

    /// The box of no points: every coordinate's least above its greatest.
    pub const EMPTY: Aabb3 = Aabb3 {
        min: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    /// Whether it holds no point.
    pub fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y && self.min.z <= self.max.z)
    }
    /// Grows it to hold `p`, a finite point (one that is not finite is skipped).
    pub fn add(&mut self, p: Vec3) {
        if p.is_finite() {
            self.min = min(self.min, p);
            self.max = max(self.max, p);
        }
    }
    /// The box holding the images under `f` of its eight corners: for an affine `f` (a move, a
    /// turn, a mirror), the box of the image of every point of this box. Empty for an empty box.
    #[must_use]
    pub fn image_bounds(&self, mut f: impl FnMut(Vec3) -> Vec3) -> Aabb3 {
        let mut out = Aabb3::EMPTY;
        if self.is_empty() {
            return out;
        }
        let (lo, hi) = (self.min, self.max);
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    out.add(f(Vec3::new(x, y, z)));
                }
            }
        }
        out
    }
    /// The box holding both.
    #[must_use]
    pub fn union(&self, o: &Aabb3) -> Aabb3 {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Aabb3 {
            min: min(self.min, o.min),
            max: max(self.max, o.max),
        }
    }
    /// Its centre; the origin for an empty box.
    pub fn center(&self) -> Vec3 {
        if self.is_empty() {
            Vec3::ZERO
        } else {
            (self.min + self.max) * 0.5
        }
    }
    /// Its extent along each axis; zero for an empty box.
    pub fn size(&self) -> Vec3 {
        if self.is_empty() {
            Vec3::ZERO
        } else {
            self.max - self.min
        }
    }
    /// The point at the given fractions of the way from the least to the greatest corner.
    #[must_use]
    pub fn point_at_fractions(&self, fractions: Vec3) -> Vec3 {
        let lerp = |low: f64, high: f64, fraction: f64| {
            if low.is_sign_negative() == high.is_sign_negative() {
                low + (high - low) * fraction
            } else {
                // The difference between opposite-sign corners can overflow even inside the box.
                (1.0 - fraction) * low + fraction * high
            }
        };
        Vec3::new(
            lerp(self.min.x, self.max.x, fractions.x),
            lerp(self.min.y, self.max.y, fractions.y),
            lerp(self.min.z, self.max.z, fractions.z),
        )
    }
    /// The length of its diagonal.
    pub fn diagonal(&self) -> f64 {
        len(self.size())
    }
    /// How far its farthest corner lies from `p`: no point of the box is farther from `p`.
    #[must_use]
    pub fn farthest_from(&self, p: Vec3) -> f64 {
        len(Vec3::new(
            (self.min.x - p.x).abs().max((self.max.x - p.x).abs()),
            (self.min.y - p.y).abs().max((self.max.y - p.y).abs()),
            (self.min.z - p.z).abs().max((self.max.z - p.z).abs()),
        ))
    }
    /// What it holds: the product of its extents, zero for an empty box.
    #[must_use]
    pub fn volume(&self) -> f64 {
        let d = self.size();
        d.x * d.y * d.z
    }
    /// The sum of the lengths of its two corner vectors, scaled before measuring.
    #[must_use]
    pub fn scaled_corner_lengths(&self, scale: f64) -> f64 {
        let length = |corner: Vec3| {
            let p = corner * scale;
            crate::det::hypot(crate::det::hypot(p.x, p.y), p.z)
        };
        length(self.min) + length(self.max)
    }

    /// Which side of a plane holds this box, given its least and greatest signed heights.
    /// Positive is the normal's side. A crossing or an uncertain side gives `None`.
    /// The ordinary half-space cut counts contact within a billionth of the box scale
    /// as lying on the plane. A caller skipping construction must instead supply the
    /// fitting and model tolerances and clear all three margins strictly.
    #[must_use]
    pub fn half_space_side(&self, [lo, hi]: [f64; 2], clearance: Option<[f64; 2]>) -> Option<bool> {
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return None;
        }
        let size = self.diagonal();
        let tol = 1e-9 * (1.0 + size);
        let (above, below) = if let Some([fit, model]) = clearance {
            if ![size, fit, model]
                .into_iter()
                .all(|v| v.is_finite() && v > 0.0)
            {
                return None;
            }
            let margin = tol.max(fit).max(model);
            (lo > margin, hi < -margin)
        } else {
            (lo >= -tol, hi <= tol)
        };
        match (above, below) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    /// Whether a box that [`Aabb3::half_space_side`], without a clearance, takes to lie on one
    /// side of a plane still reaches past it by a slab: `heights` are its eight corners' signed
    /// heights over the plane, corner `k` at the greatest x where bit 0 of `k` is set, y where
    /// bit 1 is and z where bit 2 is, and all four corners of one side of the box lie past the
    /// plane by more than `contact`, the distance at which two faces touch. The billionth of the
    /// box scale is more than that from a size of `1e9 * contact` up. A plane that tilts by
    /// rounding, so that it passes one edge of the side and not the other, or a corner and its
    /// three neighbours, leaves a wedge that thins out to nothing: no slab. A height that is
    /// not finite tells nothing: no slab either.
    #[must_use]
    pub fn half_space_leaves_slab(&self, heights: [f64; 8], contact: f64) -> bool {
        if !contact.is_finite() || contact <= 0.0 || !heights.iter().all(|h| h.is_finite()) {
            return false;
        }
        let ends = heights
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], h| {
                [lo.min(*h), hi.max(*h)]
            });
        let past = |other: f64| {
            [1, 2, 4].into_iter().any(|bit| {
                [0, bit].into_iter().any(|end| {
                    heights
                        .iter()
                        .enumerate()
                        .filter(|(k, _)| k & bit == end)
                        .all(|(_, h)| h * other > contact)
                })
            })
        };
        match self.half_space_side(ends, None) {
            Some(true) => past(-1.0),
            Some(false) => past(1.0),
            None => false,
        }
    }

    /// The box grown by `by` on every side; an empty box stays empty.
    #[must_use]
    pub fn inflated(&self, by: f64) -> Aabb3 {
        if self.is_empty() {
            return *self;
        }
        let d = Vec3::new(by, by, by);
        Aabb3 {
            min: self.min - d,
            max: self.max + d,
        }
    }

    /// Grow every bound outward, including rounding of the expansion.
    #[must_use]
    pub fn inflated_outward(&self, by: f64) -> Aabb3 {
        if self.is_empty() || by == 0.0 {
            return *self;
        }
        let grown = self.inflated(by);
        let [x0, y0, z0]: [f64; 3] = grown.min.into();
        let [x1, y1, z1]: [f64; 3] = grown.max.into();
        let down = crate::interval::next_down;
        let up = crate::interval::next_up;
        Aabb3 {
            min: Vec3::new(down(x0), down(y0), down(z0)),
            max: Vec3::new(up(x1), up(y1), up(z1)),
        }
    }
    /// Whether `p` lies in the box, its sides included (never in an empty box, never for NaN).
    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x
            && p.y >= self.min.y
            && p.z >= self.min.z
            && p.x <= self.max.x
            && p.y <= self.max.y
            && p.z <= self.max.z
    }
    /// How far `p` lies from the box: 0 in it or on its sides, infinite from an empty box. Not
    /// meaningful for a point or box that is not finite.
    ///
    /// ```
    /// use cad_geom::Aabb3;
    /// use cad_values::Vec3;
    /// let b = Aabb3 { min: Vec3::ZERO, max: Vec3::new(1.0, 1.0, 1.0) };
    /// assert_eq!(b.distance_to(Vec3::new(0.5, 0.5, 1.0)), 0.0);
    /// assert_eq!(b.distance_to(Vec3::new(4.0, 5.0, 0.5)), 5.0);
    /// assert_eq!(Aabb3::EMPTY.distance_to(Vec3::ZERO), f64::INFINITY);
    /// ```
    pub fn distance_to(&self, p: Vec3) -> f64 {
        len(max(max(self.min - p, p - self.max), Vec3::ZERO))
    }
    /// The distance between the two boxes' nearest points: 0 when they meet.
    ///
    /// ```
    /// use cad_geom::Aabb3;
    /// use cad_values::Vec3;
    /// let a = Aabb3 { min: Vec3::ZERO, max: Vec3::new(1.0, 1.0, 1.0) };
    /// let b = Aabb3 { min: Vec3::new(4.0, 5.0, 0.5), max: Vec3::new(6.0, 6.0, 2.0) };
    /// assert_eq!(a.distance_to_box(&b), 5.0);
    /// assert_eq!(a.distance_to_box(&a), 0.0);
    /// ```
    pub fn distance_to_box(&self, o: &Aabb3) -> f64 {
        len(max(max(self.min - o.max, o.min - self.max), Vec3::ZERO))
    }
    /// The box both hold: empty when they do not meet.
    #[must_use]
    pub fn intersection(&self, o: &Aabb3) -> Aabb3 {
        Aabb3 {
            min: max(self.min, o.min),
            max: min(self.max, o.max),
        }
    }
    /// Whether the two boxes share a point (never when either is empty).
    pub fn meets(&self, o: &Aabb3) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
            && self.min.z <= o.max.z
            && o.min.z <= self.max.z
    }
}

/// The box around the finite points (non-finite ones are skipped, as [`Aabb3::add`] does).
impl FromIterator<Vec3> for Aabb3 {
    fn from_iter<I: IntoIterator<Item = Vec3>>(points: I) -> Aabb3 {
        let mut b = Aabb3::EMPTY;
        b.extend(points);
        b
    }
}

impl Extend<Vec3> for Aabb3 {
    fn extend<I: IntoIterator<Item = Vec3>>(&mut self, points: I) {
        for p in points {
            self.add(p);
        }
    }
}

#[cfg(test)]
mod image_bounds_tests {
    use super::{Aabb3, Vec3, len};

    #[test]
    fn fractions_of_a_box_whose_span_overflows_stay_finite() {
        let b = Aabb3 {
            min: Vec3::new(-1e308, -6.0, 4.0),
            max: Vec3::new(1e308, -2.0, 12.0),
        };
        assert_eq!(
            b.point_at_fractions(Vec3::new(0.5, 0.25, 0.75)),
            Vec3::new(0.0, -5.0, 10.0)
        );
        // The small y and z terms cannot change the rounded length of either scaled corner.
        assert_eq!(
            b.scaled_corner_lengths(64. * f64::EPSILON),
            128. * f64::EPSILON * 1e308
        );
    }

    #[test]
    fn half_space_clearance_preserves_contact_and_requires_every_margin() {
        // A 3 by 4 box has diagonal 5, so the size margin is 6e-9.
        let b = Aabb3 {
            min: Vec3::ZERO,
            max: Vec3::new(3.0, 4.0, 0.0),
        };
        let small = Some([1e-10, 1e-10]);
        assert_eq!(b.half_space_side([-3.0, 0.0], None), Some(false));
        assert_eq!(b.half_space_side([0.0, 3.0], None), Some(true));
        assert_eq!(b.half_space_side([-1.0, 1.0], None), None);
        assert_eq!(b.half_space_side([-3.0, 0.0], small), None);
        assert_eq!(b.half_space_side([-3.0, -5e-9], small), None);
        assert_eq!(b.half_space_side([-3.0, -7e-9], small), Some(false));
        assert_eq!(b.half_space_side([7e-9, 3.0], small), Some(true));
        for margins in [[0.1, 0.2], [0.2, 0.1]] {
            assert_eq!(b.half_space_side([-3.0, -0.2], Some(margins)), None);
            assert_eq!(b.half_space_side([-3.0, -0.3], Some(margins)), Some(false));
        }
        for bad in [0.0, -1.0, f64::INFINITY, f64::NAN] {
            assert_eq!(b.half_space_side([-3.0, -1.0], Some([bad, 0.1])), None);
            assert_eq!(b.half_space_side([-3.0, -1.0], Some([0.1, bad])), None);
        }
        assert_eq!(b.half_space_side([-1.0, -3.0], small), None);
        assert_eq!(b.half_space_side([f64::NAN, -1.0], small), None);
        assert_eq!(Aabb3::EMPTY.half_space_side([-3.0, -1.0], small), None);
    }

    /// A 60 m block with its top 2e-5 past a plane, under a billionth of its 76 m diagonal: a
    /// slab where the whole top is past it by more than the contact distance, on either side of
    /// the plane, and not where the plane runs out through the top or lies nearer than that.
    #[test]
    fn a_whole_side_past_a_plane_is_a_slab_and_a_wedge_is_not() {
        let d = Vec3::new(6e4, 4e4, 2.5e4);
        let b = Aabb3 {
            min: Vec3::ZERO,
            max: d,
        };
        // the bottom's four corners, then the top's, `low` and `high` past at the two ends
        let top = |low: f64, high: f64| [-d.z, -d.z, -d.z, -d.z, low, low, high, high];
        for (heights, slab) in [
            (top(2e-5, 2e-5), true),
            (top(1.01e-5, 7.6e-5), true),
            // a wedge, and a slab no thicker than the contact distance
            (top(0.0, 7e-5), false),
            (top(0.9e-5, 7e-5), false),
            (top(1e-5, 1e-5), false),
            (top(-3.0, -3.0), false),
        ] {
            assert_eq!(b.half_space_leaves_slab(heights, 1e-5), slab, "{heights:?}");
            let turned = heights.map(|h| -h);
            assert_eq!(b.half_space_leaves_slab(turned, 1e-5), slab, "{turned:?}");
        }
        // thicker than the billionth, the cut is made anyway
        assert!(!b.half_space_leaves_slab(top(8e-5, 8e-5), 1e-5));
        for bad in [0.0, -1.0, f64::INFINITY, f64::NAN] {
            assert!(!b.half_space_leaves_slab(top(2e-5, 2e-5), bad));
        }
        // one unknown height is enough, on the side past the plane or on the other
        for (corner, unknown) in [(0, f64::NAN), (7, f64::NAN), (0, f64::NEG_INFINITY)] {
            let mut heights = top(2e-5, 2e-5);
            heights[corner] = unknown;
            assert!(!b.half_space_leaves_slab(heights, 1e-5), "{heights:?}");
        }
    }

    /// A 60 x 40 m plate 5e-5 thick, a plane past one corner of its bottom by 6.5e-5 and leaning
    /// up to that corner: four of its corners lie below the plane by more than the contact
    /// distance, the bottom corner, the one above it and the two beside it, and the bottom's
    /// fourth lies above it. No side is past the plane whole, so what is past it is a wedge.
    #[test]
    fn a_corner_and_its_three_neighbours_past_a_plane_are_a_wedge() {
        let d = Vec3::new(6e4, 4e4, 5e-5);
        let b = Aabb3 {
            min: Vec3::ZERO,
            max: d,
        };
        // the plane rises by 5e-5 along each side
        let heights: [f64; 8] = std::array::from_fn(|k| {
            let up = |bit: usize| if k & bit == 0 { 0.0 } else { 5e-5 };
            up(1) + up(2) + up(4) - 6.5e-5
        });
        assert_eq!(heights.iter().filter(|h| **h < -1e-5).count(), 4);
        assert!(!b.half_space_leaves_slab(heights, 1e-5));
        assert!(!b.half_space_leaves_slab(heights.map(|h| -h), 1e-5));
    }

    /// 2 x 3 x 4 away from the origin holds 24; a flat box and an empty one hold nothing.
    #[test]
    fn a_box_holds_the_product_of_its_sides() {
        let min = Vec3::new(-1.0, 5.0, -7.0);
        let boxed = |d: Vec3| Aabb3 { min, max: min + d };
        assert_eq!(boxed(Vec3::new(2.0, 3.0, 4.0)).volume(), 24.0);
        assert_eq!(boxed(Vec3::new(2.0, 3.0, 0.0)).volume(), 0.0);
        assert_eq!(Aabb3::EMPTY.volume(), 0.0);
    }

    /// A unit box turned a quarter turn about z and moved by (10, 0, 0): its image's box is
    /// [9, 10] x [0, 1] x [0, 1], from the corners alone. An empty box stays empty.
    #[test]
    fn the_image_of_a_box_is_the_box_of_its_corners_images() {
        let mut b = Aabb3::EMPTY;
        b.add(Vec3::new(0.0, 0.0, 0.0));
        b.add(Vec3::new(1.0, 1.0, 1.0));
        let turned = b.image_bounds(|p| Vec3::new(10.0 - p.y, p.x, p.z));
        assert_eq!(turned.min, Vec3::new(9.0, 0.0, 0.0));
        assert_eq!(turned.max, Vec3::new(10.0, 1.0, 1.0));
        assert!(Aabb3::EMPTY.image_bounds(|p| p).is_empty());
    }

    /// From a point inside, outside and on a box, its farthest corner is as far as the largest of
    /// the eight distances to its corners.
    #[test]
    fn the_farthest_corner_of_a_box_is_the_farthest_of_its_eight() {
        let mut b = Aabb3::EMPTY;
        b.add(Vec3::new(-1.0, 2.0, 0.5));
        b.add(Vec3::new(4.0, 3.0, 6.0));
        for p in [
            Vec3::new(0.0, 2.5, 1.0),
            Vec3::new(10.0, -7.0, 3.0),
            Vec3::new(4.0, 3.0, 6.0),
            Vec3::new(-20.0, 2.0, 40.0),
        ] {
            let mut most = 0.0_f64;
            for x in [b.min.x, b.max.x] {
                for y in [b.min.y, b.max.y] {
                    for z in [b.min.z, b.max.z] {
                        most = most.max(len(Vec3::new(x, y, z) - p));
                    }
                }
            }
            assert_eq!(b.farthest_from(p), most);
        }
    }
}
