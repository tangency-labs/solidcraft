//! The extents of an extrusion along its direction.

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec2Geom;
use cad_values::{Plane, Vec2, Vec3};

/// The neutral section of a wall, on the profile or through the midpoint
/// of the drawn path. The default pull points out of the extrusion.
pub enum WallSection {
    /// Section in the plane of the sketch.
    Profile {
        /// Pull against the plane normal by default.
        reverse: bool,
    },
    /// Section across the sketched path at its midpoint.
    Path {
        /// First and last points before either end is extended.
        ends: (Vec2, Vec2),
        /// Growth direction in sketch coordinates.
        direction: Vec2,
        /// Pull against that direction by default.
        reverse: bool,
    },
}

impl WallSection {
    /// Neutral plane and pull vector for tilting the sides of the wall.
    /// A specified pull changes the orientation, never the neutral point.
    #[must_use]
    pub fn draft_plane(self, plane: &Plane, pull: Option<Vec3>) -> Option<(Plane, Vec3)> {
        let (origin, outward) = match self {
            Self::Profile { reverse } => {
                let normal = plane.normal();
                (plane.origin, if reverse { -normal } else { normal })
            }
            Self::Path {
                ends: (start, end),
                direction,
                reverse,
            } => (
                plane.to_world(start.lerp(end, 0.5)),
                plane.dir_to_world(if reverse { -direction } else { direction }),
            ),
        };
        let pull = pull.unwrap_or(outward);
        Some((Plane::from_normal(origin, pull)?, pull))
    }
}

/// Positive and negative wing `(start, end)` intervals for a symmetric-offset extrude with
/// clearance `gap` on each side of the symmetry plane and `half` distance per wing.
#[must_use]
pub fn symmetric_offset_intervals(gap: f64, half: f64) -> [(f64, f64); 2] {
    let gap = gap.abs();
    [(gap, gap + half), (-gap - half, -gap)]
}

/// The two reaches of an extrusion whose sides are each drafted on their own from the start
/// plane, `(reach, taper)` a side: a side whose walls are no longer than `tolerance`, which has
/// no walls a kernel can tell from its caps, reaches 0 where the other side's are longer. Two
/// such sides stay as they are.
#[must_use]
pub fn drafted_reaches(sides: [(f64, f64); 2], tolerance: f64) -> [f64; 2] {
    let [first, second] = sides.map(|(reach, taper)| {
        let walls = reach.det_hypot(reach * taper.det_tan());
        (reach, walls <= tolerance)
    });
    match (first, second) {
        ((_, true), (b, false)) => [0.0, b],
        ((a, false), (_, true)) => [a, 0.0],
        ((a, _), (b, _)) => [a, b],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drafted_side_within_the_tolerance_reaches_nowhere_beside_a_longer_one() {
        let taper = 0.1;
        let reaches = |a: f64, b: f64| drafted_reaches([(a, taper), (b, -taper)], 1e-5);
        assert_eq!(reaches(10.0, -2e-6), [10.0, 0.0]);
        assert_eq!(reaches(-2e-6, 10.0), [0.0, 10.0]);
        assert_eq!(reaches(10.0, -2e-5), [10.0, -2e-5]);
        assert_eq!(reaches(3e-6, -2e-6), [3e-6, -2e-6]);
        // its walls lean out far enough to be longer than the tolerance
        assert_eq!(
            drafted_reaches([(10.0, 0.0), (9e-6, 1.4)], 1e-5),
            [10.0, 9e-6]
        );
    }

    #[test]
    fn wall_draft_changes_the_pull_without_moving_the_neutral_point() {
        let plane = Plane::new(Vec3::new(1.0, 3.0, 5.0), Vec3::X, Vec3::Z).unwrap();
        let section = || WallSection::Path {
            ends: (Vec2::new(1.0, 2.0), Vec2::new(7.0, 4.0)),
            direction: Vec2::new(0.0, -1.0),
            reverse: true,
        };
        let (neutral, pull) = section().draft_plane(&plane, None).unwrap();
        assert_eq!(neutral.origin, Vec3::new(5.0, 3.0, 8.0));
        assert_eq!(pull, Vec3::Z);
        let (opposite, pull) = section().draft_plane(&plane, Some(-Vec3::Z)).unwrap();
        assert_eq!(opposite.origin, neutral.origin);
        assert_eq!(opposite.normal(), -Vec3::Z);
        assert_eq!(pull, -Vec3::Z);
        let (profile, pull) = WallSection::Profile { reverse: true }
            .draft_plane(&plane, None)
            .unwrap();
        assert_eq!(profile.origin, plane.origin);
        assert_eq!(pull, Vec3::Y);
    }
}
