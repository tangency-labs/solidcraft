//! How near two bodies can come while one travels past the other, from the gaps measured at the
//! two ends of the travel.
//!
//! Let `d(s)` be the least distance between the bodies once no point of the moving one is more
//! than `s` from where it started, and `p`, `q` their nearest points there. After a further
//! travel `t` the same two points are at most `d(s) + t` apart, so `d(s + t) <= d(s) + t`; read
//! backwards, `d(s + t) >= d(s) - t`. The gap changes no faster than the body moves. Between two
//! ends a travel `m` apart, with gaps `d0` and `d1`, it is therefore at least `d0 - s` and at
//! least `d1 - (m - s)`. The larger of the two is least where they are equal, and is
//! `(d0 + d1 - m) / 2` there ([`gap_floor`]). The same step gives the most it can be
//! ([`gap_ceiling`]).
//!
//! A body that slides travels as far as the slide. One that turns by an angle `a` about an axis
//! travels at most `r * a`, `r` being its farthest reach from that axis ([`reach_from_axis`]).
//!
//! Nothing here reads a body: a caller measures the gaps and says how far the body travels.

use std::f64::consts::{FRAC_PI_4, TAU};

use cad_values::Vec3;

use crate::affine::{Matrix, apply_point, concat, rotation, translation_of};
use crate::det;
use crate::values::Aabb3;
use crate::vec_geom::{Vec3Geom, line_point_distance};

/// The least the gap can be anywhere on a travel of `travel`, where it is at least `start` at
/// one end and at least `end` at the other. Negative where the bodies may pass into each other
/// by that much of the travel. An end nothing is known of is `f64::NEG_INFINITY`: the other end
/// alone then bounds the gap.
///
/// `start` and `end` may themselves be lower bounds that do not fit together (further apart than
/// `travel`): the nearer one is then too low, and the bound from the other end is the better one.
#[must_use]
pub fn gap_floor(start: f64, end: f64, travel: f64) -> f64 {
    ((start + end - travel) / 2.0)
        .max(start - travel)
        .max(end - travel)
}

/// The most the gap can be anywhere on a travel of `travel`, where it is at most `start` at one
/// end and at most `end` at the other. An end nothing is known of is `f64::INFINITY`.
#[must_use]
pub fn gap_ceiling(start: f64, end: f64, travel: f64) -> f64 {
    ((start + end + travel) / 2.0)
        .min(start + travel)
        .min(end + travel)
}

/// How far the points of one body go past another on the way from the position `from` to `to`, at
/// most, where they go at most `rate` for each unit of it ([`slide_apart`]). The same either way.
#[must_use]
pub fn travel_between(rate: f64, from: f64, to: f64) -> f64 {
    rate * (to - from).abs()
}

/// The most the gap of two shapes differs from the gap of the bodies they stand for, where the
/// one is nowhere more than `a` off its body and the other nowhere more than `b`. Each end of the
/// shortest way between the shapes has a point of its body that near, and the other way round, so
/// either gap is at most the other and the two put together.
#[must_use]
pub fn gap_error(a: f64, b: f64) -> f64 {
    a + b
}

/// The least and the most a gap can be that was measured as `gap` and is known to `error`
/// ([`gap_error`]). The least is below 0 where the bodies may pass into each other by that much.
#[must_use]
pub fn gap_range(gap: f64, error: f64) -> [f64; 2] {
    [gap - error, gap + error]
}

/// The most any point of the box `b` is moved apart by the two maps `m` and `n`: how far the one
/// is from the other over that box. The difference of two affine maps is affine, and the length
/// of an affine map's value is convex, so it is greatest at a corner. 0 for an empty box.
#[must_use]
pub fn moved_apart(b: &Aabb3, m: &Matrix, n: &Matrix) -> f64 {
    greatest_at_a_corner(b, |p| {
        let (at_m, at_n) = (
            apply_point(m, [p.x, p.y, p.z]),
            apply_point(n, [p.x, p.y, p.z]),
        );
        Vec3::new(at_m[0], at_m[1], at_m[2]).distance(Vec3::new(at_n[0], at_n[1], at_n[2]))
    })
}

/// The greatest of `of`, a length, at the corners of `b`: 0 for an empty box, infinite where one
/// is not a number.
fn greatest_at_a_corner(b: &Aabb3, of: impl Fn(Vec3) -> f64) -> f64 {
    let mut most = 0.0_f64;
    // The images are the corners themselves: only the calls count.
    let _ = b.image_bounds(|p| {
        let length = of(p);
        most = if length.is_finite() {
            most.max(length)
        } else {
            f64::INFINITY
        };
        p
    });
    most
}

