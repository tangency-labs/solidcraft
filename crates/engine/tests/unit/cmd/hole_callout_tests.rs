//! Hole callouts follow the model's Hole features (#7605). The parts are made with SolidCraft's
//! own commands and checked against hand-worked values: a 100 x 60 x 40 bearing block with a
//! 50 x 40 x 5 pocket, a Ø35 bore through from the pocket floor and Ø6.6 counterbored holes; a
//! flange with 6 Ø9 holes at sketch points; an M8 tapped blind hole; plates moved, edited, in
//! sheet metal and in a part placed twice.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::PointClass;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn id_of(s: &Session, feature: &str) -> u64 {
    s.doc.find_feature(feature).map(|f| f.id).unwrap_or_else(|| panic!("no feature {feature}"))
}

/// The callout of the hole `feature` drills (at `point`), with `extra` parameters.
fn callout_with(s: &mut Session, feature: &str, point: Option<&str>, extra: Value) -> Value {
    let mut p = json!({"feature": id_of(s, feature)});
    if let Some(point) = point {
        p["point"] = json!(point);
    }
    if let (Some(m), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    run(s, "drawing.hole_callout", p)
}

fn callout(s: &mut Session, feature: &str) -> Value {
    callout_with(s, feature, None, json!({}))
}

fn lines(v: &Value) -> Vec<String> {
    v["lines"].as_array().map(|a| a.iter().filter_map(|l| l.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn near(v: &Value, expected: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - expected).abs() < 1e-9)
}

fn solid_at(s: &Session, x: f64, y: f64, z: f64) -> bool {
    s.model.state().bodies.iter().any(|b| matches!(b.body.classify_point(Vec3::new(x, y, z)), Ok(PointClass::Inside)))
}

/// The bearing block: 100 x 60 x 40 with a 50 x 40 x 5 pocket in its top (floor at z = 35).
fn bearing_block(s: &mut Session) {
    run(s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "name": "Block"}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "PocketSketch"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [25, 10], "p1": [75, 50]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 5, "direction": "negative", "operation": "cut", "name": "Pocket"}));
}

#[test]
fn through_all_never_reads_as_blind_and_blind_never_as_through() {
    let mut s = crate::session();
    bearing_block(&mut s);
    // Through all from the pocket floor: 35 mm of material, but no depth.
    run(&mut s, "solid.hole", json!({"position": [50, 30, 35], "diameter": 35, "name": "Bore"}));
    // Blind in the top face, 12 deep.
    run(&mut s, "solid.hole", json!({"position": [90, 30, 40], "diameter": 8, "depth": 12, "name": "Blind"}));
    // A depth past the material (50 in 40): the bore keeps no floor, so it is through.
    run(&mut s, "solid.hole", json!({"position": [10, 50, 40], "diameter": 5, "depth": 50, "name": "PastTheBottom"}));
    let bore = callout(&mut s, "Bore");
    assert_eq!(bore["status"], "resolved", "{bore}");
    assert_eq!(bore["callout"]["extent"], json!({"type": "through"}), "{bore}");
    assert_eq!(lines(&bore), ["⌀35.00 THRU"]);
    let blind = callout(&mut s, "Blind");
    assert_eq!(blind["callout"]["extent"]["type"], "blind", "{blind}");
    assert!(near(&blind["callout"]["extent"]["depth"], 12.0), "{blind}");
    assert_eq!(lines(&blind), ["⌀8.00 ↧ 12.00"]);
    let past = callout(&mut s, "PastTheBottom");
    assert_eq!(past["callout"]["extent"], json!({"type": "through"}), "{past}");
    assert_eq!(lines(&past), ["⌀5.00 THRU"]);
    // A drilled hole's floor is its drill point: blind to the shoulder, 15 deep.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [90, 10, 40], "diameter": 6, "depth": 15, "type": "drilled", "tip_angle": "118 deg", "name": "Drilled"}),
    );
    let drilled = callout(&mut s, "Drilled");
    assert_eq!(drilled["callout"]["form"]["type"], "drilled", "{drilled}");
    assert!(near(&drilled["callout"]["extent"]["depth"], 15.0), "{drilled}");
    assert_eq!(lines(&drilled), ["⌀6.00 ↧ 15.00"]);
    // An 8 mm plate's Ø6.6 through hole reads as through, not as 8 deep.
    let mut plate = crate::session();
    run(&mut plate, "solid.box", json!({"length": 60, "width": 30, "height": 8, "name": "Bracket"}));
    run(&mut plate, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6.6, "name": "H"}));
    assert_eq!(lines(&callout(&mut plate, "H")), ["⌀6.60 THRU"]);
}

#[test]
fn a_hole_on_a_pocket_floor_takes_its_depth_from_the_floor() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [50, 30, 35], "diameter": 35, "name": "Bore"}));
    run(&mut s, "solid.hole", json!({"position": [35, 20, 35], "diameter": 10, "depth": 10, "name": "OnFloor"}));
    let pocket = id_of(&s, "Pocket");
    for name in ["Bore", "OnFloor"] {
        let c = callout(&mut s, name);
        assert!(near(&c["callout"]["start"][2], 35.0), "{name} starts on the pocket floor: {c}");
        let face = c["callout"]["start_face"].as_str().unwrap_or_default().to_string();
        assert!(face.starts_with(&format!("F{pocket}:")), "{name} starts on a face of the pocket: {face}");
    }
    // 10 deep from the floor (z 35 → 25), not from the block's top (z 40 → 30).
    let c = callout(&mut s, "OnFloor");
    assert!(near(&c["callout"]["extent"]["depth"], 10.0), "{c}");
    assert_eq!(lines(&c), ["⌀10.00 ↧ 10.00"]);
    assert!(!solid_at(&s, 35.0, 20.0, 25.5) && solid_at(&s, 35.0, 20.0, 24.5), "the model's floor is at z = 25");
    // The Ø35 bore: through from the floor, never `x 35 deep`.
    assert_eq!(lines(&callout(&mut s, "Bore")), ["⌀35.00 THRU"]);
    // Drilled from a sketch on the block's top plane (z = 40) over the pocket: the hole starts on
    // the floor below the point, and its 10 mm go from there (z 35 → 25), not from the sketch.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [65, 40], "id": "q"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Top", "points": ["q"], "diameter": 10, "depth": 10, "name": "FromTop"}));
    let c = callout_with(&mut s, "FromTop", Some("q"), json!({}));
    assert!(near(&c["callout"]["start"][2], 35.0), "{c}");
    let face = c["callout"]["start_face"].as_str().unwrap_or_default().to_string();
    assert!(face.starts_with(&format!("F{pocket}:")), "{face}");
    assert!(near(&c["callout"]["extent"]["depth"], 10.0), "{c}");
    assert_eq!(lines(&c), ["⌀10.00 ↧ 10.00"]);
    assert!(!solid_at(&s, 65.0, 40.0, 25.5) && solid_at(&s, 65.0, 40.0, 24.5), "the model's floor is at z = 25");
    // To Object: from the top (z = 40) to a point on the pocket floor (z = 35), 5 deep.
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "diameter": 6, "to": [35, 20, 35], "name": "ToFloor"}));
    let c = callout(&mut s, "ToFloor");
    assert!(near(&c["callout"]["extent"]["depth"], 5.0), "{c}");
    assert_eq!(lines(&c), ["⌀6.00 ↧ 5.00"]);
}

#[test]
fn counterbore_and_countersink_callouts_keep_their_hole() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 30, 40], "diameter": 6.6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 6.8, "name": "CB"}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [90, 30, 40], "diameter": 6.6, "depth": 15, "type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg", "name": "CS"}),
    );
    let cb = callout(&mut s, "CB");
    assert!(near(&cb["callout"]["diameter"], 6.6), "{cb}");
    assert_eq!(cb["callout"]["extent"], json!({"type": "through"}), "{cb}");
    assert_eq!(cb["callout"]["form"]["type"], "counterbore", "{cb}");
    assert!(near(&cb["callout"]["form"]["diameter"], 11.0) && near(&cb["callout"]["form"]["depth"], 6.8), "{cb}");
    assert_eq!(lines(&cb), ["⌀6.60 THRU", "⌴ ⌀11.00 ↧ 6.80"]);
    let cs = callout(&mut s, "CS");
    assert!(near(&cs["callout"]["diameter"], 6.6), "{cs}");
    assert!(near(&cs["callout"]["extent"]["depth"], 15.0), "{cs}");
    assert_eq!(lines(&cs), ["⌀6.60 ↧ 15.00", "⌵ ⌀12.00 × 90°"]);
    // Words in the drawing's content language, numbers in its unit.
    assert_eq!(lines(&callout_with(&mut s, "CB", None, json!({"language": "de-DE"}))), ["⌀6.60 DURCH", "⌴ ⌀11.00 ↧ 6.80"]);
    assert_eq!(lines(&callout_with(&mut s, "CB", None, json!({"units": "in", "decimals": 2}))), ["⌀0.2598 THRU", "⌴ ⌀0.4331 ↧ 0.2677"]);
}

fn bore_measurements() -> Value {
    json!({"measurements": {
        "pilot_diameter": {"decimals": 1, "tolerance": {"plus": 0.05, "minus": 0.05}},
        "counterbore_diameter": {"decimals": 3, "tolerance": {"plus": 0.025, "minus": 0.015}},
        "counterbore_depth": {"decimals": 0, "tolerance": {"plus": 0.1, "minus": 0}}
    }})
}

#[test]
fn callout_measurements_follow_the_hole_and_undo_without_changing_its_values() {
    let mut s = crate::session();
    counterbore_block(&mut s);
    let plain = callout(&mut s, "MB");
    let read = |s: &mut Session| callout_with(s, "MB", None, bore_measurements());
    let first = read(&mut s);
    assert_eq!(lines(&first), ["⌀8.5 ±0.05 ↧ 20.00", "⌴ ⌀16.000 +0.025/−0.015 ↧ 4 +0.1/0"]);
    assert_eq!(first["callout"], plain["callout"]);
    assert!(first.get("measurement_warnings").is_none());
    assert_eq!(callout(&mut s, "MB"), plain);
    run(&mut s, "timeline.edit", json!({"feature": "MB", "set": {"diameter": 9, "hole.cb_diameter": 17.25, "hole.cb_depth": 5}}));
    let changed = read(&mut s);
    assert_eq!(lines(&changed), ["⌀9.0 ±0.05 ↧ 20.00", "⌴ ⌀17.250 +0.025/−0.015 ↧ 5 +0.1/0"]);
    assert_eq!(changed["callout"], callout(&mut s, "MB")["callout"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(read(&mut s), first);
}

#[test]
fn callout_measurements_do_not_move_to_the_countersink_or_drill_depth() {
    let mut s = crate::session();
    counterbore_block(&mut s);
    let read = |s: &mut Session| callout_with(s, "MB", None, bore_measurements());
    let first = read(&mut s);
    // The same feature id, and two lines with two numbers each just as before.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "MB", "command": "solid.hole", "params": {
            "position": [15, 15, 30], "diameter": 8.5, "depth": 20, "type": "countersink", "cs_diameter": 16, "cs_angle": "90 deg"
        }}),
    );
    let sunk = read(&mut s);
    assert_eq!(sunk["hole"], first["hole"]);
    assert_eq!(lines(&sunk), ["⌀8.5 ±0.05 ↧ 20.00", "⌵ ⌀16.00 × 90°"]);
    let warnings = sunk["measurement_warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].as_str().unwrap().contains("counterbore_diameter"));
    assert!(warnings[1].as_str().unwrap().contains("counterbore_depth"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(read(&mut s), first);
    run(&mut s, "timeline.suppress", json!({"feature": "MB", "suppressed": true}));
    let suppressed = read(&mut s);
    assert_eq!(suppressed["status"], "suppressed");
    assert_eq!(suppressed["measurement_warnings"].as_array().unwrap().len(), 3);
    assert!(suppressed.get("text").is_none());
}

#[test]
fn callout_measurements_leave_the_thread_and_count_alone() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 30}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 30], "thread": "M8", "thread_class": "6H", "hand": "left", "depth": 20, "name": "T"}));
    let setting = json!({"measurements": {"pilot_diameter": {"decimals": 1, "tolerance": {"fit": "H7"}}}});
    let tapped = callout_with(&mut s, "T", None, setting.clone());
    assert_eq!(lines(&tapped), ["M8-6H-LH ↧ 20.00"]);
    assert!(tapped["measurement_warnings"][0].as_str().unwrap().contains("pilot_diameter"));
    run(&mut s, "timeline.edit", json!({"feature": "T", "set": {"thread_depth": 10}}));
    let short = callout_with(&mut s, "T", None, setting.clone());
    assert_eq!(lines(&short), ["M8-6H-LH ↧ 10.00", "⌀6.8 H7 ↧ 20.00"]);
    assert!(short.get("measurement_warnings").is_none());

    let mut s = crate::session();
    let ids = flange_with_points(&mut s);
    let mut after = setting;
    after["count"] = json!("after");
    let six = callout_with(&mut s, "Holes", Some(&ids[0]), after);
    assert_eq!(six["callout"]["count"], 6);
    assert_eq!(lines(&six), ["⌀9.0 H7 THRU (x6)"]);
}

#[test]
fn callout_measurements_take_the_mark_and_unit_and_warn_about_rounding() {
    let mut s = crate::session();
    counterbore_block(&mut s);
    run(&mut s, "drawing.create", json!({"language": "de", "units": "mm"}));
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    let comma = callout_with(&mut s, "MB", None, bore_measurements());
    assert_eq!(lines(&comma), ["⌀8,5 ±0,05 ↧ 20,00", "⌴ ⌀16,000 +0,025/−0,015 ↧ 4 +0,1/0"]);
    let inch = callout_with(
        &mut s,
        "MB",
        None,
        json!({"units": "in", "measurements": {
            "counterbore_depth": {"decimals": 1, "tolerance": {"plus": 0.001, "minus": 0.001}}
        }}),
    );
    assert!(lines(&inch)[1].ends_with("↧ 0,1575 ±0,0010"), "{inch}");
    let rounded = callout_with(
        &mut s,
        "MB",
        None,
        json!({"measurements": {
            "pilot_diameter": {"decimals": 0, "tolerance": {"plus": 0.01, "minus": 0.01}}
        }}),
    );
    assert!(rounded["measurement_warnings"][0].as_str().unwrap().contains("pilot_diameter"));
    assert!(near(&rounded["callout"]["diameter"], 8.5));
}

#[test]
fn callout_measurements_reject_unknown_lengths_invalid_tolerances_and_nominal_overrides() {
    let mut s = crate::session();
    counterbore_block(&mut s);
    let feature = id_of(&s, "MB");
    for settings in [
        json!({"bore": {"decimals": 2}}),
        json!({"pilot_diameter": {"nominal": 42}}),
        json!({"counterbore_depth": {"decimals": 7}}),
        json!({"counterbore_depth": {"tolerance": {"plus": 1}}}),
        json!({"counterbore_diameter": {"tolerance": {"upper": 20, "lower": 18}}}),
        json!({"counterbore_diameter": {"tolerance": {"plus": -1, "minus": 0}}}),
        json!({"pilot_diameter": {"tolerance": {"fit": "not a fit"}}}),
        json!({"pilot_diameter": {"tolerance": {"plus": 0.0000001, "minus": 0.0000001}}}),
    ] {
        let reply = s.execute("drawing.hole_callout", &json!({"feature": feature, "measurements": settings}));
        assert!(reply.is_err(), "{settings} gave {reply:?}");
    }
}

/// The flange's 6 points, 60° apart on a Ø95 circle from (47.5, 0): 47.5 · √3/2 = 41.13620667976083.
const POINTS: [(f64, f64); 6] =
    [(47.5, 0.0), (23.75, 41.13620667976083), (-23.75, 41.13620667976083), (-47.5, 0.0), (-23.75, -41.13620667976083), (23.75, -41.13620667976083)];

