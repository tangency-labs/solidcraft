//! Shared geometry of a sheet's round and the walls it runs into.
//!
//! Not upstream (SolidCraft's sheet metal reading).

use cad_values::{Vec2, Vec3};

use crate::rigid::Rigid3;
use crate::vec_geom::Vec3Geom;

/// Whether the edge from `start` to `end` runs along the unit direction `axis`, either way: the
/// sine of the angle between them is at most `sine`. `None` when the edge has no length.
#[must_use]
pub fn runs_along(start: Vec3, end: Vec3, axis: Vec3, sine: f64) -> Option<bool> {
    Some((end - start).normalized()?.cross(axis).len() <= sine)
}

/// Whether the edge from `start` over `middle` to `end` is straight there and runs along the unit
/// direction `axis`, either way: the sine of the angle between `axis` and each half is at most
/// `sine`. `None` when a half has no length.
#[must_use]
pub fn straight_along(start: Vec3, middle: Vec3, end: Vec3, axis: Vec3, sine: f64) -> Option<bool> {
    Some(runs_along(start, middle, axis, sine)? && runs_along(middle, end, axis, sine)?)
}

/// The unit direction of the line that planes of the normals `a` and `b` fold along. `None` when
/// they are parallel.
#[must_use]
pub fn fold_of(a: Vec3, b: Vec3) -> Option<Vec3> {
    a.cross(b).normalized()
}

/// Whether two panels, each a point of it and its outward unit normal, face each other across the
/// corner between them, as the insides of a bend do: each point lies in front of the other panel
/// by more than `tol`.
#[must_use]
pub fn face_each_other(a: (Vec3, Vec3), b: (Vec3, Vec3), tol: f64) -> bool {
    (a.0 - b.0).dot(b.1) > tol && (b.0 - a.0).dot(a.1) > tol
}

/// The unit direction halfway between the unit directions `a` and `b`. `None` when they are
/// opposite.
#[must_use]
pub fn halfway(a: Vec3, b: Vec3) -> Option<Vec3> {
    (a + b).normalized()
}

/// The linear map of a round's chart (length along the axis, angle about it) that takes one angle
/// to another at each of two places, and keeps every length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleSpread {
    from: f64,
    to: f64,
    rate: f64,
}

impl AngleSpread {
    /// The map that takes the angle `a.0` to `a.1` and `b.0` to `b.1`. `None` when `a.0` and `b.0`
    /// are one angle, or a part is not finite.
    #[must_use]
    pub fn new(a: (f64, f64), b: (f64, f64)) -> Option<AngleSpread> {
        let rate = (b.1 - a.1) / (b.0 - a.0);
        (rate.is_finite() && a.0.is_finite() && a.1.is_finite()).then_some(AngleSpread {
            from: a.0,
            to: a.1,
            rate,
        })
    }

    /// Where the chart's point `c` goes.
    #[must_use]
    pub fn at(&self, c: Vec2) -> Vec2 {
        Vec2::new(c.x, self.to + (c.y - self.from) * self.rate)
    }
}

