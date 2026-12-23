use super::*;

/// The walls `thickness` and `-thickness` of the Boundary Surface with `crown` through the sketch
/// `curves`, and the surface's own area.
fn walls(curves: &[(&str, Value)], crown: f64, thickness: f64) -> ([f64; 2], f64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let mut names = Vec::new();
    for (k, (command, params)) in curves.iter().enumerate() {
        run(&mut s, command, params.clone());
        names.push(format!("{}{}", &command["sketch.".len()..][..1], k + 1));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.boundary", json!({"sketch": "S", "curves": names, "crown": crown, "body_name": "B"}));
    let area = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().area;
    let made = [thickness, -thickness].map(|t| {
        run(&mut s, "surface.thicken", json!({"bodies": ["B"], "thickness": t}));
        let wall = volume(&mut s);
        run(&mut s, "edit.undo", json!({}));
        wall
    });
    (made, area)
}

/// Walls that fit a crowned loop's dome are built on both its sides (#37200). Thicken offsets the
/// whole surface under the face, and past the loop that rippled more tightly than anywhere on the
/// dome, so its offset folded: the circle of radius 50 at crown 0.25 (its dome's tightest radius
/// is 8.7) refused a wall of 4, the 120 x 60 ellipse walls of 2 and a slanted quad walls of 1.
///
/// A wall of thickness `t` has the volume `A t + t^2 M + t^3 G / 3` on one side and
/// `A t - t^2 M + t^3 G / 3` on the other, `M` the integral of the surface's mean curvature (twice
/// it) over two and `G` of its Gaussian curvature. The dome is level along its loop, so its
/// normal's turning there is the flat face's and `G` is zero: the two walls add up to `2 A t`.
#[test]
fn walls_that_fit_a_crowned_loop_are_built_on_both_sides() {
    let line = |a: [f64; 2], b: [f64; 2]| ("sketch.line", json!({"points": [a, b]}));
    let arc = |a: [f64; 2], b: [f64; 2]| ("sketch.arc.center_point", json!({"center": [0, 0], "start": a, "end": b}));
    // A quarter of an ellipse as a cubic: its handles are 4 (sqrt 2 - 1) / 3 of the half axes.
    let k = 4.0 / 3.0 * (2f64.sqrt() - 1.0);
    let quarter = |a: [f64; 2], b: [f64; 2]| {
        let (p, q) = ([a[0] + b[0] * k, a[1] + b[1] * k], [b[0] + a[0] * k, b[1] + a[1] * k]);
        ("sketch.spline.control_point", json!({"points": [a, p, q, b]}))
    };
    let round = |f: &dyn Fn([f64; 2], [f64; 2]) -> (&'static str, Value), c: [[f64; 2]; 4]| -> Vec<(&'static str, Value)> {
        (0..4).map(|i| f(c[i], c[(i + 1) % 4])).collect()
    };
    let circle = round(&arc, [[50.0, 0.0], [0.0, 50.0], [-50.0, 0.0], [0.0, -50.0]]);
    let ellipse = round(&quarter, [[60.0, 0.0], [0.0, 30.0], [-60.0, 0.0], [0.0, -30.0]]);
    let slanted = round(&line, [[0.0, 0.0], [90.0, 10.0], [110.0, 70.0], [15.0, 50.0]]);
    for (name, curves, crown, thickness) in
        [("circle", &circle, 0.25, 4.0), ("ellipse", &ellipse, 0.12, 2.0), ("slanted", &slanted, 0.06, 1.0), ("slanted", &slanted, 0.12, 1.0)]
    {
        let ([up, down], area) = walls(curves, crown, thickness);
        let want = 2.0 * area * thickness;
        assert!((up + down - want).abs() < 1e-4 * want, "{name}, crown {crown}: {up} + {down} against {want}");
    }
}

/// The two loops of #38384, whose corner points inward, crowned 0.05. A dome that is a power `p` of
/// `phi` (zero along the loop, its Laplacian -1) gains at least about `G = pi H^2 p / (2p - 1)`
/// over the loop's area, `H` its height, and exactly that over a circle: `loop_dome_tests.rs` in
/// solidcore-nurbs derives it. `p` is 2, or 4 where the corner needs it, so the least is
/// `4 pi H^2 / 7`; and these loops, not far from round, gain under half as much again as the
/// `2 pi H^2 / 3` of a circle at `p = 2`.
///
/// `H` is 0.05 times 1.02 times the diagonal of the box about the loop, seen along the line from
/// the mean of its samples to its farthest corner: 64.65 for the first loop and 76.08 for the
/// second, so `H` is 3.30 and 3.88, and the gains lie in 18.9 to 34.2 and in 26.2 to 47.3.
///
/// The first gained 125 mm2 where the crown fell back to the bump cut off along the grid, and
/// Thicken refused a wall over 0.14; the second gained 48.9 as a rippled dome and 25.4 as the bump.
/// A wall of 1 fits the first on both sides, and the two add up to `2 A t` as above.
#[test]
fn a_crown_on_a_loop_with_an_inward_corner_is_a_dome() {
    let polygon =
        |c: [[f64; 2]; 4]| -> Vec<(&'static str, Value)> { (0..4).map(|i| ("sketch.line", json!({"points": [c[i], c[(i + 1) % 4]]}))).collect() };
    let gains = |height: f64| {
        let square = std::f64::consts::PI * height * height;
        (0.97 * square * 4.0 / 7.0, 1.5 * square * 2.0 / 3.0)
    };
    // Shoelace: (40 * 17.202 + 15.94 * 40) / 2, and the same sum over the second loop.
    let first = polygon([[0.0, 0.0], [40.0, 0.0], [15.94, 17.202], [0.0, 40.0]]);
    let ([up, down], area) = walls(&first, 0.05, 1.0);
    let (least, most) = gains(3.30);
    assert!((least..most).contains(&(area - 662.84)), "the first loop's dome: {area}");
    assert!((up + down - 2.0 * area).abs() < 1e-3 * area, "its walls: {up} + {down} against {area} twice");

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for (command, params) in polygon([[0.0, 0.0], [47.17, -13.63], [8.04, 5.15], [-8.92, 33.42]]) {
        run(&mut s, command, params);
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.boundary", json!({"sketch": "S", "curves": ["l1", "l2", "l3", "l4"], "crown": 0.05, "body_name": "B"}));
    let area = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().area;
    let (least, most) = gains(3.88);
    assert!((least..most).contains(&(area - 333.60)), "the second loop's dome: {area}");
}
