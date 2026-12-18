//! Where a dimension drawn over the model puts its marks: the line in the model, and its handle
//! and grips on the screen. Points in the model are `[x, y, z]`; points on the screen `[x, y]`.

use crate::vec_geom::Vec2Geom;
use crate::vector::{EFF_ZERO_SQ, dot, non_negative_sqrt, scaled, sub, unit};
use cad_values::Vec2;
use std::f64::consts::TAU;

/// The unit direction from `inner` out to `outer`, across the plane whose normal is `normal`
/// (unit): the way a dimension line stands off a profile. `None` when the two are one point
/// across that plane.
#[must_use]
pub fn outward(inner: [f64; 3], outer: [f64; 3], normal: [f64; 3]) -> Option<[f64; 3]> {
    let out = sub(outer, inner);
    unit(sub(out, scaled(normal, dot(out, normal))))
}

/// The distance between two screen points.
#[must_use]
pub fn screen_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    non_negative_sqrt(x * x + y * y)
}

/// `v` on the screen made unit; `None` for no length or a value that is not finite.
#[must_use]
pub fn screen_unit(v: [f64; 2]) -> Option<[f64; 2]> {
    let len_sq = v[0] * v[0] + v[1] * v[1];
    if !len_sq.is_finite() || len_sq < EFF_ZERO_SQ {
        return None;
    }
    let len = non_negative_sqrt(len_sq);
    Some([v[0] / len, v[1] / len])
}

/// The end of a dimension's handle on the screen: `end` when it lies at least `least` from
/// `start`, else `least` from `start` along `toward` (unit), so a short dimension still has a
/// handle to grab.
#[must_use]
pub fn handle_end(start: [f64; 2], end: [f64; 2], toward: [f64; 2], least: f64) -> [f64; 2] {
    if screen_distance(start, end) >= least {
        end
    } else {
        [start[0] + toward[0] * least, start[1] + toward[1] * least]
    }
}

/// The point `back` before `tip` against `toward` (unit): where an arrowhead at `tip` is grabbed,
/// or where its back lies.
#[must_use]
pub fn behind(tip: [f64; 2], toward: [f64; 2], back: f64) -> [f64; 2] {
    [tip[0] - toward[0] * back, tip[1] - toward[1] * back]
}

/// Of `points`, the one nearest `at` within `radius`, by its place in the list.
#[must_use]
pub fn nearest_within(
    points: impl IntoIterator<Item = [f64; 2]>,
    at: [f64; 2],
    radius: f64,
) -> Option<usize> {
    points
        .into_iter()
        .enumerate()
        .map(|(i, p)| (i, screen_distance(p, at)))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Upright text angle in screen radians. Reversing the two points cannot
/// invert a label. A vertical label reads from bottom to top in a Y-down view.
pub fn baseline(a: [f64; 2], b: [f64; 2]) -> Option<f64> {
    let [x, y] = screen_unit([b[0] - a[0], b[1] - a[1]])?;
    let reverse = x < 0. || (x == 0. && y > 0.);
    Some(if reverse {
        crate::det::atan2(-y, -x)
    } else {
        crate::det::atan2(y, x)
    })
}

/// Orient text using the local projected direction, including perspective.
/// A direction collapsed by projection has no preferred text angle.
pub fn projected_baseline(
    at: Vec2,
    along: Vec2,
    step: f64,
    mut project: impl FnMut(Vec2) -> Option<[f64; 2]>,
) -> Option<f64> {
    if !at.is_finite() || !step.is_finite() || step <= 0. {
        return None;
    }
    let end = at + along.normalized()? * step;
    if !end.is_finite() {
        return None;
    }
    baseline(project(at)?, project(end)?)
}

/// Clip an aligned dimension stroke against the text and its clearance.
/// A label wholly beyond either arrow tail extends the stroke to the near
/// side of the text. A partly overlapping label only shortens the stroke.
pub fn aligned_strokes(start: Vec2, end: Vec2, text: Vec2, clearance: f64) -> Vec<Vec<Vec2>> {
    if !text.is_finite() || !clearance.is_finite() || clearance < 0. {
        return Vec::new();
    }
    let Some(axis) = (end - start).normalized() else {
        return Vec::new();
    };
    let before = text - axis * clearance;
    let after = text + axis * clearance;
    let mut strokes = Vec::with_capacity(2);
    if before.is_finite() && (before - start).dot(axis) > 0. {
        strokes.push(vec![start, before]);
    }
    if after.is_finite() && (end - after).dot(axis) > 0. {
        strokes.push(vec![after, end]);
    }
    strokes
}

/// Intersections of the witnesses through a and b with the dimension line
/// through the label, for an aligned distance. Work on one plane at a time.
/// For screen layout project all three points first. No distances calculated
/// in this layout are measurement values.
pub fn linear_witnesses(a: Vec2, b: Vec2, label: Vec2) -> Option<[Vec2; 2]> {
    linear_along(a, b, b - a, label)
}

/// As [`linear_witnesses`], with an explicit axis for a horizontal or vertical
/// dimension. Moving the label along the line leaves the witnesses in place.
pub fn linear_along(a: Vec2, b: Vec2, dir: Vec2, label: Vec2) -> Option<[Vec2; 2]> {
    let normal = dir.normalized()?.perp();
    let ends = [a, b].map(|p| p + normal * (label - p).dot(normal));
    ends.iter().all(|p| p.is_finite()).then_some(ends)
}

/// A circle or a finite signed arc on the witness plane. Angles are radians.
/// For an angular dimension, radius is the fallback display radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcWitness {
    /// Origin of the two rays or the measured circle.
    pub centre: Vec2,
    /// Rim radius or fallback distance from the angle vertex.
    pub radius: f64,
    /// Direction of the first ray from the plane's positive x axis.
    pub start: f64,
    /// Signed rotation from the first ray to the last.
    pub sweep: f64,
}

