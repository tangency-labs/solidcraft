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

/// #41202: both edges of a flat in one chamfer, which came out up to ten times too large with no
/// message. Each is the chamfer of one edge
/// ([`a_chamfer_beside_a_flat_on_a_shaft_is_built_at_the_size_asked`]), and the two are clear of
/// each other. The first distance is on the flat, or on the shaft with the edges picked the other way
/// round.
#[test]
fn both_edges_of_a_flat_in_one_chamfer_are_built_at_the_size_asked() {
    for (r, c, first, second) in [(2.97f64, 1.83f64, 0.41f64, 1.77f64), (9.35, 3.28, 0.639, 7.601), (15.09, -3.18, 0.629, 9.404)] {
        let x = (r * r - c * c).sqrt();
        let one = |flat: f64, round: f64| {
            let between = (c / r).det_acos() - (round / (2.0 * r)).det_asin();
            flat * round * between.det_sin() / 2.0 + sliver(r, round)
        };
        for (sides, want) in [([x, -x], one(first, second)), ([-x, x], one(second, first))] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new"}));
            run(&mut s, "solid.box", json!({"corner": [-25, 0, -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
            let before = volume(&mut s);
            let edges = sides.map(|x| [x, 0.0, 5.0]);
            run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": first, "distance2": second}));
            let cut = before - volume(&mut s);
            assert!((cut - 20.0 * want).abs() < 1e-4, "{r}, {c}, {sides:?}: {cut} against {}", 20.0 * want);
        }
    }
}

/// #41202: the four edges of two flats across a shaft from each other, in one chamfer.
#[test]
fn the_edges_of_two_flats_in_one_chamfer_are_built_at_the_size_asked() {
    let (r, first, second) = (4.85f64, 0.19f64, 1.661f64);
    let flats = [3.95f64, -1.2f64];
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [-25, flats[0], -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-25, flats[1] - 25.0, -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
    let before = volume(&mut s);
    let x = flats.map(|y| (r * r - y * y).sqrt());
    let edges = [[x[0], flats[0], 5.0], [-x[0], flats[0], 5.0], [-x[1], flats[1], 5.0], [x[1], flats[1], 5.0]];
    run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": first, "distance2": second}));
    let cut = before - volume(&mut s);
    let want: f64 = flats
        .iter()
        .map(|y| {
            let between = (-y.abs() / r).det_acos() - (second / (2.0 * r)).det_asin();
            20.0 * (first * second * between.det_sin() / 2.0 + sliver(r, second))
        })
        .sum();
    assert!((cut - want).abs() < 1e-4, "{cut} against {want}");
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

/// #43287: a thin slice, x below -14.174 of a cylinder of radius 17.83 and 5.01 high, its upright edge
/// chamfered by 16.325. 226.237052 of it is cut off, and 43.876271 stays at the slice's other end; it
/// came out the other way round. By hand, the slice is a segment of the circle, and the chamfer takes
/// the triangle between its two ends and the edge and the sliver past that, as above.
#[test]
fn an_equal_chamfer_past_the_middle_of_a_thin_slice_leaves_its_other_end() {
    let (r, c, height, size) = (17.83f64, 14.174f64, 5.01, 16.325);
    let y = (r * r - c * c).sqrt();
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": r, "height": height, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [-c, -50, -1], "length": 100, "width": 100, "height": 8, "operation": "cut"}));
    let slice = volume(&mut s);
    assert!((slice - 270.113_323_719).abs() < 1e-6, "{slice}");
    run(&mut s, "solid.chamfer", json!({"edges": [[-c, y, 0.5 * height]], "distance": size}));
    let left = volume(&mut s);
    assert!((left - 43.876_271_417).abs() < 1e-6, "{left}");
    assert!((slice - left - height * equal_chamfer_takes(r, c, size)).abs() < 1e-6, "{left}");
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

/// #41488: the edges of two flats, each an equal chamfer past its middle, in one step; and one with a
/// hole in the way of the chamfer, which was built as its mirror image too, is refused.
#[test]
fn equal_chamfers_past_the_middle_of_two_flats_are_built_and_one_with_a_hole_in_its_way_is_refused() {
    let (r, c, length, size) = (13.83f64, 8.7f64, 20.0, 16.0);
    let x = (r * r - c * c).sqrt();
    let shafts = |s: &mut Session| {
        for (name, at) in [("A", 0.0), ("B", 60.0)] {
            run(
                s,
                "solid.cylinder",
                json!({"base": [at, c, 0], "axis": [0, 0, 1], "radius": r, "height": length, "operation": "new", "body_name": name}),
            );
            run(
                s,
                "solid.box",
                json!({"corner": [at - 25.0, 0, -1], "length": 50, "width": 25, "height": 22, "operation": "cut", "targets": [name]}),
            );
        }
        // a plate under both makes them one part
        run(s, "solid.box", json!({"corner": [-20, -20, -5], "length": 100, "width": 40, "height": 5, "operation": "join", "targets": ["A", "B"]}));
    };
    let mut s = Session::default();
    shafts(&mut s);
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[x, 0, 10], [60.0 + x, 0, 10]], "distance": size}));
    let (cut, want) = (before - volume(&mut s), 2.0 * length * equal_chamfer_takes(r, c, size));
    assert!((cut - want).abs() < 1e-3, "{cut} against {want}");
    let mut s = Session::default();
    shafts(&mut s);
    run(&mut s, "solid.cylinder", json!({"base": [3, -2, -10], "axis": [0, 0, 1], "radius": 0.5, "height": 40, "operation": "cut"}));
    let before = volume(&mut s);
    s.execute("solid.chamfer", &json!({"edges": [[x, 0, 10]], "distance": size})).unwrap_err();
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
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

/// #41202: a side edge and an end edge of a flat in one chamfer on a shaft so short that the end's
/// chamfer reaches past the middle of the side edge. The side's chamfer is there on the rest of the
/// edge, so it is no chamfer of another size: the part is what the two chamfers leave, each made alone.
#[test]
fn a_chamfer_of_a_short_flat_whose_ends_reach_past_its_middle_is_built() {
    let (side, end) = (json!([-1.9053870997778897, 3.16, 0.585]), json!([0, 3.16, 1.17]));
    let part = |s: &mut Session, name: &str, edges: Value| {
        run(
            s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 3.69, "height": 1.17, "operation": "new", "body_name": name}),
        );
        let flat = json!({"corner": [-25, 3.16, -1], "length": 50, "width": 25, "height": 3.17, "operation": "cut", "targets": [name]});
        run(s, "solid.box", flat);
        run(s, "solid.chamfer", json!({"edges": edges, "distance": 0.61, "distance2": 1.046}));
    };
    let mut both = Session::default();
    part(&mut both, "A", json!([side, end]));
    let mut alone = Session::default();
    part(&mut alone, "A", json!([side]));
    run(&mut alone, "solid.move", json!({"bodies": ["A"], "translate": [100, 0, 0]}));
    part(&mut alone, "B", json!([end]));
    run(&mut alone, "solid.move", json!({"bodies": ["A"], "translate": [-100, 0, 0]}));
    run(&mut alone, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "intersect"}));
    let (got, want) = (volume(&mut both), volume(&mut alone));
    assert!((got - want).abs() < 1e-6 && (want - 46.984695).abs() < 1e-5, "{got} against {want}");
}