/// A flange plate 120 x 120 x 15 with 6 points on a Ø95 circle (sketch `Pts` on its top face).
fn flange_with_points(s: &mut Session) -> Vec<String> {
    run(s, "solid.box", json!({"corner": [-60, -60, 0], "length": 120, "width": 120, "height": 15, "name": "Flange"}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    let ids: Vec<String> = (0..6).map(|i| format!("p{i}")).collect();
    for (id, (x, y)) in ids.iter().zip(POINTS) {
        run(s, "sketch.point", json!({"point": [x, y], "id": id}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.hole", json!({"sketch": "Pts", "points": ids, "diameter": 9, "name": "Holes"}));
    ids
}

/// The count can go after the callout's first line, `(xN)`, instead of before it (`N× `), and with
/// decimals 0 the lengths show no zeros: the flange's six Ø9 through holes read `Ø9 THRU (x6)`. One
/// hole alone shows no count either way, and an unknown place is refused.
#[test]
fn a_callouts_count_can_go_after_its_first_line() {
    let mut s = crate::session();
    let ids = flange_with_points(&mut s);
    let at = |s: &mut Session, extra: Value| lines(&callout_with(s, "Holes", Some(&ids[0]), extra));
    assert_eq!(at(&mut s, json!({"count": "after", "decimals": 0})), ["⌀9 THRU (x6)"]);
    assert_eq!(at(&mut s, json!({"count": "before", "decimals": 0})), ["6× ⌀9 THRU"]);
    assert_eq!(at(&mut s, json!({"decimals": 0})), ["6× ⌀9 THRU"]);
    let mut one = crate::session();
    run(&mut one, "solid.box", json!({"length": 60, "width": 30, "height": 8}));
    run(&mut one, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6, "name": "H"}));
    assert_eq!(lines(&callout_with(&mut one, "H", None, json!({"count": "after", "decimals": 0}))), ["⌀6 THRU"]);
    let id = id_of(&s, "Holes");
    let err = s.execute("drawing.hole_callout", &json!({"feature": id, "count": "middle"})).unwrap_err().to_string();
    assert!(err.contains("unknown variant"), "{err}");
}

#[test]
fn holes_at_sketch_points_count_and_a_deleted_point_is_lost() {
    let mut s = crate::session();
    let ids = flange_with_points(&mut s);
    for (id, (x, y)) in ids.iter().zip(POINTS) {
        let c = callout_with(&mut s, "Holes", Some(id), json!({}));
        assert_eq!(c["status"], "resolved", "{c}");
        assert_eq!(c["callout"]["count"], 6, "{c}");
        assert_eq!(lines(&c), ["6× ⌀9.00 THRU"]);
        // Each callout is its own hole, at its own point.
        assert!(near(&c["callout"]["start"][0], x) && near(&c["callout"]["start"][1], y), "{id}: {c}");
    }
    // A point the feature doesn't drill is lost, keeping its ids.
    let other = callout_with(&mut s, "Holes", Some("nowhere"), json!({}));
    assert_eq!(other["status"], "lost", "{other}");
    assert_eq!(other["hole"]["point"], "nowhere");
    // Delete p3: its callout is lost and never moves to a neighbour; the others keep their places.
    run(&mut s, "sketch.edit", json!({"sketch": "Pts"}));
    run(&mut s, "sketch.delete", json!({"entities": ["p3"]}));
    run(&mut s, "sketch.finish", json!({}));
    let lost = callout_with(&mut s, "Holes", Some("p3"), json!({}));
    assert_eq!(lost["status"], "lost", "{lost}");
    assert_eq!(lost["hole"], json!({"feature": id_of(&s, "Holes"), "point": "p3"}));
    assert!(lost.get("callout").is_none(), "{lost}");
    // The feature drills the points that are left (#8087): the others resolve to five holes, each at its
    // own point, p4 after the gap too.
    for (id, i) in [("p2", 2), ("p4", 4)] {
        let c = callout_with(&mut s, "Holes", Some(id), json!({}));
        assert_eq!(c["status"], "resolved", "{c}");
        assert_eq!(lines(&c), ["5× ⌀9.00 THRU"]);
        let (x, y) = POINTS[i];
        assert!(near(&c["callout"]["start"][0], x) && near(&c["callout"]["start"][1], y), "{id}: {c}");
    }
    // Undo brings p3's hole back, at p3.
    run(&mut s, "edit.undo", json!({}));
    let back = callout_with(&mut s, "Holes", Some("p3"), json!({}));
    assert_eq!(back["status"], "resolved", "{back}");
    assert!(near(&back["callout"]["start"][0], -47.5), "{back}");
}

/// A sketch point that cuts nothing is no hole: off the part (the feature warns that 1 of 4 holes
/// removes no material), or over a hole an earlier feature drilled the same way.
#[test]
fn a_callout_counts_only_the_points_that_cut_material() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [45, 15, 8], "diameter": 6, "name": "First"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    for (id, x) in [("a", 10.0), ("b", 25.0), ("drilled", 45.0), ("off", 100.0)] {
        run(&mut s, "sketch.point", json!({"point": [x, 15], "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["a", "b", "drilled", "off"], "diameter": 6, "name": "H"}));
    assert_eq!(made["warning"], "1 of 4 holes remove no material", "{made}");
    for id in ["a", "b"] {
        let c = callout_with(&mut s, "H", Some(id), json!({}));
        assert_eq!(c["callout"]["count"], 2, "{id}: {c}");
        assert_eq!(lines(&c), ["2× ⌀6.00 THRU"]);
    }
    for id in ["drilled", "off"] {
        let c = callout_with(&mut s, "H", Some(id), json!({}));
        assert_eq!(c["status"], "failed", "{id}: {c}");
    }
}

/// A counterbore or countersink over a hole already drilled cuts only its recess: still a hole.
#[test]
fn a_callout_counts_a_recess_cut_over_a_drilled_hole() {
    for recess in [json!({"type": "counterbore", "cb_diameter": 10, "cb_depth": 3}), json!({"type": "countersink", "cs_diameter": 10})] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [45, 15, 8], "diameter": 6, "name": "Pilot"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
        run(&mut s, "sketch.point", json!({"point": [15, 15], "id": "new"}));
        run(&mut s, "sketch.point", json!({"point": [45, 15], "id": "drilled"}));
        run(&mut s, "sketch.finish", json!({}));
        let mut hole = json!({"sketch": "Pts", "points": ["new", "drilled"], "diameter": 6, "name": "H"});
        if let (Some(hole), Some(recess)) = (hole.as_object_mut(), recess.as_object()) {
            hole.extend(recess.clone());
        }
        run(&mut s, "solid.hole", hole);
        let c = callout_with(&mut s, "H", Some("new"), json!({}));
        assert_eq!(c["callout"]["count"], 2, "{recess}: {c}");
    }
}

/// #24862: a Coincident merges `c1.center` into `l1.end`, and both ids name the one point. A Hole
/// at `q`, `c1.center` and `l1.end` drills two holes, so each callout counts two, and both ids of
/// the merged point find its hole at (10, 0).
#[test]
fn both_ids_of_a_merged_sketch_point_find_its_one_hole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 5}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [-10, 0], "id": "q"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": true, "connect": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 2, "construction": true, "connect": false}));
    let merged = run(&mut s, "sketch.constraint.coincident", json!({"a": "c1.center", "b": "l1.end"}));
    assert_eq!(merged["point"], "l1.end", "{merged}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["q", "c1.center", "l1.end"], "diameter": 3, "name": "Holes"}));
    for (id, x) in [("q", -10.0), ("c1.center", 10.0), ("l1.end", 10.0)] {
        let c = callout_with(&mut s, "Holes", Some(id), json!({}));
        assert_eq!(c["status"], "resolved", "{id}: {c}");
        assert_eq!(c["callout"]["count"], 2, "{id}: {c}");
        assert!(near(&c["callout"]["start"][0], x) && near(&c["callout"]["start"][1], 0.0), "{id}: {c}");
    }
    assert!(!solid_at(&s, 10.0, 0.0, 2.5) && !solid_at(&s, -10.0, 0.0, 2.5) && solid_at(&s, 0.0, 0.0, 2.5));
}

#[test]
fn suppress_undo_and_parameter_edits_change_the_callout() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "8 mm"}));
    run(&mut s, "parameters.add", json!({"name": "deep", "expression": "12 mm"}));
    run(&mut s, "parameters.add", json!({"name": "cbd", "expression": "4 mm"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [90, 30, 40], "diameter": "d", "depth": "deep", "type": "counterbore", "cb_diameter": 14, "cb_depth": "cbd", "name": "H"}),
    );
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀8.00 ↧ 12.00", "⌴ ⌀14.00 ↧ 4.00"]);
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "10 mm"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀10.00 ↧ 12.00", "⌴ ⌀14.00 ↧ 4.00"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀8.00 ↧ 12.00", "⌴ ⌀14.00 ↧ 4.00"]);
    // Deeper than the block: through.
    run(&mut s, "parameters.change", json!({"name": "deep", "expression": "45 mm"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀8.00 THRU", "⌴ ⌀14.00 ↧ 4.00"]);
    run(&mut s, "edit.undo", json!({}));
    // Suppressed, and back.
    run(&mut s, "timeline.suppress", json!({"feature": "H", "suppressed": true}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "suppressed", "{c}");
    assert!(c.get("text").is_none(), "{c}");
    run(&mut s, "timeline.suppress", json!({"feature": "H", "suppressed": false}));
    assert_eq!(callout(&mut s, "H")["status"], "resolved");
    // A counterbore deeper than the hole: the feature fails, and so does its callout.
    run(&mut s, "parameters.change", json!({"name": "cbd", "expression": "13 mm"}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("counterbore")), "{c}");
    run(&mut s, "edit.undo", json!({}));
    // Deleted: lost, keeping its id; undone: resolved again.
    let id = id_of(&s, "H");
    run(&mut s, "timeline.delete", json!({"feature": "H"}));
    let gone = run(&mut s, "drawing.hole_callout", json!({"feature": id}));
    assert_eq!(gone["status"], "lost", "{gone}");
    assert_eq!(gone["hole"], json!({"feature": id}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀8.00 ↧ 12.00", "⌴ ⌀14.00 ↧ 4.00"]);
    // A later pocket, 15 deep around it, cuts the whole hole away (12 deep from z = 40): failed, saying so.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Over"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [80, 20], "p1": [100, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 15, "direction": "negative", "operation": "cut", "name": "Over"}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("later feature")), "{c}");
}

#[test]
fn a_single_hole_at_a_sketch_point_needs_no_point_and_is_lost_with_it() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": [15, 15], "id": "c"}));
    run(&mut s, "sketch.point", json!({"point": [45, 15], "id": "d"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "S", "points": ["c"], "single": true, "diameter": 6, "depth": 4, "name": "One"}));
    // No point, or its own point: the same hole, at c.
    for point in [None, Some("c")] {
        let c = callout_with(&mut s, "One", point, json!({}));
        assert_eq!(c["status"], "resolved", "{c}");
        assert!(near(&c["callout"]["start"][0], 15.0) && near(&c["callout"]["start"][1], 15.0), "{c}");
        assert_eq!(c["callout"]["count"], 1, "{c}");
        assert_eq!(lines(&c), ["⌀6.00 ↧ 4.00"]);
    }
    // Another point of the sketch: the hole isn't drilled there.
    assert_eq!(callout_with(&mut s, "One", Some("d"), json!({}))["status"], "lost");
    // A hand-edited Single hole listing a second point drills only at its first; the second
    // point's callout is lost, never moved to the hole at c.
    let one = id_of(&s, "One");
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(one)
        && let solidcraft_doc::FeatureKind::Hole { points: Some(sp), .. } = &mut f.kind
    {
        sp.ids.push("d".into());
    }
    s.refresh();
    let d = callout_with(&mut s, "One", Some("d"), json!({}));
    assert_eq!(d["status"], "lost", "{d}");
    assert!(d["reason"].as_str().is_some_and(|r| r.contains("only at point `c`")), "{d}");
    // Deleting c loses the callout, with or without its point.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.delete", json!({"entities": ["c"]}));
    run(&mut s, "sketch.finish", json!({}));
    for point in [None, Some("c")] {
        let c = callout_with(&mut s, "One", point, json!({}));
        assert_eq!(c["status"], "lost", "{c}");
    }
}

#[test]
fn a_tapped_hole_shows_its_thread_not_the_tap_drill() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [90, 30, 40], "thread": "M8", "depth": 12, "name": "Tapped"}));
    let c = callout(&mut s, "Tapped");
    // The tap drill: major − pitch = 8 − 1.25.
    assert!(near(&c["callout"]["diameter"], 6.80), "{c}");
    assert_eq!(c["callout"]["thread"], "M8", "{c}");
    assert_eq!(lines(&c), ["M8 ↧ 12.00"]);
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "thread": "M6", "name": "TappedThrough"}));
    assert_eq!(lines(&callout(&mut s, "TappedThrough")), ["M6 THRU"]);
}

