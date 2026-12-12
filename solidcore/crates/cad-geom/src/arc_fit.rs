//! Tangent circular arcs through given points and directions, as sweep path spans
//! ([`PathSpan`]): the arc that leaves a point along a direction and passes through another
//! ([`arc_leaving`]), and the biarc, two such arcs joined tangent, from a point and direction to
//! another point and direction ([`biarc`]). A cable or hose laid through points it must pass,
//! each with its direction there, is swept along these: they keep its tangent continuous, and a
//! sweep along arcs and lines builds where it bends a few radii tight.

use cad_values::Vec3;

use crate::path::PathSpan;
use crate::vec_geom::Vec3Geom;

/// The least turn [`arc_leaving`] makes an arc of, radians: less is a line.
pub const MIN_ARC_TURN: f64 = 1e-9;

/// The span from `a` leaving along `t` (unit) to `b`: the circular arc tangent to `t` at `a`
/// through `b`, turning by twice the angle between `t` and the chord, or the line from `a` to `b`
/// where `b` is straight ahead (the arc would turn by less than [`MIN_ARC_TURN`]), where `b` is
/// straight behind (no one circle), or where the points coincide.
#[must_use]
pub fn arc_leaving(a: Vec3, t: Vec3, b: Vec3) -> PathSpan {
    let line = PathSpan::Line { a, b };
    let c = b - a;
    let ahead = t.dot(c);
    let side = c - t * ahead;
    let off = side.len();
    if off <= 1e-9 * c.len().max(1e-300) && ahead >= 0.0 {
        return line;
    }
    let Some(normal) = side.normalized() else {
        return line;
    };
    let radius = c.dot(c) / (2.0 * c.dot(normal));
    let center = a + normal * radius;
    let axis = t
        .cross(normal)
        .normalized()
        .unwrap_or(Vec3::new(0.0, 0.0, 1.0));
    // The tangent–chord angle, doubled.
    let angle = 2.0 * crate::det::atan2(off, ahead);
    if angle.is_nan() || angle < MIN_ARC_TURN {
        return line;
    }
    PathSpan::Arc {
        a,
        center,
        axis,
        angle,
    }
}

/// The direction at `b` of the arc from `a` leaving along `t` (unit) through `b`: `t` mirrored
/// in the chord's normal plane (`t` itself where the points coincide).
fn arriving(a: Vec3, t: Vec3, b: Vec3) -> Vec3 {
    match (b - a).normalized() {
        Some(c) => c * (2.0 * t.dot(c)) - t,
        None => t,
    }
}

