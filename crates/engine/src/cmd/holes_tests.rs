//! Tests for `inspect.holes`: the holes of the final bodies. The expected values are derived by
//! hand from each fixture's geometry: a 60 x 40 x 10 plate from the origin, holes entered on its
//! top face (z = 10) and drilled down (axis [0, 0, -1]).

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
}

fn close(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < 1e-3)
}

fn holes(r: &Value) -> Vec<Value> {
    r["holes"].as_array().cloned().unwrap_or_default()
}

/// The hole whose entry point has this x (and y), by its centre.
fn at(r: &Value, x: f64, y: f64) -> Value {
    holes(r).into_iter().find(|h| close(&h["center"][0], x) && close(&h["center"][1], y)).unwrap_or_else(|| panic!("no hole at ({x}, {y}): {r}"))
}

#[test]
fn a_through_hole_and_a_blind_tapped_hole_are_reported_with_their_specifications() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6, "name": "Through"}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "thread": "M6", "depth": 8, "name": "Tapped"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");

    let through = at(&r, 15.0, 20.0);
    assert_eq!(through["body"], "Plate", "{through}");
    assert!(close(&through["center"][2], 10.0), "the entry is on the top face: {through}");
    assert_eq!(through["axis"], json!([0.0, 0.0, -1.0]), "{through}");
    assert!(close(&through["diameter"], 6.0) && close(&through["depth"], 10.0), "{through}");
    assert_eq!(through["through"], true, "{through}");
    assert!(through.get("thread").is_none(), "{through}");
    assert_eq!(through["source_feature"]["name"], "Through", "{through}");
    assert_eq!(through["off_normal"], false, "{through}");
    assert!(through["normal_deviation_deg"].as_f64().is_some_and(|d| d < 1e-3), "{through}");

    let tapped = at(&r, 45.0, 20.0);
    assert_eq!(tapped["through"], false, "{tapped}");
    assert!(close(&tapped["depth"], 8.0), "{tapped}");
    // The tap drill of an M6 is about 5 mm.
    assert!(tapped["diameter"].as_f64().is_some_and(|d| (4.8..5.2).contains(&d)), "{tapped}");
    assert!(tapped["thread"]["designation"].as_str().is_some_and(|d| d.contains("M6")), "{tapped}");
    assert_eq!(tapped["thread"]["hand"], "right", "{tapped}");
    assert_eq!(tapped["source_feature"]["name"], "Tapped", "{tapped}");

    // Two specifications, one hole each.
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 2, "{r}");
    assert!(groups.iter().all(|g| g["quantity"] == 1 && g["holes"].as_array().is_some_and(|h| h.len() == 1)), "{r}");
    // The body can be named, and an unknown one is refused.
    assert_eq!(holes(&run(&mut s, "inspect.holes", json!({"body": "Plate"}))).len(), 2);
    assert!(s.execute("inspect.holes", &json!({"body": "Nope"})).is_err());
}

#[test]
fn a_mirrored_hole_is_reported_where_it_ends_up() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6, "name": "Through"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    let mut xs: Vec<f64> = holes(&r).iter().filter_map(|h| h["center"][0].as_f64()).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 2, "{r}");
    assert!((xs[0] + 15.0).abs() < 1e-3 && (xs[1] - 15.0).abs() < 1e-3, "{xs:?}: {r}");
    assert!(holes(&r).iter().all(|h| close(&h["diameter"], 6.0) && h["through"] == true), "{r}");
}

#[test]
fn a_patterned_hole_reports_every_copy_and_the_copies_are_one_group() {
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 6, "name": "Through"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Through"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 8}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 4, "name": "Small"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 4, "{r}");
    for y in [20.0, 28.0, 36.0] {
        let h = at(&r, 15.0, y);
        assert!(close(&h["diameter"], 6.0) && h["through"] == true, "{h}");
    }
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 2, "{r}");
    let mut quantities: Vec<u64> = groups.iter().filter_map(|g| g["quantity"].as_u64()).collect();
    quantities.sort_unstable();
    assert_eq!(quantities, [1, 3], "{r}");
    let six = groups.iter().find(|g| close(&g["diameter"], 6.0)).cloned().unwrap_or_default();
    assert_eq!(six["holes"].as_array().map(Vec::len), Some(3), "{six}");
    assert!(six["holes"].as_array().is_some_and(|ix| ix.iter().all(|i| i.as_u64().is_some_and(|i| (i as usize) < 4))), "{six}");
}

#[test]
fn a_hole_leaning_off_its_faces_normal_is_flagged_with_the_deviation() {
    let mut s = Session::default();
    plate(&mut s);
    // 15° off the face's normal, in the XZ plane.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 20, 10], "diameter": 4, "direction": [0.25881904510252074, 0.0, -0.9659258262890683], "name": "Tilted"}),
    );
    run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "diameter": 4, "name": "Square"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    let square = at(&r, 10.0, 20.0);
    assert_eq!(square["off_normal"], false, "{square}");
    let tilted = holes(&r).into_iter().find(|h| h["off_normal"] == true).unwrap_or_else(|| panic!("no hole is off the normal: {r}"));
    assert!(tilted["normal_deviation_deg"].as_f64().is_some_and(|d| (d - 15.0).abs() < 0.01), "{tilted}");
    assert!(close(&tilted["diameter"], 4.0) && tilted["through"] == true, "{tilted}");
    assert_eq!(tilted["source_feature"]["name"], "Tilted", "{tilted}");
    // A tolerance wider than the lean takes it as square; a bad one is refused.
    let wide = run(&mut s, "inspect.holes", json!({"angle_tolerance_deg": 20}));
    assert!(holes(&wide).iter().all(|h| h["off_normal"] == false), "{wide}");
    assert!(close(&wide["angle_tolerance_deg"], 20.0), "{wide}");
    assert!(s.execute("inspect.holes", &json!({"angle_tolerance_deg": -1})).is_err());
    assert!(s.execute("inspect.holes", &json!({"angle_tolerance_deg": "wide"})).is_err());
}