#[test]
fn hostile_callout_input_is_refused_without_a_panic() {
    let mut s = crate::session();
    let ids = flange_with_points(&mut s);
    let holes = id_of(&s, "Holes");
    run(&mut s, "solid.hole", json!({"position": [0, 0, 15], "diameter": 20, "name": "Centre"}));
    let refused = |s: &mut Session, p: Value| {
        let r = s.execute("drawing.hole_callout", &p);
        assert!(r.is_err(), "{p} gave {r:?}");
        r.err().map(|e| e.to_string()).unwrap_or_default()
    };
    let component = run(&mut s, "component.create", json!({"name": "Bought"}))["component"].as_u64().unwrap_or_default();
    let occurrence = std::sync::Arc::make_mut(&mut s.doc).add_occurrence(component, 0, solidcraft_doc::IDENTITY).unwrap_or_default();
    // Notes, rigid groups and configuration rows take their ids from the design's shared counter too.
    let note = run(&mut s, "note.add", json!({"anchor": [0, 0, 0], "text": "Deburr"}))["note"].as_u64().unwrap_or_default();
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let (group, row) = (doc.allocate_id().unwrap_or_default(), doc.allocate_id().unwrap_or_default());
    doc.assembly.rigid_groups.push(solidcraft_doc::joints::RigidGroup { id: group, name: "Kit".into(), component, members: vec![occurrence] });
    doc.configs.rows.push(std::sync::Arc::new(solidcraft_doc::config::ConfigRow { id: row, name: "Short".into(), cells: Vec::new() }));
    // Ids: unknown, malformed, of another kind of feature or of an item that is no feature; each
    // refused for its own reason.
    for (p, why) in [
        (json!({"feature": 999_999}), "feature"),
        (json!({"feature": u64::MAX}), "feature"),
        (json!({"feature": 0}), "feature"),
        (json!({"feature": -3}), "feature"),
        (json!({"feature": 2.5}), "feature"),
        (json!({"feature": "Holes"}), "feature"),
        (json!({}), "feature"),
        (json!({"feature": component}), "is a component"),
        (json!({"feature": occurrence}), "is an occurrence"),
        (json!({"feature": note}), "is a note"),
        (json!({"feature": group}), "is a rigid group"),
        (json!({"feature": row}), "is a configuration row"),
        (json!({"feature": holes, "point": 7}), "point"),
        (json!({"feature": holes, "point": ""}), "point"),
        (json!({"feature": holes, "point": "p\u{0}1"}), "point"),
        (json!({"feature": holes, "point": "p".repeat(10_000)}), "point"),
        (json!({"feature": id_of(&s, "Centre"), "point": "p1"}), "position"),
        (json!({"feature": holes, "point": ids[0], "decimals": 7}), "decimals"),
        (json!({"feature": holes, "point": ids[0], "decimals": 1e300}), "decimals"),
        (json!({"feature": holes, "point": ids[0], "units": "furlong"}), "unit"),
        (json!({"feature": holes, "point": ids[0], "units": "x".repeat(10_000)}), "unit"),
        (json!({"feature": holes, "point": ids[0], "language": "-"}), "language"),
        // A misspelt key is refused, not ignored.
        (json!({"feature": holes, "point": ids[0], "decimal": 3}), "decimal"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
        assert!(e.len() < 400, "{p}: the message echoes no long input: {e}");
    }
    // A hole at sketch points needs its point.
    assert!(refused(&mut s, json!({"feature": holes})).contains("point"));
    let flange = id_of(&s, "Flange");
    assert!(refused(&mut s, json!({"feature": flange})).contains("not supported yet"));
    // Values that aren't finite.
    let centre = id_of(&s, "Centre");
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(centre)
        && let solidcraft_doc::FeatureKind::Hole { diameter, .. } = &mut f.kind
    {
        *diameter = "1e999 mm".into();
    }
    s.refresh();
    // The model can't evaluate it, so the callout reads failed before its own range checks
    // (which stay as a guard).
    let c = run(&mut s, "drawing.hole_callout", json!({"feature": centre}));
    assert_eq!(c["status"], "failed", "{c}");
    // Too many points.
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(holes)
        && let solidcraft_doc::FeatureKind::Hole { points: Some(sp), .. } = &mut f.kind
    {
        sp.ids = (0..10_001).map(|i| format!("p{i}")).collect();
    }
    s.refresh();
    assert!(refused(&mut s, json!({"feature": holes, "point": "p1"})).contains("10000"));
}

/// A through hole's word with no catalogs installed, as on the command line (#22084): German keeps
/// DURCH, as before the word was a drawing message, a drawing's language reaches it, and every other
/// language writes the English. The app's catalogs give the rest their own word. The languages here have
/// no catalog in the engine's tests either, so a test beside this one that installs those changes nothing.
#[test]
fn a_through_holes_word_with_no_catalogs_keeps_durch_and_the_english() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "diameter": 6.6, "name": "H"}));
    for (language, word) in [("de-AT", "DURCH"), ("it", "THRU"), ("ja", "THRU"), ("en-GB", "THRU")] {
        let shown = lines(&callout_with(&mut s, "H", None, json!({"language": language})));
        assert_eq!(shown, [format!("⌀6.60 {word}")], "{language}");
    }
    run(&mut s, "drawing.create", json!({"language": "de"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.60 DURCH"]);
}

/// A through hole's callout is in the words of the drawing it is read for: six holes on a German
/// drawing end in DURCH, a regional tag's too, and on an English one in THRU, and the word changes
/// with the drawing's language (#22084). The same with catalogs installed or without.
#[test]
fn words_follow_the_content_language() {
    let mut s = crate::session();
    let ids = flange_with_points(&mut s);
    run(&mut s, "drawing.create", json!({"language": "de"}));
    for (language, line) in [("de", "6× ⌀9.00 DURCH"), ("en-GB", "6× ⌀9.00 THRU"), ("de-DE", "6× ⌀9.00 DURCH"), ("en", "6× ⌀9.00 THRU")] {
        run(&mut s, "drawing.set", json!({"language": language}));
        assert_eq!(lines(&callout_with(&mut s, "Holes", Some(&ids[0]), json!({}))), [line], "{language}");
    }
}

/// A drawing whose profile writes a decimal comma writes its callouts' numbers with one, as its
/// dimensions (#22084); a call with no drawing open, or a point drawing, keeps the point.
#[test]
fn a_comma_drawings_callouts_write_a_comma() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "diameter": 6.6, "name": "H"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [90, 30, 40], "diameter": 6.6, "depth": 15, "type": "countersink", "cs_diameter": 12, "cs_angle": "82.5 deg", "name": "CS"}),
    );
    assert_eq!(lines(&callout(&mut s, "CS")), ["⌀6.60 ↧ 15.00", "⌵ ⌀12.00 × 82.5°"]);
    run(&mut s, "drawing.create", json!({"language": "de", "units": "mm"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.60 DURCH"]);
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6,60 DURCH"]);
    assert_eq!(lines(&callout(&mut s, "CS")), ["⌀6,60 ↧ 15,00", "⌵ ⌀12,00 × 82,5°"]);
    assert_eq!(lines(&callout_with(&mut s, "CS", None, json!({"units": "in"}))), ["⌀0,2598 ↧ 0,5906", "⌵ ⌀0,4724 × 82,5°"]);
}

#[test]
fn a_callout_reads_with_a_drawing_open_and_takes_its_unit_and_language() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "diameter": 6.6, "name": "H"}));
    run(&mut s, "drawing.create", json!({"language": "de-DE", "units": "in"}));
    assert!(s.open_drawing.is_some());
    // The drawing's unit and language, unless the call names others.
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀0.2598 DURCH"]);
    assert_eq!(lines(&callout_with(&mut s, "H", None, json!({"units": "mm", "language": "en"}))), ["⌀6.60 THRU"]);
    // A drawing that follows the model: the design's unit.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.create", json!({"name": "Second"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.60 THRU"]);
    // Closed: the design's unit and English, as before.
    run(&mut s, "drawing.close", json!({}));
    assert!(s.open_drawing.is_none());
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.60 THRU"]);
}

#[test]
fn a_thread_depth_of_its_own_gets_its_own_line() {
    let mut s = crate::session();
    bearing_block(&mut s);
    // Drilled 15 deep, threaded 10: the drill and the thread each say their own depth.
    run(&mut s, "solid.hole", json!({"position": [90, 30, 40], "thread": "M8", "depth": 15, "thread_depth": 10, "name": "Tapped"}));
    let c = callout(&mut s, "Tapped");
    assert!(near(&c["callout"]["thread_depth"], 10.0), "{c}");
    assert_eq!(lines(&c), ["M8 ↧ 10.00", "⌀6.80 ↧ 15.00"]);
    // Through, threaded 10: the tap drill goes through, the thread doesn't.
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "thread": "M6", "thread_depth": 10, "name": "ThroughTapped"}));
    assert_eq!(lines(&callout(&mut s, "ThroughTapped")), ["M6 ↧ 10.00", "⌀5.00 THRU"]);
}

#[test]
fn a_tapped_hole_takes_every_thread_the_hole_feature_takes() {
    let mut s = crate::session();
    bearing_block(&mut s);
    for (position, thread, name) in [([10, 30, 40], "G 1/4", "G"), ([90, 30, 40], "Rp 1/4", "Rp"), ([10, 52, 40], "1/4-20 unc", "Unc")] {
        run(&mut s, "solid.hole", json!({"position": position, "thread": thread, "depth": 12, "name": name}));
    }
    let g = callout(&mut s, "G");
    assert_eq!(g["status"], "resolved", "{g}");
    // ISO 2306's tap drill for G 1/4 (table 5), the thread library's.
    assert!(near(&g["callout"]["diameter"], 11.8), "G's tap drill: {g}");
    assert_eq!(lines(&g), ["G 1/4 ↧ 12.00"]);
    assert_eq!(lines(&callout(&mut s, "Rp")), ["Rp 1/4 ↧ 12.00"]);
    // A catalogued size by its designation, however it was typed.
    let unc = callout(&mut s, "Unc");
    assert!(near(&unc["callout"]["diameter"], 5.1054), "{unc}");
    assert_eq!(lines(&unc), ["1/4-20 UNC ↧ 12.00"]);
}

/// BTUSALLC/solidcraft issue 19: the Hole feature's saved hand and tolerance class are part of the
/// thread's designation (ISO 965-1: `M22x1-6H`, then `-LH` for a left-hand thread; ASME B1.1:
/// `1/4-20 UNC-2B`, `-LH` likewise), read from the feature, never typed into the callout.
#[test]
fn a_tapped_holes_class_and_left_hand_are_in_its_callout() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 20], "thread": "M22x1", "thread_class": "6H", "hand": "left", "depth": 15, "name": "T"}));
    let c = callout(&mut s, "T");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(
        (&c["callout"]["thread"], &c["callout"]["thread_class"], &c["callout"]["hand"]),
        (&json!("M22x1"), &json!("6H"), &json!("left")),
        "{c}"
    );
    assert_eq!(lines(&c), ["M22x1-6H-LH ↧ 15.00"]);
    // 15 mm = 0.590551 in: inches keep a meaningful fourth digit, as every length does.
    assert_eq!(lines(&callout_with(&mut s, "T", None, json!({"decimals": 0, "units": "in"}))), ["M22x1-6H-LH ↧ 0.5906"]);
    // Left-hand without a class, modelled: the hand alone.
    run(&mut s, "solid.hole", json!({"position": [45, 15, 20], "thread": "M10", "hand": "left", "modeled": true, "depth": 12, "name": "L"}));
    let l = callout(&mut s, "L");
    assert_eq!((&l["callout"]["hand"], l["callout"].get("thread_class")), (&json!("left"), None), "{l}");
    assert_eq!(lines(&l), ["M10-LH ↧ 12.00"]);
    // A right-hand thread without a class reads as before.
    run(&mut s, "solid.hole", json!({"position": [30, 5, 20], "thread": "M4", "depth": 10, "name": "R"}));
    assert_eq!(lines(&callout(&mut s, "R")), ["M4 ↧ 10.00"]);
    // Editing the feature's class changes the callout: it is read from the model.
    run(&mut s, "timeline.edit", json!({"feature": "T", "set": {"thread_class": "5H6H"}}));
    assert_eq!(lines(&callout(&mut s, "T")), ["M22x1-5H6H-LH ↧ 15.00"]);
    // A designation that ends in `LH` is cut left-hand whatever hand the feature keeps (here the
    // default, right), so its callout is left-hand too, the size alone its `thread`.
    run(&mut s, "solid.hole", json!({"position": [52, 24, 20], "thread": "M8x1-LH", "depth": 12, "name": "LH"}));
    let lh = id_of(&s, "LH");
    let cut: Vec<_> = s.model.state().threads.iter().filter(|t| t.feature == lh).map(|t| t.hand).collect();
    assert_eq!(cut, [solidcraft_doc::thread_forms::ThreadHand::Left]);
    let left = callout(&mut s, "LH");
    assert_eq!((&left["callout"]["thread"], &left["callout"]["hand"]), (&json!("M8x1"), &json!("left")), "{left}");
    assert_eq!(lines(&left), ["M8x1-LH ↧ 12.00"]);
    // Unified: the class after the series, then the hand.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 20], "thread": "1/4-20 UNC", "thread_class": "2B", "depth": 15, "name": "U"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [45, 15, 20], "thread": "1/4-20 UNC", "thread_class": "2B", "hand": "left", "depth": 15, "name": "UL"}),
    );
    let u = callout(&mut s, "U");
    assert_eq!((&u["callout"]["thread_class"], &u["callout"]["hand"]), (&json!("2B"), &json!("right")), "{u}");
    assert_eq!(lines(&u), ["1/4-20 UNC-2B ↧ 15.00"]);
    assert_eq!(lines(&callout(&mut s, "UL")), ["1/4-20 UNC-2B-LH ↧ 15.00"]);
}

/// BTUSALLC/solidcraft issue 20: a thread by its standard designation however it was typed (ISO
/// 965-1 writes `M8x1`, and a coarse thread without its pitch, `M8`); a countersink's angle in
/// degrees with decimals of its own, not the lengths'; a small hole never reads 0.
#[test]
fn a_callouts_thread_angle_and_small_sizes_read_as_a_drawing_writes_them() {
    let mut s = crate::session();
    bearing_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [90, 30, 40], "thread": "M8X1", "depth": 15, "name": "Upper"}));
    run(&mut s, "solid.hole", json!({"position": [10, 30, 40], "thread": "M8x1.25", "depth": 15, "name": "Coarse"}));
    assert_eq!(lines(&callout(&mut s, "Upper")), ["M8x1 ↧ 15.00"]);
    let coarse = callout(&mut s, "Coarse");
    assert_eq!((&coarse["callout"]["thread"], lines(&coarse)), (&json!("M8"), vec!["M8 ↧ 15.00".to_string()]), "{coarse}");
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 52, 40], "diameter": 6.6, "depth": 15, "type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg", "name": "CS"}),
    );
    assert_eq!(lines(&callout_with(&mut s, "CS", None, json!({"decimals": 6}))), ["⌀6.600000 ↧ 15.000000", "⌵ ⌀12.000000 × 90°"]);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [90, 52, 40], "diameter": 6.6, "depth": 15, "type": "countersink", "cs_diameter": 12, "cs_angle": "82.5 deg", "name": "CS82"}),
    );
    assert_eq!(lines(&callout_with(&mut s, "CS82", None, json!({"decimals": 0, "units": "in"}))), ["⌀0.2598 ↧ 0.5906", "⌵ ⌀0.4724 × 82.5°"]);
    // Ø0.05, 0.2 deep, at 0 decimals: each shows its first significant digit, never `Ø0 ↧ 0`.
    run(&mut s, "solid.hole", json!({"position": [50, 5, 40], "diameter": 0.05, "depth": 0.2, "name": "Tiny"}));
    assert_eq!(lines(&callout_with(&mut s, "Tiny", None, json!({"decimals": 0}))), ["⌀0.05 ↧ 0.2"]);
    assert_eq!(lines(&callout_with(&mut s, "Tiny", None, json!({"decimals": 3}))), ["⌀0.050 ↧ 0.200"]);
}

#[test]
fn a_hole_in_a_moved_body_follows_the_move() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6.6, "name": "H"}));
    run(&mut s, "solid.hole", json!({"position": [45, 15, 8], "diameter": 5, "depth": 4, "name": "Blind"}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [100, 0, 0]}));
    let h = callout(&mut s, "H");
    assert_eq!(h["status"], "resolved", "{h}");
    assert_eq!(lines(&h), ["⌀6.60 THRU"]);
    // Where the hole is now.
    assert!(near(&h["callout"]["start"][0], 115.0) && near(&h["callout"]["start"][2], 8.0), "{h}");
    // Turned over about X: still blind, now drilled upwards from z = -8.
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [1, 0, 0], "angle": "180 deg"}));
    let b = callout(&mut s, "Blind");
    assert_eq!(lines(&b), ["⌀5.00 ↧ 4.00"], "{b}");
    let at = |k: usize| b["callout"]["start"][k].as_f64().unwrap_or(f64::NAN);
    let dir = |k: usize| b["callout"]["direction"][k].as_f64().unwrap_or(f64::NAN);
    assert!((at(0) - 145.0).abs() < 1e-6 && (at(1) + 15.0).abs() < 1e-6 && (at(2) + 8.0).abs() < 1e-6, "{b}");
    assert!((dir(2) - 1.0).abs() < 1e-6, "{b}");
    // A copy moved away leaves the hole where it was.
    let mut c = crate::session();
    run(&mut c, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut c, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6.6, "name": "H"}));
    run(&mut c, "solid.move", json!({"bodies": ["Plate"], "translate": [100, 0, 0], "copy": true}));
    let h = callout(&mut c, "H");
    assert!(near(&h["callout"]["start"][0], 15.0), "{h}");
    // Turned over about X through its middle (the Move's origin): it stays over itself, now drilled
    // upwards from z = 0, where a turn about the world's origin would put it at y = -15, z = -8.
    let mut p = crate::session();
    run(&mut p, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut p, "solid.hole", json!({"position": [45, 15, 8], "diameter": 5, "depth": 4, "name": "Blind"}));
    run(&mut p, "solid.move", json!({"bodies": ["Plate"], "axis": [1, 0, 0], "angle": "180 deg", "origin": [0, 15, 4]}));
    let b = callout(&mut p, "Blind");
    let at = |k: usize| b["callout"]["start"][k].as_f64().unwrap_or(f64::NAN);
    assert!((at(0) - 45.0).abs() < 1e-6 && (at(1) - 15.0).abs() < 1e-6 && at(2).abs() < 1e-6, "{b}");
    assert!((b["callout"]["direction"][2].as_f64().unwrap_or(f64::NAN) - 1.0).abs() < 1e-6, "{b}");
}

