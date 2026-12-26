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

/// What an equal chamfer of `size` takes off the section of a shaft of radius `r`, its middle `c`
/// past the flat (the smaller part kept where `c` is positive): as above, both distances the same.
fn equal_chamfer_takes(r: f64, c: f64, size: f64) -> f64 {
    let between = (c / r).det_acos() - (size / (2.0 * r)).det_asin();
    size * size * between.det_sin() / 2.0 + sliver(r, size)
}

/// #41488: an equal chamfer that ends past the middle of the flat, on a shaft of which the smaller part
/// is kept, was built as its mirror image: as far from the flat's other edge as it should be from this
/// one, with no message. On a larger part it was refused though it fits. Now both have the size asked:
/// below, at and past the middle of the flat and up to almost all of it, at either edge, from a
/// shaft of radius 0.2 to one of 1500, straight and turned in space.
#[test]
fn an_equal_chamfer_past_the_middle_of_a_flat_on_a_shaft_is_built_at_the_size_asked() {
    let shafts = [(13.83f64, 8.7f64, 35.67), (0.2, 0.12, 0.5), (1500.0, 900.0, 2500.0), (10.0, 1.0, 20.0), (10.0, -4.0, 20.0)];
    for (n, (r, c, length)) in shafts.into_iter().enumerate() {
        let x = (r * r - c * c).sqrt();
        // half the flat's width is `x`; the first one's 19.645 is the issue's
        for (m, size) in [0.6 * x, x, 1.2 * x, 19.645 / 10.750_762_763_6 * x, 1.98 * x].into_iter().enumerate() {
            let side = if (n + m) % 2 == 0 { 1.0 } else { -1.0 };
            let mut s = Session::default();
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": length, "operation": "new", "body_name": "A"}),
            );
            let far = 4.0 * r;
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-far, 0, -0.1 * length], "length": 2.0 * far, "width": far, "height": 1.2 * length, "operation": "cut"}),
            );
            let mut at = [side * x, 0.0, 0.5 * length];
            if m % 2 == 1 {
                // a third of a turn about the diagonal takes x to y, y to z and z to x
                run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": [1, 1, 1], "origin": [0, 0, 0], "angle": "120 deg"}));
                at = [at[2], at[0], at[1]];
            }
            let before = volume(&mut s);
            run(&mut s, "solid.chamfer", json!({"edges": [at], "distance": size}));
            let cut = before - volume(&mut s);
            let want = length * equal_chamfer_takes(r, c, size);
            assert!((cut - want).abs() < 1e-6 * before, "{r}, {c}, {size} at {side}: {cut} against {want}");
        }
    }
}

