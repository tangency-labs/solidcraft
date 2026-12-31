//! Extrusion extents and distances along a draft's pull direction.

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

/// The directions and stations of a thin wall on a placed sketch path.
/// The end directions point outward. Positive setbacks run against them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallFrame {
    /// Point halfway along the sketch path.
    pub middle: Vec3,
    /// Unit direction across the wall.
    pub across: Vec3,
    /// Positive growth direction before choosing a support or reversing.
    pub growth: Vec3,
    /// The two open ends and their outward unit tangents.
    pub ends: [(Vec3, Vec3); 2],
}

fn polyline_edges(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    points.iter().copied().zip(points.iter().copied().skip(1))
}

/// Halfway point by distance and its unit tangent, skipping repeated points.
pub fn poly_mid(poly: &[Vec2]) -> Option<(Vec2, Vec2)> {
    let total: f64 = polyline_edges(poly).map(|(a, b)| a.dist(b)).sum();
    if !total.is_finite() || total <= 0.0 {
        return None;
    }
    let half = total / 2.0;
    let mut walked = 0.0;
    let mut last = None;
    for (a, b) in polyline_edges(poly) {
        let Some(dir) = (b - a).normalized() else {
            continue;
        };
        let len = a.dist(b);
        if walked + len >= half {
            return Some((a + dir * (half - walked), dir));
        }
        walked += len;
        last = Some((b, dir));
    }
    last
}

/// The point `d` along a polyline.
pub fn point_on_polyline(pts: &[Vec2], d: f64) -> Vec2 {
    let mut left = d.max(0.0);
    for (a, b) in polyline_edges(pts) {
        let l = a.dist(b);
        if left <= l && l > 0.0 {
            return a.lerp(b, left / l);
        }
        left -= l;
    }
    pts.last().copied().unwrap_or_default()
}

/// Positions along a wall used to check its support. Keep the same spacing
/// for construction and for the direction of the depth handle.
pub fn wall_samples(path: &[Vec2], width: f64, normal: bool) -> (f64, Vec<Vec2>) {
    let len: f64 = polyline_edges(path).map(|(a, b)| a.dist(b)).sum();
    let spacing = if normal {
        width * 0.5
    } else {
        width.min(len) * 0.25
    };
    let samples = ((len / spacing.max(len / 400.0)).ceil() as usize).clamp(2, 400);
    (
        len,
        (0..=samples)
            .map(|k| point_on_polyline(path, len * k as f64 / samples as f64))
            .collect(),
    )
}

/// The points `half` to each side of every station of a wall, across its path: where a wall
/// along the sketch normal looks beside an opening under its line.
pub fn wall_side_samples(stations: &[Vec2], half: f64) -> Vec<[Vec2; 2]> {
    let before = stations.first().into_iter().chain(stations);
    let after = stations.iter().skip(1).chain(stations.last());
    stations
        .iter()
        .zip(before.zip(after))
        .map(|(&q, (&before, &after))| {
            let across = Vec2Geom::normalized(after - before)
                .map_or_else(Vec2::default, |d| d.perp() * half);
            [q + across, q - across]
        })
        .collect()
}

/// Where a wall ends at one station, as `(entry, exit)` distances along its travel: what its
/// middle meets, or, where the middle goes through an opening narrower than the wall, the farther
/// of the two sides. An opening is one the middle leaves the material of both sides behind in,
/// by more than `tol`; a pocket or a groove, whose floor lies within them, is filled as before.
pub fn wall_station(
    middle: Option<(f64, f64)>,
    sides: [Option<(f64, f64)>; 2],
    tol: f64,
) -> Option<(f64, f64)> {
    let [Some(left), Some(right)] = sides else {
        return middle;
    };
    match middle {
        Some((entry, _)) if entry < left.1.max(right.1) - tol => middle,
        _ => Some(if left.0 >= right.0 { left } else { right }),
    }
}

/// Normal walls use every station. In-plane walls probe a subset for direction.
pub fn wall_probe_stride(count: usize, normal: bool) -> usize {
    if normal { 1 } else { (count / 24).max(1) }
}

/// Prefer the side reached by more stations. Only in-plane walls break a tie
/// by distance to the nearest support, and only where that differs by more than
/// `tol`: a curve midway between two walls must not go by the last digit.
pub fn wall_faces_back(normal: bool, tol: f64, front: (usize, f64), back: (usize, f64)) -> bool {
    back.0 > front.0 || (!normal && back.0 == front.0 && back.1 < front.1 - tol)
}

impl WallFrame {
    /// Build a frame along the line or curve, using the local tangent for
    /// thickness and the end-to-end chord for in-plane growth.
    pub fn from_path(plane: Plane, path: &[Vec2], normal: bool) -> Option<Self> {
        let [first, second, ..] = path else {
            return None;
        };
        let [.., before, last] = path else {
            return None;
        };
        let (middle, tangent) = poly_mid(path)?;
        let chord = (*last - *first).normalized()?;
        let (growth, across) = if normal {
            (plane.normal(), plane.dir_to_world(tangent.perp()))
        } else {
            (plane.dir_to_world(chord.perp()), plane.normal())
        };
        let end = |at: Vec2, inner: Vec2| {
            Some((
                plane.to_world(at),
                plane.dir_to_world(Vec2Geom::normalized(at - inner)?),
            ))
        };
        Some(Self {
            middle: plane.to_world(middle),
            across,
            growth,
            ends: [end(*first, *second)?, end(*last, *before)?],
        })
    }