#[test]
fn a_hole_turned_about_a_picked_edge_follows_the_edge_where_it_is_now() {
    // The plate is turned over about its bottom front edge (picked at y = 0, z = 0), then lifted
    // 50 mm. Dragging the lift before the turn moves the edge to z = 50, and the turn follows it
    // there (#17974), so the plate ends at z 42..50 and y -30..0.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [45, 15, 8], "diameter": 5, "depth": 4, "name": "Blind"}));
    let about = json!({"edge": [30, 0, 0], "body": "Plate"});
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "origin": [0, 0, 0], "axis": [1, 0, 0], "angle": "180 deg", "about": about}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 50]}));
    run(&mut s, "timeline.reorder", json!({"feature": "Move2", "position": 2}));
    // The model: the hole opens at z = 42 and goes 4 mm up into the plate.
    assert!(!solid_at(&s, 45.0, -15.0, 44.0) && solid_at(&s, 45.0, -15.0, 48.0) && solid_at(&s, 45.0, -5.0, 44.0));
    // The callout puts it there too, not where a turn about the saved line (z = 0) would.
    let b = callout(&mut s, "Blind");
    assert_eq!(b["status"], "resolved", "{b}");
    assert_eq!(lines(&b), ["⌀5.00 ↧ 4.00"], "{b}");
    let at = |k: usize| b["callout"]["start"][k].as_f64().unwrap_or(f64::NAN);
    assert!((at(0) - 45.0).abs() < 1e-6 && (at(1) + 15.0).abs() < 1e-6 && (at(2) - 42.0).abs() < 1e-6, "{b}");
    assert!((b["callout"]["direction"][2].as_f64().unwrap_or(f64::NAN) - 1.0).abs() < 1e-6, "{b}");
}

#[test]
fn one_feature_can_drill_through_on_one_hole_and_blind_on_another() {
    let mut s = crate::session();
    bearing_block(&mut s);
    // 37 deep from z = 40 at q1 (blind), and from the pocket floor at z = 35 under q2 (through).
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [10, 30], "id": "q1"}));
    run(&mut s, "sketch.point", json!({"point": [50, 30], "id": "q2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["q1", "q2"], "diameter": 6, "depth": 37, "name": "Stepped"}));
    // The count is the feature's, the extent each hole's own.
    assert_eq!(lines(&callout_with(&mut s, "Stepped", Some("q1"), json!({}))), ["2× ⌀6.00 ↧ 37.00"]);
    assert_eq!(lines(&callout_with(&mut s, "Stepped", Some("q2"), json!({}))), ["2× ⌀6.00 THRU"]);
}

#[test]
fn a_hole_in_sheet_metal_is_not_supported_yet() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "R1", "thickness": "1 mm", "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "solid.hole", json!({"position": [50, 30, 1], "diameter": 6.6, "name": "SheetHole"}));
    // Not supported yet, and saying so: the sheet is rebuilt with the hole in it, so no face is
    // named after the hole to tell it by.
    let c = callout(&mut s, "SheetHole");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("not supported yet") && r.contains("sheet metal")), "{c}");
}

#[test]
fn a_hole_in_a_part_placed_twice_reads_once_in_the_parts_own_frame() {
    let mut a = crate::session();
    // `component.create` makes the new part the active one, so the plate and its hole are its.
    let made = run(&mut a, "component.create", json!({"name": "Bracket"}));
    let (part, first) = (made["component"].as_u64().unwrap_or_default(), made["occurrence"].as_u64().unwrap_or_default());
    run(&mut a, "solid.box", json!({"length": 60, "width": 30, "height": 8, "name": "Plate"}));
    run(&mut a, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6.6, "name": "H"}));
    for f in ["Plate", "H"] {
        assert_eq!(a.doc.find_feature(f).map(|f| f.component), Some(part), "{f} is in Bracket");
    }
    // Placed a second time, and the first placement moved off the origin, so neither placement's
    // frame is the part's own.
    run(&mut a, "occurrence.copy", json!({"component": part, "translate": [0, 100, 0]}));
    run(&mut a, "occurrence.ground", json!({"occurrence": first, "grounded": false}));
    run(&mut a, "occurrence.move", json!({"occurrence": first, "translate": [0, 0, 50]}));
    let h = callout(&mut a, "H");
    assert_eq!(h["status"], "resolved", "{h}");
    assert_eq!(lines(&h), ["⌀6.60 THRU"]);
    let at = |k: usize| h["callout"]["start"][k].as_f64().unwrap_or(f64::NAN);
    let dir = |k: usize| h["callout"]["direction"][k].as_f64().unwrap_or(f64::NAN);
    assert!((at(0) - 15.0).abs() < 1e-6 && (at(1) - 15.0).abs() < 1e-6 && (at(2) - 8.0).abs() < 1e-6, "{h}");
    assert!((dir(2) + 1.0).abs() < 1e-6, "{h}");
}

/// A hole at a sketch point drills in its sketch's frame and meets a part placed elsewhere where
/// that part is shown (#17623). Its callout finds the bore there too, and gives it in the part's
/// own frame, like a hole the part drills itself.
#[test]
fn a_root_hole_at_a_point_on_a_moved_part_reads_in_the_parts_own_frame() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Base block"}));
    run(&mut s, "component.create", json!({"name": "Cap", "parent": "root"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Cap block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // Cap shown at x = 50…90; its own frame keeps it at x = 0…40, on top of Base's.
    run(&mut s, "occurrence.move", json!({"occurrence": "Cap:1", "translate": [50, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [70, 15, 10]}, "name": "Pts", "project_edges": false}));
    run(&mut s, "sketch.point", json!({"point": [70, 15], "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.hole",
        json!({"sketch": "Pts", "points": ["c"], "single": true, "diameter": 5, "depth": 4, "participants": ["*"], "name": "H"}),
    );
    assert!(solid_at(&s, 20.0, 15.0, 8.0), "Base is not drilled at the hole's place in Cap's frame");
    let h = callout(&mut s, "H");
    assert_eq!(h["status"], "resolved", "{h}");
    assert_eq!(lines(&h), ["⌀5.00 ↧ 4.00"]);
    let at = |k: usize| h["callout"]["start"][k].as_f64().unwrap_or(f64::NAN);
    let dir = |k: usize| h["callout"]["direction"][k].as_f64().unwrap_or(f64::NAN);
    assert!((at(0) - 20.0).abs() < 1e-6 && (at(1) - 15.0).abs() < 1e-6 && (at(2) - 10.0).abs() < 1e-6, "{h}");
    assert!((dir(2) + 1.0).abs() < 1e-6, "{h}");
}

#[test]
fn a_later_edit_of_the_holes_own_faces_reads_failed() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [45, 15, 8], "diameter": 5, "depth": 4, "name": "Blind"}));
    assert_eq!(lines(&callout(&mut s, "Blind")), ["⌀5.00 ↧ 4.00"]);
    // The floor raised 1: the bore keeps its faces' names, but it is 3 deep now, not the
    // feature's 4.
    run(&mut s, "solid.offset_face", json!({"faces": [[45, 15, 4]], "distance": 1}));
    let c = callout(&mut s, "Blind");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("changed the hole")), "{c}");
}

/// A wall moved out lies off the feature's radius, where no wall of the hole was looked for: the
/// blind hole kept its floor at the feature's depth and read resolved, at its old diameter.
#[test]
fn a_later_edit_that_widens_or_narrows_a_holes_wall_reads_failed() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    // Ø5 holes on y = 15: blind 4 deep at x = 10 and 23, through at x = 36 and 49.
    for (name, x, depth) in [("BlindA", 10, Some(4)), ("BlindB", 23, Some(4)), ("ThruA", 36, None), ("ThruB", 49, None)] {
        let mut p = json!({"position": [x, 15, 8], "diameter": 5, "name": name});
        if let Some(d) = depth {
            p["depth"] = json!(d);
        }
        run(&mut s, "solid.hole", p);
    }
    // Each wall moved 0.5 one way or the other (a hole's wall faces into the hole): it keeps its
    // faces' names, but no longer is Ø5. ThruB's widen goes first: after any other wall's offset the
    // kernel refuses it ("the face may move in too far: no room could be shown inside the body
    // behind it"), though the walls stay 8 mm apart (tangency-labs/solidcore#3449).
    for (x, distance) in [(51.5, -0.5), (12.5, 0.5), (25.5, -0.5), (38.5, 0.5)] {
        run(&mut s, "solid.offset_face", json!({"faces": [[x, 15, 6]], "body": "Plate", "distance": distance}));
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    for name in ["BlindA", "BlindB"] {
        let c = callout(&mut s, name);
        assert_eq!(c["status"], "failed", "{name}: {c}");
        assert!(c["reason"].as_str().is_some_and(|r| r.contains("changed the hole")), "{name}: {c}");
    }
    for name in ["ThruA", "ThruB"] {
        let c = callout(&mut s, name);
        assert_eq!(c["status"], "failed", "{name}: {c}");
    }
}

#[test]
fn one_hole_of_a_feature_filled_in_reads_removed_while_its_sibling_still_reads() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [15, 15], "id": "q1"}));
    run(&mut s, "sketch.point", json!({"point": [45, 15], "id": "q2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["q1", "q2"], "diameter": 6, "name": "Pair"}));
    // A block joined over q1 fills that hole; q2's is still there.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 8, "corner": [10, 10, 0], "operation": "join"}));
    assert!(solid_at(&s, 15.0, 15.0, 4.0) && !solid_at(&s, 45.0, 15.0, 4.0));
    let q1 = callout_with(&mut s, "Pair", Some("q1"), json!({}));
    assert_eq!(q1["status"], "failed", "{q1}");
    assert_eq!(q1["reason"], "a later feature removed the hole", "the sibling still in place is not this hole moved: {q1}");
    assert_eq!(lines(&callout_with(&mut s, "Pair", Some("q2"), json!({}))), ["2× ⌀6.00 THRU"]);
}

#[test]
fn a_tapped_hole_under_a_recess_gives_its_thread_depth_from_the_start_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 30, "body_name": "Block"}));
    // Counterbored 4 deep, threaded 10 below it: the thread ends 14 below the top, as the
    // drill's 20 does.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 15, 30], "thread": "M8", "depth": 20, "thread_depth": 10, "type": "counterbore", "cb_diameter": 14, "cb_depth": 4, "name": "Cb"}),
    );
    let c = callout(&mut s, "Cb");
    assert!(near(&c["callout"]["thread_depth"], 14.0), "{c}");
    assert_eq!(lines(&c), ["M8 ↧ 14.00", "⌀6.80 ↧ 20.00", "⌴ ⌀14.00 ↧ 4.00"]);
    // Countersunk Ø12.75 × 90°: its cone reaches (12.75 - 6.80) / 2 = 2.975 below the top.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [45, 15, 30], "thread": "M8", "depth": 20, "thread_depth": 10, "type": "countersink", "cs_diameter": 12.75, "cs_angle": "90 deg", "name": "Cs"}),
    );
    let c = callout(&mut s, "Cs");
    assert!((c["callout"]["thread_depth"].as_f64().unwrap_or(f64::NAN) - 12.975).abs() < 1e-9, "{c}");
    assert_eq!(lines(&c), ["M8 ↧ 12.98", "⌀6.80 ↧ 20.00", "⌵ ⌀12.75 × 90°"]);
}

// A later feature that moves or covers the face a hole starts on, or closes a through hole, leaves
// the hole's own faces as they were (#17009): the callout says it failed instead of reading the
// old depth or THRU.

#[test]
fn a_hole_whose_start_face_a_later_feature_moves_or_covers_reads_failed() {
    let moved = "a later feature moved or covered the face the hole starts on";
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "body_name": "Block"}));
        run(s, "solid.hole", json!({"position": [15, 15, 20], "diameter": 6, "depth": 10, "name": "H"}));
        assert_eq!(lines(&callout(s, "H")), ["⌀6.00 ↧ 10.00"]);
    };
    // A 30 x 30 cut 4 deep lowers the top round the hole to z = 16: the hole is 6 deep now.
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "direction": "negative", "operation": "cut"}));
    assert!(!solid_at(&s, 20.0, 20.0, 18.0) && solid_at(&s, 20.0, 20.0, 14.0));
    let c = callout(&mut s, "H");
    assert_eq!((&c["status"], &c["reason"]), (&json!("failed"), &json!(moved)), "{c}");
    // The top pulled up 5: the hole is 15 deep from it now.
    let mut p = crate::session();
    block(&mut p);
    run(&mut p, "solid.press_pull", json!({"face": [45, 15, 20], "distance": 5}));
    assert!(solid_at(&p, 45.0, 15.0, 24.0));
    let c = callout(&mut p, "H");
    assert_eq!((&c["status"], &c["reason"]), (&json!("failed"), &json!(moved)), "{c}");
    // A boss joined over it buries the hole.
    let mut b = crate::session();
    block(&mut b);
    run(&mut b, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [5, 5, 20], "operation": "join"}));
    let c = callout(&mut b, "H");
    assert_eq!((&c["status"], &c["reason"]), (&json!("failed"), &json!(moved)), "{c}");
}

/// A step 4 deep that lowers the top on one side of the hole's axis leaves the face the hole starts on
/// round the other half of its rim, at z = 20, with the floor 10 below it at z = 10. The depth is from
/// that face whichever side the step is on: which side read as failed came from the display mesh
/// (#42580). A step on both sides leaves none of it.
#[test]
fn a_step_beside_a_hole_leaves_its_depth_whichever_side_it_is_on() {
    let left = json!({"corner": [0, 0, 16], "length": 15, "width": 30, "height": 4, "operation": "cut"});
    let right = json!({"corner": [15, 0, 16], "length": 45, "width": 30, "height": 4, "operation": "cut"});
    let front = json!({"corner": [0, 0, 16], "length": 60, "width": 15, "height": 4, "operation": "cut"});
    let back = json!({"corner": [0, 15, 16], "length": 60, "width": 15, "height": 4, "operation": "cut"});
    let stepped = |steps: &[&Value]| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [15, 15, 20], "diameter": 6, "depth": 10, "name": "H"}));
        for step in steps {
            run(&mut s, "solid.box", (*step).clone());
        }
        assert!(!solid_at(&s, 15.0, 15.0, 10.5) && solid_at(&s, 15.0, 15.0, 9.5));
        callout(&mut s, "H")
    };
    for step in [&left, &right, &front, &back] {
        let c = stepped(&[step]);
        assert_eq!(c["status"], "resolved", "{step}: {c}");
        assert_eq!(lines(&c), ["⌀6.00 ↧ 10.00"], "{step}");
    }
    let c = stepped(&[&left, &right]);
    assert_eq!((&c["status"], &c["reason"]), (&json!("failed"), &json!("a later feature moved or covered the face the hole starts on")), "{c}");
}

