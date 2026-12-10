//! The geometry of a sketch plane ([`Plane`]): made from directions, and mapping points to and
//! from it.

use cad_values::{Plane, Vec2, Vec3};

use crate::aabb2::Aabb2;
use crate::vec_geom::Vec3Geom;

/// The geometry of a sketch plane ([`Plane`]): made from directions, and mapping points to and
/// from it.
// `new` makes a plane, or none from degenerate axes.
#[allow(clippy::new_ret_no_self)]
pub trait PlaneGeom {
    /// Plane through `origin` with the given axes, re-orthonormalised. `None` if degenerate.
    fn new(origin: Vec3, x: Vec3, y: Vec3) -> Option<Plane>;
    /// Plane through `origin` with normal `n` (in-plane axes chosen deterministically).
    fn from_normal(origin: Vec3, n: impl Into<Vec3>) -> Option<Plane>;
    /// The same plane seen from its other side: a half turn about the sketch x axis (y
    /// reversed), or about the y axis (x reversed) when `about_y`. Still right-handed.
    fn flipped(&self, about_y: bool) -> Plane;
    /// The unit normal, `x × y`.
    fn normal(&self) -> Vec3;
    /// The point in space at sketch point `p`.
    fn to_world(&self, p: Vec2) -> Vec3;
    /// The direction in space of sketch direction `d`.
    fn dir_to_world(&self, d: Vec2) -> Vec3;
    /// The sketch point under `p`, projected along the normal.
    fn to_local(&self, p: Vec3) -> Vec2;
    /// Signed distance of `p` above the plane (along the normal).
    fn height(&self, p: Vec3) -> f64;
    /// The plane moved along its normal by `d`.
    fn offset(&self, d: f64) -> Plane;
    /// Intersection of the ray `o + t·dir` with the plane (t may be negative).
    fn intersect_ray(&self, o: Vec3, dir: Vec3) -> Option<Vec3>;
}

impl PlaneGeom for Plane {
    fn new(origin: Vec3, x: Vec3, y: Vec3) -> Option<Plane> {
        crate::sketch::plane_new(origin, x, y)
    }
    fn from_normal(origin: Vec3, n: impl Into<Vec3>) -> Option<Plane> {
        let n = n.into().normalized()?;
        // Horizontal planes keep world X as sketch x; others use the horizontal direction Z × n.
        let cand = if n.dot(Vec3::Z).abs() > 0.9 {
            Vec3::X
        } else {
            Vec3::Z.cross(n)
        };
        let x = (cand - n * cand.dot(n)).normalized()?;
        Plane::new(origin, x, n.cross(x))
    }
    fn flipped(&self, about_y: bool) -> Plane {
        if about_y {
            Plane {
                x: -self.x,
                ..*self
            }
        } else {
            Plane {
                y: -self.y,
                ..*self
            }
        }
    }
    fn normal(&self) -> Vec3 {
        crate::sketch::plane_normal(self)
    }
    fn to_world(&self, p: Vec2) -> Vec3 {
        crate::sketch::plane_to_world(self, p)
    }
    fn dir_to_world(&self, d: Vec2) -> Vec3 {
        crate::sketch::plane_dir_to_world(self, d)
    }
    fn to_local(&self, p: Vec3) -> Vec2 {
        let d = p - self.origin;
        Vec2::new(d.dot(self.x), d.dot(self.y))
    }
    fn height(&self, p: Vec3) -> f64 {
        (p - self.origin).dot(self.normal())
    }
    fn offset(&self, d: f64) -> Plane {
        Plane {
            origin: self.origin + self.normal() * d,
            ..*self
        }
    }
    fn intersect_ray(&self, o: Vec3, dir: Vec3) -> Option<Vec3> {
        let n = self.normal();
        let den = dir.dot(n);
        if den.abs() < 1e-12 {
            return None;
        }
        let t = (self.origin - o).dot(n) / den;
        t.is_finite().then(|| o + dir * t)
    }
}

/// How a moving flat face comes flush on a fixed flat face it faces (Assemble mode's face snap):
/// the moving face's signed height above the fixed face's plane, and the fixed face's unit normal,
/// so the move `-gap` along that normal puts the two in one plane, facing. Each face is its outward
/// normal and points of its outline, which lie in it (the moving one where it is now).
///
/// `None` when the normals are not opposite to within `facing` (the largest `1 + cos` of the angle
/// between them still taken as facing), when the two outlines do not overlap seen along the fixed
/// face's normal, or when either face is degenerate (no outline, a zero or non-finite normal).
pub fn flush_gap(
    moving_normal: Vec3,
    moving: &[Vec3],
    fixed_normal: Vec3,
    fixed: &[Vec3],
    facing: f64,
) -> Option<(f64, Vec3)> {
    let plane = Plane::from_normal(*fixed.first()?, fixed_normal)?;
    let n = plane.normal();
    let own = moving_normal.normalized()?;
    if own.dot(n) > -1.0 + facing {
        return None;
    }
    let shadow = |points: &[Vec3]| {
        let mut area = Aabb2::EMPTY;
        for p in points {
            area.add(plane.to_local(*p));
        }
        area
    };
    if !shadow(moving).meets(&shadow(fixed)) {
        return None;
    }
    let gap = plane.height(*moving.first()?);
    gap.is_finite().then_some((gap, n))
}

#[cfg(test)]
mod flush_tests {
    use super::*;

    /// The square 0..10 × 0..10 at height `z`, by its corners, shifted by `(dx, dy)`.
    fn square(z: f64, dx: f64, dy: f64) -> Vec<Vec3> {
        [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]
            .map(|(x, y)| Vec3::new(x + dx, y + dy, z))
            .to_vec()
    }

    const DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);

    /// A bottom face 1.5 above a top face it overlaps: the gap is 1.5 along the top face's normal.
    #[test]
    fn a_facing_overlapping_face_is_its_height_above_the_plane() {
        let (gap, n) = flush_gap(
            DOWN,
            &square(11.5, 3.0, 0.0),
            Vec3::Z,
            &square(10.0, 0.0, 0.0),
            2e-4,
        )
        .expect("facing");
        assert_eq!((gap, n), (1.5, Vec3::Z));
        // Below the plane the gap is negative: the move goes up.
        assert_eq!(
            flush_gap(
                DOWN,
                &square(9.0, 0.0, 0.0),
                Vec3::Z,
                &square(10.0, 0.0, 0.0),
                2e-4
            )
            .map(|f| f.0),
            Some(-1.0)
        );
    }

    /// Facing the same way, tilted past the tolerance, side by side with no overlap, or with no
    /// outline: no snap.
    #[test]
    fn faces_that_do_not_face_or_overlap_do_not_snap() {
        let top = square(10.0, 0.0, 0.0);
        assert!(flush_gap(Vec3::Z, &square(12.0, 0.0, 0.0), Vec3::Z, &top, 2e-4).is_none());
        let tilted = Vec3::new(0.1, 0.0, -1.0);
        assert!(flush_gap(tilted, &square(12.0, 0.0, 0.0), Vec3::Z, &top, 2e-4).is_none());
        assert!(flush_gap(DOWN, &square(12.0, 20.0, 0.0), Vec3::Z, &top, 2e-4).is_none());
        assert!(flush_gap(DOWN, &[], Vec3::Z, &top, 2e-4).is_none());
        assert!(flush_gap(Vec3::ZERO, &square(12.0, 0.0, 0.0), Vec3::Z, &top, 2e-4).is_none());
    }
}
