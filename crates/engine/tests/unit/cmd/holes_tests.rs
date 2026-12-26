//! Tests for `inspect.holes`: the holes of the final bodies. The expected values are derived by
//! hand from each fixture's geometry: a 60 x 40 x 10 plate from the origin, holes entered on its
//! top face (z = 10) and drilled down (axis [0, 0, -1]).

use cad_geom::det::DetMath;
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
    let mut s = crate::session();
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

// Cutting an M4 × 0.7 thread splits the cylindrical wall into strips (#27480).
// The ISO basic internal minor diameter is D − 5/4 of the fundamental triangle height.
#[test]
fn a_modelled_thread_keeps_the_through_hole_and_its_group() {
    let mut s = crate::session();
    plate(&mut s);
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 3.3, "height": 10, "base": [15, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "Drill"}),
    );
    run(&mut s, "solid.thread", json!({"face": [16.65, 20, 5], "designation": "M4x0.7", "modeled": true}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    let h = at(&r, 15.0, 20.0);
    assert!(close(&h["diameter"], 4.0 - 1.25 * 0.7 * 3_f64.sqrt() / 2.0), "{h}");
    assert!(close(&h["depth"], 10.0) && h["through"] == true, "{h}");
    assert_eq!(h["source_feature"]["name"], "Drill", "{h}");
    assert_eq!(h["thread"], json!({"designation": "M4", "hand": "right", "modeled": true}), "{h}");
    assert_eq!(r["groups"][0]["thread"], "M4", "{r}");
    assert_eq!(r["groups"][0]["holes"], json!([0]), "{r}");

    // A later, wider cut removes the thread. Inspection must report only the new plain bore.
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 10, "base": [15, 20, 0], "operation": "cut", "targets": ["Plate"]}));
    let plain = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&plain).len(), 1, "{plain}");
    let h = at(&plain, 15.0, 20.0);
    assert!(close(&h["diameter"], 6.0) && h.get("thread").is_none(), "{h}");
}

/// `within` keeps the holes whose entry point is in a box and the groups count
/// those only; without it the reply is as it was. A malformed box is refused, never ignored.
#[test]
fn within_keeps_the_holes_entered_in_a_box() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 10], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [50, 20, 10], "diameter": 4}));
    let all = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&all).len(), 3, "{all}");
    assert!(all.get("outside_within").is_none(), "{all}");

    // x from 5 to 35: the first two; the z range is wide.
    let r = run(&mut s, "inspect.holes", json!({"within": {"min": [5, 0, 0], "max": [35, 40, 20]}}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    assert!(holes(&r).iter().all(|h| close(&h["diameter"], 6.0)), "{r}");
    assert_eq!(r["outside_within"], 1, "{r}");
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 1, "the 4 mm hole's group is gone: {r}");
    assert_eq!((groups[0]["quantity"].as_u64(), groups[0]["holes"].as_array().map(Vec::len)), (Some(2), Some(2)), "{r}");
    // Each kept hole is the one the unfiltered call gave.
    for h in holes(&r) {
        assert!(holes(&all).contains(&h), "{h}");
    }
    // A box that holds none lists none.
    let none = run(&mut s, "inspect.holes", json!({"within": {"min": [100, 0, 0], "max": [110, 10, 10]}}));
    assert!(holes(&none).is_empty() && none["groups"] == json!([]) && none["outside_within"] == 3, "{none}");
    // The entry is on the top face, z = 10: a box under it keeps none.
    let below = run(&mut s, "inspect.holes", json!({"within": {"min": [0, 0, 0], "max": [60, 40, 9]}}));
    assert!(holes(&below).is_empty(), "{below}");
    for bad in [
        json!({"within": {"min": [0, 0, 0]}}),
        json!({"within": {"min": [9, 0, 0], "max": [1, 5, 5]}}),
        json!({"within": [0, 0, 0]}),
        json!({"within": null}),
    ] {
        assert!(s.execute("inspect.holes", &bad).is_err(), "{bad}");
    }
}

#[test]
fn a_modelled_thread_with_half_turn_faces_groups_two_separate_holes() {
    let mut s = crate::session();
    plate(&mut s);
    for x in [15, 45] {
        run(&mut s, "solid.hole", json!({"position": [x, 20, 10], "diameter": 3.3}));
    }
    let faces = json!([{"body": "Plate", "point": [16.65, 20, 5]}, {"body": "Plate", "point": [46.65, 20, 5]}]);
    run(&mut s, "solid.thread", json!({"faces": faces, "designation": "M4", "modeled": true, "continuous_flanks": false}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    for x in [15.0, 45.0] {
        let h = at(&r, x, 20.0);
        assert!(close(&h["depth"], 10.0) && h["through"] == true, "{h}");
    }
    assert_eq!(r["groups"][0]["thread"], "M4", "{r}");
    assert_eq!(r["groups"][0]["quantity"], 2, "{r}");
}

#[test]
fn a_modelled_partial_thread_moves_with_the_whole_bore_and_excludes_the_screw() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 3.3}));
    run(&mut s, "solid.thread", json!({"face": [16.65, 20, 5], "designation": "M4", "modeled": true, "length": 4, "from": [15, 20, 10]}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [30, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 10, "body_name": "Screw"}));
    run(&mut s, "solid.thread", json!({"face": [2, 0, 5], "designation": "M4", "modeled": true}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    let h = at(&r, 45.0, 20.0);
    assert_eq!(h["center"], json!([45.0, 20.0, 10.0]), "{h}");
    assert!(close(&h["depth"], 10.0) && h["through"] == true, "{h}");
    assert_eq!(h["thread"]["designation"], "M4", "{h}");
}

#[test]
fn a_modelled_blind_tap_keeps_its_floor_beside_a_plain_hole() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "thread": "M6x1", "modeled": true, "depth": 8, "name": "Tapped"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    let h = at(&r, 15.0, 20.0);
    assert!(close(&h["depth"], 8.0) && h["through"] == false, "{h}");
    assert_eq!(h["center"], json!([15.0, 20.0, 10.0]), "{h}");
    assert_eq!(h["thread"]["designation"], "M6x1", "{h}");
    assert_eq!(h["thread"]["modeled"], true, "{h}");
    assert!(at(&r, 45.0, 20.0).get("thread").is_none(), "{r}");

    // A mirror owns the copy's thread record, but the wall still names the tapped hole.
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 4, "{r}");
    let copy = at(&r, -15.0, 20.0);
    assert!(close(&copy["depth"], 8.0) && copy["through"] == false, "{copy}");
    assert_eq!(copy["source_feature"]["name"], "Tapped", "{copy}");
    assert_eq!(copy["thread"], json!({"designation": "M6x1", "hand": "left", "modeled": true}), "{copy}");
}

/// A tapped hole's thread is reported as the hole is cut: a thread given as a text parameter by
/// the size the parameter comes to now (not its name), and a left-hand designation as left-hand.
#[test]
fn a_tapped_holes_thread_is_reported_as_it_is_cut() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "parameters.add", json!({"name": "bolt", "expression": "M6", "unit": "text"}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "thread": "bolt", "depth": 8, "name": "Sized"}));
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "thread": "M6-LH", "depth": 8, "name": "Left"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    let left = at(&r, 15.0, 20.0);
    assert_eq!(left["thread"]["hand"], "left", "{left}");
    let sized = at(&r, 45.0, 20.0);
    assert_eq!(sized["thread"]["designation"], "M6", "{sized}");
    // Two specifications: the right-hand M6 and the left-hand one.
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(2), "{r}");
    // The parameter changed, the hole follows it, and so does what is reported.
    run(&mut s, "parameters.change", json!({"name": "bolt", "expression": "M8"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    let sized = at(&r, 45.0, 20.0);
    assert_eq!(sized["thread"]["designation"], "M8", "{sized}");
    assert!(close(&sized["diameter"], 6.8), "the M8 tap drill: {sized}");
    assert!(r["groups"].as_array().is_some_and(|g| g.iter().any(|g| g["thread"] == "M8")), "{r}");
}

/// #27480: an extruded ring's inward cylinder exchanges the axial and angular
/// NURBS directions. Its bore and a cut plate bore have the same physical depth.
#[test]
fn an_extruded_washer_bore_measures_thickness_not_circumference() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2.25}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2.5, "name": "Washer", "body_name": "Washer"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2.5, "corner": [20, -5, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4.5, "height": 2.5, "base": [25, 0, 0], "operation": "cut", "targets": ["Plate"]}));
    for (body, x) in [("Washer", 0.0), ("Plate", 25.0)] {
        let result = run(&mut s, "inspect.holes", json!({"body": body}));
        assert_eq!(holes(&result).len(), 1, "{body}: {result}");
        let h = at(&result, x, 0.0);
        assert!(close(&h["diameter"], 4.5) && close(&h["depth"], 2.5), "{body}: {h}");
        assert_eq!(h["through"], true, "{body}: {h}");
        let entry = h["center"][2].as_f64().unwrap();
        let axis = h["axis"][2].as_f64().unwrap();
        let exit = entry + 2.5 * axis;
        assert!(
            ((entry - 2.5).abs() < 1e-3 && exit.abs() < 1e-3) || (entry.abs() < 1e-3 && (exit - 2.5).abs() < 1e-3),
            "{body}: entry and exit must lie on the physical faces: {h}",
        );
    }
}

