//! Extrusion extents and distances along a draft's pull direction.

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec2Geom;
use crate::vec_geom::Vec3Geom;
use cad_values::{Plane, Vec2, Vec3};
use std::f64::consts::FRAC_PI_4;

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

/// What the heights of an extrusion square to its plane become once it leans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeanMeasure {
    /// A height is a length along the leaning direction.
    Along,
    /// A height stays a level over the plane.
    Level,
}

/// Sine of 5°: a direction nearer to the plane than that makes no extrusion of it.
const LEAST_LEAN_RISE: f64 = 0.087_155_742_747_658_17;

/// Where a point one unit over a plane with the unit `normal` goes, seen from its foot, when the
/// extrusion square to that plane leans along `direction`. The direction is a line: the step
/// stays on the normal's side, whichever way it points. `None` where it has no length or runs
/// within 5° of the plane.
#[must_use]
pub fn leaning_step(normal: Vec3, direction: Vec3, measure: LeanMeasure) -> Option<Vec3> {
    let unit = direction.normalized()?;
    let rise = unit.dot(normal);
    if !rise.is_finite() || rise.abs() < LEAST_LEAN_RISE {
        return None;
    }
    Some(match measure {
        LeanMeasure::Along => unit * rise.signum(),
        LeanMeasure::Level => unit * (1.0 / rise),
    })
}

/// How long the line of [`leaning_step`] is for each unit it rises over the plane. `None` where
/// there is no such line.
#[must_use]
pub fn leaning_length(normal: Vec3, direction: Vec3) -> Option<f64> {
    leaning_step(normal, direction, LeanMeasure::Level).map(Vec3::len)
}

/// The map (column-major 4x4) that takes an extrusion square to `plane` onto one along
/// `direction`: points on the plane stay, and the point over one of them at height `h` goes to
/// the line through it along `direction`, `h` along that line or at the level `h` as `measure`
/// says ([`leaning_step`], and `None` where it gives none).
#[must_use]
pub fn leaning_map(plane: &Plane, direction: Vec3, measure: LeanMeasure) -> Option<[[f64; 4]; 4]> {
    let normal = plane.normal();
    let slide = leaning_step(normal, direction, measure)? - normal;
    let fixed = slide * -plane.origin.dot(normal);
    let column = |axis: Vec3, by: f64| {
        let v = axis + slide * by;
        [v.x, v.y, v.z, 0.0]
    };
    let map = [
        column(Vec3::X, normal.x),
        column(Vec3::Y, normal.y),
        column(Vec3::Z, normal.z),
        [fixed.x, fixed.y, fixed.z, 1.0],
    ];
    map.iter().flatten().all(|v| v.is_finite()).then_some(map)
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

    /// Along (0, 3, 4) a length of 5 goes 3 over and 4 up; a height of 4 needs all 5 of it. The
    /// step stays on the normal's side, and a direction near the plane gives none.
    #[test]
    fn a_leaning_step_follows_its_line_on_the_normal_side() {
        let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-12;
        for line in [Vec3::new(0.0, 3.0, 4.0), Vec3::new(0.0, -0.3, -0.4)] {
            let along = leaning_step(Vec3::Z, line, LeanMeasure::Along).unwrap();
            assert!(near(along, Vec3::new(0.0, 0.6, 0.8)));
            let level = leaning_step(Vec3::Z, line, LeanMeasure::Level).unwrap();
            assert!(near(level, Vec3::new(0.0, 0.75, 1.0)));
            assert!((leaning_length(Vec3::Z, line).unwrap() - 1.25).abs() < 1e-12);
        }
        let rise = |degrees: f64| {
            let (sin, cos) = degrees.to_radians().det_sin_cos();
            leaning_step(Vec3::Z, Vec3::new(cos, 0.0, sin), LeanMeasure::Along)
        };
        assert!(rise(5.1).is_some() && rise(4.9).is_none() && rise(-4.9).is_none());
        assert!(leaning_step(Vec3::Z, Vec3::default(), LeanMeasure::Along).is_none());
        assert!(leaning_step(Vec3::Z, Vec3::new(f64::NAN, 0.0, 1.0), LeanMeasure::Along).is_none());
    }

    /// The map keeps the plane where it is, wherever that lies, and takes the point at a height
    /// over it to the line through its foot.
    #[test]
    fn a_leaning_map_keeps_its_plane() {
        let plane =
            Plane::from_normal(Vec3::new(2.0, 7.0, -3.0), Vec3::new(1.0, 2.0, 2.0)).unwrap();
        let line = Vec3::new(1.0, 0.0, 1.0);
        for measure in [LeanMeasure::Along, LeanMeasure::Level] {
            let step = leaning_step(plane.normal(), line, measure).unwrap();
            let map = leaning_map(&plane, line, measure).unwrap();
            let at = |p: Vec3| {
                let row =
                    |i: usize| map[0][i] * p.x + map[1][i] * p.y + map[2][i] * p.z + map[3][i];
                Vec3::new(row(0), row(1), row(2))
            };
            for foot in [Vec2::new(0.0, 0.0), Vec2::new(5.0, -4.0)] {
                let foot = plane.to_world(foot);
                assert!((at(foot) - foot).len() < 1e-12);
                for height in [3.0, -8.0] {
                    let over = foot + plane.normal() * height;
                    assert!((at(over) - (foot + step * height)).len() < 1e-12);
                }
            }
        }
        assert!(leaning_map(&plane, Vec3::new(0.0, 1.0, -1.0), LeanMeasure::Along).is_none());
    }
}
