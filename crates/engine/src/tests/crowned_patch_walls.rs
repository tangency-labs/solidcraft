use super::*;

/// The walls `thicknesses` of a six-sided Patch, crown 0.12, in a cylinder's sheet, and the patch's
/// area. The sheet is `2 half` wide and long, its axis along Y; `end` is its height at its sides
/// and `top` in the middle; `hole` is the opening seen from above.
fn walls(half: f64, end: f64, top: f64, hole: [[f64; 2]; 6], continuity: &str, thicknesses: &[f64]) -> (Vec<f64>, f64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, half, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-half, end], "end": [half, end], "through": [0, top]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "H", "curves": ["a1"], "distance": 2.0 * half, "body_name": "Floor"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.line", json!({"points": hole, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let radius = (half * half + (top - end) * (top - end)) / (2.0 * (top - end));
    let on = |x: f64, y: f64| [x, y, top - radius + (radius * radius - x * x).sqrt()];
    run(&mut s, "surface.trim", json!({"body": "Floor", "curves": {"sketch": "Hole"}, "keep": [on(-0.93 * half, -0.93 * half)]}));
    let edges: Vec<_> = (0..6).map(|i| (hole[i], hole[(i + 1) % 6])).map(|(a, b)| on((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0)).collect();
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "Floor", "continuity": continuity, "body_name": "Cover", "crown": 0.12}));
    let body = |s: &mut Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap();
    let area = body(&mut s, "Cover").area;
    let made = thicknesses.iter().map(|t| {
        run(&mut s, "surface.thicken", json!({"bodies": ["Cover"], "thickness": t, "operation": "new", "body_name": "Wall"}));
        let wall = body(&mut s, "Wall").volume;
        run(&mut s, "edit.undo", json!({}));
        wall
    });
    (made.collect(), area)
}

/// Walls of crowned six-sided patches build though the curve where two pieces' offsets meet is
/// fitted with a kink or a tiny turn in it (#39087): the check refused them for that curve, at some
/// thicknesses and not at others a little thicker.
///
/// With `H` and `K` the integrals of the patch's mean and Gaussian curvature over its area `A`, the
/// wall `t` thick has the volume `A t - t^2 H + t^3 K / 3` on one side and `A t + t^2 H + t^3 K / 3`
/// on the other. The patch has its edge and its tangent planes along it in common with the piece cut
/// out of the cylinder, so by Gauss-Bonnet it has that piece's `K`, which is zero: the two walls add
/// up to `2 A t`.
#[test]
fn walls_of_crowned_six_sided_patches_build_on_both_sides() {
    let first = [
        [0.56376777, 6.789797075],
        [-5.177461499, 4.428664679],
        [-5.902440427, -3.402995066],
        [-1.013141156, -6.737412219],
        [5.419235829, -4.129293092],
        [6.315310594, 2.556566157],
    ];
    let second = [
        [-3.813608453, -4.647841871],
        [2.427797946, -5.500167327],
        [5.760335179, -1.72179619],
        [3.528104495, 4.868112792],
        [-2.759598657, 5.341409808],
        [-6.009583478, 0.175925854],
    ];
    let third = [
        [-12.048657658, 112.11532555],
        [-97.859285352, 56.023001035],
        [-79.151179585, -80.312559073],
        [28.758792349, -109.031867989],
        [107.601765115, -33.717599541],
        [98.070728907, 55.652030567],
    ];
    for (end, top, hole, thickness) in [(51.961524227, 60.0, first, 0.99), (33.541019662, 45.0, second, 0.36)] {
        let (made, area) = walls(30.0, end, top, hole, "g2", &[thickness, -thickness]);
        let want = 2.0 * area * thickness;
        assert!((made[0] + made[1] - want).abs() < 1e-4 * want, "{thickness}: {made:?} against {want}");
    }
    // With the smoother crown of #37997 the curve of this one kinks at a knot. The wall lies inside
    // the bend, so it is smaller than the area times 8, by 8 times the mean curvature: the sheet's
    // 1 / 2400 makes that a share of 0.0033, and the crown bends the patch the same way.
    let (made, area) = walls(600.0, 1039.230484541, 1200.0, third, "g1", &[-8.0]);
    let share = made[0] / (8.0 * area);
    assert!(share < 1.0 - 8.0 / 2400.0 && share > 0.99, "{share} of the area times the thickness");
}
