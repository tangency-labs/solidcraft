//! An axis (a line through a point along a direction) and what is seen about it: whether a
//! direction is square to it, the way it runs in a plane, how far a run of points turns round it
//! and reaches along it, whether a direction at a point points to it, how wide a cone about it is
//! within a box or level with a point, and how far the shadow of a round about it reaches in a plane.
//!
//! Each function writes its formula out operation for operation, so a caller that had the same
//! formula inline gets the same bits.

use std::f64::consts::{PI, TAU};

use cad_values::{Plane, Vec2, Vec3};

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

/// The radius, level with the point `at`, of the cone about the unit `axis` that is `radius` wide
/// level with `on_axis` and opens along `axis` at `half_angle` (radians; negative: it narrows). Past
/// the apex, the radius of the cone's other half.
#[must_use]
pub fn cone_radius_level_with(
    on_axis: Vec3,
    axis: Vec3,
    radius: f64,
    half_angle: f64,
    at: Vec3,
) -> f64 {
    (radius + (at - on_axis).dot(axis) * half_angle.det_tan()).abs()
}

/// Below this squared sine of the angle between a round's axis and the plane it is seen in, its
/// discs are seen edge-on.
const DISC_EDGE_ON: f64 = 1e-12;

/// Points just inside the far edge, toward `way`, of the shadow a round throws square onto `plane`:
/// the solid cylinder or cone from `ends[0]` to `ends[1]`, `radii` wide there. Its axis is square to
/// `way`, a direction in the plane. The points are level with the round's two ends and with each
/// point of `abreast` it reaches, `inset` to both sides of each and `inset` in from the edge.
///
/// So where a stepped line runs square to `way`, with its corners in `abreast`, the side of it
/// toward `way` holds some of the round (more than about `inset`) exactly when it holds one of these
/// points: between two corners the shadow reaches farthest level with an end or a corner, since it
/// is convex. Empty for a round with no length, or a `way` with no direction.
#[must_use]
pub fn shadow_far_edge(
    plane: &Plane,
    ends: [Vec3; 2],
    radii: [f64; 2],
    way: Vec2,
    abreast: &[Vec2],
    inset: f64,
) -> Vec<Vec2> {
    let [start, end] = ends;
    let [radius, end_radius] = radii;
    let length = (end - start).len();
    let Some(way) = way.normalized() else {
        return Vec::new();
    };
    if !length.is_finite() || length <= 0.0 {
        return Vec::new();
    }
    let across = way.perp();
    let from = crate::plane_geom::PlaneGeom::to_local(plane, start);
    let to = crate::plane_geom::PlaneGeom::to_local(plane, end);
    let (first, last, level) = (from.dot(across), to.dot(across), from.dot(way));
    // The round's disc `t` along the axis is `radius + taper t` wide, its shadow's centre at
    // `first + lean t` across; the shadow is an ellipse as high as the disc is wide, narrowed
    // across by the root of `tilt`.
    let lean = (last - first) / length;
    let tilt = 1.0 - lean * lean;
    let taper = (end_radius - radius) / length;
    let height = |at: f64| -> Option<f64> {
        let s = at - first;
        // The squared height of the shadow of the disc at `t`, level with `at`, is
        // `(radius + taper t)² - (s - lean t)² / tilt`: a quadratic in `t`, greatest at an end or
        // where its slope is zero.
        let crest = (taper * radius * tilt + lean * s) / (lean * lean - taper * taper * tilt);
        [0.0, length, crest.clamp(0.0, length)]
            .into_iter()
            .filter_map(|t| {
                let (wide, aside) = (radius + taper * t, s - lean * t);
                let squared = if tilt > DISC_EDGE_ON {
                    wide * wide - aside * aside / tilt
                } else if aside.abs() < inset * 0.5 {
                    wide * wide
                } else {
                    return None;
                };
                (squared > 0.0).then(|| squared.sqrt())
            })
            .reduce(f64::max)
    };
    abreast
        .iter()
        .map(|p| p.dot(across))
        .chain([first, last])
        .flat_map(|at| [at - inset, at + inset])
        .filter_map(|at| {
            let up = height(at)? - inset;
            (up > 0.0).then(|| across * at + way * (level + up))
        })
        .collect()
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

    /// A cone 2 wide at z = 0 that opens by 1 in 2 is 7 wide at z = 10, and 1 wide at z = -6, past
    /// its apex at z = -4; closing instead, it is 1 wide at z = 2.
    #[test]
    fn a_cone_is_as_wide_as_its_level() {
        let (on, axis) = (Vec3::new(3.0, 4.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let half = 0.5_f64.det_atan();
        for (half, z, want) in [(half, 10.0, 7.0), (half, -6.0, 1.0), (-half, 2.0, 1.0)] {
            let got = cone_radius_level_with(on, axis, 2.0, half, Vec3::new(9.0, 9.0, z));
            assert!((got - want).abs() < 1e-12, "{z}: {got}");
        }
    }

    /// The highest far-edge point toward +y of a round at x = `abreast`, `None` where it has none.
    fn top(plane: &Plane, ends: [Vec3; 2], radii: [f64; 2], abreast: f64) -> Option<f64> {
        shadow_far_edge(
            plane,
            ends,
            radii,
            Vec2::new(0.0, 2.0),
            &[Vec2::new(abreast, -50.0)],
            1e-6,
        )
        .into_iter()
        .filter(|p| (p.x - abreast).abs() < 2e-6)
        .map(|p| p.y)
        .reduce(f64::max)
    }

    /// Seen square to its axis, a cylinder's shadow is a rectangle and a cone's a trapezium, and
    /// neither reaches past its ends; seen along it, a cylinder's is a disc.
    #[test]
    fn a_rounds_shadow_reaches_its_far_edge() {
        let front = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let near = |got: Option<f64>, want: f64| got.is_some_and(|y| (y - want).abs() < 1e-5);
        let ends = [Vec3::new(10.0, 7.0, 4.0), Vec3::new(30.0, 7.0, 4.0)];
        for x in [10.0, 18.0, 30.0] {
            assert!(near(top(&front, ends, [3.0, 3.0], x), 10.0), "{x}");
        }
        // 1 wide at x = 10 and 5 wide at x = 30: 2 wide at x = 15.
        assert!(near(top(&front, ends, [1.0, 5.0], 15.0), 9.0));
        assert!(near(top(&front, ends, [1.0, 5.0], 30.0), 12.0));
        for x in [9.99, 30.01] {
            assert_eq!(top(&front, ends, [3.0, 3.0], x), None, "{x}");
        }
        // Along z, a disc of radius 5 about (10, 7): 4 high at 3 aside, nothing at 6 aside.
        let along = [Vec3::new(10.0, 7.0, 0.0), Vec3::new(10.0, 7.0, 20.0)];
        assert!(near(top(&front, along, [5.0, 5.0], 10.0), 12.0));
        assert!(near(top(&front, along, [5.0, 5.0], 13.0), 11.0));
        assert_eq!(top(&front, along, [5.0, 5.0], 16.0), None);
    }

    /// The axis (3, 0, 4) long leans 0.6 across, so a disc of radius 5 throws an ellipse 4 wide to
    /// each side: past the end at x = 3, level with x = 5, it is 5 √(1 - (2/4)²) high. The slanted
    /// cone's far edge is the highest of all its discs', here taken one by one.
    #[test]
    fn a_slanted_rounds_shadow_goes_past_its_ends() {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let ends = [Vec3::ZERO, Vec3::new(3.0, 0.0, 4.0)];
        let past = top(&plane, ends, [5.0, 5.0], 5.0).unwrap();
        assert!((past - 5.0 * 0.75_f64.sqrt()).abs() < 1e-5, "{past}");
        assert_eq!(top(&plane, ends, [5.0, 5.0], 7.1), None);
        for x in [-0.5, 1.0, 3.5] {
            let discs = (0..=20_000).map(|k| f64::from(k) / 20_000.0).map(|f| {
                let (r, aside) = (1.0 + 2.0 * f, (x - 3.0 * f) / 0.8);
                (r * r - aside * aside).max(0.0).sqrt()
            });
            let want = discs.fold(0.0, f64::max);
            let got = top(&plane, ends, [1.0, 3.0], x).unwrap();
            assert!((got - want).abs() < 1e-5, "{x}: {got} {want}");
        }
    }

    /// A round with no length, a direction of none and numbers that are not finite have no edge.
    #[test]
    fn a_hostile_round_has_no_far_edge() {
        let plane = Plane::from_normal(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let ends = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)];
        let edge = |ends, radii, way| shadow_far_edge(&plane, ends, radii, way, &[], 1e-6);
        assert!(edge([Vec3::ZERO; 2], [1.0; 2], Vec2::new(0.0, 1.0)).is_empty());
        assert!(edge(ends, [1.0; 2], Vec2::ZERO).is_empty());
        assert!(edge(ends, [f64::NAN; 2], Vec2::new(0.0, 1.0)).is_empty());
        let far = Vec3::new(f64::INFINITY, 0.0, 0.0);
        assert!(edge([Vec3::ZERO, far], [1.0; 2], Vec2::new(0.0, 1.0)).is_empty());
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
}