#[test]
fn a_through_hole_a_later_join_closes_reads_failed_and_another_body_below_does_not() {
    let plate = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
        run(s, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6, "name": "H"}));
    };
    let mut s = crate::session();
    plate(&mut s);
    // A plate of its own under it, apart: the hole still goes through its plate.
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 5, "corner": [0, 0, -20], "body_name": "Below"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 THRU"]);
    // A slab joined underneath closes the exit: the hole is blind, 8 deep.
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 5, "corner": [0, 0, -5], "operation": "join"}));
    assert!(solid_at(&s, 15.0, 15.0, -1.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert_eq!(c["reason"], "a later feature closed the hole or put material on its axis: it is now blind, 8.00 mm deep", "{c}");
    // A boss joined on top buries it.
    let mut b = crate::session();
    plate(&mut b);
    run(&mut b, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [5, 5, 8], "operation": "join"}));
    let c = callout(&mut b, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert_eq!(c["reason"], "a later feature moved or covered the face the hole starts on", "{c}");
}

#[test]
fn a_radial_hole_in_a_cylinder_reads_its_depth() {
    // Drilled where the evaluation puts it, on the round face: nothing after it changes it.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 25], "diameter": 6, "depth": 8, "name": "Radial"}));
    let c = callout(&mut s, "Radial");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.00 ↧ 8.00"]);
}

/// A 100 x 30 x 8 plate (x from -50 to 50, top at z = 8) with a Ø6 through hole `H` at x = -40.
fn plate_with_hole(s: &mut Session) {
    run(s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "name": "H"}));
    assert_eq!(lines(&callout(s, "H")), ["⌀6.00 THRU"]);
}

#[test]
fn a_hole_whose_body_a_pattern_copies_is_not_supported_yet() {
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 20}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.starts_with("not supported yet") && r.contains("pattern or mirror")), "{c}");
}

/// A Pattern of picked faces copies the hole's shape without naming the copies after the hole,
/// so they can't be counted: the callout says so rather than reading as one hole.
#[test]
fn a_hole_whose_faces_a_pattern_copies_is_not_supported_yet() {
    let mut s = crate::session();
    plate_with_hole(&mut s);
    // Another hole, its faces not picked: it still reads.
    run(&mut s, "solid.hole", json!({"position": [30, 15, 8], "diameter": 4, "name": "Other"}));
    let wall = json!([[-37, 15, 4]]);
    run(&mut s, "solid.pattern.rectangular", json!({"faces": wall, "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    assert!(!solid_at(&s, -20.0, 15.0, 4.0) && !solid_at(&s, 0.0, 15.0, 4.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.starts_with("not supported yet") && r.contains("picked faces")), "{c}");
    assert_eq!(lines(&callout(&mut s, "Other")), ["⌀4.00 THRU"]);
    run(&mut s, "timeline.suppress", json!({"feature": "RectangularPattern1", "suppressed": true}));
    assert_eq!(callout(&mut s, "H")["status"], "resolved");
}

/// A hole moved after the pattern takes its wall away from the saved pick, which then lies
/// nearer the plate's top: the check asks where the pattern itself put the pick.
#[test]
fn a_face_pattern_of_a_moved_hole_still_reads_as_copying_it() {
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.hole", json!({"position": [40, 15, 8], "diameter": 4, "name": "Other"}));
    run(&mut s, "solid.pattern.rectangular", json!({"faces": [[-37, 15, 4]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"position": [-25, 15, 8]}}));
    assert!(!solid_at(&s, 0.0, 15.0, 4.0) && !solid_at(&s, 25.0, 15.0, 4.0), "the copies move too");
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("picked faces")), "{c}");
    assert_eq!(lines(&callout(&mut s, "Other")), ["⌀4.00 THRU"]);
}

#[test]
fn the_copies_a_pattern_makes_of_a_hole_are_counted() {
    // Holes at x = -40, -20, 0 and 20, all through the plate (which ends at x = 50).
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["4× ⌀6.00 THRU"]);
    assert_eq!(c["callout"]["count"], 4);
    assert!(c["callout"].get("unlike").is_none(), "{c}");
}

#[test]
fn a_modeled_thread_hole_that_a_pattern_or_mirror_copies_is_refused_naming_the_thread() {
    // The thread's groove is cut into the wall, so the copies' faces are not the bore's alone:
    // the callout says that, not that it could not check the face the hole starts on.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 20, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 20], "thread": "M10", "modeled": true, "depth": 12, "name": "T"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["T"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    let c = callout(&mut s, "T");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.starts_with("not supported yet") && r.contains("modeled thread")), "{c}");
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 20, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 20], "thread": "M10", "hand": "left", "modeled": true, "depth": 12, "name": "T"}));
    run(&mut s, "solid.mirror", json!({"features": ["T"], "plane": "YZ"}));
    let c = callout(&mut s, "T");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.starts_with("not supported yet") && r.contains("modeled thread")), "{c}");
    // The cosmetic thread of the same hole is counted, as before.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 20, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 20], "thread": "M10", "modeled": false, "depth": 12, "name": "T"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["T"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    assert_eq!(lines(&callout(&mut s, "T")), ["3× M10 ↧ 12.00"]);
}

#[test]
fn a_copy_that_lands_off_the_part_is_no_hole() {
    // Six holes 20 apart from x = -40 would end at x = 60, past the plate's end at 50: five holes.
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 6, "spacing1": 20}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["5× ⌀6.00 THRU"]);
}

