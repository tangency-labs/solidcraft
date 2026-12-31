use super::{past_patches, past_sheet, turning_joints, PastLoop};
use crate::fill::{fill_loop, LoopFill};
use crate::spline::NurbsSurface;
use cad_geom::det::DetMath as _;
use cad_values::Vec3;

/// 0.05 degrees.
const ANGLE: f64 = std::f64::consts::PI / 3600.0;

fn at(corners: &[[f64; 3]], k: usize) -> Vec3 {
    let [x, y, z] = corners[k % corners.len()];
    Vec3::new(x, y, z)
}

/// `each` points on every line of the closed loop of `corners`.
fn lines(corners: &[[f64; 3]], each: usize) -> Vec<Vec3> {
    (0..corners.len() * each)
        .map(|i| {
            let (a, b) = (at(corners, i / each), at(corners, i / each + 1));
            a + (b - a) * ((i % each) as f64 / each as f64)
        })
        .collect()
}

/// A square 200 wide, the middles of its first `pulled` sides `out` out and `up` up.
fn pulled(pulled: usize, up: f64, out: f64) -> Vec<[f64; 3]> {
    let (s, o) = (100.0, 100.0 + out);
    let corners = [[-s, -s, 0.0], [s, -s, 0.0], [s, s, 0.0], [-s, s, 0.0]];
    let middles = [[0.0, -o, up], [o, 0.0, up], [0.0, o, up], [-o, 0.0, up]];
    let mut found = Vec::new();
    for (k, (corner, middle)) in corners.into_iter().zip(middles).enumerate() {
        found.push(corner);
        if k < pulled {
            found.push(middle);
        }
    }
    found
}

/// The surface `z = up (x^2 + 3 (1 - x^2)(1 - y^2))` over the square of half width `w`: one biquadratic
/// Bezier patch whose control values are the polar forms at `(-w, -w)`, `(-w, w)` and `(w, w)`.
fn cushion(w: f64, up: f64) -> NurbsSurface {
    let (x, x2) = ([-w, 0.0, w], [w * w, -w * w, w * w]);
    let q = x2.map(|s| 1.0 - s);
    let mut points = Vec::new();
    for j in 0..3 {
        for i in 0..3 {
            points.push(Vec3::new(x[i], x[j], up * (x2[i] + 3.0 * q[i] * q[j])));
        }
    }
    let knots = vec![-w, -w, -w, w, w, w];
    NurbsSurface::new([2, 2], [knots.clone(), knots], &points, &[1.0; 9]).unwrap()
}

/// The points of that surface over the square `|x|, |y| <= 1`'s sides, where its height is `up x^2`.
fn cushion_loop(up: f64) -> Vec<Vec3> {
    let square = [
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
    ];
    lines(&square, 16)
        .into_iter()
        .map(|p| Vec3::new(p.x, p.y, up * p.x * p.x))
        .collect()
}

fn is_two(past: Option<PastLoop>) {
    let past = past.expect("the surface leaves its loop");
    assert!(
        (past.distance - 2.0).abs() <= 2e-3 && (past.height - 1.0).abs() < 1e-12,
        "{past:?}"
    );
}

