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