/// An extruded ring's bore whose rim a curved cut has reshaped keeps its depth: the ring's
/// cylinder puts the angle in its second NURBS parameter, so that parameter's range is the
/// bore's circumference (π × 5), not its depth. A Ø11 / Ø5 ring 6 mm tall stands on a block
/// whose top is z = 0 (the hole is blind there); a Ø100 cylinder along y, its lowest line at
/// z = 5, cuts the ring's top, so the rim rises from z = 5 (x = 0) to 55 − √(50² − 2.5²) =
/// 5.062539 (x = ±2.5).
#[test]
fn an_extruded_ring_bore_under_a_curved_cut_keeps_its_depth() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 8, "corner": [-10, -10, -8], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5.5}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 6, "operation": "join", "targets": ["Base"], "name": "Ring"}));
    let r = run(&mut s, "inspect.holes", json!({"body": "Base"}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    let h = at(&r, 0.0, 0.0);
    assert!(close(&h["diameter"], 5.0) && close(&h["depth"], 6.0) && close(&h["center"][2], 6.0), "{h}");
    assert_eq!(h["through"], false, "{h}");

    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 40, "base": [0, -20, 55], "axis": "Y", "operation": "cut", "targets": ["Base"]}));
    let r = run(&mut s, "inspect.holes", json!({"body": "Base"}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    let h = at(&r, 0.0, 0.0);
    let rim_top = 5.062539;
    assert!(close(&h["diameter"], 5.0) && close(&h["depth"], rim_top), "the depth runs from the block's top to the rim's highest point: {h}");
    assert!(close(&h["center"][2], rim_top), "the entry is on the rim: {h}");
    assert_eq!(h["axis"], json!([0.0, 0.0, -1.0]), "{h}");
    assert_eq!(h["through"], false, "the hole stops on the block: {h}");
}

/// Clearance holes countersunk for ISO 10642 screws, drilled into bores sketched with the plate,
/// keep the plate's thickness as their depth. The plate is a 60 x 40 sketch extruded 10 mm with
/// the M6 and M8 clearance circles in it (ISO 273 normal fit: Ø6.6 and Ø9), so each bore puts the
/// angle in its second NURBS parameter, whose range is its circumference (6.6π = 20.73 and 9π =
/// 28.27). The countersinks are the heads' dk plus 0.5 mm each side: 13.44 + 1 and 17.92 + 1.
#[test]
fn clearance_holes_countersunk_for_iso_10642_in_sketched_bores_keep_the_plates_thickness() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PlateSk"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 20], "radius": 3.3}));
    run(&mut s, "sketch.circle.center", json!({"center": [45, 20], "radius": 4.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Plate", "body_name": "Plate"}));
    let r = run(&mut s, "inspect.holes", json!({"body": "Plate"}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    for (x, d) in [(15.0, 6.6), (45.0, 9.0)] {
        let h = at(&r, x, 20.0);
        assert!(close(&h["diameter"], d) && close(&h["depth"], 10.0) && h["through"] == true, "{h}");
    }

    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "clearance": "M6", "head": "ISO 10642", "name": "M6"}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "clearance": "M8", "head": "ISO 10642", "name": "M8"}));
    let r = run(&mut s, "inspect.holes", json!({"body": "Plate"}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    for (x, d, cs) in [(15.0, 6.6, 14.44), (45.0, 9.0, 18.92)] {
        let h = at(&r, x, 20.0);
        assert!(close(&h["diameter"], d) && close(&h["depth"], 10.0), "the depth is the plate's thickness, not π × Ø: {h}");
        assert!(close(&h["center"][2], 10.0) && h["through"] == true, "{h}");
        assert!(close(&h["countersink"]["diameter"], cs) && close(&h["countersink"]["angle_deg"], 90.0), "{h}");
    }
}

#[test]
fn a_mirrored_hole_is_reported_where_it_ends_up() {
    let mut s = crate::session();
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

/// A 100 x 20 x 60 rib from (0, 220, 0) with two Ø9 holes countersunk Ø18 x 90°: at x = 30 from
/// its y = 220 face along +y, at x = 70 from its y = 240 face along −y.
fn countersunk_rib(s: &mut Session) {
    let sunk = |pos: [f64; 3], dir: [f64; 3], name: &str| json!({"position": pos, "direction": dir, "diameter": 9, "type": "countersink", "cs_diameter": 18, "cs_angle": "90 deg", "name": name});
    run(s, "solid.box", json!({"length": 100, "width": 20, "height": 60, "corner": [0, 220, 0], "operation": "new", "body_name": "Rib"}));
    run(s, "solid.hole", sunk([30.0, 220.0, 30.0], [0.0, 1.0, 0.0], "PlusY"));
    run(s, "solid.hole", sunk([70.0, 240.0, 30.0], [0.0, -1.0, 0.0], "MinusY"));
}

/// Whether `h` is a Ø9 hole through 20 mm countersunk Ø18 x 90°, entered at `center` along `axis`.
fn countersunk_at(h: &Value, center: [f64; 3], axis: [f64; 3]) -> bool {
    (0..3).all(|k| close(&h["center"][k], center[k]) && close(&h["axis"][k], axis[k]))
        && close(&h["diameter"], 9.0)
        && close(&h["depth"], 20.0)
        && h["through"] == true
        && close(&h["countersink"]["diameter"], 18.0)
        && close(&h["countersink"]["angle_deg"], 90.0)
}

/// A body mirror's copy of a countersunk hole is the hole mirrored: its entry on the copy's face,
/// the rib's thickness deep, with its countersink. The copy's cylinder and cone are held on
/// forms whose `v` runs the other way along their axes from their labels', from other origins;
/// read as the labels' heights, they put the wall 200 mm off the copy, 15.5 mm long (the wall
/// without its cone), and lost the countersink.
#[test]
fn a_mirrored_bodys_countersunk_holes_are_reported_where_they_end_up() {
    let mut s = crate::session();
    countersunk_rib(&mut s);
    run(&mut s, "solid.mirror", json!({"bodies": ["Rib"], "plane": "XZ"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 4, "{r}");
    let of = |body: &str| holes(&r).into_iter().filter(|h| h["body"] == body).collect::<Vec<_>>();
    let (rib, copy) = (of("Rib"), of("Rib (2)"));
    assert!(rib.iter().any(|h| countersunk_at(h, [30.0, 220.0, 30.0], [0.0, 1.0, 0.0])), "the rib keeps its holes: {r}");
    assert!(rib.iter().any(|h| countersunk_at(h, [70.0, 240.0, 30.0], [0.0, -1.0, 0.0])), "the rib keeps its holes: {r}");
    assert!(copy.iter().any(|h| countersunk_at(h, [30.0, -220.0, 30.0], [0.0, -1.0, 0.0])), "the copy's holes are mirrored: {r}");
    assert!(copy.iter().any(|h| countersunk_at(h, [70.0, -240.0, 30.0], [0.0, 1.0, 0.0])), "the copy's holes are mirrored: {r}");

    // A web drilled along +x and mirrored across YZ: the same on forms along another axis.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 60, "height": 60, "corner": [100, 0, 0], "operation": "new", "body_name": "Web"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [100, 30, 30], "direction": [1, 0, 0], "diameter": 9, "type": "countersink", "cs_diameter": 18, "cs_angle": "90 deg", "name": "PlusX"}),
    );
    run(&mut s, "solid.mirror", json!({"bodies": ["Web"], "plane": "YZ"}));
    let r = run(&mut s, "inspect.holes", json!({"body": "Web (2)"}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    assert!(countersunk_at(&holes(&r)[0], [-100.0, 30.0, 30.0], [-1.0, 0.0, 0.0]), "{r}");
}

/// The copies a body mirror makes of a plain through hole and a plain blind one, and the copies
/// linear and circular body patterns make of countersunk holes, are where they end up, as deep as
/// their sources.
#[test]
fn copied_bodies_report_their_holes_where_they_end_up() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 60, "corner": [0, 220, 0], "operation": "new", "body_name": "Rib"}));
    run(&mut s, "solid.hole", json!({"position": [30, 220, 30], "direction": [0, 1, 0], "diameter": 9, "name": "Through"}));
    run(&mut s, "solid.hole", json!({"position": [70, 240, 30], "direction": [0, -1, 0], "diameter": 9, "depth": 12, "name": "Blind"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Rib"], "plane": "XZ"}));
    let r = run(&mut s, "inspect.holes", json!({"body": "Rib (2)"}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    let through = at(&r, 30.0, -220.0);
    assert!(close(&through["depth"], 20.0) && through["through"] == true && through["countersink"].is_null(), "{through}");
    let blind = at(&r, 70.0, -240.0);
    assert_eq!(blind["axis"], json!([0.0, 1.0, 0.0]), "{blind}");
    assert!(close(&blind["depth"], 12.0) && blind["through"] == false, "{blind}");

    let mut s = crate::session();
    countersunk_rib(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Rib"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 100}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Rib"], "axis": "Z", "count": 2}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 6, "{r}");
    for (center, axis) in [
        ([30.0, 220.0, 130.0], [0.0, 1.0, 0.0]),
        ([70.0, 240.0, 130.0], [0.0, -1.0, 0.0]),
        ([-30.0, -220.0, 30.0], [0.0, -1.0, 0.0]),
        ([-70.0, -240.0, 30.0], [0.0, 1.0, 0.0]),
    ] {
        assert!(holes(&r).iter().any(|h| countersunk_at(h, center, axis)), "{center:?}: {r}");
    }
}

/// A body mirror turns a tapped hole's thread the other way: the copy of a right-hand M6 is a
/// left-hand hole and the copy of an M6-LH a right-hand one, as `model.threads` records them,
/// though the copies' faces still trace to the Hole features.
#[test]
fn a_mirrored_tapped_hole_is_reported_with_the_hand_its_copy_turns() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "thread": "M6", "depth": 8, "name": "Right"}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "thread": "M6-LH", "depth": 8, "name": "Left"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 4, "{r}");
    for (x, hand) in [(15.0, "right"), (-15.0, "left"), (45.0, "left"), (-45.0, "right")] {
        let h = at(&r, x, 20.0);
        assert_eq!(h["thread"]["hand"], hand, "x {x}: {h}");
    }
    assert_eq!(at(&r, -15.0, 20.0)["source_feature"]["name"], "Right", "{r}");
    // Each hand of each designation is a specification of its own.
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(4), "{r}");

    // The hand is the one of the hole's own thread, not of a longer thread on a wider step of
    // the same axis: an M6-LH tapped 2 mm from below into the floor of an M10 tapped 4 mm deep.
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "thread": "M10", "depth": 4, "name": "Wide"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 20, 0], "direction": [0, 0, 1], "thread": "M6-LH", "depth": 6, "thread_depth": 2, "name": "Narrow"}),
    );
    let r = run(&mut s, "inspect.holes", json!({}));
    let h = holes(&r).into_iter().find(|h| h["source_feature"]["name"] == "Narrow").unwrap_or_else(|| panic!("no Narrow hole: {r}"));
    assert_eq!((&h["thread"]["designation"], &h["thread"]["hand"]), (&json!("M6-LH"), &json!("left")), "{h}");
}

#[test]
fn a_patterned_hole_reports_every_copy_and_the_copies_are_one_group() {
    let mut s = crate::session();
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
    let mut s = crate::session();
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
    let mut s = crate::session();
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

/// A countersink with head clearance: the pocket over it reads as a counterbore as wide as the
/// countersink's rim, and the countersink is found at the pocket's floor, not lost.
#[test]
fn a_countersink_under_its_head_clearance_is_reported() {
    let mut s = crate::session();
    plate(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [45, 20, 10], "diameter": 5, "depth": 8, "type": "countersink", "cs_diameter": 10, "head_clearance": 1, "name": "Sunk"}),
    );
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 1, "{r}");
    let sunk = at(&r, 45.0, 20.0);
    assert!(close(&sunk["diameter"], 5.0) && close(&sunk["depth"], 8.0), "{sunk}");
    assert!(close(&sunk["countersink"]["diameter"], 10.0) && close(&sunk["countersink"]["angle_deg"], 90.0), "{sunk}");
    assert!(close(&sunk["counterbore"]["diameter"], 10.0) && close(&sunk["counterbore"]["depth"], 1.0), "{sunk}");
    // A plain counterbore's flat floor has no countersink.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 20, 10], "diameter": 5, "depth": 8, "type": "counterbore", "cb_diameter": 10, "cb_depth": 1, "name": "Bored"}),
    );
    let bored = at(&run(&mut s, "inspect.holes", json!({})), 15.0, 20.0);
    assert!(bored.get("countersink").is_none(), "{bored}");
    // A stepped pocket: a 10 mm, 1 mm deep counterbore over an 8 mm countersink's 2 mm head
    // clearance. The countersink's surface carried on would reach the wider step's floor too, at
    // 10 mm; it is reported where it starts, 8 mm across.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 20, 10], "diameter": 5, "depth": 8, "type": "countersink", "cs_diameter": 8, "head_clearance": 2, "name": "Stepped"}),
    );
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 1, "base": [30, 20, 9], "operation": "cut", "targets": ["Plate"]}));
    let stepped = at(&run(&mut s, "inspect.holes", json!({})), 30.0, 20.0);
    assert!(close(&stepped["countersink"]["diameter"], 8.0) && close(&stepped["countersink"]["angle_deg"], 90.0), "{stepped}");
    assert!(close(&stepped["counterbore"]["diameter"], 10.0) && close(&stepped["counterbore"]["depth"], 1.0), "{stepped}");
}

#[test]
fn a_hole_cut_with_a_cylinder_is_a_hole_too_and_a_body_with_none_reports_none() {
    let mut s = crate::session();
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
    let mut s = crate::session();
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
    let mut s = crate::session();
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
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 24, "width": 20, "height": 5, "corner": [0, 0, 0], "operation": "new", "body_name": "Fins"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [0, 0, 5], "operation": "join", "name": "Fin1"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [12, 0, 5], "operation": "join", "name": "Fin2"}));
    run(&mut s, "solid.hole", json!({"position": [0, 10, 20], "diameter": 6, "name": "Cross"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(holes(&r).len(), 2, "{r}");
    assert!(holes(&r).iter().all(|h| h["through"] == true && close(&h["depth"], 10.0)), "{r}");
}

/// #9088: drill tip angles are accepted on `(0.115°, 180°]` with `180°` producing a flat bottom,
/// and out-of-range tip angles are refused on both `solid.hole` and hole edits.
#[test]
fn tip_angle_180_builds_flat_bottom_and_out_of_range_tip_angles_are_refused() {
    let mut s = crate::session();
    plate(&mut s);
    let plate_vol = 60.0 * 40.0 * 10.0;
    let flat_hole_vol = std::f64::consts::PI * 2.5_f64.det_powi(2) * 5.0;

    // 180° is accepted on `solid.hole` and cuts a flat-bottomed cylinder (no extra drill cone).
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 20, 10], "diameter": 5, "depth": 5, "type": "drilled", "tip_angle": "180 deg", "name": "Flat"}),
    );
    let vol_180 = s.model.state().body("Plate").unwrap().volume().unwrap();
    assert!(
        (vol_180 - (plate_vol - flat_hole_vol)).abs() < 1e-2,
        "180° tip angle must cut a flat bottom: got {vol_180}, expected {}",
        plate_vol - flat_hole_vol
    );

    // Editing a pointed hole to 180° turns it into a flat bottom too.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [35, 20, 10], "diameter": 5, "depth": 5, "type": "drilled", "tip_angle": "118 deg", "name": "Pointed"}),
    );
    let vol_with_cone = s.model.state().body("Plate").unwrap().volume().unwrap();
    assert!(vol_with_cone < plate_vol - 2.0 * flat_hole_vol - 1.0, "118° tip must remove extra cone material: {vol_with_cone}");
    run(&mut s, "timeline.edit", json!({"feature": "Pointed", "set": {"hole.tip_angle": "180 deg"}}));
    let vol_two_flat = s.model.state().body("Plate").unwrap().volume().unwrap();
    assert!(
        (vol_two_flat - (plate_vol - 2.0 * flat_hole_vol)).abs() < 1e-2,
        "editing tip_angle to 180° must cut a flat bottom: got {vol_two_flat}, expected {}",
        plate_vol - 2.0 * flat_hole_vol
    );
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Pointed", "command": "solid.hole", "params": {"position": [35, 20, 10], "diameter": 5, "depth": 5, "type": "drilled", "tip_angle": "180 deg"}}),
    );
    let vol_redef = s.model.state().body("Plate").unwrap().volume().unwrap();
    assert!((vol_redef - (plate_vol - 2.0 * flat_hole_vol)).abs() < 1e-2, "redefining tip_angle to 180° must stay flat: {vol_redef}");

    // Out-of-range tip angles are refused on `solid.hole`, `timeline.edit`, and `timeline.redefine`.
    for angle in ["0 deg", "-30 deg", "0.1 deg", "0.115 deg", "181 deg", "720 deg"] {
        let blind = s.execute("solid.hole", &json!({"position": [50, 20, 10], "diameter": 5, "depth": 5, "type": "drilled", "tip_angle": angle}));
        assert!(blind.is_err(), "blind tip_angle {angle} should fail: {blind:?}");
        let through = s.execute("solid.hole", &json!({"position": [50, 20, 10], "diameter": 5, "tip_angle": angle}));
        assert!(through.is_err(), "through tip_angle {angle} should fail: {through:?}");
        let cbore = s.execute(
            "solid.hole",
            &json!({"position": [50, 20, 10], "diameter": 5, "depth": 6, "type": "counterbore", "cb_diameter": 9, "cb_depth": 2, "tip_angle": angle}),
        );
        assert!(cbore.is_err(), "counterbore tip_angle {angle} should fail: {cbore:?}");
        let csink = s.execute(
            "solid.hole",
            &json!({"position": [50, 20, 10], "diameter": 5, "depth": 6, "type": "countersink", "cs_diameter": 9, "tip_angle": angle}),
        );
        assert!(csink.is_err(), "countersink tip_angle {angle} should fail: {csink:?}");
        let edit = s.execute("timeline.edit", &json!({"feature": "Pointed", "set": {"hole.tip_angle": angle}}));
        assert!(edit.is_err(), "timeline.edit tip_angle {angle} should fail: {edit:?}");
        let redef = s.execute(
            "timeline.redefine",
            &json!({"feature": "Pointed", "command": "solid.hole", "params": {"position": [35, 20, 10], "diameter": 5, "depth": 5, "type": "drilled", "tip_angle": angle}}),
        );
        assert!(redef.is_err(), "timeline.redefine tip_angle {angle} should fail: {redef:?}");
    }
}