/// #41202: `chamfer-both-edges-of-a-flat-0.73.0.sc`, saved by SolidCraft 0.73.0: a shaft of radius 5.25 and length
/// 6.254 with a flat 3.177 beyond its middle, both edges of the flat chamfered 0.685 by 3.391 in one step. 0.73.0 took
/// off 292.3 mm³, by hand it is 21.8. The design opens as saved, the note says that it came out differently, and Undo
/// shows the chamfers at the size asked.
#[test]
fn both_chamfers_of_a_flat_saved_too_large_by_0_73_0_open_as_saved_and_say_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-both-edges-of-a-flat-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut s) - 173.531833).abs() < 1e-4, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (r, c, h, first, second) = (5.25f64, -3.177f64, 6.254f64, 0.685f64, 3.391f64);
    let part = h * (r * r * (c / r).det_acos() - c * (r * r - c * c).sqrt());
    let between = (c / r).det_acos() - (second / (2.0 * r)).det_asin();
    let cut = 2.0 * h * (first * second * between.det_sin() / 2.0 + sliver(r, second));
    let got = volume(&mut s);
    assert!((got - (part - cut)).abs() < 1e-4, "{got} against {}", part - cut);
}

/// #41202: `chamfer-flat-edges-and-end-0.73.0.sc`, saved by SolidCraft 0.73.0: both edges of a flat and the edge at its
/// end in one chamfer, which took off 213 mm³ of a shaft of 343 mm³. Such a chamfer is refused now. The design opens as
/// saved, the note says that the chamfer can't be rebuilt, and Undo shows the shaft without it.
#[test]
fn chamfers_saved_too_large_by_0_73_0_that_are_refused_now_open_as_saved_and_say_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-flat-edges-and-end-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Ch can't be rebuilt") && said.contains("do not come out at the size asked"), "{said}");
    assert!((volume(&mut s) - 129.58883).abs() < 1e-4, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (r, c, h) = (5.523f64, -0.988f64, 5.831f64);
    let part = h * (r * r * (c / r).det_acos() - c * (r * r - c * c).sqrt());
    let got = volume(&mut s);
    assert!((got - part).abs() < 1e-4, "{got} against {part}");
}