/// What a part that slides is moved by for each unit of a travel of `travel`, told from bodies
/// placed at its two ends: `placed` gives, for each body, the inverse of its placement at the
/// start and its placement at the end. The body that went farthest tells it, so those that stand
/// still may be among them. `None` without a body or a travel.
#[must_use]
pub fn slide_per_unit(placed: impl IntoIterator<Item = [Matrix; 2]>, travel: f64) -> Option<Vec3> {
    if !(travel.is_finite() && travel != 0.0) {
        return None;
    }
    let ways = placed.into_iter().map(|[back, now]| {
        let [_, _, _, [x, y, z, _]] = concat(&back, &now);
        Vec3::new(x, y, z)
    });
    ways.max_by(|a, b| a.len2().total_cmp(&b.len2()))
        .map(|way| way * (1.0 / travel))
}

/// The farthest any point of a body is from where a slide by `slide` for each unit of a travel
/// has it after `travel`. The box `b` holds the body at the start; `back` is the inverse of its
/// placement there and `now` its placement after the travel. A `slide` of nothing asks how far it
/// is from where it started.
#[must_use]
pub fn off_the_slide(b: &Aabb3, back: &Matrix, now: &Matrix, slide: Vec3, travel: f64) -> f64 {
    let way = slide * travel;
    moved_apart(
        b,
        &concat(back, now),
        &translation_of([way.x, way.y, way.z]),
    )
}

/// The farthest any point of one body moves against another for each unit of a travel, the two
/// sliding by `a` and `b` for each: a slide moves every point alike, so against the other body it
/// goes the difference of the two.
#[must_use]
pub fn slide_apart(a: Vec3, b: Vec3) -> f64 {
    a.distance(b)
}

/// The box holding every point of `b` while it slides along `along` from `from` to `to` (in
/// lengths of `along`): of a box moved straight, the box of its two ends.
#[must_use]
pub fn box_over_slide(b: &Aabb3, along: Vec3, from: f64, to: f64) -> Aabb3 {
    let at = |s: f64| b.image_bounds(|p| p + along * s);
    at(from).union(&at(to))
}

/// The farthest a point of the box `b` is from the axis through `on_axis` along `axis`. The
/// distance from a line is convex, so it is greatest at a corner. 0 for an empty box; not finite
/// where a number given is not.
#[must_use]
pub fn reach_from_axis(b: &Aabb3, on_axis: Vec3, axis: Vec3) -> f64 {
    greatest_at_a_corner(b, |p| line_point_distance(on_axis, axis, p))
}