/// A through hole whose counterbore or head clearance is as deep as the plate, or deeper, is a
/// plain hole as wide as that recess, from `solid.hole` and from every edit that makes it so
/// (#32267; #9088 refused it).
#[test]
fn through_all_counterbore_and_countersink_head_clearance_past_exit_build_the_wide_hole() {
    let plate_volume = 60.0 * 40.0 * 10.0;
    let wide = |d: f64| std::f64::consts::PI * d * d / 4.0 * 10.0;
    let volume = |s: &Session| s.model.state().body("Plate").unwrap().volume().unwrap();
    let cbore = |depth: f64| json!({"position": [15, 20, 10], "diameter": 3, "type": "counterbore", "cb_diameter": 6, "cb_depth": depth});
    let csink = |depth: f64| json!({"position": [45, 20, 10], "diameter": 3, "type": "countersink", "cs_diameter": 7, "head_clearance": depth});
    for (hole, key, name, d) in
        [(&cbore as &dyn Fn(f64) -> Value, "hole.cb_depth", "Counterbore", 6.0), (&csink, "hole.head_clearance", "Countersink", 7.0)]
    {
        let want = plate_volume - wide(d);
        for deep in [10.0, 20.0, 5000.0] {
            let check = |s: &Session, how: &str| {
                let v = volume(s);
                assert!((v - want).abs() < 1e-6, "{name} {deep} by {how}: {v}, not {want}");
            };
            let mut s = crate::session();
            plate(&mut s);
            run(&mut s, "solid.hole", hole(deep));
            check(&s, "solid.hole");

            let mut s = crate::session();
            plate(&mut s);
            let mut p = hole(4.0);
            p["name"] = json!("H");
            run(&mut s, "solid.hole", p);
            assert!(volume(&s) > want + 1.0, "{name}: a shallow recess leaves the narrow bore");
            run(&mut s, "timeline.edit", json!({"feature": "H", "set": {key: deep}}));
            check(&s, "timeline.edit");
            run(&mut s, "timeline.edit", json!({"feature": "H", "set": {key: 4}}));
            run(&mut s, "timeline.redefine", json!({"feature": "H", "command": "solid.hole", "params": hole(deep)}));
            check(&s, "timeline.redefine");
        }
        // A set depth cleared to through all.
        let mut s = crate::session();
        plate(&mut s);
        let mut p = hole(10.0);
        p["name"] = json!("H");
        p["depth"] = json!(12);
        run(&mut s, "solid.hole", p);
        run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"depth": null}}));
        assert!((volume(&s) - want).abs() < 1e-6, "{name}: clearing the depth: {}", volume(&s));
    }
}

/// A 60 x 40 x 25 block at `scale`, and the parameters of a hole of diameter 10 right through it
/// from the middle of its top (#32267).
fn scaled_block(scale: f64, hole: Value) -> (Session, Value) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60.0 * scale, "width": 40.0 * scale, "height": 25.0 * scale, "corner": [0, 0, 0]}));
    let mut p = json!({"position": [30.0 * scale, 20.0 * scale, 25.0 * scale], "direction": [0, 0, -1], "diameter": 10.0 * scale});
    p.as_object_mut().unwrap().extend(hole.as_object().unwrap().clone());
    (s, p)
}

/// A counterbore as deep as a through hole, or deeper, builds the plain hole of its own width, 60 *
/// 40 * 25 - 25 * 64 pi, at every size of part: rounding doesn't decide it (#32267). So does a
/// countersink's head clearance. One a little shallower keeps its floor.
#[test]
fn a_counterbore_as_deep_as_a_through_hole_builds_the_wide_hole_at_every_size() {
    let pi = std::f64::consts::PI;
    for scale in [0.01, 1.0, 1000.0] {
        let want = (60_000.0 - 1600.0 * pi) * scale * scale * scale;
        for depth in [25.0, 30.0] {
            for hole in [
                json!({"type": "counterbore", "cb_diameter": 16.0 * scale, "cb_depth": depth * scale}),
                json!({"type": "countersink", "cs_diameter": 16.0 * scale, "head_clearance": depth * scale}),
            ] {
                let (mut s, p) = scaled_block(scale, hole);
                s.execute("solid.hole", &p).unwrap_or_else(|e| panic!("scale {scale} {p}: {e}"));
                let m = run(&mut s, "inspect.measure", json!({}));
                let volume = m["total"]["volume_mm3"].as_f64().unwrap();
                assert!((volume - want).abs() <= 1e-9 * want, "scale {scale} {p}: {volume}, not {want}");
                assert_eq!(m["bodies"][0]["face_types"], json!({"plane": 6, "cylinder": 1}), "scale {scale} {p}: {m}");
            }
        }
    }
    // The floor lies 2e-5 mm above the exit in each, clear of the bodies' tolerance, and the ring
    // under it stays: at 1000 times the size it was cut through, the floor taken to lie on the
    // exit face (#38449). Its volume is too small to tell there, its two faces are not.
    for (scale, short) in [(0.01, 0.002), (1.0, 0.00002), (1000.0, 0.00000002)] {
        let (mut s, p) = scaled_block(scale, json!({"type": "counterbore", "cb_diameter": 16.0 * scale, "cb_depth": (25.0 - short) * scale}));
        s.execute("solid.hole", &p).unwrap_or_else(|e| panic!("scale {scale}: {e}"));
        let m = run(&mut s, "inspect.measure", json!({}));
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        let want = (60_000.0 - 1600.0 * pi + (64.0 - 25.0) * pi * short) * scale * scale * scale;
        assert!((volume - want).abs() <= 1e-10 * want, "scale {scale}: {volume}, not {want}");
        assert_eq!(m["bodies"][0]["face_types"], json!({"plane": 7, "cylinder": 2}), "scale {scale}: {m}");
        let area = m["total"]["area_mm2"].as_f64().unwrap();
        let want = (9800.0 + 350.0 * pi - 6.0 * pi * short) * scale * scale;
        assert!((area - want).abs() <= 1e-9 * want, "scale {scale}: area {area}, not {want}");
    }
}

/// A blind hole keeps the floor it leaves above the far face, at every size of part: one 2e-5
/// mm thick, clear of the bodies' tolerance, and one 0.01 mm thick under a block 25000 deep. A
/// floor thinner than a millionth of the part was drilled through (#38450). A hole as deep as the
/// block still comes out through it.
#[test]
fn a_blind_hole_keeps_a_thin_floor_at_every_size() {
    let pi = std::f64::consts::PI;
    for scale in [0.01, 1.0, 1000.0] {
        for floor in [0.00002, 0.001, 0.01] {
            let (mut s, p) = scaled_block(scale, json!({"type": "simple", "depth": 25.0 * scale - floor}));
            s.execute("solid.hole", &p).unwrap_or_else(|e| panic!("scale {scale}, floor {floor}: {e}"));
            let m = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(m["bodies"][0]["face_types"], json!({"plane": 7, "cylinder": 1}), "scale {scale}, floor {floor}: {m}");
            let area = m["total"]["area_mm2"].as_f64().unwrap();
            let want = (9800.0 + 250.0 * pi) * scale * scale - 10.0 * pi * scale * floor;
            assert!((area - want).abs() <= 1e-9 * want, "scale {scale}, floor {floor}: area {area}, not {want}");
            let volume = m["total"]["volume_mm3"].as_f64().unwrap();
            let want = 60_000.0 * scale * scale * scale - 25.0 * pi * scale * scale * (25.0 * scale - floor);
            assert!((volume - want).abs() <= 1e-10 * want, "scale {scale}, floor {floor}: {volume}, not {want}");
        }
        let (mut s, p) = scaled_block(scale, json!({"type": "simple", "depth": 25.0 * scale}));
        s.execute("solid.hole", &p).unwrap_or_else(|e| panic!("scale {scale}, as deep as the block: {e}"));
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"][0]["face_types"], json!({"plane": 6, "cylinder": 1}), "scale {scale}, as deep as the block: {m}");
    }
}

/// Thin plates from a STEP file that states an accuracy of 0.001 mm build the full-depth
/// counterbore too, where a point near a face counts as on it (#32267).
#[test]
fn a_full_depth_counterbore_builds_in_a_coarse_step_plate() {
    let dir = std::env::temp_dir().join(format!("solidcraft-coarse-plate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for height in [0.02, 0.1, 1.0, 3.0] {
        let path = dir.join(format!("plate-{height}.step"));
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": height, "corner": [0, 0, 0]}));
        run(&mut s, "file.export_step", json!({"path": path.to_str().unwrap()}));
        let text = std::fs::read_to_string(&path).unwrap();
        let at = text.find("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(").unwrap() + "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(".len();
        let end = at + text[at..].find(')').unwrap();
        std::fs::write(&path, format!("{}1.E-3{}", &text[..at], &text[end..])).unwrap();
        for deeper in [1.0, 1.5] {
            let mut s = crate::session();
            run(&mut s, "file.insert_step", json!({"path": path.to_str().unwrap()}));
            assert!(s.model.state().bodies[0].body.tolerance() > 9e-4, "the file's accuracy is the body's");
            let hole = json!({"position": [30, 20, height], "direction": [0, 0, -1], "diameter": 10, "type": "counterbore", "cb_diameter": 16, "cb_depth": height * deeper});
            run(&mut s, "solid.hole", hole);
            let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let want = (2400.0 - 64.0 * std::f64::consts::PI) * height;
            assert!((volume - want).abs() <= 1e-9 * want, "{height} thick, {deeper} times as deep: {volume}, not {want}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The hole keeps its counterbore's values while they reach through the part, so the counterbore
/// is there again once the block is thicker than it is deep (#32267).
#[test]
fn a_full_depth_counterbore_comes_back_when_the_block_gets_thicker() {
    let pi = std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "25 mm"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": "H", "corner": [0, 0, 0]}));
    let hole = json!({"position": [30, 20, 0], "direction": [0, 0, 1], "diameter": 10, "type": "counterbore", "cb_diameter": 16, "cb_depth": 25});
    run(&mut s, "solid.hole", hole);
    for (height, removed) in [(25.0, 1600.0), (20.0, 1280.0), (40.0, 64.0 * 25.0 + 25.0 * 15.0), (25.0, 1600.0)] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{height} mm")}));
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let want = 2400.0 * height - removed * pi;
        assert!((volume - want).abs() <= 1e-9 * want, "height {height}: {volume}, not {want}");
    }
}

/// A counterbore as deep as the plate cuts only the bodies it names, also with another one lying
/// right under it. One as deep as a part with a slanted exit is on the hole's axis keeps to its
/// depth: the part is deeper beside the axis (#32267).
#[test]
fn a_full_depth_counterbore_leaves_what_lies_beyond_it() {
    let pi = std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [0, 0, -5], "operation": "new", "body_name": "Under"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 25, "corner": [0, 0, 0], "operation": "new", "body_name": "Top"}));
    let hole = json!({"position": [30, 20, 25], "direction": [0, 0, -1], "diameter": 10, "targets": ["Top"], "type": "counterbore", "cb_diameter": 16, "cb_depth": 25});
    run(&mut s, "solid.hole", hole);
    let volume = |name: &str| s.model.state().body(name).unwrap().volume().unwrap();
    assert!((volume("Under") - 12_000.0).abs() < 1e-6, "{}", volume("Under"));
    assert!((volume("Top") - (60_000.0 - 1600.0 * pi)).abs() < 1e-5, "{}", volume("Top"));

    // The underside rises 10 over the 60 of its length: 25 thick at one end, 15 at the other, 20
    // on the axis. The floor at 20 leaves the wedge between the two circles on the thick side, and
    // past the exit the counterbore's half circle on the thin side is cut short by its own wedge.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, -10], [60, -25], [0, -25]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 40, "direction": "symmetric"}));
    let before = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let hole = json!({"position": [30, 0, 25], "direction": [0, 0, -1], "diameter": 10, "type": "counterbore", "cb_diameter": 16, "cb_depth": 20});
    run(&mut s, "solid.hole", hole);
    let removed = before - run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    // A wedge of slope 1/6 over half a circle of radius r holds 2/3 r^3 / 6.
    let wedge = |r: f64| 2.0 / 3.0 * r * r * r / 6.0;
    let want = 64.0 * pi * 20.0 - wedge(8.0) + wedge(5.0);
    assert!((removed - want).abs() < 1e-5, "{removed}, not {want}");
}

/// A countersink exactly as wide as its hole cuts nothing beside it, so the part is the plain
/// hole's, 60 * 40 * 25 - 25 * 25 pi, at every size, at the entry and on the far side (#32267).
/// A narrower one is refused.
#[test]
fn a_countersink_as_wide_as_its_hole_builds_the_plain_hole() {
    for scale in [0.01, 1.0, 1000.0] {
        let want = (60_000.0 - 625.0 * std::f64::consts::PI) * scale * scale * scale;
        let same = 10.0 * scale;
        for hole in [
            json!({"type": "countersink", "cs_diameter": same}),
            json!({"type": "countersink", "cs_diameter": same, "head_clearance": 5.0 * scale}),
            json!({"far": {"type": "countersink", "cs_diameter": same}}),
            json!({"type": "countersink", "cs_diameter": same, "far": "same"}),
        ] {
            let (mut s, p) = scaled_block(scale, hole);
            s.execute("solid.hole", &p).unwrap_or_else(|e| panic!("scale {scale} {p}: {e}"));
            let m = run(&mut s, "inspect.measure", json!({}));
            let volume = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!((volume - want).abs() <= 1e-9 * want, "scale {scale} {p}: {volume}, not {want}");
            assert_eq!(m["bodies"][0]["face_types"], json!({"plane": 6, "cylinder": 1}), "scale {scale} {p}: {m}");
        }
        for hole in
            [json!({"type": "countersink", "cs_diameter": 0.999 * same}), json!({"far": {"type": "countersink", "cs_diameter": 0.999 * same}})]
        {
            let (mut s, p) = scaled_block(scale, hole);
            let err = s.execute("solid.hole", &p).unwrap_err().to_string();
            assert!(err.contains("at least as wide as the hole"), "scale {scale} {p}: {err}");
        }
    }
}

/// A countersink as wide as its hole has no depth that could meet the seat at the other end: the
/// other seat alone is cut (#32267).
#[test]
fn a_countersink_that_cuts_nothing_does_not_meet_the_other_seat() {
    let pi = std::f64::consts::PI;
    let same = json!({"type": "countersink", "cs_diameter": 10});
    for (height, hole, removed) in [
        (
            25.0,
            json!({"type": "countersink", "cs_diameter": 10, "head_clearance": 24, "far": {"type": "counterbore", "cb_diameter": 16, "cb_depth": 2}}),
            (25.0 * 25.0 + (64.0 - 25.0) * 2.0) * pi,
        ),
        (25.0, json!({"type": "counterbore", "cb_diameter": 16, "cb_depth": 24.9995, "far": same}), (64.0 * 24.9995 + 25.0 * 0.0005) * pi),
        (0.001, json!({"far": same}), 25.0 * 0.001 * pi),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": height, "corner": [0, 0, 0]}));
        let mut p = json!({"position": [30, 20, height], "direction": [0, 0, -1], "diameter": 10});
        p.as_object_mut().unwrap().extend(hole.as_object().unwrap().clone());
        s.execute("solid.hole", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let want = 2400.0 * height - removed;
        assert!((volume - want).abs() <= 1e-9 * want, "{p}: {volume}, not {want}");
    }
}

/// #9088: saved 0.55 documents holding out-of-range tip angles or full-depth through-all recesses
/// still evaluate cleanly without error via `Model::evaluate`.
#[test]
fn saved_055_holes_still_evaluate_without_error() {
    let mut s = crate::session();
    plate(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 20, 10], "diameter": 4, "depth": 5, "type": "drilled", "tip_angle": "118 deg", "name": "ZeroTip"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [25, 20, 10], "diameter": 4, "depth": 5, "type": "drilled", "tip_angle": "118 deg", "name": "LargeTip"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [40, 20, 10], "diameter": 3, "type": "counterbore", "cb_diameter": 6, "cb_depth": 4, "name": "DeepCB"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [52, 20, 10], "diameter": 3, "type": "countersink", "cs_diameter": 7, "head_clearance": 4, "name": "DeepCS"}),
    );

    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        match (f.name.as_str(), &mut f.kind) {
            ("ZeroTip", solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Drilled { tip_angle }, .. }) => {
                *tip_angle = "0 deg".into();
            }
            ("LargeTip", solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Drilled { tip_angle }, .. }) => {
                *tip_angle = "720 deg".into();
            }
            ("DeepCB", solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Counterbore { cb_depth, .. }, .. }) => {
                *cb_depth = "10".into();
            }
            ("DeepCS", solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Countersink { head_clearance, .. }, .. }) => {
                *head_clearance = Some("10".into());
            }
            _ => {}
        }
    }
    let mut model = solidcraft_doc::Model::default();
    model.evaluate(&doc);
    let errors: Vec<_> = model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (r.id, e.as_str()))).collect();
    assert!(errors.is_empty(), "saved 0.55 holes must keep evaluating without error: {errors:?}");
}

