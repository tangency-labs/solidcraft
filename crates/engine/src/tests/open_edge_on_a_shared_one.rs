use super::*;

/// Where each wall starts and ends: three from the line at (0, 0), and a fourth from the third
/// one's far end.
const ARMS: [[(f64, f64); 2]; 4] =
    [[(0.0, 0.0), (40.0, 0.0)], [(0.0, 0.0), (0.0, 40.0)], [(0.0, 0.0), (-24.0, -32.0)], [(-24.0, -32.0), (-50.0, -32.0)]];

/// Walls 20 high on the lines `arms`: the bodies A, B, C and so on.
fn walls(s: &mut Session, arms: &[[(f64, f64); 2]]) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Arms"}));
    for [a, b] in arms {
        run(s, "sketch.line", json!({"points": [[a.0, a.1], [b.0, b.1]]}));
    }
    run(s, "sketch.finish", json!({}));
    for (name, k) in ["A", "B", "C", "D"].iter().zip(1..=arms.len()) {
        run(s, "surface.extrude", json!({"sketch": "Arms", "curves": [format!("l{k}")], "distance": 20, "body_name": name}));
    }
}

/// The walls of [`ARMS`] stitched, the first three first and then `last`, into the body named first
/// in `last`: 2920 mm². On the line, B and C share an edge and A has an open edge of its own.
fn star(s: &mut Session, last: [&str; 2]) {
    walls(s, &ARMS);
    run(s, "surface.stitch", json!({"bodies": ["A", "B", "C"]}));
    run(s, "surface.stitch", json!({"bodies": last}));
}

/// A T-spline sheet of 20 x 20 with 4 x 4 spans, its side t0 attached at `at`.
fn sheet(s: &mut Session, at: [i32; 3], order: &str) {
    run(s, "surface.tspline", json!({"size": [20, 20], "spans": [4, 4], "degree": 3, "centred": false, "name": "Sheet"}));
    run(s, "surface.tspline.attach", json!({"feature": "Sheet", "side": "t0", "edges": [at], "order": order}));
}

fn is(s: &mut Session, body: &str, key: &str, want: f64, what: &str) {
    let m = run(s, "inspect.measure", json!({"bodies": [body]}));
    let got = m["bodies"][0][key].as_f64().unwrap();
    assert!(rel(got, want) < 1e-6, "{what}: {body} has {key} {got}, want {want}");
}

/// The names of the edges of `body` on the line, in the body's order.
fn on_the_line(s: &mut Session, body: &str) -> Vec<String> {
    let edges = run(s, "model.edges", json!({"body": body}));
    let on = |e: &&Value| e["mid"][0].as_f64().unwrap().abs() + e["mid"][1].as_f64().unwrap().abs() < 1e-9;
    edges["edges"].as_array().unwrap().iter().filter(on).map(|e| e["name"].as_str().unwrap().to_owned()).collect()
}

/// The area of [`sheet`] on the line of [`star`]'s body as SolidCraft 0.73.0 made it at `order`: from
/// A's open edge where that comes first in the body, else from the edge B and C share, the sheet
/// leaving one of them. A side that only touches is the same either way.
fn sheet_area(s: &mut Session, body: &str, order: &str) -> f64 {
    let on = on_the_line(s, body);
    let [first, _] = &on[..] else { panic!("{on:?}") };
    match (order, first.contains('|')) {
        ("g0", _) => 499.258_603_140_6,
        ("g1", false) => 431.474_050_509_5,
        ("g1", true) => 470.876_976_144_8,
        ("g2", false) => 373.386_140_540_0,
        ("g2", true) => 420.640_037_587_6,
        _ => panic!("{order}"),
    }
}

/// A side of a T-spline sheet can start on a wall's open edge. Picked where that edge lies on the
/// one two other walls share, it takes the first of the two in the body, as in 0.73.0.
#[test]
fn a_tspline_side_takes_the_first_edge_on_the_line() {
    for last in [["A", "D"], ["D", "A"]] {
        for order in ["g0", "g1", "g2"] {
            let mut s = Session::default();
            star(&mut s, last);
            let area = sheet_area(&mut s, last[0], order);
            sheet(&mut s, [0, 0, 10], order);
            is(&mut s, "Body1", "area_mm2", area, &format!("stitched {last:?}, {order}"));
        }
    }
}

/// The edge a side took on the line can be given another order at the point it was picked at: set
/// from Tangent to Touch, the sheet has the area of one that only touches, as in 0.73.0.
#[test]
fn an_edge_on_the_line_gets_an_order_of_its_own_where_it_was_picked() {
    for last in [["A", "D"], ["D", "A"]] {
        let mut s = Session::default();
        star(&mut s, last);
        sheet(&mut s, [0, 0, 10], "g1");
        run(&mut s, "surface.tspline.edge_order", json!({"feature": "Sheet", "side": "t0", "edge": [0, 0, 10], "order": "g0"}));
        is(&mut s, "Body1", "area_mm2", 499.258_603_140_6, &format!("stitched {last:?}"));
    }
}

