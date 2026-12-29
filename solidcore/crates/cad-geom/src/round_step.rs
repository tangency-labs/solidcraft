//! How coarsely a mesh goes round: the angle a facet's side turns about an axis, how far the side
//! stands off the round surface, and how long it is. A mesher keeps one of the three for a whole
//! part, so together they tell a facet of a round face from a flat face whose corners happen to be
//! on one.

use crate::analytic::Analytic;
use crate::det;
use crate::vector::{cross, dot, length as norm};
use cad_values::Vec3;

/// A step round an axis, or the most of several, each figure for itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoundStep {
    /// The angle turned about the axis, radians.
    pub turn: f64,
    /// How far the middle of the side is from the surface its ends are on.
    pub height: f64,
    /// How far apart the ends are round the axis (their distance along it and out from it left out).
    pub length: f64,
}

impl RoundStep {
    /// The larger of each figure.
    #[must_use]
    pub fn most(self, other: RoundStep) -> RoundStep {
        RoundStep {
            turn: self.turn.max(other.turn),
            height: self.height.max(other.height),
            length: self.length.max(other.length),
        }
    }
}

/// The most a side of `facets`, whose corners are on the cylinder or cone `on`, turns round it,
/// stands off it and runs round it. Nothing on another surface.
#[must_use]
pub fn coarsest_step(facets: impl IntoIterator<Item = [[f64; 3]; 3]>, on: &Analytic) -> RoundStep {
    let Some((origin, axis)) = line_of(on) else {
        return RoundStep::default();
    };
    let mut most = RoundStep::default();
    for (a, b) in facets.into_iter().flat_map(sides) {
        let (turn, length) = round(place(a, origin, axis).1, place(b, origin, axis).1, axis);
        let middle = (Vec3::from(a) + Vec3::from(b)) * 0.5;
        let height = on.signed_distance(middle.into()).abs();
        most = most.most(RoundStep {
            turn,
            height,
            length,
        });
    }
    most
}

/// The finest steps of the circles that `facets` have round the axis of the cylinder or cone `on`,
/// but for those on `on` itself: of the sides with both ends at one height and one radius within
/// `tol`, those that turn no more than `alike` times as far as the least does, the most of their
/// figures. Nothing where there is no such side.
#[must_use]
pub fn finest_circles(
    facets: impl IntoIterator<Item = [[f64; 3]; 3]>,
    on: &Analytic,
    tol: f64,
    alike: f64,
) -> RoundStep {
    let Some((origin, axis)) = line_of(on) else {
        return RoundStep::default();
    };
    let steps: Vec<RoundStep> = facets
        .into_iter()
        .flat_map(sides)
        .filter_map(|(a, b)| {
            let ((h, u), (k, v)) = (place(a, origin, axis), place(b, origin, axis));
            let (r, q) = (norm(u), norm(v));
            let circle = (h - k).abs() <= tol && (r - q).abs() <= tol && r > tol;
            let (turn, length) = round(u, v, axis);
            (circle && turn > 0.0 && on.signed_distance(a).abs() > tol).then(|| RoundStep {
                turn,
                height: r * (1.0 - det::cos(0.5 * turn)),
                length,
            })
        })
        .collect();
    let finest = steps.iter().map(|s| s.turn).fold(f64::INFINITY, f64::min);
    steps
        .into_iter()
        .filter(|s| s.turn <= alike * finest)
        .fold(RoundStep::default(), RoundStep::most)
}

/// The line a cylinder or cone is round: a point on it and its direction.
fn line_of(on: &Analytic) -> Option<([f64; 3], [f64; 3])> {
    match *on {
        Analytic::Cylinder { axis, point, .. } => Some((point, axis)),
        Analytic::Cone { axis, apex, .. } => Some((apex, axis)),
        Analytic::Plane { .. } | Analytic::Sphere { .. } | Analytic::Torus { .. } => None,
    }
}

fn sides([a, b, c]: [[f64; 3]; 3]) -> [([f64; 3], [f64; 3]); 3] {
    [(a, b), (b, c), (c, a)]
}

