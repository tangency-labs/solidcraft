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

/// A flat face's outline from its exact edges: its outward normal, the points of its outline
/// (corners, middles of straight edges), and its round edges as circles (the centre and a point
/// on the rim). A disc or a ring has no points, only circles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlatOutline {
    /// The face's outward normal.
    pub normal: Vec3,
    /// Its corners and the middles of its straight edges.
    pub points: Vec<Vec3>,
    /// Its round edges: each circle's centre and a point on its rim.
    pub circles: Vec<(Vec3, Vec3)>,
}

impl FlatOutline {
    /// The face's plane, through one of its outline's points or circle centres.
    pub fn plane(&self) -> Option<Plane> {
        let on = self
            .points
            .first()
            .copied()
            .or_else(|| self.circles.first().map(|c| c.0))?;
        Plane::from_normal(on, self.normal)
    }

    /// The box the outline covers in `plane`'s coordinates, seen along its normal: its points, and
    /// each circle as far as its radius reaches along the plane's two axes. Empty with no outline.
    pub fn shadow(&self, plane: &Plane) -> Aabb2 {
        let mut area = Aabb2::EMPTY;
        for p in &self.points {
            area.add(plane.to_local(*p));
        }
        for (centre, rim) in &self.circles {
            let (c, r) = (plane.to_local(*centre), rim.dist(*centre));
            area.add(Vec2::new(c.x - r, c.y - r));
            area.add(Vec2::new(c.x + r, c.y + r));
        }
        area
    }

    /// The centre of the box the outline covers in its own plane: a rectangle's centre, a disc's
    /// or a ring's centre. `None` with no outline or a degenerate normal.
    pub fn centre(&self) -> Option<Vec3> {
        let plane = self.plane()?;
        let area = self.shadow(&plane);
        (!area.is_empty())
            .then(|| plane.to_world(area.center()))
            .filter(|c| c.is_finite())
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;

    /// A rectangle's centre is its middle, a disc's its centre, a ring's (two circles) its centre,
    /// whatever point of the outline the plane goes through.
    #[test]
    fn an_outlines_centre_is_the_middle_of_what_it_covers() {
        let rect = FlatOutline {
            normal: Vec3::Z,
            points: vec![
                Vec3::new(2.0, 1.0, 5.0),
                Vec3::new(12.0, 1.0, 5.0),
                Vec3::new(12.0, 7.0, 5.0),
                Vec3::new(2.0, 7.0, 5.0),
            ],
            circles: Vec::new(),
        };
        assert_eq!(rect.centre(), Some(Vec3::new(7.0, 4.0, 5.0)));
        let ring = FlatOutline {
            normal: Vec3::new(0.0, 0.0, -1.0),
            points: Vec::new(),
            circles: vec![
                (Vec3::new(3.0, 4.0, 2.0), Vec3::new(3.0, 1.0, 2.0)),
                (Vec3::new(3.0, 4.0, 2.0), Vec3::new(8.0, 4.0, 2.0)),
            ],
        };
        assert_eq!(ring.centre(), Some(Vec3::new(3.0, 4.0, 2.0)));
        let shadow = ring.shadow(&ring.plane().expect("plane"));
        assert_eq!(
            shadow.size(),
            Vec2::new(10.0, 10.0),
            "the outer circle's reach"
        );
        assert_eq!(FlatOutline::default().centre(), None);
    }
}
