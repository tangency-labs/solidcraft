use super::{corner_lift, past_patches, past_sheet, PastLoop};
use crate::fill::{fill_loop, LoopFill};
use crate::spline::NurbsSurface;
use cad_values::Vec3;

const TURN: f64 = std::f64::consts::PI / 180.0;

fn at(corners: &[[f64; 3]], k: usize) -> Vec3 {
    let [x, y, z] = corners[k % corners.len()];
    Vec3::new(x, y, z)
}

/// `each` points on every line of the closed loop of `corners`, and the directions at its corners.
fn lines(corners: &[[f64; 3]], each: usize) -> (Vec<Vec3>, Vec<[Vec3; 2]>) {
    let n = corners.len();
    let points = (0..n * each).map(|i| {
        let (a, b) = (at(corners, i / each), at(corners, i / each + 1));
        a + (b - a) * ((i % each) as f64 / each as f64)
    });
    let turns = (0..n).map(|k| {
        [
            at(corners, k) - at(corners, k + n - 1),
            at(corners, k + 1) - at(corners, k),
        ]
    });
    (points.collect(), turns.collect())
}

/// A square 200 wide, the middles of two opposite sides `out` out and `up` up. Half a turn about z
/// carries the loop into itself, so its mean plane is horizontal.
fn pulled(up: f64, out: f64) -> [[f64; 3]; 6] {
    let y = 100.0 + out;
    let s = 100.0;
    [
        [-s, -s, 0.0],
        [0.0, -y, up],
        [s, -s, 0.0],
        [s, s, 0.0],
        [0.0, y, up],
        [-s, s, 0.0],
    ]
}

/// At a pulled middle the sides leave with slopes `-+up / L` in the plan directions
/// `(-+100, out) / L`: the slope along the bisector is `(2 up / L) / (2 out / L) = up / out`. The
/// loop's size is the square's diagonal, 200 sqrt 2, while `out` is under 41. So 20 up and 2 out give
/// 0.07 * 10 * 200 sqrt 2 / 20 = 9.8995, and 20 up and 40 out 0.07 * 0.5 * 200 sqrt 2 / 20 = 0.49497
/// (the square's own corners are flatter: 0.1857 over 1.1210).
#[test]
fn a_corners_lift_is_its_slope_times_the_loops_size_over_its_height() {
    let diagonal = 200.0 * 2.0f64.sqrt();
    for (up, out) in [(20.0, 2.0), (20.0, 40.0), (5.0, 2.0)] {
        let want = 0.07 * (up / out) * diagonal / up;
        let (points, turns) = lines(&pulled(up, out), 16);
        let got = corner_lift(&points, &turns, TURN).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{up} up, {out} out: {got}, by hand {want}"
        );
        // A hundredth and a hundred times the size, turned and 1e5 away: a share has no unit.
        for scale in [0.01, 1.0, 100.0] {
            let (c, s) = (0.6, 0.8);
            let turn = |p: &Vec3| Vec3::new(c * p.x - s * p.z, p.y, s * p.x + c * p.z) * scale;
            let there: Vec<Vec3> = points
                .iter()
                .map(|p| turn(p) + Vec3::new(1e5, -2e5, 3e5) * scale)
                .collect();
            let turned: Vec<[Vec3; 2]> = turns.iter().map(|[a, b]| [turn(a), turn(b)]).collect();
            let moved = corner_lift(&there, &turned, TURN).unwrap();
            assert!((moved - want).abs() < 1e-8 * want, "at {scale}: {moved}");
        }
    }
}

/// The same corner pulled in instead of out forces the same slope, and one
/// straight on in plan one without bound. A flat loop and one of two corners give no lift.
#[test]
fn inward_and_upright_corners_and_loops_without_any() {
    let lift = |c: &[[f64; 3]]| {
        let (points, turns) = lines(c, 16);
        corner_lift(&points, &turns, TURN)
    };
    let want = 0.07 * 10.0 * 200.0 * 2.0f64.sqrt() / 20.0;
    assert!((lift(&pulled(20.0, -2.0)).unwrap() - want).abs() < 1e-9 * want);
    assert!(lift(&pulled(20.0, 0.0)).unwrap() > 1e6);
    assert_eq!(lift(&pulled(0.0, 20.0)), None);
    let (points, turns) = lines(&pulled(20.0, 2.0), 16);
    assert_eq!(corner_lift(&points, &turns[1..3], TURN), None);
}