/// Label placement in the same frame as the witness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leader {
    /// Point on the available rim or the angular dimension arc.
    pub contact: Vec2,
    /// Text anchor after constraining the leader to the available arc.
    pub label: Vec2,
    /// Outward radius for a radial mark, tangent to the arc for an angle.
    pub tangent: Vec2,
    /// The cursor passed an endpoint. Draw the part beyond it dotted.
    pub extension: bool,
}

impl Leader {
    /// Arrow tail a fixed distance from the contact, towards the text.
    pub fn back(self, distance: f64) -> Option<Vec2> {
        if !distance.is_finite() || distance < 0. || !self.label.is_finite() {
            return None;
        }
        let direction = (self.label - self.contact)
            .normalized()
            .or_else(|| self.tangent.normalized())?;
        let point = self.contact + direction * distance;
        point.is_finite().then_some(point)
    }
}

/// Baseline along the arc at the label, undefined at the centre.
pub fn arc_baseline(centre: Vec2, label: Vec2) -> Option<Vec2> {
    (label - centre).perp().normalized()
}

impl ArcWitness {
    /// Build a dimension from its two directions and label position.
    /// The minimum visible radius is expressed in the annotation plane.
    pub fn angular_label(
        centre: Vec2,
        first: Vec2,
        sweep: f64,
        label: Vec2,
        minimum: f64,
    ) -> Option<Leader> {
        if !minimum.is_finite() || minimum < 0. {
            return None;
        }
        let start = first.normalized()?.angle();
        Self {
            centre,
            radius: (label - centre).len().max(minimum),
            start,
            sweep,
        }
        .angle_with_minimum(label, minimum)
    }

    // Nearest direction on the signed interval. Choose the starting
    // endpoint on a tie, regardless of which side of zero the arc crosses.
    fn direction(self, label: Vec2) -> Option<(Vec2, bool)> {
        crate::sketch::check_arc(self.centre, self.radius, self.start, self.sweep, f64::MAX)
            .ok()?;
        let u = (label - self.centre).normalized()?;
        let start = Vec2::from_angle(self.start);
        let turn = crate::det::atan2(start.cross(u), start.dot(u)) * self.sweep.signum();
        let phase = turn.rem_euclid(TAU);
        if phase <= self.sweep.abs() + 8. * f64::EPSILON || TAU - phase <= 8. * f64::EPSILON {
            return Some((u, false));
        }
        let end = Vec2::from_angle(self.start + self.sweep);
        Some((
            if u.dot(start) >= u.dot(end) {
                start
            } else {
                end
            },
            true,
        ))
    }

    /// Intersect a radius or bore leader with the measured rim. A partial
    /// arc never gets an arrow on the missing part of the circle.
    pub fn radial(self, label: Vec2) -> Option<Leader> {
        let (tangent, extension) = self.direction(label)?;
        let contact = self.centre + tangent * self.radius;
        contact.is_finite().then_some(Leader {
            contact,
            label,
            tangent,
            extension,
        })
    }

    /// Inside the sweep the cursor sets the display radius. Past an end,
    /// its component along the end ray still sets radius, and its transverse
    /// component sets tangent extension. Behind the vertex keep a positive
    /// radius without reflecting the dimension to the opposite ray.
    pub fn angle(self, label: Vec2) -> Option<Leader> {
        self.angle_with_minimum(label, 0.)
    }

