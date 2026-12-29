use super::*;
use solidcraft_derive::json;

/// The area between a circle of radius `r` and a straight line of length `d` across it.
fn sliver(r: f64, d: f64) -> f64 {
    let t = 2.0 * (d / (2.0 * r)).det_asin();
    r * r * (t - t.det_sin()) / 2.0
}

/// The straight distance between the ends of an arc `d` long on a circle of radius `r`: how far from
/// its edge a chamfer of `d` ends on a round face, where `d` is measured round the face (decision 99).
fn across(r: f64, d: f64) -> f64 {
    2.0 * r * (d / (2.0 * r)).det_sin()
}

/// #40686: chamfers on the edge of a flat on a shaft that fit, and which were refused or built at
/// another size with no message. The chamfer is one flat between its two ends, so it takes off the
/// triangle between those and the edge, and the shaft's bulge past the line from the edge to the end
/// on it. The shaft has radius `r` and its middle `c` past the flat; the flat has the first distance.
///
/// Test change (r46, decision 99): the second distance is measured round the shaft, so the
/// chamfer's end on it is [`across`] that far from the edge; main's was the straight distance itself.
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
        (2.182, 0.973, json!({"distance": 0.359, "distance2": 1.124}), 0.359, across(2.182, 1.124)),
        (7.883, 0.258, json!({"distance": 8.027, "distance2": 13.801}), 8.027, across(7.883, 13.801)),
        (4.229, -2.356, json!({"distance": 4.761, "distance2": 1.843}), 4.761, across(4.229, 1.843)),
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
///
/// Test change (decision 99): the distance on the shaft is measured round it ([`across`]); main's was
/// the straight distance itself. Which distance is on the shaft is main's (decision 195).
#[test]
fn both_edges_of_a_flat_in_one_chamfer_are_built_at_the_size_asked() {
    for (r, c, first, second) in [(2.97f64, 1.83f64, 0.41f64, 1.77f64), (9.35, 3.28, 0.639, 7.601), (15.09, -3.18, 0.629, 9.404)] {
        let x = (r * r - c * c).sqrt();
        let one = |flat: f64, round: f64| {
            let round = across(r, round);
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
///
/// Test change (decision 99): the second distance is round the shaft, as above.
#[test]
fn the_edges_of_two_flats_in_one_chamfer_are_built_at_the_size_asked() {
    let (r, first, second) = (4.85f64, 0.19f64, 1.661f64);
    let round = across(r, second);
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
            let between = (-y.abs() / r).det_acos() - (round / (2.0 * r)).det_asin();
            20.0 * (first * round * between.det_sin() / 2.0 + sliver(r, round))
        })
        .sum();
    assert!((cut - want).abs() < 1e-4, "{cut} against {want}");
}

/// A step after such a chamfer finds it again when the part is built anew: a round of 0.2 on the
/// chamfer's edge on the flat, with the shaft made longer and the chamfer wider after it. The round
/// takes off, over the whole length, what lies between its arc and the corner of the two flats.
///
/// Test change (r46, decision 99): the second distance is round the shaft, as above.
#[test]
fn a_round_on_the_edge_of_a_chamfer_beside_a_round_face_is_kept_through_a_rebuild() {
    let (r, c, first) = (2.182f64, -0.973f64, 0.359f64);
    let x = (r * r - c * c).sqrt();
    let part = |second: f64, length: f64| {
        let second = across(r, second);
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
///
/// Test change (r46, decision 99): both distances are measured round their faces ([`across`]).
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
        let (first, second) = (across(r, first), across(q, second));
        let wedge = ((r * r + q * q - d * d) / (2.0 * r * q)).det_acos();
        let between = wedge - (first / (2.0 * r)).det_asin() + (second / (2.0 * q)).det_asin();
        let want = 10.0 * (first * second * between.det_sin() / 2.0 + sliver(r, first) - sliver(q, second));
        assert!((cut - want).abs() < 1e-4, "{r}, {q}, {d}: {cut} against {want}");
    }
}

/// The flat cut takes nothing but the chamfer's own corner. Where it would run into a hole beside the
/// edge, the chamfer is refused as it was before and the part stays as it is. A pin on the flat keeps
/// its place and goes on down to the chamfer. Without the pin or the hole the same size builds.
///
/// Test change (decision 207): main refuses the chamfer that runs
/// under the pin; it builds, and what the shaft had under the pin stays. Per slice of the pin at `x`
/// that is down to the chamfer's flat, from (x0 - 6.516, 0) to its end on the shaft, and past that end
/// down to the shaft's own wall. The second distance is an arc round the shaft (decision 99).
///
/// Test change (scx 0.2.0): main refuses the chamfer beside the hole too. It builds here. The hole, 0.295 in
/// radius about (4.94, -0.631), lies wholly in the corner the chamfer takes off: 4.2 inside the line
/// between the chamfer's ends, (-2.611, 0) and (5.541, -6.516), and inside the shaft and the flat. So what is
/// left is the part chamfered without the hole.
#[test]
fn a_chamfer_cut_to_its_size_leaves_a_pin_or_hole_in_its_way_alone() {
    let pin = json!({"base": [3.22, 0, 4], "axis": [0, 1, 0], "radius": 0.725, "height": 8.244, "operation": "join"});
    let hole = json!({"base": [4.94, -0.631, -1], "axis": [0, 0, 1], "radius": 0.295, "height": 12, "operation": "cut"});
    for (r, c, first, second, flip, in_the_way) in [(4.176f64, 0.867f64, 6.516, 0.796, false, pin), (6.406, -3.301, 6.836, 8.101, true, hole)] {
        let x = (r * r - c * c).sqrt();
        let mut without = f64::NAN;
        for blocked in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"base": [0, c, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "operation": "new"}));
            run(&mut s, "solid.box", json!({"corner": [-25, 0, -1], "length": 50, "width": 25, "height": 12, "operation": "cut"}));
            if blocked {
                run(&mut s, "solid.cylinder", in_the_way.clone());
            }
            let before = volume(&mut s);
            let made = s.execute("solid.chamfer", &json!({"edges": [[x, 0, 2.5]], "distance": first, "distance2": second, "flip": flip}));
            if blocked && !flip {
                made.unwrap();
                let (from, far) = (x - first, (-c).det_atan2(x) - second / r);
                let (px, py) = (r * far.det_cos(), c + r * far.det_sin());
                let chord = across(r, second);
                let cut = 10.0 * (first * -py / 2.0 + sliver(r, chord));
                let n = 200_000;
                let kept: f64 = (0..n)
                    .map(|i| {
                        let t = (f64::from(i) + 0.5) * PI / f64::from(n);
                        let at = 3.22 - 0.725 * t.det_cos();
                        let deep = if at <= px { py * (from - at) / (px - from) } else { (r * r - at * at).max(0.0).sqrt() - c };
                        deep.max(0.0) * 2.0 * (0.725 * t.det_sin()) * (0.725 * t.det_sin()) * PI / f64::from(n)
                    })
                    .sum();
                let (got, want) = (volume(&mut s), before - cut + kept);
                assert!((got - want).abs() < 1e-5, "{got} against {want}");
            } else if blocked {
                made.unwrap();
                let got = volume(&mut s);
                assert!((got - without).abs() < 1e-5, "{got} against {without} without the hole");
            } else {
                made.unwrap();
                without = volume(&mut s);
                assert!(without < before - 1.0);
            }
        }
    }
}

