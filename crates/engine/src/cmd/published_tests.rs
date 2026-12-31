//! Published references (#44937): a bearing placed twice in a cartridge, the second one's seat
//! published by the cartridge as `Output`, and a spindle joined to that in the machine. The
//! expected places are worked out by hand from the two placements.

use serde_json::{Value, json};
use solidcraft_doc::joints::JointKind;
use solidcraft_doc::joints::published::PublishedSource;

use crate::Session;
use crate::schema::ParamCheck;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

#[track_caller]
fn refused(s: &mut Session, id: &str, p: Value, says: &[&str]) {
    let before = serde_json::to_value(&*s.doc).unwrap();
    let why = s.execute(id, &p).unwrap_err().to_string();
    for part in says {
        assert!(why.contains(part), "{part}: {why}");
    }
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{id} changed the design it refused");
}

fn session() -> Session {
    Session { param_check: ParamCheck::Strict, ..Session::default() }
}

fn component(s: &mut Session, name: &str, parent: &Value) -> (Value, Value) {
    let made = run(s, "component.create", json!({"name": name, "grounded": false, "parent": parent}));
    (made["component"].clone(), made["occurrence"].clone())
}

/// A 40 x 40 plate `height` thick with a bore of `radius` through it at (20, 20), as a component
/// that publishes its `Seat` (a frame at the top of the bore, x along +X), its `Face` (the top),
/// its `Line` (the bore's axis) and its `Bore` (the diameter).
fn bearing(s: &mut Session, name: &str, parent: &Value, height: f64, radius: f64) -> (Value, Value) {
    let (c, o) = component(s, name, parent);
    let body = format!("{name}Body");
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": height, "corner": [0, 0, 0], "operation": "new_body", "body_name": body}));
    run(
        s,
        "solid.cylinder",
        json!({"radius": radius, "height": height + 10.0, "base": [20, 20, -5], "axis": "Z", "operation": "cut", "targets": [body]}),
    );
    let bore = json!([20, 20, height]);
    run(s, "published.create", json!({"component": c, "name": "Seat", "origin": {"occurrence": o, "circle": bore, "x": [1, 0, 0]}}));
    run(s, "published.create", json!({"component": c, "name": "Face", "kind": "plane", "origin": {"occurrence": o, "face": [2, 2, height]}}));
    run(s, "published.create", json!({"component": c, "name": "Line", "kind": "axis", "origin": {"occurrence": o, "circle": bore}}));
    run(s, "published.create", json!({"component": c, "name": "Bore", "kind": "diameter", "origin": {"occurrence": o, "circle": bore}}));
    run(s, "component.activate", json!({"component": 0}));
    (c, o)
}

struct Machine {
    s: Session,
    bearing: Value,
    first: Value,
    second: Value,
    cartridge: Value,
    cartridge_at: Value,
    spindle_at: Value,
}

