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
/// in `last`: 2920 mm². On the line, B and C share an edge and A has an open edge of its own. With A
/// first in `last`, that one comes first in the body.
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

/// A side of a T-spline sheet can start on a wall's open edge. Picked where that edge lies on the
/// one two other walls share, it takes the first of the two in the body, as in 0.73.0 (the areas are
/// that release's): with the open edge first the sheet leaves A, with the shared one first it leaves
/// B or C. A side that only touches is the same either way.
#[test]
fn a_tspline_side_takes_the_first_edge_on_the_line() {
    for (last, order, area) in [
        (["A", "D"], "g0", 499.258_603_140_6),
        (["A", "D"], "g1", 431.474_050_509_5),
        (["A", "D"], "g2", 373.386_140_540_0),
        (["D", "A"], "g0", 499.258_603_140_6),
        (["D", "A"], "g1", 470.876_976_144_8),
        (["D", "A"], "g2", 420.640_037_587_6),
    ] {
        let mut s = Session::default();
        star(&mut s, last);
        sheet(&mut s, [0, 0, 10], order);
        is(&mut s, "Body1", "area_mm2", area, &format!("stitched {last:?}, {order}"));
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
/// a sheet attached Tangent to A's open edge on the line. It opens and rebuilds as it was, and the
/// edge can be given another order at the point it was picked at: at Touch, the sheet is the one
/// attached so from the start.
#[test]
fn a_tspline_side_saved_by_0_73_0_on_an_open_edge_takes_an_order_of_its_own() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tspline-side-on-an-open-edge-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    is(&mut s, "Body1", "area_mm2", 431.474_050_509_5, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "surface.tspline.edge_order", json!({"feature": "Sheet", "side": "t0", "edge": [0, 0, 10], "order": "g0"}));
    is(&mut s, "Body1", "area_mm2", 499.258_603_140_6, "its edge at Touch");
}

/// A fillet weld of 3 on a line where a solid has an inside corner of 90 degrees and A's open edge
/// lies, picked on that edge. An open edge has no corner, so the bead goes into the solid's, as in
/// 0.73.0 (its volume there), and not between B and C.
#[test]
fn a_weld_picked_on_an_open_edge_stays_in_the_solid_corner() {
    let mut s = Session::default();
    star(&mut s, ["A", "D"]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ell"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 60], [-60, 60], [-60, -60], [60, -60], [60, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Ell", "distance": 20, "operation": "new", "body_name": "L"}));
    let edges = run(&mut s, "model.edges", json!({"body": "A"}));
    let on_the_line = |e: &&Value| e["mid"][0].as_f64().unwrap().abs() + e["mid"][1].as_f64().unwrap().abs() < 1e-9;
    let open = edges["edges"].as_array().unwrap().iter().find(on_the_line).unwrap();
    assert_eq!(open["name"], "F2:side:l1~1", "the open edge comes first");
    let line = json!([{"body": "A", "index": open["index"], "edge": [0, 0, 10]}]);
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 3}, "picks": {"line": line}}));
    run(&mut s, "weld.to_bodies", json!({}));
    is(&mut s, "W1 fillet 1", "volume_mm3", 261.750_554_396_6, "in the solid's corner");
}

/// A Fillet of two distances on the line, whichever edge comes first. With 2 on both walls it is the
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
