//! How a plane lies against a wall that bends one way ([`against_wall`]): a pin, a bore, a ball.

use cad_values::{Plane, Vec3};

use crate::prelude::*;

/// A plane beside a wall that is round or hollow all round one of its points. Of the planes square
/// to the same direction there is one that touches the wall and has all of it on one side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// The unit normal of the planes, to the side of the touching one the wall lies on.
    pub toward: Vec3,
    /// How far along `toward` the plane is past the touching one, cutting the wall; negative in
    /// front of it, clear of the wall.
    pub past: f64,
}

impl Touch {
    /// The move that takes the plane back to `margin` in front of the touching one; none for a
    /// plane that is there or further in front already.
    #[must_use]
    pub fn back(&self, margin: f64) -> Vec3 {
        self.toward * -(self.past + margin).max(0.0)
    }
}

/// How `plane` lies against the wall that goes through `at` with the unit normal `out`, out of the
/// material, and bends there by `bends`: the two principal curvatures, positive where the wall is
/// round, each with its unit direction. A curvature within `flat` of 0 counts as none.
///
/// The touching point is found on the wall as it bends at `at`: along an arc of radius r, where
/// `out` leans from the planes' normal by the angle t, it lies r (1 - cos t) higher than `at`. That
/// is exact on a cylinder and a ball, and to second order in t elsewhere. A wall that leans in a
/// direction it does not bend in cuts every plane, which reads as a large [`Touch::past`].
///
/// `None` for a wall that is flat or a saddle at `at`, or stands square to the plane there.
#[must_use]
pub fn against_wall(
    plane: &Plane,
    at: Vec3,
    out: Vec3,
    bends: [(f64, Vec3); 2],
    flat: f64,
) -> Option<Touch> {
    let round = match (
        bends.iter().any(|(k, _)| *k > flat),
        bends.iter().any(|(k, _)| *k < -flat),
    ) {
        (true, false) => true,
        (false, true) => false,
        _ => return None,
    };
    let normal = plane.normal();
    let lean = normal.dot(out);
    if lean.abs() < 1e-9 {
        return None;
    }
    // The wall falls away from the touching plane against `out` where it is round.
    let toward = if (lean > 0.0) == round {
        -normal
    } else {
        normal
    };
    // (1 - cos t) r = sin² t / (1 + cos t) r, which keeps its digits at a small angle.
    let rise: f64 = bends
        .iter()
        .map(|(k, dir)| {
            let along = normal.dot(*dir);
            along * along / (k.abs().max(flat) * (1.0 + lean.abs()))
        })
        .sum();
    let past = (plane.origin - at).dot(toward) + rise;
    let told = past.is_finite() && bends.iter().all(|(k, _)| k.is_finite());
    told.then_some(Touch { toward, past })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    const FLAT: f64 = 1e-9;

    /// A wall of radius 5 about the Z axis at the angle `t` from +Y, and planes square to Y. The
    /// touching one is y = 5 for a pin and for a bore; the wall lies toward -Y from it. So a plane
    /// at y = 5 - d is d past it, wherever on the near half the point is.
    #[test]
    fn a_plane_is_as_far_past_a_round_wall_from_every_point_of_it() {
        for t in [0.0f64, 1e-7, 0.01, 0.3, -1.0, 1.5] {
            let (s, c) = (t.det_sin(), t.det_cos());
            let (at, radial) = (Vec3::new(5.0 * s, 5.0 * c, 7.0), Vec3::new(s, c, 0.0));
            let around = Vec3::new(c, -s, 0.0);
            for d in [-3.0, -1e-5, 0.0, 1e-5, 0.05, 2.0] {
                for facing in [Vec3::Y, -Vec3::Y] {
                    let plane = Plane::from_normal(Vec3::new(40.0, 5.0 - d, -9.0), facing).unwrap();
                    for (out, k) in [(radial, 0.2), (-radial, -0.2)] {
                        for bends in [[(k, around), (0.0, Vec3::Z)], [(0.0, Vec3::Z), (k, around)]]
                        {
                            let got = against_wall(&plane, at, out, bends, FLAT).unwrap();
                            assert!((got.past - d).abs() < 1e-12, "{t} {d} {k}: {got:?}");
                            assert!((got.toward + Vec3::Y).len() < 1e-15, "{t} {d} {k}: {got:?}");
                            let moved = plane.origin + got.back(1e-6);
                            let want = if d > -1e-6 { 5.0 + 1e-6 } else { 5.0 - d };
                            assert!((moved.y - want).abs() < 1e-12, "{t} {d}: {moved:?}");
                        }
                    }
                }
            }
        }
    }

    /// A ball of radius 3 at the origin: from the point at the angle `t` off the pole the pole
    /// is 3 (1 - cos t) higher, whichever way the point is and however the directions are turned.
    #[test]
    fn the_pole_of_a_ball_is_found_from_a_point_beside_it() {
        for t in [0.02f64, 0.7] {
            for turn in [0.0f64, 0.4, 2.0] {
                let (s, c) = (t.det_sin(), t.det_cos());
                let out = Vec3::new(s * turn.det_cos(), s * turn.det_sin(), c);
                let frame = Plane::from_normal(out * 3.0, out).unwrap();
                let bends = [(1.0 / 3.0, frame.x), (1.0 / 3.0, frame.y)];
                let level = Plane::from_normal(out * 3.0, Vec3::Z).unwrap();
                let got = against_wall(&level, out * 3.0, out, bends, FLAT).unwrap();
                assert!(
                    (got.past - 3.0 * (1.0 - c)).abs() < 1e-14,
                    "{t} {turn}: {got:?}"
                );
                assert_eq!(got.toward, -level.normal(), "{t} {turn}");
            }
        }
    }

    /// A pin that leans 0.01 along its own axis from the plane is cut by it however near its point
    /// is: the plane has no wall all on one side. A flat wall, a saddle and a wall square to the
    /// plane have no side at all.
    #[test]
    fn a_wall_the_plane_cuts_or_that_has_no_side_is_told() {
        let lean = 0.01f64;
        let level = Plane::from_normal(Vec3::ZERO, Vec3::Z).unwrap();
        let out = Vec3::new(lean.det_sin(), 0.0, lean.det_cos());
        let along = Vec3::new(lean.det_cos(), 0.0, -lean.det_sin());
        let pin = [(0.2, Vec3::Y), (0.0, along)];
        let past = against_wall(&level, Vec3::ZERO, out, pin, FLAT)
            .unwrap()
            .past;
        assert!(past > 1e4, "{past}");
        let none = |out, bends| against_wall(&level, Vec3::ZERO, out, bends, FLAT);
        assert_eq!(none(Vec3::Z, [(0.0, Vec3::X), (0.0, Vec3::Y)]), None);
        assert_eq!(none(Vec3::Z, [(0.2, Vec3::X), (-0.1, Vec3::Y)]), None);
        assert_eq!(none(Vec3::X, [(0.2, Vec3::Y), (0.0, Vec3::Z)]), None);
        assert_eq!(none(Vec3::Z, [(f64::NAN, Vec3::X), (0.2, Vec3::Y)]), None);
    }
}
