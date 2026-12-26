//! Extrusion extents and distances along a draft's pull direction.

use crate::Aabb3;
use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec2Geom;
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

/// The stretches of a line from 0 to `length` where `holds` is true, given every place it may
/// change (`cuts`: distances along the line, in any order, those beyond its ends too). It is
/// asked once between each two cuts, at the middle. Cuts within `tol` of each other or of an end
/// are one, and an end is given exactly. With `joined`, stretches that meet at a cut are one.
pub fn stretches_where(
    mut cuts: Vec<f64>,
    length: f64,
    tol: f64,
    joined: bool,
    mut holds: impl FnMut(f64) -> bool,
) -> Vec<[f64; 2]> {
    cuts.retain(|c| *c > tol && *c < length - tol);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|next, kept| *next - *kept <= tol);
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut from = 0.0;
    for to in cuts.into_iter().chain([length]) {
        if to > from && holds(from.midpoint(to)) {
            match out.last_mut() {
                Some(last) if joined && last[1] == from => last[1] = to,
                _ => out.push([from, to]),
            }
        }
        from = to;
    }
    out
}

/// Reference frame for growth from the midpoint of an open run. The positive
/// axis is either normal to the drawing or perpendicular to its chord in the drawing.
pub fn wall_axis(plane: Plane, a: Vec2, b: Vec2, normal: bool) -> Option<Plane> {
    let dir = if normal {
        plane.normal()
    } else {
        plane.dir_to_world(crate::sketch::line_direction(a, b)?.perp())
    };
    Plane::from_normal(plane.to_world(a.lerp(b, 0.5)), dir)
}

/// Reasons why no finite forward extrusion reaches a target plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallStopError {
    /// The travel direction runs parallel to the target.
    Parallel,
    /// Part of the start already lies on or beyond the target.
    Behind,
    /// The required extent exceeds the supported range.
    OutOfRange,
}

/// A square stop needs just one depth. For a slant or varying start, span the full wall
/// and its projection on the target, then cut back with the exact plane.
/// Returns the distance and whether an exact trim is needed.
pub fn wall_stop_run(
    plane: Plane,
    pts: &[Vec2],
    t: f64,
    extensions: Option<Aabb3>,
    axis: &Plane,
    stop: &Plane,
) -> Result<(f64, bool), WallStopError> {
    if pts.is_empty() {
        return Err(WallStopError::Behind);
    }
    let mut bounds = Aabb3::EMPTY;
    // A cosine near one cannot bound the height error over a long or wide wall.
    // Only parallel normals guarantee a constant stop over the entire section.
    let mut square = crate::vector::cross(axis.normal().into(), stop.normal().into()) == [0.; 3];
    let mut run = 0.;
    for q in pts {
        let p = plane.to_world(*q);
        let ray = Plane { origin: p, ..*axis };
        let hit = stop
            .intersect_ray(p, axis.normal())
            .ok_or(WallStopError::Parallel)?;
        run = ray.height(hit);
        if !(run > 1e-9 && run <= 1e9) {
            return Err(WallStopError::Behind);
        }
        square &= axis.height(p).abs() <= 1e-9;
        bounds.add(p);
    }
    if square {
        return Ok((run, false));
    }
    if let Some(extra) = extensions {
        bounds = bounds.union(&extra);
    }
    let bounds = bounds.inflated(t);
    let projection = bounds.image_bounds(|p| stop.intersect_ray(p, axis.normal()).unwrap_or(p));
    let far = bounds.union(&projection).diagonal();
    if !(far > run && far <= 1e9) {
        return Err(WallStopError::OutOfRange);
    }
    Ok((far, true))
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
    fn stretches_end_at_the_cuts_and_join_across_one_that_changes_nothing() {
        // In material from 2 to 5 and from 7 on, with a cut at 3 that changes nothing. The
        // cuts just inside the ends, past them and twice over add no stretch.
        let cuts = vec![
            7.0,
            5.0,
            3.0,
            2.0,
            2.0 + 1e-9,
            1e-9,
            10.0 - 1e-9,
            12.0,
            -1.0,
            f64::NAN,
        ];
        let solid = |s: f64| (2.0..5.0).contains(&s) || s > 7.0;
        let apart = stretches_where(cuts.clone(), 10.0, 1e-6, false, solid);
        assert_eq!(apart, [[2.0, 3.0], [3.0, 5.0], [7.0, 10.0]]);
        let joined = stretches_where(cuts, 10.0, 1e-6, true, solid);
        assert_eq!(joined, [[2.0, 5.0], [7.0, 10.0]]);
        assert_eq!(
            stretches_where(Vec::new(), 4.0, 1e-6, true, |_| true),
            [[0.0, 4.0]]
        );
        assert!(stretches_where(vec![1.0], 0.0, 1e-6, true, |_| true).is_empty());
    }

    #[test]
    fn a_shallow_slope_still_needs_an_exact_wall_trim() {
        let line = [Vec2::ZERO, Vec2::new(1000., 0.)];
        let axis = Plane::XY;
        let origin = Vec3::new(0., 0., 10.);
        let run = |normal| {
            let stop = Plane::from_normal(origin, normal).unwrap();
            wall_stop_run(Plane::XY, &line, 2., None, &axis, &stop).unwrap()
        };
        assert_eq!(run(Vec3::Z), (10., false));
        assert_eq!(run(-Vec3::Z), (10., false));
        // z = 10 + 1e-6 x rises 0.001 along the line. A slope across the 2 mm
        // thickness needs a trim too, even though both endpoints read exactly 10.
        for normal in [Vec3::new(-1e-6, 0., 1.), Vec3::new(0., -1e-6, 1.)] {
            let (far, trim) = run(normal);
            assert!(trim && far > 10.001);
        }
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