    /// Paired forward and backward rays at the construction stations.
    pub fn support_rays(
        self,
        plane: Plane,
        path: &[Vec2],
        width: f64,
        normal: bool,
    ) -> Vec<(Vec3, Vec3)> {
        let (_, along) = wall_samples(path, width, normal);
        along
            .iter()
            .step_by(wall_probe_stride(along.len(), normal))
            .flat_map(|q| {
                let at = plane.to_world(*q);
                [(at, self.growth), (at, -self.growth)]
            })
            .collect()
    }

    /// The two sides of the layout and the two outward end rays.
    pub fn rays(self) -> [(Vec3, Vec3); 4] {
        let [start, end] = self.ends;
        [
            (self.middle, self.growth),
            (self.middle, -self.growth),
            start,
            end,
        ]
    }

    /// The width arrow reaches halfway across the wall. The depth starts on the centerline.
    /// The draft reference lies on the opposite side and the round starts at the root.
    pub fn stations(self, width: f64, depth: f64, reverse: bool) -> WallStations {
        let half = self.across * (width * 0.5);
        let direction = if reverse { -self.growth } else { self.growth };
        let span = direction * depth;
        WallStations {
            half_width: width * 0.5,
            direction,
            span,
            edge: self.middle + half,
            root: self.middle + span - half,
        }
    }
}

/// Stations of a wall section, in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallStations {
    /// Distance from the center to either side.
    pub half_width: f64,
    /// Chosen unit growth direction.
    pub direction: Vec3,
    /// Displacement from the layout to the root.
    pub span: Vec3,
    /// Edge of the wall at the sketch.
    pub edge: Vec3,
    /// The opposite edge where the wall meets its support.
    pub root: Vec3,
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
    fn a_station_over_an_opening_ends_on_its_sides() {
        let side = Some((10.0, 15.0));
        // Through the hole: to a part behind, or to nothing.
        assert_eq!(wall_station(Some((25.0, 30.0)), [side, side], 1e-7), side);
        assert_eq!(wall_station(None, [side, side], 1e-7), side);
        // A pocket's floor, a step under one side, and an edge of the part are as they were.
        let floor = Some((12.0, 15.0));
        assert_eq!(wall_station(floor, [side, side], 1e-7), floor);
        assert_eq!(wall_station(floor, [side, floor], 1e-7), floor);
        assert_eq!(
            wall_station(Some((25.0, 30.0)), [side, None], 1e-7),
            Some((25.0, 30.0))
        );
    }

    #[test]
    fn wall_side_samples_lie_across_the_path() {
        let stations = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(2.0, 0.0),
        ];
        for (i, [left, right]) in wall_side_samples(&stations, 0.5).into_iter().enumerate() {
            assert_eq!(left, Vec2::new(i as f64, 0.5));
            assert_eq!(right, Vec2::new(i as f64, -0.5));
        }
    }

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
    fn wall_frame_uses_distance_and_the_local_tangent_at_half_length() {
        let path = [Vec2::ZERO, Vec2::X, Vec2::X, Vec2::new(1., 5.)];
        let f = WallFrame::from_path(Plane::XY, &path, true).unwrap();
        assert_eq!((f.middle, f.across), (Vec3::new(1., 2., 0.), -Vec3::X));
        assert!(WallFrame::from_path(Plane::XY, &[Vec2::ZERO; 2], true).is_none());
        assert!(wall_faces_back(true, 1e-7, (2, 1.), (10, 5.)));
        assert!(!wall_faces_back(true, 1e-7, (2, 5.), (2, 1.)));
        assert!(wall_faces_back(false, 1e-7, (2, 5.), (2, 1.)));
        assert!(!wall_faces_back(false, 1e-7, (2, 5.), (2, 5. - 1e-9)));
    }

    #[test]
    fn wall_frame_separates_width_growth_and_the_two_path_ends() {
        let path = [Vec2::ZERO, Vec2::new(40., 0.)];
        let f = WallFrame::from_path(Plane::XY, &path, true).unwrap();
        let s = f.stations(2., 12., true);
        assert_eq!(s.half_width, 1.);
        assert_eq!(s.edge, Vec3::new(20., 1., 0.));
        assert_eq!(s.root, Vec3::new(20., -1., -12.));
        assert_eq!(s.span, Vec3::new(0., 0., -12.));
        assert_eq!(
            f.ends,
            [(Vec3::ZERO, -Vec3::X), (Vec3::new(40., 0., 0.), Vec3::X)]
        );
        let g = WallFrame::from_path(Plane::XY, &path, false).unwrap();
        assert_eq!((g.growth, g.across), (Vec3::Y, Vec3::Z));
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