#[test]
fn the_copy_a_mirror_makes_of_a_hole_is_counted_and_one_on_the_plane_is_not() {
    // Mirrored across x = 0, the hole at -40 has a twin at 40.
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.mirror", json!({"features": ["H"], "plane": "YZ"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["2× ⌀6.00 THRU"]);
    // A hole on the plane is its own mirror image.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [0, 15, 8], "diameter": 6, "name": "H"}));
    run(&mut s, "solid.mirror", json!({"features": ["H"], "plane": "YZ"}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.00 THRU"]);
}

#[test]
fn a_pattern_and_a_mirror_of_a_hole_count_all_their_copies() {
    // Two holes (-40, -20) and their mirror images (20, 40): four.
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"}));
    run(&mut s, "solid.mirror", json!({"features": ["H", "P"], "plane": "YZ"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["4× ⌀6.00 THRU"]);
}

#[test]
fn copies_that_break_through_where_the_hole_is_blind_are_told_apart() {
    // A pocket 3 deep from x = -10 on (floor at z = 5, so 5 of the plate left). The Ø6 hole at
    // x = -40 is 6 deep (to z = 2), and so is its copy at x = -20; those at 0 and 20 start in the
    // pocket, and 6 deep from z = 5 is past the plate's underside: they are through, not this hole.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "PocketSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -5], "p1": [60, 35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3, "direction": "negative", "operation": "cut", "name": "Pocket"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 6, "name": "H"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 ↧ 6.00"]);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["2× ⌀6.00 ↧ 6.00"]);
    assert_eq!(c["callout"]["unlike"], 2, "{c}");
}

#[test]
fn two_holes_of_one_feature_in_two_plates_read_their_own_plates_on_one_line() {
    // PlateB's top is flush with PlateA's: one feature drills 2 deep into both, blind in PlateA and
    // through PlateB (1.5 thick).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 8, "body_name": "PlateA"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 1.5, "corner": [100, 0, 6.5], "body_name": "PlateB"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [10, 15], "id": "q1"}));
    run(&mut s, "sketch.point", json!({"point": [110, 15], "id": "q2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.hole",
        json!({"sketch": "Pts", "points": ["q1", "q2"], "diameter": 6, "depth": 2, "targets": ["PlateA", "PlateB"], "name": "Pair"}),
    );
    let read = |s: &mut Session| (lines(&callout_with(s, "Pair", Some("q1"), json!({}))), lines(&callout_with(s, "Pair", Some("q2"), json!({}))));
    let both = (vec!["2× ⌀6.00 ↧ 2.00".to_string()], vec!["2× ⌀6.00 THRU".to_string()]);
    assert_eq!(read(&mut s), both);
    // PlateB moved under PlateA's hole: both holes on one line, each still its own plate's.
    run(&mut s, "solid.move", json!({"bodies": ["PlateB"], "translate": [-100, 0, 0]}));
    assert_eq!(read(&mut s), both);
    // PlateA split through q1's bore: both halves keep half of it, still blind 2 deep.
    run(&mut s, "solid.split_body", json!({"body": "PlateA", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(read(&mut s), both);
}

#[test]
fn a_hole_at_a_corner_of_its_part_still_reads() {
    // Most of the rim is off the plate: the start face is checked where the hole's wall is.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [2, 2, 8], "diameter": 6, "name": "Corner"}));
    let c = callout(&mut s, "Corner");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.00 THRU"]);
}

#[test]
fn a_later_feature_elsewhere_on_the_start_face_leaves_the_callout_resolved() {
    // A second hole 20 mm away and a fillet on the far top edge change the face the first hole
    // starts on, but not where it starts it: both callouts still read.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 20], "diameter": 6, "depth": 10, "name": "H"}));
    run(&mut s, "solid.hole", json!({"position": [35, 15, 20], "diameter": 6, "name": "Next"}));
    run(&mut s, "solid.fillet", json!({"body": "Block", "radius": 2, "edges": [[60, 15, 20]]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(!solid_at(&s, 59.9, 15.0, 19.9));
    for (name, expected) in [("H", "⌀6.00 ↧ 10.00"), ("Next", "⌀6.00 THRU")] {
        let c = callout(&mut s, name);
        assert_eq!(c["status"], "resolved", "{name}: {c}");
        assert_eq!(lines(&c), [expected], "{name}: {c}");
    }
}

// A solid across the mouth of a counterbore, or in its cavity, is a lip the callout's depth does
// not describe: the hole reads failed instead of an open counterbore. The lip is joined to the
// hole's own body, so it is material the hole now has across its start.
fn counterbore_block(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 30, "height": 30, "body_name": "Block"}));
    run(
        s,
        "solid.hole",
        json!({"position": [15, 15, 30], "diameter": 8.5, "type": "counterbore", "cb_diameter": 16, "cb_depth": 4, "depth": 20, "name": "MB"}),
    );
}

fn assert_not_open(label: &str, c: &Value) {
    assert_eq!(c["status"], "failed", "{label}: material across the hole must not read as an open counterbore: {c}");
    assert!(!c["reason"].as_str().unwrap_or_default().is_empty(), "{label}: a failure says why: {c}");
}

#[test]
fn a_disc_across_a_counterbore_mouth_is_not_an_open_counterbore() {
    // Discs from well inside the Ø16 mouth to well outside it, and exactly its size (the disc
    // touching only the rim), 0.2 thick on the mouth plane at z = 30.
    for d in [4.0, 8.0, 8.5, 12.0, 16.0, 24.0] {
        let mut s = crate::session();
        counterbore_block(&mut s);
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [15, 15, 30], "axis": [0, 0, 1], "diameter": d, "height": 0.2, "operation": "join", "touching": "one_body", "name": "Web"}),
        );
        assert_not_open(&format!("disc ⌀{d}"), &callout(&mut s, "MB"));
    }
    // Negative controls: a boss clear of the mouth (rho 11 to 14 from the axis against the mouth's 8) and a
    // cylinder floating above it leave the counterbore open.
    for (label, cylinder) in [
        ("boss outside the mouth", json!({"base": [26, 15, 30], "axis": [0, 0, 1], "diameter": 6, "height": 0.2, "operation": "join"})),
        ("floating above", json!({"base": [15, 15, 40], "axis": [0, 0, 1], "diameter": 6, "height": 2, "operation": "join"})),
    ] {
        let mut s = crate::session();
        counterbore_block(&mut s);
        run(&mut s, "solid.cylinder", cylinder);
        let c = callout(&mut s, "MB");
        assert_eq!(c["status"], "resolved", "{label}: {c}");
        assert_eq!(lines(&c), ["⌀8.50 ↧ 20.00", "⌴ ⌀16.00 ↧ 4.00"], "{label}: {c}");
    }
}

#[test]
fn a_patterned_drilled_blind_hole_counts_its_copies() {
    // Copies at x = -40, -20 and 0 in a plate from x = -50 to 50 (y 15 within 0..30, radius 3):
    // each is the same drill-point hole, 5 deep to the shoulder from z = 8 in an 8 mm plate.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "type": "drilled", "tip_angle": "118 deg", "name": "H"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 ↧ 5.00"]);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["3× ⌀6.00 ↧ 5.00"]);
}

#[test]
fn a_blind_hole_and_its_coaxial_copy_both_count() {
    // The plate runs from z = -8 to 8: the hole goes 8 -> 3 and its mirror image -8 -> -3, 6 mm of
    // material left between them. Both are Ø6 and 5 deep below their own start faces.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 16, "corner": [-50, 0, -8], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "name": "H"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 ↧ 5.00"]);
    run(&mut s, "solid.mirror", json!({"features": ["H"], "plane": "XY"}));
    assert!(!solid_at(&s, -40.0, 15.0, -6.0) && solid_at(&s, -40.0, 15.0, 0.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["2× ⌀6.00 ↧ 5.00"]);
}

#[test]
fn blind_copies_of_a_hole_on_a_curved_face_count() {
    // A radial hole 8 deep from x = 20 to x = 12 in an R20 cylinder, turned about Z: none of the
    // copies reaches the axis (12 > 3) or another copy. Four (90 degree steps) put one on the
    // hole's own axis from the other side of the part, three do not.
    for (count, expected) in [(3, "3× ⌀6.00 ↧ 8.00"), (4, "4× ⌀6.00 ↧ 8.00")] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
        run(&mut s, "solid.hole", json!({"position": [20, 0, 25], "diameter": 6, "depth": 8, "name": "Radial"}));
        run(&mut s, "solid.pattern.circular", json!({"features": ["Radial"], "axis": "Z", "count": count}));
        let c = callout(&mut s, "Radial");
        assert_eq!(c["status"], "resolved", "{c}");
        assert_eq!(lines(&c), [expected]);
    }
}

#[test]
fn material_off_the_axis_inside_a_counterbore_or_its_bore_is_not_invisible() {
    for (label, command, params) in [
        (
            "offset disc across the axis",
            "solid.cylinder",
            json!({"base": [18, 15, 30], "axis": [0, 0, 1], "diameter": 6, "height": 0.2, "operation": "join"}),
        ),
        (
            "off-axis pin in the mouth",
            "solid.cylinder",
            json!({"base": [20.5, 15, 30], "axis": [0, 0, 1], "diameter": 2, "height": 0.2, "operation": "join"}),
        ),
        ("small box in the mouth", "solid.box", json!({"corner": [16, 14, 30], "length": 4, "width": 2, "height": 0.2, "operation": "join"})),
        (
            "box in the counterbore cavity",
            "solid.box",
            json!({"corner": [14, 14, 27.5], "length": 2, "width": 2, "height": 0.5, "operation": "join"}),
        ),
        ("box in the bore", "solid.box", json!({"corner": [14, 14, 15], "length": 2, "width": 2, "height": 1, "operation": "join"})),
    ] {
        let mut s = crate::session();
        counterbore_block(&mut s);
        run(&mut s, command, params);
        assert_not_open(label, &callout(&mut s, "MB"));
    }
}

/// The 60 x 30 x 8 plate with a Ø6 hole through it from (15, 15, 8), the bore x 12..18.
fn through_plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(s, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6, "name": "H"}));
}

fn reason(c: &Value) -> &str {
    c["reason"].as_str().unwrap_or_default()
}

#[test]
fn a_plug_across_a_through_holes_mouth_closes_its_start_and_gives_no_depth() {
    // Plugs of the bore's size that fill its mouth: standing proud, flush with the start face,
    // and a thin one across it. From the start face the hole has no depth at all.
    for (z0, h) in [(7.0, 2.0), (7.0, 1.0), (7.9, 0.3)] {
        let mut s = crate::session();
        through_plate(&mut s);
        run(&mut s, "solid.cylinder", json!({"base": [15, 15, z0], "axis": [0, 0, 1], "diameter": 6, "height": h, "operation": "join"}));
        assert!(solid_at(&s, 15.0, 15.0, 8.0 - 0.05), "plug {z0}+{h} fills the mouth");
        let c = callout(&mut s, "H");
        assert_eq!(c["status"], "failed", "plug {z0}+{h}: {c}");
        assert_eq!(reason(&c), "a later feature closes part of the hole's start", "plug {z0}+{h}: {c}");
    }
    // A plug clear of the mouth, in the bore or at its exit, makes the hole blind down to the
    // plug's top: the plate's 8 less the top's height.
    for (z0, h) in [(4.0, 1.0), (0.0, 1.0)] {
        let mut s = crate::session();
        through_plate(&mut s);
        run(&mut s, "solid.cylinder", json!({"base": [15, 15, z0], "axis": [0, 0, 1], "diameter": 6, "height": h, "operation": "join"}));
        let c = callout(&mut s, "H");
        let deep = 8.0 - (z0 + h);
        assert_eq!(
            reason(&c),
            format!("a later feature closed the hole or put material on its axis: it is now blind, {deep:.2} mm deep"),
            "plug {z0}+{h}: {c}"
        );
    }
}

#[test]
fn material_at_a_through_holes_exit_off_its_axis_reads_the_exit_not_the_start() {
    let exit = "a later feature closes part of the hole's exit";
    // Slabs under the plate's bottom (the exit, z = 0) from x up: the bore runs x 12..18. Over
    // a third of the exit, and a hundredth inside the bore's line (the axis clear).
    for x in [16.0, 18.0 - 1e-2] {
        let mut s = crate::session();
        through_plate(&mut s);
        run(&mut s, "solid.box", json!({"corner": [x, 0, -5], "length": 60.0 - x, "width": 30, "height": 5, "operation": "join"}));
        let c = callout(&mut s, "H");
        assert_eq!(c["status"], "failed", "slab from x {x}: {c}");
        assert_eq!(reason(&c), exit, "slab from x {x}: {c}");
    }
    // On the bore's line, and a thousandth inside it (within the hole's own tolerance), the
    // exit stays open.
    for x in [18.0, 18.0 - 1e-3] {
        let mut s = crate::session();
        through_plate(&mut s);
        run(&mut s, "solid.box", json!({"corner": [x, 0, -5], "length": 60.0 - x, "width": 30, "height": 5, "operation": "join"}));
        assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 THRU"], "slab from x {x}");
    }
    // A slab across the whole exit closes the hole on its axis: blind, the plate's 8 deep.
    let mut s = crate::session();
    through_plate(&mut s);
    run(&mut s, "solid.box", json!({"corner": [0, 0, -5], "length": 60, "width": 30, "height": 5, "operation": "join"}));
    let c = callout(&mut s, "H");
    assert_eq!(reason(&c), "a later feature closed the hole or put material on its axis: it is now blind, 8.00 mm deep", "{c}");
    // With a block on the axis rising out of that slab into the bore, blind down to its top.
    let top = 2.0;
    run(&mut s, "solid.box", json!({"corner": [13, 13, -5], "length": 4, "width": 4, "height": 5.0 + top, "operation": "join"}));
    let c = callout(&mut s, "H");
    let deep = 8.0 - top;
    assert_eq!(reason(&c), format!("a later feature closed the hole or put material on its axis: it is now blind, {deep:.2} mm deep"), "{c}");
    // The same off the axis under a countersunk hole's exit.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6, "type": "countersink", "cs_diameter": 12, "cs_angle": 90, "name": "H"}));
    run(&mut s, "solid.box", json!({"corner": [16, 0, -5], "length": 44, "width": 30, "height": 5, "operation": "join"}));
    let c = callout(&mut s, "H");
    assert_eq!(reason(&c), exit, "countersink: {c}");
    // A rod (Ø30 along x) drilled from a flat at z = 10 exits on its round underside; a block
    // joined under one side of that exit (y from 1, clear of the axis at y = 0).
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [1, 0, 0], "diameter": 30, "height": 60, "body_name": "Rod"}));
    run(&mut s, "solid.box", json!({"corner": [0, -15, 10], "length": 60, "width": 30, "height": 10, "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [30, 0, 10], "diameter": 6, "name": "H"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 THRU"]);
    run(&mut s, "solid.box", json!({"corner": [25, 1, -20], "length": 10, "width": 10, "height": 5.4, "operation": "join"}));
    let c = callout(&mut s, "H");
    assert_eq!(reason(&c), exit, "round exit: {c}");
    // A flange joined through a wall at the plate's end, 25 under the exit and touching none of
    // the hole, is in its line past its exit.
    let mut s = crate::session();
    through_plate(&mut s);
    run(&mut s, "solid.box", json!({"corner": [55, 0, -30], "length": 5, "width": 30, "height": 30, "operation": "join"}));
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 THRU"], "the wall is clear of the hole's line");
    run(&mut s, "solid.box", json!({"corner": [16, 0, -30], "length": 44, "width": 30, "height": 5, "operation": "join"}));
    let c = callout(&mut s, "H");
    assert_eq!(reason(&c), "a later feature puts material in the hole's line past its exit", "flange: {c}");
}

#[test]
fn a_through_hole_in_two_plates_far_apart_is_followed_into_the_far_one() {
    // One hole through two 30 x 30 x 2 plates 58 apart (the far plate's top 60 under the start):
    // the far plate is past either plate's own size (its diagonal, about 42) but within the
    // hole's reach, so the hole is followed by where its bodies lie, not by their size.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 2, "corner": [0, 0, 98], "body_name": "Near"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 2, "corner": [0, 0, 38], "body_name": "Far"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 100], "diameter": 6, "name": "H"}));
    assert!(!solid_at(&s, 15.0, 15.0, 39.0), "the hole goes through the far plate");
    assert_eq!(lines(&callout(&mut s, "H")), ["⌀6.00 THRU"]);
    // A block joined to the far plate, filling a third of its bore off the axis.
    run(&mut s, "solid.box", json!({"corner": [16, 10, 38], "length": 10, "width": 10, "height": 2, "operation": "join", "targets": ["Far"]}));
    assert!(solid_at(&s, 17.0, 15.0, 39.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
}

#[test]
fn a_callout_after_only_cuts_and_sketches_measures_no_hole_space() {
    // Features that only take material away (more holes, a cut) or add none to a body (a
    // sketch) cannot have put any in the hole's space: the callout reads without a boolean.
    let mut s = crate::session();
    through_plate(&mut s);
    run(&mut s, "solid.hole", json!({"position": [45, 15, 8], "diameter": 6, "name": "Next"}));
    run(&mut s, "solid.box", json!({"corner": [30, 0, 0], "length": 5, "width": 30, "height": 3, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Marks"}));
    run(&mut s, "sketch.point", json!({"point": [50, 5], "id": "m"}));
    run(&mut s, "sketch.finish", json!({}));
    let (c, kernel) = solidcraft_kernel::profile::capture(|| callout(&mut s, "H"));
    assert_eq!(lines(&c), ["⌀6.00 THRU"], "{c}");
    assert_eq!(kernel.boolean_ms, 0.0, "{c}");
    // A join in the hole's neighbourhood (here 2.5 thousandths inside the bore's line, over the
    // mouth slice only) is measured, and still reads the hole open. One clear of it is proved
    // clear from the faces, with no boolean (`the_space_prefilter_measures_what_it_cannot_place`).
    run(&mut s, "solid.box", json!({"corner": [17.9975, 10, 8], "length": 5, "width": 10, "height": 5, "operation": "join"}));
    let (c, kernel) = solidcraft_kernel::profile::capture(|| callout(&mut s, "H"));
    assert_eq!(lines(&c), ["⌀6.00 THRU"], "{c}");
    assert!(kernel.boolean_ms > 0.0, "{c}");
}

#[test]
fn a_copy_that_only_notches_the_part_or_merges_with_the_hole_is_not_a_hole() {
    // The copy at -40 + 92 = 52 is 2 past the end at x = 50: with radius 3 it cuts a 1 mm deep
    // notch (x 49..50, y 15 +- sqrt(9 - 4)), not a Ø6 hole. The plate has one hole.
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 92}));
    assert!(!solid_at(&s, 49.5, 15.0, 4.0) && solid_at(&s, 48.5, 15.0, 4.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.00 THRU"]);
    assert_eq!(c["callout"]["unlike"], 1, "{c}");
    // Centres 3 apart, less than the diameter 6: the bores merge into one slot. No two Ø6 holes.
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 3}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("run into each other")), "{c}");
}

/// Two bores of radius 3 whose axes are 3 apart run into each other whichever way the second lies.
/// A point of the first bore's rim at the angle `a` from the second's direction is
/// sqrt(18 - 18 cos a) from the second's axis, so the second takes the rim's face away where that is
/// under 3: within 60°, so at most two of four places a quarter turn apart. The callout looked at one
/// place, where a triangle of the display mesh lay, and with that place taken it read "a later
/// feature moved or covered the face the hole starts on" (#42580).
#[test]
fn a_copy_that_merges_with_the_hole_is_named_whichever_way_it_lies() {
    use cad_geom::det::DetMath;
    for degrees in (0..360).step_by(30) {
        let a = f64::from(degrees).to_radians();
        let mut s = crate::session();
        plate_with_hole(&mut s);
        let along = json!([a.det_cos(), a.det_sin(), 0]);
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": along, "count1": 2, "spacing1": 3}));
        let c = callout(&mut s, "H");
        assert_eq!(c["status"], "failed", "{degrees}: {c}");
        assert!(c["reason"].as_str().is_some_and(|r| r.contains("run into each other")), "{degrees}: {c}");
    }
}

#[test]
fn blind_copies_with_a_counterbore_or_a_countersink_count() {
    // A Ø6.6 hole 15 deep with a Ø11 x 6.8 counterbore from the top of a 40 mm block, patterned
    // 3 times 30 apart from x = 15: x = 15, 45, 75, all inside the 100 mm block and its margin.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "name": "Block"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 30, 40], "diameter": 6.6, "depth": 15, "type": "counterbore", "cb_diameter": 11, "cb_depth": 6.8, "name": "CB"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["CB"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}));
    let c = callout(&mut s, "CB");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["3× ⌀6.60 ↧ 15.00", "⌴ ⌀11.00 ↧ 6.80"]);
}

#[test]
fn many_blind_copies_read_in_a_pattern_of_two_hundred() {
    // 200 blind holes 10 apart, each Ø6 and 5 deep, every one inside the plate.
    let n = 200usize;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10.0 * n as f64 + 20.0, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "name": "H"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": n, "spacing1": 10}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), [format!("{n}× ⌀6.00 ↧ 5.00")]);
}

#[test]
fn through_copies_whose_rims_are_not_circles_count() {
    // Radial through holes in an R20 cylinder of axis Z, turned about it: each copy is the same cut
    // turned about the cylinder's own axis. Three at 120 degrees are three bores; four at 90 degrees
    // are two, as the copies at 0 and 180 are one coaxial bore and so are those at 90 and 270.
    for (count, expected) in [(3, "3× ⌀6.00 THRU"), (4, "2× ⌀6.00 THRU")] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
        run(&mut s, "solid.hole", json!({"position": [20, 0, 25], "diameter": 6, "name": "Radial"}));
        run(&mut s, "solid.pattern.circular", json!({"features": ["Radial"], "axis": "Z", "count": count}));
        let c = callout(&mut s, "Radial");
        assert_eq!(c["status"], "resolved", "{count}: {c}");
        assert_eq!(lines(&c), [expected], "{count}: {c}");
        assert!(c["callout"]["unlike"].is_null(), "{count}: {c}");
    }
    // A radial through hole in an R20 cylinder of axis Z: both rims lie on the cylinder, so neither is
    // a circle. Three copies 15 apart along Z (more than the diameter 6) are three bores.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 10], "diameter": 6, "name": "Radial"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Radial"], "dir1": [0, 0, 1], "count1": 3, "spacing1": 15}));
    let c = callout(&mut s, "Radial");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["3× ⌀6.00 THRU"], "{c}");
    // A through hole tilted in a flat plate: both rims are ellipses. The copies are 20 apart along
    // x, past the diameter 6 and inside the plate (x from -50 to 50).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "direction": [0.3, 0, -1], "name": "T"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["T"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    assert_eq!(lines(&callout(&mut s, "T")), ["3× ⌀6.00 THRU"]);
    // A vertical through hole 8 off the axis of a horizontal cylinder (axis X, R20): its rims lie
    // on the cylinder and are no circles. The copies are 25 apart along the cylinder's axis.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 100, "axis": [1, 0, 0], "base": [0, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": [20, 8, 18.330302779823362], "diameter": 4, "direction": [0, 0, -1], "name": "OffT"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["OffT"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    assert_eq!(lines(&callout(&mut s, "OffT")), ["3× ⌀4.00 THRU"]);
}

#[test]
fn blind_copies_on_a_cone_side_all_count_at_any_pattern_angle() {
    // The cone is R20 at z = 0 and R5 at z = 30, so its side is at radius 20 - z / 2 = 12 at z = 16.
    // A Ø4 hole 6 deep from there has its floor at z = 10. A pattern about the cone's own axis turns
    // the hole about the cone's axis of symmetry: every copy is the same cut on the same surface.
    for (count, angle, expected) in
        [(2, Some("120 deg"), "2× ⌀4.00 ↧ 6.00"), (2, Some("90 deg"), "2× ⌀4.00 ↧ 6.00"), (3, None, "3× ⌀4.00 ↧ 6.00"), (6, None, "6× ⌀4.00 ↧ 6.00")]
    {
        let mut s = crate::session();
        run(&mut s, "solid.cone", json!({"radius": 20, "top_radius": 5, "height": 30, "body_name": "Cone"}));
        run(&mut s, "solid.hole", json!({"position": [12, 0, 16], "diameter": 4, "depth": 6, "direction": [0, 0, -1], "name": "Cn"}));
        let mut p = json!({"features": ["Cn"], "axis": "Z", "count": count});
        if let Some(a) = angle {
            p["angle"] = json!(a);
        }
        run(&mut s, "solid.pattern.circular", p);
        let c = callout(&mut s, "Cn");
        assert_eq!(c["status"], "resolved", "{count} {angle:?}: {c}");
        assert_eq!(lines(&c), [expected], "{count} {angle:?}: {c}");
    }
}

#[test]
fn parallel_blind_bores_that_never_meet_along_their_axes_are_two_holes() {
    // Turn the hole 180 degrees about the line along Y through x = -38.5, z = 0. The copy is drilled
    // up from the bottom face z = -8 at x = -37, 3 from the hole's axis and parallel to it, 5 deep.
    // The circles overlap in plan (3 < 6) but the bores' stretches of the axis (z 3..8 and -8..-3)
    // are 6 apart, with material between: two blind Ø6 holes of one depth.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 16, "corner": [-50, 0, -8], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "name": "H"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["H"], "axis": {"origin": [-38.5, 0, 0], "dir": [0, 1, 0]}, "count": 2}));
    assert!(!solid_at(&s, -37.0, 15.0, -6.0));
    assert!(solid_at(&s, -38.5, 15.0, 0.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["2× ⌀6.00 ↧ 5.00"]);
}

#[test]
fn counterbores_that_run_together_or_break_out_are_not_whole_holes() {
    // A Ø6.6 hole 15 deep with a Ø11 x 6.8 counterbore from the top of a 100 x 60 x 40 block.
    let part = |spacing: f64| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "name": "Block"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [15, 30, 40], "diameter": 6.6, "depth": 15, "type": "counterbore", "cb_diameter": 11, "cb_depth": 6.8, "name": "CB"}),
        );
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["CB"], "dir1": [1, 0, 0], "count1": 2, "spacing1": spacing}));
        s
    };
    // Nothing touches at 12: the counterbores (Ø11) are 12 - 11 = 1 apart.
    let mut s = part(12.0);
    let c = callout(&mut s, "CB");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["2× ⌀6.60 ↧ 15.00", "⌴ ⌀11.00 ↧ 6.80"]);
    assert!(c["callout"]["unlike"].is_null(), "{c}");
    // At 10 the counterbores overlap by 1, the holes (10 > 6.6) do not: one recess, no two holes.
    let mut s = part(10.0);
    let c = callout(&mut s, "CB");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("run into each other")), "{c}");
    // At 80 the copy at x = 95 has its hole inside the block (95 + 3.3 = 98.3 < 100) but its
    // counterbore (95 + 5.5 = 100.5) through the block's end: it is notched, so it is not alike.
    let mut s = part(80.0);
    assert!(!solid_at(&s, 99.8, 30.0, 38.0));
    let c = callout(&mut s, "CB");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.60 ↧ 15.00", "⌴ ⌀11.00 ↧ 6.80"]);
    assert_eq!(c["callout"]["unlike"], 1, "{c}");
}

