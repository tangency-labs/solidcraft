//! A bar in a block, its top a hair past the block's, running across a groove (solidcraft#38793).

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcraft_derive::json;

use super::*;

/// The bar's piece in the groove was lost at 1e-5 mm past the block's top, with no error: over the
/// strip where the bar shows above the block the two faces lie within the tolerance, and the
/// bar's whole wall was taken to lie in the block there. The expected gain is the bar's section
/// (half axes `a` up and `b` across) times the groove's width at each height, the groove a
/// cylinder of radius `r` with its axis in the block's top, `turn` its part along the bar's normal.
#[test]
fn a_bar_a_hair_past_a_blocks_top_keeps_its_piece_in_a_groove() {
    let (a, b, r, turn) = (0.964, 1.737, 2.30855, 0.9798740790639427);
    let steps = 2000;
    let gain: f64 = (0..steps)
        .map(|i| {
            let t = PI * (f64::from(i) + 0.5) / f64::from(steps);
            let depth = a - a * t.det_cos();
            let across = 2.0 * b * t.det_sin();
            across * 2.0 * (r * r - depth * depth).sqrt() / turn * a * t.det_sin() * PI / f64::from(steps)
        })
        .sum();
    for past in [-1e-3, 5e-6, 8e-6, 1e-5, 1.2e-5, 1.5e-5, 2e-5] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 12, "height": 10, "operation": "new", "body_name": "Block"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [34.47493284374446, -1.838992632511542, 10], "axis": [-0.19961660546805732, turn, 0], "radius": r, "height": 16, "operation": "cut", "targets": ["Block"]}),
        );
        let block = volume(&mut s);
        run(
            &mut s,
            "sketch.create",
            json!({"plane": {"origin": [2.9299, 6, 10.0 - a + past], "x_dir": [0, 0, 1], "y_dir": [0, -1, 0]}, "name": "Section"}),
        );
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [a, 0], "minor_radius": b, "axes": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Section", "distance": 36.0701, "operation": "new", "body_name": "Bar"}));
        let joined = s.execute("solid.combine", &json!({"target": "Block", "tools": ["Bar"], "operation": "join"}));
        // at these two the crossing curves stay open at the bar's end: refused by name, as before
        if let (true, Err(e)) = ((1.1e-5..1.6e-5).contains(&past), &joined) {
            assert!(e.to_string().contains("intersection loop is left open"), "{past}: {e}");
            continue;
        }
        joined.unwrap_or_else(|e| panic!("{past}: {e}"));
        let got = volume(&mut s) - block;
        assert_eq!(s.model.state().bodies.len(), 1, "{past}");
        assert!((got - gain).abs() < 0.02, "{past}: {got} vs {gain}");
    }
}
