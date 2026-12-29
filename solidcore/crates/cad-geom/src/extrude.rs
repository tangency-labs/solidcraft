//! Extrusion extents and distances along a draft's pull direction.

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::{Vec2Geom, Vec3Geom};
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

/// Whether the sides of a drafted wall meet somewhere on it. The wall is `thickness` wide at the
/// plane its sides turn about, reaches `levels` along the pull from there, least and greatest, and
/// each side leans in by `angle` along the pull.
#[must_use]
pub fn drafted_wall_closes(thickness: f64, levels: [f64; 2], angle: f64) -> bool {
    levels
        .iter()
        .any(|level| 2.0 * level * angle.det_tan() >= thickness)
}

/// The most stations [`wall_rays`] looks at along one run.
const MAX_STATIONS: usize = 400;

/// How far to each side of its middle [`wall_rays`] looks across a wall, as a share of the
/// thickness: just inside its sides, so a wall flush with the side of a part meets the part.
const ACROSS: f64 = 0.49;

/// Where to look from for what a wall grows onto: along the middle of its `run` at most half the
/// `thickness` apart, and at each station near both of its sides too. No station is at an end of
/// the run or at a corner of it. Where the run goes along `growth` only its middle is looked from.
#[must_use]
pub fn wall_rays(run: &[Vec3], growth: Vec3, thickness: f64) -> Vec<Vec3> {
    let legs = || run.iter().copied().zip(run.iter().copied().skip(1));
    let length: f64 = legs().map(|(a, b)| (b - a).len()).sum();
    if !(length.is_finite() && length > 0.0 && thickness.is_finite() && thickness > 0.0) {
        return Vec::new();
    }
    let spacing = (thickness / 2.0).max(length / MAX_STATIONS as f64);
    let mut out = Vec::new();
    for (a, b) in legs() {
        let step = b - a;
        let stations = (step.len() / spacing).ceil().max(1.0);
        let across = step
            .cross(growth)
            .normalized()
            .map(|a| a * (ACROSS * thickness));
        for k in 0..stations as usize {
            let at = a + step * ((k as f64 + 0.5) / stations);
            out.push(at);
            out.extend(across.into_iter().flat_map(|side| [at + side, at - side]));
        }
    }
    out
}

/// What a ray from a wall ([`wall_rays`]) meets first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallContact {
    /// The point it meets.
    pub at: Vec3,
    /// The unit normal of the face there, where that face is flat.
    pub flat: Option<Vec3>,
}

/// What a wall stands on ([`wall_foot`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WallFoot {
    /// One flat level square to the pull, with a point on it.
    Level(Vec3),
    /// Flat faces square to the pull at more than one level.
    Steps,
    /// No flat face square to the pull, or the wall goes on past it onto another face.
    Uneven,
    /// Nothing.
    Missed,
}

/// How far from square to the pull, in radians, a flat face [`wall_foot`] takes may be.
const SQUARE: f64 = 1e-7;

