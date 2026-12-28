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

/// Whether the unit direction `d` falls behind a plane with the unit normal `normal`: the sine of
/// its angle below the plane is over `least_sin`.
#[must_use]
pub fn falls_behind(d: Vec3, normal: Vec3, least_sin: f64) -> bool {
    d.dot(normal) < -least_sin
}

/// The angle between `a` and `b` in radians, 0 to pi: the arctangent of the sine over the cosine,
/// exact for tiny angles.
#[must_use]
pub fn radians_apart(a: Vec3, b: Vec3) -> f64 {
    crate::det::atan2(a.cross(b).len(), a.dot(b))
}

/// The angle between `a` and `b` in degrees, 0 to 180, by the arc cosine of their units. `None`
/// for one of no length.
#[must_use]
pub fn degrees_apart(a: Vec3, b: Vec3) -> Option<f64> {
    let cos = a.normalized()?.dot(b.normalized()?);
    Some(crate::det::acos(cos.clamp(-1.0, 1.0)).to_degrees())
}

/// The direction from an edge into a face, square to both the edge and the face's `normal`. The
/// face lies left of its boundary seen from the side `normal` points to; the boundary runs the
/// way of `along`, any length but zero, or against it where not `forward`. `None` for an `along`
/// of no length.
#[must_use]
pub fn into_face(normal: Vec3, along: Vec3, forward: bool) -> Option<Vec3> {
    let along = along.normalized()?;
    Some(normal.cross(if forward { along } else { along * -1.0 }))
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
    fn a_square_edge_turns_a_quarter_and_falls_behind() {
        let (x, y, z) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        assert_eq!(radians_apart(x, z), std::f64::consts::FRAC_PI_2);
        assert_eq!(radians_apart(x, v(-1.0, 0.0, 0.0)), std::f64::consts::PI);
        assert_eq!(degrees_apart(x, z * 2.0), Some(90.0));
        assert_eq!(degrees_apart(x, v(0.0, 0.0, 0.0)), None);
        // A box's top (normal z) and its side (normal x), their edge along y: the side's boundary
        // runs against y there, and the side goes down from the edge.
        let into = into_face(x, y * 3.0, false).unwrap();
        assert_eq!(into, v(0.0, 0.0, -1.0));
        assert_eq!(into_face(x, y, true), Some(z));
        assert_eq!(into_face(x, v(0.0, 0.0, 0.0), true), None);
        assert!(falls_behind(into, z, 0.5) && !falls_behind(into, z, 1.0));
        assert!(!falls_behind(z, z, 0.5));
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