#[test]
fn a_counterbore_and_a_countersink_are_reported_with_their_dimensions() {
    let mut s = Session::default();
    plate(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 20, 10], "diameter": 5, "depth": 8, "type": "counterbore", "cb_diameter": 9, "cb_depth": 4, "name": "Bored"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [45, 20, 10], "diameter": 5, "depth": 10, "type": "countersink", "cs_diameter": 10, "cs_angle": "90 deg", "name": "Sunk"}),
    );
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");

    let bored = at(&r, 15.0, 20.0);
    assert!(close(&bored["diameter"], 5.0) && close(&bored["depth"], 8.0), "{bored}");
    assert_eq!(bored["through"], false, "{bored}");
    assert!(close(&bored["counterbore"]["diameter"], 9.0) && close(&bored["counterbore"]["depth"], 4.0), "{bored}");
    assert!(bored.get("countersink").is_none(), "{bored}");

    let sunk = at(&r, 45.0, 20.0);
    assert!(close(&sunk["diameter"], 5.0), "{sunk}");
    assert_eq!(sunk["through"], true, "{sunk}");
    assert!(close(&sunk["countersink"]["diameter"], 10.0) && close(&sunk["countersink"]["angle_deg"], 90.0), "{sunk}");
    // The face is found past the countersink's rim too.
    assert!(sunk["normal_deviation_deg"].as_f64().is_some_and(|d| d < 1e-3), "{sunk}");
    assert!(bored["normal_deviation_deg"].as_f64().is_some_and(|d| d < 1e-3), "{bored}");
    assert!(sunk.get("counterbore").is_none(), "{sunk}");
}

#[test]
fn a_hole_cut_with_a_cylinder_is_a_hole_too_and_a_body_with_none_reports_none() {
    let mut s = Session::default();
    plate(&mut s);
    let none = run(&mut s, "inspect.holes", json!({}));
    assert_eq!((none["holes"].clone(), none["groups"].clone(), none["unchecked"].clone()), (json!([]), json!([]), json!([])), "{none}");
    assert!(close(&none["angle_tolerance_deg"], 0.001), "{none}");
    run(&mut s, "solid.cylinder", json!({"base": [30, 20, -1], "radius": 3, "height": 12, "axis": "Z", "operation": "cut", "targets": ["Plate"]}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    let h = at(&r, 30.0, 20.0);
    assert!(close(&h["diameter"], 6.0) && h["through"] == true, "{h}");
    // The cut starts below the plate, so the way in is the kernel's first end, the top.
    assert!(close(&h["depth"], 10.0), "{h}");
}

/// A hole a keyway interrupts is a hole, and so is one that breaks out of the plate's edge but
/// keeps more than half a turn of wall and 0.1 rad more (at x = 1.5 the edge cuts the Ø6 wall where
/// cos = -1/2, leaving 240 degrees). A half hole on the far edge is a notch, not a hole.
#[test]
fn a_keyway_hole_and_an_edge_breakout_are_holes_but_a_notch_is_not() {
    let mut s = Session::default();
    plate(&mut s);
    for x in [30.0, 1.5, 60.0] {
        run(&mut s, "solid.cylinder", json!({"base": [x, 20, -1], "radius": 3, "height": 12, "axis": "Z", "operation": "cut", "targets": ["Plate"]}));
    }
    run(&mut s, "solid.box", json!({"corner": [29, 20, -1], "length": 2, "width": 5, "height": 12, "operation": "cut", "targets": ["Plate"]}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    for x in [30.0, 1.5] {
        let h = at(&r, x, 20.0);
        assert!(close(&h["diameter"], 6.0), "{h}");
    }
}

#[test]
fn a_blind_hole_with_a_drill_point_is_not_through() {
    let mut s = Session::default();
    plate(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 20, 10], "diameter": 6, "depth": 6, "tip_angle": "118 deg", "type": "drilled", "name": "Drilled"}),
    );
    let r = run(&mut s, "inspect.holes", json!({}));
    let h = at(&r, 30.0, 20.0);
    assert_eq!(h["through"], false, "{h}");
    assert!(close(&h["depth"], 6.0) && close(&h["diameter"], 6.0), "{h}");
}

/// Two fins of one body with a gap smaller than the hole's radius between them: the hole through
/// both is two through holes, neither blind nor missing.
#[test]
fn a_hole_through_two_close_fins_is_two_through_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 24, "width": 20, "height": 5, "corner": [0, 0, 0], "operation": "new", "body_name": "Fins"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [0, 0, 5], "operation": "join", "name": "Fin1"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [12, 0, 5], "operation": "join", "name": "Fin2"}));
    run(&mut s, "solid.hole", json!({"position": [0, 10, 20], "diameter": 6, "name": "Cross"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    assert!(holes(&r).iter().all(|h| h["through"] == true && close(&h["depth"], 10.0)), "{r}");
}
