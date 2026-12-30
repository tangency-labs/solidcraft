//! An axis (a line through a point along a direction) and what is seen about it: whether a
//! direction is square to it, the way it runs in a plane, how far a run of points turns round it
//! and reaches along it, whether a direction at a point points to it, how wide a cone about it is
//! within a box, the section of a round pocket whose wall leans out from it, and that of the material
//! about the bottom of a drilled hole.
//!
//! Each function writes its formula out operation for operation, so a caller that had the same
//! formula inline gets the same bits.

use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::vec_geom::{Vec2Geom, Vec3Geom, span_along};

/// Whether directions `a` and `b` are square to each other: their dot product is within `slack`
/// of zero. For unit directions the dot product is the cosine of the angle between them, so
/// `slack` is about how far from square, in radians, they may be.
#[must_use]
pub fn is_square_to(a: Vec3, b: Vec3, slack: f64) -> bool {
    a.dot(b).abs() <= slack
}

/// The unit direction in `plane` that `direction` runs along, seen square on: its components
/// along the plane's x and y axes, normalised ([`Vec2Geom::normalized`]). `None` where
/// `direction` is square to the plane, its shadow shorter than [`EPS`](crate::vec_geom::EPS).
#[must_use]
pub fn direction_in_plane(plane: &Plane, direction: Vec3) -> Option<Vec2> {
    Vec2::new(direction.dot(plane.x), direction.dot(plane.y)).normalized()
}

/// Signed turn in radians from one direction to another as viewed along the axis.
/// Reversing the target uses its opposite ray. A direction parallel to the axis
/// has no projection and therefore no turn.
#[must_use]
pub fn projected_turn(axis: Vec3, from: Vec3, to: Vec3, reverse_target: bool) -> Option<f64> {
    use crate::plane_geom::PlaneGeom;

    let plane = Plane::from_normal(Vec3::ZERO, axis)?;
    let project =
        |v: Vec3| direction_in_plane(&plane, v.normalized()?).map(|p| plane.dir_to_world(p));
    let start = project(from)?;
    let end = project(if reverse_target { -to } else { to })?;
    crate::vector::signed_unit_angle(plane.normal().into(), start.into(), end.into())
}

/// How far the run of points `points` turns round the axis through `on_axis` along `axis`, in
/// radians: the sum of the turns from each point to the next, each the shorter way round (from
/// -π up to π), positive from `zero` toward `axis × zero`. The angle of a point is measured
/// from the half-plane `zero` points into; `axis` and `zero` are unit directions square to each
/// other. A run that closes once round the axis turns by ±2π (or nearly, where its points are
/// far apart), one that does not by less. 0 for fewer than two points.
#[must_use]
pub fn winding_turn(points: &[Vec3], on_axis: Vec3, axis: Vec3, zero: Vec3) -> f64 {
    let side = axis.cross(zero);
    let angle = |p: Vec3| {
        let from = p - on_axis;
        from.dot(side).det_atan2(from.dot(zero))
    };
    points.windows(2).fold(0.0, |turned, pair| match *pair {
        [last, p] => turned + (angle(p) - angle(last) + PI).rem_euclid(TAU) - PI,
        _ => turned,
    })
}

/// How far the points `points` reach along the axis through `on_axis` along `axis` (any length
/// but zero, taken as its unit direction): the least and the most of `(p - on_axis) · unit`.
/// `None` for no points, or an `axis` with no direction ([`Vec3Geom::normalized`]).
#[must_use]
pub fn span_along_axis(points: &[Vec3], on_axis: Vec3, axis: Vec3) -> Option<[f64; 2]> {
    let unit = axis.normalized()?;
    let mut along = points.iter().map(|p| (*p - on_axis).dot(unit));
    let first = along.next()?;
    Some(along.fold([first, first], |[lo, hi], t| [lo.min(t), hi.max(t)]))
}