#[test]
fn countersinks_that_run_together_or_break_out_are_not_whole_holes() {
    // A Ø6.6 hole 15 deep with a Ø11 x 90° countersink from the top of a 100 x 60 x 40 block.
    let part = |spacing: f64| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "name": "Block"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [15, 30, 40], "diameter": 6.6, "depth": 15, "type": "countersink", "cs_diameter": 11, "cs_angle": "90 deg", "name": "CS"}),
        );
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["CS"], "dir1": [1, 0, 0], "count1": 2, "spacing1": spacing}));
        s
    };
    // At 12 nothing touches: the countersinks (Ø11) are 12 - 11 = 1 apart.
    let mut s = part(12.0);
    let c = callout(&mut s, "CS");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["2× ⌀6.60 ↧ 15.00", "⌵ ⌀11.00 × 90°"]);
    assert!(c["callout"]["unlike"].is_null(), "{c}");
    // At 9 the countersinks overlap by 11 - 9 = 2 at the top, the holes (9 > 6.6) do not: air
    // between them at the top, material lower down. One recess, no two holes.
    let mut s = part(9.0);
    assert!(!solid_at(&s, 19.5, 30.0, 39.9));
    assert!(solid_at(&s, 19.5, 30.0, 38.0));
    let c = callout(&mut s, "CS");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("run into each other")), "{c}");
    // At 81.5 the copy at x = 96.5 has its hole inside the block (96.5 + 3.3 = 99.8 < 100) but its
    // countersink (96.5 + 5.5 = 102) through the block's end: it is notched, so it is not alike.
    let mut s = part(81.5);
    assert!(!solid_at(&s, 99.9, 30.0, 39.9));
    assert!(solid_at(&s, 99.9, 30.0, 30.0));
    let c = callout(&mut s, "CS");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.60 ↧ 15.00", "⌵ ⌀11.00 × 90°"]);
    assert_eq!(c["callout"]["unlike"], 1, "{c}");
}

#[test]
fn a_through_copy_notched_by_an_end_not_along_its_axis_is_unlike() {
    // A plate 8 thick (y 0..30) whose end slopes, seen from the side, from x = `bottom` at z = 0 to
    // x = `top` at z = 8; a Ø6 through hole at x = -40 and its copy 85.5 along at x = 45.5, which
    // spans x 42.5..48.5. The end is at most at x = 48, so the copy's far side is past it at every
    // height and its near side (42.5 < 43) in the plate: it notches the end over the plate's whole
    // thickness, its wall open from top to bottom with no edge along its axis. Either way the end
    // slopes, the copy is no Ø6 hole.
    for (bottom, top) in [(48, 43), (43, 48)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
        run(&mut s, "sketch.line", json!({"points": [[-50, 0], [bottom, 0], [top, 8], [-50, 8]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 30, "name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "name": "H"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 85.5}));
        for z in [0.2, 4.0, 7.8] {
            assert!(!solid_at(&s, 48.55, 15.0, z), "{bottom} {top} {z}");
        }
        assert!(solid_at(&s, 42.4, 15.0, if bottom > top { 7.8 } else { 0.2 }), "{bottom} {top}");
        let c = callout(&mut s, "H");
        assert_eq!(c["status"], "resolved", "{bottom} {top}: {c}");
        assert_eq!(lines(&c), ["⌀6.00 THRU"], "{bottom} {top}: {c}");
        assert_eq!(c["callout"]["unlike"], 1, "{bottom} {top}: {c}");
    }
    // A round end: a cylinder of radius 3.5 along Y, its axis at x = 50, z = 4, joined to the end of
    // a 100 x 30 x 8 plate, reaches x = 53.5 at most. The copy at -40 + 92 = 52 spans 49..55: past the
    // round end at every height (55 > 53.5), its near side (49 < 50) in the plate.
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3.5, "height": 30, "axis": [0, 1, 0], "base": [50, 0, 4], "operation": "join", "targets": ["Plate"]}),
    );
    assert!(solid_at(&s, 53.0, 15.0, 4.0));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 92}));
    assert!(!solid_at(&s, 53.0, 15.0, 4.0));
    assert!(solid_at(&s, 48.9, 15.0, 4.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["⌀6.00 THRU"], "{c}");
    assert_eq!(c["callout"]["unlike"], 1, "{c}");
}

#[test]
fn copies_tangent_to_the_hole_read_one_way_across_the_tolerance_band() {
    // Two Ø6 bores 6 apart touch along a line. Within 1e-6 of that (relative) they run into each
    // other and are refused for it; 1e-5 past it they are two holes.
    for spacing in [5.99999, 5.9999999, 6.0, 6.0000001] {
        let mut s = crate::session();
        plate_with_hole(&mut s);
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": spacing}));
        let c = callout(&mut s, "H");
        assert_eq!(c["status"], "failed", "through {spacing}: {c}");
        assert!(c["reason"].as_str().is_some_and(|r| r.contains("run into each other")), "through {spacing}: {c}");
    }
    let blind = |spacing: f64| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "name": "H"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": spacing}));
        callout(&mut s, "H")
    };
    for spacing in [5.99999, 6.0, 6.0000001] {
        let c = blind(spacing);
        assert_eq!(c["status"], "failed", "blind {spacing}: {c}");
        assert!(c["reason"].as_str().is_some_and(|r| r.contains("run into each other")), "blind {spacing}: {c}");
    }
    let spacing = 6.00001;
    let c = blind(spacing);
    assert_eq!(lines(&c), ["2× ⌀6.00 ↧ 5.00"], "blind {spacing}: {c}");
    let mut s = crate::session();
    plate_with_hole(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 6.00001}));
    assert_eq!(lines(&callout(&mut s, "H")), ["2× ⌀6.00 THRU"]);
}

#[test]
fn a_copy_that_continues_the_hole_down_its_own_axis_is_refused_for_what_it_is() {
    // The copy is drilled from where the hole ends, on its axis: the pattern's one copy starts on the
    // hole's floor and is 5 deeper, so the part has one hole 10 deep whose floor is named for the
    // copy, and the hole has no floor of its own. A callout of 5 deep, or through, would be wrong; it
    // fails and says why.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 40, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 40], "diameter": 6, "depth": 5, "name": "H"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [0, 0, -1], "count1": 2, "spacing1": 10}));
    assert!(!solid_at(&s, -40.0, 15.0, 31.0));
    assert!(solid_at(&s, -40.0, 15.0, 29.0));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    assert!(c["reason"].as_str().is_some_and(|r| r.contains("joined it to another bore")), "{c}");
}

#[test]
fn a_copy_inside_the_holes_own_bore_still_drills_on_from_the_floor() {
    // The pattern goes down the hole's own axis with a spacing of 3, less than the 5 depth: the copy's
    // spot is in the void of the hole's bore, 3 below its mouth. It is drilled on from the floor, as
    // when the spacing is 10, so the part has one bore 10 deep and the copy does not vanish.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 40, "corner": [-50, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 40], "diameter": 6, "depth": 5, "name": "H"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [0, 0, -1], "count1": 2, "spacing1": 3}));
    assert!(!solid_at(&s, -40.0, 15.0, 31.0));
    assert!(solid_at(&s, -40.0, 15.0, 29.0));
}

#[test]
fn a_copy_inside_the_bore_of_a_hole_from_an_offset_plane_drills_on_from_the_floor() {
    // As above, but the hole is from a sketch point on an offset plane level with the top face, where a
    // spot inside the part is not moved back to the surface. The copy's spot, 3 below the mouth, is in
    // the void of the bore: it drills on from the floor (35 to 30), so the bore is 40 to 30.
    for spacing in [3.0_f64, 5.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 40, "corner": [-50, 0, 0], "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "Pts"}));
        run(&mut s, "sketch.point", json!({"point": [-40, 15], "id": "p1"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["p1"], "diameter": 6, "depth": 5, "name": "H"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [0, 0, -1], "count1": 2, "spacing1": spacing}));
        assert!(!solid_at(&s, -40.0, 15.0, 31.0) && !solid_at(&s, -40.0, 15.0, 36.0), "spacing {spacing}");
        assert!(solid_at(&s, -40.0, 15.0, 29.0), "spacing {spacing}");
    }
}