/// The level across `pull` a wall growing along `growth` stands on, from what its rays met. Only a
/// flat face square to the pull has one: the section of a drafted wall there is the same all along
/// it. Faces beside it that the wall runs into sooner (the sides of a pocket, the rounds at its
/// floor) don't count. Levels within `tol` of each other are one.
#[must_use]
pub fn wall_foot(contacts: &[WallContact], growth: Vec3, pull: Vec3, tol: f64) -> WallFoot {
    let Some(first) = contacts.first() else {
        return WallFoot::Missed;
    };
    let Some(axis) = pull.normalized() else {
        return WallFoot::Uneven;
    };
    // Along the pull, the way the wall grows.
    let onward = if axis.dot(growth) < 0.0 { -axis } else { axis };
    let depth = |c: &WallContact| (c.at - first.at).dot(onward);
    let square = |c: &&WallContact| {
        c.flat
            .is_some_and(|n| n.cross(axis).len() <= SQUARE * n.len())
    };
    let Some(foot) = contacts
        .iter()
        .filter(square)
        .max_by(|a, b| depth(a).total_cmp(&depth(b)))
    else {
        return WallFoot::Uneven;
    };
    let level = depth(foot);
    if contacts
        .iter()
        .filter(square)
        .any(|c| level - depth(c) > tol)
    {
        WallFoot::Steps
    } else if contacts.iter().any(|c| depth(c) - level > tol) {
        WallFoot::Uneven
    } else {
        WallFoot::Level(foot.at)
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

    /// 2 mm wide with 2° on each side, the sides meet 1 / tan(2°) = 28.636 mm along the pull, or
    /// against it with -2°.
    #[test]
    fn a_drafted_wall_closes_where_its_sides_meet() {
        let angle = 2.0_f64.to_radians();
        for (levels, sign, closes) in [
            ([-1.0, 28.6], 1.0, false),
            ([-1.0, 28.7], 1.0, true),
            ([-40.0, 0.0], 1.0, false),
            ([-28.6, 40.0], -1.0, false),
            ([-28.7, 0.0], -1.0, true),
            ([-500.0, 500.0], 0.0, false),
        ] {
            assert_eq!(
                drafted_wall_closes(2.0, levels, sign * angle),
                closes,
                "{levels:?} {sign}"
            );
        }
    }

    /// 20 mm along X and 2 mm thick, growing down: 20 stations 1 mm apart, the first and last half
    /// a millimetre from the ends, each with its middle and 0.98 mm to both sides along Y.
    #[test]
    fn wall_rays_look_across_the_thickness_and_leave_out_the_ends() {
        let run = [Vec3::new(10.0, 5.0, 15.0), Vec3::new(30.0, 5.0, 15.0)];
        let rays = wall_rays(&run, -Vec3::Z, 2.0);
        assert_eq!(rays.len(), 60);
        for (i, station) in rays.chunks(3).enumerate() {
            let x = 10.5 + i as f64;
            for (at, y) in station.iter().zip([5.0, 5.98, 4.02]) {
                assert!((*at - Vec3::new(x, y, 15.0)).len() < 1e-12, "{at:?}");
            }
        }
        // A run along the growth has no side to look from; no run or thickness has no station.
        assert_eq!(wall_rays(&run, Vec3::X, 2.0).len(), 20);
        assert!(wall_rays(&run[..1], -Vec3::Z, 2.0).is_empty());
        assert!(wall_rays(&run, -Vec3::Z, 0.0).is_empty());
        assert!(wall_rays(&run, -Vec3::Z, f64::NAN).is_empty());
        // However long the run, the stations are limited.
        let long = [Vec3::ZERO, Vec3::new(1e6, 0.0, 0.0)];
        assert_eq!(wall_rays(&long, -Vec3::Z, 2.0).len(), 1200);
    }

    #[test]
    fn a_wall_stands_on_the_one_flat_level_square_to_its_pull() {
        let on = |x: f64, z: f64, flat: Option<Vec3>| WallContact {
            at: Vec3::new(x, 0.0, z),
            flat,
        };
        let foot = |contacts: &[WallContact]| wall_foot(contacts, -Vec3::Z, Vec3::Z * 3.0, 1e-6);
        let floor = [on(1.0, 5.0, Some(Vec3::Z)), on(2.0, 5.0, Some(-Vec3::Z))];
        let with = |more: WallContact| [floor[0], more, floor[1]];
        let leaning = Vec3::new(0.6, 0.0, 0.8);
        assert_eq!(foot(&[]), WallFoot::Missed);
        assert!(matches!(foot(&floor), WallFoot::Level(p) if p.z == 5.0));
        // The side of a pocket and the round at its floor are met before the floor.
        assert!(
            matches!(foot(&with(on(0.5, 9.0, Some(leaning)))), WallFoot::Level(p) if p.z == 5.0)
        );
        assert!(matches!(foot(&with(on(0.5, 5.4, None))), WallFoot::Level(p) if p.z == 5.0));
        // A step up or down, a slope on past the floor, and no flat face at all.
        assert_eq!(foot(&with(on(0.5, 8.0, Some(Vec3::Z)))), WallFoot::Steps);
        assert_eq!(foot(&with(on(0.5, 2.0, Some(Vec3::Z)))), WallFoot::Steps);
        assert_eq!(foot(&with(on(0.5, 4.0, Some(leaning)))), WallFoot::Uneven);
        assert_eq!(foot(&[on(0.0, 5.0, None)]), WallFoot::Uneven);
        assert_eq!(foot(&[on(0.0, 5.0, Some(leaning))]), WallFoot::Uneven);
        // Growing the other way, the farther face is the higher one, whichever way the pull points.
        for pull in [Vec3::Z, -Vec3::Z] {
            let up = |more| wall_foot(&with(more), Vec3::Z, pull, 1e-6);
            assert!(matches!(up(on(0.5, 4.0, None)), WallFoot::Level(p) if p.z == 5.0));
            assert_eq!(up(on(0.5, 6.0, None)), WallFoot::Uneven);
        }
        assert_eq!(
            wall_foot(&floor, -Vec3::Z, Vec3::ZERO, 1e-6),
            WallFoot::Uneven
        );
    }
}