/// The ends of a segment of the axis through `on_axis` along `axis` (any length but zero) that
/// runs past the box `min`..`max` at both ends by the box's diagonal (at least 1). The point of
/// the axis nearest any point of the box lies on it, so whatever is in the box is as near the
/// segment as it is to the whole axis. `None` for an `axis` with no direction.
#[must_use]
pub fn segment_past_box(on_axis: Vec3, axis: Vec3, min: Vec3, max: Vec3) -> Option<(Vec3, Vec3)> {
    let unit = axis.normalized()?;
    let [near, far] = span_along(min, max, on_axis, unit);
    let past = (max - min).len().max(1.0);
    Some((
        on_axis + unit * (near - past),
        on_axis + unit * (far + past),
    ))
}

/// Whether `direction`, at `point`, points to the axis through `on_axis` along the unit `axis`:
/// its dot product with the way out from the axis to `point` (`point - on_axis` less its part
/// along the axis) is below `-slack` times their two lengths, so `slack` is the cosine of the
/// least angle it must make past square. False for a point on the axis.
#[must_use]
pub fn points_to_axis(direction: Vec3, point: Vec3, on_axis: Vec3, axis: Vec3, slack: f64) -> bool {
    let from = (point - on_axis) - axis * (point - on_axis).dot(axis);
    direction.dot(from) < -slack * direction.len() * from.len()
}

/// The radius of the cone with its apex at `apex`, about the unit `axis`, of half angle
/// `half_angle` (radians), where the box `min`..`max` reaches farthest along the half of the
/// cone that `on` lies on: the half along `axis` where `on` is level with the apex or past it
/// that way, else the half along `-axis`. That is how far the box reaches that way from the apex
/// ([`span_along`]; 0 where all of it is behind the apex) times the tangent of the half angle.
/// The widest the cone is anywhere in the box, on that half.
#[must_use]
pub fn cone_radius_within(
    apex: Vec3,
    axis: Vec3,
    half_angle: f64,
    on: Vec3,
    min: Vec3,
    max: Vec3,
) -> f64 {
    let way = if (on - apex).dot(axis) >= 0.0 {
        axis
    } else {
        -axis
    };
    let [_, far] = span_along(min, max, apex, way);
    far.max(0.0) * half_angle.det_tan()
}

/// The radius, `height` further along its axis, of a round wall that leans out from the axis by
/// `angle` (radians) and is `radius` where the height is counted from.
#[must_use]
pub fn leaning_wall_radius(radius: f64, height: f64, angle: f64) -> f64 {
    radius + height * angle.det_tan()
}

/// Half the section, as points (distance from the axis, height), of a tool that cuts a round
/// pocket with a flat floor and a wall that leans out from the axis by `angle` (radians). The
/// pocket is `depth` deep, its mouth at height 0, and `seat` in radius at its floor. The tool goes
/// down to `floor` (at least `depth`, its wall carried on as it is, but never nearer the axis than
/// half of `seat`) and up to `top` at the mouth's radius.
///
/// The sides, in order: the wall, the floor, the axis, the top and, where `top` is above 0, the
/// cylinder over the mouth. `None` for a pocket that is none: a `seat` or `depth` that is not
/// above 0, an `angle` outside 0 to a quarter turn, or a size that is not finite.
#[must_use]
pub fn leaning_pocket_section(
    seat: f64,
    depth: f64,
    angle: f64,
    floor: f64,
    top: f64,
) -> Option<Vec<Vec2>> {
    if !(seat > 0.0 && depth > 0.0 && (0.0..std::f64::consts::FRAC_PI_2).contains(&angle)) {
        return None;
    }
    let mouth = leaning_wall_radius(seat, depth, angle);
    let past = (floor.max(depth) - depth).min(0.5 * seat / angle.det_tan().max(f64::MIN_POSITIVE));
    let (floor, end) = (depth + past, leaning_wall_radius(seat, -past, angle));
    let top = top.max(0.0);
    if ![mouth, floor, end, top].iter().all(|x| x.is_finite()) {
        return None;
    }
    let mut section = vec![
        Vec2::new(mouth, 0.0),
        Vec2::new(end, -floor),
        Vec2::new(0.0, -floor),
        Vec2::new(0.0, top),
    ];
    if top > 0.0 {
        section.push(Vec2::new(mouth, top));
    }
    Some(section)
}

