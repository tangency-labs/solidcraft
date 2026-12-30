//! Directions square to an edge of a face, or to a curve on one: the ones a strip leaving the edge
//! at an angle turns between (a ruled surface, a law extension), and the ones to either side of the
//! curve in the face; and the way round a sketch's curves turn about a line of it.

use cad_values::{Plane, Vec2, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// The directions a strip leaving an edge turns between: `zero` at no angle and `quarter` a quarter
/// turn on. Both are unit, square to the edge and to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripTurn {
    /// The unit way at no angle.
    pub zero: Vec3,
    /// The unit way a quarter turn on.
    pub quarter: Vec3,
}

impl StripTurn {
    /// The turn about an edge running along `along` (unit), from `reference` square to the edge
    /// towards the side `toward` lies on. `None` where the reference runs along the edge.
    #[must_use]
    pub fn new(along: Vec3, reference: Vec3, toward: Vec3) -> Option<Self> {
        let zero = (reference - along * reference.dot(along)).normalized()?;
        let quarter = along.cross(zero);
        Some(Self {
            zero,
            quarter: if quarter.dot(toward) < 0.0 {
                quarter * -1.0
            } else {
                quarter
            },
        })
    }

    /// The unit direction at `angle` (radians).
    #[must_use]
    pub fn at(&self, angle: f64) -> Vec3 {
        self.zero * angle.det_cos() + self.quarter * angle.det_sin()
    }

    /// The same directions on the other side of the edge.
    #[must_use]
    pub fn reversed(&self) -> Self {
        Self {
            zero: self.zero * -1.0,
            quarter: self.quarter * -1.0,
        }
    }

    /// The turn read the other way: from the quarter back to the start. The direction at `angle`
    /// is this one's at a quarter turn less `angle`.
    #[must_use]
    pub fn from_quarter(&self) -> Self {
        Self {
            zero: self.quarter,
            quarter: self.zero,
        }
    }
}

/// The unit direction to the left of a curve running along `along`, seen with `normal` pointing up,
/// in the plane square to `normal`. `None` where the curve runs along the normal.
#[must_use]
pub fn left_of(along: Vec3, normal: Vec3) -> Option<Vec3> {
    normal.cross(along).normalized()
}

/// [`left_of`] a curve on a surface whose first derivatives there are `su` and `sv`: the normal is
/// theirs. `None` too where they run along each other.
#[must_use]
pub fn left_on_surface(along: Vec3, su: Vec3, sv: Vec3) -> Option<Vec3> {
    left_of(along, su.cross(sv))
}

/// The place in `normals` (unit, where known) of the one turned least from the unit `like`, the last
/// of equal ones. `None` for an empty list.
#[must_use]
pub fn most_alike(normals: impl IntoIterator<Item = Option<Vec3>>, like: Vec3) -> Option<usize> {
    normals
        .into_iter()
        .map(|n| n.map_or(f64::NEG_INFINITY, |n| n.dot(like)))
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The unit way of a line running along `dir` on `plane`, on the plane and in the model. `None` for
/// one with no direction.
#[must_use]
pub fn line_on_plane(plane: &Plane, dir: Vec2) -> Option<(Vec2, Vec3)> {
    let d = dir.normalized()?;
    Some((d, plane.dir_to_world(d).normalized()?))
}

/// The axis about which a positive angle turns the curve through `points` of `plane` toward the
/// plane's normal: `axis`, the way in the model of the plane's line through `origin` along the unit
/// `d`, or its reverse. The point farthest from the line fixes it. `None` where the curve lies on the
/// line.
#[must_use]
pub fn turning_axis(
    plane: &Plane,
    points: &[Vec2],
    origin: Vec2,
    d: Vec2,
    axis: Vec3,
) -> Option<Vec3> {
    let side = |p: Vec2| d.cross(p - origin);
    let far = points
        .iter()
        .copied()
        .max_by(|a, c| side(*a).abs().total_cmp(&side(*c).abs()))
        .filter(|p| side(*p).abs() >= 1e-7)?;
    let arm = plane.to_world(far) - plane.to_world(origin);
    Some(if axis.cross(arm).dot(plane.normal()) < 0.0 {
        axis * -1.0
    } else {
        axis
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-12
    }

    /// An edge along y whose face lies at x < 0 facing up: no angle is the normal, a quarter turn
    /// on leaves the face; the reverse is the other side of both.
    #[test]
    fn a_strip_turns_from_its_reference_away_from_the_face() {
        for along in [Vec3::Y, Vec3::Y * -1.0] {
            let turn = StripTurn::new(along, Vec3::new(0.0, 3.0, 2.0), Vec3::X).unwrap();
            assert!(
                near(turn.zero, Vec3::Z) && near(turn.quarter, Vec3::X),
                "{turn:?}"
            );
            let (s, c) = (0.5, 0.75f64.sqrt());
            assert!(near(turn.at(30f64.to_radians()), Vec3::new(s, 0.0, c)));
            assert!(near(
                turn.reversed().at(30f64.to_radians()),
                Vec3::new(-s, 0.0, -c)
            ));
            // From the face's own direction, 30 degrees up to its normal.
            assert!(near(
                turn.from_quarter().at(30f64.to_radians()),
                Vec3::new(c, 0.0, s)
            ));
        }
        assert_eq!(StripTurn::new(Vec3::Y, Vec3::Y, Vec3::X), None);
    }

    #[test]
    fn left_of_a_curve_is_seen_from_its_normal() {
        assert!(near(left_of(Vec3::X, Vec3::Z).unwrap(), Vec3::Y));
        assert!(near(
            left_of(Vec3::X, Vec3::Z * -2.0).unwrap(),
            Vec3::Y * -1.0
        ));
        assert_eq!(left_of(Vec3::Z, Vec3::Z), None);
        assert!(near(
            left_on_surface(Vec3::X, Vec3::X * 2.0, Vec3::Y).unwrap(),
            Vec3::Y
        ));
        assert_eq!(left_on_surface(Vec3::X, Vec3::X, Vec3::X), None);
    }

    #[test]
    fn the_normal_turned_least_is_found() {
        let n = [
            Some(Vec3::X),
            None,
            Some(Vec3::new(0.6, 0.8, 0.0)),
            Some(Vec3::Z),
        ];
        assert_eq!(most_alike(n, Vec3::Y), Some(2));
        assert_eq!(most_alike([None, None], Vec3::Y), Some(1));
        assert_eq!(most_alike([], Vec3::Y), None);
    }

    /// Points on either side of the line turn toward the normal about opposite axes.
    #[test]
    fn a_curve_turns_toward_the_normal_whichever_side_of_the_axis_it_lies() {
        let (d, axis) = line_on_plane(&Plane::XY, Vec2::new(0.0, 5.0)).unwrap();
        assert!(near(axis, Vec3::Y) && (d - Vec2::new(0.0, 1.0)).len() < 1e-12);
        for (x, want) in [(3.0, Vec3::Y * -1.0), (-3.0, Vec3::Y)] {
            let points = [Vec2::new(1.0, 0.0), Vec2::new(1.0 + x, 4.0)];
            let turned = turning_axis(&Plane::XY, &points, Vec2::new(1.0, 0.0), d, axis).unwrap();
            assert!(near(turned, want), "{x}: {turned:?}");
        }
        let on = [Vec2::new(1.0, -2.0), Vec2::new(1.0, 7.0)];
        assert_eq!(
            turning_axis(&Plane::XY, &on, Vec2::new(1.0, 0.0), d, axis),
            None
        );
        assert_eq!(line_on_plane(&Plane::XY, Vec2::ZERO), None);
    }
}