#[test]
fn blind_copies_in_a_torus_read_their_depth_from_the_tube() {
    // A torus of major radius 20 and minor 6 about Z. The hole is at (20, 0): its axis meets the tube
    // at the top, z = 6, and the hole is 4 deep, its floor at z = 2. The copy is 7 along Y, where the
    // axis is 20.0 + 1.1896 from the torus's axis (the square root of 20^2 + 7^2 = 21.1896) and meets
    // the tube at z = sqrt(6^2 - 1.1896^2) = 5.8809: the copy is drilled 4 below that, to 1.8809 (the
    // floor of the copy is there in the model). Both are 4 deep below their own start faces.
    // Moved 5 or 9 along Y in place of 7, the same working gives the floor 4 below the tube there.
    for k in [5.0_f64, 7.0, 9.0] {
        let mut s = crate::session();
        run(&mut s, "solid.torus", json!({"major": 20, "minor": 6, "center": [0, 0, 0], "body_name": "Ring"}));
        run(&mut s, "solid.hole", json!({"position": [20, 0, 6], "diameter": 3, "depth": 4, "direction": [0, 0, -1], "name": "Tor"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Tor"], "dir1": [0, 1, 0], "count1": 2, "spacing1": k}));
        let off = (400.0 + k * k).sqrt() - 20.0;
        let floor = (36.0 - off * off).sqrt() - 4.0;
        assert!(solid_at(&s, 20.0, k, floor - 0.05), "moved {k}");
        assert!(!solid_at(&s, 20.0, k, floor + 0.05), "moved {k}");
        let c = callout(&mut s, "Tor");
        assert_eq!(c["status"], "resolved", "moved {k}: {c}");
        assert_eq!(lines(&c), ["2× ⌀3.00 ↧ 4.00"], "moved {k}: {c}");
    }
}

#[test]
fn a_copy_with_its_rim_on_two_faces_is_unlike_and_the_others_count() {
    // The top end edge (x = 50, z = 8) is chamfered 3, so the chamfer runs from x = 47 to 50. The
    // copy at x = -40 + 4 * 21.5 = 46 spans x 43..49: its rim lies on the top face and on the chamfer,
    // so it is not 5 deep below one start face. The copies at -40, -18.5, 3 and 24.5 are plain.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[50, 15, 8]], "distance": 3, "body": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "name": "H"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 5, "spacing1": 21.5}));
    let c = callout(&mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    assert_eq!(lines(&c), ["4× ⌀6.00 ↧ 5.00"]);
    assert_eq!(c["callout"]["unlike"], 1, "{c}");
}

/// The times are the thread's CPU time. Idle, the wall-clock ratio is 4.5 to 6; beside 60 busy
/// processes, with the best of five readings taken in turn, it still reached 16.5 against the
/// bound of 9, in 3 runs of 8.
#[test]
fn reading_blind_copies_takes_time_in_proportion_to_their_number() {
    use std::time::Duration;
    // A plate with `n` blind copies of one hole.
    let plate = |n: usize| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 10.0 * n as f64 + 20.0, "width": 30, "height": 8, "corner": [-50, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [-40, 15, 8], "diameter": 6, "depth": 5, "name": "H"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": n, "spacing1": 10}));
        s
    };
    let read = |s: &mut Session, n: usize| {
        let t = solidcraft_testkit::CpuClock::start();
        let c = callout(s, "H");
        let took = t.elapsed();
        assert_eq!(lines(&c), [format!("{n}× ⌀6.00 ↧ 5.00")], "{c}");
        took
    };
    // Each callout's best time over five rounds, the two read in turn in each round.
    let (mut s_few, mut s_many) = (plate(100), plate(400));
    let (mut few, mut many) = (Duration::MAX, Duration::MAX);
    for _ in 0..5 {
        few = few.min(read(&mut s_few, 100));
        many = many.min(read(&mut s_many, 400));
    }
    let (few, many) = (few.as_secs_f64(), many.as_secs_f64());
    // Four times the copies: in proportion that is about 4 times as long, with the square about 16.
    // The bound 9 is between them, with room for fixed costs and noise.
    assert!(many < 9.0 * few, "100 copies took {few} s, 400 took {many} s");
}

// Material a later Join adds to a hole's own body can stay a separate lump of the join's result
// (a plug meeting a countersink's cone along one circle): the hole faces are in the other lump.
// A body of its own (operation new) never closes another body's hole. Which is which comes from
// the model's lineage (the lump a join split off the hole's body), never from a name or a point.

/// A 60 x 30 x 8 plate named Plate with a Ø6 hole through it at (15, 15), at the top face z = 8:
/// plain, or countersunk (Ø12 at the top, 90 degrees, so the cone is r = z - 2 for z 5..8).
fn plate_with_hole_form(s: &mut Session, countersunk: bool) {
    run(s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    let mut hole = json!({"position": [15, 15, 8], "diameter": 6, "name": "H"});
    if countersunk {
        hole["type"] = json!("countersink");
        hole["cs_diameter"] = json!(12);
        hole["cs_angle"] = json!("90 deg");
    }
    run(s, "solid.hole", hole);
    let read = lines(&callout(s, "H"));
    assert_eq!(read[0], "⌀6.00 THRU", "the hole reads through before anything is added: {read:?}");
}

/// A cylinder of diameter `d` on the hole's axis from `z` up `height`, with `operation`.
fn cylinder_on_axis(s: &mut Session, d: f64, z: f64, height: f64, operation: &str, body_name: Option<&str>) {
    let mut p = json!({"base": [15, 15, z], "axis": [0, 0, 1], "diameter": d, "height": height, "operation": operation});
    if let Some(n) = body_name {
        p["body_name"] = json!(n);
    }
    run(s, "solid.cylinder", p);
}

fn assert_closed(label: &str, c: &Value) {
    assert_eq!(c["status"], "failed", "{label}: the hole is closed by material of its own body: {c}");
    assert!(!c["reason"].as_str().unwrap_or_default().is_empty(), "{label}: a failure says why: {c}");
}

fn assert_through(label: &str, c: &Value) {
    assert_eq!(c["status"], "resolved", "{label}: {c}");
    assert_eq!(lines(&c.clone())[0], "⌀6.00 THRU", "{label}: {c}");
}

#[test]
fn a_join_plug_that_stays_a_separate_lump_closes_a_countersunk_hole() {
    // The plug is z 7..8, r = 5. The cone at z = 7 has r = 5: the plug meets the plate along that one
    // circle only (its sides are inside the cavity, r < cone radius), so the join leaves it a lump of
    // its own. It fills the hole's mouth on the axis (the point 0.004 below z = 8 is inside it).
    let mut s = crate::session();
    plate_with_hole_form(&mut s, true);
    cylinder_on_axis(&mut s, 10.0, 7.0, 1.0, "join", None);
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "the join leaves the plug as a second body: {names:?}");
    assert_closed("countersink + join plug ⌀10", &callout(&mut s, "H"));
}

#[test]
fn a_body_of_its_own_never_closes_another_bodys_hole() {
    // Operation new makes a body of its own: a plug, a cover over the mouth, a screw with its shank in
    // the bore (Ø5 in Ø6) and a thin pin. The plate keeps its through hole, as without them.
    for countersunk in [true, false] {
        let kind = if countersunk { "countersink" } else { "plain" };
        for (label, make) in
            [("plug", (10.0, 7.0, 1.0)), ("plug in the bore", (6.0, 5.0, 3.0)), ("screw shank", (5.0, -4.0, 14.0)), ("pin", (1.0, -4.0, 14.0))]
        {
            let mut s = crate::session();
            plate_with_hole_form(&mut s, countersunk);
            cylinder_on_axis(&mut s, make.0, make.1, make.2, "new", Some("Part"));
            assert_through(&format!("{kind} {label}"), &callout(&mut s, "H"));
        }
        // A cover: a 20 x 20 x 1 box lying on the top face across the mouth.
        let mut s = crate::session();
        plate_with_hole_form(&mut s, countersunk);
        run(&mut s, "solid.box", json!({"corner": [5, 5, 8], "length": 20, "width": 20, "height": 1, "operation": "new", "body_name": "Cover"}));
        assert_through(&format!("{kind} cover"), &callout(&mut s, "H"));
    }
}

#[test]
fn join_plugs_of_every_size_close_countersunk_and_plain_holes() {
    // The plug is z 7..8 on the axis, so the point just inside the mouth (z = 7.996) is in it, for
    // every diameter, and nothing of it is left open on the axis: the hole is closed, whether the join
    // merged the plug into the plate or left it a lump. By size, on the countersink (cone r = z - 2):
    // Ø8 (r 4 < 5, the cone's r at z = 7) floats clear of the plate; Ø10 meets the cone along a circle;
    // Ø11 and Ø12 overlap the plate's material between the cone and the plug's rim. On the plain Ø6
    // hole all four overlap the plate (r > 3) and also fill the bore's top 1 mm.
    for countersunk in [true, false] {
        for d in [8.0, 10.0, 11.0, 12.0] {
            let mut s = crate::session();
            plate_with_hole_form(&mut s, countersunk);
            cylinder_on_axis(&mut s, d, 7.0, 1.0, "join", None);
            assert_closed(&format!("countersunk {countersunk}, plug ⌀{d}"), &callout(&mut s, "H"));
        }
    }
}

#[test]
fn a_later_cut_that_reopens_the_mouth_reads_through_again() {
    // What reopens the mouth is derived from the geometry. On the countersink (cone r = z - 2, so
    // r >= 5 for z in 7..8) a ring of the plug left by a Ø6 cut (r 3..d/2) lies inside the cone: still
    // material in the hole's way. A cut of the plug's own size (z 7..9, d <= 10: inside the cone, so it
    // takes the plug and nothing of the plate) leaves the countersink as it was. On the plain hole
    // (r = 3 all the way) the Ø6 cut leaves a ring (r 3..4) outside the bore: the bore is open.
    for (countersunk, d, cut) in [(true, 10.0, 10.0), (true, 8.0, 8.0), (false, 8.0, 6.0)] {
        let mut s = crate::session();
        plate_with_hole_form(&mut s, countersunk);
        cylinder_on_axis(&mut s, d, 7.0, 1.0, "join", None);
        assert_closed(&format!("countersunk {countersunk}, plug ⌀{d}, before the cut"), &callout(&mut s, "H"));
        if countersunk {
            cylinder_on_axis(&mut s, cut, 7.0, 2.0, "cut", None);
        } else {
            cylinder_on_axis(&mut s, cut, -1.0, 12.0, "cut", None);
        }
        assert!(!solid_at(&s, 15.0, 15.0, 7.5) && !solid_at(&s, 15.0, 15.0, 4.0), "the axis is open");
        assert_through(&format!("countersunk {countersunk}, plug ⌀{d}, after the cut"), &callout(&mut s, "H"));
    }
}

#[test]
fn the_closed_case_survives_undo_redo_and_reopening() {
    let mut s = crate::session();
    plate_with_hole_form(&mut s, true);
    cylinder_on_axis(&mut s, 10.0, 7.0, 1.0, "join", None);
    assert_closed("joined", &callout(&mut s, "H"));
    run(&mut s, "edit.undo", json!({}));
    assert_through("undone", &callout(&mut s, "H"));
    run(&mut s, "edit.redo", json!({}));
    assert_closed("redone", &callout(&mut s, "H"));
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert_closed("reopened", &callout(&mut reopened, "H"));
    // Opened with the model the file keeps, not evaluated again: the lump still says which body
    // the join split it off.
    let saved = s.model.saved(&s.doc).expect("the model is kept");
    let bytes = crate::io::write_design_container_with_cache(&s.doc, crate::io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let (doc, cache) = crate::io::read_design_with_model(&bytes).unwrap();
    let mut reopened = Session::opened(doc, cache.as_ref());
    assert_eq!(reopened.model.last_recomputed, 0, "the saved model is taken as it is");
    assert_closed("reopened with its saved model", &callout(&mut reopened, "H"));
}

#[test]
fn which_lump_closes_the_hole_does_not_depend_on_any_body_name() {
    // The lump the join split off is renamed: still closed.
    let mut s = crate::session();
    plate_with_hole_form(&mut s, true);
    cylinder_on_axis(&mut s, 10.0, 7.0, 1.0, "join", None);
    let lump = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Plate").unwrap_or_default();
    run(&mut s, "body.rename", json!({"body": lump, "name": "Stopper"}));
    assert!(s.model.state().bodies.iter().any(|b| b.name == "Stopper"));
    assert_closed("renamed lump", &callout(&mut s, "H"));
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert_closed("renamed lump, reopened", &callout(&mut reopened, "H"));
    // A body of its own named like a split-off lump ("Plate (1)") closes nothing.
    for countersunk in [true, false] {
        let mut s = crate::session();
        plate_with_hole_form(&mut s, countersunk);
        cylinder_on_axis(&mut s, 10.0, 7.0, 1.0, "new", Some("Plate (1)"));
        assert!(s.model.state().bodies.iter().any(|b| b.name == "Plate (1)"));
        assert_through(&format!("new body named Plate (1), countersunk {countersunk}"), &callout(&mut s, "H"));
    }
}

/// The callout of `feature` read with the exact pre-check of the hole's space off and then on:
/// both must say the same, whatever the model. Also the boolean time of the second read, which is
/// nothing when the pre-check proved the space clear.
fn same_with_and_without_the_prefilter(label: &str, s: &mut Session, feature: &str) -> (Value, f64) {
    let full = solidcraft_doc::drawing::hole_callout::without_space_prefilter(|| callout(s, feature));
    let (fast, kernel) = solidcraft_kernel::profile::capture(|| callout(s, feature));
    assert_eq!(fast, full, "{label}: the pre-check changed the answer");
    (fast, kernel.boolean_ms)
}

#[test]
fn sixty_four_open_holes_after_a_far_join_measure_no_hole_space() {
    // An 800 x 100 x 10 plate with 64 open Ø6 through holes and a later join on the same body
    // (a 10 mm boss 2 high, nowhere near a hole): each callout used to cut the hole's whole
    // length out of the plate with a boolean to find nothing in it. Exact faces show the boss
    // and the plate's faces clear of every hole's space, so no boolean is made.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 800, "width": 100, "height": 10, "body_name": "Plate"}));
    for i in 0..8 {
        for j in 0..8 {
            let at = [50.0 + f64::from(i) * 95.0, 10.0 + f64::from(j) * 10.0, 10.0];
            run(&mut s, "solid.hole", json!({"position": at, "diameter": 6, "name": format!("T{i}_{j}")}));
        }
    }
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [400, 50, 10], "axis": [0, 0, 1], "diameter": 10, "height": 2, "operation": "join", "name": "Far", "targets": ["Plate"]}),
    );
    let (all, kernel) = solidcraft_kernel::profile::capture(|| {
        let mut read = Vec::new();
        for i in 0..8 {
            for j in 0..8 {
                read.push(callout(&mut s, &format!("T{i}_{j}")));
            }
        }
        read
    });
    for (k, c) in all.iter().enumerate() {
        assert_eq!(c["status"], "resolved", "hole {k}: {c}");
        assert_eq!(lines(c), ["⌀6.00 THRU"], "hole {k}: {c}");
    }
    assert_eq!(kernel.boolean_ms, 0.0, "no hole's space is cut out of the plate");
}

#[test]
fn the_space_prefilter_never_changes_what_a_callout_reads() {
    // Material near a Ø6 through hole (bore radius 3, its space 4 thousandths inside), from
    // well clear to well inside, on top of the plate, over the exit and as a thin web.
    // Whatever the pre-check decides, the answer is the full check's.
    let dists = [3.5, 3.0 + 1e-3, 3.0, 3.0 - 1e-6, 3.0 - 1e-4, 3.0 - 1e-3, 3.0 - 2e-3, 3.0 - 3e-3, 2.996, 2.996 - 1e-6, 2.99, 2.9, 2.0];
    for d in dists {
        let tops = [
            ("block on top", json!({"corner": [15.0 + d, 5, 8], "length": 10, "width": 20, "height": 3, "operation": "join"})),
            ("web on top", json!({"corner": [5, 15.0 + d, 8], "length": 20, "width": 0.2, "height": 3, "operation": "join"})),
            ("slab at the exit", json!({"corner": [15.0 + d, 0, -3], "length": 10, "width": 30, "height": 3, "operation": "join"})),
        ];
        for (what, p) in tops {
            let mut s = crate::session();
            through_plate(&mut s);
            run(&mut s, "solid.box", p);
            let (c, ms) = same_with_and_without_the_prefilter(&format!("{what} at {d}"), &mut s, "H");
            if d >= 3.0 {
                assert_eq!(lines(&c), ["⌀6.00 THRU"], "{what} at {d}: {c}");
            }
            if d >= 3.0 + 1e-3 {
                assert_eq!(ms, 0.0, "{what} at {d} is proved clear without a boolean: {c}");
            }
            if d <= 2.9 {
                assert_eq!(c["status"], "failed", "{what} at {d}: {c}");
                assert!(ms > 0.0, "{what} at {d} is measured: {c}");
            }
        }
    }
}

#[test]
fn the_space_prefilter_measures_what_it_cannot_place() {
    let mut s = crate::session();
    through_plate(&mut s);
    // A boss tangent to the bore from outside, standing on the plate: clear, and proved so.
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [21, 15, 8], "axis": [0, 0, 1], "diameter": 6, "height": 3, "operation": "join", "targets": ["Plate"]}),
    );
    let (c, ms) = same_with_and_without_the_prefilter("a boss tangent to the bore", &mut s, "H");
    assert_eq!(lines(&c), ["⌀6.00 THRU"], "{c}");
    assert_eq!(ms, 0.0, "{c}");
    // Plugs across the mouth, in the bore and at the exit: never skipped, same answer.
    for (z0, h) in [(7.0, 2.0), (7.9, 0.3), (4.0, 1.0), (0.0, 1.0)] {
        let mut s = crate::session();
        through_plate(&mut s);
        cylinder_on_axis(&mut s, 6.0, z0, h, "join", None);
        let (c, _) = same_with_and_without_the_prefilter(&format!("plug {z0}+{h}"), &mut s, "H");
        assert_eq!(c["status"], "failed", "plug {z0}+{h}: {c}");
    }
    // A hole turned off the axes of the model, one slanted through the plate, and a plate
    // turned with the hole in it, each with material far from the hole joined to it.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 8], "diameter": 6, "direction": [0.3, 0, -1], "name": "H"}));
    run(&mut s, "solid.box", json!({"corner": [50, 0, 8], "length": 5, "width": 5, "height": 5, "operation": "join"}));
    let (c, _) = same_with_and_without_the_prefilter("a slanted hole", &mut s, "H");
    assert_eq!(c["status"], "resolved", "{c}");
    for near in [false, true] {
        let mut s = crate::session();
        through_plate(&mut s);
        let corner = if near { [15.0 + 2.9, 10.0, 8.0] } else { [50.0, 0.0, 8.0] };
        run(&mut s, "solid.box", json!({"corner": corner, "length": 5, "width": 5, "height": 5, "operation": "join"}));
        run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 1, 0], "angle": "30 deg"}));
        let (c, ms) = same_with_and_without_the_prefilter(&format!("a turned plate, material near: {near}"), &mut s, "H");
        assert_eq!(c["status"], if near { "failed" } else { "resolved" }, "{c}");
        if !near {
            assert_eq!(ms, 0.0, "a turned plate is placed by its own geometry: {c}");
        }
    }
    // A far plate in the hole's line, and a hole through two plates.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 2, "corner": [0, 0, 98], "body_name": "Near"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 2, "corner": [0, 0, 38], "body_name": "Far"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 100], "diameter": 6, "name": "H"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 100], "length": 5, "width": 5, "height": 2, "operation": "join", "targets": ["Near"]}));
    let (c, _) = same_with_and_without_the_prefilter("two plates", &mut s, "H");
    assert_eq!(lines(&c), ["⌀6.00 THRU"], "{c}");
    run(&mut s, "solid.box", json!({"corner": [16, 10, 38], "length": 10, "width": 10, "height": 2, "operation": "join", "targets": ["Far"]}));
    let (c, _) = same_with_and_without_the_prefilter("two plates, the far one part filled", &mut s, "H");
    assert_eq!(c["status"], "failed", "{c}");
    // Counterbore, countersink and a lump the join left of its own.
    for countersunk in [false, true] {
        for (d, z) in [(10.0, 7.0), (14.0, 3.0)] {
            let mut s = crate::session();
            plate_with_hole_form(&mut s, countersunk);
            cylinder_on_axis(&mut s, d, z, 1.0, "join", None);
            same_with_and_without_the_prefilter(&format!("countersunk {countersunk}, plug ⌀{d} at {z}"), &mut s, "H");
        }
        let mut s = crate::session();
        plate_with_hole_form(&mut s, countersunk);
        run(&mut s, "solid.box", json!({"corner": [50, 0, 8], "length": 5, "width": 5, "height": 5, "operation": "join"}));
        let (c, ms) = same_with_and_without_the_prefilter(&format!("countersunk {countersunk}, far join"), &mut s, "H");
        assert_eq!(lines(&c)[0], "⌀6.00 THRU", "{c}");
        // The join's tool (x 50..55, y 0..5) is 36.4 from the hole's line at (15, 15) (its
        // nearest corner (50, 5): 35 and 10 off), far past the countersink's rim (6): its exact
        // box shows it put nothing in the hole's space, which is not measured.
        assert_eq!(ms, 0.0, "countersunk {countersunk}, far join: {c}");
        // A block 6.005 from the axis across the hole's line, inside the box test's reach (6 and
        // 2 thousandths of 1 + 6) but outside the countersink's space (6 less 7 thousandths).
        let mut s = crate::session();
        plate_with_hole_form(&mut s, countersunk);
        run(&mut s, "solid.box", json!({"corner": [21.005, 10, 8], "length": 5, "width": 10, "height": 5, "operation": "join"}));
        let (c, ms) = same_with_and_without_the_prefilter(&format!("countersunk {countersunk}, join beside the rim"), &mut s, "H");
        assert_eq!(lines(&c)[0], "⌀6.00 THRU", "{c}");
        if countersunk {
            assert!(ms > 0.0, "a countersink's space is measured: {c}");
        }
    }
}