/// #41948: the command keeps the offset chamfer, but names its smallest straight setback.
/// The boxes, unit concave round and blind bore have volume `21640 - 410*pi` before it.
/// At y=0 the upper foot is `(34/3,0,9-2*sqrt(2)/3)`, so its distance from `(10,0,8)`
/// is `sqrt((11-4*sqrt(2))/3)`, between 1.33 and 1.34 mm. The warning truncates to 1.33.
/// The unequal pair also builds with its inputs swapped and flip set. Without the fix
/// these successful commands lack the warning.
///
/// Volume oracle: put `R=12`, `K=1+b`, `q=R*cos(t)-11`, `h=sqrt(K*K-q*q)`.
/// The rolled feet are `B=(10*cos(t),10*sin(t),9-h)` and
/// `U=(11+q/K,R*sin(t),9-h/K)`. On their chord `B+v*(U-B)` the xy Jacobian is
/// `J0+v*J1`, where `L=11*(1-1/K)`, `A=R/K-10`,
/// `J0=10*((L+A*cos(t))*cos(t)+2*sin(t)^2)`, `J1=2*(L*cos(t)+A)`.
/// Integrating depth `H-v*Z`, `H=h-1`, `Z=h*(1-1/K)`, over v gives
/// `H*J0+(H*J1-Z*J0)/2-Z*J1/3`. Add the round above z=8:
/// `R*cos(t)*(x-(x*sqrt(1-x*x)+asin(x))/2)`, `x=q/K`.
/// Integrate that sum from 0 to `t0=acos(11/R)`, add
/// `(pi-t0)*2*b*(5+2/6)`, and double by symmetry. This gives the two cut volumes
/// below, independently of the kernel; the ops test evaluates the same derived integral.
/// Point classification is unavailable on this blend definition, so volume grades the body.
#[test]
fn a_bore_chamfer_beside_a_concave_round_says_how_narrow_it_is() {
    for (first, second, flip, least, cut) in
        [(2.0, 2.0, false, "1.33", 129.245_575_093_001), (2.0, 3.9, false, "1.2", 251.551_380_248_250), (3.9, 2.0, true, "1.2", 251.551_380_248_250)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "corner": [-30, -20, 0], "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 40, "height": 20, "corner": [12, -20, 0], "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [[12, 0, 8]], "radius": 1}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 4], "diameter": 20, "height": 10, "operation": "cut"}));
        let before = volume(&mut s);
        let expected = 21640.0 - 410.0 * PI;
        assert!((before - expected).abs() < 1e-5, "{before} against {expected}");
        run(&mut s, "solid.chamfer", json!({"name": "BoreChamfer", "edges": [[0, 10, 8]], "distance": first, "distance2": second, "flip": flip}));
        let result = s.model.results.iter().find(|r| r.name == "BoreChamfer").expect("the chamfer");
        assert!(result.error.is_none(), "{:?}", result.error);
        let warning = result.warning.as_deref().unwrap_or_default();
        assert!(warning.contains(&format!("the chamfer is {least} mm at its narrowest, 2 mm asked")), "{warning}");
        let removed = before - volume(&mut s);
        assert!((removed - cut).abs() < 1e-4, "{first}, {second}, {flip}: {removed} against {cut}");
    }
}