/// The second bearing is turned 90° about Z and moved 100 along X: (x, y, z) to (100 - y, x, z).
fn second_place() -> Value {
    json!([[0, -1, 0, 100], [1, 0, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])
}

/// The cartridge is turned 90° about X and moved 50 along Z: (x, y, z) to (x, -z, y + 50).
fn cartridge_place() -> Value {
    json!([[1, 0, 0, 0], [0, 0, -1, 0], [0, 1, 0, 50], [0, 0, 0, 1]])
}

fn move_to(s: &mut Session, occurrence: &Value, m: Value) {
    run(s, "occurrence.move", json!({"occurrence": occurrence, "to_matrix": m, "capture": true, "move_grounded": true}));
}

/// The cartridge with both bearings, `Output` published and the spindle as a part of its own.
fn machine() -> Machine {
    let mut s = session();
    let (cartridge, cartridge_at) = component(&mut s, "Cartridge", &json!(0));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (bearing, first) = bearing(&mut s, "Bearing", &cartridge, 10.0, 8.0);
    let second = run(&mut s, "occurrence.copy", json!({"component": bearing}))["occurrence"].clone();
    move_to(&mut s, &second, second_place());
    run(&mut s, "published.create", json!({"component": cartridge, "name": "Output", "from": {"occurrence": second, "published": "Seat"}}));
    move_to(&mut s, &cartridge_at, cartridge_place());
    run(&mut s, "occurrence.ground", json!({"occurrence": cartridge_at, "grounded": true}));
    let (_, spindle_at) = component(&mut s, "Spindle", &json!(0));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [0, 0, 0], "axis": "Z", "operation": "new_body", "body_name": "Shaft"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    Machine { s, bearing, first, second, cartridge, cartridge_at, spindle_at }
}

fn joined() -> Machine {
    let mut m = machine();
    let b = json!({"occurrence": m.spindle_at, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    let a = json!({"occurrence": m.cartridge_at, "published": "Output"});
    run(&mut m.s, "joint.create", json!({"name": "Spin", "type": "revolute", "a": a, "b": b, "flip": true, "limits": [[-30, 60]]}));
    m
}

fn world(s: &Session, occurrence: &Value) -> solidcraft_doc::Mat {
    solidcraft_doc::joints::occurrence_world(&s.doc, occurrence.as_u64().unwrap())
}

/// The spindle's origin, its z and its x in the world.
#[track_caller]
fn stands(m: &Machine, origin: [f64; 3], z: [f64; 3], x: [f64; 3]) {
    let w = world(&m.s, &m.spindle_at);
    for (column, want) in [(3, origin), (2, z), (0, x)] {
        for k in 0..3 {
            assert!((w[column][k] - want[k]).abs() < 1e-6, "column {column}: {:?}, not {want:?}", w[column]);
        }
    }
}

/// The bore's top (20, 20, 10) of the second bearing is (80, 20, 10) in the cartridge and
/// (80, -10, 70) in the machine; its z (0, 0, 1) becomes (0, -1, 0) and its x (0, 0, 1).
#[track_caller]
fn stands_on_the_second_bearing(m: &Machine) {
    stands(m, [80.0, -10.0, 70.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
}

fn reopen(m: &mut Machine) {
    let text = serde_json::to_string(&*m.s.doc).unwrap();
    let doc: solidcraft_doc::Document = serde_json::from_str(&text).unwrap();
    m.s = Session::opened(doc, None);
    m.s.param_check = ParamCheck::Strict;
    run(&mut m.s, "joint.solve", json!({}));
}

fn id_of(s: &Session, component: &Value, name: &str) -> u64 {
    let c = component.as_u64().unwrap();
    s.doc.assembly.published.iter().find(|r| r.component == c && r.name == name).unwrap().id
}

fn rows(s: &mut Session, p: Value) -> Vec<Value> {
    run(s, "published.list", p)["published"].as_array().unwrap().clone()
}

#[test]
fn a_joint_follows_a_reference_through_the_cartridge_with_each_placement_applied_once() {
    let m = joined();
    stands_on_the_second_bearing(&m);
    let j = &m.s.doc.assembly.joints[0];
    // The joint is on the cartridge and on the reference's id, not on the bearing or a name.
    assert_eq!((Some(j.a.occurrence), j.a.inside.as_slice()), (m.cartridge_at.as_u64(), &[][..]));
    assert_eq!(j.a.published, Some(id_of(&m.s, &m.cartridge, "Output")));
}

#[test]
fn renaming_reordering_moving_and_reopening_keep_the_joint_on_the_same_bearing() {
    let mut m = joined();
    let was = m.s.doc.assembly.joints[0].a.published;
    let seat = id_of(&m.s, &m.bearing, "Seat");
    run(&mut m.s, "published.rename", json!({"published": seat, "name": "Bearing face"}));
    run(&mut m.s, "occurrence.rename", json!({"occurrence": m.second, "name": "Front"}));
    run(&mut m.s, "component.rename", json!({"component": m.bearing, "name": "Roller"}));
    // The two bearings the other way round in the design's own list.
    m.s.doc_mut().occurrences.reverse();
    run(&mut m.s, "joint.solve", json!({}));
    stands_on_the_second_bearing(&m);
    reopen(&mut m);
    stands_on_the_second_bearing(&m);
    // The cartridge moves by (5, 6, 7), and the spindle goes with it once.
    move_to(&mut m.s, &m.cartridge_at.clone(), json!([[1, 0, 0, 5], [0, 0, -1, 6], [0, 1, 0, 57], [0, 0, 0, 1]]));
    stands(&m, [85.0, -4.0, 77.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
    // The first bearing is not the one it is on; the second one is.
    let (first, second) = (m.first.clone(), m.second.clone());
    move_to(&mut m.s, &first, json!([[1, 0, 0, -30], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]));
    stands(&m, [85.0, -4.0, 77.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
    // Moved 10 further along the cartridge's X.
    move_to(&mut m.s, &second, json!([[0, -1, 0, 110], [1, 0, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]));
    stands(&m, [95.0, -4.0, 77.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
    assert_eq!(m.s.doc.assembly.joints[0].a.published, was);
}

#[test]
fn a_change_in_the_bearing_moves_what_is_joined_to_the_cartridge() {
    let mut m = joined();
    let plate = m.s.doc.features.iter().find(|f| f.name.starts_with("Box")).map(|f| f.id).unwrap();
    // 4 mm thicker: the seat is at z = 14 in the bearing, so at y = -14 in the machine.
    run(&mut m.s, "timeline.edit", json!({"feature": plate, "set": {"height": 14}}));
    stands(&m, [80.0, -14.0, 70.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
}

#[test]
fn two_cartridges_each_carry_their_own_output() {
    let mut m = joined();
    let twin = run(&mut m.s, "occurrence.copy", json!({"component": m.cartridge}))["occurrence"].clone();
    move_to(&mut m.s, &twin, json!([[1, 0, 0, 0], [0, 1, 0, 200], [0, 0, 1, 0], [0, 0, 0, 1]]));
    refused(
        &mut m.s,
        "joint.create",
        json!({"type": "rigid", "a": {"published": "Output"}, "b": {"occurrence": m.spindle_at, "point": [0, 0, 0]}}),
        &["Cartridge", "more than once"],
    );
    let a = json!({"occurrence": twin, "published": "Output"});
    run(&mut m.s, "joint.edit", json!({"joint": "Spin", "a": a}));
    // (80, 20, 10) in this cartridge, which is only moved.
    stands(&m, [80.0, 220.0, 10.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
}

#[test]
fn a_reference_is_forwarded_through_several_levels() {
    let mut m = machine();
    let (head, head_at) = component(&mut m.s, "Head", &json!(0));
    run(&mut m.s, "component.activate", json!({"component": 0}));
    let inner = run(&mut m.s, "occurrence.copy", json!({"component": m.cartridge, "parent": head}))["occurrence"].clone();
    move_to(&mut m.s, &inner, cartridge_place());
    run(&mut m.s, "published.create", json!({"component": head, "name": "Nose", "from": {"occurrence": inner, "published": "Output"}}));
    // The head is moved 1000 along X.
    move_to(&mut m.s, &head_at, json!([[1, 0, 0, 1000], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]));
    run(&mut m.s, "occurrence.ground", json!({"occurrence": head_at, "grounded": true}));
    let b = json!({"occurrence": m.spindle_at, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    run(&mut m.s, "joint.create", json!({"type": "rigid", "a": {"occurrence": head_at, "published": "Nose"}, "b": b, "flip": true}));
    stands(&m, [1080.0, -10.0, 70.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
    let row = &rows(&mut m.s, json!({"occurrence": head_at}))[0];
    assert_eq!(row["source"]["path_names"], json!(["Cartridge:2", "Bearing:2"]));
}

#[test]
fn the_list_shows_what_is_published_with_its_kind_value_and_path() {
    let mut m = joined();
    let listed = rows(&mut m.s, json!({"component": m.bearing}));
    let kinds: Vec<(&str, &str)> = listed.iter().map(|r| (r["name"].as_str().unwrap(), r["kind"].as_str().unwrap())).collect();
    assert_eq!(kinds, [("Seat", "frame"), ("Face", "plane"), ("Line", "axis"), ("Bore", "diameter")]);
    assert_eq!((listed[3]["unit"].as_str(), listed[3]["value"].as_f64().map(|v| (v * 1e6).round() / 1e6)), (Some("mm"), Some(16.0)));
    assert!(listed.iter().take(3).all(|r| r["value"].is_null() && r["error"].is_null()), "{listed:?}");
    // For the cartridge as placed: only its own reference, where it is in the machine.
    let at = rows(&mut m.s, json!({"occurrence": m.cartridge_at}));
    assert_eq!(at.len(), 1);
    assert_eq!(at[0]["source"]["path_names"], json!(["Bearing:2"]));
    assert_eq!(at[0]["used_by"], json!(["joint Spin"]));
    let origin: Vec<f64> = at[0]["frame"]["origin"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap().round()).collect();
    assert_eq!(origin, [80.0, -10.0, 70.0]);
}

#[test]
fn show_selects_the_source_face_on_its_own_placement() {
    let mut m = joined();
    let shown = run(&mut m.s, "published.show", json!({"published": "Output"}));
    assert_eq!(shown["path"], json!([m.cartridge_at, m.second]));
    assert_eq!(shown["path_names"], json!(["Cartridge:1", "Bearing:2"]));
    let path = [m.cartridge_at.as_u64().unwrap(), m.second.as_u64().unwrap()];
    let bodies = m.s.occurrence_bodies(&path, false).unwrap();
    assert!(!m.s.selection.is_empty());
    for item in &m.s.selection {
        assert!(matches!(item, crate::Sel::Face { body, .. } if bodies.contains(body)), "{item:?} is not on {bodies:?}");
    }
}

#[test]
fn a_frame_needs_a_turn_and_each_kind_its_own_geometry() {
    let mut m = machine();
    let bearing = m.bearing.clone();
    let o = m.first.clone();
    let path = json!([m.cartridge_at, m.first]);
    // The first bearing's bore top is (20, -10, 70) in the machine.
    let circle = json!({"occurrence": o, "path": path, "circle": [20, -10, 70]});
    refused(&mut m.s, "published.create", json!({"component": bearing, "origin": circle}), &["turn about z"]);
    let point = json!({"occurrence": o, "path": path, "point": [20, -10, 70]});
    refused(&mut m.s, "published.create", json!({"component": bearing, "kind": "diameter", "origin": point}), &["round face"]);
    refused(&mut m.s, "published.create", json!({"component": bearing, "kind": "axis", "origin": point}), &["round face"]);
    refused(&mut m.s, "published.create", json!({"component": bearing, "name": "Seat", "kind": "axis", "origin": circle}), &["already publishes"]);
    // Geometry inside a subassembly is published by the part it is in first.
    refused(&mut m.s, "published.create", json!({"component": m.cartridge, "kind": "axis", "origin": circle}), &["Bearing", "forward it"]);
}

#[test]
fn a_joint_that_turns_takes_a_frame_only() {
    let mut m = machine();
    let b = json!({"occurrence": m.spindle_at, "face": [1, 0, 0]});
    let path = json!([m.cartridge_at, m.first]);
    for (name, says) in [("Line", "an axis"), ("Face", "a plane"), ("Bore", "a diameter")] {
        let a = json!({"occurrence": m.first, "path": path, "published": name});
        refused(&mut m.s, "joint.create", json!({"type": "revolute", "a": a, "b": b}), &[name, says]);
    }
    // A mate takes the plane, and the parts meet there.
    let a = json!({"occurrence": m.first, "path": path, "published": "Face"});
    run(&mut m.s, "assembly.constraint.create", json!({"type": "mate", "a": a, "b": b}));
    let w = world(&m.s, &m.spindle_at);
    // The bearing's top is y = -10, facing -y; the shaft's end faces it.
    assert!((w[3][1] + 10.0).abs() < 1e-6 && (w[2][1] + 1.0).abs() < 1e-6, "{w:?}");
    // It can't be made a hinge there afterwards.
    let id = m.s.doc.assembly.joints[0].id;
    refused(&mut m.s, "joint.edit", json!({"joint": id, "type": "revolute"}), &["Face", "a plane"]);
}

#[test]
fn a_reference_in_use_stays_and_a_gone_one_is_named() {
    let mut m = joined();
    let seat = id_of(&m.s, &m.bearing, "Seat");
    refused(&mut m.s, "published.delete", json!({"published": seat}), &["Seat", "joint Spin", "published reference Output"]);
    refused(&mut m.s, "published.delete", json!({"published": "Output"}), &["joint Spin"]);
    // The bearing it comes from is deleted: the joint stops, and says which reference.
    let before = world(&m.s, &m.spindle_at);
    run(&mut m.s, "selection.delete", json!({"occurrences": [m.second]}));
    let solved = run(&mut m.s, "joint.solve", json!({}));
    let why = solved["errors"][0]["why"].as_str().unwrap().to_string();
    assert!(why.contains("Output"), "{solved}");
    assert_eq!(world(&m.s, &m.spindle_at), before, "a lost reference moves nothing");
    // Put on the bearing that is left, the joint is back, with the limits it had.
    run(&mut m.s, "published.remap", json!({"published": "Output", "from": {"occurrence": m.first, "published": "Seat"}}));
    // (20, 20, 10) in the cartridge.
    stands(&m, [20.0, -10.0, 70.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(m.s.doc.assembly.joints[0].limits[0].is_some());
}

#[test]
fn a_circle_and_a_doubled_id_are_errors_that_name_the_reference() {
    let mut m = joined();
    // By command: the bearing can't forward what the cartridge around it publishes.
    let p = json!({"component": m.bearing, "from": {"occurrence": m.cartridge_at, "published": "Output"}});
    refused(&mut m.s, "published.create", p, &["circle"]);
    let output = id_of(&m.s, &m.cartridge, "Output");
    // In a file made by hand: the reference forwards itself.
    let mut own = m.s.scratch();
    for r in own.doc_mut().assembly.published.iter_mut().filter(|r| r.id == output) {
        if let PublishedSource::Placement { item, .. } = &mut r.source {
            *item = output;
        }
    }
    let why = own.execute("joint.solve", &json!({})).unwrap()["errors"][0]["why"].as_str().unwrap().to_string();
    assert!(why.contains("Output") && why.contains("circle"), "{why}");
    let copy = m.s.doc.assembly.published.iter().find(|r| r.id == output).unwrap().clone();
    m.s.doc_mut().assembly.published.push(copy);
    let why = run(&mut m.s, "joint.solve", json!({}))["errors"][0]["why"].as_str().unwrap().to_string();
    assert!(why.contains("Output") && why.contains("ambiguous"), "{why}");
}

/// Another bearing, thicker (12) and with a wider bore (radius 9), not placed in the cartridge.
fn other_bearing(m: &mut Machine) -> Value {
    bearing(&mut m.s, "Heavy", &json!(0), 12.0, 9.0).0
}

#[test]
fn a_replaced_bearing_needs_a_mapping_and_keeps_the_joints_limits_and_drive() {
    let mut m = joined();
    let heavy = other_bearing(&mut m);
    run(&mut m.s, "joint.drive", json!({"joint": "Spin", "value": 40}));
    let driven = world(&m.s, &m.spindle_at);
    let before = m.s.doc.assembly.joints[0].clone();
    let (old, new) = (id_of(&m.s, &m.bearing, "Seat"), id_of(&m.s, &heavy, "Seat"));
    let swap = json!({"occurrence": m.second, "with": heavy});
    // Both have a `Seat`: that alone decides nothing.
    let undone = serde_json::to_value(&*m.s.doc).unwrap();
    let seen = run(&mut m.s, "occurrence.replace_check", swap.clone());
    assert_eq!(serde_json::to_value(&*m.s.doc).unwrap(), undone, "a check changes nothing");
    assert_eq!(seen["problems"][0]["kind"], "unmapped", "{seen}");
    assert_eq!(seen["references"][0]["candidates"], json!([{"id": new, "name": "Seat", "same_name": true}]));
    let labels: Vec<&str> = seen["consumers"].as_array().unwrap().iter().map(|c| c["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["joint Spin", "published reference Output"]);
    refused(&mut m.s, "occurrence.replace", swap, &["Seat", "in use"]);

    let bores = (id_of(&m.s, &m.bearing, "Bore"), id_of(&m.s, &heavy, "Bore"));
    let swap = json!({"occurrence": m.second, "with": heavy, "map": [{"from": old, "to": new}, {"from": bores.0, "to": bores.1}]});
    let seen = run(&mut m.s, "occurrence.replace_check", swap.clone());
    assert_eq!(seen["problems"], json!([]));
    let near = |v: &Value, want: f64| assert!((v.as_f64().unwrap() - want).abs() < 1e-6, "{v}, not {want}");
    near(&seen["references"][0]["old_frame"]["origin"][2], 10.0);
    near(&seen["references"][0]["new_frame"]["origin"][2], 12.0);
    near(&seen["references"][0]["shift_mm"], 2.0);
    near(&seen["references"][3]["old_value_mm"], 16.0);
    near(&seen["references"][3]["new_value_mm"], 18.0);

    run(&mut m.s, "occurrence.replace", swap);
    let after = m.s.doc.assembly.joints[0].clone();
    assert_eq!((after.kind, &after.limits, &after.values), (JointKind::Revolute, &before.limits, &before.values));
    // 2 mm further out along the bearing's z, turned as it was driven.
    let now = world(&m.s, &m.spindle_at);
    assert!((now[3][1] - (driven[3][1] - 2.0)).abs() < 1e-6, "{now:?}");
    for k in 0..3 {
        assert!((now[0][k] - driven[0][k]).abs() < 1e-6, "{now:?}, not turned as {driven:?}");
    }
    // One undo puts the bearing, the mapping and the pose back together.
    run(&mut m.s, "edit.undo", json!({}));
    assert_eq!(serde_json::to_value(&*m.s.doc).unwrap(), undone);
}

#[test]
fn a_replacement_that_does_not_fit_stops_and_names_the_reference() {
    let mut m = joined();
    let heavy = other_bearing(&mut m);
    let at = m.s.doc.occurrence_of(heavy.as_u64().unwrap()).unwrap().id;
    let turned = json!({"occurrence": at, "circle": [20, 20, 12], "x": [-1, 0, 0]});
    run(&mut m.s, "published.create", json!({"component": heavy, "name": "Back", "origin": turned}));
    let map = |to: &str| json!({"occurrence": m.second, "with": heavy, "map": [{"from": "Seat", "to": to}]});
    for (to, kind, says) in [("Line", "kind", "turned"), ("Back", "reversed", "x points"), ("None", "gone", "None")] {
        let p = map(to);
        let seen = run(&mut m.s, "occurrence.replace_check", p.clone());
        assert_eq!(seen["problems"][0]["kind"], kind, "{seen}");
        refused(&mut m.s, "occurrence.replace", p, &["Seat", says]);
    }
    // A reversed frame can be taken knowingly.
    let p = json!({"occurrence": m.second, "with": heavy, "map": [{"from": "Seat", "to": "Back", "accept_reversed": true}]});
    run(&mut m.s, "occurrence.replace", p);
    stands(&m, [80.0, -12.0, 70.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]);
}

#[test]
fn a_joint_on_the_parts_own_geometry_stops_a_replacement() {
    let mut m = machine();
    let heavy = other_bearing(&mut m);
    // The second bearing's bore top is (80, -10, 70) in the machine.
    let a = json!({"occurrence": m.second, "path": [m.cartridge_at, m.second], "circle": [80, -10, 70]});
    let b = json!({"occurrence": m.spindle_at, "circle": [0, 0, 0]});
    run(&mut m.s, "joint.create", json!({"name": "Direct", "type": "revolute", "a": a, "b": b}));
    let map = json!([{"from": "Seat", "to": "Seat"}]);
    refused(&mut m.s, "occurrence.replace", json!({"occurrence": m.second, "with": heavy, "map": map}), &["joint Direct", "publish"]);
}

#[test]
fn a_joint_on_a_named_origin_keeps_what_it_did() {
    let mut m = machine();
    // A named origin on the first bearing is a copy at the moment it is used, as before.
    let at = json!({"name": "Pin", "occurrence": m.first, "path": [m.cartridge_at, m.first], "circle": [20, -10, 70], "x": [1, 0, 0]});
    run(&mut m.s, "joint.origin", at);
    let b = json!({"occurrence": m.spindle_at, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    run(&mut m.s, "joint.create", json!({"type": "rigid", "a": "Pin", "b": b, "flip": true}));
    assert!(m.s.doc.assembly.joints[0].a.published.is_none() && m.s.doc.assembly.origins[0].origin.published.is_none());
    let saved = serde_json::to_value(&m.s.doc.assembly.joints[0]).unwrap();
    assert!(saved["a"].get("published").is_none(), "{saved}");
    stands(&m, [20.0, -10.0, 70.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
}

#[test]
fn a_copied_cartridge_publishes_its_own_references() {
    let mut m = joined();
    let copy = run(&mut m.s, "component.paste_new", json!({"component": m.cartridge}));
    let new = copy["component"].clone();
    let own = rows(&mut m.s, json!({"component": new}));
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!(own[0]["name"], "Output");
    assert!(own[0]["error"].is_null(), "{own:?}");
    assert_ne!(own[0]["id"].as_u64(), Some(id_of(&m.s, &m.cartridge, "Output")));
    stands_on_the_second_bearing(&m);
}

#[test]
fn driving_a_joint_inside_the_cartridge_carries_what_is_joined_to_its_output() {
    let mut m = joined();
    // The second bearing slides on the first along the cartridge's X.
    let at = |o: &Value| json!({"occurrence": o, "path": [m.cartridge_at, o]});
    let (mut a, mut b) = (at(&m.first), at(&m.second));
    // (0, 0, 0) of the first bearing, and what is there on the second one, in the machine.
    a["frame"] = json!({"origin": [0, 0, 50], "z": [1, 0, 0], "x": [0, 0, 1]});
    b["frame"] = a["frame"].clone();
    run(&mut m.s, "occurrence.ground", json!({"occurrence": m.first, "grounded": true}));
    run(&mut m.s, "joint.create", json!({"name": "Slide", "type": "slider", "a": a, "b": b, "flip": true}));
    stands_on_the_second_bearing(&m);
    run(&mut m.s, "joint.drive", json!({"joint": "Slide", "value": 25}));
    stands(&m, [105.0, -10.0, 70.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
    reopen(&mut m);
    stands(&m, [105.0, -10.0, 70.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
}

#[test]
fn a_selected_reference_goes_with_the_component_that_published_it() {
    let mut m = machine();
    let (head, head_at) = component(&mut m.s, "Head", &json!(0));
    run(&mut m.s, "component.activate", json!({"component": 0}));
    let from = json!({"occurrence": m.spindle_at, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    let spindle = json!(m.s.occurrence_placement(&[m.spindle_at.as_u64().unwrap()]).unwrap().component);
    run(&mut m.s, "published.create", json!({"component": spindle, "name": "Tail", "origin": from}));
    let tail = id_of(&m.s, &spindle, "Tail");
    m.s.selection = vec![crate::Sel::Published { path: vec![m.spindle_at.as_u64().unwrap()], id: tail }];
    run(&mut m.s, "joint.solve", json!({}));
    assert_eq!(m.s.selection.len(), 1);
    // Another placement than one of the component that publishes it is no selection.
    m.s.selection = vec![crate::Sel::Published { path: vec![head_at.as_u64().unwrap()], id: tail }];
    run(&mut m.s, "component.rename", json!({"component": head, "name": "Nose"}));
    assert!(m.s.selection.is_empty(), "{:?}", m.s.selection);
}

#[test]
fn a_bearing_moved_out_of_the_cartridge_leaves_a_reference_that_says_so() {
    let mut m = joined();
    run(&mut m.s, "occurrence.reparent", json!({"occurrence": m.second, "parent": 0}));
    let why = run(&mut m.s, "joint.solve", json!({}))["errors"][0]["why"].as_str().unwrap().to_string();
    assert!(why.contains("Output") && why.contains("no longer in `Cartridge`"), "{why}");
}

#[test]
fn a_bearing_whose_reference_is_used_outside_it_is_not_saved_to_its_own_file() {
    let mut m = joined();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cartridge.solidcraft");
    let before = serde_json::to_value(&*m.s.doc).unwrap();
    let why = m.s.execute("component.extract", &json!({"component": m.cartridge, "path": path})).unwrap_err().to_string();
    assert!(why.contains("Output") && why.contains("joint Spin"), "{why}");
    assert!(!path.exists());
    assert_eq!(serde_json::to_value(&*m.s.doc).unwrap(), before);
}

/// The copy has a plane and an axis of its own; its references are on those, not on the original's.
#[test]
fn a_copied_part_publishes_its_own_construction_plane_and_axis() {
    let mut m = machine();
    let bearing = m.bearing.clone();
    run(&mut m.s, "component.activate", json!({"component": bearing}));
    let plane = run(&mut m.s, "construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Above"}))["feature"].clone();
    let axis =
        run(&mut m.s, "construct.axis.two_points", json!({"a": {"vertex": [0, 0, 50]}, "b": {"vertex": [0, -10, 50]}, "name": "Pin"}))["feature"]
            .clone();
    run(&mut m.s, "component.activate", json!({"component": 0}));
    let at = m.first.clone();
    let on = |key: &str, value: Value| json!({"occurrence": at, key: value});
    run(&mut m.s, "published.create", json!({"component": bearing, "name": "Mount", "kind": "plane", "origin": on("plane", json!("Above"))}));
    run(&mut m.s, "published.create", json!({"component": bearing, "name": "Dowel", "kind": "axis", "origin": on("axis", json!("Pin"))}));
    let edge = json!({"type": "geo", "geo": {"type": "edge", "at": [0, 0, 5]}});
    run(&mut m.s, "published.create", json!({"component": bearing, "name": "Corner", "kind": "axis", "origin": on("axis", edge)}));

    let pasted = run(&mut m.s, "component.paste_new", json!({"component": bearing}));
    let new = pasted["component"].clone();
    assert!(!pasted["notices"].to_string().contains("published reference"), "{pasted}");
    let own = rows(&mut m.s, json!({"component": new}));
    assert_eq!(own.len(), 7, "{own:?}");
    assert!(own.iter().all(|r| r["error"].is_null()), "{own:?}");
    let of = |c: &Value| -> String {
        let c = c.as_u64().unwrap();
        let snaps = m.s.doc.assembly.published.iter().filter(|r| r.component == c);
        snaps.map(|r| serde_json::to_string(&r.source).unwrap()).collect::<Vec<_>>().join("\n")
    };
    let (was, now) = (of(&bearing), of(&new));
    for feature in [&plane, &axis] {
        let id = format!("\"feature\":{feature}}}");
        assert!(was.contains(&id) && !now.contains(&id), "{id}: {was} and {now}");
    }
    // The original's plane is moved: the copy's reference stays at 25 on its own.
    let offset = m.s.doc.feature(plane.as_u64().unwrap()).unwrap().param_names[0].clone();
    run(&mut m.s, "parameters.change", json!({"name": offset, "expression": "40"}));
    for (component, z) in [(&bearing, 40.0), (&new, 25.0)] {
        let listed = rows(&mut m.s, json!({"component": component}));
        let mount = listed.iter().find(|r| r["name"] == "Mount").unwrap();
        assert!((mount["frame"]["origin"][2].as_f64().unwrap() - z).abs() < 1e-6, "{mount}");
    }
}

/// `Old`, moved by (100, 0, 0) and placed once, with a sketch that an extrusion of the design is
/// made from, and `New`: the session, the occurrence and the two components.
fn sketch_used_outside() -> (Session, Value, Value, Value) {
    let mut s = session();
    let (old, at) = component(&mut s, "Old", &json!(0));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new_body", "body_name": "OldBody"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [25, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    move_to(&mut s, &at, json!([[1, 0, 0, 100], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]));
    run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 3, "operation": "new", "body_name": "Rib"}));
    let (new, _) = component(&mut s, "New", &json!(0));
    run(&mut s, "solid.box", json!({"length": 12, "width": 12, "height": 12, "corner": [0, 0, 0], "operation": "new_body", "body_name": "NewBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    (s, at, old, new)
}

fn shown_bounds(s: &Session, body: &str) -> Option<[i64; 6]> {
    let world = s.world_state().unwrap();
    let b = world.bodies.iter().find(|b| b.name == body)?.body.exact_bounds().unwrap();
    Some([b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(|v| (v * 1e3).round() as i64))
}

/// The extrusion would be deleted with the old part, or go to where its next placement is.
#[test]
fn a_part_that_something_outside_is_built_on_is_not_replaced() {
    let (mut s, at, old, new) = sketch_used_outside();
    let rib = shown_bounds(&s, "Rib");
    assert_eq!(rib, Some([120_000, 0, 0, 125_000, 5_000, 3_000]));
    let swap = json!({"occurrence": at, "with": new});
    let seen = run(&mut s, "occurrence.replace_check", swap.clone());
    assert_eq!((seen["problems"].as_array().unwrap().len(), &seen["problems"][0]["kind"]), (1, &json!("broken")), "{seen}");
    refused(&mut s, "occurrence.replace", swap.clone(), &["Extrude1 is built on Old"]);
    // Another placement does not help the extrusion: it is where the first one is.
    let second = run(&mut s, "occurrence.copy", json!({"component": old, "translate": [0, 300, 0]}))["occurrence"].clone();
    assert_eq!(shown_bounds(&s, "Rib"), rib);
    refused(&mut s, "occurrence.replace", swap.clone(), &["Extrude1 is built on Old"]);
    // Replacing the other placement changes nothing for it.
    let done = run(&mut s, "occurrence.replace", json!({"occurrence": second, "with": new}));
    assert_eq!(done["removes_component"], false);
    assert_eq!(shown_bounds(&s, "Rib"), rib);
    // With the extrusion gone the part can go too.
    run(&mut s, "timeline.delete", json!({"feature": "Extrude1"}));
    assert_eq!(run(&mut s, "occurrence.replace", swap)["removes_component"], true);
    assert!(!s.doc.components.iter().any(|c| json!(c.id) == old));
}

/// A sketch on a face of the old part would stay and fail: it is named too, also while the history
/// is rolled back to before it.
#[test]
fn a_part_with_a_sketch_on_its_face_is_not_replaced() {
    let mut s = session();
    let (_, at) = component(&mut s, "Old", &json!(0));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new_body", "body_name": "OldBody"}));
    let (new, _) = component(&mut s, "New", &json!(0));
    run(&mut s, "solid.box", json!({"length": 12, "width": 12, "height": 12, "corner": [30, 0, 0], "operation": "new_body", "body_name": "NewBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let before = s.doc.features.len();
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 10]}, "name": "OnOld"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let swap = json!({"occurrence": at, "with": new});
    for marker in [None, Some(before)] {
        let mut trial = s.scratch();
        trial.doc_mut().marker = marker;
        trial.refresh();
        let seen = run(&mut trial, "occurrence.replace_check", swap.clone());
        let problems = seen["problems"].as_array().unwrap();
        assert!(problems.len() == 1 && problems[0]["message"].as_str().unwrap().contains("OnOld is built on Old"), "{marker:?}: {seen}");
    }
}

#[test]
fn a_replaced_part_nothing_is_built_on_goes_with_its_last_placement() {
    let mut m = machine();
    let heavy = other_bearing(&mut m);
    let swap = json!({"occurrence": m.first, "with": heavy});
    run(&mut m.s, "published.delete", json!({"published": "Output"}));
    let seen = run(&mut m.s, "occurrence.replace", swap.clone());
    assert_eq!(seen["removes_component"], false, "placed once more: {seen}");
    let seen = run(&mut m.s, "occurrence.replace", json!({"occurrence": m.second, "with": heavy}));
    assert_eq!(seen["removes_component"], true, "{seen}");
    assert!(!m.s.doc.components.iter().any(|c| json!(c.id) == m.bearing));
}

/// A linked part placed only in the old part goes with it, as when the old part is deleted: it is named.
#[test]
fn a_linked_part_that_goes_with_the_replaced_one_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("screw.solidcraft");
    let mut source = session();
    component(&mut source, "Head", &json!(0));
    run(
        &mut source,
        "solid.box",
        json!({"length": 2, "width": 2, "height": 2, "corner": [0, 0, 0], "operation": "new_body", "body_name": "HeadBody"}),
    );
    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "file.save_as", json!({"path": path}));
    let mut m = machine();
    let heavy = other_bearing(&mut m);
    let (old, at) = component(&mut m.s, "Old", &json!(0));
    run(&mut m.s, "component.activate", json!({"component": 0}));
    let screw = run(&mut m.s, "component.insert_design", json!({"path": path, "structure": true}));
    run(&mut m.s, "occurrence.copy", json!({"component": screw["component"], "parent": old}));
    let swap = json!({"occurrence": at, "with": heavy});
    let seen = run(&mut m.s, "occurrence.replace_check", swap.clone());
    assert_eq!((&seen["removes_component"], &seen["removes_parts"]), (&json!(true), &Value::Null), "placed outside too: {seen}");
    run(&mut m.s, "selection.delete", json!({"occurrences": [screw["occurrence"]]}));
    let done = run(&mut m.s, "occurrence.replace", swap);
    assert_eq!(done["removes_parts"], json!(["screw"]), "{done}");
    assert!(!m.s.doc.components.iter().any(|c| json!(c.id) == screw["component"]));
}

/// The names of the links that the joint `name` of an exported robot has as its parent and child.
fn robot_joint(s: &mut Session, name: &str) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("robot.urdf");
    run(s, "file.export_urdf", json!({"path": path}));
    let xml = std::fs::read_to_string(&path).unwrap();
    let joint = xml.split("<joint ").find(|part| part.starts_with(&format!("name=\"{name}\""))).unwrap_or_else(|| panic!("{name}: {xml}"));
    let link = |tag: &str| joint.split(&format!("<{tag} link=\"")).nth(1).unwrap().split('"').next().unwrap().to_string();
    (link("parent"), link("child"))
}

/// The bearing behind `Output` slides in the cartridge: in the robot too the spindle is on the
/// bearing, not on the cartridge.
#[test]
fn an_exported_robot_joins_to_the_moving_part_behind_a_forwarded_reference() {
    let mut m = joined();
    let still = robot_joint(&mut m.s, "Spin");
    assert_eq!(still, ("Cartridge".into(), "Spindle".into()), "nothing moves in the cartridge");
    let at = |o: &Value| json!({"occurrence": o, "path": [m.cartridge_at, o]});
    let (mut a, mut b) = (at(&m.first), at(&m.second));
    a["frame"] = json!({"origin": [0, 0, 50], "z": [1, 0, 0], "x": [0, 0, 1]});
    b["frame"] = a["frame"].clone();
    run(&mut m.s, "occurrence.ground", json!({"occurrence": m.first, "grounded": true}));
    run(&mut m.s, "joint.create", json!({"name": "Slide", "type": "slider", "a": a, "b": b, "flip": true}));
    assert_eq!(robot_joint(&mut m.s, "Slide"), ("Bearing_1".into(), "Bearing_2".into()));
    assert_eq!(robot_joint(&mut m.s, "Spin"), ("Bearing_2".into(), "Spindle".into()));
}

/// The same in a linked subassembly made flexible.
#[test]
fn an_exported_robot_joins_to_the_moving_part_of_a_flexible_subassembly() {
    let dir = tempfile::tempdir().unwrap();
    let unit = dir.path().join("unit.solidcraft");
    let mut source = session();
    let (_, rail) = component(&mut source, "Rail", &json!(0));
    run(
        &mut source,
        "solid.box",
        json!({"length": 100, "width": 10, "height": 5, "corner": [0, 0, 0], "operation": "new_body", "body_name": "RailBody"}),
    );
    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "occurrence.ground", json!({"occurrence": rail, "grounded": true}));
    let (_, car) = component(&mut source, "Car", &json!(0));
    run(
        &mut source,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 5, "corner": [0, 0, 5], "operation": "new_body", "body_name": "CarBody"}),
    );
    run(&mut source, "component.activate", json!({"component": 0}));
    let side = |o: &Value| json!({"occurrence": o, "frame": {"origin": [0, 0, 5], "z": [1, 0, 0], "x": [0, 0, 1]}});
    run(&mut source, "joint.create", json!({"name": "Run", "type": "slider", "a": side(&rail), "b": side(&car), "flip": true}));
    run(&mut source, "file.save_as", json!({"path": unit}));

    let mut s = session();
    let placed = run(&mut s, "component.insert_design", json!({"path": unit, "structure": true, "flexible": true}));
    let (axle, axle_at) = (placed["component"].clone(), placed["occurrence"].clone());
    let car = s.doc.occurrences.iter().find(|o| o.name.starts_with("Car")).unwrap();
    let (car_at, car) = (json!(car.id), json!(car.component));
    let frame = json!({"occurrence": car_at, "frame": {"origin": [5, 5, 10], "z": [0, 0, 1], "x": [1, 0, 0]}});
    run(&mut s, "published.create", json!({"component": car, "name": "Top", "origin": frame}));
    run(&mut s, "published.create", json!({"component": axle, "name": "Mount", "from": {"occurrence": car_at, "published": "Top"}}));
    let (_, tool) = component(&mut s, "Tool", &json!(0));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "operation": "new_body", "body_name": "ToolBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let b = json!({"occurrence": tool, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    run(
        &mut s,
        "joint.create",
        json!({"name": "Hold", "type": "revolute", "a": {"occurrence": axle_at, "published": "Mount"}, "b": b, "flip": true}),
    );
    let was = world(&s, &tool)[3][0];
    run(&mut s, "joint.drive", json!({"joint": "Run", "value": 30}));
    assert!((world(&s, &tool)[3][0] - was - 30.0).abs() < 1e-6, "in the design the tool rides on the car");
    assert_eq!(robot_joint(&mut s, "Run").1, "Car");
    assert_eq!(robot_joint(&mut s, "Hold"), ("Car".into(), "Tool".into()));
    // So does a joint origin on the reference that is exported as a frame.
    let origin = json!({"name": "Tip", "occurrence": axle_at, "published": "Mount", "export_frame": true});
    run(&mut s, "joint.origin", origin);
    assert_eq!(robot_joint(&mut s, "Tip_fixed"), ("Car".into(), "Tip".into()));
}

#[test]
fn hostile_references_are_refused() {
    let mut m = joined();
    for p in [
        json!({"published": -1, "name": "x"}),
        json!({"published": 1e300, "name": "x"}),
        json!({"published": "", "name": "x"}),
        json!({"published": "Output", "name": ""}),
        json!({"published": "Output", "name": "x".repeat(129)}),
        json!({"published": {"a": 1}, "name": "x"}),
    ] {
        refused(&mut m.s, "published.rename", p, &[]);
    }
    let b = json!({"occurrence": m.spindle_at, "point": [0, 0, 0]});
    for a in [
        json!({"published": u64::MAX}),
        json!({"published": "Output", "occurrence": 0}),
        json!({"published": "Output", "x": [1, 0, 0]}),
        json!({"published": [1]}),
    ] {
        refused(&mut m.s, "joint.create", json!({"type": "rigid", "a": a, "b": b}), &[]);
    }
    let same = json!({"occurrence": m.second, "with": m.bearing});
    refused(&mut m.s, "occurrence.replace", same, &["already places"]);
    refused(&mut m.s, "occurrence.replace", json!({"occurrence": m.second, "with": m.cartridge}), &["inside itself"]);
}