/// The surface `z = x^2 + 3 (1 - x^2)(1 - y^2)` over the square of half width `w`: one biquadratic
/// Bezier patch whose control values are the polar forms at `(-w, -w)`, `(-w, w)` and `(w, w)`.
fn cushion(w: f64) -> NurbsSurface {
    let (x, x2) = ([-w, 0.0, w], [w * w, -w * w, w * w]);
    let q = x2.map(|s| 1.0 - s);
    let mut points = Vec::new();
    for j in 0..3 {
        for i in 0..3 {
            points.push(Vec3::new(x[i], x[j], x2[i] + 3.0 * q[i] * q[j]));
        }
    }
    let knots = vec![-w, -w, -w, w, w, w];
    NurbsSurface::new([2, 2], [knots.clone(), knots], &points, &[1.0; 9]).unwrap()
}

/// The points of that surface over the square `|x|, |y| <= 1`'s sides, where its height is `x^2`.
fn cushion_loop() -> Vec<Vec3> {
    let square = [
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
    ];
    lines(&square, 16)
        .0
        .into_iter()
        .map(|p| Vec3::new(p.x, p.y, p.x * p.x))
        .collect()
}

fn is_two(past: Option<PastLoop>) {
    let past = past.expect("the surface leaves its loop");
    assert!(
        (past.distance - 2.0).abs() <= 1e-3 && (past.height - 1.0).abs() < 1e-12,
        "{past:?}"
    );
}

/// Inside the loop `z = 3 - 2 x^2 - 3 y^2 (1 - x^2)` is highest at the middle, 3, and the loop runs
/// from 0 to 1: 2 past it. Over the square of half width 2 the surface climbs to 31 at the corners,
/// outside the loop, which doesn't count.
#[test]
fn the_distance_past_a_loop_is_the_surfaces_inside_it() {
    let points = cushion_loop();
    is_two(past_patches(&points, &[&cushion(1.0)]));
    let sheet = |crown: f64| LoopFill {
        surface: cushion(2.0),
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
    is_two(past_sheet(&points, &sheet(0.0)));
    // A crown of 0.4 asks for 0.4 * 4 sqrt 2 = 2.26 upwards, one of -0.4 for as much downwards.
    assert_eq!(past_sheet(&points, &sheet(0.4)), None);
    is_two(past_sheet(&points, &sheet(-0.4)));
}

/// The least-bending sheet over a square with the middles of two sides 2 out and 20 up runs out by
/// more than the loop's own height, and its lift said so; pulled 80 out it stays, and so does a
/// saddle over a circle, which has no corner.
#[test]
fn a_sheet_over_a_steep_corner_leaves_its_loop_and_others_stay() {
    for (out, leaves) in [(2.0, true), (80.0, false)] {
        let corners = pulled(20.0, out);
        let mut point =
            |k: usize, t: f64| Some(at(&corners, k) + (at(&corners, k + 1) - at(&corners, k)) * t);
        let fill = fill_loop(6, &mut point, 1e-2, 0.0).unwrap();
        let (points, turns) = lines(&corners, 64);
        let past = past_sheet(&points, &fill);
        assert_eq!(corner_lift(&points, &turns, TURN).unwrap() > 1.0, leaves);
        assert_eq!(
            past.is_some_and(|p| p.distance > p.height),
            leaves,
            "{out} out: {past:?}"
        );
        assert_eq!(past.is_some(), leaves, "{out} out: {past:?}");
    }
    let mut saddle = |_: usize, t: f64| {
        let a = std::f64::consts::TAU * t;
        Some(Vec3::new(
            100.0 * a.cos(),
            100.0 * a.sin(),
            10.0 * (2.0 * a).cos(),
        ))
    };
    let fill = fill_loop(1, &mut saddle, 1e-3, 0.0).unwrap();
    let points: Vec<Vec3> = (0..256)
        .filter_map(|i| saddle(0, f64::from(i) / 256.0))
        .collect();
    assert_eq!(past_sheet(&points, &fill), None);
}