/// The height of `p` along the unit `axis` from `origin`, and the way out to it from that line.
fn place(p: [f64; 3], origin: [f64; 3], axis: [f64; 3]) -> (f64, [f64; 3]) {
    let d = Vec3::from(p) - Vec3::from(origin);
    let h = dot(d.into(), axis);
    (h, (d - Vec3::from(axis) * h).into())
}

/// The angle between the ways `u` and `v` out from the unit `axis`, and how far apart their ends
/// are round it: the chord of that angle at the mean of their lengths (geometric). Nothing for an
/// end on the axis.
fn round(u: [f64; 3], v: [f64; 3], axis: [f64; 3]) -> (f64, f64) {
    let (r, q) = (norm(u), norm(v));
    if r * q <= 0.0 {
        return (0.0, 0.0);
    }
    let turn = det::atan2(dot(cross(u, v), axis).abs(), dot(u, v));
    (turn, 2.0 * (r * q).sqrt() * det::sin(0.5 * turn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// The facets between two circles round z, `n` steps round.
    fn band(n: u32, [(low, r), (high, q)]: [(f64, f64); 2]) -> Vec<[[f64; 3]; 3]> {
        let at = |i: u32, r: f64, z: f64| {
            let a = TAU * f64::from(i) / f64::from(n);
            [r * det::cos(a), r * det::sin(a), z]
        };
        (0..n)
            .flat_map(|i| {
                let (a, b) = (at(i, r, low), at(i + 1, r, low));
                let (c, d) = (at(i + 1, q, high), at(i, q, high));
                [[a, b, c], [a, c, d]]
            })
            .collect()
    }

    fn cylinder(radius: f64) -> Analytic {
        Analytic::Cylinder {
            axis: [0.0, 0.0, 1.0],
            point: [0.0, 0.0, -3.0],
            radius,
        }
    }

    fn near(got: RoundStep, turn: f64, height: f64, length: f64) {
        let off = [got.turn - turn, got.height - height, got.length - length];
        assert!(off.iter().all(|d| d.abs() < 1e-12), "{got:?}");
    }

    /// A hexagon's sides turn 60 degrees, are as long as its radius and stand `r (1 - √3 / 2)` off.
    #[test]
    fn a_hexagon_steps_by_its_sides() {
        let got = coarsest_step(band(6, [(0.0, 10.0), (4.0, 10.0)]), &cylinder(10.0));
        near(got, TAU / 6.0, 10.0 * (1.0 - 0.75f64.sqrt()), 10.0);
    }

    /// On a cone the wider circle's sides are the longest.
    #[test]
    fn a_cone_steps_by_its_wider_circle() {
        let cone = Analytic::Cone {
            axis: [0.0, 0.0, 1.0],
            apex: [0.0, 0.0, 0.0],
            half_angle: std::f64::consts::FRAC_PI_4,
        };
        let got = coarsest_step(band(8, [(5.0, 5.0), (9.0, 9.0)]), &cone);
        let half = TAU / 16.0;
        assert!((got.turn - TAU / 8.0).abs() < 1e-12, "{got:?}");
        assert!(
            (got.length - 18.0 * det::sin(half)).abs() < 1e-12,
            "{got:?}"
        );
    }

    /// The bore's 24 steps tell, not the flats' own circle nor the coarser one of 5 steps.
    #[test]
    fn the_finest_circle_beside_a_nut() {
        let mut facets = band(6, [(0.0, 10.0), (4.0, 10.0)]);
        facets.extend(band(24, [(0.0, 4.0), (4.0, 4.0)]));
        facets.extend(band(5, [(4.0, 7.0), (6.0, 7.0)]));
        let half = TAU / 48.0;
        let got = finest_circles(facets, &cylinder(10.0), 1e-6, 1.25);
        near(
            got,
            2.0 * half,
            4.0 * (1.0 - det::cos(half)),
            8.0 * det::sin(half),
        );
    }

    #[test]
    fn nothing_to_tell_by() {
        let hexagon = band(6, [(0.0, 10.0), (4.0, 10.0)]);
        let none = RoundStep::default();
        assert_eq!(
            finest_circles(hexagon.clone(), &cylinder(10.0), 1e-6, 1.25),
            none
        );
        let plane = Analytic::Plane {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
        };
        assert_eq!(coarsest_step(hexagon, &plane), none);
    }
}
