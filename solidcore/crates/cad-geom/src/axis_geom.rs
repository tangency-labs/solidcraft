//! An axis (a line through a point along a direction) and what is seen about it: whether a
//! direction is square to it, the way it runs in a plane, how far a run of points turns round it
//! and reaches along it, whether a direction at a point points to it, how wide a cone about it is
//! within a box, the section of a round pocket whose wall leans out from it, and the circle a point
//! rides round it.
//!
//! Each function writes its formula out operation for operation, so a caller that had the same
//! formula inline gets the same bits.

use std::f64::consts::{PI, TAU};

use cad_mesh::Mesh;
use cad_values::{Plane, Vec2, Vec3};

use crate::UnitVec3;
use crate::cylinder::towards_axis;
use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::torus_view::circle_point;
use crate::vec_geom::{Vec2Geom, Vec3Geom, span_along};

/// Project a point onto an oriented line, or intersect it with the plane through the
/// point with the given normal. Return the destination and signed distance from the start.
/// A parallel line has no unique intersection, even if it lies in the plane.
#[must_use]
pub fn travel_along(
    start: Vec3,
    direction: Vec3,
    point: Vec3,
    normal: Option<Vec3>,
) -> Option<(Vec3, f64)> {
    use crate::plane_geom::PlaneGeom;
    let axis = direction.normalized()?;
    let target = match normal {
        Some(n) => Plane::from_normal(point, n)?.intersect_ray(start, axis)?,
        None => start + axis * (point - start).dot(axis),
    };
    let distance = (target - start).dot(axis);
    (target.is_finite() && distance.is_finite()).then_some((target, distance))
}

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

/// A map from axial height and radius to a spun profile in the sketch plane.
pub fn spun_in_plane(plane: &Plane, origin: Vec3, axis: Vec3) -> Option<impl Fn([f64; 2]) -> Vec2> {
    let axis = axis.normalized()?;
    let radial = plane.normal().cross(axis).normalized()?;
    Some(move |[height, radius]: [f64; 2]| plane.to_local(origin + axis * height + radial * radius))
}

/// Sample the radial envelope of a triangle mesh.
/// The norm is convex on each triangle's section segment, so an endpoint has the greatest radius.
/// Returns `None` if the caller stops the work.
pub fn spun_mesh_samples(
    mesh: &Mesh,
    origin: Vec3,
    axis: Vec3,
    intervals: u16,
    mut stopped: impl FnMut() -> bool,
) -> Option<Vec<[f64; 2]>> {
    if stopped() {
        return None;
    }
    let Some([lo, hi]) = span_along_axis(&mesh.positions, origin, axis) else {
        return Some(Vec::new());
    };
    let Some(axis) = axis.normalized() else {
        return Some(Vec::new());
    };
    if intervals == 0 || !lo.is_finite() || hi <= lo {
        return Some(Vec::new());
    }
    let height = |p: Vec3| (p - origin).dot(axis);
    let radius = |p: Vec3| (p - origin - axis * height(p)).len();
    let mut samples = Vec::new();
    for i in 0..=intervals {
        if stopped() {
            return None;
        }
        let z = lo + (hi - lo) * f64::from(i) / f64::from(intervals);
        let mut r = f64::NEG_INFINITY;
        for triangle in &mesh.triangles {
            let Some([a, b, c]) = mesh.tri(triangle) else {
                continue;
            };
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let (hp, hq) = (height(p) - z, height(q) - z);
                if hp.abs() < 1e-12 {
                    r = r.max(radius(p));
                }
                if (hp > 0.0) != (hq > 0.0) && (hp - hq).abs() > 1e-15 {
                    r = r.max(radius(p.lerp(q, hp / (hp - hq))));
                }
            }
        }
        if r.is_finite() {
            samples.push([z, r]);
        }
    }
    (!stopped()).then_some(samples)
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

