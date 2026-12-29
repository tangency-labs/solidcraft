//! The outline of a pipe that isn't round, and how it stands on its path: a square or an
//! equilateral triangle with its inside circle's centre on the path, one side below.

use cad_values::{Loop2, Plane, Vec2, Vec3};

use crate::prelude::*;

/// The outline of a pipe with flat sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatSided {
    /// Four equal sides, two of them upright.
    Square,
    /// Three equal sides, the corner opposite the lowest one on top.
    Triangle,
}

impl FlatSided {
    /// From the path to the middle of each side of a section whose sides are `side` long: a wall
    /// must be thinner.
    #[must_use]
    pub fn half_width(self, side: f64) -> f64 {
        match self {
            Self::Square => side / 2.0,
            Self::Triangle => side / (2.0 * 3.0_f64.sqrt()),
        }
    }

    /// The section's outline, counter-clockwise, each side moved in by `wall` (0 for the outside).
    /// `None` where nothing is left, or a value is not finite.
    #[must_use]
    pub fn outline(self, side: f64, wall: f64) -> Option<Loop2> {
        let h = self.half_width(side) - wall;
        if !(h.is_finite() && h > 0.0) {
            return None;
        }
        Some(match self {
            Self::Square => Loop2::polygon(&[
                Vec2::new(-h, -h),
                Vec2::new(h, -h),
                Vec2::new(h, h),
                Vec2::new(-h, h),
            ]),
            Self::Triangle => {
                let half = h * 3.0_f64.sqrt();
                Loop2::polygon(&[
                    Vec2::new(-half, -h),
                    Vec2::new(half, -h),
                    Vec2::new(0.0, 2.0 * h),
                ])
            }
        })
    }
}

/// The plane of a pipe's section at the start `origin` of its path, which leaves along `along`. On
/// a path drawn in a plane the section's y axis is square to that plane (`normal`), on its upper
/// side where it has one, so that the sides follow the path's plane; otherwise y is as near
/// upright as it can be. `None` for a direction that is zero or not finite.
#[must_use]
pub fn start_plane(origin: Vec3, along: Vec3, normal: Option<Vec3>) -> Option<Plane> {
    let along = along.normalized()?;
    // The upright one of the two ways round, where the path climbs or falls steeply too.
    let level = Plane::from_normal(origin, along).map(|p| {
        if p.y.z < 0.0 {
            Plane {
                x: -p.x,
                y: -p.y,
                ..p
            }
        } else {
            p
        }
    });
    let Some(up) = normal.and_then(crate::vec_geom::Vec3Geom::normalized) else {
        return level;
    };
    // a path leaving its own plane has no side of it to follow
    if up.dot(along).abs() > 1e-6 {
        return level;
    }
    let up = if up.z < 0.0 { up * -1.0 } else { up };
    Plane::new(origin, up.cross(along), up)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corners(l: &Loop2) -> Vec<Vec2> {
        l.segs.iter().map(crate::profile::Seg2Geom::start).collect()
    }

    /// Sides of the length asked, the path in the middle, and a wall as thick everywhere.
    #[test]
    fn the_sides_are_as_long_as_asked_and_the_wall_is_even() {
        for (shape, sides) in [(FlatSided::Square, 4_usize), (FlatSided::Triangle, 3)] {
            let (out, inside) = (
                shape.outline(12.0, 0.0).unwrap(),
                shape.outline(12.0, 1.5).unwrap(),
            );
            let (o, i) = (corners(&out), corners(&inside));
            assert_eq!((o.len(), i.len()), (sides, sides));
            for k in 0..sides {
                let (a, b) = (o[k], o[(k + 1) % sides]);
                let edge = b - a;
                assert!((edge.len() - 12.0).abs() < 1e-12, "{shape:?}");
                // the distance of a point inside from this side
                let from = |p: Vec2| edge.cross(p - a) / edge.len();
                assert!((from(Vec2::ZERO) - shape.half_width(12.0)).abs() < 1e-12);
                assert!((from(i[k]) - 1.5).abs() < 1e-12, "{shape:?} {k}");
                assert!((from(i[(k + 1) % sides]) - 1.5).abs() < 1e-12);
            }
            assert!(shape.outline(12.0, shape.half_width(12.0) + 1e-9).is_none());
            assert!(shape.outline(f64::NAN, 0.0).is_none());
        }
    }

    /// The section stands square to the path's plane, the upper side up, and its normal is the
    /// path's direction.
    #[test]
    fn the_section_stands_on_the_path_s_plane() {
        let tilted = Vec3::new(0.0, -0.6, 0.8);
        for (along, normal, y) in [
            (Vec3::X, Some(Vec3::Z), Vec3::Z),
            (Vec3::X, Some(Vec3::Z * -1.0), Vec3::Z),
            (Vec3::Z, Some(Vec3::Y * -1.0), Vec3::Y * -1.0),
            (Vec3::new(0.0, 0.8, 0.6), Some(tilted), tilted),
            (Vec3::Y, None, Vec3::Z),
            (Vec3::Y, Some(Vec3::Y), Vec3::Z),
        ] {
            let plane = start_plane(Vec3::new(1.0, 2.0, 3.0), along * 5.0, normal).unwrap();
            assert!((plane.y - y).len() < 1e-12, "{along:?}: {:?}", plane.y);
            assert!((plane.normal() - along).len() < 1e-12, "{along:?}");
        }
        assert!(start_plane(Vec3::ZERO, Vec3::ZERO, None).is_none());
        // A steep path, up or down, either way about: the upper side is up, and as far up as the
        // path lets it be, the sine of its slope from the vertical.
        for along in [
            Vec3::new(0.0, 0.3, 0.95),
            Vec3::new(0.0, -0.3, 0.95),
            Vec3::new(0.0, 0.3, -0.95),
            Vec3::new(0.0, -0.3, -0.95),
        ] {
            let plane = start_plane(Vec3::ZERO, along, None).unwrap();
            let up = 0.3 / along.len();
            assert!((plane.y.z - up).abs() < 1e-12, "{along:?}: {:?}", plane.y);
            assert!((plane.normal() - along * (1.0 / along.len())).len() < 1e-12);
        }
    }
}