/// The biarc from `p0` leaving along `t0` to `p1` arriving along `t1` (both unit): two arcs
/// ([`arc_leaving`], so a line where one is straight) meeting tangent at the joint, their tangent
/// lengths equal. Directions alike give a line or an S where they lead to `p1` (or across the
/// chord). `None` where the points coincide, where alike directions lead back from `p1` (no
/// biarc joins them), or for numbers that are not finite.
#[must_use]
pub fn biarc(p0: Vec3, t0: Vec3, p1: Vec3, t1: Vec3) -> Option<[PathSpan; 2]> {
    let v = p1 - p0;
    let vv = v.dot(v);
    if !(vv > 0.0 && vv.is_finite()) {
        return None;
    }
    let denominator = 2.0 * (1.0 - t0.dot(t1));
    let d = if denominator.abs() < 1e-12 {
        // Alike directions: a straight line or an S where they lead to the next point (or across
        // it); none where they lead back from it.
        let along = v.dot(t1);
        if along.abs() < 1e-12 * crate::det::sqrt(vv) {
            crate::det::sqrt(vv) / 2.0
        } else if along > 0.0 {
            vv / (4.0 * along)
        } else {
            return None;
        }
    } else {
        let b = v.dot(t0 + t1);
        (-b + crate::det::sqrt(b * b + denominator * vv)) / denominator
    };
    if !(d.is_finite() && d > 0.0) {
        return None;
    }
    let joint = (p0 + t0 * d + p1 - t1 * d) * 0.5;
    // The second arc leaves the joint as the first arrives there.
    Some([
        arc_leaving(p0, t0, joint),
        arc_leaving(joint, arriving(p0, t0, joint), p1),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-9
    }

    /// Each biarc starts at its point along its direction, ends at the next along that one, and
    /// its two spans meet tangent: checked by the spans' own ends and tangents.
    #[test]
    fn a_biarc_joins_tangent_and_ends_where_and_as_asked() {
        let s = 0.5f64.sqrt();
        let cases = [
            (
                v(0.0, 0.0, 0.0),
                v(1.0, 0.0, 0.0),
                v(10.0, 4.0, 1.0),
                v(s, s, 0.0),
            ),
            (
                v(10.0, 4.0, 1.0),
                v(s, s, 0.0),
                v(12.0, 15.0, -3.0),
                v(0.0, 1.0, 0.0),
            ),
            (
                v(12.0, 15.0, -3.0),
                v(0.0, 1.0, 0.0),
                v(0.0, 20.0, 0.0),
                v(-1.0, 0.0, 0.0),
            ),
            // Alike directions across the chord: an S.
            (
                v(0.0, 0.0, 0.0),
                v(0.0, 1.0, 0.0),
                v(10.0, 0.0, 0.0),
                v(0.0, 1.0, 0.0),
            ),
        ];
        for (p0, t0, p1, t1) in cases {
            let [first, second] = biarc(p0, t0, p1, t1).unwrap();
            let (leaving, _) = first.tangents().unwrap();
            let (_, at_joint) = first.tangents().unwrap();
            let (from_joint, arriving) = second.tangents().unwrap();
            assert!(close(first.start(), p0) && close(leaving, t0), "{first:?}");
            assert!(
                close(first.end(), second.start()) && close(at_joint, from_joint),
                "{first:?} {second:?}"
            );
            assert!(close(second.end(), p1) && close(arriving, t1), "{second:?}");
        }
    }

    /// Points on one circle, each along it: every arc of their biarcs lies on that circle.
    #[test]
    fn biarcs_through_points_on_a_circle_are_that_circle() {
        let z = v(0.0, 0.0, 1.0);
        let on = |angle: f64| {
            PathSpan::Arc {
                a: v(7.0, 0.0, 0.0),
                center: Vec3::ZERO,
                axis: z,
                angle,
            }
            .along(1.0)
            .unwrap()
        };
        for (from, to) in [(0.0, 0.7), (0.7, 1.5), (1.5, 2.6)] {
            let ((p0, t0), (p1, t1)) = (on(from), on(to));
            for span in biarc(p0, t0, p1, t1).unwrap() {
                let PathSpan::Arc { a, center, .. } = span else {
                    panic!("{span:?}")
                };
                assert!(
                    ((a - center).len() - 7.0).abs() < 1e-9 && center.len() < 1e-9,
                    "{span:?}"
                );
            }
        }
    }

    /// Straight ahead is two lines; alike directions leading back, or coincident points, have
    /// no biarc; a point straight behind is a line.
    #[test]
    fn straight_backward_and_coincident_cases() {
        let (o, e, x) = (Vec3::ZERO, v(10.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let half = v(5.0, 0.0, 0.0);
        assert_eq!(
            biarc(o, x, e, x),
            Some([
                PathSpan::Line { a: o, b: half },
                PathSpan::Line { a: half, b: e }
            ])
        );
        assert_eq!(biarc(o, x * -1.0, e, x * -1.0), None);
        assert_eq!(biarc(o, x, o, x), None);
        assert_eq!(biarc(o, x, v(f64::NAN, 0.0, 0.0), x), None);
        assert_eq!(arc_leaving(e, x, o), PathSpan::Line { a: e, b: o });
        // A quarter circle: leaving along x, through (5, 5) from the origin.
        let PathSpan::Arc {
            center,
            axis,
            angle,
            ..
        } = arc_leaving(o, x, v(5.0, 5.0, 0.0))
        else {
            panic!()
        };
        assert!(
            close(center, v(0.0, 5.0, 0.0)) && close(axis, v(0.0, 0.0, 1.0)),
            "{center:?} {axis:?}"
        );
        assert!(
            (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
            "{angle}"
        );
    }
}