/// Three walls in a row, no three on one line. At the lower corner of two of them, the open edge
/// along the foot comes before the upright one they share, and a side picked there takes it, as in
/// 0.73.0; picked halfway up, it takes the upright one.
#[test]
fn a_tspline_side_picked_at_a_corner_keeps_its_edge() {
    for (at, order, area) in [
        ([40, 0, 0], "g0", 458.333_333_333_3),
        ([40, 0, 0], "g1", 464.291_703_815_4),
        ([40, 0, 10], "g0", 683.051_763_168_2),
        ([40, 0, 10], "g1", 626.440_087_099_2),
    ] {
        let mut s = Session::default();
        walls(&mut s, &[ARMS[0], ARMS[1], [(40.0, 0.0), (40.0, 30.0)]]);
        run(&mut s, "surface.stitch", json!({"bodies": ["C", "A", "B"]}));
        sheet(&mut s, at, order);
        is(&mut s, "Body1", "area_mm2", area, &format!("at {at:?}, {order}"));
    }
}

/// SolidCraft 0.73.0 saved `tspline-side-on-an-open-edge-0.73.0.sc`: [`star`]'s walls, A first, and
/// a sheet attached Tangent to A's open edge on the line, which came first in that release's body of
/// two shells. The walls are one shell now, so both bodies say they came out differently and are kept
/// as saved until Undo. Then the sheet is the one a new design has.
#[test]
fn a_tspline_side_saved_by_0_73_0_on_an_open_edge_is_kept_until_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tspline-side-on-an-open-edge-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    is(&mut s, "Body1", "area_mm2", 431.474_050_509_5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo"), "{said}");
    is(&mut s, "Body1", "area_mm2", 431.474_050_509_5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let area = sheet_area(&mut s, "A", "g1");
    is(&mut s, "Body1", "area_mm2", area, "rebuilt");
}

/// A Fillet of two distances on the line, whichever body is stitched first. With 2 on both walls it is the
/// circle that touches B and C 2 from the line: half their angle has the tangent 3, so its radius
/// is 6, over a turn with the tangent 3/4, and each wall loses 2 of its 20 high length. With 2 and 3
/// it adds what it adds to B and C stitched alone.
#[test]
fn a_two_distance_fillet_builds_on_the_line() {
    let round = |s: &mut Session, body: &str, second: i32| {
        let sizes = json!({"body": body, "edges": [[0, 0, 10]], "type": "two_distance", "distance": 2, "distance2": second});
        run(s, "solid.fillet", sizes);
        run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["area_mm2"].as_f64().unwrap()
    };
    let mut alone = Session::default();
    walls(&mut alone, &ARMS[1..3]);
    run(&mut alone, "surface.stitch", json!({"bodies": ["A", "B"]}));
    let uneven = round(&mut alone, "A", 3) - 1600.0;
    let even = 20.0 * (6.0 * cad_geom::det::atan(0.75) - 4.0);
    for last in [["A", "D"], ["D", "A"]] {
        for (second, adds) in [(2, even), (3, uneven)] {
            let mut s = Session::default();
            star(&mut s, last);
            let got = round(&mut s, last[0], second);
            assert!(rel(got, 2920.0 + adds) < 1e-9, "stitched {last:?}, 2 and {second}: {got}");
        }
    }
}

/// A Fillet whose radius runs from 2 to 3 along the line adds what it adds to B and C stitched
/// alone, whether A's open edge or the one B and C share comes first in the body.
#[test]
fn a_variable_fillet_builds_on_the_line() {
    let round = |s: &mut Session, body: &str| {
        let radii = json!({"body": body, "edges": [[0, 0, 10]], "type": "variable", "start": [0, 0, 0], "radius": 2, "radius2": 3});
        run(s, "solid.fillet", radii);
        run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["area_mm2"].as_f64().unwrap()
    };
    let mut alone = Session::default();
    walls(&mut alone, &ARMS[1..3]);
    run(&mut alone, "surface.stitch", json!({"bodies": ["A", "B"]}));
    let adds = round(&mut alone, "A") - 1600.0;
    let mut open_first = Vec::new();
    for last in [["A", "D"], ["D", "A"]] {
        let mut s = Session::default();
        star(&mut s, last);
        open_first.push(!on_the_line(&mut s, last[0])[0].contains('|'));
        let got = round(&mut s, last[0]);
        assert!(rel(got, 2920.0 + adds) < 1e-9, "stitched {last:?}: {got}, alone it adds {adds}");
    }
    assert_eq!(open_first, [true, false], "both orders are tried");
}
