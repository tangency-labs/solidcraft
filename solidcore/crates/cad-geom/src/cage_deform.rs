//! Deforms the controls of a cage along an axis, more and more over a stretch of it. Plain maths on
//! points; which controls move, and how a symmetric cage keeps its symmetry
//! ([`crate::cage_symmetry::with_images`]), is the caller's.
use cad_values::Vec3;

use crate::path::rotate_about;
use crate::symmetry::MirrorPlane;
use crate::vec_geom::{EPS, Vec3Geom};
use crate::vector::reach_along;

/// The stretch of an axis over which a deformation grows evenly: nothing of it before `from`, all of
/// it at `to`, and past `to` everything goes on rigidly. `to` may lie below `from`; the deformation
/// then grows against the axis's direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisStretch {
    origin: Vec3,
    direction: Vec3,
    from: f64,
    to: f64,
}

impl AxisStretch {
    /// The stretch from `from` to `to`, measured from `origin` along `direction`, made unit here.
    /// `None` for a direction of no length, for numbers that are not finite, and for two ends no
    /// farther apart than [`EPS`].
    #[must_use]
    pub fn new(origin: Vec3, direction: Vec3, from: f64, to: f64) -> Option<Self> {
        let direction = direction.normalized()?;
        let length = (to - from).abs();
        (origin.is_finite() && length.is_finite() && length > EPS).then_some(Self {
            origin,
            direction,
            from,
            to,
        })
    }

    /// The part of the deformation `p` takes, 0 to 1.
    fn share(&self, p: Vec3) -> f64 {
        let along = self.direction.dot(p - self.origin);
        ((along - self.from) / (self.to - self.from)).clamp(0.0, 1.0)
    }

    /// `p` twisted about the axis: turned by its part of `angle` (radians, right-handed about the
    /// direction, also where the stretch runs against it). A point before the stretch is returned
    /// as it is.
    #[must_use]
    pub fn twisted(&self, p: Vec3, angle: f64) -> Vec3 {
        let share = self.share(p);
        if share == 0.0 {
            return p;
        }
        rotate_about(p, self.origin, self.direction, angle * share)
    }
}