/// A box holding every point of `b` while it turns about the axis through `on_axis` along `axis`
/// from the angle `from` to `to` (radians; `b` is where the body is at 0).
///
/// The turn is taken in pieces of at most an eighth of a circle. Over one, a point at the
/// distance `r` from the axis leaves the straight line between its two ends by at most the
/// arc's rise, `r (1 - cos(piece / 2))`, and that line lies in the box of the two ends: that
/// box, grown by the rise at the farthest reach, holds the piece. A whole circle or more is one
/// circle. The box of everything where the axis has no direction or a number is not finite.
#[must_use]
pub fn box_over_turn(b: &Aabb3, on_axis: Vec3, axis: Vec3, from: f64, to: f64) -> Aabb3 {
    let everything = Aabb3 {
        min: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        max: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
    };
    if b.is_empty() {
        return *b;
    }
    let turn = (to - from).clamp(-TAU, TAU);
    let reach = reach_from_axis(b, on_axis, axis);
    if !(turn.is_finite() && reach.is_finite()) {
        return everything;
    }
    let pieces = (turn.abs() / FRAC_PI_4).ceil().max(1.0);
    let rise = reach * (1.0 - det::cos(turn / pieces / 2.0));
    let (point, along) = ([on_axis.x, on_axis.y, on_axis.z], [axis.x, axis.y, axis.z]);
    let mut over = Aabb3::EMPTY;
    let mut k = 0.0;
    while k <= pieces {
        let Ok(m) = rotation(point, along, from + turn * (k / pieces)) else {
            return everything;
        };
        over = over.union(&b.image_bounds(|p| {
            let [x, y, z] = apply_point(&m, [p.x, p.y, p.z]);
            Vec3::new(x, y, z)
        }));
        k += 1.0;
    }
    over.inflated(rise)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::IDENTITY;

    fn cube(lo: [f64; 3], size: f64) -> Aabb3 {
        let min = Vec3::new(lo[0], lo[1], lo[2]);
        Aabb3 {
            min,
            max: min + Vec3::new(size, size, size),
        }
    }

    /// A point passing another at (0, 3): the gap at `x` is √(x² + 9). From x = -4 to 4 it is 5
    /// at both ends and 3 in the middle; the bound, (5 + 5 - 8) / 2 = 1, lies below it.
    #[test]
    fn the_floor_lies_below_every_gap_between_the_ends() {
        let gap = |x: f64| (x * x + 9.0).sqrt();
        assert_eq!(gap_floor(gap(-4.0), gap(4.0), 8.0), 1.0);
        for (from, to) in [(-4.0, 4.0), (-9.0, 2.0), (0.0, 7.5), (-0.1, 0.1)] {
            let (floor, ceiling) = (
                gap_floor(gap(from), gap(to), to - from),
                gap_ceiling(gap(from), gap(to), to - from),
            );
            for k in 0..=1000 {
                let d = gap(from + (to - from) * f64::from(k) / 1000.0);
                assert!(
                    floor <= d + 1e-12 && d <= ceiling + 1e-12,
                    "{from} to {to}: {d}"
                );
            }
        }
    }

    /// A body that goes straight at a wall and back closes the gap as fast as it moves, so the
    /// bound is reached: 5 mm away at both ends of an 8 mm travel it came to 1 mm.
    #[test]
    fn the_floor_is_reached_by_a_body_going_straight_there_and_back() {
        let gap = |s: f64| 5.0 - s.min(8.0 - s);
        assert_eq!(gap_floor(gap(0.0), gap(8.0), 8.0), gap(4.0));
        assert_eq!(gap(4.0), 1.0);
    }

    /// An end nothing is known of leaves the bound from the other: 5 mm less the 2 mm travelled.
    #[test]
    fn one_known_end_bounds_the_gap_alone() {
        assert_eq!(gap_floor(f64::NEG_INFINITY, 5.0, 2.0), 3.0);
        assert_eq!(gap_floor(5.0, f64::NEG_INFINITY, 2.0), 3.0);
        assert_eq!(gap_ceiling(f64::INFINITY, 5.0, 2.0), 7.0);
        // Two lower bounds further apart than the travel: the 1 is too low, 9 - 2 holds.
        assert_eq!(gap_floor(1.0, 9.0, 2.0), 7.0);
        assert_eq!(gap_ceiling(1.0, 9.0, 2.0), 3.0);
    }

    /// Half a unit's travel for each unit of the way, over the 6 from 1 to 7 or back: 3.
    #[test]
    fn a_way_is_as_long_back_as_forth() {
        assert_eq!(travel_between(0.5, 1.0, 7.0), 3.0);
        assert_eq!(travel_between(0.5, 7.0, 1.0), 3.0);
        assert_eq!(travel_between(0.0, 1.0, 7.0), 0.0);
    }

    /// A bore of radius 5 and a round bar of radius 3 in it, 2 apart, measured on squares with
    /// their corners on the circles: the bore's come nearer the axis by up to 5·(1 - √½) = 1.464
    /// and the bar's by 3·(1 - √½) = 0.879. Turned the same way they are 5·√½ - 3·√½ = 1.414
    /// apart (their sides), and with the bar's corner on the bore's side 5·√½ - 3 = 0.536. The true
    /// 2 lies in the range of each. What is measured as nothing may be apart by all of the error.
    #[test]
    fn the_range_of_a_gap_measured_on_shapes_beside_the_bodies() {
        let half = 0.5_f64.sqrt();
        let error = gap_error(5.0 * (1.0 - half), 3.0 * (1.0 - half));
        assert!((error - 8.0 * (1.0 - half)).abs() < 1e-12);
        for measured in [2.0 * half, 5.0 * half - 3.0] {
            let [least, most] = gap_range(measured, error);
            assert!(least < 2.0 && 2.0 < most, "{measured}: {least} to {most}");
        }
        assert_eq!(gap_range(3.0, 0.5), [2.5, 3.5]);
        assert_eq!(gap_range(0.0, 0.25), [-0.25, 0.25]);
    }

    /// Two moves are as far apart as at the worst corner: 3-4-5 for two shifts, and for a quarter
    /// turn about z of the corner (10, 10), 10·√2·√2 = 20.
    #[test]
    fn moves_are_compared_at_the_corners() {
        let b = cube([0.0, 0.0, 0.0], 10.0);
        let (m, n) = (
            translation_of([3.0, 0.0, 1.0]),
            translation_of([0.0, 4.0, 1.0]),
        );
        assert!((moved_apart(&b, &m, &n) - 5.0).abs() < 1e-12);
        let quarter = rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).unwrap();
        assert!((moved_apart(&b, &IDENTITY, &quarter) - 20.0).abs() < 1e-12);
        assert_eq!(moved_apart(&b, &m, &m), 0.0);
        assert_eq!(moved_apart(&Aabb3::EMPTY, &m, &n), 0.0);
        let mut broken = IDENTITY;
        broken[3][0] = f64::NAN;
        assert_eq!(moved_apart(&b, &IDENTITY, &broken), f64::INFINITY);
    }

    /// Two bodies placed 5 mm along x, and turned there, at the start: the one stands still, the
    /// other goes from (5, 0, 0) to (8, 4, 0) over a travel of -2, so 1.5 and 2 mm back for each
    /// unit. Its turn does not count.
    #[test]
    fn the_body_that_went_farthest_tells_the_slide() {
        let quarter = |way: f64| {
            rotation([0.0; 3], [0.0, 0.0, 1.0], way * std::f64::consts::FRAC_PI_2).unwrap()
        };
        let start = concat(&quarter(1.0), &translation_of([5.0, 0.0, 0.0]));
        let back = concat(&translation_of([-5.0, 0.0, 0.0]), &quarter(-1.0));
        let end = concat(&quarter(1.0), &translation_of([8.0, 4.0, 0.0]));
        let (still, gone) = ([back, start], [back, end]);
        for placed in [[still, gone], [gone, still]] {
            let along = slide_per_unit(placed, -2.0).unwrap();
            assert!(
                along.distance(Vec3::new(-1.5, -2.0, 0.0)) < 1e-12,
                "{along:?}"
            );
        }
        assert_eq!(
            slide_per_unit([still], 3.0).map(|v| v.len() < 1e-12),
            Some(true)
        );
        assert_eq!(slide_per_unit([], 3.0), None);
        assert_eq!(slide_per_unit([gone], 0.0), None);
        assert_eq!(slide_per_unit([gone], f64::NAN), None);
    }

    /// A 10 mm cube placed at (5, 0, 0) and turned there, then at (8, 4, 0) turned alike, slid by
    /// (3, 4, 0). A slide of (0.6, 0.8, 0) for each unit takes it there in 5; after 4 it expects
    /// it at (2.4, 3.2, 0), 1 mm short. From where it started it is 5 mm. A cube turned by a
    /// quarter about z where it stands is off by 10·√2·√2 = 20 mm, at its corner (10, 10).
    #[test]
    fn a_body_is_held_against_its_slide() {
        let b = cube([0.0, 0.0, 0.0], 10.0);
        let quarter = |way: f64| {
            rotation([0.0; 3], [0.0, 0.0, 1.0], way * std::f64::consts::FRAC_PI_2).unwrap()
        };
        let back = concat(&translation_of([-5.0, 0.0, 0.0]), &quarter(-1.0));
        let now = concat(&quarter(1.0), &translation_of([8.0, 4.0, 0.0]));
        let slide = Vec3::new(0.6, 0.8, 0.0);
        for (slide, travel, off) in [(slide, 5.0, 0.0), (slide, 4.0, 1.0), (Vec3::ZERO, 5.0, 5.0)] {
            let got = off_the_slide(&b, &back, &now, slide, travel);
            assert!((got - off).abs() < 1e-12, "{slide:?} for {travel}: {got}");
        }
        let turned = off_the_slide(&b, &IDENTITY, &quarter(1.0), Vec3::ZERO, 0.0);
        assert!((turned - 20.0).abs() < 1e-12, "{turned}");
        let nowhere = off_the_slide(&b, &IDENTITY, &IDENTITY, Vec3::new(f64::NAN, 0.0, 0.0), 1.0);
        assert_eq!(nowhere, f64::INFINITY);
    }

    /// Slides at right angles, 3 and 4 mm for each unit, part by √(3² + 4²) = 5. The same slide
    /// parts nothing, and against a body that stands still it counts in full.
    #[test]
    fn two_slides_part_by_their_difference() {
        let (a, b) = (Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0));
        assert_eq!(slide_apart(a, b), 5.0);
        assert_eq!(slide_apart(b, b), 0.0);
        assert_eq!(slide_apart(Vec3::ZERO, b), 4.0);
    }

    #[test]
    fn a_slide_fills_the_box_of_its_two_ends() {
        let b = cube([0.0, 0.0, 0.0], 10.0);
        let over = box_over_slide(&b, Vec3::new(1.0, 0.0, 0.0), 30.0, -5.0);
        assert_eq!(over.min, Vec3::new(-5.0, 0.0, 0.0));
        assert_eq!(over.max, Vec3::new(40.0, 10.0, 10.0));
        assert!(box_over_slide(&Aabb3::EMPTY, Vec3::new(1.0, 0.0, 0.0), 0.0, 1.0).is_empty());
    }

    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// The corner (10, 10) of a cube on the origin is √200 from the z axis; from a vertical line
    /// through (10, 0) the farthest corner is (0, 10), as far.
    #[test]
    fn the_reach_is_the_farthest_corners() {
        let b = cube([0.0, 0.0, 0.0], 10.0);
        let diagonal = 200.0_f64.sqrt();
        assert!((reach_from_axis(&b, Vec3::ZERO, Z) - diagonal).abs() < 1e-12);
        assert!(
            (reach_from_axis(&b, Vec3::new(10.0, 0.0, 7.0), Z * -3.0) - diagonal).abs() < 1e-12
        );
        assert_eq!(reach_from_axis(&Aabb3::EMPTY, Vec3::ZERO, Z), 0.0);
        assert!(!reach_from_axis(&b, Vec3::new(f64::NAN, 0.0, 0.0), Z).is_finite());
    }

    /// A point at (10, 0) turned from -90 to 90 degrees reaches x = 10 halfway, where neither
    /// end's box does (both have x = 0). Over any turn the box holds every place on the way, and
    /// goes past the farthest of them by no more than the rise of a 45 degree arc.
    #[test]
    fn a_turn_stays_in_its_box() {
        let b = Aabb3 {
            min: Vec3::new(10.0, 0.0, 0.0),
            max: Vec3::new(10.0, 0.0, 0.0),
        };
        let half = std::f64::consts::FRAC_PI_2;
        let over = box_over_turn(&b, Vec3::ZERO, Z, -half, half);
        assert!(over.max.x >= 10.0 && over.max.x < 10.0 + 0.77, "{over:?}");
        assert!(over.max.y >= 10.0 && over.min.y <= -10.0, "{over:?}");
        let b = cube([3.0, -2.0, 1.0], 10.0);
        let axis = Vec3::new(1.0, 2.0, 2.0);
        for (from, to) in [(0.0, 0.3), (1.0, -2.5), (0.2, 7.0), (0.0, 40.0)] {
            let over = box_over_turn(&b, Vec3::new(1.0, 1.0, 0.0), axis, from, to);
            for k in 0..=500 {
                let angle = from + (to - from) * f64::from(k) / 500.0;
                let m = rotation([1.0, 1.0, 0.0], [1.0, 2.0, 2.0], angle).unwrap();
                let _ = b.image_bounds(|p| {
                    let [x, y, z] = apply_point(&m, [p.x, p.y, p.z]);
                    let held = |lo: f64, v: f64, hi: f64| lo - 1e-12 <= v && v <= hi + 1e-12;
                    assert!(
                        held(over.min.x, x, over.max.x)
                            && held(over.min.y, y, over.max.y)
                            && held(over.min.z, z, over.max.z),
                        "{from} to {to} at {angle}"
                    );
                    p
                });
            }
        }
    }

    #[test]
    fn a_turn_about_nothing_rules_nothing_out() {
        let b = cube([0.0, 0.0, 0.0], 10.0);
        for (axis, to) in [(Vec3::ZERO, 1.0), (Z, f64::NAN), (Z, f64::INFINITY)] {
            let over = box_over_turn(&b, Vec3::ZERO, axis, 0.0, to);
            assert!(
                over.max.x == f64::INFINITY || over.min.x <= -14.0,
                "{over:?}"
            );
        }
        assert!(box_over_turn(&Aabb3::EMPTY, Vec3::ZERO, Z, 0.0, 1.0).is_empty());
    }
}