/// #41071: a large distance and angle on one of the two upright edges of a bar with a round bite is
/// cut at that edge, not at the other one. The part is the same on both sides of y = 0, so its volume
/// does not tell them apart: the picked edge must be gone, the other one still there, and the
/// chamfer's first side at the distance asked from the picked edge.
///
/// Test change (r46, decision 99): that distance is round the bar or round the bite, whichever face
/// has it, and the corner stands [`across`] that far from the edge.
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
        assert!(off(y).iter().any(|o| [r, q].iter().any(|&on| (o - across(on, distance)).abs() < 1e-3)), "{what}: {:?}", off(y));
    }
}

/// #41071: `chamfer-beside-a-bite-0.72.0.sc`, saved by SolidCraft 0.72.0, is the first part above:
/// 0.72.0 cut its chamfer at the edge that was not picked. The part is the same on both sides of
/// y = 0, so the volume is no other. The design opens as saved, the note says that it came out
/// differently, and Undo shows the chamfer at the picked edge.
///
/// Test change (r46, decision 99): the 2.5 is on the bite and measured round it, so the rebuilt part
/// is not as large as the saved one, whose 2.5 was straight. Its volume is worked out: in the
/// section the chamfer starts 2.5 round the bite from the edge and runs at 45 degrees to the bite
/// there, until it leaves the bar; it takes off the triangle between those two points and the edge,
/// with the bar's bulge past it and without the bite's hollow.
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
    let (r, q, d) = (3.0f64, 5.0f64, 5.5f64);
    let edge = ((d * d + r * r - q * q) / (2.0 * d), 0.0);
    let edge = (edge.0, (r * r - edge.0 * edge.0).sqrt());
    let turn = edge.1.det_atan2(edge.0 - d) + 2.5 / q;
    let (sin, cos) = turn.det_sin_cos();
    let start = (d + q * cos, q * sin);
    let half = 0.5f64.sqrt();
    let way = ((sin + cos) * half, (sin - cos) * half);
    let along = start.0 * way.0 + start.1 * way.1;
    let far = (along * along - start.0 * start.0 - start.1 * start.1 + r * r).sqrt() - along;
    let end = (start.0 + far * way.0, start.1 + far * way.1);
    let from_edge = |p: (f64, f64)| (p.0 - edge.0, p.1 - edge.1);
    let (a, b) = (from_edge(start), from_edge(end));
    let cut = 10.0 * ((a.0 * b.1 - a.1 * b.0).abs() / 2.0 + sliver(r, b.0.det_hypot(b.1)) - sliver(q, a.0.det_hypot(a.1)));
    // the bar less the lens it shares with the bite
    let lens = |r: f64, to: f64| r * r * (to / r).det_acos() - to * edge.1;
    let part = 10.0 * (PI * r * r - lens(r, edge.0) - lens(q, d - edge.0));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - (part - cut)).abs() < 1e-4, "{rebuilt} against {}", part - cut);
    assert!((saved - 151.1071).abs() < 1e-3, "kept as saved: {saved}");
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
///
/// Test change (decision 99): main's 46.984695 has a chamfer's foot on the shaft a chord of 0.61 or 1.046
/// from the edge; here that distance is measured round the shaft, which leaves 46.984831.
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
    assert!((got - want).abs() < 1e-6 && (want - 46.984831).abs() < 1e-5, "{got} against {want}");
}