/// #32696: a hole a pocket wall cuts open stays where it is after a fillet elsewhere on the
/// body (the report's own steps; 0.64.0 put it at z = -264.6).
#[test]
fn a_hole_cut_open_by_a_pocket_wall_keeps_its_place_and_depth() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"name": "Plate", "body_name": "P", "length": "120 mm", "width": "80 mm", "height": "8 mm", "center": [0, 0, 4]})),
        ("sketch.create", json!({"plane": "XY", "offset": "8 mm", "name": "PocketSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [-50, -15], "p1": [-30, 15]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": "4 mm", "operation": "cut", "direction": "negative", "name": "Pocket"})),
        ("solid.hole", json!({"position": [28, 0, 8], "clearance": "M5", "name": "BoltHole"})),
        ("solid.hole", json!({"position": [-28, 0, 8], "clearance": "M5", "name": "BoltHole2"})),
        ("solid.fillet", json!({"edges": [[60, 40, 4]], "radius": "8 mm", "name": "Corner"})),
    ] {
        run(&mut s, command, params);
    }
    let out = run(&mut s, "inspect.holes", json!({}));
    let holes = out["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 2, "{out}");
    for (x, name) in [(28.0, "BoltHole"), (-28.0, "BoltHole2")] {
        let at = |h: &&serde_json::Value| (h["center"][0].as_f64().unwrap() - x).abs() < 1e-6 && h["center"][1].as_f64().unwrap().abs() < 1e-6;
        let hole = holes.iter().find(at).unwrap_or_else(|| panic!("no hole at x = {x}: {out}"));
        assert!((hole["center"][2].as_f64().unwrap() - 8.0).abs() < 1e-6, "{out}");
        assert!((hole["depth"].as_f64().unwrap() - 8.0).abs() < 1e-6, "{out}");
        assert_eq!(hole["source_feature"]["name"], name, "{out}");
    }
}

/// #2470: a modeled `solid.thread` on a shackle, a U-bow swept along a line, an arc and a line,
/// with two eyes joined at its ends and a pin bore cut through them, overflowed a 1 MiB stack
/// on 0.30.1. The solidcore kernel (#11351) and the 8 MiB app main stack (#15711) fixed it. This
/// builds the same 13 steps on an 8 MiB thread, as the app runs them; 1 MiB would trip unrelated
/// fillet certification (#15438). A stack overflow aborts the test process, so a regression
/// fails the run loudly.
#[test]
fn a_modelled_thread_in_a_shackle_bore_builds_on_the_app_stack() {
    let script: Value = json!({"commands": [
        {"command": "sketch.create", "params": {"plane": "XZ", "name": "path"}},
        {"command": "sketch.line", "params": {"points": [[17, 0], [17, 48.5]], "ids": ["leg_r"]}},
        {"command": "sketch.arc.center_point", "params": {"center": [0, 48.5], "start": [17, 48.5], "end": [-17, 48.5], "id": "bow"}},
        {"command": "sketch.line", "params": {"points": [[-17, 48.5], [-17, 0]], "ids": ["leg_l"]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "section"}},
        {"command": "sketch.circle.center", "params": {"center": [17, 0], "diameter": 13}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.sweep", "params": {"sketch": "section", "path_sketch": "path", "path": ["leg_r", "bow", "leg_l"], "operation": "new", "body_name": "Shackle"}},
        {"command": "solid.cylinder", "params": {"diameter": "32 mm", "height": "16.12 mm", "axis": "X", "base": [8.94, 0, 0], "operation": "join", "targets": ["Shackle"]}},
        {"command": "solid.cylinder", "params": {"diameter": "32 mm", "height": "16.12 mm", "axis": "X", "base": [-25.06, 0, 0], "operation": "join", "targets": ["Shackle"]}},
        {"command": "solid.cylinder", "params": {"diameter": "16 mm", "height": "52.12 mm", "axis": "X", "base": [-26.06, 0, 0], "operation": "cut", "targets": ["Shackle"]}}
    ]});
    let thread = json!({"commands": [
        {"command": "solid.thread", "params": {"face": [-17, 0, 8], "length": "16.12 mm", "modeled": true}}
    ]});
    std::thread::Builder::new()
        .name("app_stack".into())
        .stack_size(8 << 20)
        .spawn(move || {
            let mut s = crate::session();
            let volume = |s: &Session| {
                let st = s.model.state();
                assert_eq!(st.bodies.len(), 1, "one body, the shackle");
                let shackle = st.body("Shackle").expect("the shackle");
                assert!(shackle.is_closed(), "the shackle is a closed solid");
                solidcraft_kernel::measure(&shackle.body).expect("the shackle measures").volume
            };
            s.run_script(&script).expect("the shackle builds");
            let plain = volume(&s);
            s.run_script(&thread).expect("the thread builds");
            let threaded = volume(&s);
            assert!((threaded - plain).abs() > 1.0, "the thread is cut into the bore: {plain} mm3 before, {threaded} mm3 after");
        })
        .expect("spawn a thread with an 8 MiB stack")
        .join()
        .expect("the shackle script panicked on an 8 MiB stack");
}

/// Two bores with one counterbore, narrowest diameter and depth, told apart by their middle
/// steps (#37750). The plate is z = 0 to 12 and the holes are entered on top, so a cut from
/// z = a to b lies at depths 12 − b to 12 − a. All have Ø16 over z = 9..12 (depth 0..3). The
/// left one has Ø10 over z = 4..9 (depth 3..8) and Ø6 below (8..12); the right one Ø14 over
/// z = 7..9 (depth 3..5) and Ø6 below (5..12).
#[test]
fn bores_that_differ_only_in_a_middle_step_are_grouped_apart() {
    let plate_with = |middle: Value| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 80, "width": 30, "height": 12, "corner": [0, 0, 0], "body_name": "Plate"}));
        let cut = |s: &mut Session, base: [f64; 3], d: f64, h: f64| {
            run(s, "solid.cylinder", json!({"base": base, "diameter": d, "height": h, "operation": "cut", "targets": ["Plate"]}));
        };
        cut(&mut s, [20.0, 15.0, 0.0], 6.0, 12.0);
        cut(&mut s, [20.0, 15.0, 4.0], 10.0, 8.0);
        cut(&mut s, [20.0, 15.0, 9.0], 16.0, 3.0);
        cut(&mut s, [60.0, 15.0, 0.0], 6.0, 12.0);
        let z = middle[0].as_f64().unwrap_or_default();
        cut(&mut s, [60.0, 15.0, z], middle[1].as_f64().unwrap_or_default(), 12.0 - z);
        cut(&mut s, [60.0, 15.0, 9.0], 16.0, 3.0);
        run(&mut s, "inspect.holes", json!({}))
    };
    let step = |from: f64, to: f64, d: f64| json!({"kind": "cylinder", "from": from, "to": to, "diameter": d});

    let r = plate_with(json!([7.0, 14.0]));
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(2), "{r}");
    let left = at(&r, 20.0, 15.0);
    assert_eq!(left["stages"], json!([step(0.0, 3.0, 16.0), step(3.0, 8.0, 10.0), step(8.0, 12.0, 6.0)]), "{r}");
    let right = at(&r, 60.0, 15.0);
    assert_eq!(right["stages"], json!([step(0.0, 3.0, 16.0), step(3.0, 5.0, 14.0), step(5.0, 12.0, 6.0)]), "{r}");
    assert_eq!(r["groups"][0]["stages"], left["stages"], "{r}");
    assert_eq!(r["groups"][1]["stages"], right["stages"], "{r}");

    // The same middle step on both: one specification.
    let r = plate_with(json!([4.0, 10.0]));
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["groups"][0]["quantity"], 2, "{r}");

    // A plain counterbored hole is described by its counterbore: no stages.
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [30, 20, 10], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": 4}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert!(at(&r, 30.0, 20.0).get("stages").is_none() && r["groups"][0].get("stages").is_none(), "{r}");
}

/// The washer of `tests/step-conformance`: 40 mm wide, 3 mm thick, its hole 10 mm wide about the
/// z axis (the file's face #97, of the solid #99 of the part #12 with the shape #13).
const WASHER: &str = include_str!("../../../../../tests/step-conformance/washer.step");

/// The washer's hole as AP242 describes it: B1, 10 mm (-0.02, +0.05) wide and through, from the
/// top face down.
const WASHER_HOLE: &str = "\
#200=BASIC_ROUND_HOLE('bore','',$,$,#211,#212,#220,.T.);
#201=BASIC_ROUND_HOLE_OCCURRENCE('B1','',#13,.T.,#200);
#211=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(10.),#1);
#212=TOLERANCE_VALUE(#213,#214);
#213=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.02),#1);
#214=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.05),#1);
#220=SHAPE_REPRESENTATION('',(#221),#5);
#221=AXIS2_PLACEMENT_3D('',#222,#223,$);
#222=CARTESIAN_POINT('',(0.,0.,3.));
#223=DIRECTION('',(0.,0.,-1.));
#230=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#201,#100,#97);
";

/// The washer (part #12, shape representation #100) placed twice in an assembly: where it is, and
/// at (100, 0, 0) with its z axis along x.
const WASHER_TWICE: &str = "\
#300=PRODUCT('pair','pair','',(#8));
#301=PRODUCT_DEFINITION_FORMATION('','',#300);
#302=PRODUCT_DEFINITION('design','',#301,#9);
#303=PRODUCT_DEFINITION_SHAPE('','',#302);
#304=SHAPE_REPRESENTATION('',(#305,#306),#5);
#305=AXIS2_PLACEMENT_3D('',#14,#15,#16);
#306=AXIS2_PLACEMENT_3D('',#307,#16,#308);
#307=CARTESIAN_POINT('',(100.,0.,0.));
#308=DIRECTION('',(0.,1.,0.));
#309=SHAPE_DEFINITION_REPRESENTATION(#303,#304);
#320=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','first','',#302,#12,$);
#321=PRODUCT_DEFINITION_SHAPE('','',#320);
#322=ITEM_DEFINED_TRANSFORMATION('','',#17,#305);
#323=(REPRESENTATION_RELATIONSHIP('','',#100,#304)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#322)SHAPE_REPRESENTATION_RELATIONSHIP());
#324=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#323,#321);
#330=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','second','',#302,#12,$);
#331=PRODUCT_DEFINITION_SHAPE('','',#330);
#332=ITEM_DEFINED_TRANSFORMATION('','',#17,#306);
#333=(REPRESENTATION_RELATIONSHIP('','',#100,#304)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#332)SHAPE_REPRESENTATION_RELATIONSHIP());
#334=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#333,#331);
";

/// A folder of `tag`'s own and in it the washer's file with `entities` added.
fn washer_file(tag: &str, entities: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-file-holes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let end = WASHER.rfind("ENDSEC;").unwrap();
    let path = dir.join("washer.step");
    std::fs::write(&path, format!("{}{entities}{}", &WASHER[..end], &WASHER[end..])).unwrap();
    (dir, path.to_string_lossy().to_string())
}

/// The holes the reply `r` says a file describes, each with its body, by body and id.
fn file_holes(r: &Value) -> Vec<(String, Value)> {
    let bodies = r["file_holes"]["bodies"].as_array().cloned().unwrap_or_default();
    assert!(bodies.iter().all(|b| b["source"] == "file"), "{r}");
    let of = |b: &Value| {
        let name = b["body"].as_str().unwrap().to_string();
        b["holes"].as_array().unwrap().iter().map(|h| (name.clone(), h.clone())).collect::<Vec<_>>()
    };
    bodies.iter().flat_map(of).collect()
}

fn finding_kinds(hole: &Value) -> Vec<String> {
    hole["findings"].as_array().into_iter().flatten().map(|f| f["kind"].as_str().unwrap().to_string()).collect()
}

/// The faces of `body` on a cylinder of `diameter`.
fn walls(s: &Session, body: &str, diameter: f64) -> Vec<usize> {
    let state = s.model.state();
    let body = &state.body(body).unwrap().body;
    let wide = |f: &usize| match solidcraft_kernel::face_surface(body, *f) {
        Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) => (2.0 * radius - diameter).abs() < 1e-6,
        _ => false,
    };
    (0..body.face_count()).filter(wide).collect()
}