/// A bar of radius 13.55 between flats at y = 7.07 and y = -3.79, 18.3 long, and the middle of the
/// edge between the lower flat and the round face that is left on the +x side.
fn bar_between_flats() -> (Session, [f64; 3]) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 13.55, "height": 18.3, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [-25, 7.07, -1], "length": 50, "width": 25, "height": 21, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-25, -28.79, -1], "length": 50, "width": 25, "height": 21, "operation": "cut"}));
    (s, [(13.55f64 * 13.55 - 3.79 * 3.79).sqrt(), -3.79, 9.15])
}

/// #41301: a chamfer that is a hair shorter than the round face beside its edge is across is built at
/// the size asked, and one a hair longer is refused; both came out far too large with no message. The
/// refusal names the face, the part stays as it is, and with Flip, which swaps the faces, the same sizes
/// build. The volumes are the triangle between the chamfer's ends and the edge, and the bar's bulge.
#[test]
fn a_chamfer_longer_than_the_round_face_beside_it_is_refused() {
    let (r, flat) = (13.55f64, 3.79f64);
    let across = 2.0 * r * (((7.07 / r).det_asin() + (flat / r).det_asin()) / 2.0).det_sin();
    let taken = |along_flat: f64, along_round: f64| {
        let between = std::f64::consts::PI - (flat / r).det_acos() - (along_round / (2.0 * r)).det_asin();
        18.3 * (along_flat * along_round * between.det_sin() / 2.0 + sliver(r, along_round))
    };
    for (share, fits) in [(0.9999, true), (1.0001, false)] {
        for (sizes, face) in [
            (json!({"distance": across * share, "distance2": 1.145}), "the face its first distance runs along"),
            (json!({"distance": 1.145, "distance2": across * share, "flip": true}), "the other face"),
        ] {
            let what = format!("{sizes}");
            let (mut s, edge) = bar_between_flats();
            let before = volume(&mut s);
            let mut asked = sizes.clone();
            asked["edges"] = json!([edge]);
            let made = s.execute("solid.chamfer", &asked);
            if fits {
                made.unwrap();
                let cut = before - volume(&mut s);
                assert!((cut - taken(1.145, across * share)).abs() < 1e-4, "{what}: {cut}");
                continue;
            }
            let said = made.unwrap_err().to_string();
            assert!(said.contains(&format!("it reaches past the end of {face}")), "{what}: {said}");
            assert!((volume(&mut s) - before).abs() < 1e-9, "{what}: the part is as it was");
            asked["flip"] = json!(asked["flip"] != true);
            run(&mut s, "solid.chamfer", asked);
            let cut = before - volume(&mut s);
            assert!((cut - taken(across * share, 1.145)).abs() < 1e-4, "{what}, flipped: {cut}");
        }
    }
}

