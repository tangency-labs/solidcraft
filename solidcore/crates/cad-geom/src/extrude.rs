//! The extents of an extrusion along its direction.

/// Positive and negative wing `(start, end)` intervals for a symmetric-offset extrude with
/// clearance `gap` on each side of the symmetry plane and `half` distance per wing.
#[must_use]
pub fn symmetric_offset_intervals(gap: f64, half: f64) -> [(f64, f64); 2] {
    let gap = gap.abs();
    [(gap, gap + half), (-gap - half, -gap)]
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

use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec2Geom;
use cad_values::{Plane, Vec2, Vec3};

impl WallFrame {
    /// Build a frame along the line or curve, using the local tangent for
    /// thickness and the end-to-end chord for in-plane growth.
    pub fn from_path(
        plane: Plane,
        path: &[Vec2],
        middle: Vec2,
        tangent: Vec2,
        normal: bool,
    ) -> Option<Self> {
        let [first, second, ..] = path else {
            return None;
        };
        let [.., before, last] = path else {
            return None;
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_frame_separates_width_growth_and_the_two_path_ends() {
        let path = [Vec2::ZERO, Vec2::new(40., 0.)];
        let f = WallFrame::from_path(Plane::XY, &path, Vec2::new(20., 0.), Vec2::X, true).unwrap();
        let s = f.stations(2., 12., true);
        assert_eq!(s.half_width, 1.);
        assert_eq!(s.edge, Vec3::new(20., 1., 0.));
        assert_eq!(s.root, Vec3::new(20., -1., -12.));
        assert_eq!(s.span, Vec3::new(0., 0., -12.));
        assert_eq!(
            f.ends,
            [(Vec3::ZERO, -Vec3::X), (Vec3::new(40., 0., 0.), Vec3::X)]
        );
        let g = WallFrame::from_path(Plane::XY, &path, Vec2::new(20., 0.), Vec2::X, false).unwrap();
        assert_eq!((g.growth, g.across), (Vec3::Y, Vec3::Z));
    }
}
