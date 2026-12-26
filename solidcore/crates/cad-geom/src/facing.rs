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

/// Most times a step is doubled in one round of [`stride`]: from the shortest step that is not
/// yet at rest, `1e-10` of the larger body, to past its whole size.
const STRIDE_DOUBLINGS: usize = 34;

/// The point of a feature nearest `core`, from `start`, a point where rounds between the two
/// still move. `size` is the larger body's, `rounds` the most rounds to take. `project` gives the
/// feature's point nearest a point and the hint for its next call, from the hint of the call
/// before. `None` when no point nearer the core is found.
///
/// A rod lying along the top of a ring leaves it with the fourth power of the way along it, so a
/// round moves the point by the third power of the way still to go, and no number of rounds gets
/// there. Each round here is followed by rounds begun ever further on the same way, twice as far
/// each time, for as long as they come no further from the core than rounding. Of all the points,
/// the one nearest the core is kept.
#[must_use]
pub fn stride<H: Copy>(
    core: &Core,
    start: (Vec3, H),
    size: f64,
    rounds: usize,
    project: impl Fn(Vec3, H) -> Option<(Vec3, H)>,
) -> Option<Vec3> {
    let round = |from: Vec3, hint: H| {
        let (on, hint) = project(core.nearest(from)?, hint)?;
        let off = core.nearest(on)?.dist(on);
        off.is_finite().then_some((on, off, hint))
    };
    let (p, hint) = start;
    // A short step brings less than the rounding of the distance: it is no reason to stop.
    let rounding = 8.0 * f64::EPSILON * size.max(p.len());
    let mut best = (p, core.nearest(p)?.dist(p), hint);
    for _ in 0..rounds {
        let (at, least, near) = best;
        let Some(next) = round(at, near) else { break };
        let step = next.0 - at;
        if step.len() <= 1e-10 * size {
            break;
        }
        let (mut tried, mut ahead) = (next, step);
        for left in (0..STRIDE_DOUBLINGS).rev() {
            if tried.1 > best.1 + rounding {
                break;
            }
            if tried.1 < best.1 {
                best = tried;
            }
            if left == 0 {
                break;
            }
            let Some(further) = round(at + step + ahead, tried.2) else {
                break;
            };
            tried = further;
            ahead = ahead * 2.0;
        }
        if best.1 >= least {
            break;
        }
    }
    let (at, ..) = best;
    (at != p).then_some(at)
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

    #[test]
    fn growing_steps_reach_the_top_of_a_ring_along_a_rod() {
        // A rod of radius 50 whose axis runs along Y, 100 above the ring's middle circle at
        // (300, 0, 0): the rod's point nearest that circle is its underside there, (300, 0, 50).
        let ring = Core::Ring {
            center: v(0.0, 0.0, 0.0),
            axis: UnitVec3::Z,
            radius: 300.0,
        };
        let on_rod = |p: Vec3, calls: u32| {
            let axis = v(300.0, p.y, 100.0);
            UnitVec3::new(p - axis).map(|out| (axis + out * 50.0, calls + 1))
        };
        let start = v(300.0, 45.0, 50.0);
        // Plain rounds are still a tenth of the way off after 32 of them, and more.
        let mut p = start;
        for _ in 0..32 {
            p = on_rod(ring.nearest(p).unwrap(), 0).unwrap().0;
        }
        assert!(p.y > 5.0, "{p:?}");
        let end = stride(&ring, (start, 0), 800.0, 32, on_rod).unwrap();
        assert!(end.dist(v(300.0, 0.0, 50.0)) < 1.0, "{end:?}");
        // The rod is 50 from the circle: the gap to a ring of tube radius 50 is 0.
        let off = ring.nearest(end).unwrap().dist(end);
        assert!((off - 50.0).abs() < 1e-10, "{off}");
        // Already there, or where the feature has no nearest point: nothing nearer is found.
        assert_eq!(
            stride(&ring, (v(300.0, 0.0, 50.0), 0), 800.0, 32, on_rod),
            None
        );
        assert_eq!(stride(&ring, (start, 0), 800.0, 32, |_, _| None), None);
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
