//! Extrusion extents and distances along a draft's pull direction.

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec2Geom;
use crate::vec_geom::Vec3Geom;
use cad_values::{Plane, Vec2, Vec3};
use std::f64::consts::FRAC_PI_4;

/// A bounded curve's extrusion end. Entirely on one side it begins at the
/// nearest level; across the start it ends on the side of the pick, positive at zero.
#[must_use]
pub fn reference_curve_end(plane: &Plane, range: [f64; 2], pick: Vec3) -> Option<Vec3> {
    let [lo, hi] = range;
    if !lo.is_finite() || !hi.is_finite() || lo > hi || !pick.is_finite() {
        return None;
    }
    let n = plane.normal();
    let h = if lo > 0.0 {
        lo
    } else if hi < 0.0 {
        hi
    } else if (pick - plane.origin).dot(n) < 0.0 {
        lo
    } else {
        hi
    };
    Some(plane.origin + n * h)
}

/// An infinite axis has an extrusion end only when it stays at one height.
#[must_use]
pub fn reference_axis_end(plane: &Plane, origin: Vec3, direction: Vec3) -> Option<Vec3> {
    if !origin.is_finite() {
        return None;
    }
    let direction = direction.normalized()?;
    (direction.dot(plane.normal()).abs() <= 1e-12).then_some(origin)
}

/// The nearest exact vertex among the supplied topological points.
pub fn reference_vertex_at(points: impl Iterator<Item = Vec3>, pick: Vec3) -> Option<Vec3> {
    if !pick.is_finite() {
        return None;
    }
    points
        .filter(|p| p.is_finite())
        .min_by(|a, b| a.dist(pick).total_cmp(&b.dist(pick)))
}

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

/// Distances from a parting plane to the two neutral planes when enlarging the outline.
/// A wall grows by `distance * tan(angle)` at the parting plane. The least common growth
/// that removes no material is the larger of the two `height * tan(angle)` values.
/// Keep that side's neutral plane exactly at its end and place the other to match.
///
/// Heights must be finite and nonnegative, angles in radians strictly between 0 and π/4.
/// Returns `None` for invalid inputs or if the distances cannot be finite and positive.
#[must_use]
pub fn draft_neutral_distances(heights: [f64; 2], angles: [f64; 2]) -> Option<[f64; 2]> {
    if !heights.into_iter().all(|h| h.is_finite() && h >= 0.0)
        || !angles.into_iter().all(|a| a > 0.0 && a < FRAC_PI_4)
    {
        return None;
    }
    let [first, second] = heights;
    let [a, b] = angles;
    let distances = if a == b {
        [first.max(second); 2]
    } else {
        let [slope_a, slope_b] = angles.map(DetMath::det_tan);
        let growth_a = first * slope_a;
        let growth_b = second * slope_b;
        if growth_a >= growth_b {
            [first, (growth_a / slope_b).max(second)]
        } else {
            [(growth_b / slope_a).max(first), second]
        }
    };
    distances
        .into_iter()
        .all(|d| d.is_finite() && d > 0.0)
        .then_some(distances)
}

/// How far a wall leaning `draft` radians from straight, either way, has moved across the
/// extrusion after `depth` along it.
#[must_use]
pub fn draft_offset(depth: f64, draft: f64) -> f64 {
    depth * draft.abs().det_tan()
}

/// The lean in radians from straight of a wall that moves `offset` across the extrusion over
/// `height` along it, whichever way that runs: [`draft_offset`] the other way round.
#[must_use]
pub fn draft_over(offset: f64, height: f64) -> f64 {
    (offset / height.abs()).det_atan()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_ends_at_the_near_side_or_the_picked_side_of_the_start() {
        for (range, pick, want) in [
            ([5.0, 20.0], 10.0, 5.0),
            ([-20.0, -5.0], -10.0, -5.0),
            ([-5.0, 20.0], 10.0, 20.0),
            ([-5.0, 20.0], -1.0, -5.0),
            ([0.0, 20.0], 0.0, 20.0),
            ([12.0, 12.0], 0.0, 12.0),
        ] {
            assert_eq!(
                reference_curve_end(&Plane::XY, range, Vec3::new(40.0, 0.0, pick)),
                Some(Vec3::new(0.0, 0.0, want))
            );
        }
        assert!(reference_curve_end(&Plane::XY, [f64::NAN, 1.0], Vec3::ZERO).is_none());
        assert!(reference_curve_end(&Plane::XY, [2.0, 1.0], Vec3::ZERO).is_none());
    }

    #[test]
    fn only_an_axis_at_one_height_gives_an_end() {
        let origin = Vec3::new(10.0, 0.0, 25.0);
        assert_eq!(
            reference_axis_end(&Plane::XY, origin, Vec3::X),
            Some(origin)
        );
        assert!(reference_axis_end(&Plane::XY, origin, Vec3::Z).is_none());
        assert!(reference_axis_end(&Plane::XY, origin, Vec3::ZERO).is_none());
    }

    #[test]
    fn a_vertex_is_selected_from_exact_topological_points() {
        let points = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 20.0)];
        assert_eq!(
            reference_vertex_at(points.into_iter(), Vec3::new(0.0, 0.0, 19.0)),
            Some(points[1])
        );
    }

    /// A wall leaning 45 degrees moves as far across as along; the lean is found again from
    /// where the wall ends, whichever way it leans and runs.
    #[test]
    fn a_leaning_wall_moves_by_the_tangent_of_its_draft() {
        assert!((draft_offset(5.0, -FRAC_PI_4) - 5.0).abs() < 1e-12);
        for draft in [0.01, 0.3, 1.2] {
            assert!((draft_over(draft_offset(7.0, draft), -7.0) - draft).abs() < 1e-12);
        }
    }

    #[test]
    fn equal_angles_use_the_taller_height_exactly() {
        let angles = [3_f64.to_radians(); 2];
        assert_eq!(
            draft_neutral_distances([7.5, 12.3], angles),
            Some([12.3; 2])
        );
        assert_eq!(
            draft_neutral_distances([12.3, 0.0], angles),
            Some([12.3; 2])
        );
    }

    #[test]
    fn a_steeper_short_side_can_set_the_parting_outline() {
        // The 8 mm side needs 4 mm of growth, the 12 mm side only 3 mm.
        // A 1:4 slope reaches the same 4 mm from a neutral plane 16 mm away.
        let shallow = 0.25_f64.det_atan();
        let steep = 0.5_f64.det_atan();
        let [first, second] = draft_neutral_distances([12.0, 8.0], [shallow, steep]).unwrap();
        assert_eq!(second, 8.0);
        assert!((first - 16.0).abs() <= 16.0 * 4.0 * f64::EPSILON);
        assert_eq!(
            draft_neutral_distances([8.0, 12.0], [steep, shallow]),
            Some([second, first])
        );
    }

    #[test]
    fn invalid_or_unrepresentable_neutral_distances_are_refused() {
        for angle in [0.0, -0.1, FRAC_PI_4, f64::INFINITY, f64::NAN] {
            assert!(draft_neutral_distances([1.0; 2], [0.1, angle]).is_none());
        }
        for height in [-1.0, f64::INFINITY, f64::NAN] {
            assert!(draft_neutral_distances([height, 2.0], [0.1; 2]).is_none());
        }
        assert!(draft_neutral_distances([0.0; 2], [0.1; 2]).is_none());
        assert!(draft_neutral_distances([f64::MAX, 1.0], [0.5, 0.1]).is_none());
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