    fn angle_with_minimum(self, label: Vec2, minimum: f64) -> Option<Leader> {
        let (ray, extension) = self.direction(label)?;
        let tangent = ray.perp() * self.sweep.signum();
        if !extension {
            let label = if (label - self.centre).len() < minimum {
                self.centre + ray * minimum
            } else {
                label
            };
            return label.is_finite().then_some(Leader {
                contact: label,
                label,
                tangent,
                extension,
            });
        }
        let delta = label - self.centre;
        let along = delta.dot(ray);
        // An explicit floor applies on both sides of the endpoint ray.
        // Standalone angle witnesses retain their stored fallback radius.
        let radius = if minimum > 0. || along > crate::vec_geom::EPS {
            along.max(minimum)
        } else {
            self.radius
        };
        let contact = self.centre + ray * radius;
        let label = contact + tangent * delta.dot(tangent);
        (contact.is_finite() && label.is_finite()).then_some(Leader {
            contact,
            label,
            tangent,
            extension,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outward_drops_the_normal() {
        let out = outward([0.0; 3], [3.0, 0.0, 9.0], [0.0, 0.0, 1.0]);
        assert_eq!(out, Some([1.0, 0.0, 0.0]));
        assert_eq!(
            outward([0.0; 3], [0.0, 0.0, 5.0], [0.0, 0.0, 1.0]),
            None,
            "straight up: no way across"
        );
    }

    #[test]
    fn a_short_handle_still_reaches_its_least_length() {
        assert_eq!(
            handle_end([0.0, 0.0], [0.0, 40.0], [0.0, 1.0], 30.0),
            [0.0, 40.0]
        );
        assert_eq!(
            handle_end([0.0, 0.0], [0.0, 10.0], [0.0, 1.0], 30.0),
            [0.0, 30.0]
        );
        assert_eq!(behind([0.0, 30.0], [0.0, 1.0], 9.0), [0.0, 21.0]);
    }

    #[test]
    fn the_nearest_grip_within_reach_is_taken() {
        let grips = [[0.0, 0.0], [10.0, 0.0], [4.0, 0.0]];
        assert_eq!(nearest_within(grips, [5.0, 0.0], 3.0), Some(2));
        assert_eq!(nearest_within(grips, [50.0, 0.0], 3.0), None);
        assert_eq!(screen_unit([3.0, 4.0]), Some([0.6, 0.8]));
        assert_eq!(screen_unit([0.0, 0.0]), None);
        assert!((screen_distance([0.0, 0.0], [3.0, 4.0]) - 5.0).abs() < 1e-12);
    }

    #[test]
    fn annotation_projection_keeps_witnesses_on_the_selected_plane() {
        let a = Vec2::new(1., 2.);
        let b = Vec2::new(4., 6.);
        let label = Vec2::new(-3., 5.);
        let ends = linear_witnesses(a, b, label).unwrap();
        assert!(ends[0].dist(label) < 1e-12);
        assert!(ends[1].dist(Vec2::new(0., 9.)) < 1e-12);
        assert_eq!(
            linear_along(a, b, Vec2::X, label),
            Some([Vec2::new(1., 5.), Vec2::new(4., 5.)])
        );
        for scale in [0.125, 1., 64.] {
            let project = |p: Vec2| Some([p.x * scale, -p.y * scale * 0.5]);
            let angle = projected_baseline(a, b - a, 1., project).unwrap();
            assert!((angle - crate::det::atan2(-2., 3.)).abs() < 1e-12);
            assert!(
                (angle - baseline(project(b).unwrap(), project(a).unwrap()).unwrap()).abs() < 1e-12
            );
            let screen = linear_witnesses(
                project(a).unwrap().into(),
                project(b).unwrap().into(),
                project(label).unwrap().into(),
            )
            .unwrap();
            assert!(screen[0].dist(Vec2::from(project(ends[0]).unwrap())) > 0.1 * scale);
            assert!((a.dist(b) - 5.).abs() < 1e-12);
        }
        assert_eq!(
            baseline([0., 0.], [0., 1.]),
            Some(-std::f64::consts::FRAC_PI_2)
        );
        assert!(projected_baseline(a, b - a, 1., |_| Some([0.; 2])).is_none());
    }

    #[test]
    fn annotation_bore_and_partial_arc_contact_stay_on_the_rim() {
        let circle = ArcWitness {
            centre: Vec2::new(10., -5.),
            radius: 5.,
            start: 0.,
            sweep: TAU,
        };
        for scale in [0.2, 1., 4.] {
            let p = circle.centre + Vec2::new(3., 4.) * scale;
            let leader = circle.radial(p).unwrap();
            assert!(!leader.extension);
            assert!(leader.contact.dist(Vec2::new(13., -1.)) < 1e-12);
        }
        for sign in [-1., 1.] {
            let arc = ArcWitness {
                start: -sign * TAU / 8.,
                sweep: sign * TAU / 4.,
                ..circle
            };
            assert!(!arc.radial(arc.centre + Vec2::X).unwrap().extension);
            let leader = arc.radial(arc.centre + Vec2::Y * sign * 8.).unwrap();
            assert!(leader.extension);
            assert!(
                leader
                    .contact
                    .dist(arc.centre + Vec2::from_angle(sign * TAU / 8.) * 5.)
                    < 1e-12
            );
            assert!((leader.back(2.).unwrap().dist(leader.contact) - 2.).abs() < 1e-12);
        }
    }

    #[test]
    fn annotation_angle_is_continuous_across_the_endpoint_normal() {
        for x in [2e-9, 0., -2e-9] {
            let at = Vec2::new(x, -10.);
            let leader = ArcWitness::angular_label(Vec2::ZERO, Vec2::X, TAU / 4., at, 1.).unwrap();
            assert!(leader.extension);
            assert!(leader.contact.dist(Vec2::X) < 1e-12);
            assert!(leader.label.dist(Vec2::new(1., -10.)) < 1e-12);
        }
    }

    #[test]
    fn annotation_angle_applies_the_minimum_only_to_dimension_labels() {
        for sign in [-1., 1.] {
            let arc = ArcWitness {
                centre: Vec2::ZERO,
                radius: 8.,
                start: 0.,
                sweep: sign * TAU / 4.,
            };
            let at = |p| ArcWitness::angular_label(arc.centre, Vec2::X, arc.sweep, p, 2.).unwrap();
            let cursor = Vec2::new(0.5, sign * 0.5);
            let inside = at(cursor);
            assert!(!inside.extension);
            assert!(inside.contact.dist(cursor.normalized().unwrap() * 2.) < 1e-12);
            assert_eq!(inside.label, inside.contact);
            assert_eq!(arc.angle(cursor).unwrap().contact, cursor);
            let outside = Vec2::new(-1., sign * 0.5);
            let extended = at(outside);
            assert!(extended.extension);
            assert!(extended.contact.dist(Vec2::new(0., sign * 2.)) < 1e-12);
            assert!(extended.label.dist(Vec2::new(-1., sign * 2.)) < 1e-12);
            assert!(arc.angle(outside).unwrap().label.dist(outside) < 1e-12);
        }
    }

    #[test]
    fn annotation_angle_extends_tangentially_and_allows_radial_motion() {
        for sign in [-1., 1.] {
            let arc = ArcWitness {
                centre: Vec2::ZERO,
                radius: 8.,
                start: 0.,
                sweep: sign * TAU / 4.,
            };
            let inside = ArcWitness::angular_label(
                arc.centre,
                Vec2::X,
                arc.sweep,
                Vec2::new(3., sign * 4.),
                0.1,
            )
            .unwrap();
            let baseline = arc_baseline(arc.centre, inside.contact).unwrap();
            assert!(baseline.dist(inside.tangent * sign) < 1e-12);
            assert!(arc_baseline(arc.centre, arc.centre).is_none());
            assert!(!inside.extension);
            assert!(inside.contact.dot(inside.tangent).abs() < 1e-12);
            for r in [2., 5., 12.] {
                let p = Vec2::new(-3., sign * r);
                let beyond = arc.angle(p).unwrap();
                assert!(beyond.extension);
                assert!(beyond.contact.dist(Vec2::new(0., sign * r)) < 1e-12);
                assert!(beyond.label.dist(p) < 1e-12);
                assert!((beyond.contact - beyond.label).dot(beyond.contact).abs() < 1e-12);
            }
            let start = arc.angle(Vec2::new(7., -sign)).unwrap();
            assert!(start.extension);
            assert_eq!(start.contact, Vec2::new(7., 0.));
        }
    }

    #[test]
    fn annotation_degeneracies_have_no_layout() {
        let arc = ArcWitness {
            centre: Vec2::ZERO,
            radius: 1.,
            start: 0.,
            sweep: 1.,
        };
        assert!(arc.radial(Vec2::ZERO).is_none());
        assert!(arc.angle(Vec2::new(1., f64::NAN)).is_none());
        assert!(ArcWitness { sweep: 0., ..arc }.angle(Vec2::X).is_none());
        assert!(
            ArcWitness {
                radius: f64::INFINITY,
                ..arc
            }
            .radial(Vec2::Y)
            .is_none()
        );
        assert!(linear_witnesses(Vec2::ZERO, Vec2::ZERO, Vec2::Y).is_none());
        assert!(baseline([f64::INFINITY, 0.], [1., 0.]).is_none());
    }
}