/// What a STEP file states of its holes comes back from the import and from `inspect.holes`,
/// tolerance included, marked as the file's and beside the hole read from the faces; a file that
/// states none adds nothing to either reply.
#[test]
fn a_files_holes_are_reported_as_the_file_states_them() {
    let (dir, path) = washer_file("stated", WASHER_HOLE);
    let mut s = crate::session();
    let inserted = run(&mut s, "file.insert_step", json!({"path": path}));
    let body = inserted["bodies"][0].as_str().unwrap().to_string();
    let bore = walls(&s, &body, 10.0);
    assert!(!bore.is_empty());
    let want = json!({"bodies": [{"body": body, "source": "file", "holes": [{
        "id": 201, "name": "B1", "kind": "simple", "record": "BASIC_ROUND_HOLE",
        "center": [0.0, 0.0, 3.0], "axis": [0.0, 0.0, -1.0],
        "diameter": 10.0, "diameter_tolerance": {"lower": -0.02, "upper": 0.05},
        "through": true, "faces": bore,
    }]}]});
    assert_eq!(inserted["file_holes"], want);
    let features = s.doc.features.len();
    let r = run(&mut s, "inspect.holes", json!({}));
    let mut placed = want.clone();
    placed["bodies"][0]["body"] = r["holes"][0]["body"].clone();
    assert_eq!(r["file_holes"], placed);
    assert_eq!((holes(&r).len(), s.doc.features.len()), (1, features), "{r}");
    // The box of `within` holds for them too, and another body has none.
    let far = run(&mut s, "inspect.holes", json!({"within": {"min": [50, 50, 50], "max": [60, 60, 60]}}));
    assert!(far.get("file_holes").is_none(), "{far}");
    let near = run(&mut s, "inspect.holes", json!({"within": {"min": [-1, -1, 2], "max": [1, 1, 4]}}));
    assert_eq!(file_holes(&near).len(), 1, "{near}");
    plate(&mut s);
    let other = run(&mut s, "inspect.holes", json!({"body": "Plate"}));
    assert!(other.get("file_holes").is_none(), "{other}");
    // Opened as a design of its own, twice: the second time from the kept import, where there is one.
    for _ in 0..2 {
        let mut s = crate::session();
        let opened = run(&mut s, "doc.open", json!({"path": path}));
        assert_eq!(opened["file_holes"]["bodies"][0]["holes"], want["bodies"][0]["holes"], "{opened}");
    }
    let (plain_dir, plain) = washer_file("plain", "");
    let mut s = crate::session();
    assert!(run(&mut s, "file.insert_step", json!({"path": plain})).get("file_holes").is_none());
    assert!(run(&mut s, "inspect.holes", json!({})).get("file_holes").is_none());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(plain_dir);
}

/// The holes stay with the body through a move, a rename, a save and a fresh evaluation; where
/// the design changed what the file states, the hole says so and its sizes stay the file's.
#[test]
fn a_files_holes_follow_the_body_and_say_what_the_design_changed() {
    let (dir, path) = washer_file("follow", WASHER_HOLE);
    let mut s = crate::session();
    let body = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].as_str().unwrap().to_string();
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [0, 10, 0]}));
    run(&mut s, "body.rename", json!({"body": body, "name": "Ring"}));
    let one = |s: &mut Session| {
        let r = run(s, "inspect.holes", json!({}));
        let all = file_holes(&r);
        assert_eq!(all.len(), 1, "{r}");
        assert!(all[0].0.starts_with("Ring"), "{r}");
        assert_eq!((&all[0].1["diameter"], &all[0].1["diameter_tolerance"]["upper"]), (&json!(10.0), &json!(0.05)), "{r}");
        all[0].1.clone()
    };
    let moved = one(&mut s);
    assert_eq!((&moved["center"], &moved["axis"]), (&json!([0.0, 10.0, 3.0]), &json!([0.0, 0.0, -1.0])));
    assert_eq!(finding_kinds(&moved), Vec::<String>::new());
    let design = dir.join("ring.sc").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design}));
    let mut again = crate::session();
    run(&mut again, "doc.open", json!({"path": design}));
    assert_eq!(one(&mut again), moved, "after opening the saved design");
    let mut fresh = Session::new((*s.doc).clone());
    assert_eq!(one(&mut fresh), moved, "evaluated anew");

    // Twice as large about the hole's axis: 20 mm wide, and still 10 mm as the file has it. Its
    // top went from z = 3 to 6, so the file's place for it is not given as the body's.
    run(&mut again, "solid.scale", json!({"bodies": ["Ring"], "factor": 2, "origin": [0, 10, 0]}));
    let scaled = one(&mut again);
    assert_eq!(finding_kinds(&scaled), vec!["diameter_differs", "position_differs"], "{scaled}");
    assert_eq!((scaled.get("center"), scaled.get("axis")), (None, None), "{scaled}");
    assert!(scaled["findings"][0]["detail"].as_str().is_some_and(|d| d.contains("is 20 mm wide")), "{scaled}");
    // Bored out: none of its faces is left.
    run(&mut s, "solid.cylinder", json!({"base": [0, 10, -1], "diameter": 16, "height": 6, "operation": "cut", "targets": ["Ring"]}));
    let gone = one(&mut s);
    assert_eq!((finding_kinds(&gone), &gone["faces"]), (vec!["face_gone".to_string()], &json!([])), "{gone}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Where the design moved the hole, its place in the file is not given as its place on the body;
/// where an edit made its wall anew, the faces the file names are gone.
#[test]
fn a_files_hole_the_design_moved_or_remade_says_so() {
    let (dir, path) = washer_file("moved", WASHER_HOLE);
    let changed = |id: &str, mut params: Value| {
        let mut s = crate::session();
        let body = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
        if id == "solid.scale" {
            params["bodies"] = json!([body]);
        }
        run(&mut s, id, params);
        let r = run(&mut s, "inspect.holes", json!({}));
        let measured = (holes(&r)[0]["center"].clone(), holes(&r)[0]["diameter"].as_f64().unwrap());
        (file_holes(&r)[0].1.clone(), measured)
    };
    // Twice as large about x = 10: the axis goes from x = 0 to 10 - 2 * 10, the top to z = 6.
    let (moved, measured) = changed("solid.scale", json!({"factor": 2, "origin": [10, 0, 0]}));
    assert_eq!(measured, (json!([-10.0, 0.0, 6.0]), 20.0));
    assert_eq!(finding_kinds(&moved), vec!["diameter_differs", "position_differs"], "{moved}");
    assert_eq!((moved.get("center"), moved.get("axis"), &moved["diameter"]), (None, None, &json!(10.0)), "{moved}");
    // The wall 1 mm further out: 12 mm wide.
    let (remade, measured) = changed("solid.offset_face", json!({"faces": [[5, 0, 1.5]], "distance": -1}));
    assert!((measured.1 - 12.0).abs() < 1e-9, "{measured:?}");
    assert_eq!((finding_kinds(&remade), &remade["faces"]), (vec!["face_gone".to_string()], &json!([])), "{remade}");
    assert_eq!(remade["diameter"], 10.0, "{remade}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Joined to another body, a part keeps its hole where it was put, and takes it along when that
/// body moves: the washer is lifted onto a plate, 10 mm up, and the two then go 5 mm along x.
#[test]
fn a_joined_parts_file_hole_is_where_the_part_was() {
    let (dir, path) = washer_file("joined", WASHER_HOLE);
    let mut s = crate::session();
    let washer = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    run(&mut s, "solid.move", json!({"bodies": [washer], "translate": [0, 0, 10]}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [-30, -30, 0], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.move", json!({"bodies": ["Base"], "translate": [0, 2, 0]}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": [washer], "operation": "join"}));
    let one = |s: &mut Session| {
        let r = run(s, "inspect.holes", json!({}));
        let all = file_holes(&r);
        assert_eq!(all.len(), 1, "{r}");
        assert!(all[0].0.starts_with("Base") && finding_kinds(&all[0].1).is_empty(), "{r}");
        assert_eq!(all[0].1["faces"].as_array().map(Vec::len), Some(walls(s, "Base", 10.0).len()), "{r}");
        (all[0].1["center"].clone(), all[0].1["axis"].clone())
    };
    assert_eq!(one(&mut s), (json!([0.0, 0.0, 13.0]), json!([0.0, 0.0, -1.0])));
    run(&mut s, "solid.move", json!({"bodies": ["Base"], "translate": [5, 0, 0]}));
    assert_eq!(one(&mut s), (json!([5.0, 0.0, 13.0]), json!([0.0, 0.0, -1.0])));
    let _ = std::fs::remove_dir_all(dir);
}

/// A part the file has twice, both joined to one body, has its hole there twice, each with its
/// own faces. One of them bored out is the one that is gone.
#[test]
fn a_repeated_part_joined_to_one_body_keeps_each_of_its_file_holes() {
    let (dir, path) = washer_file("united", &format!("{WASHER_HOLE}{WASHER_TWICE}"));
    let mut s = crate::session();
    let bodies = run(&mut s, "file.insert_step", json!({"path": path, "flatten": true}))["bodies"].clone();
    // A bar from one ring to the other, clear of both holes.
    run(&mut s, "solid.box", json!({"length": 92, "width": 5, "height": 3, "corner": [10, 10, 0], "operation": "new", "body_name": "Bar"}));
    run(&mut s, "solid.combine", json!({"target": bodies[0], "tools": [bodies[1], "Bar"], "operation": "join"}));
    let listed = |s: &mut Session| {
        let r = run(s, "inspect.holes", json!({}));
        let all = file_holes(&r);
        assert_eq!(all.len(), 2, "{r}");
        assert_eq!(all[0].0, all[1].0, "{r}");
        all.into_iter().map(|(_, h)| (h["center"].clone(), finding_kinds(&h), h["faces"].as_array().unwrap().clone())).collect::<Vec<_>>()
    };
    let both = listed(&mut s);
    assert_eq!((&both[0].0, &both[1].0), (&json!([0.0, 0.0, 3.0]), &json!([103.0, 0.0, 0.0])));
    assert!(both.iter().all(|(_, findings, faces)| findings.is_empty() && !faces.is_empty()), "{both:?}");
    assert!(both[0].2.iter().all(|f| !both[1].2.contains(f)), "{both:?}");
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "diameter": 16, "height": 6, "operation": "cut", "targets": [bodies[0]]}));
    let left = listed(&mut s);
    assert_eq!((&left[0].1, left[0].2.len()), (&vec!["face_gone".to_string()], 0), "{left:?}");
    assert_eq!((&left[1].0, left[1].1.len(), left[1].2.is_empty()), (&json!([103.0, 0.0, 0.0]), 0, false), "{left:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A copy the design makes of a part has its hole, whose place there is not given: the file has
/// it at another.
#[test]
fn a_copied_parts_file_hole_does_not_claim_a_place() {
    let (dir, path) = washer_file("copied", WASHER_HOLE);
    let mut s = crate::session();
    let washer = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    // Along the hole's own axis, where the copy's wall is on the file's axis too.
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [washer], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50}));
    let r = run(&mut s, "inspect.holes", json!({}));
    let all = file_holes(&r);
    assert_eq!(all.len(), 2, "{r}");
    let (own, copy): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, h)| h.get("center").is_some());
    assert_eq!((own.len(), &own[0].1["center"], finding_kinds(&own[0].1).len()), (1, &json!([0.0, 0.0, 3.0]), 0), "{r}");
    assert_eq!(finding_kinds(&copy[0].1), vec!["position_differs"], "{r}");
    assert!(copy[0].1["faces"].as_array().is_some_and(|f| !f.is_empty()) && copy[0].1["diameter"] == 10.0, "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A body that takes up a part has its hole, also where the part stays (`keep_tools`) and no body
/// has a new name. A slot across the hole makes two faces of its wall, not a second hole.
#[test]
fn a_part_kept_beside_the_body_that_took_it_up_has_its_file_hole_on_both() {
    let (dir, path) = washer_file("kept", WASHER_HOLE);
    let mut s = crate::session();
    let washer = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    run(&mut s, "solid.move", json!({"bodies": [washer], "translate": [0, 0, 10]}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [-30, -30, 0], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": [washer], "operation": "join", "keep_tools": true}));
    let listed = |s: &mut Session| {
        let r = run(s, "inspect.holes", json!({}));
        let mut all = Vec::new();
        for (name, hole) in file_holes(&r) {
            assert_eq!((&hole["center"], finding_kinds(&hole).len()), (&json!([0.0, 0.0, 13.0]), 0), "{r}");
            assert_eq!(hole["faces"].as_array().map(Vec::len), Some(walls(s, &name, 10.0).len()), "{r}");
            all.push((name.clone(), walls(s, &name, 10.0).len()));
        }
        all.sort();
        all
    };
    let washer = washer.as_str().unwrap().to_string();
    let whole = walls(&s, "Base", 10.0).len();
    assert_eq!(listed(&mut s), [("Base".to_string(), whole), (washer.clone(), walls(&s, &washer, 10.0).len())]);
    run(&mut s, "solid.box", json!({"length": 60, "width": 2, "height": 5, "corner": [-30, -1, 10], "operation": "cut", "targets": ["Base"]}));
    assert!(walls(&s, "Base", 10.0).len() > whole);
    assert_eq!(listed(&mut s).len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// A part joined to its own copies keeps its name and has its hole as often as they do: the
/// part's own where the file has it, the others with their faces and without a place. Split
/// between them, each piece has its own.
#[test]
fn a_part_joined_to_its_copies_has_its_file_hole_as_often() {
    let (dir, path) = washer_file("row", WASHER_HOLE);
    let mut s = crate::session();
    let washer = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    // The rings overlap clear of each other's holes.
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [washer], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "join": true}));
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), [washer.as_str().unwrap()]);
    let listed = |s: &mut Session| {
        let r = run(s, "inspect.holes", json!({}));
        let all = file_holes(&r);
        assert_eq!(all.len(), 3, "{r}");
        for (name, hole) in &all {
            let own: Vec<usize> = hole["faces"].as_array().unwrap().iter().map(|f| f.as_u64().unwrap() as usize).collect();
            assert!(!own.is_empty() && own.iter().all(|f| walls(s, name, 10.0).contains(f)), "{r}");
            let (center, findings) = (hole.get("center").cloned(), finding_kinds(hole));
            assert!(center == Some(json!([0.0, 0.0, 3.0])) && findings.is_empty() || center.is_none() && findings == ["position_differs"], "{r}");
        }
        assert_eq!(all.iter().filter(|(_, h)| h.get("center").is_some()).count(), 1, "{r}");
        let faces: std::collections::BTreeSet<(String, String)> = all.iter().map(|(name, h)| (name.clone(), h["faces"].to_string())).collect();
        assert_eq!(faces.len(), 3, "{r}");
        all.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    listed(&mut s);
    run(&mut s, "solid.split_body", json!({"body": washer, "plane": {"origin": [45, 0, 0], "normal": [1, 0, 0]}}));
    let mut of: Vec<usize> = s.model.state().bodies.iter().map(|b| listed(&mut s).iter().filter(|name| **name == b.name).count()).collect();
    of.sort_unstable();
    assert_eq!(of, [1, 2]);
    let _ = std::fs::remove_dir_all(dir);
}

/// A STEP file of a plate with two holes, `Left` 8 mm wide and through at x = 15, `Right` 5 mm wide
/// and 8 deep at x = 45, each with the record that says so, and the record of a thread.
fn two_holes_file(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-file-holes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plate.step").to_string_lossy().to_string();
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 8}));
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 5, "depth": 8}));
    run(&mut s, "file.export_step", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    let id = |has: &dyn Fn(&str) -> bool| text.lines().find(|line| has(line)).unwrap().split('=').next().unwrap().to_string();
    let (unit, context) = (id(&|l| l.contains("(LENGTH_UNIT()")), id(&|l| l.contains("GEOMETRIC_REPRESENTATION_CONTEXT(3)")));
    let (shape, part) = (id(&|l| l.contains("=ADVANCED_BREP_SHAPE_REPRESENTATION(")), id(&|l| l.contains("=PRODUCT_DEFINITION_SHAPE(")));
    let mut records = "#900200=EXTERNALLY_DEFINED_FEATURE_DEFINITION('M6','thread',IDENTIFIER('M6'),#900201);\n\
         #900201=EXTERNAL_SOURCE(IDENTIFIER('ISO 261'));\n"
        .to_string();
    for (n, name, x, d, through) in [(900_000, "Left", 15, 8.0, true), (900_100, "Right", 45, 5.0, false)] {
        let radius = |l: &str| l.rsplit(',').next().and_then(|r| r.trim_end_matches(");").parse::<f64>().ok());
        let surface = id(&|l| l.contains("=CYLINDRICAL_SURFACE(") && radius(l).is_some_and(|r| (2.0 * r - d).abs() < 1e-6));
        let face = id(&|l| l.contains("=ADVANCED_FACE(") && l.contains(&format!(",{surface},")));
        let [occurrence, size, place, axes, point, down, usage, deep] = [1, 2, 3, 4, 5, 6, 7, 8].map(|i| n + i);
        let extent = if through { ("$".to_string(), "T") } else { (format!("#{deep}"), "F") };
        records += &format!(
            "#{n}=BASIC_ROUND_HOLE('','',{},$,#{size},$,#{place},.{}.);\n\
             #{occurrence}=BASIC_ROUND_HOLE_OCCURRENCE('{name}','',{part},.T.,#{n});\n\
             #{size}=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE({d:.1}),{unit});\n\
             #{place}=SHAPE_REPRESENTATION('',(#{axes}),{context});\n\
             #{axes}=AXIS2_PLACEMENT_3D('',#{point},#{down},$);\n\
             #{point}=CARTESIAN_POINT('',({x}.,20.,10.));\n\
             #{down}=DIRECTION('',(0.,0.,-1.));\n\
             #{usage}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{occurrence},{shape},{face});\n\
             #{deep}=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(8.),{unit});\n",
            extent.0, extent.1
        );
    }
    let end = text.rfind("ENDSEC;").unwrap();
    std::fs::write(&path, format!("{}{records}{}", &text[..end], &text[end..])).unwrap();
    (dir, path)
}

