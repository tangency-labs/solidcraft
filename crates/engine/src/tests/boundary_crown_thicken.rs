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