/// #41202: `chamfer-both-edges-of-a-flat-0.73.0.sc`, saved by SolidCraft 0.73.0: a shaft of radius 5.25 and length
/// 6.254 with a flat 3.177 beyond its middle, both edges of the flat chamfered 0.685 by 3.391 in one step. 0.73.0 took
/// off 292.3 mm³, by hand it is 21.8. The design opens as saved, the note says that it came out differently, and Undo
/// shows the chamfers at the size asked.
///
/// Test change (decision 99): the 3.391 is round the shaft, as above.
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
    let second = across(r, second);
    let between = (c / r).det_acos() - (second / (2.0 * r)).det_asin();
    let cut = 2.0 * h * (first * second * between.det_sin() / 2.0 + sliver(r, second));
    let got = volume(&mut s);
    assert!((got - (part - cut)).abs() < 1e-4, "{got} against {}", part - cut);
}

/// #41202: `chamfer-flat-edges-and-end-0.73.0.sc`, saved by SolidCraft 0.73.0: both edges of a flat and the edge at its
/// end in one chamfer of 0.351 by 4.843, which took off 213 mm³ of a shaft of 343 mm³. The design opens as saved, the
/// note says that it came out differently, and Undo shows the shaft with its three chamfers.
///
/// Test change (kernel rules: a size that fits is built): main refuses this chamfer, as its three do not come out at the
/// size asked there; scx builds it at that size, which is worked out here. At each side the 0.351 is on the flat and the
/// 4.843 round the shaft (decisions 195 and 99), which takes the section of
/// [`both_edges_of_a_flat_in_one_chamfer_are_built_at_the_size_asked`] off along the shaft. At the end the 0.351 is on the
/// end and the 4.843 down the flat. So `v` under the flat that chamfer is 4.843 (1 - v / 0.351) high, as wide as the
/// section between the two side chamfers, each a straight line from the flat to its end on the shaft, far below 0.351.
#[test]
fn chamfers_saved_too_large_by_0_73_0_that_are_refused_now_open_as_saved_and_say_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-flat-edges-and-end-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut s) - 129.58883).abs() < 1e-4, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (r, c, h, first, second) = (5.523f64, -0.988f64, 5.831f64, 0.351f64, 4.843f64);
    let x = (r * r - c * c).sqrt();
    let part = h * (r * r * (c / r).det_acos() - c * x);
    let round = across(r, second);
    let between = (c / r).det_acos() - (round / (2.0 * r)).det_asin();
    let sides = 2.0 * h * (first * round * between.det_sin() / 2.0 + sliver(r, round));
    // Where a side's chamfer ends on the shaft, 4.843 round it from the edge.
    let (sin, cos) = ((-c / r).det_asin() - second / r).det_sin_cos();
    let (half, deep) = (r * cos, -(c + r * sin));
    assert!(deep > first && second < h, "the end's chamfer stays between the lines of the sides' and on the flat");
    // The half width v under the flat is `top + lean v`, and 4.843 (1 - v / 0.351) times twice it is summed up to 0.351.
    let top = x - first;
    let lean = (half - top) / deep;
    let end = 2.0 * second * (top * first / 2.0 + lean * first * first / 6.0);
    let want = part - sides - end;
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-4, "{got} against {want}");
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