/// Of a part split between its two holes, a copy of either piece has that piece's hole, and a body
/// that takes both pieces up has both.
#[test]
fn a_copy_of_a_piece_has_the_file_hole_of_that_piece() {
    let (dir, path) = two_holes_file("pieces");
    let mut s = crate::session();
    let body = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    run(&mut s, "solid.split_body", json!({"body": body, "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
    let pieces: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let listed = |s: &mut Session| {
        let r = run(s, "inspect.holes", json!({}));
        let mut all: std::collections::BTreeMap<String, Vec<(String, bool)>> = Default::default();
        for (body, hole) in file_holes(&r) {
            assert!(hole["faces"].as_array().is_some_and(|f| f.len() == 1), "{r}");
            all.entry(body).or_default().push((hole["name"].as_str().unwrap().to_string(), hole.get("center").is_some()));
        }
        all
    };
    let split = listed(&mut s);
    let named: Vec<String> = pieces.iter().map(|piece| split[piece][0].0.clone()).collect();
    assert_eq!((split.len(), named.contains(&"Left".into()), named.contains(&"Right".into())), (2, true, true), "{split:?}");
    for (piece, hole) in pieces.iter().zip(&named) {
        let before = listed(&mut s);
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": [piece], "dir1": [0, 1, 0], "count1": 2, "spacing1": 100}));
        let made: Vec<_> = listed(&mut s).into_iter().filter(|(body, _)| !before.contains_key(body)).collect();
        assert_eq!(made.iter().map(|(_, holes)| holes.clone()).collect::<Vec<_>>(), [vec![(hole.clone(), false)]], "a copy of {piece}");
    }
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [0, 0, -5], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": pieces, "operation": "join", "keep_tools": true}));
    let mut both = listed(&mut s).remove("Base").unwrap_or_default();
    both.sort();
    assert_eq!(both, [("Left".to_string(), true), ("Right".to_string(), true)]);
    let _ = std::fs::remove_dir_all(dir);
}

/// A disc of 120 mm with a 100 mm bore, whose wall is `flats` flats and a sixth of a cylinder: its
/// STEP file, `disc.step` in `dir`, with a hole that has them all.
fn disc_with_a_flat_sided_bore(dir: &std::path::Path, flats: i32) -> String {
    use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
    use solidcraft_geom::Loop2Geom;
    let (center, sixth) = (Vec2::new(0.0, 0.0), std::f64::consts::TAU / 6.0);
    let corner = |i: i32| {
        let angle = sixth * (1.0 + 5.0 * f64::from(i) / f64::from(flats));
        Vec2::new(50.0 * angle.det_cos(), 50.0 * angle.det_sin())
    };
    let mut segs = vec![Seg2::Arc { center, radius: 50.0, start: 0.0, sweep: sixth }];
    segs.extend((0..flats).map(|i| Seg2::Line { a: corner(i), b: corner(i + 1) }));
    let region = Region2 { outer: Loop2::circle(center, 60.0), holes: vec![Loop2 { segs }.reversed()] };
    let disc = solidcraft_kernel::extrude(&Plane::XY, &[region], 0.0, 3.0).unwrap().remove(0);
    let text = solidcraft_kernel::step_export(&[&disc], "disc").unwrap();
    let id = |line: &str| line.split('=').next().unwrap_or_default().to_string();
    let one = |has: &[&str]| text.lines().find(|l| has.iter().all(|h| l.contains(h))).map(id).unwrap_or_else(|| panic!("no {has:?}"));
    let (unit, part, shape) = (one(&["(LENGTH_UNIT()"]), one(&["=PRODUCT_DEFINITION_SHAPE("]), one(&["=ADVANCED_BREP_SHAPE_REPRESENTATION("]));
    let mut records = format!(
        "#900000=BASIC_ROUND_HOLE('','',$,$,#900002,$,$,.T.);\n#900001=BASIC_ROUND_HOLE_OCCURRENCE('Bore','',{part},.T.,#900000);\n\
         #900002=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(100.),{unit});\n"
    );
    // The bore's faces are the ones with one bound that are not on the disc's own cylinder.
    let rim = format!(",{},", one(&["=CYLINDRICAL_SURFACE(", ",60.0)"]));
    let bounds = |l: &str| l.split("(#").nth(1).and_then(|l| l.split(')').next()).map_or(0, |ids| ids.split(',').count());
    let walls: Vec<String> = text.lines().filter(|l| l.contains("=ADVANCED_FACE(") && !l.contains(&rim) && bounds(l) == 1).map(id).collect();
    assert_eq!(walls.len() as i32, flats + 1);
    for (i, face) in walls.into_iter().enumerate() {
        records += &format!("#{}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#900001,{shape},{face});\n", 900_010 + i);
    }
    let end = text.rfind("ENDSEC;").unwrap();
    let path = dir.join("disc.step");
    std::fs::write(&path, format!("{}{records}{}", &text[..end], &text[end..])).unwrap();
    path.to_string_lossy().to_string()
}

/// How many faces each hole of the files has in the design, and what was not read.
fn face_counts(s: &mut Session) -> (Vec<Value>, Vec<usize>, Vec<Value>) {
    let r = run(s, "inspect.holes", json!({}));
    let all: Vec<Value> = file_holes(&r).into_iter().map(|(_, hole)| hole).collect();
    let counts = all.iter().map(|h| h["faces"].as_array().map_or(0, Vec::len)).collect();
    (all, counts, r["file_holes"]["not_read"].as_array().cloned().unwrap_or_default())
}

/// The flat faces of a bore are those of the copy whose round wall they lead to, however many flats
/// are between: neither copy has some of the other's.
#[test]
fn the_flat_faces_of_a_file_hole_go_with_their_own_copy() {
    let dir = std::env::temp_dir().join(format!("solidcraft-file-holes-flats-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = disc_with_a_flat_sided_bore(&dir, 30);
    let mut s = crate::session();
    let disc = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    // The discs overlap clear of each other's bores.
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [disc], "dir1": [1, 0, 0], "count1": 3, "spacing1": 110, "join": true}));
    let (_, counts, not_read) = face_counts(&mut s);
    assert_eq!((s.model.state().bodies.len(), counts, not_read), (1, vec![31; 3], vec![]));
    let _ = std::fs::remove_dir_all(dir);
}

/// A hole whose faces are too many to tell its copies apart by: that is said of each, and in
/// `not_read`; none is said to have lost its faces, and none has the others'.
#[test]
fn a_file_hole_with_too_many_faces_to_tell_its_copies_apart_says_so() {
    let dir = std::env::temp_dir().join(format!("solidcraft-file-holes-crowded-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = disc_with_a_flat_sided_bore(&dir, 650);
    let mut s = crate::session();
    let disc = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].clone();
    // Two of them have 1302 faces of the hole, four have 2604.
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [disc], "dir1": [1, 0, 0], "count1": 2, "spacing1": 110, "join": true}));
    let (_, counts, not_read) = face_counts(&mut s);
    assert_eq!((s.model.state().bodies.len(), counts, not_read), (1, vec![651; 2], vec![]));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [disc], "dir1": [0, 1, 0], "count1": 2, "spacing1": 110, "join": true}));
    let (holes, counts, not_read) = face_counts(&mut s);
    assert!(s.model.state().bodies.len() == 1 && !holes.is_empty() && counts.iter().all(|n| *n == 0), "{counts:?}");
    for hole in holes {
        let kinds = finding_kinds(&hole);
        assert!(kinds.contains(&"not_read".to_string()) && !kinds.contains(&"face_gone".to_string()), "{kinds:?}");
        assert_eq!((&hole["name"], &hole["diameter"]), (&json!("Bore"), &json!(100.0)));
    }
    assert!(matches!(&not_read[..], [line] if line.as_str().is_some_and(|l| l.contains("Bore") && l.contains("over 2000 faces"))), "{not_read:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A blind hole a file states has one depth, the file's, which is the one measured on its faces. A
/// thread the design puts on it says how far it goes on the measured hole alone, and the file's own
/// thread is named as not read.
#[test]
fn a_threaded_blind_hole_of_a_file_has_one_depth() {
    let (dir, path) = two_holes_file("threaded");
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let mut covered = Vec::new();
    for threaded in [false, true] {
        if threaded {
            run(&mut s, "solid.thread", json!({"face": [47.5, 20, 6], "designation": "M6", "length": 5, "from": [45, 20, 10], "modeled": false}));
        }
        let r = run(&mut s, "inspect.holes", json!({}));
        let stated = file_holes(&r).into_iter().map(|(_, h)| h).find(|h| h["name"] == "Right").unwrap();
        let measured = at(&r, 45.0, 20.0);
        assert_eq!((&stated["depth"], &stated["through"], finding_kinds(&stated).len()), (&json!(8.0), &json!(false), 0), "{r}");
        assert!(close(&measured["depth"], 8.0) && stated.get("thread_depth").is_none(), "{r}");
        let not_read = r["file_holes"]["not_read"].as_array().cloned().unwrap_or_default();
        assert!(not_read.iter().any(|n| n.as_str().is_some_and(|n| n.contains("threads are named here and not read"))), "{r}");
        covered.push(measured["thread_depth"].as_f64());
    }
    assert_eq!(covered, [None, Some(5.0)]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Split through its hole, each half has the hole with the faces it kept.
#[test]
fn a_split_bodys_pieces_each_keep_the_files_hole() {
    let (dir, path) = washer_file("split", WASHER_HOLE);
    let mut s = crate::session();
    let body = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].as_str().unwrap().to_string();
    run(&mut s, "solid.split_body", json!({"body": body, "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}}));
    let r = run(&mut s, "inspect.holes", json!({}));
    let all = file_holes(&r);
    assert_eq!(all.len(), 2, "{r}");
    assert_ne!(all[0].0, all[1].0);
    for (_, hole) in &all {
        assert_eq!((&hole["id"], &hole["center"], finding_kinds(hole)), (&json!(201), &json!([0.0, 0.0, 3.0]), Vec::new()), "{r}");
        assert!(hole["faces"].as_array().is_some_and(|f| !f.is_empty()), "{r}");
    }
    // The half that is not called as the washer was, bored out: its hole is gone there, and said.
    let half = all.iter().map(|(name, _)| name.clone()).find(|name| *name != body).unwrap();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "diameter": 16, "height": 6, "operation": "cut", "targets": [half]}));
    let r = run(&mut s, "inspect.holes", json!({}));
    let found: std::collections::BTreeMap<String, Vec<String>> = file_holes(&r).into_iter().map(|(name, h)| (name, finding_kinds(&h))).collect();
    assert_eq!(found, [(body.clone(), Vec::new()), (half, vec!["face_gone".to_string()])].into_iter().collect(), "{r}");

    // Split beside it, 15 mm along x: the hole is the larger piece's alone.
    let mut s = crate::session();
    let body = run(&mut s, "file.insert_step", json!({"path": path}))["bodies"][0].as_str().unwrap().to_string();
    run(&mut s, "solid.split_body", json!({"body": body, "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}}));
    let r = run(&mut s, "inspect.holes", json!({}));
    assert_eq!(s.model.state().bodies.len(), 2);
    let all = file_holes(&r);
    assert_eq!((all.len(), finding_kinds(&all[0].1).len(), &all[0].0), (1, 0, &holes(&r)[0]["body"].as_str().unwrap().to_string()), "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A part an assembly has twice has its hole at both places in the design. The import names it
/// once for the part it makes a component of, and for each body where it makes no components.
#[test]
fn a_repeated_parts_file_holes_are_at_each_of_its_places() {
    let (dir, path) = washer_file("twice", &format!("{WASHER_HOLE}{WASHER_TWICE}"));
    let first = (json!([0.0, 0.0, 3.0]), json!([0.0, 0.0, -1.0]));
    let second = (json!([103.0, 0.0, 0.0]), json!([-1.0, 0.0, 0.0]));
    let places = |r: &Value| {
        let mut all: Vec<(Value, Value)> = file_holes(r).into_iter().map(|(_, h)| (h["center"].clone(), h["axis"].clone())).collect();
        all.sort_by_key(|(c, _)| c[0].as_f64().map(|x| x as i64));
        all
    };
    for (options, listed) in
        [(json!({"path": path}), vec![first.clone()]), (json!({"path": path, "flatten": true}), vec![first.clone(), second.clone()])]
    {
        let mut s = crate::session();
        let inserted = run(&mut s, "file.insert_step", options.clone());
        assert_eq!(places(&inserted), listed, "{options}: {inserted}");
        let r = run(&mut s, "inspect.holes", json!({}));
        assert_eq!(places(&r), vec![first.clone(), second.clone()], "{options}: {r}");
        let names: std::collections::BTreeSet<String> = file_holes(&r).into_iter().map(|(b, _)| b).collect();
        let exact: std::collections::BTreeSet<String> = holes(&r).iter().map(|h| h["body"].as_str().unwrap().to_string()).collect();
        assert_eq!((names.len(), &names), (2, &exact), "{r}");
        assert!(file_holes(&r).iter().all(|(_, h)| finding_kinds(h).is_empty() && h["faces"] != json!([])), "{r}");
    }
    // The same file again: its bodies take other names, and each still has its own place's hole.
    let mut s = crate::session();
    for _ in 0..2 {
        let inserted = run(&mut s, "file.insert_step", json!({"path": path, "flatten": true}));
        assert_eq!(places(&inserted), vec![first.clone(), second.clone()], "{inserted}");
    }
    assert_eq!(file_holes(&run(&mut s, "inspect.holes", json!({}))).len(), 4);
    // The second place alone.
    let mut s = crate::session();
    let alone = run(&mut s, "file.insert_step", json!({"path": path, "body_index": 1}));
    assert_eq!(places(&alone), vec![second], "{alone}");
    let _ = std::fs::remove_dir_all(dir);
}

/// `file.export_step` with `holes: true` and `options`: its reply, the file's text and the design a
/// new session makes of the file.
fn written(s: &mut Session, tag: &str, options: Value) -> (Value, String, Session) {
    let dir = std::env::temp_dir().join(format!("solidcraft-write-holes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.step").to_string_lossy().to_string();
    let mut params = json!({"path": path, "holes": true});
    params.as_object_mut().unwrap().extend(options.as_object().cloned().unwrap());
    let reply = run(s, "file.export_step", params);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut read = crate::session();
    run(&mut read, "file.insert_step", json!({"path": path}));
    let _ = std::fs::remove_dir_all(dir);
    (reply, text, read)
}

/// The holes the file `written` read back states, without their ids, by their centre.
fn read_back(read: &mut Session) -> Vec<Value> {
    let r = run(read, "inspect.holes", json!({}));
    assert!(r["file_holes"].get("not_read").is_none_or(|n| n == &json!([])), "{r}");
    let mut all: Vec<Value> = file_holes(&r)
        .into_iter()
        .map(|(_, mut h)| {
            h.as_object_mut().unwrap().remove("id");
            h
        })
        .collect();
    all.sort_by(|a, b| a["center"].to_string().cmp(&b["center"].to_string()));
    all
}

/// The model's side of a file: all after the header, which has the time of the export.
fn data(text: &str) -> &str {
    &text[text.find("DATA;").unwrap()..]
}

/// A ⌀ dimension on the edge at `edge` of the design's one annotation plane, which looks from the
/// top, with what `tolerance` gives it.
fn dimensioned(s: &mut Session, edge: [f64; 3], tolerance: Value) {
    let plane = match s.doc.annotations.planes.first() {
        Some(plane) => json!(plane.id),
        None => run(s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].clone(),
    };
    let known = |s: &Session| -> Vec<String> {
        s.doc.annotations.planes[0].sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.clone()).collect()
    };
    let before = known(s);
    let at = [edge[0] + 5.0, edge[1] + 5.0];
    run(s, "sketch.dimension", json!({"sketch": plane, "entities": [{"edge": edge, "body": "Plate"}], "type": "diameter", "text_at": at}));
    let id = known(s).into_iter().find(|id| !before.contains(id)).unwrap();
    let mut params = json!({"sketch": plane, "dimension": id});
    params.as_object_mut().unwrap().extend(tolerance.as_object().cloned().unwrap());
    run(s, "sketch.dimension_tolerance", params);
}

/// The holes of the design go out as holes and come back as the features drilled them: diameter,
/// depth or through, bottom, recess, tolerance or fit, place and faces, in both editions that have
/// the records and beside the PMI that has the same dimensions. What Edition 3 has no record for is
/// said.
#[test]
fn a_designs_holes_are_written_as_holes_and_come_back() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 8, "name": "Fit"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [45, 20, 10], "diameter": 6.6, "depth": 7, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4, "tip_angle": "118 deg", "name": "Bored"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 8, 10], "diameter": 4, "type": "countersink", "cs_diameter": 8, "cs_angle": "90 deg", "name": "Sunk"}),
    );
    run(&mut s, "solid.hole", json!({"position": [30, 32, 10], "diameter": 5, "depth": 6, "name": "Flat"}));
    dimensioned(&mut s, [19.0, 20.0, 10.0], json!({"tolerance": {"fit": "H7"}}));
    dimensioned(&mut s, [50.5, 20.0, 10.0], json!({"tolerance": {"plus": 0.2, "minus": 0}}));
    let down = json!([0.0, 0.0, -1.0]);
    for (edition, pmi) in [(3, false), (4, false), (4, true)] {
        let (reply, text, mut read) = written(&mut s, &format!("all-{edition}-{pmi}"), json!({"ap242_edition": edition, "pmi": pmi}));
        assert_eq!((reply["holes"]["written"].as_u64(), reply["ap242_edition"].as_u64()), (Some(4), Some(edition)), "{reply}");
        assert_eq!(reply["pmi"]["dimensions"].as_u64(), pmi.then_some(2), "{reply}");
        assert_eq!(text.contains("DIMENSIONAL_SIZE("), pmi);
        let body = read.model.state().bodies[0].name.clone();
        let wall = |read: &Session, d: f64| walls(read, &body, d);
        let back = read_back(&mut read);
        let [fit, flat, sunk, bored] = &back[..] else { panic!("{back:?}") };
        let mut want = json!({
            "name": "Fit", "kind": "simple", "record": "BASIC_ROUND_HOLE", "center": [15.0, 20.0, 10.0], "axis": down,
            "diameter": 8.0, "diameter_tolerance": {"fit": "H7"}, "through": true, "faces": wall(&read, 8.0),
        });
        assert_eq!(*fit, want);
        want = json!({
            "name": "Flat", "kind": "simple", "record": "BASIC_ROUND_HOLE", "center": [30.0, 32.0, 10.0], "axis": down,
            "diameter": 5.0, "depth": 6.0, "through": false, "faces": flat["faces"],
        });
        if edition == 4 {
            want["bottom"] = json!({"kind": "flat"});
        }
        assert_eq!(*flat, want);
        want = json!({
            "name": "Bored", "kind": "counterbore", "record": "COUNTERBORE_HOLE_DEFINITION", "center": [45.0, 20.0, 10.0], "axis": down,
            "diameter": 6.6, "depth": 7.0, "through": false, "faces": bored["faces"],
            "steps": [{"diameter": 11.0, "diameter_tolerance": {"lower": 0.0, "upper": 0.2}, "depth": 4.0}],
        });
        if edition == 4 {
            want["bottom"] = json!({"kind": "conical", "tip_angle_deg": 118.0});
        }
        assert_eq!(*bored, want);
        want = json!({
            "name": "Sunk", "kind": "countersink", "record": "COUNTERSINK_HOLE_DEFINITION", "center": [30.0, 8.0, 10.0], "axis": down,
            "diameter": 4.0, "through": true, "faces": sunk["faces"], "cone": {"diameter": 8.0, "angle_deg": 90.0},
        });
        assert_eq!(*sunk, want);
        // Wall and floor; both walls, the seat and the drill point; wall and cone.
        for (hole, walled, more) in [(flat, vec![5.0], 1), (bored, vec![6.6, 11.0], 2), (sunk, vec![4.0], 1)] {
            let faces: Vec<usize> = hole["faces"].as_array().unwrap().iter().map(|f| f.as_u64().unwrap() as usize).collect();
            let own: Vec<usize> = walled.iter().flat_map(|d| wall(&read, *d)).collect();
            assert!(own.iter().all(|f| faces.contains(f)) && faces.len() == own.len() + more, "{hole}");
        }
        let not = reply["holes"]["not_written"].as_array().cloned().unwrap_or_default();
        let not: Vec<&str> = not.iter().filter_map(Value::as_str).collect();
        match edition {
            3 => assert_eq!(
                not,
                [
                    "Bored: written without its 118° drill point: AP242 edition 3 has no record for one; edition 4 has",
                    "Flat: written without its flat bottom: AP242 edition 3 has no record for one; edition 4 has",
                ]
            ),
            _ => assert_eq!(not, Vec::<&str>::new()),
        }
    }
}

/// Without `holes` the file is as it was, and Edition 1, which has no record for a hole of a
/// designed part, gets the same file with `holes` and names each hole it leaves out.
#[test]
fn a_file_without_hole_records_is_as_before() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 8, "name": "Fit"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [45, 20, 10], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4, "name": "Bored"}),
    );
    dimensioned(&mut s, [19.0, 20.0, 10.0], json!({"tolerance": {"fit": "H7"}}));
    let (plain, before, _) = written(&mut s, "off", json!({"holes": false}));
    assert!(plain.get("holes").is_none(), "{plain}");
    let (reply, text, mut read) = written(&mut s, "first", json!({}));
    assert_eq!(data(&text), data(&before));
    assert_eq!(read_back(&mut read), Vec::<Value>::new());
    let why = "AP242 edition 1 has no record for a hole of a designed part; editions 3 and 4 have";
    assert_eq!(reply["holes"], json!({"written": 0, "not_written": [format!("Fit: {why}"), format!("Bored: {why}")]}));
    let (_, third, _) = written(&mut s, "third-off", json!({"holes": null, "ap242_edition": 3}));
    assert!(!third.contains("ROUND_HOLE") && !third.contains("COUNTERBORE"));
    assert!(s.execute("file.export_step", &json!({"path": "part.step", "holes": "yes"})).is_err());
}