/// Inside the loop `z = 3 - 2 x^2 - 3 y^2 (1 - x^2)` is highest at the middle, 3, and the loop runs
/// from 0 to 1: 2 past it. Over the square of half width 2 the surface climbs to 31 at the corners,
/// outside the loop, which doesn't count.
#[test]
fn the_distance_past_a_loop_is_the_surfaces_inside_it() {
    let points = cushion_loop(1.0);
    is_two(past_patches(&points, &[&cushion(1.0, 1.0)], ANGLE));
    let sheet = |crown: f64| LoopFill {
        surface: cushion(2.0, 1.0),
        origin: Vec3::ZERO,
        axes: [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
        normal: Vec3::new(0.0, 0.0, 1.0),
        counter_clockwise: true,
        deviation: 0.0,
        evaluations: 0,
        crown,
        crowned: 0,
        crown_drift: 0.0,
    };
    is_two(past_sheet(&points, &sheet(0.0), ANGLE));
    // A crown of 0.4 asks for 0.4 * 4 sqrt 2 = 2.26 upwards, one of -0.4 for as much downwards.
    assert_eq!(past_sheet(&points, &sheet(0.4), ANGLE), None);
    is_two(past_sheet(&points, &sheet(-0.4), ANGLE));
}

/// The same surface and loop turned 20 degrees about y: the heights are over the loop's own plane, so it
/// is still 2 past. Along the turned z it would be about 1.55, for the loop itself then climbs to 1.28.
#[test]
fn the_heights_are_over_the_loops_own_plane() {
    let a = 20.0f64.to_radians();
    let (c, s) = (a.det_cos(), a.det_sin());
    let turned = |x: f64, y: f64, z: f64| Vec3::new(c * x + s * z, y, c * z - s * x);
    let points: Vec<Vec3> = cushion_loop(1.0)
        .into_iter()
        .map(|p| turned(p.x, p.y, p.z))
        .collect();
    let level = cushion(1.0, 1.0);
    let mut net = Vec::new();
    for j in 0..3 {
        for i in 0..3 {
            let p = level.point(i, j);
            net.push(turned(p.x, p.y, p.z));
        }
    }
    let knots = vec![-1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
    let tilted = NurbsSurface::new([2, 2], [knots.clone(), knots], &net, &[1.0; 9]).unwrap();
    is_two(past_patches(&points, &[&tilted], ANGLE));
}

/// A square with a side in two pieces has four corners: the pieces run straight on. So they do, for
/// an angle of 1 degree, where the second sets off 0.9 degrees aside, and not at 1.1. A loop of one
/// smooth side has no corner, and a side of no direction counts at both its ends.
#[test]
fn a_joint_turns_where_the_directions_differ_by_more_than_the_angle() {
    let toward = |deg: f64| {
        let a = deg.to_radians();
        Some(Vec3::new(a.det_cos(), a.det_sin(), 0.0))
    };
    let square = |second: f64| {
        let first = [toward(0.0), toward(0.0)];
        let second = [toward(second), toward(0.0)];
        let rest = [90.0, 180.0, 270.0].map(|d| [toward(d), toward(d)]);
        [&[first, second][..], &rest[..]].concat()
    };
    let one = 1.0f64.to_radians();
    assert_eq!(turning_joints(&square(0.0), one), 4);
    assert_eq!(turning_joints(&square(0.9), one), 4);
    assert_eq!(turning_joints(&square(1.1), one), 5);
    assert_eq!(turning_joints(&[[toward(30.0), toward(30.0)]], one), 0);
    let mut unknown = square(0.0);
    unknown[1] = [None, None];
    assert_eq!(turning_joints(&unknown, one), 5);
}

/// The same surface `up` high leaves its loop by `2 up`, always twice the loop's height. The loop's
/// farthest points from its middle are the corners, `sqrt 2` off, so what counts is
/// `sqrt 2 tan 0.05 = 0.0012342`, or `up` = 0.00061710.
#[test]
fn a_distance_that_hardly_tilts_the_surface_is_not_told() {
    let past = |up: f64| past_patches(&cushion_loop(up), &[&cushion(1.0, up)], ANGLE);
    assert_eq!(past(0.000_61), None);
    let told = past(0.000_625).expect("over the least distance").distance;
    assert!((told - 0.001_25).abs() < 2e-6, "{told}");
}

/// The least-bending sheet over a square with the middle of a side 2 out and 20 up runs out by more
/// than the loop's own height, and with four middles 21 out, whose corners add up, by over a half.
/// With one middle 80 out it stays, and so does a saddle over a circle, which has no corner.
#[test]
fn a_sheet_over_steep_corners_leaves_its_loop_and_others_stay() {
    for (sides, out, share) in [(1, 2.0, 1.0), (4, 21.0, 0.5), (1, 80.0, 0.0)] {
        let corners = pulled(sides, 20.0, out);
        let mut point =
            |k: usize, t: f64| Some(at(&corners, k) + (at(&corners, k + 1) - at(&corners, k)) * t);
        let fill = fill_loop(corners.len(), &mut point, 1e-2, 0.0).unwrap();
        let past = past_sheet(&lines(&corners, 64), &fill, ANGLE);
        let over = past.map_or(0.0, |p| p.distance / p.height);
        assert!(
            over >= share && (share > 0.0 || past.is_none()),
            "{sides} sides {out} out: {past:?}"
        );
    }
    let mut saddle = |_: usize, t: f64| {
        let a = std::f64::consts::TAU * t;
        Some(Vec3::new(
            100.0 * a.det_cos(),
            100.0 * a.det_sin(),
            10.0 * (2.0 * a).det_cos(),
        ))
    };
    let fill = fill_loop(1, &mut saddle, 1e-3, 0.0).unwrap();
    let points: Vec<Vec3> = (0..256)
        .filter_map(|i| saddle(0, f64::from(i) / 256.0))
        .collect();
    assert_eq!(past_sheet(&points, &fill, ANGLE), None);
}