/// The farthest that the motions `was` and `is` put a point of the box from `lo` to `hi` apart. How
/// far apart they put a point is a convex function of it, so it is greatest at a corner.
#[must_use]
pub fn farthest_apart(was: &Rigid3, is: &Rigid3, lo: Vec3, hi: Vec3) -> f64 {
    [lo.x, hi.x]
        .into_iter()
        .flat_map(|x| [lo.y, hi.y].map(|y| (x, y)))
        .flat_map(|(x, y)| [lo.z, hi.z].map(|z| Vec3::new(x, y, z)))
        .map(|p| was.point(p).dist(is.point(p)))
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edge_runs_along_an_axis_either_way() {
        let along = |end: Vec3| runs_along(Vec3::ZERO, end, Vec3::Z, 1e-6);
        assert_eq!(along(Vec3::new(0.0, 0.0, 5.0)), Some(true));
        assert_eq!(along(Vec3::new(0.0, 0.0, -5.0)), Some(true));
        assert_eq!(along(Vec3::new(0.0, 0.1, 5.0)), Some(false));
        assert_eq!(along(Vec3::ZERO), None);
    }

    #[test]
    fn an_edge_that_bows_off_its_chord_is_not_straight_along_it() {
        let along = |middle: Vec3| {
            straight_along(Vec3::ZERO, middle, Vec3::new(0.0, 0.0, 6.0), Vec3::Z, 1e-6)
        };
        assert_eq!(along(Vec3::new(0.0, 0.0, 3.0)), Some(true));
        assert_eq!(along(Vec3::new(0.0, 0.01, 3.0)), Some(false));
        assert_eq!(along(Vec3::ZERO), None);
    }

    #[test]
    fn the_insides_of_a_bend_face_each_other_and_its_outsides_do_not() {
        assert_eq!(fold_of(Vec3::X, Vec3::Y), Some(Vec3::Z));
        assert_eq!(fold_of(Vec3::X, -Vec3::X), None);
        // The floor y = 0 and the wall x = 0, seen from the quarter between them and from behind.
        let (floor, wall) = (Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 5.0, 0.0));
        assert!(face_each_other((floor, Vec3::Y), (wall, Vec3::X), 1e-6));
        assert!(!face_each_other((floor, -Vec3::Y), (wall, -Vec3::X), 1e-6));
        // Two panels of one plane.
        assert!(!face_each_other(
            (floor, Vec3::Y),
            (Vec3::ZERO, Vec3::Y),
            1e-6
        ));
    }

    #[test]
    fn halfway_lies_between_two_directions() {
        let mid = halfway(Vec3::X, Vec3::Y).unwrap();
        assert!((mid.dot(Vec3::X) - mid.dot(Vec3::Y)).abs() < 1e-15);
        assert!((mid.len() - 1.0).abs() < 1e-15);
        assert_eq!(halfway(Vec3::X, -Vec3::X), None);
    }

    #[test]
    fn an_angle_spread_takes_both_ends_where_asked_and_keeps_lengths() {
        let map = AngleSpread::new((1.0, 1.5), (3.0, 2.5)).unwrap();
        assert_eq!(map.at(Vec2::new(7.0, 1.0)), Vec2::new(7.0, 1.5));
        assert_eq!(map.at(Vec2::new(7.0, 3.0)), Vec2::new(7.0, 2.5));
        assert_eq!(map.at(Vec2::new(-2.0, 2.0)), Vec2::new(-2.0, 2.0));
        assert_eq!(AngleSpread::new((1.0, 1.0), (1.0, 2.0)), None);
    }

    #[test]
    fn a_surface_frame_runs_along_the_way_and_faces_out() {
        let frame = Rigid3::on_surface(Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 0.0, 0.0), Vec3::Z);
        let frame = frame.unwrap();
        assert_eq!((frame.x, frame.y, frame.z), (Vec3::X, Vec3::Y, Vec3::Z));
        assert_eq!(frame.shift, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(Rigid3::on_surface(Vec3::ZERO, Vec3::ZERO, Vec3::Z), None);
        assert_eq!(Rigid3::on_surface(Vec3::ZERO, Vec3::Z, Vec3::Z), None);
    }

    #[test]
    fn a_box_is_moved_farthest_at_a_corner() {
        // A quarter turn about Z takes a point its distance from Z times the root of 2.
        let turned = Rigid3::frame(Vec3::ZERO, Vec3::Y, -Vec3::X).unwrap();
        let (lo, hi) = (Vec3::new(-1.0, 0.0, 5.0), Vec3::new(3.0, 4.0, 9.0));
        let far = farthest_apart(&Rigid3::IDENTITY, &turned, lo, hi);
        assert!((far - 5.0 * 2f64.sqrt()).abs() < 1e-12, "{far}");
        assert_eq!(farthest_apart(&turned, &turned, lo, hi), 0.0);
    }

    #[test]
    fn farthest_off_bounds_how_far_two_motions_part_a_point() {
        let turned = Rigid3::frame(Vec3::new(0.0, 0.0, 1.0), Vec3::Y, -Vec3::X).unwrap();
        let far = turned.farthest_off(&Rigid3::IDENTITY, 10.0);
        for p in [Vec3::X, Vec3::Y, Vec3::Z] {
            assert!((turned.point(p * 10.0) - p * 10.0).len() <= far);
        }
        assert_eq!(turned.farthest_off(&turned, 10.0), 0.0);
    }
}
