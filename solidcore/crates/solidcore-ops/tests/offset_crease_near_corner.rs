//! One wall of a corner moved out where the top of the part changes slope a little beside that
//! corner, not at it (tangency-labs/solidcraft#33940). Every volume is by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

/// The corner's x.
const S: f64 = 20.0;
/// The part runs from x = 0 to here,
const END: f64 = 40.0;
/// and from its two walls to y = here.
const BACK: f64 = 30.0;

/// The solid over the polygon `points` of `plane`, from `start` to `end` along its normal.
fn prism(plane: &Plane, points: &[[f64; 2]], start: f64, end: f64) -> Body {
    let corners: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    extrude_planar_regions(plane, &[region], start, end).unwrap()
}

/// The height at `x` of a face that has the height `base` at the crease, the slope `left` before
/// it and `right` after it.
fn height(base: f64, crease: f64, [left, right]: [f64; 2], x: f64) -> f64 {
    base + (x - crease) * if x < crease { left } else { right }
}

/// The part: walls y = 0 (x < 20) and y = `slope` (x - 20) in front, y = 30 behind, between a
/// lower face through z = 0 and an upper one through z = 40 at x = `crease` with the slopes
/// `lower` and `upper`.
fn part(slope: f64, crease: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let block = prism(&Plane::XY, &plan, -200.0, 300.0);
    let mut side = Vec::new();
    for x in [-5.0, crease, END + 5.0] {
        if x != crease || lower[0] != lower[1] {
            side.push([x, height(0.0, crease, lower, x)]);
        }
    }
    for x in [END + 5.0, crease, -5.0] {
        if x != crease || upper[0] != upper[1] {
            side.push([x, height(40.0, crease, upper, x)]);
        }
    }
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let between = prism(&upright, &side, -100.0, 100.0);
    boolean(block, between, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// The volume of [`part`] with the front walls moved out by `out`: over x it is `30 - front(x)`
/// deep and `upper(x) - lower(x)` high, `front` the lower of the two walls' lines at an inside
/// corner (`slope < 0`) and the higher at an outside one. Between the ends, the crease and the
/// walls' new corner both are straight in x, so Simpson's rule on each piece is exact.
fn by_hand(slope: f64, crease: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let second = out[1] * (1.0 + slope * slope).sqrt();
    let front = |x: f64| {
        let (a, b) = (-out[0], slope * (x - S) - second);
        if slope < 0.0 {
            a.min(b)
        } else {
            a.max(b)
        }
    };
    let section = |x: f64| {
        (BACK - front(x)) * (height(40.0, crease, upper, x) - height(0.0, crease, lower, x))
    };
    let corner = (S + (second - out[0]) / slope).clamp(0.0, END);
    let at = [0.0, corner.min(crease), corner.max(crease), END];
    at.windows(2)
        .map(|w| {
            (w[1] - w[0]) / 6.0
                * (section(w[0]) + 4.0 * section((w[0] + w[1]) / 2.0) + section(w[1]))
        })
        .sum()
}

const FLAT: [f64; 2] = [0.0, 0.0];

/// Asserts that `b` is a sound body of the volume `want`.
fn holds(b: &Body, want: f64) {
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// The first wall moved out at an inside corner, the top creased 1 mm past it: up to the crease
/// (0.4 mm) the part is right. 9 mm out the crease has to end on the moved wall, which the move
/// can't build: it says so and leaves the part as it was, and never runs the first half of the
/// top on past the crease.
#[test]
fn a_crease_past_an_inside_corner_is_not_run_over() {
    let (slope, crease, upper) = (-0.5, 21.0, [-2.9, 0.1]);
    for (d, builds) in [(0.4, true), (9.0, false)] {
        let b = part(slope, crease, FLAT, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        let moved = offset_faces(&b, &order, &[f.expect("a wall")], d);
        assert_eq!(moved.is_ok(), builds, "{d}");
        let out = if builds { d } else { 0.0 };
        holds(&b, by_hand(slope, crease, FLAT, upper, [out, 0.0]));
    }
}

/// The first wall moved out at an outside corner, the top creased in a valley 8 mm before it: the
/// walls' new corner reaches the crease at 4 mm, and past it the second wall meets the first half
/// of the top.
#[test]
fn a_wall_moves_out_past_a_valley_beside_an_outside_corner() {
    let (slope, crease, upper) = (0.5, 12.0, [0.0, 0.3]);
    for d in [3.0, 4.0, 6.0] {
        let b = part(slope, crease, FLAT, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        offset_faces(&b, &order, &[f.expect("a wall")], d).unwrap();
        holds(&b, by_hand(slope, crease, FLAT, upper, [d, 0.0]));
    }
}
