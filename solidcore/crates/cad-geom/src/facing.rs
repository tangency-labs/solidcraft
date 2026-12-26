//! What a curved feature keeps one distance from ([`Core`]), and the point of it nearest a point;
//! and the balls a turned one is the outside of ([`Spine`]).
//!
//! The point of one feature nearest another feature's core is the one that faces that feature.
//! Two features a hair apart are far from each other's cores, so a search between a feature and
//! a core comes to rest in a round or two where one between the features themselves hardly moves.

use crate::UnitVec3;
use cad_values::Vec3;

use crate::det::DetMath as _;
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

/// The centres of the balls that a turned surface is the outside of, with their radii: along the
/// axis of a cylinder or a cone, or round the circle in the middle of a torus's tube.
///
/// What reaches into none of the balls is as far from the surface as from the ball it comes
/// nearest: the least, along the spine, of its distance from the centre less the radius. So the
/// distance is a function of one parameter, also from a cone, which has no [`Core`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spine {
    /// Straight from the first end to the second, the radius growing evenly.
    Axis {
        /// The first and the last ball's centre.
        ends: [Vec3; 2],
        /// Their radii.
        balls: [f64; 2],
    },
    /// Round a circle, each ball of one radius.
    Ring {
        /// The circle's centre.
        center: Vec3,
        /// The direction square to its plane.
        axis: UnitVec3,
        /// The circle's radius.
        radius: f64,
        /// The balls' radius.
        ball: f64,
    },
}

impl Spine {
    /// That of the part of a cylinder between two heights along `axis` from `origin`.
    #[must_use]
    pub fn of_cylinder(origin: Vec3, axis: UnitVec3, radius: f64, heights: [f64; 2]) -> Spine {
        Spine::Axis {
            ends: heights.map(|h| origin + axis * h),
            balls: [radius; 2],
        }
    }

    /// That of the part of a cone between two heights along `axis`, which points into it, from its
    /// apex. The ball touching the cone all round its circle at height `h` is centred
    /// `h / cos² half_angle` up, where the circle's normals meet.
    #[must_use]
    pub fn of_cone(apex: Vec3, axis: UnitVec3, half_angle: f64, heights: [f64; 2]) -> Spine {
        let (s, c) = half_angle.det_sin_cos();
        let up = heights.map(|h| h.max(0.0) / (c * c));
        Spine::Axis {
            ends: up.map(|h| apex + axis * h),
            balls: up.map(|h| h * s),
        }
    }

    /// The parameters it runs over: 0 to 1, or once round.
    #[must_use]
    pub fn range(&self) -> [f64; 2] {
        match self {
            Spine::Axis { .. } => [0.0, 1.0],
            Spine::Ring { .. } => [0.0, std::f64::consts::TAU],
        }
    }

    /// The ball at parameter `t`: its centre and its radius.
    #[must_use]
    pub fn ball(&self, t: f64) -> Option<(Vec3, f64)> {
        match *self {
            Spine::Axis {
                ends: [a, b],
                balls: [ra, rb],
            } => Some((a + (b - a) * t, ra + (rb - ra) * t)),
            Spine::Ring {
                center,
                axis,
                radius,
                ball,
            } => {
                // Square to the axis as given, however near an axis of the coordinates it is.
                let x = axis.vec().any_perp();
                let y = axis.vec().cross(x);
                let (s, c) = t.det_sin_cos();
                Some((center + (x * c + y * s) * radius, ball))
            }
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

    /// A torus's tube of radius 2 round a ring of radius 10 about (0, 0, 1), square to a 2-3-6
    /// direction: every ball is 10 from the centre and square to the axis, and half a turn on lies
    /// across the centre.
    #[test]
    fn a_rings_balls_go_round_at_its_radius() {
        let center = v(0.0, 0.0, 1.0);
        let axis = UnitVec3::new(v(2.0, 3.0, 6.0)).unwrap();
        let ring = Spine::Ring {
            center,
            axis,
            radius: 10.0,
            ball: 2.0,
        };
        assert_eq!(ring.range(), [0.0, std::f64::consts::TAU]);
        for turn in [0.0, 0.7, 2.0, 4.5] {
            let (p, ball) = ring.ball(turn).unwrap();
            assert_eq!(ball, 2.0);
            assert!((p.dist(center) - 10.0).abs() < 1e-12, "{turn}: {p:?}");
            assert!((p - center).dot(axis.vec()).abs() < 1e-12, "{turn}: {p:?}");
            let (across, _) = ring.ball(turn + std::f64::consts::PI).unwrap();
            assert!(((p + across) * 0.5).dist(center) < 1e-12, "{turn}: {p:?}");
        }
    }

    /// A ring of radius 1000 whose axis leans by about 1e-6 from -Z, each way: a ball that went
    /// round -Z itself would be up to 1000 * 1e-6 = 1e-3 out of the ring's plane. All of them are
    /// in it, a quarter turn is square to the start, and they go round the axis the right way.
    #[test]
    fn a_rings_balls_stay_in_its_plane_when_its_axis_is_nearly_minus_z() {
        let center = v(5.0, -7.0, 2.0);
        for lean in [(1e-6, 0.0), (0.0, 1e-6), (-6e-7, 8e-7), (0.0, 0.0)] {
            let axis = UnitVec3::new(v(lean.0, lean.1, -1.0)).unwrap();
            let ring = Spine::Ring {
                center,
                axis,
                radius: 1000.0,
                ball: 2.0,
            };
            let out = |turn: f64| ring.ball(turn).unwrap().0 - center;
            for turn in [0.0, 0.7, 2.0, 4.5] {
                let p = out(turn);
                assert!(p.dot(axis.vec()).abs() < 1e-9, "{lean:?}, {turn}: {p:?}");
                assert!((p.len() - 1000.0).abs() < 1e-9, "{lean:?}, {turn}: {p:?}");
            }
            let quarter = out(0.0).cross(out(std::f64::consts::FRAC_PI_2)) * 1e-6;
            assert!(quarter.dist(axis.vec()) < 1e-12, "{lean:?}: {quarter:?}");
        }
    }

    /// A cone 3 wide for each 4 up, its lines 3-4-5: at height 16 its circle has radius 12. The
    /// line square to the cone there meets the axis at height 25, as (12, 9) is square to (3, -4)
    /// turned up, and is √(12² + 9²) = 15 long. At height 8 it is half of that. A cylinder's balls
    /// have its own radius.
    #[test]
    fn an_axis_has_the_balls_that_touch_the_surface_all_round() {
        let near = |a: (Vec3, f64), b: (Vec3, f64)| {
            assert!(a.0.dist(b.0) < 1e-12 && (a.1 - b.1).abs() < 1e-12, "{a:?}");
        };
        let axis = UnitVec3::new(v(0.0, 0.0, 1.0)).unwrap();
        let half_angle = 0.75_f64.det_atan2(1.0);
        let cone = Spine::of_cone(v(0.0, 0.0, 1.0), axis, half_angle, [8.0, 16.0]);
        assert_eq!(cone.range(), [0.0, 1.0]);
        near(cone.ball(0.0).unwrap(), (v(0.0, 0.0, 13.5), 7.5));
        near(cone.ball(1.0).unwrap(), (v(0.0, 0.0, 26.0), 15.0));
        near(cone.ball(0.5).unwrap(), (v(0.0, 0.0, 19.75), 11.25));
        let cylinder = Spine::of_cylinder(v(1.0, 0.0, 0.0), axis, 3.0, [-2.0, 6.0]);
        near(cylinder.ball(0.25).unwrap(), (v(1.0, 0.0, 0.0), 3.0));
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