/// Closest points on the infinite axis and the segment from `a` to `b`, in that order.
/// For a parallel segment all its points are equally near, so take the one nearest
/// `on_axis`. A segment of zero length is a point.
#[must_use]
pub fn closest_axis_segment(
    on_axis: Vec3,
    axis: UnitVec3,
    a: Vec3,
    b: Vec3,
) -> Option<(Vec3, Vec3)> {
    let edge = b - a;
    let across = edge.cross(axis);
    // Budget one unit roundoff (EPSILON/2) for each endpoint and four for
    // subtraction, axis normalisation and the product. Propagate each coordinate's
    // error separately so a long run along X cannot hide a real step in Y.
    let error = |lo: f64, hi: f64, delta: f64| {
        f64::EPSILON * lo.abs().max(hi.abs()) + 2.0 * f64::EPSILON * delta.abs()
    };
    let x = error(a.x, b.x, edge.x);
    let y = error(a.y, b.y, edge.y);
    let z = error(a.z, b.z, edge.z);
    let parallel = across.x.abs() <= y * axis.z.abs() + z * axis.y.abs()
        && across.y.abs() <= z * axis.x.abs() + x * axis.z.abs()
        && across.z.abs() <= x * axis.y.abs() + y * axis.x.abs();
    let (run, offset) = if parallel {
        (edge, on_axis - a)
    } else {
        // Crossing with the unit axis drops the axial component and turns the
        // rest a quarter turn. Find the nearest point in that view.
        (across, (on_axis - a).cross(axis))
    };
    // The common scale cancels in the ratio. Avoid squaring a very long run.
    let scale = run.x.abs().max(run.y.abs()).max(run.z.abs());
    let direction = if scale == 0.0 { run } else { run / scale };
    let along = offset.dot(direction);
    let span = run.dot(direction);
    if !along.is_finite() || !span.is_finite() {
        return None;
    }
    let q = if along <= 0.0 {
        a
    } else if along >= span {
        b
    } else {
        a.lerp(b, along / span)
    };
    // At an end of a sloping segment the nearest point on the axis moves too.
    let p = on_axis + axis * (q - on_axis).dot(axis);
    (p.is_finite() && q.is_finite()).then_some((p, q))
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

/// The circle a point rides as it turns about an axis: what a handle that sets an angle moves on.
/// `x`, `y` and the axis are square to each other and unit, right-handed in that order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    /// The point of the axis the circle lies round.
    pub centre: Vec3,
    /// The way from the centre to the point.
    pub x: Vec3,
    /// A quarter turn on from `x`.
    pub y: Vec3,
    /// How far from the axis the circle runs.
    pub radius: f64,
}

impl Orbit {
    /// The circle `point` rides about the axis through `on_axis` along `axis` (unit). `None` for a
    /// point on the axis, within [`EPS`](crate::vec_geom::EPS), or one that is not finite.
    #[must_use]
    pub fn of(point: Vec3, on_axis: Vec3, axis: Vec3) -> Option<Orbit> {
        let out = -Vec3::from(towards_axis(point.into(), on_axis.into(), axis.into()));
        let x = out.normalized()?;
        Some(Orbit {
            centre: point - out,
            x,
            y: axis.cross(x),
            radius: out.len(),
        })
    }

    /// The circle of `radius` about `axis` (unit) round `centre`, from no point in particular.
    #[must_use]
    pub fn round(centre: Vec3, axis: Vec3, radius: f64) -> Option<Orbit> {
        let plane = Plane::from_normal(centre, axis)?;
        Some(Orbit {
            centre,
            x: plane.x,
            y: plane.y,
            radius,
        })
    }

    /// The point `angle` round the circle, right-handed about the axis.
    #[must_use]
    pub fn at(&self, angle: f64) -> Vec3 {
        circle_point(self.centre, self.x, self.y, self.radius, angle)
    }
}