/// Half the section, as a closed loop (distance from the axis, height), of everything nearer than
/// `wall` to the bottom of a round hole and no higher than its shoulder. The hole is `radius` in
/// radius down to its shoulder, at height 0, and ends there in a flat floor (`tip` 0) or in a drill
/// point `tip` further down. The sides, in order: out along the shoulder from the hole's rim, round
/// the rim, along the bottom `wall` away from it, round the drill point's tip, up the axis to the
/// bottom, and back along it to the rim.
///
/// `None` for a `radius` or `wall` that is not above 0, a `tip` below 0, or a size that is not
/// finite.
#[must_use]
pub fn hole_bottom_surroundings(radius: f64, tip: f64, wall: f64) -> Option<Loop2> {
    let finite = [radius, wall, tip].iter().all(|x| x.is_finite());
    if !finite || radius <= 0.0 || wall <= 0.0 || tip < 0.0 {
        return None;
    }
    // How far the bottom's normal, straight down from a flat floor, is turned from level.
    let down = radius.det_atan2(tip);
    let slant = (radius * radius + tip * tip).sqrt();
    let out = Vec2::new(tip / slant * wall, -radius / slant * wall);
    let (rim, end) = (Vec2::new(radius, 0.0), Vec2::new(0.0, -tip));
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let round = |center: Vec2, start: f64, sweep: f64| Seg2::Arc {
        center,
        radius: wall,
        start,
        sweep,
    };
    let mut segs = vec![
        line(rim, Vec2::new(radius + wall, 0.0)),
        round(rim, 0.0, -down),
        line(rim + out, end + out),
    ];
    if tip > 0.0 {
        segs.push(round(end, -down, down - PI / 2.0));
    }
    segs.push(line(Vec2::new(0.0, -tip - wall), end));
    segs.push(line(end, rim));
    Some(Loop2 { segs })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::plane_geom::PlaneGeom;

    /// Directions within the slack of square are square; (1, 0, 0) and (1, 1e-6, 0)/|..| are not.
    #[test]
    fn directions_are_square_within_the_slack() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(is_square_to(x, Vec3::new(0.0, 1.0, 0.0), 0.0));
        assert!(is_square_to(x, Vec3::new(1e-10, 1.0, 0.0), 1e-9));
        assert!(!is_square_to(x, Vec3::new(1e-8, 1.0, 0.0), 1e-9));
        assert!(!is_square_to(x, x, 1e-9));
    }

    #[test]
    fn projected_turn_ignores_axial_components_and_keeps_the_sign() {
        let from = Vec3::new(2.0, 0.0, 3.0);
        let to = Vec3::new(0.0, 4.0, -5.0);
        let quarter = PI / 2.0;
        for (axis, reverse, expected) in [
            (Vec3::Z, false, quarter),
            (Vec3::Z, true, -quarter),
            (-Vec3::Z, false, -quarter),
        ] {
            assert!(
                projected_turn(axis, from, to, reverse)
                    .is_some_and(|a| (a - expected).abs() < 1e-12)
            );
        }
        assert_eq!(projected_turn(Vec3::Z, Vec3::Z, to, false), None);
        assert_eq!(projected_turn(Vec3::Z, from, -Vec3::Z, true), None);
    }

    /// A direction slanted out of the xy plane runs along its shadow there; one along the normal
    /// runs nowhere.
    #[test]
    fn a_direction_runs_in_a_plane_along_its_shadow() {
        let plane = Plane::from_normal(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let d = plane.dir_to_world(Vec2::new(3.0, 4.0)) + plane.normal() * 7.0;
        let run = direction_in_plane(&plane, d).unwrap();
        assert!(
            (run.x - 0.6).abs() < 1e-15 && (run.y - 0.8).abs() < 1e-15,
            "{run:?}"
        );
        assert_eq!(direction_in_plane(&plane, plane.normal() * 5.0), None);
    }

    /// Points round a circle about the z axis turn by a full turn each way they go, whatever the
    /// axis's height or the circle's radius; half a circle by half a turn; and points that go out
    /// and back across a quarter by nothing.
    #[test]
    fn a_run_of_points_turns_round_an_axis() {
        let (on_axis, axis, zero) = (
            Vec3::new(1.0, 2.0, -5.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        let round = |from: f64, to: f64, n: u32| -> Vec<Vec3> {
            (0..=n)
                .map(|k| {
                    let a = from + (to - from) * f64::from(k) / f64::from(n);
                    Vec3::new(1.0 + 3.0 * a.det_cos(), 2.0 + 3.0 * a.det_sin(), 7.0)
                })
                .collect()
        };
        let once = winding_turn(&round(0.0, TAU, 16), on_axis, axis, zero);
        assert!((once - TAU).abs() < 1e-12, "{once}");
        let back = winding_turn(&round(TAU, 0.0, 16), on_axis, axis, zero);
        assert!((back + TAU).abs() < 1e-12, "{back}");
        let half = winding_turn(&round(1.0, 1.0 + PI, 8), on_axis, axis, zero);
        assert!((half - PI).abs() < 1e-12, "{half}");
        let mut there_and_back = round(0.0, 1.5, 4);
        there_and_back.extend(round(1.5, 0.0, 4));
        assert!(winding_turn(&there_and_back, on_axis, axis, zero).abs() < 1e-12);
        assert_eq!(
            winding_turn(&round(0.0, 1.0, 1)[..1], on_axis, axis, zero),
            0.0
        );
    }

    /// Points reach along an axis by their offsets along its unit direction, however long the
    /// axis is given.
    #[test]
    fn points_reach_along_an_axis() {
        let points = [
            Vec3::new(4.0, 9.0, 1.0),
            Vec3::new(-2.0, 0.0, 3.0),
            Vec3::new(0.0, -1.0, 2.5),
        ];
        let on_axis = Vec3::new(0.0, 0.0, 2.0);
        let span = span_along_axis(&points, on_axis, Vec3::new(0.0, 0.0, 10.0));
        assert_eq!(span, Some([-1.0, 1.0]));
        assert_eq!(
            span_along_axis(&points, on_axis, Vec3::new(-2.0, 0.0, 0.0)),
            Some([-4.0, 2.0])
        );
        assert_eq!(
            span_along_axis(&[], on_axis, Vec3::new(0.0, 0.0, 1.0)),
            None
        );
        assert_eq!(span_along_axis(&points, on_axis, Vec3::ZERO), None);
    }

    /// On a hole's wall about the z axis the normal out of the material points to the axis; on a
    /// boss's, away from it; a direction along the axis, or a point on it, points to it nowhere.
    #[test]
    fn a_direction_at_a_point_points_to_an_axis() {
        let (on_axis, axis) = (Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let wall = Vec3::new(4.0, 1.0, 6.0);
        let inward = Vec3::new(-1.0, 0.0, 0.0);
        assert!(points_to_axis(inward, wall, on_axis, axis, 1e-6));
        assert!(!points_to_axis(-inward, wall, on_axis, axis, 1e-6));
        assert!(!points_to_axis(axis, wall, on_axis, axis, 1e-6));
        // Barely past square: below the slack's cosine, not past it.
        let slanted = Vec3::new(-1e-7, 1.0, 0.0);
        assert!(!points_to_axis(slanted, wall, on_axis, axis, 1e-6));
        assert!(points_to_axis(slanted, wall, on_axis, axis, 1e-8));
        assert!(!points_to_axis(
            inward,
            Vec3::new(1.0, 1.0, 9.0),
            on_axis,
            axis,
            1e-6
        ));
    }

    /// A cone of half angle 45° with its apex at the origin about z, in the box -1..1 by -1..1 by
    /// -2..3: 3 wide on the half above the apex, 2 on the half below; a box all below the apex has
    /// none of the half above.
    #[test]
    fn a_cone_is_as_wide_as_the_box_reaches_along_its_half() {
        let (apex, axis, half) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), PI / 4.0);
        let (min, max) = (Vec3::new(-1.0, -1.0, -2.0), Vec3::new(1.0, 1.0, 3.0));
        let up = cone_radius_within(apex, axis, half, Vec3::new(0.5, 0.0, 0.5), min, max);
        assert!((up - 3.0).abs() < 1e-15, "{up}");
        let down = cone_radius_within(apex, axis, half, Vec3::new(0.5, 0.0, -0.5), min, max);
        assert!((down - 2.0).abs() < 1e-15, "{down}");
        let below = Vec3::new(1.0, 1.0, -1.0);
        let none = cone_radius_within(apex, axis, half, Vec3::new(0.0, 0.5, 1.0), min, below);
        assert_eq!(none, 0.0);
    }

    /// The cone's width is the most over the box's corners of how far each is along the half,
    /// bit for bit, as a caller that took the corners one by one had it.
    #[test]
    fn a_cone_is_as_wide_as_its_farthest_box_corner() {
        let (apex, axis) = (Vec3::new(0.3, -1.7, 2.9), Vec3::new(0.6, 0.0, 0.8));
        let (min, max) = (Vec3::new(-3.1, -2.2, 0.4), Vec3::new(5.3, 1.9, 7.7));
        for on in [Vec3::new(4.0, 0.0, 6.0), Vec3::new(-4.0, 0.0, -6.0)] {
            let way = if (on - apex).dot(axis) >= 0.0 {
                axis
            } else {
                -axis
            };
            let corners = (0..8).map(|k| {
                Vec3::new(
                    [min.x, max.x][k & 1],
                    [min.y, max.y][(k >> 1) & 1],
                    [min.z, max.z][k >> 2],
                )
            });
            let far = corners.map(|c| (c - apex).dot(way)).fold(0.0, f64::max);
            let width = cone_radius_within(apex, axis, 0.3, on, min, max);
            assert_eq!(width.to_bits(), (far * 0.3_f64.det_tan()).to_bits());
        }
    }

    /// The box (0, 0, 0)..(2, 3, 6), diagonal 7, spans 10..16 along +z from z = -10, so the
    /// segment runs from 3 to 23 along it: z = -7 to 13.
    #[test]
    fn a_segment_runs_past_a_box_by_its_diagonal() {
        let on_axis = Vec3::new(5.0, 5.0, -10.0);
        let max = Vec3::new(2.0, 3.0, 6.0);
        assert_eq!(
            segment_past_box(on_axis, Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, max),
            Some((Vec3::new(5.0, 5.0, -7.0), Vec3::new(5.0, 5.0, 13.0)))
        );
        assert_eq!(segment_past_box(on_axis, Vec3::ZERO, Vec3::ZERO, max), None);
    }

    /// Under a flat floor of radius 3 the material nearer than 2 reaches 2 down and 2 out, its
    /// corner a quarter round about the rim. Under a drill point 4 long on radius 3 (a 3-4-5
    /// triangle) the bottom's normal is (4, -3) / 5, so the side runs from the rim (3, 0) and the
    /// tip (0, -4), each moved by (1.6, -1.2), and ends 2 below the tip. Each side starts where
    /// the one before it ends.
    #[test]
    fn what_is_near_a_holes_bottom_follows_its_floor_and_its_drill_point() {
        let near = |a: Vec2, x: f64, y: f64| (a.x - x).abs() < 1e-12 && (a.y - y).abs() < 1e-12;
        let ends = |s: &Seg2| match *s {
            Seg2::Line { a, b } => (a, b),
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let at = |t: f64| center + Vec2::new(t.det_cos(), t.det_sin()) * radius;
                (at(start), at(start + sweep))
            }
            _ => panic!("a line or an arc"),
        };
        for (tip, corner, foot, count) in [
            (0.0, (3.0, -2.0), (0.0, -2.0), 5),
            (4.0, (4.6, -1.2), (1.6, -5.2), 6),
        ] {
            let section = hole_bottom_surroundings(3.0, tip, 2.0).unwrap();
            assert_eq!(section.segs.len(), count);
            for (i, s) in section.segs.iter().enumerate() {
                let next = ends(&section.segs[(i + 1) % count]).0;
                assert!(near(ends(s).1, next.x, next.y), "side {i} of {section:?}");
            }
            let (a, b) = ends(&section.segs[2]);
            assert!(near(a, corner.0, corner.1) && near(b, foot.0, foot.1));
            assert!(near(ends(&section.segs[count - 2]).0, 0.0, -tip - 2.0));
        }
        for (r, tip, wall) in [
            (0.0, 0.0, 2.0),
            (3.0, -1.0, 2.0),
            (3.0, 0.0, 0.0),
            (3.0, f64::NAN, 2.0),
            (f64::INFINITY, 0.0, 2.0),
        ] {
            assert!(hole_bottom_surroundings(r, tip, wall).is_none());
        }
    }

    /// A pocket 4 deep and 4 in radius at its floor whose wall leans out 45° is 8 at its mouth.
    /// Cut 1 past its floor, the wall is carried on to 3; at 60° it would meet the axis 4/tan 60°
    /// = 2.309 past the floor, so a tool sent 10 past it stops halfway, at half the seat's radius.
    #[test]
    fn a_leaning_pocket_keeps_its_seat_and_opens_to_its_mouth() {
        let near = |a: Vec2, x: f64, y: f64| (a.x - x).abs() < 1e-12 && (a.y - y).abs() < 1e-12;
        let quarter = PI / 4.0;
        let s = leaning_pocket_section(4.0, 4.0, quarter, 4.0, 0.5).unwrap();
        assert_eq!(s.len(), 5);
        assert!(near(s[0], 8.0, 0.0) && near(s[1], 4.0, -4.0) && near(s[2], 0.0, -4.0));
        assert!(near(s[3], 0.0, 0.5) && near(s[4], 8.0, 0.5));
        let past = leaning_pocket_section(4.0, 4.0, quarter, 5.0, 0.0).unwrap();
        assert_eq!(past.len(), 4);
        assert!(near(past[1], 3.0, -5.0));
        let steep = PI / 3.0;
        let clipped = leaning_pocket_section(4.0, 4.0, steep, 14.0, 0.0).unwrap();
        assert!(
            near(clipped[1], 2.0, -(4.0 + 2.0 / 3f64.sqrt())),
            "{clipped:?}"
        );
        // Straight: the mouth is the seat, however far past its floor it goes.
        let straight = leaning_pocket_section(4.0, 4.0, 0.0, 9.0, 0.0).unwrap();
        assert!(near(straight[0], 4.0, 0.0) && near(straight[1], 4.0, -9.0));
        for (seat, depth, angle) in [
            (0.0, 4.0, 0.1),
            (4.0, 0.0, 0.1),
            (4.0, 4.0, -0.1),
            (4.0, 4.0, PI / 2.0),
            (f64::NAN, 4.0, 0.1),
            (4.0, 4.0, f64::NAN),
            (f64::INFINITY, 4.0, 0.1),
        ] {
            assert_eq!(leaning_pocket_section(seat, depth, angle, 4.0, 1.0), None);
        }
    }
}