/// #41301: a chamfer a hair shorter than the round face beside its edge, and one a hair longer; both came
/// out far too large with no message. So do both with Flip, which swaps the faces.
///
/// Test change (scx PF11621, decisions 99 and 225): main refuses the longer one, as solidcore has no such
/// chamfer. scx builds it at the size asked: its line ends on the round face's circle carried on and cuts
/// through the upper flat. The long distance is measured round the face, so the face is
/// `r (asin(7.07 / r) + asin(3.79 / r))` = 11.279 long where main's is 10.955 straight across. The volumes
/// are [`beyond_the_chamfer`]'s, from the bar and the sizes.
#[test]
fn a_chamfer_longer_than_the_round_face_beside_it_is_refused() {
    for share in [0.9999, 1.0001] {
        let long = round_side(7.07) * share;
        for sizes in [json!({"distance": long, "distance2": 1.145}), json!({"distance": 1.145, "distance2": long, "flip": true})] {
            for (swap, flat, round) in [(false, 1.145, long), (true, long, 1.145)] {
                let (mut s, edge) = bar_between_flats();
                let before = volume(&mut s);
                let mut asked = sizes.clone();
                asked["edges"] = json!([edge]);
                asked["flip"] = json!((asked["flip"] == true) != swap);
                run(&mut s, "solid.chamfer", asked);
                let (cut, want) = (before - volume(&mut s), beyond_the_chamfer(7.07, flat, round));
                assert!((cut - want).abs() < 1e-3, "{sizes}, swapped {swap}: {cut} against {want}");
            }
        }
    }
}

/// #41301: a chamfer as wide as the whole round face, its size typed to two decimals, so that it ends
/// 0.0035 mm past that face on the flat the face runs into, is built, within a thousandth of the
/// volume asked: 0.73.0 built it so. On a second block of that kind 0.73.0 took off 6.7 times the
/// chamfer asked, 0.0037 mm past the face; main refuses that one.
///
/// Test change (decision 99): the distance along the round face is measured round it, and round it both
/// faces are longer than the size typed (10.953 mm for 10.54, 11.876 for 11.54), so both chamfers end on
/// the face and are built. The volume asked is the triangle between the edge and the chamfer's ends, on the
/// bottom and on the round face, and that face's bulge past the line between the edge and its end.
#[test]
fn a_chamfer_a_hair_wider_than_a_round_face_is_built_where_it_was_right() {
    // the edge, the side the round face runs into, where, the block's height and length, a point on the
    // round face, and the chamfer's distances along that face and along the bottom
    for (edge, side, end, top, long, through, sizes) in [
        (21.895168465f64, 26.761854854f64, 9.345279338f64, 16.506266658, 10.12, [25.472283276, 4.077004423], [10.54f64, 4.14]),
        (30.435852059, 35.109306794, 10.547313395, 30.545545106, 34.13, [33.888617714, 4.779146463], [11.54, 2.23]),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[side, end], [side, top], [0, top], [0, 0], [edge, 0]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [edge, 0], "end": [side, end], "through": through}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": long, "operation": "new", "body_name": "P"}));
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [[edge, 0, long / 2.0]], "distance": sizes[0], "distance2": sizes[1]}));
        // the round face is tangent to the side at its end: its radius from its two ends, its middle
        // beside its upper end
        let over = side - edge;
        let r = (over * over + end * end) / (2.0 * over);
        let turned = sizes[0] / r;
        assert!(turned < 2.0 * (over.det_hypot(end) / (2.0 * r)).det_asin(), "the chamfer ends on the round face");
        // how high it ends: from the edge round the face, whose middle is `end` up
        let high = end + r * (turned - (end / r).det_asin()).det_sin();
        let want = long * (sizes[1] * high / 2.0 + sliver(r, across(r, sizes[0])));
        let taken = before - volume(&mut s);
        assert!((taken / want - 1.0).abs() < 1e-3, "{taken} against {want}");
    }
}