/// #41301: a chamfer as wide as the whole round face, its size typed to two decimals, so that it ends
/// 0.0035 mm past that face on the flat the face runs into, is built, within a thousandth of the
/// volume asked: 0.73.0 built it so. On a second block of that kind 0.73.0 took off 6.7 times the
/// chamfer asked, 0.0037 mm past the face; that one is refused. The volume asked is the triangle
/// between the edge and the chamfer's ends, on the bottom and on the next flat, and the bulge.
#[test]
fn a_chamfer_a_hair_wider_than_a_round_face_is_built_where_it_was_right() {
    // the edge, the side the round face runs into, where, the block's height and length, a point on the
    // round face, and the chamfer's distances along that face and along the bottom
    for (edge, side, end, top, long, through, sizes, right) in [
        (21.895168465f64, 26.761854854f64, 9.345279338f64, 16.506266658, 10.12, [25.472283276, 4.077004423], [10.54f64, 4.14], true),
        (30.435852059, 35.109306794, 10.547313395, 30.545545106, 34.13, [33.888617714, 4.779146463], [11.54, 2.23], false),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[side, end], [side, top], [0, top], [0, 0], [edge, 0]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [edge, 0], "end": [side, end], "through": through}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": long, "operation": "new", "body_name": "P"}));
        let before = volume(&mut s);
        let asked = json!({"edges": [[edge, 0, long / 2.0]], "distance": sizes[0], "distance2": sizes[1]});
        let made = s.execute("solid.chamfer", &asked);
        if !right {
            let said = made.unwrap_err().to_string();
            assert!(said.contains("does not come out at the size asked"), "{said}");
            assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
            continue;
        }
        made.unwrap();
        // the round face is tangent to the side at its end: its radius from its two ends
        let over = side - edge;
        let (r, width) = ((over * over + end * end) / (2.0 * over), (over * over + end * end).sqrt());
        let want = long * (sizes[1] * (sizes[0] * sizes[0] - over * over).sqrt() / 2.0 + sliver(r, width));
        let taken = before - volume(&mut s);
        assert!((taken / want - 1.0).abs() < 1e-3, "{taken} against {want}");
    }
}

/// #41301: another flat face of the part on the very plane the chamfer would lie on is not that
/// chamfer: one that doesn't fit is refused there too, and the part stays as it is.
#[test]
fn a_chamfer_longer_than_its_round_face_is_refused_beside_a_face_on_the_same_plane() {
    let (mut s, edge) = bar_between_flats();
    let (r, flat, first) = (13.55f64, 3.79f64, 1.145f64);
    let across = 1.0001 * 2.0 * r * (((7.07 / r).det_asin() + (flat / r).det_asin()) / 2.0).det_sin();
    // the chamfer's two ends: on the flat, and on the round face's circle past the upper flat
    let near = [edge[0] - first, -flat];
    let turn = 2.0 * (across / (2.0 * r)).det_asin() - (flat / r).det_asin();
    let far = [r * turn.det_cos(), r * turn.det_sin()];
    let on = |y: f64| near[0] + (far[0] - near[0]) * (y - near[1]) / (far[1] - near[1]);
    // an arm down from the lower flat, clear of the edge, with its end on that plane
    let arm = json!([[-5, 0], [-5, -25], [on(-25.0), -25], [on(-15.0), -15], [0, -15], [0, 0], [-5, 0]]);
    run(&mut s, "sketch.create", json!({"name": "Arm", "plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": arm}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arm", "profiles": "all", "distance": 6, "operation": "join"}));
    let before = volume(&mut s);
    let made = s.execute("solid.chamfer", &json!({"edges": [edge], "distance": across, "distance2": first}));
    let said = made.unwrap_err().to_string();
    assert!(said.contains("it reaches past the end of the face its first distance runs along"), "{said}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}

/// #41301: `chamfer-past-a-round-face-0.73.0.sc`, saved by SolidCraft 0.73.0, is that bar with a
/// chamfer of 11.175481 by 1.145 mm, which does not fit: 0.73.0 took off 1674 mm³ for it. The design
/// opens as saved, and says that the chamfer is refused now.
#[test]
fn a_chamfer_past_a_round_face_saved_by_0_73_0_opens_as_saved_and_says_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-past-a-round-face-0.73.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!((volume(&mut opened) - 3520.507766).abs() < 1e-3, "as saved: {}", volume(&mut opened));
    assert!(said.contains("larger than the faces beside its edges allow"), "{said}");
}

/// #42189: a floor 20 x 22 x 8 with a wall 8 thick and 16 high on it, and a hole through the floor
/// that just touches the foot of the wall (radius 5, its axis 5 from the wall). The chamfer in that
/// corner, 10 up the wall and 8 along the floor, was refused. The filling is a triangle, 10 x 8 / 2,
/// along the picked length. At `y` from the wall it is `10 (1 - y / 8)` high, and the hole runs up
/// through it: with `t = y - 5` that takes `20 (3/8 - t/8) sqrt(25 - t^2)`, added up from -5 to 3.
/// The touching point parts the edge into two, so one of them alone takes half of all this.
#[test]
fn a_chamfer_fills_a_corner_beside_a_hole_that_touches_the_wall() {
    let area = |t: f64| (t * (25.0 - t * t).sqrt() + 25.0 * (t / 5.0).det_asin()) / 2.0;
    let moment = |t: f64| -(25.0 - t * t) * (25.0 - t * t).sqrt() / 3.0;
    let part = |t: f64| 20.0 * (0.375 * area(t) - moment(t) / 8.0);
    let whole = 10.0 * 8.0 / 2.0 * 20.0 - (part(3.0) - part(-5.0));
    for (edges, want) in [(json!([[-5, 0, 8], [5, 0, 8]]), whole), (json!([[-5, 0, 8]]), whole / 2.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -8, 0], "length": 20, "width": 22, "height": 8, "operation": "new"}));
        run(&mut s, "solid.box", json!({"corner": [-10, -8, 8], "length": 20, "width": 8, "height": 16, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 5, 0], "axis": [0, 0, 1], "radius": 5, "height": 8, "operation": "cut"}));
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": 10, "distance2": 8, "flip": true, "tangent_chain": false}));
        let added = volume(&mut s) - before;
        assert!((added - want).abs() < 1e-4, "{edges}: {added} against {want}");
    }
}