/// Two like holes keep a tolerance each, and a pattern of four is four holes, each at its place
/// with its faces: a `4×` dimension gives all four its tolerance.
#[test]
fn each_hole_of_a_pattern_is_written_with_its_own_place_faces_and_tolerance() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 32, 10], "diameter": 8, "name": "Tight"}));
    run(&mut s, "solid.hole", json!({"position": [45, 32, 10], "diameter": 8, "name": "Loose"}));
    run(&mut s, "solid.hole", json!({"position": [9, 8, 10], "diameter": 5, "depth": 6, "name": "Row"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Row"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 14}));
    dimensioned(&mut s, [19.0, 32.0, 10.0], json!({"tolerance": {"fit": "H7"}}));
    dimensioned(&mut s, [49.0, 32.0, 10.0], json!({"tolerance": {"upper": 8.3, "lower": 8.1}}));
    dimensioned(&mut s, [11.5, 8.0, 10.0], json!({"tolerance": {"plus": 0.05, "minus": 0.05}, "count": 4}));
    let (reply, _, mut read) = written(&mut s, "pattern", json!({"ap242_edition": 4}));
    assert_eq!(reply["holes"], json!({"written": 6}), "{reply}");
    let back = read_back(&mut read);
    let shown: Vec<(&str, &Value, &Value)> = back.iter().map(|h| (h["name"].as_str().unwrap(), &h["center"][0], &h["diameter_tolerance"])).collect();
    let (row, tight, loose) = (json!({"lower": -0.05, "upper": 0.05}), json!({"fit": "H7"}), json!({"lower": 0.1, "upper": 0.3}));
    let mut want = vec![("Tight", json!(15.0), &tight), ("Loose", json!(45.0), &loose)];
    want.extend([9.0, 23.0, 37.0, 51.0].map(|x| ("Row", json!(x), &row)));
    assert_eq!(shown.len(), want.len(), "{back:?}");
    for (name, x, tolerance) in &want {
        assert!(shown.contains(&(name, x, tolerance)), "{name} at {x}: {shown:?}");
    }
    // No face is of two holes.
    let faces: Vec<u64> = back.iter().flat_map(|h| h["faces"].as_array().unwrap().iter().map(|f| f.as_u64().unwrap())).collect();
    let each: std::collections::BTreeSet<u64> = faces.iter().copied().collect();
    assert!(faces.len() == each.len() && faces.len() >= 2 + 4 * 2, "{back:?}");

    // A second dimension on the same hole that gives another tolerance: neither is guessed.
    dimensioned(&mut s, [11.0, 32.0, 10.0], json!({"tolerance": {"fit": "F8"}}));
    let (reply, _, mut read) = written(&mut s, "torn", json!({"ap242_edition": 4}));
    let why = "Tight: its ⌀8 is written without a tolerance: two dimensions give it different ones";
    assert_eq!(reply["holes"], json!({"written": 6, "not_written": [why]}), "{reply}");
    let tight = read_back(&mut read).into_iter().find(|h| h["name"] == "Tight").unwrap();
    assert!(tight.get("diameter_tolerance").is_none() && tight["diameter"] == 8.0, "{tight}");
}

/// A part an assembly has twice has its hole once in the file and at both places in the design made
/// from it, also when the bodies are chosen; as separate products, or in one flat part, each placed
/// body has its own.
#[test]
fn a_part_placed_twice_has_its_hole_once_in_an_assembly() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Bracket"}));
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 8, "name": "Fit"}));
    dimensioned(&mut s, [19.0, 20.0, 10.0], json!({"tolerance": {"fit": "H7"}}));
    run(&mut s, "occurrence.ground", json!({"occurrence": made["occurrence"], "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": made["occurrence"], "translate": [0, 0, 50]}));
    run(&mut s, "occurrence.copy", json!({"component": made["component"], "translate": [0, 100, 0]}));
    let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies.len(), 2);
    for (tag, options, holes, records) in [
        ("assembly", json!({}), 1, 1),
        ("products", json!({"structure": "products"}), 2, 2),
        ("chosen", json!({"bodies": bodies}), 1, 1),
        ("flat", json!({"bodies": bodies, "persistent_face_names": true}), 2, 2),
        ("one", json!({"bodies": [bodies[1]]}), 1, 1),
    ] {
        let mut options = options.clone();
        options["ap242_edition"] = json!(3);
        let (reply, text, mut read) = written(&mut s, tag, options);
        assert_eq!(reply["holes"], json!({"written": holes}), "{tag}: {reply}");
        assert_eq!(text.matches("=BASIC_ROUND_HOLE(").count(), records, "{tag}");
        let back = read_back(&mut read);
        let measured = run(&mut read, "inspect.holes", json!({}));
        assert_eq!(back.len(), if tag == "one" { 1 } else { 2 }, "{tag}: {back:?}");
        for hole in &back {
            assert_eq!((&hole["diameter"], &hole["diameter_tolerance"]), (&json!(8.0), &json!({"fit": "H7"})), "{tag}");
            assert!(hole["faces"].as_array().is_some_and(|f| !f.is_empty()), "{tag}: {hole}");
            // At the hole the faces themselves have, wherever the part is.
            assert!(holes_near(&measured, hole), "{tag}: {hole}: {measured}");
        }
    }
}

