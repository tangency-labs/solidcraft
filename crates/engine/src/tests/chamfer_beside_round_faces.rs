use super::*;
use solidcraft_derive::json;

/// The area between a circle of radius `r` and a straight line of length `d` across it.
fn sliver(r: f64, d: f64) -> f64 {
    let t = 2.0 * (d / (2.0 * r)).det_asin();
    r * r * (t - t.det_sin()) / 2.0
}

/// #40686: chamfers on the edge of a flat on a shaft that fit, and which were refused or built at
/// another size with no message. The chamfer is one flat between its two ends, so it takes off the
/// triangle between those and the edge, and the shaft's bulge past the line from the edge to the end
/// on it. The shaft has radius `r` and its middle `c` past the flat; the flat has the first distance.
#[test]
fn a_chamfer_beside_a_flat_on_a_shaft_is_built_at_the_size_asked() {
    // where the line at `angle` to the flat, from `d` along it, comes out of the shaft
    let meets = |r: f64, c: f64, d: f64, angle: f64| {
        let x = (r * r - c * c).sqrt();
        let (from, dir) = ((x - d, -c), (angle.det_cos(), -angle.det_sin()));
        let half = from.0 * dir.0 + from.1 * dir.1;
        let l = -half + (half * half - from.0 * from.0 - from.1 * from.1 + r * r).sqrt();
        (from.0 + l * dir.0 - x).det_hypot(l * dir.1)
    };
    let half_right = 45f64.to_radians();
    let cases: [(f64, f64, Value, f64, f64); 4] = [
        (2.182, 0.973, json!({"distance": 0.359, "distance2": 1.124}), 0.359, 1.124),
        (7.883, 0.258, json!({"distance": 8.027, "distance2": 13.801}), 8.027, 13.801),
        (4.229, -2.356, json!({"distance": 4.761, "distance2": 1.843}), 4.761, 1.843),
        (4.229, -2.356, json!({"distance": 4.761, "angle": "45 deg"}), 4.761, meets(4.229, -2.356, 4.761, half_right)),
    ];
    for (r, c, sizes, flat, round) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new"}));
        run(&mut s, "solid.box", json!({"corner": [-25, 0, -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
        let before = volume(&mut s);
        let mut asked = sizes.clone();
        asked["edges"] = json!([[(r * r - c * c).sqrt(), 0, 5]]);
        run(&mut s, "solid.chamfer", asked);
        let cut = before - volume(&mut s);
        let between = (c / r).det_acos() - (round / (2.0 * r)).det_asin();
        let want = 10.0 * (flat * round * between.det_sin() / 2.0 + sliver(r, round));
        assert!((cut - want).abs() < 1e-4, "{r}, {c}, {sizes}: {cut} against {want}");
    }
}

/// The same on the edge of a round bite of radius `q`, `d` from the middle of a bar of radius `r`:
/// there the bite's hollow is missing from the triangle. The bar's wall is in two faces, split
/// beside the edge.
#[test]
fn a_chamfer_beside_a_bite_out_of_a_bar_is_built_at_the_size_asked() {
    for (r, q, d, first, second) in [(7.54f64, 5.737, 6.63, 5.008f64, 0.78f64), (4.859, 2.823, 3.054, 3.617, 0.515)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new"}));
        run(&mut s, "solid.cylinder", json!({"base": [d, 0, -1], "axis": [0, 0, 1], "radius": q, "height": 12, "operation": "cut"}));
        let x: f64 = (d * d + r * r - q * q) / (2.0 * d);
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [[x, (r * r - x * x).sqrt(), 5]], "distance": first, "distance2": second}));
        let cut = before - volume(&mut s);
        let wedge = ((r * r + q * q - d * d) / (2.0 * r * q)).det_acos();
        let between = wedge - (first / (2.0 * r)).det_asin() + (second / (2.0 * q)).det_asin();
        let want = 10.0 * (first * second * between.det_sin() / 2.0 + sliver(r, first) - sliver(q, second));
        assert!((cut - want).abs() < 1e-4, "{r}, {q}, {d}: {cut} against {want}");
    }
}

/// The flat cut takes nothing but the chamfer's own corner: where it would run into a pin on the
/// flat, or into a hole beside the edge, the chamfer is refused as it was before and the part stays
/// as it is. Without the pin or the hole the same size builds.
#[test]
fn a_chamfer_cut_to_its_size_leaves_a_pin_or_hole_in_its_way_alone() {
    let pin = json!({"base": [3.22, 0, 4], "axis": [0, 1, 0], "radius": 0.725, "height": 8.244, "operation": "join"});
    let hole = json!({"base": [4.94, -0.631, -1], "axis": [0, 0, 1], "radius": 0.295, "height": 12, "operation": "cut"});
    for (r, c, first, second, flip, in_the_way) in [(4.176f64, 0.867f64, 6.516, 0.796, false, pin), (6.406, -3.301, 6.836, 8.101, true, hole)] {
        let x = (r * r - c * c).sqrt();
        for blocked in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new"}));
            run(&mut s, "solid.box", json!({"corner": [-25, 0, -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
            if blocked {
                run(&mut s, "solid.cylinder", in_the_way.clone());
            }
            let before = volume(&mut s);
            let made = s.execute("solid.chamfer", &json!({"edges": [[x, 0, 2.5]], "distance": first, "distance2": second, "flip": flip}));
            if blocked {
                let refused = made.unwrap_err().to_string();
                assert!(refused.contains("the largest that fits is"), "{refused}");
                assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
            } else {
                made.unwrap();
                assert!(volume(&mut s) < before - 1.0);
            }
        }
    }
}

/// #41071: a large distance and angle on one of the two upright edges of a bar with a round bite is
/// cut at that edge, not at the other one. The part is the same on both sides of y = 0, so its volume
/// does not tell them apart: the picked edge must be gone, the other one still there, and the
/// chamfer's first side at the distance asked from the picked edge.
#[test]
fn a_large_chamfer_beside_a_bite_is_cut_at_the_picked_edge() {
    for (r, q, d, distance, angle, flip) in [
        (3.0f64, 5.0f64, 5.5f64, 2.5, "45 deg", true),
        (3.0, 5.0, 5.5, 2.5, "60 deg", true),
        (5.0, 10.0, 12.0, 4.0, "60 deg", true),
        (5.0, 20.0, 22.0, 4.0, "60 deg", true),
        (10.0, 15.0, 20.0, 4.0, "60 deg", false),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"base": [d, 0, 0], "axis": [0, 0, 1], "radius": q, "height": 10, "operation": "cut", "targets": ["A"]}));
        let x = (d * d + r * r - q * q) / (2.0 * d);
        let y = (r * r - x * x).sqrt();
        run(&mut s, "solid.chamfer", json!({"edges": [[x, y, 5]], "distance": distance, "angle": angle, "flip": flip}));
        let state = s.model.state();
        let body = &state.body("A").unwrap().body;
        // The upright edges, each where it meets the bottom face, by how far it is from (x, y).
        let off = |y: f64| -> Vec<f64> {
            let bottom = (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).filter(|v| v.z.abs() < 1e-6);
            bottom.map(|v| (v.x - x).det_hypot(v.y - y)).collect()
        };
        let what = format!("{r}, {q}, {d}, {distance} at {angle}");
        assert!(off(y).iter().all(|o| *o > 0.1), "{what}: the picked edge is still there");
        assert!(off(-y).iter().any(|o| *o < 1e-4), "{what}: the other edge is gone");
        assert!(off(y).iter().any(|o| (o - distance).abs() < 1e-3), "{what}: {:?}", off(y));
    }
}