/// #42189's two sketched rectangles extrude to 20*22*8 + 20*8*16 = 6080 mm³.
/// A radius-r bore removes 8*pi*r². The filling adds 20*10*8/2 = 800 mm³, less
/// integral(2*10*(1-y/8)*sqrt(r²-(y-5)²), y=max(0,5-r)..8).
/// With t=y-5, primitives A=(t*sqrt(r²-t²)+r²*asin(t/r))/2 and
/// B=-(r²-t²)^(3/2)/3 give the removed filling as 20*[(3/8)*A-B/8].
/// Thus the final volumes are 5945.757751... for r=5 and 5983.760599... for r=4.9.
/// The sketch and primitive bores must agree: changing the circle's seam cannot choose
/// another floor. Without the fix the primitive's touching bore has two candidate plans
/// and is refused; the sketched touching bore and the smaller bore keep their results.
#[test]
fn a_chamfer_fill_is_the_same_for_sketched_and_primitive_bores() {
    for radius in [5.0_f64, 4.9] {
        for sketched in [true, false] {
            let mut s = Session::default();
            for (name, z, front, height, operation) in [("A", 0, 14, 8, "new"), ("B", 8, 0, 16, "join")] {
                run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
                for points in [
                    json!([[-10, -8], [10, -8]]),
                    json!([[10, -8], [10, front]]),
                    json!([[10, front], [-10, front]]),
                    json!([[-10, front], [-10, -8]]),
                ] {
                    run(&mut s, "sketch.line", json!({"points": points}));
                }
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": name, "distance": height, "operation": operation}));
            }
            if sketched {
                run(&mut s, "sketch.create", json!({"name": "H", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
                run(&mut s, "sketch.circle.center", json!({"center": [0, 5], "radius": radius}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 8, "operation": "cut"}));
            } else {
                run(&mut s, "solid.cylinder", json!({"base": [0, 5, 0], "axis": [0, 0, 1], "radius": radius, "height": 8, "operation": "cut"}));
            }
            let before = 6080.0 - 8.0 * std::f64::consts::PI * radius * radius;
            assert!((volume(&mut s) - before).abs() < 1e-4);
            let edges = if radius == 5.0 { json!([[-5, 0, 8], [5, 0, 8]]) } else { json!([[-5, 0, 8]]) };
            run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": 10, "distance2": 8, "flip": true, "tangent_chain": false}));
            let primitive = |t: f64| {
                let root = (radius * radius - t * t).max(0.0).sqrt();
                let a = (t * root + radius * radius * (t / radius).det_asin()) / 2.0;
                let b = -root * root * root / 3.0;
                20.0 * (0.375 * a - b / 8.0)
            };
            let want = before + 800.0 - (primitive(3.0) - primitive(-radius));
            let got = volume(&mut s);
            assert!((got - want).abs() < 1e-4, "r={radius}, sketched={sketched}: {got} against {want}");
        }
    }
}
