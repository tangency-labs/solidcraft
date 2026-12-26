//! What a curved feature keeps one distance from ([`Core`]), and the point of it nearest a point.
//!
//! The point of one feature nearest another feature's core is the one that faces that feature.
//! Two features a hair apart are far from each other's cores, so a search between a feature and
//! a core comes to rest in a round or two where one between the features themselves hardly moves.

use crate::UnitVec3;
use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// What a feature keeps one distance from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Core {
    /// A sphere's centre.
    Point(Vec3),
    /// A cylinder's axis, without ends.
    Line {
        /// A point on the line.
        origin: Vec3,
        /// Its direction.
        axis: UnitVec3,
    },
    /// The circle in the middle of a torus's tube.
    Ring {
        /// The circle's centre.
        center: Vec3,
        /// The direction square to its plane.
        axis: UnitVec3,
        /// The circle's radius.
        radius: f64,
    },
    /// A plane parallel to a plane face.
    Plane {
        /// A point on the plane.
        point: Vec3,
        /// Its normal.
        normal: UnitVec3,
    },
}

impl Core {
    /// The point of the core nearest `p`. `None` on a ring's axis, where all its points are as
    /// near.
    #[must_use]
    pub fn nearest(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            Core::Point(c) => Some(c),
            Core::Line { origin, axis } => Some(origin + axis * (p - origin).dot(axis.vec())),
            Core::Ring {
                center,
                axis,
                radius,
            } => {
                let w = p - center;
                UnitVec3::new(w - axis * w.dot(axis.vec())).map(|out| center + out * radius)
            }
            Core::Plane { point, normal } => Some(p - normal * (p - point).dot(normal.vec())),
        }
    }
}

/// Whether the step from `b` to `a` goes the way `gap` does: two features met at `a` and `b` lie
/// the same way round as where they are `gap` apart. `false` where the points meet.
#[must_use]
pub fn same_way_round(a: Vec3, b: Vec3, gap: Vec3) -> bool {
    (a - b).dot(gap) > 0.0
}

/// Whether the unit normals `a` and `b` point the same way: the cosine of the angle between them
/// is at least `least_cos`.
#[must_use]
pub fn normals_agree(a: Vec3, b: Vec3, least_cos: f64) -> bool {
    a.dot(b) >= least_cos
}

/// Whether two directions point against each other, more than a right angle apart.
#[must_use]
pub fn opposed(a: Vec3, b: Vec3) -> bool {
    a.dot(b) < 0.0
}

/// Whether two planes, each a point and its outward normal, are parallel and face straight away
/// from each other, as the two sides of a plate do: `b` lies behind `a`. No ball lies in front of
/// both and touches both.
#[must_use]
pub fn back_to_back(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let xyz = |v: Vec3| [v.x, v.y, v.z];
    let parallel =
        crate::affine::directions_parallel(xyz(a.1), xyz(b.1), crate::affine::PARALLEL_ANGLE);
    parallel && opposed(a.1, b.1) && (b.0 - a.0).dot(a.1) <= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn directions_past_a_right_angle_are_opposed() {
        let x = v(1.0, 0.0, 0.0);
        assert!(opposed(x, v(-1.0, 0.0, 0.0)) && opposed(x, v(-0.1, 5.0, 0.0)));
        assert!(!opposed(x, x) && !opposed(x, v(0.0, 1.0, 0.0)) && !opposed(x, v(0.1, 5.0, 0.0)));
    }

    #[test]
    fn the_sides_of_a_plate_are_back_to_back_and_the_walls_of_a_gap_are_not() {
        let (left, right) = (v(-1.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let at = |x: f64| v(x, 3.0, 7.0);
        // A plate from x = 0 to x = 40: its sides face away from each other.
        assert!(back_to_back((at(0.0), left), (at(40.0), right)));
        assert!(back_to_back((at(40.0), right), (at(0.0), left)));
        // The gap between two plates: the walls at x = 0 and x = 40 face each other.
        assert!(!back_to_back((at(0.0), right), (at(40.0), left)));
        // Facing the same way, and at an angle.
        assert!(!back_to_back((at(0.0), right), (at(40.0), right)));
        assert!(!back_to_back((at(0.0), left), (at(40.0), v(0.6, 0.8, 0.0))));
        // Numbers that are not finite are parallel to nothing.
        assert!(!back_to_back(
            (at(0.0), v(f64::NAN, 0.0, 0.0)),
            (at(40.0), right)
        ));
    }

    #[test]
    fn each_core_gives_its_nearest_point() {
        let z = UnitVec3::Z;
        assert_eq!(
            Core::Point(v(1.0, 2.0, 3.0)).nearest(v(9.0, 9.0, 9.0)),
            Some(v(1.0, 2.0, 3.0))
        );
        let line = Core::Line {
            origin: v(1.0, 2.0, 3.0),
            axis: z,
        };
        assert_eq!(line.nearest(v(4.0, 6.0, 10.0)), Some(v(1.0, 2.0, 10.0)));
        // On the line itself: the point is its own nearest.
        assert_eq!(line.nearest(v(1.0, 2.0, -5.0)), Some(v(1.0, 2.0, -5.0)));
        let plane = Core::Plane {
            point: v(0.0, 0.0, -100.0),
            normal: z,
        };
        assert_eq!(plane.nearest(v(4.0, 6.0, 10.0)), Some(v(4.0, 6.0, -100.0)));
        let ring = Core::Ring {
            center: v(0.0, 0.0, 1.0),
            axis: z,
            radius: 10.0,
        };
        // (3, 4) is 5 from the axis: the ring's point on that side is (6, 8).
        let near = ring.nearest(v(3.0, 4.0, 7.0)).unwrap();
        assert!(near.dist(v(6.0, 8.0, 1.0)) < 1e-12, "{near:?}");
        assert_eq!(ring.nearest(v(0.0, 0.0, 7.0)), None);
    }

    #[test]
    fn the_way_round_turns_where_the_features_cross() {
        let gap = v(0.0, 0.0, 0.5);
        assert!(same_way_round(v(0.0, 0.0, 1.0), v(0.1, 0.0, 0.0), gap));
        assert!(!same_way_round(v(0.0, 0.0, -1.0), v(0.1, 0.0, 0.0), gap));
        assert!(!same_way_round(v(1.0, 1.0, 1.0), v(1.0, 1.0, 1.0), gap));
    }

    #[test]
    fn normals_agree_down_to_the_least_cosine() {
        let x = v(1.0, 0.0, 0.0);
        assert!(normals_agree(x, x, 1.0));
        // (0.6, 0.8, 0) is a unit vector: its cosine with x is 1 * 0.6 = 0.6.
        let turned = v(0.6, 0.8, 0.0);
        assert!(normals_agree(x, turned, 0.5));
        assert!(!normals_agree(x, turned, 0.99));
        // Opposite normals have a cosine of -1.
        assert!(!normals_agree(x, v(-1.0, 0.0, 0.0), 0.99));
    }
}