/// A round of 0.2 on such a chamfer's edge on the flat is kept when the chamfer grows past the middle
/// of the flat and shrinks again: the chamfer's face is the chamfer's, however it was made.
#[test]
fn a_round_on_an_equal_chamfers_edge_is_kept_past_the_middle_of_the_flat() {
    let (r, c, length) = (13.83f64, 8.7f64, 20.0);
    let x = (r * r - c * c).sqrt();
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "8 mm"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": length, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [-50, 0, -1], "length": 100, "width": 50, "height": 22, "operation": "cut"}));
    let shaft = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[x, 0, 10]], "distance": "wide"}));
    run(&mut s, "solid.fillet", json!({"edges": [[x - 8.0, 0, 10]], "radius": 0.2}));
    for size in [8.0f64, 17.0, 8.0] {
        run(&mut s, "parameters.change", json!({"name": "wide", "expression": format!("{size} mm")}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{size}: {errors:?}");
        // the triangle under the chamfer has two sides alike
        let turn = (PI - ((c / r).det_acos() - (size / (2.0 * r)).det_asin())) / 2.0;
        let round = 0.2 * 0.2 * ((turn / 2.0).det_tan() - turn / 2.0);
        let (made, want) = (volume(&mut s), shaft - length * (equal_chamfer_takes(r, c, size) + round));
        assert!((made - want).abs() < 1e-4, "{size}: {made} against {want}");
    }
}

/// #41488: `equal-chamfer-past-the-middle-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run
/// --save`), is the issue's shaft, whose chamfer it built as its mirror image. The design opens as
/// saved, the note says that it came out differently, and Undo shows the chamfer at its size.
#[test]
fn an_equal_chamfer_saved_by_0_73_0_as_its_mirror_image_opens_as_saved_and_says_so() {
    let (r, c, length, size) = (13.83f64, 8.7f64, 35.67, 19.645);
    let whole = length * (r * r * (c / r).det_acos() - c * (r * r - c * c).sqrt());
    let right = whole - length * equal_chamfer_takes(r, c, size);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/equal-chamfer-past-the-middle-0.73.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let saved = volume(&mut opened);
    assert!((saved - (whole - right)).abs() < 1e-3, "kept as saved: {saved} against {}", whole - right);
    run(&mut opened, "edit.undo", json!({}));
    let made = volume(&mut opened);
    assert!((made - right).abs() < 1e-3, "rebuilt: {made} against {right}");
}

/// A step after such a chamfer finds it again when the part is built anew: a round of 0.2 on the
/// chamfer's edge on the flat, with the shaft made longer and the chamfer wider after it. The round
/// takes off, over the whole length, what lies between its arc and the corner of the two flats.
#[test]
fn a_round_on_the_edge_of_a_chamfer_beside_a_round_face_is_kept_through_a_rebuild() {
    let (r, c, first) = (2.182f64, -0.973f64, 0.359f64);
    let x = (r * r - c * c).sqrt();
    let part = |second: f64, length: f64| {
        let between = (c / r).det_acos() - (second / (2.0 * r)).det_asin();
        let across = (first * first + second * second - 2.0 * first * second * between.det_cos()).sqrt();
        let turn = (second * between.det_sin() / across).det_asin();
        let chamfer = first * second * between.det_sin() / 2.0 + sliver(r, second);
        let round = 0.2 * 0.2 * ((turn / 2.0).det_tan() - turn / 2.0);
        let shaft = PI * r * r - (r * r * (-c / r).det_acos() + c * x);
        length * (shaft - chamfer - round)
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "5 mm"}));
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "0.4 mm"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": "long", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [-25, 0, -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[x, 0, 2.5]], "distance": first, "distance2": "wide"}));
    run(&mut s, "solid.fillet", json!({"edges": [[x - first, 0, 2.5]], "radius": 0.2}));
    let check = |s: &mut Session, second: f64, length: f64| {
        assert!(
            s.model.results.iter().all(|r| r.error.is_none()),
            "{:?}",
            s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>()
        );
        let (made, want) = (volume(s), part(second, length));
        assert!((made - want).abs() < 1e-4, "{second}, {length}: {made} against {want}");
    };
    check(&mut s, 0.4, 5.0);
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "8 mm"}));
    check(&mut s, 0.4, 8.0);
    run(&mut s, "parameters.change", json!({"name": "wide", "expression": "0.45 mm"}));
    check(&mut s, 0.45, 8.0);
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

/// #41071: `chamfer-beside-a-bite-0.72.0.sc`, saved by SolidCraft 0.72.0, is the first part above:
/// 0.72.0 cut its chamfer at the edge that was not picked. The part is the same on both sides of
/// y = 0, so the volume is no other. The design opens as saved, the note says that it came out
/// differently, and Undo shows the chamfer at the picked edge.
#[test]
fn a_chamfer_saved_by_0_72_0_at_the_wrong_edge_opens_as_saved_and_says_so() {
    let picked = |s: &Session| {
        let state = s.model.state();
        let body = &state.body("A").unwrap().body;
        let x: f64 = 14.25 / 11.0;
        let y = (9.0 - x * x).sqrt();
        (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).any(|v| (v.x - x).det_hypot(v.y - y) < 1e-4)
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-beside-a-bite-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let saved = volume(&mut opened);
    assert!(picked(&opened), "kept as saved: the picked edge is still sharp");
    run(&mut opened, "edit.undo", json!({}));
    assert!(!picked(&opened), "rebuilt: the picked edge is gone");
    assert!((volume(&mut opened) - saved).abs() < 1e-3, "{} against {saved}", volume(&mut opened));
}

/// A chamfer beside a bite that ends at a cross hole, which breaks out through the bar's
/// wall further round: the hole's rim beyond the piece cut off is not in the chamfer's way.
#[test]
fn a_chamfer_that_ends_at_a_cross_hole_is_built_past_where_the_hole_breaks_out() {
    let mut s = Session::default();
    let (x, y) = (4.784041631857421, 4.116025590864929);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 6.311, "height": 10, "operation": "new", "body_name": "A"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [10.773, 0, -1], "axis": [0, 0, 1], "radius": 7.267, "height": 12, "operation": "cut", "targets": ["A"]}),
    );
    let hole = json!({"base": [x - 30.0, y + 0.718, 5], "axis": [1, 0, 0], "radius": 1.615, "height": 60, "operation": "cut", "targets": ["A"]});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "solid.chamfer", json!({"edges": [[x, y, 2.5]], "distance": 0.4385, "distance2": 8.2495, "flip": true}));
    let state = s.model.state();
    let body = &state.body("A").unwrap().body;
    let upright =
        |low: bool| (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).any(|v| (v.x - x).det_hypot(v.y - y) < 1e-4 && (v.z < 3.6) == low);
    assert!(!upright(true) && upright(false), "the edge under the hole is gone, the one over it stays");
}