/// #41301: another flat face of the part on the very plane the chamfer lies on is not that chamfer: one
/// longer than its round face is built there too, and that other face stays where it is.
///
/// Test change (scx PF11621, decisions 99 and 225): main refuses this chamfer; scx builds it at the size
/// asked, on through the upper flat. The size is a hair past the round face measured round it, and the arm
/// ends on that chamfer's plane. The volume is [`beyond_the_chamfer`]'s, and the arm loses nothing.
#[test]
fn a_chamfer_longer_than_its_round_face_is_refused_beside_a_face_on_the_same_plane() {
    let (mut s, edge) = bar_between_flats();
    let (r, flat, first) = (13.55f64, 3.79f64, 1.145f64);
    let round = 1.0001 * round_side(7.07);
    // the chamfer's two ends: on the flat, and on the round face's circle past the upper flat
    let near = [edge[0] - first, -flat];
    let turn = round / r - (flat / r).det_asin();
    let far = [r * turn.det_cos(), r * turn.det_sin()];
    let on = |y: f64| near[0] + (far[0] - near[0]) * (y - near[1]) / (far[1] - near[1]);
    // an arm down from the lower flat, clear of the edge, with its end on that plane
    let arm = json!([[-5, 0], [-5, -25], [on(-25.0), -25], [on(-15.0), -15], [0, -15], [0, 0], [-5, 0]]);
    run(&mut s, "sketch.create", json!({"name": "Arm", "plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": arm}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arm", "profiles": "all", "distance": 6, "operation": "join"}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [edge], "distance": round, "distance2": first}));
    let (cut, want) = (before - volume(&mut s), beyond_the_chamfer(7.07, first, round));
    assert!((cut - want).abs() < 1e-3, "{cut} against {want}");
}

/// #41301: `chamfer-past-a-round-face-0.73.0.sc`, saved by SolidCraft 0.73.0, is that bar with a chamfer
/// of 11.175481 by 1.145 mm: 0.73.0 took off 1674 mm³ for it. The design opens as saved, and says that it
/// came out differently; Undo shows the rebuilt one.
///
/// Test change (decision 99): main refuses the chamfer, as it is longer than the round face straight across.
/// Round the face it is 11.279, so the chamfer fits, and it is rebuilt at the size asked: the bar less
/// [`beyond_the_chamfer`].
#[test]
fn a_chamfer_past_a_round_face_saved_by_0_73_0_opens_as_saved_and_says_so() {
    opens_as_saved_and_rebuilds_at_its_size("chamfer-past-a-round-face-0.73.0.sc", 3520.507766, 11.175481);
}

/// A bar of radius 13.55 and 18.3 long between flats at y = `upper` and y = -3.79, and the middle of the
/// edge between the lower flat and the round face that is left on the +x side.
fn bar_with_a_round_side(upper: f64) -> (Session, [f64; 3]) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 13.55, "height": 18.3, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [-25, upper, -1], "length": 50, "width": 25, "height": 21, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-25, -28.79, -1], "length": 50, "width": 25, "height": 21, "operation": "cut"}));
    (s, [(13.55f64 * 13.55 - 3.79 * 3.79).sqrt(), -3.79, 9.15])
}

/// How far it is round that bar's side, from the lower flat to the upper one.
fn round_side(upper: f64) -> f64 {
    13.55 * ((upper / 13.55).det_asin() + (3.79f64 / 13.55).det_asin())
}