/// Chosen bodies keep their components, and two places of a part that keep other bodies of it are
/// two parts in the file: each has the holes of the bodies it kept, on their own faces.
#[test]
fn chosen_bodies_of_a_part_placed_twice_have_their_own_holes() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Bracket"}));
    plate(&mut s);
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [80, 0, 0], "operation": "new", "body_name": "Foot"}));
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 8, "name": "Wide"}));
    run(&mut s, "solid.hole", json!({"position": [90, 10, 5], "diameter": 6, "name": "Narrow"}));
    run(&mut s, "occurrence.copy", json!({"component": made["component"], "translate": [0, 100, 0]}));
    let state = s.world_state().unwrap();
    let foot = |b: &&solidcraft_doc::ModelBody| b.name.starts_with("Foot");
    let mut chosen: Vec<String> = state.bodies.iter().filter(foot).map(|b| b.name.clone()).collect();
    chosen.extend(state.bodies.iter().find(|b| !foot(b)).map(|b| b.name.clone()));
    assert_eq!((state.bodies.len(), chosen.len()), (4, 3));
    let (reply, text, mut read) = written(&mut s, "chosen-parts", json!({"bodies": chosen, "ap242_edition": 4}));
    assert_eq!(reply["holes"], json!({"written": 3}), "{reply}");
    assert_eq!(text.matches("=BASIC_ROUND_HOLE(").count(), 3);
    let back = read_back(&mut read);
    let measured = run(&mut read, "inspect.holes", json!({}));
    let mut found: Vec<(&str, f64)> = back.iter().map(|h| (h["name"].as_str().unwrap(), h["diameter"].as_f64().unwrap())).collect();
    found.sort_by(|a, b| a.0.cmp(b.0));
    assert_eq!(found, [("Narrow", 6.0), ("Narrow", 6.0), ("Wide", 8.0)]);
    assert!(back.iter().all(|h| h.get("findings").is_none() && holes_near(&measured, h)), "{back:?}");
}

/// Whether the reply `r` of `inspect.holes` has a hole read from the faces where `hole` is stated.
fn holes_near(r: &Value, hole: &Value) -> bool {
    let near = |a: &Value, b: &Value| (0..3).all(|i| b[i].as_f64().is_some_and(|b| close(&a[i], b)));
    holes(r).iter().any(|h| near(&h["center"], &hole["center"]) && near(&h["axis"], &hole["axis"]))
}

/// A hole that is not one its sizes say all of, or that a later feature changed, is named with why
/// and never written as something else; the others of the design are written.
#[test]
fn holes_that_cannot_be_written_are_named() {
    let mut s = crate::session();
    plate(&mut s);
    let hole = |s: &mut Session, at: [f64; 2], name: &str, more: Value| {
        let mut p = json!({"position": [at[0], at[1], 10], "diameter": 5, "name": name});
        p.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap());
        run(s, "solid.hole", p);
    };
    hole(&mut s, [6.0, 8.0], "Kept", json!({}));
    hole(&mut s, [16.0, 8.0], "Tapped", json!({"thread": "M5", "diameter": null}));
    hole(&mut s, [28.0, 8.0], "Cleared", json!({"type": "countersink", "cs_diameter": 8, "head_clearance": 1}));
    hole(&mut s, [40.0, 8.0], "Far", json!({"far": {"type": "counterbore", "cb_diameter": 9, "cb_depth": 3}}));
    hole(&mut s, [6.0, 30.0], "Widened", json!({}));
    hole(&mut s, [20.0, 30.0], "Bored out", json!({}));
    hole(&mut s, [34.0, 30.0], "Plugged", json!({}));
    run(&mut s, "solid.offset_face", json!({"faces": [[8.5, 30, 5]], "distance": -1}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 30, -1], "diameter": 9, "height": 12, "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"base": [34, 30, 0], "diameter": 5, "height": 3, "operation": "join", "targets": ["Plate"]}));
    hole(&mut s, [52.0, 30.0], "Held back", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature": "Held back"}));
    let (reply, _, mut read) = written(&mut s, "named", json!({"ap242_edition": 4}));
    let not = reply["holes"]["not_written"].as_array().cloned().unwrap_or_default();
    for (name, why) in [
        ("Tapped", "a tapped hole (M5) is not supported yet"),
        ("Cleared", "a countersink with a head clearance is not supported yet"),
        ("Far", "a hole with a seat on its far side is not supported yet"),
        ("Widened", "a later feature removed or moved the hole"),
        ("Bored out", "a later feature removed the hole"),
        ("Plugged", "a later feature closed the hole"),
    ] {
        assert!(not.iter().any(|n| n.as_str().is_some_and(|n| n.starts_with(&format!("{name}: ")) && n.contains(why))), "{name}: {reply}");
    }
    assert_eq!((not.len(), reply["holes"]["written"].as_u64()), (6, Some(1)), "{reply}");
    let back = read_back(&mut read);
    assert_eq!(back.iter().map(|h| h["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Kept"]);
}

/// The copies of a hole start where the copy of its feature does: through the wall of a tube all
/// round, mirrored, and in a moved body; one that a later feature closes is named, not written.
#[test]
fn copied_holes_are_written_where_they_start() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 22, "base": [0, 0, -1], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 10], "direction": [-1, 0, 0], "diameter": 6, "depth": 8, "name": "Vent"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Vent"], "axis": "Z", "count": 4}));
    let (reply, _, mut read) = written(&mut s, "tube", json!({"ap242_edition": 4}));
    assert_eq!(reply["holes"], json!({"written": 4}), "{reply}");
    let back = read_back(&mut read);
    assert_eq!(back.len(), 4, "{back:?}");
    for hole in &back {
        // From the outside of the tube to its axis.
        let v = |k: &str, i: usize| hole[k][i].as_f64().unwrap();
        for i in 0..3 {
            let outside = if i == 2 { 10.0 } else { -20.0 * v("axis", i) };
            assert!((v("center", i) - outside).abs() < 1e-9, "{hole}");
        }
    }
    run(&mut s, "solid.cylinder", json!({"base": [0, 17, 10], "axis": "Y", "diameter": 6, "height": 2, "operation": "join", "targets": ["Plate"]}));
    let (reply, _, _) = written(&mut s, "tube-closed", json!({"ap242_edition": 4}));
    assert_eq!(reply["holes"]["written"], 3, "{reply}");
    let not = reply["holes"]["not_written"].as_array().cloned().unwrap_or_default();
    assert!(not.len() == 1 && not[0].as_str().is_some_and(|n| n.starts_with("Vent: 1 of its 4 holes: ")), "{reply}");

    // Mirrored on x = 30, then the whole plate moved.
    let mut s = crate::session();
    plate(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 20, 10], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": 4, "name": "Bored"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Bored"], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 5]}));
    let (reply, _, mut read) = written(&mut s, "mirrored", json!({"ap242_edition": 3}));
    assert_eq!(reply["holes"], json!({"written": 2}), "{reply}");
    let places: Vec<(Value, Value)> = read_back(&mut read).iter().map(|h| (h["center"].clone(), h["axis"].clone())).collect();
    let down = json!([0.0, 0.0, -1.0]);
    assert_eq!(places, [(json!([15.0, 20.0, 15.0]), down.clone()), (json!([45.0, 20.0, 15.0]), down)]);
}

/// A copy of a pattern with material inside that touches none of its walls is not a through hole:
/// it is named with the reason its feature's own hole would be, and the others are written. A body
/// of its own in it is no material of the plate.
#[test]
fn a_copy_with_material_inside_is_named_not_written() {
    let inside = "a later feature puts material inside the hole";
    // The holes are 6 mm wide at x = 15, 30 and 45, y = 20: a cube on the axis of the middle one,
    // one beside its axis, and one in the space of its counterbore, 10 mm wide and 4 deep.
    let bored = json!({"type": "counterbore", "cb_diameter": 10, "cb_depth": 4});
    for (corner, size, more, joined, why) in [
        ([29.0, 19.0, 4.0], 2.0, json!({}), true, Some(inside)),
        ([31.0, 19.5, 4.0], 1.0, json!({}), true, Some(inside)),
        ([31.0, 19.5, 4.0], 1.0, json!({"depth": 8}), true, Some(inside)),
        ([33.3, 19.5, 7.5], 1.0, bored, true, Some(inside)),
        ([31.0, 19.5, 9.5], 1.0, json!({}), true, Some("a later feature closes part of the hole's start")),
        ([31.0, 19.5, -0.5], 1.0, json!({}), true, Some("a later feature closes part of the hole's exit")),
        ([31.0, 19.5, 4.0], 1.0, json!({}), false, None),
        ([31.0, 19.5, 12.0], 1.0, json!({}), true, None),
    ] {
        let mut s = crate::session();
        plate(&mut s);
        let mut hole = json!({"position": [15, 20, 10], "diameter": 6, "name": "Row"});
        hole.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(&mut s, "solid.hole", hole);
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Row"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15}));
        let mut cube = json!({"corner": corner, "length": size, "width": size, "height": size});
        cube["operation"] = json!(if joined { "join" } else { "new" });
        run(&mut s, "solid.box", cube);
        let (reply, _, mut read) = written(&mut s, "inside", json!({"ap242_edition": 4}));
        let case = format!("{corner:?} {more}: {reply}");
        let back: Vec<Value> = read_back(&mut read).iter().map(|h| h["center"][0].clone()).collect();
        match why {
            Some(why) => {
                let named = format!("Row: 1 of its 3 holes: a copy of a pattern or mirror: {why}");
                assert_eq!(reply["holes"], json!({"written": 2, "not_written": [named]}), "{case}");
                assert_eq!(back, [json!(15.0), json!(45.0)], "{case}");
            }
            None => assert_eq!((&reply["holes"], back.len()), (&json!({"written": 3}), 3), "{case}"),
        }
    }
}

/// Tapped holes alike in all but how far they are threaded are different holes in a hole table.
/// The thread starts below a counterbore, so the depth it covers is the feature's `thread_depth`.
#[test]
fn tapped_holes_threaded_to_different_depths_are_grouped_apart() {
    let mut s = crate::session();
    plate(&mut s);
    for hole in [
        json!({"position": [10, 10, 10], "thread": "M6", "thread_depth": 4}),
        json!({"position": [25, 10, 10], "thread": "M6", "thread_depth": 7}),
        // Drilled from the other face: the same specification as the first.
        json!({"position": [40, 10, 0], "direction": [0, 0, 1], "thread": "M6", "thread_depth": 4}),
        json!({"position": [25, 30, 10], "thread": "M6", "thread_depth": 4, "type": "counterbore", "cb_diameter": 11, "cb_depth": 3}),
    ] {
        run(&mut s, "solid.hole", hole);
    }
    let r = run(&mut s, "inspect.holes", json!({}));
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    assert_eq!(groups.len(), 3, "{r}");
    let plain = |depth: f64| groups.iter().find(|g| g.get("counterbore").is_none() && close(&g["thread_depth"], depth));
    assert!(plain(4.0).is_some_and(|g| g["quantity"] == 2), "{r}");
    assert!(plain(7.0).is_some_and(|g| g["quantity"] == 1), "{r}");
    for (x, y, depth) in [(10.0, 10.0, 4.0), (25.0, 10.0, 7.0), (40.0, 10.0, 4.0), (25.0, 30.0, 4.0)] {
        let h = at(&r, x, y);
        assert!(close(&h["thread_depth"], depth) && close(&h["depth"], 10.0), "{h}");
    }
}

/// The thread depth reported is what the hole is threaded to: a `thread_depth` past the material
/// covers the whole wall, as no `thread_depth` does, so the two are one specification.
#[test]
fn a_thread_depth_past_the_wall_is_reported_as_the_wall() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "thread": "M6"}));
    run(&mut s, "solid.hole", json!({"position": [25, 20, 10], "thread": "M6", "thread_depth": 20}));
    run(&mut s, "solid.hole", json!({"position": [40, 20, 10], "thread": "M6", "thread_depth": 4, "modeled": true}));
    run(&mut s, "solid.hole", json!({"position": [50, 20, 10], "diameter": 6}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let r = run(&mut s, "inspect.holes", json!({}));
    for (x, depth) in [(10.0, 10.0), (25.0, 10.0), (40.0, 4.0), (-10.0, 10.0), (-25.0, 10.0), (-40.0, 4.0)] {
        let h = at(&r, x, 20.0);
        assert!(close(&h["thread_depth"], depth), "{h}");
    }
    assert!(at(&r, 50.0, 20.0).get("thread_depth").is_none(), "{r}");
    let right: Vec<usize> =
        (0..holes(&r).len()).filter(|&i| close(&r["holes"][i]["thread_depth"], 10.0) && r["holes"][i]["thread"]["hand"] == "right").collect();
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    assert!(groups.iter().any(|g| g["holes"] == json!(right) && g["quantity"] == 2), "{r}");
}

/// A thread's record stays as it was when a later cut takes some of its wall away: the depth
/// reported is what is left, whether the cut opens the hole's mouth or a groove inside it.
#[test]
fn a_thread_depth_leaves_out_wall_a_later_cut_removed() {
    let mut s = crate::session();
    plate(&mut s);
    for x in [15, 45] {
        run(&mut s, "solid.hole", json!({"position": [x, 20, 10], "thread": "M6"}));
    }
    for (x, z, height) in [(15, 7, 3), (45, 4, 2)] {
        run(&mut s, "solid.cylinder", json!({"diameter": 11, "height": height, "base": [x, 20, z], "operation": "cut", "targets": ["Plate"]}));
    }
    let r = run(&mut s, "inspect.holes", json!({}));
    for (x, depth) in [(15.0, 7.0), (45.0, 8.0)] {
        let h = at(&r, x, 20.0);
        assert!(close(&h["depth"], 10.0) && close(&h["thread_depth"], depth), "{h}");
    }
}
