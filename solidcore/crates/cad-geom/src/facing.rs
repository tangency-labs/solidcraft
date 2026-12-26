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

/// How far (mm) from the origin a design may place anything.
const FARTHEST: f64 = 1e9;

/// Whether two planes, each a point and its outward normal, surely face straight away from each
/// other, as the two sides of a plate do: each lies behind the other as far out as a design goes,
/// so no ball in front of both touches both.
///
/// Planes that lean towards each other cross somewhere, and past that line each lies in front of
/// the other. So this is `true` only where the crossing is out of any design's reach, and `false`
/// where the numbers leave it open. The answer is the same whichever plane comes first and
/// whichever of its points stands for it.
#[must_use]
pub fn back_to_back(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let (Some(normal_a), Some(normal_b)) = (UnitVec3::new(a.1), UnitVec3::new(b.1)) else {
        return false;
    };
    let (normal_a, normal_b) = (normal_a.vec(), normal_b.vec());
    let size = a.0.len() + b.0.len();
    // How far a point of one plane can come forward of where that plane's own point lies, seen
    // from the other, and the rounding of the two depths.
    let lean = normal_a.cross(normal_b).len() * (FARTHEST + size);
    let open = lean + 8.0 * f64::EPSILON * size;
    let depth_of_b = (a.0 - b.0).dot(normal_a);
    let depth_of_a = (b.0 - a.0).dot(normal_b);
    opposed(normal_a, normal_b) && depth_of_a > open && depth_of_b > open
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
        // Two walls in one plane leave no depth to tell by.
        assert!(!back_to_back((at(40.0), left), (at(40.0), right)));
        // Numbers that are not finite, and a normal of no length, settle nothing.
        for bad in [
            v(f64::NAN, 0.0, 0.0),
            v(f64::INFINITY, 0.0, 0.0),
            v(0.0, 0.0, 0.0),
        ] {
            assert!(!back_to_back((at(0.0), bad), (at(40.0), right)));
            assert!(!back_to_back((at(40.0), right), (at(0.0), bad)));
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!back_to_back((at(bad), left), (at(40.0), right)));
            assert!(!back_to_back((at(0.0), left), (at(bad), right)));
        }
    }

    /// `back_to_back` both ways round, and with either plane given by other points of it.
    fn every_way(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> Vec<bool> {
        let shifted = |(at, normal): (Vec3, Vec3)| {
            let u = normal.any_perp();
            let w = normal.cross(u);
            [
                v(0.0, 0.0, 0.0),
                u * 500.0,
                u * -500.0,
                w * 2000.0,
                w * -2000.0,
            ]
            .map(|along| (at + along, normal))
        };
        let pairs = shifted(a)
            .into_iter()
            .flat_map(|a| shifted(b).map(|b| [back_to_back(a, b), back_to_back(b, a)]));
        pairs.flatten().collect()
    }

    /// Two walls that lean a hundredth of a degree or less: far enough along, either lies in front
    /// of the other, so nothing is settled, whichever is given first and by whichever point.
    #[test]
    fn walls_that_lean_are_never_back_to_back() {
        let right = v(1.0, 0.0, 0.0);
        for lean in [1e-4, 1e-6_f64] {
            let (sin, cos) = (crate::det::sin(lean), crate::det::cos(lean));
            for (x, y) in [(0.001, 20.0), (-0.001, 20.0), (-40.0, 0.0), (40.0, 0.0)] {
                let leaning = (v(x, y, 0.0), v(-cos, sin, 0.0));
                let answers = every_way((v(0.0, 0.0, 0.0), right), leaning);
                assert!(!answers.contains(&true), "{lean} {x} {y}: {answers:?}");
            }
        }
    }

    /// A plate stays back to back however it is turned and whichever points its sides are given
    /// by; the gap as wide as the plate never is.
    #[test]
    fn a_turned_plate_is_back_to_back_from_every_point_of_its_sides() {
        for angle in [0.0, 0.3, 1.0, 2.5_f64] {
            let (sin, cos) = (crate::det::sin(angle), crate::det::cos(angle));
            let normal = v(cos * 0.6, sin * 0.6, 0.8);
            let (near, far) = (v(12.3, -45.6, 78.9), v(12.3, -45.6, 78.9) + normal * 3.0);
            // The other side's normal is worked out from its own plane: opposite up to rounding.
            let u = normal.any_perp();
            let back = normal.cross(u).cross(u).normalized().unwrap();
            let plate = every_way((far, normal), (near, back));
            assert!(!plate.contains(&false), "{angle}: {plate:?}");
            let gap = every_way((near, normal), (far, back));
            assert!(!gap.contains(&true), "{angle}: {gap:?}");
        }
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