/// Of the values a whole number of `period`s from `value`, the one nearest `last`. A value read off
/// a circle or a closed curve comes round again each time round; following `last`, it goes on past
/// the point where the round closes instead of jumping back. `value` itself where `period` is not
/// a positive length, or a value is not finite.
#[must_use]
pub fn nearest_turn(value: f64, last: f64, period: f64) -> f64 {
    let near = value + ((last - value) / period).round() * period;
    if period > 0.0 && near.is_finite() {
        near
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::plane_geom::PlaneGeom;

    #[test]
    fn spun_mesh_samples_can_stop_between_stations() {
        let mesh = Mesh {
            positions: vec![Vec3::X, Vec3::Y, Vec3::new(1.0, 0.0, 1.0)],
            triangles: vec![[0, 1, 2]],
            ..Mesh::default()
        };
        assert_eq!(
            spun_mesh_samples(&mesh, Vec3::ZERO, Vec3::Z, 4, || false)
                .unwrap()
                .len(),
            5
        );
        let mut polls = 0;
        let samples = spun_mesh_samples(&mesh, Vec3::ZERO, Vec3::Z, 4, || {
            polls += 1;
            polls == 3
        });
        assert_eq!(samples, None);
    }

    #[test]
    fn travel_can_reach_a_plane_behind_the_start_but_not_one_parallel_to_the_axis() {
        let start = Vec3::new(4.0, 3.0, 2.0);
        let hit = Vec3::new(0.0, 3.0, 2.0);
        assert_eq!(
            travel_along(start, Vec3::X, Vec3::ZERO, Some(Vec3::X)),
            Some((hit, -4.0))
        );
        assert_eq!(
            travel_along(start, Vec3::X, Vec3::ZERO, Some(Vec3::Z)),
            None
        );
        assert_eq!(travel_along(start, Vec3::ZERO, hit, None), None);
    }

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

    #[test]
    fn closest_axis_segment_keeps_both_points_level_on_a_slope() {
        // The first edge runs away from the axis, the second passes it halfway.
        let end = Vec3::new(3.0, 4.0, 5.0);
        for (a, b, near) in [
            (end, Vec3::new(6.0, 8.0, 11.0), end),
            (
                Vec3::new(-2.0, 3.0, 1.0),
                Vec3::new(2.0, 3.0, 9.0),
                Vec3::new(0.0, 3.0, 5.0),
            ),
        ] {
            for (start, stop) in [(a, b), (b, a)] {
                assert_eq!(
                    closest_axis_segment(Vec3::ZERO, UnitVec3::Z, start, stop),
                    Some((Vec3::new(0.0, 0.0, 5.0), near))
                );
            }
        }
    }

    #[test]
    fn closest_axis_segment_finds_the_middle_of_a_nearly_parallel_edge() {
        let a = Vec3::new(0.0, -1.0, 3.0);
        let b = Vec3::new(1e7, 1.0, 3.0);
        assert_eq!(
            closest_axis_segment(Vec3::ZERO, UnitVec3::X, a, b),
            Some((Vec3::new(5e6, 0.0, 0.0), Vec3::new(5e6, 0.0, 3.0)))
        );
    }

    #[test]
    fn closest_axis_segment_keeps_the_foot_when_the_endpoints_round() {
        let axis = UnitVec3::new(Vec3::new(1.0, 2.0, 3.0)).unwrap();
        // (10, -5, 0) is perpendicular to (1, 2, 3). Adding the unit direction
        // to the offset and subtracting it again loses a few bits.
        let foot = Vec3::new(10.0, -5.0, 0.0);
        for step in [axis, -axis] {
            let (p, q) = closest_axis_segment(Vec3::ZERO, axis, foot - step, foot + step).unwrap();
            assert!(p.len() < 1e-9 && q.dist(foot) < 1e-9, "{p:?} {q:?}");
        }
    }

    #[test]
    fn closest_axis_segment_uses_the_nearest_point_on_a_tilted_parallel_edge() {
        let d = Vec3::new(1.0, 2.0, 5.0);
        let axis = UnitVec3::new(d).unwrap();
        // The offset is perpendicular to d. The first segment contains the
        // foot, the second starts beyond it. Crossing 2d with the rounded
        // unit direction leaves a small residue in both orders.
        let offset = Vec3::new(-5.0, 0.0, 1.0);
        let long = d * 1e160;
        for (a, b, on_axis, on_edge) in [
            (offset - d, offset + d, Vec3::ZERO, offset),
            (offset + d, offset + d * 3.0, d, offset + d),
            (-long, long, Vec3::ZERO, Vec3::ZERO),
        ] {
            for (start, stop) in [(a, b), (b, a)] {
                let (p, q) = closest_axis_segment(Vec3::ZERO, axis, start, stop).unwrap();
                assert!(
                    p.dist(on_axis) < 1e-14 && q.dist(on_edge) < 1e-14,
                    "{p:?} {q:?}"
                );
            }
        }
    }

    #[test]
    fn closest_axis_segment_keeps_a_small_rise_over_a_very_long_run() {
        // Only the midpoint reaches y = 0, even though the angle is below one ulp at 1.
        let a = Vec3::new(0.0, -1.0, 3.0);
        let b = Vec3::new(1e160, 1.0, 3.0);
        for (start, stop) in [(a, b), (b, a)] {
            assert_eq!(
                closest_axis_segment(Vec3::ZERO, UnitVec3::X, start, stop),
                Some((Vec3::new(5e159, 0.0, 0.0), Vec3::new(5e159, 0.0, 3.0)))
            );
        }
    }

    #[test]
    fn closest_axis_segment_stays_on_a_parallel_edge() {
        let a = Vec3::new(3.0, 4.0, 5.0);
        let b = Vec3::new(3.0, 4.0, 9.0);
        for (start, stop) in [(a, b), (b, a), (a, a)] {
            assert_eq!(
                closest_axis_segment(Vec3::ZERO, -UnitVec3::Z, start, stop),
                Some((Vec3::new(0.0, 0.0, 5.0), a))
            );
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

    #[test]
    fn a_point_rides_a_circle_round_an_axis() {
        // Seen along -Y the axis runs up through (2, 3): a point 5 off it, 7 along it.
        let (on, axis) = (Vec3::new(2.0, 0.0, 3.0), Vec3::new(0.0, -1.0, 0.0));
        let point = Vec3::new(5.0, 7.0, 7.0);
        let orbit = Orbit::of(point, on, axis).expect("a circle");
        assert!((orbit.radius - 5.0).abs() < 1e-12);
        assert!(orbit.centre.dist(Vec3::new(2.0, 7.0, 3.0)) < 1e-12);
        assert!(orbit.at(0.0).dist(point) < 1e-12);
        // Right-handed about -Y, x turns towards z.
        assert!(orbit.at(PI / 2.0).dist(Vec3::new(-2.0, 7.0, 6.0)) < 1e-12);
        assert!(orbit.at(TAU).dist(point) < 1e-12);
        assert_eq!(Orbit::of(Vec3::new(2.0, 9.0, 3.0), on, axis), None);
        assert_eq!(Orbit::of(Vec3::new(f64::NAN, 9.0, 3.0), on, axis), None);
        let round = Orbit::round(on, axis, 4.0).expect("a circle");
        assert!((round.at(1.0).dist(on) - 4.0).abs() < 1e-12);
        assert!((round.at(1.0) - on).dot(axis).abs() < 1e-12);
    }

    #[test]
    fn a_value_that_comes_round_again_follows_the_last_one() {
        assert_eq!(nearest_turn(10.0, 355.0, 360.0), 370.0);
        assert_eq!(nearest_turn(190.0, 530.0, 360.0), 550.0);
        assert_eq!(nearest_turn(350.0, 5.0, 360.0), -10.0);
        assert_eq!(nearest_turn(20.0, 25.0, 360.0), 20.0);
        assert_eq!(nearest_turn(20.0, 500.0, 0.0), 20.0, "nothing comes round");
        assert_eq!(nearest_turn(20.0, f64::NAN, 360.0), 20.0);
    }
}