/// What a chamfer of that edge takes off, `flat` along the lower flat and `round` round the side
/// (decision 99): the bar beyond the line between its two ends, up to the upper flat. An end past the
/// round side is on the side's circle carried on. Summed over the height in thin slices.
fn beyond_the_chamfer(upper: f64, flat: f64, round: f64) -> f64 {
    let (r, low) = (13.55f64, -3.79f64);
    let (sin, cos) = ((low / r).det_asin() + round / r).det_sin_cos();
    let (from, to) = ([(r * r - low * low).sqrt() - flat, low], [r * cos, r * sin]);
    let slices = 200_000;
    let thick = (upper - low) / f64::from(slices);
    let across = (0..slices).map(|i| {
        let y = low + (f64::from(i) + 0.5) * thick;
        let line = from[0] + (to[0] - from[0]) * (y - from[1]) / (to[1] - from[1]);
        ((r * r - y * y).sqrt() - line).max(0.0)
    });
    18.3 * thick * across.sum::<f64>()
}

/// Decision 225 (#41301, scx PF11621): a chamfer a hair shorter than the round face beside its edge, one a
/// hair longer and one well past it are all built at the size asked, the longer ones cut on through the
/// upper flat. scx built them far too large once (1746 mm³ off instead of 270). So it is with Flip, where the
/// long distance is the second.
#[test]
fn a_chamfer_longer_than_its_round_face_is_never_built_at_another_size() {
    for share in [0.9999, 1.0001, 1.02] {
        let long = round_side(7.07) * share;
        for sizes in [json!({"distance": long, "distance2": 1.145}), json!({"distance": 1.145, "distance2": long, "flip": true})] {
            let (mut s, edge) = bar_with_a_round_side(7.07);
            let before = volume(&mut s);
            let mut asked = sizes.clone();
            asked["edges"] = json!([edge]);
            run(&mut s, "solid.chamfer", asked);
            let (cut, want) = (before - volume(&mut s), beyond_the_chamfer(7.07, 1.145, long));
            assert!((cut - want).abs() < 1e-3, "{sizes}: {cut} against {want}");
        }
    }
}

/// Decision 225: the size beside the face is no reason to refuse. An equal chamfer of 9.3 on a round
/// face 9.193 round runs on through the upper flat at the size asked, and is built.
#[test]
fn an_equal_chamfer_a_little_longer_than_its_round_face_is_built_at_the_size_asked() {
    let upper = 13.55 * (9.193 / 13.55 - (3.79f64 / 13.55).det_asin()).det_sin();
    assert!((round_side(upper) - 9.193).abs() < 1e-9);
    let (mut s, edge) = bar_with_a_round_side(upper);
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [edge], "distance": 9.3}));
    let (cut, want) = (before - volume(&mut s), beyond_the_chamfer(upper, 9.3, 9.3));
    assert!((cut - want).abs() < 1e-3, "{cut} against {want}");
}

/// The design `file`, a bar between flats at 7.07 and -3.79 with a chamfer of `long` by 1.145 mm saved far too
/// large, opens at the volume `saved` and says that it came out differently; Undo shows the chamfer at its size.
fn opens_as_saved_and_rebuilds_at_its_size(file: &str, saved: f64, long: f64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!((volume(&mut opened) - saved).abs() < 1e-3, "as saved: {}", volume(&mut opened));
    assert!(said.contains("came out differently"), "{said}");
    run(&mut opened, "edit.undo", json!({}));
    let bar = volume(&mut bar_with_a_round_side(7.07).0);
    let (now, want) = (volume(&mut opened), bar - beyond_the_chamfer(7.07, 1.145, long));
    assert!((now - want).abs() < 1e-3, "{now} against {want}");
}

/// Decision 225: `chamfer-past-a-round-face-0.76.0-scx.sc`, saved by a prerelease of the port, is the bar
/// with a chamfer of 11.5 by 1.145 mm, past its round face of 11.279: the prerelease took off 1922 mm³ for
/// it, with a warning. The design opens as saved, and Undo shows it at the size asked.
#[test]
fn a_chamfer_past_its_round_face_saved_too_large_opens_as_saved_and_says_so() {
    opens_as_saved_and_rebuilds_at_its_size("chamfer-past-a-round-face-0.76.0-scx.sc", 3272.627194, 11.5);
}
