use super::*;
use cad_geom::det::DetMath;

/// Round holes in a gently curved sheet are filled G1 and G2 (#38015): the edge has many uneven
/// knots, rounding decided the control points only the fairing holds, and the fill was refused
/// because it folded. The sheet is the cylinder through `(-50, -rise)`, `(0, 0)` and `(50, -rise)`
/// of the XZ sketch, of radius `R = (50^2 + rise^2) / (2 rise)`, so the piece cut out of it has
/// the area `∫∫ R / sqrt(R^2 - x^2)` over the hole and the fill, tangent to the sheet all round,
/// lies close to it.
#[test]
fn round_holes_in_a_curved_sheet_are_filled_tangent_to_it() {
    // (rise, the hole's centre along x, its half axes, continuity)
    let holes = [
        (3.555, -3.769, [16.581; 2], "g1"),
        (2.421, 0.0, [8.757, 3.027], "g1"),
        (2.084, 0.0, [9.323; 2], "g2"),
        (3.745, 4.601, [31.448; 2], "g1"),
        (1.886, 0.0, [17.885; 2], "g1"),
        (1.725, 0.0, [25.519, 10.991], "g1"),
        (1.935, -9.196, [14.496; 2], "g1"),
    ];
    for (rise, centre, [a, b], continuity) in holes {
        let name = format!("rise {rise}, half axes {a} and {b}, {continuity}");
        let radius = (2500.0 + rise * rise) / (2.0 * rise);
        // The sketch's plane has its y axis down Z, so the sheet rises to either side.
        let height = |x: f64| radius - (radius * radius - x * x).sqrt();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -50, "name": "P"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-50, -rise], "through": [0, 0], "end": [50, -rise]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["a1"], "distance": 100, "body_name": "Sheet"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        if a == b {
            run(&mut s, "sketch.circle.center", json!({"center": [centre, 0], "radius": a}));
        } else {
            run(&mut s, "sketch.ellipse", json!({"center": [centre, 0], "major": [centre + a, 0], "minor_radius": b}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "Sheet", "curves": {"sketch": "Cut"}, "keep": [45, 45, height(45.0)]}));
        // A circle leaves one edge, an ellipse four.
        let (c, d) = (a * 0.5f64.sqrt(), b * 0.5f64.sqrt());
        let edges: Vec<[f64; 3]> = if a == b {
            vec![[centre - a, 0.0, height(centre - a)]]
        } else {
            [[c, d], [c, -d], [-c, d], [-c, -d]].map(|[x, y]| [centre + x, y, height(centre + x)]).to_vec()
        };
        run(&mut s, "surface.patch", json!({"body": "Sheet", "edges": edges, "continuity": continuity, "body_name": "Fill"}));
        let body = s.world_state().unwrap().body("Fill").unwrap().body.clone();
        // x = centre + a sin t makes the integrand smooth, so the midpoint rule is exact to rounding.
        let steps = 2000;
        let area: f64 = (0..steps)
            .map(|i| {
                let t = std::f64::consts::PI * ((f64::from(i) + 0.5) / f64::from(steps) - 0.5);
                let x = centre + a * t.det_sin();
                2.0 * a * b * t.det_cos().det_powi(2) * radius / (radius * radius - x * x).sqrt()
            })
            .sum::<f64>()
            * std::f64::consts::PI
            / f64::from(steps);
        let got = solidcraft_kernel::measure(&body).unwrap().area;
        assert!((got - area).abs() < 1e-3 * area, "{name}: area {got} against {area}");
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        let off = mesh.positions.iter().map(|p| (p.x.det_hypot(p.z - radius) - radius).abs()).fold(0.0, f64::max);
        assert!(off < 0.2, "{name}: {off} mm from the sheet");
    }
}