/// The stretch of an axis that `points` lie along, from where a deformation of them begins to where
/// it ends, measured from `origin` along `direction` (any length): the lower end first. Where
/// `mirror` stands square to the axis a deformation grows away from it, and the other side mirrors
/// it: points on both sides begin at the plane and end at the upper end, points on the lower side
/// begin at their upper end. `None` without points, for a direction of no
/// length and for numbers that are not finite.
#[must_use]
pub fn stretch_along(
    points: &[Vec3],
    origin: Vec3,
    direction: Vec3,
    mirror: Option<&MirrorPlane>,
) -> Option<[f64; 2]> {
    let direction = direction.normalized()?;
    let points: Vec<[f64; 3]> = points.iter().map(|&p| (p - origin).into()).collect();
    let reach = reach_along(&points, direction.into())?;
    let middle = mirror
        .filter(|plane| plane.normal().cross(direction).len() <= EPS)
        .map(|plane| -plane.height(origin) * plane.normal().dot(direction).signum());
    Some(match middle {
        Some(middle) if reach.far <= middle + EPS => [reach.far, reach.near],
        Some(middle) => [middle.max(reach.near), reach.far],
        None => [reach.near, reach.far],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(p: Vec3, at: [f64; 3]) -> bool {
        p.dist(at.into()) < 1e-12
    }

    /// 90 degrees from z = 0 to z = 40: half way up a point turns by 45 degrees, to 10 / √2 =
    /// 7.0711 mm along both axes; past the end by the whole angle, before the start by none.
    #[test]
    fn a_twist_grows_evenly_and_goes_on_rigidly() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let up = AxisStretch::new(Vec3::ZERO, Vec3::Z * 3.0, 0.0, 40.0).unwrap();
        let half = 10.0 / 2.0_f64.sqrt();
        for (p, turned) in [
            ([10.0, 0.0, -5.0], [10.0, 0.0, -5.0]),
            ([10.0, 0.0, 20.0], [half, half, 20.0]),
            ([10.0, 0.0, 40.0], [0.0, 10.0, 40.0]),
            ([10.0, 0.0, 50.0], [0.0, 10.0, 50.0]),
            ([0.0, 0.0, 30.0], [0.0, 0.0, 30.0]),
        ] {
            let got = up.twisted(p.into(), quarter);
            assert!(near(got, turned), "{p:?} went to {got:?}");
        }
        // Backwards the lower end takes the whole angle, and the sense stays: x turns towards y.
        let down = AxisStretch::new(Vec3::ZERO, Vec3::Z, 40.0, 0.0).unwrap();
        for (p, turned) in [
            ([10.0, 0.0, 45.0], [10.0, 0.0, 45.0]),
            ([10.0, 0.0, 20.0], [half, half, 20.0]),
            ([10.0, 0.0, -5.0], [0.0, 10.0, -5.0]),
        ] {
            let got = down.twisted(p.into(), quarter);
            assert!(near(got, turned), "{p:?} went to {got:?}");
        }
    }

    /// The axis x = 5, z = 1 along -y, measured from y = 2: y = -8 is at 10, half of 0 to 20. A
    /// quarter turn there about -y takes +z to -x, so 180 degrees at the end are 90 at half way.
    #[test]
    fn a_twist_turns_about_any_axis_and_measures_from_its_origin() {
        let axis = AxisStretch::new(
            Vec3::new(5.0, 2.0, 1.0),
            Vec3::new(0.0, -1.0, 0.0),
            0.0,
            20.0,
        )
        .unwrap();
        let got = axis.twisted(Vec3::new(5.0, -8.0, 4.0), std::f64::consts::PI);
        assert!(near(got, [2.0, -8.0, 1.0]), "{got:?}");
    }

    #[test]
    fn a_stretch_needs_two_ends_and_a_direction() {
        let new = |direction, from, to| AxisStretch::new(Vec3::ZERO, direction, from, to);
        assert_eq!(new(Vec3::Z, 7.0, 7.0), None);
        assert_eq!(new(Vec3::Z, f64::NAN, 7.0), None);
        assert_eq!(new(Vec3::Z, 0.0, f64::INFINITY), None);
        assert_eq!(new(Vec3::ZERO, 0.0, 7.0), None);
        assert_eq!(
            AxisStretch::new(Vec3::X * f64::NAN, Vec3::Z, 0.0, 7.0),
            None
        );
    }

    /// Points at x = -30, 10 and 50, measured from x = 4: -34 to 46. A mirror at x = 10 stands at 6,
    /// whichever way its normal or the axis points; one along the axis, at the lower end or below it
    /// changes nothing, and with one at the upper end or above it the stretch runs down.
    #[test]
    fn the_stretch_of_points_starts_at_a_mirror_across_it() {
        let points = [-30.0, 10.0, 50.0].map(|x| Vec3::new(x, 1.0, 2.0));
        let origin = Vec3::new(4.0, 0.0, 0.0);
        let along = |direction, mirror: Option<MirrorPlane>| {
            stretch_along(&points, origin, direction, mirror.as_ref()).unwrap()
        };
        let plane = |normal, x| MirrorPlane::through(Vec3::X * x, normal);
        assert_eq!(along(Vec3::X * 2.0, None), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, 10.0)), [6.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(-Vec3::X, 10.0)), [6.0, 46.0]);
        assert_eq!(along(-Vec3::X, plane(Vec3::X, 10.0)), [-6.0, 34.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::Y, 0.0)), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, -30.0)), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, -50.0)), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, 50.0)), [46.0, -34.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, 60.0)), [46.0, -34.0]);
        assert_eq!(stretch_along(&[], origin, Vec3::X, None), None);
        assert_eq!(stretch_along(&points, origin, Vec3::ZERO, None), None);
    }
}
