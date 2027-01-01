//! Parts read as a blank and what was done to it, with the volumes of #37827.
//!
//! The block with a pocket and an opening: 40·24·10 − 14·8·3 − 4·9·10 = 8,904 mm³, and with the
//! pocket 5 mm deep 224 less, 8,680. The plate of 40 × 24 × 10 mm with a ⌀6 bore at (12, 12):
//! 9,600 − 90π; with one upright edge rounded to R, (1 − π/4)·R²·10 less. The block of #45390, 40 × 20 × 10 mm
//! with one long edge beveled by 2 mm: 8,000 − 80 = 7,920, by 3 mm 8,000 − 180 = 7,820.

use std::f64::consts::PI;
use std::path::Path;

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use super::super::tests::{as_mesh, as_step, change, rebuild, run, volume};
use crate::Session;

/// A block, of `new`, or cut out of what is there, or joined to it.
fn block(s: &mut Session, corner: [f64; 3], [length, width, height]: [f64; 3], operation: &str) {
    run(s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "operation": operation}));
}

fn bore(s: &mut Session, base: [f64; 3], axis: [f64; 3], diameter: f64, height: f64) {
    let params = json!({"base": base, "axis": axis, "radius": diameter / 2.0, "height": height, "operation": "cut"});
    run(s, "solid.cylinder", params);
}

fn fillet(s: &mut Session, edges: Value, radius: f64) {
    run(s, "solid.fillet", json!({"edges": edges, "radius": radius}));
}

const PLATE: [f64; 3] = [40.0, 24.0, 10.0];

fn plate() -> Session {
    let mut s = Session::default();
    block(&mut s, [0.0; 3], PLATE, "new");
    s
}

/// The block of the issue with its pocket and opening.
fn pocketed() -> Session {
    let mut s = plate();
    block(&mut s, [6.0, 8.0, 7.0], [14.0, 8.0, 10.0], "cut");
    block(&mut s, [28.0, 8.0, -1.0], [4.0, 9.0, 12.0], "cut");
    s
}

/// The plate with an upright edge rounded to 3 mm and a ⌀6 bore.
fn rounded() -> Session {
    let mut s = plate();
    fillet(&mut s, json!([[40, 24, 5]]), 3.0);
    bore(&mut s, [12.0, 12.0, 0.0], [0.0, 0.0, 1.0], 6.0, 10.0);
    s
}

/// The block of #45390, its edge at `y` beveled.
fn beveled(y: f64) -> Session {
    let mut s = Session::default();
    block(&mut s, [0.0; 3], [40.0, 20.0, 10.0], "new");
    run(&mut s, "solid.chamfer", json!({"edges": [[20.0, y, 10.0]], "distance": 2}));
    s
}

fn plate_volume(r: f64, d: f64) -> f64 {
    10.0 * (960.0 - (1.0 - PI / 4.0) * r * r - PI * d * d / 4.0)
}

fn check(s: &mut Session, p: Value) -> Value {
    run(s, "inspect.check_timeline", p)
}

/// The ids of the steps of a check that matches, whose rebuilt volume is `want`.
fn steps(name: &str, check: &Value, want: f64) -> Vec<String> {
    assert!(check["status"] == "matches" && check["differs"] == json!([]), "{name}: {check}");
    let made = check["rebuilt_volume_mm3"].as_f64().unwrap();
    assert!((made - want).abs() < 1e-5 * want, "{name}: {made}, not {want}");
    ids(&check["proposal"]["plan"])
}

fn ids(plan: &Value) -> Vec<String> {
    plan["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect()
}

fn step<'a>(check: &'a Value, id: &str) -> &'a Value {
    let steps = check["proposal"]["plan"]["steps"].as_array().unwrap();
    steps.iter().find(|s| s["id"] == id).unwrap_or_else(|| panic!("no {id} in {steps:?}"))
}

fn face(check: &Value, id: &str) -> Value {
    step(check, id)["faces"][0].clone()
}

fn near(s: &mut Session, want: f64) {
    let is = volume(s);
    assert!((is - want).abs() < 1e-5 * want, "{is}, not {want}");
}

/// What an edit of `set` would do, as `check` tells it.
fn tried(s: &mut Session, set: Value, keep: Value) -> Value {
    let check = check(s, json!({"trials": [{"set": set, "keep": keep}]}));
    assert_eq!(check["status"], "matches", "{check}");
    check["trials"][0].clone()
}

/// The same with a choice made.
fn tried_with(s: &mut Session, mut p: Value, set: Value) -> Value {
    p["trials"] = json!([{"set": set}]);
    check(s, p)["trials"][0].clone()
}

fn after(tried: &Value) -> f64 {
    tried["volume_mm3"][1].as_f64().unwrap_or_else(|| panic!("{tried}"))
}

#[test]
fn a_pocket_and_an_opening_come_back_and_only_the_pocket_gets_deeper() {
    let dir = tempfile::tempdir().unwrap();
    for mut s in [as_step(&mut pocketed(), dir.path()), as_mesh(&mut pocketed(), dir.path())] {
        let before = (s.revision, s.doc.features.len());
        let found = check(&mut s, json!({}));
        assert_eq!(steps("block", &found, 8904.0), ["stock", "pocket_1", "opening_1"]);
        // Every face of the body is in one step.
        let mut all: Vec<u64> = found["proposal"]["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["faces"].as_array().unwrap())
            .map(|f| f.as_u64().unwrap())
            .collect();
        all.sort_unstable();
        assert_eq!(all, (0..15).collect::<Vec<u64>>());
        // Tried first: the floor goes down and nothing else, the box stays.
        let deeper = tried(&mut s, json!({"pocket_1_depth": 5}), json!(["envelope", "opening_1_x", "opening_1_width"]));
        assert!((after(&deeper) - 8680.0).abs() < 1e-3 && deeper["broken"] == json!([]), "{deeper}");
        let moved = deeper["moved"].as_array().unwrap();
        assert!(moved.len() == 1 && moved[0]["step"] == "pocket_1" && moved[0]["faces"].as_array().unwrap().len() == 1, "{deeper}");
        assert_eq!((s.revision, s.doc.features.len()), before, "neither changes the design");

        let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({"overwrite": true}));
        assert_eq!(reply["check"]["status"], "matches");
        assert_eq!((s.revision, s.doc.features.len()), before, "the body stays as it is");
        assert_eq!(opened.world_state().unwrap().bodies.len(), 1, "one body");
        near(&mut opened, 8904.0);
        change(&mut opened, "pocket_1_depth", "5 mm");
        near(&mut opened, 8680.0);
        // The opening still comes out where the part is thicker.
        change(&mut opened, "depth", "12 mm");
        near(&mut opened, 960.0 * 12.0 - 112.0 * 5.0 - 36.0 * 12.0);
        run(&mut opened, "edit.undo", json!({}));
        run(&mut opened, "edit.undo", json!({}));
        near(&mut opened, 8904.0);
    }
}

#[test]
fn where_an_opening_ends_is_a_choice_and_a_wrong_end_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut pocketed(), dir.path());
    let found = check(&mut s, json!({}));
    let opening = step(&found, "opening_1");
    assert!(opening["end"] == "through_all" && opening["ends"] == json!(["through_all", "distance"]), "{opening}");
    // To a depth it is the same part, but not after an edit.
    let ends = json!({"choices": {"ends": [{"face": face(&found, "opening_1"), "end": "distance"}]}});
    let other = check(&mut s, ends.clone());
    steps("to a depth", &other, 8904.0);
    assert_eq!(step(&other, "opening_1")["end"], "distance");
    let mut p = ends;
    p["path"] = json!(dir.path().join("distance.solidcraft").to_str().unwrap());
    let (_, mut opened) = rebuild(&mut s, dir.path(), p);
    change(&mut opened, "depth", "12 mm");
    near(&mut opened, 960.0 * 12.0 - 112.0 * 3.0 - 36.0 * 10.0);
    // One that stops inside the part is another part.
    let mut plan = found["proposal"]["plan"].clone();
    for c in plan["steps"][2]["commands"].as_array_mut().unwrap() {
        if c["command"] == "solid.extrude" {
            c["params"].as_object_mut().unwrap().remove("through_all");
            c["params"]["distance"] = json!("6 mm");
        }
    }
    refused(&mut s, dir.path(), plan, "opening_1");
}

/// A plan given that makes another part: it is found out, by a face of `step` at least, and never
/// made into a design.
fn refused(s: &mut Session, dir: &Path, plan: Value, step: &str) -> Value {
    let found = check(s, json!({"plan": plan}));
    assert_eq!(found["status"], "differs", "{found}");
    let steps: Vec<&Value> = found["differs"].as_array().unwrap().iter().map(|d| &d["step"]).collect();
    assert!(steps.iter().any(|s| **s == step), "{found}");
    let path = dir.join("never.solidcraft");
    assert!(s.execute("import.rebuild_timeline", &json!({"plan": plan, "path": path.to_str().unwrap()})).is_err());
    assert!(!path.exists());
    found
}

/// `plan` with the dimension `id` at `to`.
fn with(plan: &Value, id: &str, to: f64) -> Value {
    let mut plan = plan.clone();
    let d = plan["dimensions"].as_array_mut().unwrap().iter_mut().find(|d| d["id"] == id).unwrap();
    d["value_mm"] = json!(to);
    plan
}

/// The bore at X 13 for 12, and the bevel on the edge opposite: the volume, the area and the box
/// are the same.
#[test]
fn the_same_totals_with_a_face_elsewhere_are_another_part() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = plate();
    bore(&mut made, [12.0, 12.0, 0.0], [0.0, 0.0, 1.0], 6.0, 10.0);
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({"kinds": ["features"]}));
    assert_eq!(steps("plate", &found, 9600.0 - 90.0 * PI), ["stock", "hole_1"]);
    let plan = &found["proposal"]["plan"];
    assert_eq!(check(&mut s, json!({"plan": plan}))["status"], "matches", "as it was given");
    let moved = refused(&mut s, dir.path(), with(plan, "hole_1_x", 13.0), "hole_1");
    let same = |a: &str, b: &str| (moved[a].as_f64().unwrap() - moved[b].as_f64().unwrap()).abs() < 1e-6;
    assert!(same("source_volume_mm3", "rebuilt_volume_mm3"), "{moved}");

    let mut s = as_step(&mut beveled(0.0), dir.path());
    let found = check(&mut s, json!({}));
    let mut plan = found["proposal"]["plan"].clone();
    for c in plan["steps"][1]["commands"].as_array_mut().unwrap() {
        c["params"]["edges"] = json!([[20, 20, 10]]);
    }
    refused(&mut s, dir.path(), plan, "chamfer_1");
}

#[test]
fn a_bevel_is_a_chamfer_that_can_be_changed_undone_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    for y in [0.0, 20.0] {
        let mut s = as_step(&mut beveled(y), dir.path());
        let found = check(&mut s, json!({}));
        assert_eq!(steps("bevel", &found, 7920.0), ["stock", "chamfer_1"]);
        let (_, mut opened) = rebuild(&mut s, dir.path(), json!({"overwrite": true}));
        change(&mut opened, "chamfer_1", "3 mm");
        near(&mut opened, 7820.0);
        run(&mut opened, "edit.undo", json!({}));
        near(&mut opened, 7920.0);
        run(&mut opened, "edit.redo", json!({}));
        let path = dir.path().join("edited.solidcraft");
        run(&mut opened, "file.save_as", json!({"path": path.to_str().unwrap(), "overwrite": true}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": path.to_str().unwrap()}));
        near(&mut again, 7820.0);
        // Still at the edge it was at.
        let found = check(&mut again, json!({"kinds": ["features"]}));
        assert_eq!(steps("again", &found, 7820.0), ["stock", "chamfer_1"]);
        let edge = &step(&found, "chamfer_1")["commands"][0]["params"]["edges"][0];
        assert!((edge[1].as_f64().unwrap() - y).abs() < 1e-6, "{edge}");
    }
}

/// The plate of the issue: R 3 and ⌀6, each to its own value and both, and the round left out.
#[test]
fn a_round_and_a_bore_are_changed_and_left_out_each_on_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut rounded(), dir.path());
    let found = check(&mut s, json!({"kinds": ["features"]}));
    let mut all = steps("plate", &found, plate_volume(3.0, 6.0));
    all.sort();
    assert_eq!(all, ["fillet_1", "hole_1", "stock"]);
    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({"kinds": ["features"]}));
    for (r, d) in [(5.0, 6.0), (5.0, 8.0), (3.0, 8.0), (3.0, 6.0)] {
        change(&mut opened, "fillet_1", &format!("{r} mm"));
        change(&mut opened, "hole_1", &format!("{d} mm"));
        near(&mut opened, plate_volume(r, d));
    }
    run(&mut opened, "timeline.suppress", json!({"feature": "Fillet 1", "suppressed": true}));
    near(&mut opened, plate_volume(0.0, 6.0));
    // Where the bore moves, the round and the box stay.
    let moved = {
        let params = json!({"kinds": ["features"], "trials": [{"set": {"hole_1_x": 13}, "keep": ["envelope", "fillet_1", "hole_1"]}]});
        check(&mut s, params)["trials"][0].clone()
    };
    assert!((after(&moved) - plate_volume(3.0, 6.0)).abs() < 1e-3 && moved["broken"] == json!([]), "{moved}");
    let faces = moved["moved"].as_array().unwrap();
    assert!(!faces.is_empty() && faces.iter().all(|m| m["step"] == "hole_1"), "{moved}");
}

#[test]
fn a_plan_is_for_the_body_it_was_made_for_and_only_models() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut pocketed(), dir.path());
    let plan = check(&mut s, json!({}))["proposal"]["plan"].clone();
    let refuse = |s: &mut Session, plan: &Value| s.execute("inspect.check_timeline", &json!({"plan": plan})).unwrap_err().to_string();
    let mut other = plan.clone();
    other["source"]["digest"] = json!("0".repeat(32));
    assert!(refuse(&mut s, &other).contains("has changed"));
    // Nor does a digest that is right make up for a plan's that isn't.
    let both = json!({"plan": other, "digest": plan["source"]["digest"]});
    assert!(s.execute("inspect.check_timeline", &both).unwrap_err().to_string().contains("has changed"));
    for (command, params) in [
        ("file.export_step", json!({"path": dir.path().join("out.step").to_str().unwrap()})),
        ("sketch.insert_dxf", json!({"path": dir.path().join("in.dxf").to_str().unwrap()})),
        ("no.such_command", json!({})),
    ] {
        let mut other = plan.clone();
        other["steps"][1]["commands"].as_array_mut().unwrap().push(json!({"command": command, "params": params}));
        assert!(refuse(&mut s, &other).contains(command), "{command}");
    }
    assert!(!dir.path().join("out.step").exists());
    let body = s.world_state().unwrap().bodies[0].name.clone();
    run(&mut s, "solid.cylinder", json!({"base": [37, 4, 0], "axis": [0, 0, 1], "radius": 1, "height": 10, "operation": "cut", "targets": [body]}));
    assert!(refuse(&mut s, &plan).contains("has changed"));
}

/// A dome on the plate, which no step here makes, and a bore: named, and with `partial` kept.
#[test]
fn what_no_step_makes_is_named_or_kept_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = plate();
    run(&mut made, "solid.sphere", json!({"center": [28, 12, 10], "radius": 6, "operation": "join"}));
    bore(&mut made, [10.0, 12.0, 0.0], [0.0, 0.0, 1.0], 6.0, 10.0);
    let whole = volume(&mut made);
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({"kinds": ["features"]}));
    assert_eq!(found["status"], "not_checked", "{found}");
    assert!(found["proposal"]["unresolved"].as_array().is_some_and(|u| !u.is_empty()), "{found}");
    let path = dir.path().join("never.solidcraft");
    assert!(s.execute("import.rebuild_timeline", &json!({"kinds": ["features"], "path": path.to_str().unwrap()})).is_err() && !path.exists());
    let part = check(&mut s, json!({"kinds": ["features"], "partial": true}));
    assert_eq!(steps("with the rest", &part, whole), ["base", "hole_1"]);
    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({"kinds": ["features"], "partial": true}));
    near(&mut opened, whole);
    change(&mut opened, "hole_1", "4 mm");
    near(&mut opened, whole + 50.0 * PI);
}

/// An edge blended with a curvature no Fillet step is proposed for: it is named, nothing is taken
/// for a fillet, and kept as a base it is there to the last face, with the pocket cut into it.
#[test]
fn a_blend_no_step_makes_is_kept_without_losing_material() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = pocketed();
    run(&mut made, "solid.fillet", json!({"edges": [[40, 24, 5]], "radius": 3, "type": "curvature"}));
    let whole = volume(&mut made);
    assert!(whole < 8904.0 - 10.0, "the edge is blended: {whole}");
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({"kinds": ["features"]}));
    assert_eq!(found["status"], "not_checked", "{found}");
    assert!(found["proposal"]["plan"]["unresolved"].to_string().contains("of a surface no feature here makes"), "{found}");
    let kept = json!({"kinds": ["features"], "partial": true});
    let found = check(&mut s, kept.clone());
    assert_eq!(steps("kept", &found, whole), ["base", "pocket_1", "opening_1"]);
    assert_eq!(step(&found, "base")["status"], "base");
    let (_, mut opened) = rebuild(&mut s, dir.path(), kept);
    near(&mut opened, whole);
    change(&mut opened, "pocket_1_depth", "5 mm");
    near(&mut opened, whole - 224.0);
}

#[test]
fn a_step_left_out_stays_in_the_base() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut pocketed(), dir.path());
    let found = check(&mut s, json!({}));
    let choices = json!({"leave": [face(&found, "pocket_1")]});
    assert_eq!(check(&mut s, json!({"choices": choices}))["status"], "not_checked");
    let part = check(&mut s, json!({"choices": choices, "partial": true}));
    assert_eq!(steps("without the pocket", &part, 8904.0), ["base", "opening_1"]);
}

/// Goes on from a body of the design with its parameter and features: only what is new is made.
/// The step `id` of `plan`.
fn step_of<'a>(plan: &'a mut Value, id: &str) -> &'a mut Value {
    plan["steps"].as_array_mut().unwrap().iter_mut().find(|s| s["id"] == id).unwrap()
}

/// What a design has: its document, and its bodies with what they are made of.
fn all_of(s: &mut Session) -> (std::sync::Arc<solidcraft_doc::Document>, Vec<(String, Option<u64>)>) {
    let bodies = s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), b.geometry_key())).collect();
    (s.doc.clone(), bodies)
}

/// The rounded plate of a file in a design that has a pin of its own in the bore, called what the
/// first body of a design is called; the plate's name, and a plan that cuts the bore with a pin it
/// makes, called `name` or whatever it comes to be called.
fn beside_a_pin(dir: &Path, name: Option<&str>) -> (Session, String, Value) {
    let mut s = as_step(&mut rounded(), dir);
    let part = s.world_state().unwrap().bodies[0].name.clone();
    let mut pin = json!({"base": [12, 12, 0], "axis": [0, 0, 1], "radius": 3, "height": 10, "operation": "new"});
    run(&mut s, "solid.cylinder", pin.clone());
    assert!(s.world_state().unwrap().body("Body1").is_some());
    run(&mut s, "parameters.add", json!({"name": "pin", "expression": "1 mm"}));
    let mut plan = check(&mut s, json!({"body": part, "kinds": ["features"]}))["proposal"]["plan"].clone();
    if let Some(name) = name {
        pin["body_name"] = json!(name);
    }
    step_of(&mut plan, "hole_1")["commands"] = json!([
        {"command": "solid.cylinder", "params": pin},
        {"command": "solid.combine", "params": {"target": part, "tools": ["Body1"], "operation": "cut"}},
    ]);
    (s, part, plan)
}

/// `plan` with a command at the end of the step `id`.
fn and_then(plan: &Value, id: &str, command: &str, params: Value) -> Value {
    let mut plan = plan.clone();
    step_of(&mut plan, id)["commands"].as_array_mut().unwrap().push(json!({"command": command, "params": params}));
    plan
}

/// A plan taken into the design it was made for adds its own component and leaves the rest alone,
/// also where a body it makes on the way is called what the design's own is called, and where a
/// cut that names no target goes through the design's own.
#[test]
fn a_plan_taken_into_the_design_leaves_the_rest_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, part, plan) = beside_a_pin(dir.path(), Some("Body1"));
    let along = json!({"base": [12, 12, 0], "axis": [0, 0, 1], "radius": 2, "height": 10, "operation": "cut"});
    let plan = and_then(&plan, "hole_1", "solid.cylinder", along);
    let (doc, bodies) = all_of(&mut s);
    let reply = run(&mut s, "import.rebuild_timeline", json!({"body": part, "plan": plan, "here": true}));
    let (after, now) = all_of(&mut s);
    assert_eq!(now.len(), bodies.len() + 1, "{reply}");
    assert!(bodies.iter().all(|b| now.contains(b)), "{now:?}");
    assert!(now.iter().any(|(name, _)| reply["body"] == **name));
    assert_eq!(after.features[..doc.features.len()], doc.features[..]);
    assert_eq!(after.params[..doc.params.len()], doc.params[..]);
    assert_eq!(after.occurrences[..doc.occurrences.len()], doc.occurrences[..]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(all_of(&mut s), (doc, bodies));
}

/// A design of its own has none but the plan's bodies, so one left to be named is `Body1` there. In
/// the one the part is in that is another: the plan would use it up, and come to as many bodies. It
/// is refused, as is one that names what only the design has, and everything is as it was.
#[test]
fn a_plan_that_changes_something_else_in_the_design_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, part, plan) = beside_a_pin(dir.path(), None);
    let before = all_of(&mut s);
    let refuse = |s: &mut Session, plan: &Value| {
        let asked = json!({"body": part, "plan": plan, "here": true});
        let why = s.execute("import.rebuild_timeline", &asked).unwrap_err().to_string();
        assert!(all_of(s) == before, "{why}");
        why
    };
    let alone = json!({"body": part, "plan": plan, "path": dir.path().join("own.solidcraft").to_str().unwrap()});
    assert_eq!(run(&mut s, "import.rebuild_timeline", alone)["check"]["status"], "matches", "alone it is right");
    let why = refuse(&mut s, &plan);
    assert!(why.contains("would change the body `Body1`"), "{why}");
    let bore = json!({"base": [12, 12, 0], "axis": [0, 0, 1], "radius": 1, "height": 10, "operation": "cut", "targets": ["Body1"]});
    let why = refuse(&mut s, &and_then(&plan, "fillet_1", "solid.cylinder", bore));
    assert!(why.contains("must list existing bodies"), "{why}");
    let why = refuse(&mut s, &and_then(&plan, "fillet_1", "sketch.create", json!({"name": "Left open", "plane": "xy"})));
    assert!(why.contains("leave a sketch open"), "{why}");
}

#[test]
fn features_the_design_has_are_kept_with_their_expressions() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = pocketed();
    let step_file = dir.path().join("part.step");
    run(&mut made, "file.export_step", json!({"path": step_file.to_str().unwrap()}));
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "wide", "width": 24, "height": 10, "operation": "new", "body_name": "Own"}));
    let own = s.world_state().unwrap().bodies[0].name.clone();
    run(&mut s, "file.insert_step", json!({"path": step_file.to_str().unwrap()}));
    let read = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| *n != own).unwrap();
    let asked = json!({"body": read, "onto": own});
    let found = check(&mut s, asked.clone());
    assert_eq!(steps("onto", &found, 8904.0), ["existing", "pocket_1", "opening_1"]);
    assert_eq!(step(&found, "existing")["status"], "read");
    let (reply, mut opened) = rebuild(&mut s, dir.path(), asked.clone());
    assert!(reply["parameters"].as_array().unwrap().contains(&json!("pocket_1_depth")), "{reply}");
    assert_eq!(opened.world_state().unwrap().bodies.len(), 1, "one body");
    near(&mut opened, 8904.0);
    change(&mut opened, "wide", "44 mm");
    near(&mut opened, 8904.0 + 4.0 * 240.0);
    // A parameter of the design's own by a dimension's name: the new one is called otherwise, the
    // edit tries that one, and the reply names it.
    run(&mut s, "parameters.add", json!({"name": "pocket_1_depth", "expression": "9 mm"}));
    let mut with = asked.clone();
    with["trials"] = json!([{"set": {"pocket_1_depth": 5}, "keep": ["pocket_1_width"]}]);
    let found = check(&mut s, with);
    let edit = &found["trials"][0];
    assert!((after(edit) - 8680.0).abs() < 1e-3 && edit["moved"] != json!([]) && edit["broken"] == json!([]), "{edit}");
    let mut again = asked;
    again["overwrite"] = json!(true);
    let (reply, mut opened) = rebuild(&mut s, dir.path(), again);
    assert!(reply["parameters"].as_array().unwrap().contains(&json!("pocket_1_depth_2")), "{reply}");
    change(&mut opened, "pocket_1_depth_2", "5 mm");
    near(&mut opened, 8680.0);
}

/// What follows from other dimensions no step has, so its faces are not measured: to keep it, it is
/// driven. And a plan's command with a length of its own does not follow its dimension: an edit that
/// does not get there is none.
#[test]
fn an_edit_names_what_it_can_and_gets_where_it_was_asked() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    run(&mut made, "sketch.create", json!({"name": "S", "plane": "xy"}));
    run(&mut made, "sketch.slot.overall", json!({"p0": [0, 0], "p1": [40, 0], "width": 16}));
    run(&mut made, "sketch.finish", json!({}));
    run(&mut made, "solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "new"}));
    block(&mut made, [15.0, -4.0, 7.0], [14.0, 8.0, 10.0], "cut");
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({}));
    let asked = json!({"trials": [{"set": {"pocket_1_depth": 5}, "keep": ["width_straight"]}]});
    let why = s.execute("inspect.check_timeline", &asked).unwrap_err().to_string();
    assert!(why.contains("`width_straight`") && why.contains("`drive`"), "{why}");
    let mut plan = found["proposal"]["plan"].clone();
    let cut = step_of(&mut plan, "pocket_1")["commands"].as_array_mut().unwrap().last_mut().unwrap();
    assert_eq!(cut["params"]["distance"], "pocket_1_depth", "{cut}");
    cut["params"]["distance"] = json!("3 mm");
    let found = check(&mut s, json!({"plan": plan, "trials": [{"set": {"pocket_1_depth": 5}}, {"set": {"pocket_1_x": 16}}]}));
    assert_eq!(found["status"], "matches", "{found}");
    let why = found["trials"][0]["why"].as_str().unwrap_or_default();
    assert!(why.contains("`pocket_1_depth` at 5 mm") && why.contains("3.000000 mm"), "{}", found["trials"]);
    assert!(found["trials"][1]["why"].is_null(), "{}", found["trials"]);
}

#[test]
fn a_record_says_which_occurrence_and_which_triangles() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut pocketed(), dir.path());
    let body = s.world_state().unwrap().bodies[0].name.clone();
    run(&mut s, "component.from_bodies", json!({"bodies": [body]}));
    let first = s.doc.occurrences.last().unwrap().component;
    run(&mut s, "occurrence.copy", json!({"component": first, "translate": [0, 50, 0]}));
    let bodies = s.world_state().unwrap().bodies.len();
    assert_eq!(bodies, 2);
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let records: Vec<Value> = names.iter().map(|n| check(&mut s, json!({"body": n}))["proposal"]["record"].clone()).collect();
    assert!(records[0]["occurrence"] != records[1]["occurrence"] && records[0]["transform"] != records[1]["transform"], "{records:?}");
    for r in &records {
        assert!(r["units"] == "mm" && r["faces"].as_array().unwrap().len() == 15 && r["file"] == "part.step", "{r}");
    }
    let mut s = as_mesh(&mut pocketed(), dir.path());
    let record = check(&mut s, json!({}))["proposal"]["record"].clone();
    let regions = record["regions"].as_array().unwrap();
    let triangles: u64 =
        regions.iter().flat_map(|r| r["triangles"].as_array().unwrap()).map(|t| t[1].as_u64().unwrap() - t[0].as_u64().unwrap() + 1).sum();
    assert!(regions.len() == 15 && triangles > 28, "{record}");
    assert!(regions.iter().all(|r| r["max_mm"].as_f64().unwrap() < 1e-3), "{record}");
}

/// Holes with seats and pointed ends, a slot, a keyway, a hole across a shaft and an edge round,
/// each with its own steps.
#[test]
fn holes_slots_and_keyways_have_their_own_steps() {
    let dir = tempfile::tempdir().unwrap();
    let hole = |s: &mut Session, at: [f64; 2], with: Value| {
        let mut p = json!({"position": [at[0], at[1], 10], "direction": [0, 0, -1], "diameter": 6, "through": true});
        with.as_object().unwrap().iter().for_each(|(k, v)| p[k] = v.clone());
        run(s, "solid.hole", p);
    };
    let mut parts: Vec<(&str, Session, &[&str])> = Vec::new();
    let mut s = plate();
    hole(&mut s, [10.0, 12.0], json!({"type": "counterbore", "cb_diameter": 10, "cb_depth": 4}));
    hole(&mut s, [28.0, 12.0], json!({"type": "countersink", "cs_diameter": 10, "cs_angle": "90 deg"}));
    parts.push(("seats", s, &["stock", "hole_1", "hole_2"]));
    let mut s = plate();
    hole(&mut s, [10.0, 12.0], json!({"through": false, "depth": 7}));
    hole(&mut s, [28.0, 12.0], json!({"through": false, "depth": 6, "diameter": 5, "type": "drilled", "tip_angle": "118 deg"}));
    parts.push(("blind", s, &["stock", "hole_1", "hole_2"]));
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 40, "operation": "new"}));
    block(&mut s, [-3.0, 6.0, 10.0], [6.0, 10.0, 20.0], "cut");
    bore(&mut s, [0.0, -12.0, 34.0], [0.0, 1.0, 0.0], 5.0, 24.0);
    parts.push(("keyway", s, &["stock", "hole_1", "pocket_1"]));
    for (name, mut made, want) in parts {
        let whole = volume(&mut made);
        let mut s = as_step(&mut made, dir.path());
        let mut found = steps(name, &check(&mut s, json!({"kinds": ["features"]})), whole);
        found.sort();
        let mut want = want.to_vec();
        want.sort_unstable();
        assert_eq!(found, want, "{name}");
    }
}

/// A blind bore in a shaft is as deep as from where its axis meets the round, from (10, y, 30) out:
/// square to the shaft √(20² - y²) - 10, leaning by 30° along it 10 / cos 30°, and by 30° round it
/// -(10 cos 30° + 2.5) + √((10 cos 30° + 2.5)² + 275). However the bore's own axis is given.
#[test]
fn a_blind_bore_in_a_round_is_as_deep_as_from_where_it_enters() {
    let dir = tempfile::tempdir().unwrap();
    let c = 0.75_f64.sqrt();
    let b = 10.0 * c + 2.5;
    for (y, axis, deep) in [
        (0.0, [1.0, 0.0, 0.0], 10.0),
        (5.0, [1.0, 0.0, 0.0], 375.0_f64.sqrt() - 10.0),
        (0.0, [c, 0.0, 0.5], 10.0 / c),
        (5.0, [c, 0.5, 0.0], (b * b + 275.0).sqrt() - b),
    ] {
        let base = [10.0, y, 30.0];
        let end = [0, 1, 2].map(|k| base[k] + 40.0 * axis[k]);
        for (from, way) in [(base, axis), (end, axis.map(|v| -v))] {
            let mut made = Session::default();
            run(&mut made, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 60, "operation": "new"}));
            bore(&mut made, from, way, 6.0, 40.0);
            let want = volume(&mut made);
            let found = check(&mut as_step(&mut made, dir.path()), json!({"kinds": ["features"]}));
            assert_eq!(steps("bore", &found, want), ["stock", "hole_1"]);
            let d = found["proposal"]["dimensions"].as_array().unwrap().iter().find(|d| d["id"] == "hole_1_depth").unwrap();
            assert!((d["measured"].as_f64().unwrap() - deep).abs() < 1e-6, "{d}, not {deep}");
        }
    }
}

/// Four holes are placed one by one, or as rows from one, whose spacing then moves the others.
#[test]
fn holes_in_rows_can_be_a_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = plate();
    for (x, y) in [(8.0, 6.0), (32.0, 6.0), (8.0, 18.0), (32.0, 18.0)] {
        bore(&mut made, [x, y, 0.0], [0.0, 0.0, 1.0], 4.0, 10.0);
    }
    let whole = 9600.0 - 160.0 * PI;
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({"kinds": ["features"]}));
    assert_eq!(steps("holes", &found, whole), ["stock", "hole_1"]);
    assert_eq!(step(&found, "hole_1")["repeats"], json!(["separate", "pattern"]));
    let rows = json!({"kinds": ["features"], "choices": {"repeats": "pattern"}});
    let found = check(&mut s, rows.clone());
    steps("rows", &found, whole);
    assert!(step(&found, "hole_1")["commands"].as_array().unwrap().iter().any(|c| c["command"] == "solid.pattern.rectangular"), "{found}");
    let (_, mut opened) = rebuild(&mut s, dir.path(), rows);
    near(&mut opened, whole);
    // 26 mm apart for 24: the outer ones still lie in the plate.
    let spacing = ["hole_1_spacing", "hole_1_spacing_2"]
        .into_iter()
        .find(|n| opened.doc.param(n).is_some_and(|p| p.expr.starts_with("24")))
        .unwrap_or_else(|| panic!("{:?}", opened.doc.params));
    change(&mut opened, spacing, "26 mm");
    near(&mut opened, whole);
    let found = check(&mut opened, json!({"kinds": ["features"], "choices": {"repeats": "pattern"}}));
    assert!(found["proposal"]["dimensions"].as_array().unwrap().iter().any(|d| (d["measured"].as_f64().unwrap() - 26.0).abs() < 1e-6), "{found}");
}

/// A bolt circle on a flange, about its axis: the bore in the middle is the section's.
#[test]
fn a_flange_has_its_bore_in_the_section_and_its_holes_on_a_circle() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    run(&mut made, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 30, "height": 8, "operation": "new"}));
    bore(&mut made, [0.0; 3], [0.0, 0.0, 1.0], 20.0, 8.0);
    for k in 0..6 {
        let turn = f64::from(k) * PI / 3.0;
        bore(&mut made, [20.0 * turn.det_cos(), 20.0 * turn.det_sin(), 0.0], [0.0, 0.0, 1.0], 5.0, 8.0);
    }
    let whole = 8.0 * PI * (900.0 - 100.0 - 37.5);
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({"choices": {"repeats": "pattern"}}));
    assert_eq!(steps("flange", &found, whole), ["stock", "hole_1"]);
    let commands = step(&found, "hole_1")["commands"].as_array().unwrap().clone();
    let pattern = commands.iter().find(|c| c["command"] == "solid.pattern.circular").unwrap_or_else(|| panic!("{commands:?}"));
    assert_eq!(pattern["params"]["count"], 6);
}

/// Two pockets on both sides of the plate's middle, one a mirror of the other when that is chosen:
/// deeper, both are, and a wider plate keeps them on both sides.
#[test]
fn alike_cuts_on_both_sides_of_the_middle_can_be_a_mirror() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = plate();
    for x in [4.0, 30.0] {
        block(&mut made, [x, 8.0, 6.0], [6.0, 8.0, 4.0], "cut");
    }
    block(&mut made, [18.0, 4.0, 0.0], [4.0, 4.0, 10.0], "cut");
    let whole = 9600.0 - 2.0 * 192.0 - 160.0;
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({"kinds": ["features"]}));
    assert_eq!(steps("separate", &found, whole).len(), 4);
    assert!(ids(&found["proposal"]["plan"]).iter().any(|i| step(&found, i)["repeats"] == json!(["separate", "pattern"])), "{found}");
    let mirrored = json!({"kinds": ["features"], "choices": {"repeats": "pattern"}});
    let found = check(&mut s, mirrored.clone());
    let all = steps("mirrored", &found, whole);
    assert!(all.len() == 4 && ["pocket_1", "opening_1", "mirror_1"].iter().all(|i| all.iter().any(|a| a == i)), "{all:?}");
    let own = step(&found, "mirror_1");
    assert_eq!((&own["kind"], &own["needs"]), (&json!("mirror"), &json!(["pocket_1"])));
    assert_eq!(own["faces"].as_array().unwrap().len(), 5, "{own}");
    let (_, mut opened) = rebuild(&mut s, dir.path(), mirrored);
    change(&mut opened, "pocket_1_depth", "5 mm");
    near(&mut opened, whole - 2.0 * 48.0);
    change(&mut opened, "width", "44 mm");
    near(&mut opened, whole - 2.0 * 48.0 + 960.0);
    let found = check(&mut opened, json!({"kinds": ["features"], "choices": {"repeats": "pattern"}}));
    assert_eq!(found["status"], "matches", "{found}");
    assert!(ids(&found["proposal"]["plan"]).contains(&"mirror_1".to_owned()), "both moved: {found}");
}

/// Six notches round a disc are one and a circular pattern about what the disc turns about; four
/// pockets in a row are one and a rectangular one, whose spacing moves the others.
#[test]
fn alike_cuts_all_round_or_in_a_row_can_be_a_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let chosen = json!({"choices": {"repeats": "pattern"}});
    let mut made = Session::default();
    run(&mut made, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 10, "operation": "new"}));
    for k in 0..6 {
        let turn = f64::from(k) * PI / 3.0;
        bore(&mut made, [16.0 * turn.det_cos(), 16.0 * turn.det_sin(), 6.0], [0.0, 0.0, 1.0], 5.0, 4.0);
    }
    // One wider place among them: no pattern makes that.
    let even = as_step(&mut made, dir.path());
    bore(&mut made, [16.0, 0.0, 6.0], [0.0, 0.0, 1.0], 6.0, 4.0);
    let odd = as_step(&mut made, dir.path());
    for (mut s, want) in [(even, true), (odd, false)] {
        let found = check(&mut s, chosen.clone());
        assert_eq!(found["status"], "matches", "{found}");
        assert_eq!(found["proposal"]["plan"]["steps"].to_string().contains("\"count\":6"), want, "{found}");
    }

    let mut made = Session::default();
    block(&mut made, [0.0; 3], [60.0, 24.0, 10.0], "new");
    for x in [4.0, 16.0, 28.0, 40.0] {
        block(&mut made, [x, 8.0, 6.0], [6.0, 8.0, 4.0], "cut");
    }
    let whole = 14400.0 - 4.0 * 192.0;
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, chosen.clone());
    assert_eq!(steps("row", &found, whole), ["stock", "pocket_1", "pattern_1"]);
    assert_eq!(step(&found, "pattern_1")["faces"].as_array().unwrap().len(), 15);
    let tried = tried_with(&mut s, chosen, json!({"pattern_1_spacing": 14}));
    assert!((after(&tried) - whole).abs() < 1e-3 && tried["moved"].to_string().contains("pattern_1"), "{tried}");
}

/// Two blocks on a plate, one on the other's top with a bore in it, are joined to it; as a box the
/// room round them is cut away.
#[test]
fn what_stands_on_a_face_is_joined_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = plate();
    block(&mut made, [6.0, 6.0, 10.0], [20.0, 12.0, 5.0], "join");
    run(&mut made, "solid.cylinder", json!({"base": [14, 12, 15], "axis": [0, 0, 1], "radius": 5, "height": 4, "operation": "join"}));
    bore(&mut made, [14.0, 12.0, 0.0], [0.0, 0.0, 1.0], 4.0, 19.0);
    let whole = 9600.0 + 1200.0 + 100.0 * PI - 76.0 * PI;
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({}));
    let ids = steps("bosses", &found, whole);
    assert!(ids.contains(&"boss_1".to_owned()) && ids.contains(&"boss_2".to_owned()) && ids.contains(&"hole_1".to_owned()), "{ids:?}");
    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    // The upper one stands on the lower: with that 2 mm higher it goes up with it.
    let first = found["proposal"]["plan"]["dimensions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"].as_str().unwrap().ends_with("_rise") && d["measured_mm"].as_f64().is_some_and(|m| (m - 5.0).abs() < 1e-6));
    change(&mut opened, first.unwrap()["id"].as_str().unwrap(), "7 mm");
    near(&mut opened, whole + 480.0 - 8.0 * PI);
    assert_eq!(found["proposal"]["stocks"], json!(["outline", "box"]), "{found}");
    let boxed = check(&mut s, json!({"choices": {"stock": "box"}}));
    let ids = steps("as a box", &boxed, whole);
    assert!(ids.iter().any(|i| i.starts_with("step_")) && !ids.iter().any(|i| i.starts_with("boss_")), "{ids:?}");
}

/// A corner notch cut from any of its three sides, and a step of the outline or cut from a box.
#[test]
fn a_notch_is_cut_from_the_side_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = plate();
    block(&mut made, [30.0, 18.0, 6.0], [20.0, 20.0, 20.0], "cut");
    let whole = 9600.0 - 240.0;
    let mut s = as_step(&mut made, dir.path());
    let found = check(&mut s, json!({}));
    assert_eq!(steps("notch", &found, whole), ["stock", "step_1"]);
    let (own, others) = (step(&found, "step_1")["out"].clone(), step(&found, "step_1")["directions"].as_array().unwrap().clone());
    assert_eq!(others.len(), 2);
    for out in others {
        assert_ne!(out, own);
        let choices = json!({"directions": [{"face": face(&found, "step_1"), "out": out}]});
        let other = check(&mut s, json!({"choices": choices}));
        steps("from another side", &other, whole);
        assert_eq!(step(&other, "step_1")["out"], out);
    }
    let mut made = plate();
    block(&mut made, [25.0, -1.0, 4.0], [20.0, 30.0, 10.0], "cut");
    let whole = 9600.0 - 15.0 * 24.0 * 6.0;
    let mut s = as_step(&mut made, dir.path());
    assert_eq!(steps("outline", &check(&mut s, json!({"kinds": ["features"]})), whole), ["stock"]);
    let boxed = check(&mut s, json!({"kinds": ["features"], "choices": {"stock": "box"}}));
    assert_eq!(steps("box", &boxed, whole), ["stock", "step_1"]);
}

/// Rounds a file gives as rings and balls: at a hole's rim, at a shaft's end beside a keyway, and
/// all over a block.
#[test]
fn rounds_read_from_a_file_are_fillets() {
    let dir = tempfile::tempdir().unwrap();
    let mut rim = plate();
    bore(&mut rim, [12.0, 12.0, 0.0], [0.0, 0.0, 1.0], 6.0, 10.0);
    fillet(&mut rim, json!([[15, 12, 10]]), 1.0);
    let mut shaft = Session::default();
    run(&mut shaft, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 40, "operation": "new"}));
    block(&mut shaft, [-3.0, 6.0, 10.0], [6.0, 10.0, 20.0], "cut");
    fillet(&mut shaft, json!([[10, 0, 0]]), 1.0);
    let mut corner = plate();
    fillet(&mut corner, json!([[20, 0, 10], [40, 12, 10], [40, 0, 5]]), 2.0);
    for (name, mut made) in [("rim", rim), ("shaft", shaft), ("corner", corner)] {
        let whole = volume(&mut made);
        let mut s = as_step(&mut made, dir.path());
        let found = steps(name, &check(&mut s, json!({"kinds": ["features"]})), whole);
        assert_eq!(found.iter().filter(|i| i.starts_with("fillet_")).count(), 1, "{name}: {found:?}");
    }
}

/// Turned 30° about a slanted axis, the part keeps its own directions and sizes.
#[test]
fn a_part_that_stands_askew_has_the_same_steps() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut pocketed(), dir.path());
    let body = s.world_state().unwrap().bodies[0].name.clone();
    run(&mut s, "component.from_bodies", json!({"bodies": [body]}));
    let occurrence = s.doc.occurrences.last().unwrap().id;
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    let matrix = [[1.0, 0.0, 0.0, 5.0], [0.0, cos, -sin, 7.0], [0.0, sin, cos, -3.0], [0.0, 0.0, 0.0, 1.0]];
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "matrix": matrix, "capture": true, "move_grounded": true}));
    let found = check(&mut s, json!({}));
    assert_eq!(steps("askew", &found, 8904.0), ["stock", "pocket_1", "opening_1"]);
    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    change(&mut opened, "pocket_1_depth", "5 mm");
    near(&mut opened, 8680.0);
}

/// What an edit cuts away: a pocket deeper than the part has no floor.
#[test]
fn a_trial_names_the_faces_an_edit_would_lose() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_step(&mut pocketed(), dir.path());
    let deep = tried(&mut s, json!({"pocket_1_depth": 12}), json!([]));
    assert!((after(&deep) - (9600.0 - 1120.0 - 360.0)).abs() < 1e-3, "{deep}");
    let gone = deep["gone"].as_array().unwrap_or_else(|| panic!("{deep}"));
    assert!(gone.len() == 1 && gone[0]["step"] == "pocket_1", "{deep}");
}

// Housings (#46294).

/// `s` written to a STEP file by another program, as its header says, and read again.
fn from_elsewhere(s: &mut Session, dir: &Path) -> Session {
    let path = dir.join("housing.step");
    let at = path.to_str().unwrap();
    run(s, "file.export_step", json!({"path": at}));
    let text = std::fs::read_to_string(&path).unwrap();
    let (before, name) = text.split_once("FILE_NAME(").unwrap();
    let (_, after) = name.split_once(");").unwrap();
    std::fs::write(&path, format!("{before}FILE_NAME('part','',(''),(''),'Other','Other','');{after}")).unwrap();
    let mut read = Session::default();
    run(&mut read, "file.insert_step", json!({"path": at}));
    read
}

/// A sketch named `name` on the level `z`.
fn sketch_at(s: &mut Session, name: &str, z: f64) {
    run(s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
}

/// Walls `thickness` thick down from `z` along `lines`, drawn into what they run to.
fn walls(s: &mut Session, z: f64, lines: &[[[f64; 2]; 2]], thickness: f64, draft: f64) {
    let name = format!("Walls at {z}");
    sketch_at(s, &name, z);
    for line in lines {
        run(s, "sketch.line", json!({"points": line}));
    }
    run(s, "sketch.finish", json!({}));
    let curves: Vec<String> = (1..=lines.len()).map(|k| format!("l{k}")).collect();
    let id = if lines.len() > 1 { "solid.web" } else { "solid.rib" };
    run(s, id, json!({"sketch": name, "curves": curves, "thickness": thickness, "draft": format!("{draft} deg"), "direction": "normal"}));
}

/// The block of the housing with its sides leaning, which the plane z = 0 keeps in place.
fn leaning(size: [f64; 3], angle: f64) -> Session {
    let mut s = Session::default();
    block(&mut s, [0.0; 3], size, "new");
    let [x, y, z] = size.map(|d| d / 2.0);
    let faces = json!([[0, y, z], [size[0], y, z], [x, 0, z], [x, size[1], z]]);
    run(&mut s, "solid.draft", json!({"faces": faces, "angle": angle, "neutral": "XY", "pull": [0, 0, 1]}));
    s
}

const HOUSING: [f64; 3] = [60.0, 40.0, 20.0];

/// The part of the issue: 60 × 40 × 20 mm, `draft` in degrees, `wall` thick and open at the top, with a
/// rib of `rib` from wall to wall up to 12 mm.
fn housing(draft: f64, wall: f64, rib: f64) -> Session {
    let mut s = leaning(HOUSING, draft);
    run(&mut s, "solid.shell", json!({"faces": [[30, 20, 20]], "thickness": wall}));
    walls(&mut s, 12.0, &[[[30.0, 1.0], [30.0, 39.0]]], rib, 0.0);
    s
}

/// The volume of `housing`, as it follows from its sizes: of a frustum between two levels, whose
/// sides come in by `t` = tan(draft) of the height, and for the rib of a slab between two walls.
fn housing_volume(draft: f64, wall: f64, rib: f64) -> f64 {
    let (t, c) = (draft.to_radians().det_tan(), draft.to_radians().det_cos());
    // ∫ (a − 2tz)(b − 2tz) dz.
    let frustum = |a: f64, b: f64, [from, to]: [f64; 2]| {
        let upto = |z: f64| a * b * z - (a + b) * t * z * z + 4.0 / 3.0 * t * t * z * z * z;
        upto(to) - upto(from)
    };
    let [a, b, h] = HOUSING;
    let level = 2.0 * wall / c;
    let between = |z: f64| (b - level) * z - t * z * z;
    frustum(a, b, [0.0, h]) - frustum(a - level, b - level, [wall, h]) + rib * (between(12.0) - between(wall))
}

/// The one of `dimensions` of a check with this id: what it measures, and its value.
fn size(check: &Value, id: &str) -> [f64; 2] {
    let all = check["proposal"]["dimensions"].as_array().unwrap();
    let one = all.iter().find(|d| d["id"] == id).unwrap_or_else(|| panic!("no {id} in {all:?}"));
    ["measured", "value"].map(|key| one[key].as_f64().unwrap())
}

/// Every face of the body is in a step; one that leans is in that of its blank too.
fn all_in_steps(check: &Value, count: u64) {
    let steps = check["proposal"]["plan"]["steps"].as_array().unwrap();
    let mut all: Vec<u64> = steps.iter().flat_map(|s| s["faces"].as_array().unwrap()).map(|f| f.as_u64().unwrap()).collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all, (0..count).collect::<Vec<u64>>(), "{steps:?}");
}

#[test]
fn a_housing_is_a_blank_with_a_draft_a_shell_and_a_rib() {
    for (sizes, want) in [([3.0, 2.0, 2.0], 12_239.116), ([5.0, 2.0, 2.0], 12_119.359), ([3.0, 3.0, 2.0], 17_104.716), ([3.0, 2.0, 3.0], 12_591.724)]
    {
        let [draft, wall, rib] = sizes;
        assert!((housing_volume(draft, wall, rib) - want).abs() < 1e-3, "{sizes:?}: {}", housing_volume(draft, wall, rib));
        assert!((volume(&mut housing(draft, wall, rib)) - want).abs() < 1e-3, "{sizes:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_elsewhere(&mut housing(3.0, 2.0, 2.0), dir.path());
    let before = (s.revision, s.doc.features.len());
    let found = check(&mut s, json!({}));
    assert_eq!(steps("housing", &found, 12_239.116), ["stock", "draft_1", "shell_1", "rib_1"]);
    all_in_steps(&found, 15);
    for (id, want) in [
        ("width", 60.0),
        ("height", 40.0),
        ("depth", 20.0),
        ("draft_1", 3.0),
        ("shell_1", 2.0),
        ("rib_1", 2.0),
        ("rib_1_level", 12.0),
        ("rib_1_x", 30.0),
    ] {
        let [measured, value] = size(&found, id);
        assert!((measured - want).abs() < 1e-6 && value == want, "{id}: {measured} and {value}, not {want}");
    }
    // The plane at the bottom keeps the sizes, the top is the other it could be; the shell is open there.
    let (bottom, top) = (step(&found, "draft_1")["neutral"]["face"].clone(), step(&found, "shell_1")["open"].clone());
    assert_eq!(step(&found, "draft_1")["neutrals"], json!([{"face": bottom, "at_mm": 0.0}, {"face": top[0], "at_mm": 20.0}]), "{found}");
    assert_eq!(top.as_array().unwrap().len(), 1, "{found}");

    // Each of them alone, tried first and then in the new design.
    let edits = [("draft_1", 5.0, "5 deg", 12_119.359), ("shell_1", 3.0, "3 mm", 17_104.716), ("rib_1", 3.0, "3 mm", 12_591.724)];
    for (id, to, _, want) in edits {
        let edit = tried(&mut s, json!({id: to}), json!([]));
        assert!((after(&edit) - want).abs() < 1e-3 && edit["broken"] == json!([]), "{id}: {edit}");
    }
    assert_eq!((s.revision, s.doc.features.len()), before, "neither changes the design");
    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    for (id, _, to, want) in edits {
        change(&mut opened, id, to);
        let is = volume(&mut opened);
        assert!((is - want).abs() < 1e-3, "{id}: {is}, not {want}");
        run(&mut opened, "edit.undo", json!({}));
        let is = volume(&mut opened);
        assert!((is - 12_239.116).abs() < 1e-3, "{id}: {is} once it is undone");
    }
    // An angle is no length.
    let wrong = s.execute("inspect.check_timeline", &json!({"trials": [{"set": {"draft_1": 90}}]}));
    assert!(wrong.is_err_and(|e| e.to_string().contains("less than 60 deg")));
}

/// Where the sizes are meant is a choice: 60 × 40 mm at the bottom or what is left of them at the
/// top. Both make the same body, and a changed angle turns the walls about the one chosen.
#[test]
fn a_draft_is_about_the_end_chosen_or_the_one_with_round_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_elsewhere(&mut housing(3.0, 2.0, 2.0), dir.path());
    let found = check(&mut s, json!({}));
    let draft = step(&found, "draft_1");
    let other = json!({"choices": {"neutral": [{"face": draft["faces"][0], "at": draft["neutrals"][1]["face"]}]}});
    let about = check(&mut s, other.clone());
    assert_eq!(steps("about the top", &about, 12_239.116), ["stock", "draft_1", "shell_1", "rib_1"]);
    assert_eq!(step(&about, "draft_1")["neutral"], draft["neutrals"][1]);
    let narrower = 40.0 * 3f64.to_radians().det_tan();
    for (id, want) in [("width", 60.0 - narrower), ("height", 40.0 - narrower), ("draft_1", 3.0), ("shell_1", 2.0), ("rib_1_level", 12.0)] {
        assert!((size(&about, id)[0] - want).abs() < 1e-6, "{id}: {about}");
    }
    // About the top the walls get further apart at the bottom, so there is more of it.
    let set = json!({"draft_1": 5});
    assert!((after(&tried(&mut s, set.clone(), json!([]))) - 12_119.359).abs() < 1e-3);
    let wider = tried_with(&mut s, other, set);
    assert!(wider["broken"] == json!([]) && after(&wider) > 12_239.2, "{wider}");

    // 60 × 40 mm at the top: that is where it is meant.
    let mut made = Session::default();
    block(&mut made, [0.0; 3], HOUSING, "new");
    let faces = json!([[0, 20, 10], [60, 20, 10], [30, 0, 10], [30, 40, 10]]);
    let top = json!({"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut made, "solid.draft", json!({"faces": faces, "angle": 4, "neutral": top, "pull": [0, 0, 1]}));
    let whole = volume(&mut made);
    let mut s = from_elsewhere(&mut made, dir.path());
    let found = check(&mut s, json!({}));
    assert_eq!(steps("from the top", &found, whole), ["stock", "draft_1"]);
    assert!([("width", 60.0), ("height", 40.0), ("draft_1", 4.0)].iter().all(|(id, want)| size(&found, id)[1] == *want), "{found}");
}

/// The block of the housing with a cavity cut into it whose walls are `thick` at x = 0, x = 60, y = 0
/// and y = 40, and its floor `floor`.
fn cavity(thick: [f64; 4], floor: f64) -> Session {
    let mut s = leaning(HOUSING, 3.0);
    let (tan, cos) = (3f64.to_radians().det_tan(), 3f64.to_radians().det_cos());
    let [a, b, c, d] = thick.map(|t| 20.0 * tan + t / cos);
    sketch_at(&mut s, "Cavity", 20.0);
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [a, c], "p1": [60.0 - b, 40.0 - d]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cavity", "distance": floor - 20.0, "taper": "3 deg", "operation": "cut"}));
    s
}

/// One thickness all round is a Shell, whatever made it. With a wall 0.1 mm thicker on one side, or
/// another floor, it is none: then it is a pocket with a draft, which says what is there.
#[test]
fn a_cavity_is_a_shell_only_with_walls_of_one_thickness() {
    let dir = tempfile::tempdir().unwrap();
    let mut even = from_elsewhere(&mut cavity([2.0; 4], 2.0), dir.path());
    let found = check(&mut even, json!({}));
    assert_eq!(steps("even", &found, volume(&mut even)), ["stock", "draft_1", "shell_1"]);
    for (name, thick, floor) in [
        ("one wall 0.1 mm thicker", [2.0, 2.1, 2.0, 2.0], 2.0),
        ("two walls 3 mm thick", [2.0, 2.0, 3.0, 3.0], 2.0),
        ("a floor of 4 mm", [2.0; 4], 4.0),
    ] {
        let mut s = from_elsewhere(&mut cavity(thick, floor), dir.path());
        let whole = volume(&mut s);
        // The steps of the even one do not fit it.
        let mut plan = found["proposal"]["plan"].clone();
        plan["source"] = check(&mut s, json!({}))["proposal"]["plan"]["source"].clone();
        let refused = check(&mut s, json!({"plan": plan}));
        assert!(refused["status"] == "differs" && !refused["differs"].as_array().unwrap().is_empty(), "{name}: {refused}");
        let own = check(&mut s, json!({}));
        assert_eq!(steps(name, &own, whole), ["stock", "draft_1", "pocket_1", "draft_2"], "{name}");
        all_in_steps(&own, 11);
    }
    let thicker = check(&mut even, json!({"values": {"shell_1": 2.1}}));
    assert_eq!(thicker["status"], "differs", "{thicker}");
}

/// A cast housing of 80 × 50 × 25 mm, its sides leaning by `draft` degrees.
#[derive(Clone, Copy)]
struct Casting {
    draft: f64,
    wall: f64,
    /// The radius of its upright edges at the bottom, and of its bottom edge; none where that is 0.
    rounds: [f64; 2],
    /// The thickness of the rib across it, and the level of its top.
    rib: [f64; 2],
    /// The diameter of its two bosses and how far they stand on the floor.
    boss: [f64; 2],
}

const CASTING: Casting = Casting { draft: 2.0, wall: 2.5, rounds: [6.0, 4.0], rib: [2.0, 15.0], boss: [8.0, 11.5] };

/// Its corners are cones, and inside they are rounded by what the wall leaves of the outer radius.
fn casting(c: Casting) -> Session {
    let mut s = Session::default();
    block(&mut s, [0.0; 3], [80.0, 50.0, 25.0], "new");
    let [upright, bottom] = c.rounds;
    fillet(&mut s, json!([[0, 0, 10], [80, 0, 10], [80, 50, 10], [0, 50, 10]]), upright);
    let k = upright * (1.0 - 0.5_f64.sqrt());
    let (x, y) = (80.0 - k, 50.0 - k);
    let walls = json!([[0, 25, 10], [80, 25, 10], [40, 0, 10], [40, 50, 10], [k, k, 10], [x, k, 10], [x, y, 10], [k, y, 10]]);
    run(&mut s, "solid.draft", json!({"faces": walls, "angle": c.draft, "neutral": "XY", "pull": [0, 0, 1]}));
    if bottom > 0.0 {
        run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 0]], "radius": bottom, "tangent_chain": true}));
    }
    run(&mut s, "solid.shell", json!({"faces": [[40, 25, 25]], "thickness": c.wall}));
    let [width, high] = c.boss;
    for x in [20.0, 60.0] {
        let params = json!({"base": [x, 25, 1], "axis": [0, 0, 1], "radius": width / 2.0, "height": high + c.wall - 1.0, "operation": "join"});
        run(&mut s, "solid.cylinder", params);
        bore(&mut s, [x, 25.0, high + c.wall - 10.0], [0.0, 0.0, 1.0], 3.0, 10.0);
    }
    let [thickness, level] = c.rib;
    self::walls(&mut s, level, &[[[40.0, 1.5], [40.0, 48.5]]], thickness, 0.0);
    s
}

#[test]
fn a_cast_housing_is_read_with_its_conical_corners_bosses_and_rib() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_elsewhere(&mut casting(CASTING), dir.path());
    let whole = volume(&mut s);
    let found = check(&mut s, json!({}));
    // The round of the bottom edge is one step before the shell, which makes the inner one.
    let order = steps("casting", &found, whole);
    assert_eq!(order[..5], ["stock", "fillet_1", "draft_1", "fillet_2", "shell_1"], "{order:?}");
    let mut rest = order[5..].to_vec();
    rest.sort_unstable();
    assert_eq!(rest, ["boss_1", "boss_2", "hole_1", "hole_2", "rib_1"]);
    all_in_steps(&found, 49);
    assert_eq!(step(&found, "draft_1")["faces"].as_array().unwrap().len(), 8, "four flat walls and four cones");
    assert_eq!(step(&found, "shell_1")["faces"].as_array().unwrap().len(), 20, "the inner rounds are its");
    for (id, want) in [
        ("width", 80.0),
        ("height", 50.0),
        ("depth", 25.0),
        ("fillet_1", 6.0),
        ("draft_1", 2.0),
        ("fillet_2", 4.0),
        ("shell_1", 2.5),
        ("boss_1_width", 8.0),
        ("hole_1", 3.0),
        ("rib_1", 2.0),
        ("rib_1_level", 15.0),
    ] {
        assert_eq!(size(&found, id)[1], want, "{id}");
    }

    // Each changed alone is the same housing made with the other size.
    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    for (id, to, other) in [
        ("draft_1", "3 deg", Casting { draft: 3.0, ..CASTING }),
        ("shell_1", "3 mm", Casting { wall: 3.0, ..CASTING }),
        ("fillet_1", "8 mm", Casting { rounds: [8.0, 4.0], ..CASTING }),
        ("fillet_2", "5 mm", Casting { rounds: [6.0, 5.0], ..CASTING }),
        ("rib_1", "3 mm", Casting { rib: [3.0, 15.0], ..CASTING }),
        ("rib_1_level", "18 mm", Casting { rib: [2.0, 18.0], ..CASTING }),
    ] {
        change(&mut opened, id, to);
        let (is, want) = (volume(&mut opened), volume(&mut casting(other)));
        assert!((is - want).abs() < 1e-6 * want, "{id}: {is}, not {want}");
        run(&mut opened, "edit.undo", json!({}));
    }
    near(&mut opened, whole);
}

/// A molded housing of 100 × 60 × 30 mm with a draft of 1° and walls of `wall`, rounded outside by
/// 8 mm and 3 mm: four bored bosses that stand 20 mm on its floor, each joined to a side by a rib with a draft of its own, and two
/// webs of 1.5 mm that cross on its floor.
fn molding(wall: f64) -> Session {
    let mut s = Session::default();
    block(&mut s, [0.0; 3], [100.0, 60.0, 30.0], "new");
    fillet(&mut s, json!([[0, 0, 10], [100, 0, 10], [100, 60, 10], [0, 60, 10]]), 8.0);
    let k = 8.0 * (1.0 - 0.5_f64.sqrt());
    let (x, y) = (100.0 - k, 60.0 - k);
    let sides = json!([[0, 30, 10], [100, 30, 10], [50, 0, 10], [50, 60, 10], [k, k, 10], [x, k, 10], [x, y, 10], [k, y, 10]]);
    run(&mut s, "solid.draft", json!({"faces": sides, "angle": 1, "neutral": "XY", "pull": [0, 0, 1]}));
    run(&mut s, "solid.fillet", json!({"edges": [[50, 0, 0]], "radius": 3, "tangent_chain": true}));
    run(&mut s, "solid.shell", json!({"faces": [[50, 30, 30]], "thickness": wall}));
    for (x, y) in [(14, 14), (86, 14), (86, 46), (14, 46)] {
        let params = json!({"base": [x, y, 1], "axis": [0, 0, 1], "radius": 3, "height": wall + 19.0, "operation": "join"});
        run(&mut s, "solid.cylinder", params);
        bore(&mut s, [f64::from(x), f64::from(y), wall + 5.0], [0.0, 0.0, 1.0], 2.5, 15.0);
    }
    let to_boss = |x: [f64; 2], y: f64| [[x[0], y], [x[1], y]];
    let ribs = [to_boss([1.0, 13.0], 14.0), to_boss([99.0, 87.0], 14.0), to_boss([1.0, 13.0], 46.0), to_boss([99.0, 87.0], 46.0)];
    walls(&mut s, 16.0, &ribs, 1.2, 0.5);
    walls(&mut s, 12.0, &[[[50.0, 1.0], [50.0, 59.0]], [[1.0, 30.0], [99.0, 30.0]]], 1.5, 0.0);
    s
}

#[test]
fn a_molded_housing_is_read_with_its_bosses_ribs_and_webs() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_elsewhere(&mut molding(2.0), dir.path());
    let whole = volume(&mut s);
    let found = check(&mut s, json!({}));
    let order = steps("molding", &found, whole);
    assert_eq!(order[..5], ["stock", "fillet_1", "draft_1", "fillet_2", "shell_1"], "{order:?}");
    let count = |sort: &str| order.iter().filter(|id| id.starts_with(sort)).count();
    assert_eq!([count("boss"), count("hole"), count("web") + count("rib")], [4, 4, 2], "{order:?}");
    all_in_steps(&found, 83);

    // Thicker walls leave less room for the ribs and webs, which go on to where the walls are then;
    // the bosses are as high on the floor as before.
    let edit = tried(&mut s, json!({"shell_1": 2.5}), json!([]));
    let want = volume(&mut molding(2.5));
    assert!((after(&edit) - want).abs() < 1e-6 * want && edit["broken"] == json!([]), "{want}: {edit}");
}

/// The housing with a boss of 8 mm up to 11 mm on its floor, and a ⌀3 bore 6 mm deep in that.
fn with_a_boss() -> Session {
    let mut s = housing(3.0, 2.0, 2.0);
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 1], "axis": [0, 0, 1], "radius": 4, "height": 10, "operation": "join"}));
    bore(&mut s, [15.0, 20.0, 5.0], [0.0, 0.0, 1.0], 3.0, 10.0);
    s
}

/// What stands in the housing can be made in another order, as early as what it stands on is there;
/// the draft and the shell stay before it. Each order makes the same body, and its dimensions are
/// there whatever is made first.
#[test]
fn what_stands_in_a_housing_can_be_made_earlier() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_elsewhere(&mut with_a_boss(), dir.path());
    let whole = volume(&mut s);
    assert!((whole - 12_239.116 - PI * (16.0 * 9.0 - 2.25 * 6.0)).abs() < 1e-3, "{whole}");
    let found = check(&mut s, json!({}));
    let order = steps("as proposed", &found, whole);
    assert_eq!(order[..3], ["stock", "draft_1", "shell_1"]);
    let mut rest = order[3..].to_vec();
    rest.sort_unstable();
    assert_eq!(rest, ["boss_1", "hole_1", "rib_1"]);
    for (ask, want) in [
        (vec!["rib_1"], ["rib_1", "boss_1", "hole_1"]),
        (vec!["boss_1"], ["boss_1", "rib_1", "hole_1"]),
        (vec!["boss_1", "hole_1"], ["boss_1", "hole_1", "rib_1"]),
        // Neither is there before what it is made in.
        (vec!["hole_1", "rib_1"], ["rib_1", "boss_1", "hole_1"]),
        (vec!["shell_1", "rib_1"], ["rib_1", "boss_1", "hole_1"]),
    ] {
        let first: Vec<Value> = ask.iter().map(|id| face(&found, id)).collect();
        let other = json!({"choices": {"first": first}});
        let now = check(&mut s, other.clone());
        let order = steps(&format!("{ask:?} first"), &now, whole);
        assert_eq!(order[..3], ["stock", "draft_1", "shell_1"], "{ask:?}");
        assert!(order[3] == want[0] || ask.contains(&"hole_1"), "{ask:?}: {order:?}");
        let at = |id: &str| order.iter().position(|o| o == id).unwrap();
        assert!(at("boss_1") < at("hole_1"), "{ask:?}: {order:?}");
        let edit = tried_with(&mut s, other, json!({"rib_1": 3}));
        assert!((after(&edit) - whole - 352.608).abs() < 1e-3 && edit["broken"] == json!([]), "{ask:?}: {edit}");
    }
}

/// A rib with a draft of its own in a housing with another: both are read, and each is changed
/// alone. At its foot, 10 mm below its top, the rib is 20 tan 1° thicker.
#[test]
fn a_rib_keeps_its_own_draft_in_a_drafted_housing() {
    let dir = tempfile::tempdir().unwrap();
    let made = |draft: f64, rib: f64, lean: f64| {
        let mut s = leaning(HOUSING, draft);
        run(&mut s, "solid.shell", json!({"faces": [[30, 20, 20]], "thickness": 2}));
        walls(&mut s, 12.0, &[[[30.0, 1.0], [30.0, 39.0]]], rib, lean);
        s
    };
    let mut s = from_elsewhere(&mut made(3.0, 1.5, 1.0), dir.path());
    let whole = volume(&mut s);
    let found = check(&mut s, json!({}));
    assert_eq!(steps("leaning rib", &found, whole), ["stock", "draft_1", "shell_1", "rib_1"]);
    all_in_steps(&found, 15);
    assert_eq!((size(&found, "draft_1")[1], size(&found, "rib_1")[1], size(&found, "rib_1_draft")[1]), (3.0, 1.5, 1.0));
    for (id, to, mut other) in [("rib_1_draft", 2.0, made(3.0, 1.5, 2.0)), ("draft_1", 4.0, made(4.0, 1.5, 1.0)), ("rib_1", 2.5, made(3.0, 2.5, 1.0))]
    {
        let (edit, want) = (tried(&mut s, json!({id: to}), json!([])), volume(&mut other));
        assert!((after(&edit) - want).abs() < 1e-3 && edit["broken"] == json!([]), "{id}: {edit}, not {want}");
    }
}

/// A dome no step makes: on the floor of the housing, or on both sides of a wall. It stays in the base body
/// and is named; the rib, and what else can be taken off, are features. A plan that is given back
/// makes the same.
#[test]
fn what_a_housing_has_besides_stays_in_its_base() {
    let dir = tempfile::tempdir().unwrap();
    for (name, center, radius) in [("on the floor", [15.0, 20.0, 2.0], 4.0), ("through a wall", [0.5, 20.0, 8.0], 4.0)] {
        let mut made = housing(3.0, 2.0, 2.0);
        run(&mut made, "solid.sphere", json!({"center": center, "radius": radius, "operation": "join"}));
        let mut s = from_elsewhere(&mut made, dir.path());
        let whole = volume(&mut s);
        let alone = check(&mut s, json!({"kinds": ["features"]}));
        assert_eq!(alone["status"], "not_checked", "{name}: {alone}");
        let kept = json!({"kinds": ["features"], "partial": true});
        let part = check(&mut s, kept.clone());
        let order = steps(name, &part, whole);
        assert!(order[0] == "base" && order.contains(&"rib_1".to_owned()), "{name}: {order:?}");
        assert!(!part["proposal"]["unresolved"].as_array().unwrap().is_empty(), "{name}: {part}");
        let edit = tried_with(&mut s, kept.clone(), json!({"rib_1": 3}));
        assert!((after(&edit) - whole - 352.608).abs() < 1e-3 && edit["broken"] == json!([]), "{name}: {edit}");
        let mut given = kept;
        given["plan"] = part["proposal"]["plan"].clone();
        assert_eq!(steps(name, &check(&mut s, given), whole), order, "{name}: given back");
    }
}

/// Taken into the design it came to, beside the imported one: that is as it was, and the new one is
/// edited by its thickness.
#[test]
fn a_housing_is_rebuilt_in_the_design_it_is_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_elsewhere(&mut housing(3.0, 2.0, 2.0), dir.path());
    let (_, before) = all_of(&mut s);
    let reply = run(&mut s, "import.rebuild_timeline", json!({"here": true}));
    assert_eq!(reply["check"]["status"], "matches", "{reply}");
    let (_, now) = all_of(&mut s);
    assert!(now.len() == before.len() + 1 && before.iter().all(|b| now.contains(b)), "{now:?}");
    near(&mut s, 2.0 * 12_239.116);
    change(&mut s, "shell_1", "3 mm");
    near(&mut s, 12_239.116 + 17_104.716);
    change(&mut s, "rib_1_level", "16 mm");
    let taller = 4.0 * 2.0 * (40.0 - 2.0 * (14.0 * 3f64.to_radians().det_tan() + 3.0 / 3f64.to_radians().det_cos()));
    near(&mut s, 12_239.116 + 17_104.716 + taller);
}

/// The open box of 80 × 50 × 25 mm with walls of 2.5 mm the next parts are made in.
fn open_box() -> Session {
    let mut s = Session::default();
    block(&mut s, [0.0; 3], [80.0, 50.0, 25.0], "new");
    run(&mut s, "solid.shell", json!({"faces": [[40, 25, 25]], "thickness": 2.5}));
    s
}

/// Its volume with walls of `t` and something of `more` in it.
fn box_volume(t: f64, more: f64) -> f64 {
    80.0 * 50.0 * 25.0 - (80.0 - 2.0 * t) * (50.0 - 2.0 * t) * (25.0 - t) + more
}

/// Thin walls that cross, stand side by side, lean, end in the open, lie across or go up to the rim,
/// each with the volume of what stands in the box, and that with one size changed.
#[test]
fn thin_walls_are_a_rib_or_a_web() {
    let dir = tempfile::tempdir().unwrap();
    let (long, wide) = ([[1.0, 25.0], [79.0, 25.0]], [[40.0, 1.0], [40.0, 49.0]]);
    // Of a wall `t` thick at the top, 12.5 mm high on the floor and `l` long between two others.
    let wall = |t: f64, l: f64| t * 12.5 * l;
    // Leaning by 1° each side: 2·tan 1°·12.5/2 thicker at half height.
    let lean = 12.5 * 1f64.to_radians().det_tan();
    let crossed = |t: f64| wall(t, 75.0) + wall(t, 45.0) - t * t * 12.5;
    type Case<'a> = (&'a str, f64, &'a [[[f64; 2]; 2]], f64, f64, &'a str, f64, (&'a str, f64, f64));
    let cases: [Case<'_>; 8] = [
        ("one", 15.0, &[wide], 2.0, 0.0, "rib_1", wall(2.0, 45.0), ("rib_1", 3.0, wall(3.0, 45.0))),
        ("leaning", 15.0, &[wide], 1.5, 1.0, "rib_1", wall(1.5 + lean, 45.0), ("rib_1", 2.0, wall(2.0 + lean, 45.0))),
        ("crossing", 15.0, &[wide, long], 2.0, 0.0, "web_1", crossed(2.0), ("web_1", 2.4, crossed(2.4))),
        (
            "side by side",
            15.0,
            &[[[30.0, 1.0], [30.0, 49.0]], [[50.0, 1.0], [50.0, 49.0]]],
            2.0,
            0.0,
            "web_1",
            2.0 * wall(2.0, 45.0),
            ("web_1_x_2", 60.0, 2.0 * wall(2.0, 45.0)),
        ),
        // The second ends at the first, and goes on with it when that is moved.
        (
            "ending at another",
            15.0,
            &[wide, [[1.0, 25.0], [40.0, 25.0]]],
            2.0,
            0.0,
            "web_1",
            wall(2.0, 45.0 + 36.5),
            ("web_1_x", 50.0, wall(2.0, 45.0 + 46.5)),
        ),
        (
            "a grid",
            15.0,
            &[[[30.0, 1.0], [30.0, 49.0]], [[50.0, 1.0], [50.0, 49.0]], long],
            2.0,
            0.0,
            "web_1",
            2.0 * crossed(2.0) - wall(2.0, 75.0),
            ("web_1", 2.4, 2.0 * crossed(2.4) - wall(2.4, 75.0)),
        ),
        ("up to the rim", 25.0, &[wide], 2.0, 0.0, "rib_1", 2.0 * 22.5 * 45.0, ("rib_1", 1.0, 22.5 * 45.0)),
        ("ending in the open", 15.0, &[[[1.0, 25.0], [30.0, 25.0]]], 2.0, 0.0, "rib_1", wall(2.0, 27.5), ("rib_1_end", 35.0, wall(2.0, 32.5))),
    ];
    for (name, level, lines, thickness, draft, id, more, (size, to, then)) in cases {
        let mut made = open_box();
        walls(&mut made, level, lines, thickness, draft);
        let mut s = from_elsewhere(&mut made, dir.path());
        let found = check(&mut s, json!({}));
        assert_eq!(steps(name, &found, box_volume(2.5, more)), ["stock", "shell_1", id], "{name}");
        assert_eq!(step(&found, id)["kind"], if lines.len() > 1 { "web" } else { "rib" }, "{name}");
        let edit = tried(&mut s, json!({size: to}), json!([]));
        assert!((after(&edit) - box_volume(2.5, then)).abs() < 1e-3 && edit["broken"] == json!([]), "{name}: {edit}");
    }

    // A shelf between two walls, which a rib is that lies.
    let mut made = open_box();
    block(&mut made, [1.0, 1.0, 12.0], [39.0, 48.0, 2.0], "join");
    let mut s = from_elsewhere(&mut made, dir.path());
    let found = check(&mut s, json!({}));
    assert_eq!(steps("shelf", &found, box_volume(2.5, 37.5 * 45.0 * 2.0)), ["stock", "shell_1", "rib_1"]);
    let edit = tried(&mut s, json!({"rib_1_level": 50}), json!([]));
    assert!((after(&edit) - box_volume(2.5, 47.5 * 45.0 * 2.0)).abs() < 1e-3, "{edit}");
}

/// A wall with an edge that runs down from the side to the floor: 17.5 mm each way at its foot and
/// 2 mm thick.
#[test]
fn a_gusset_is_a_rib() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = open_box();
    run(&mut made, "sketch.create", json!({"name": "Edge", "plane": {"origin": [0, 25, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut made, "sketch.line", json!({"points": [[1, 21.5], [21.5, 1]]}));
    run(&mut made, "sketch.finish", json!({}));
    run(&mut made, "solid.rib", json!({"sketch": "Edge", "curves": ["l1"], "thickness": 2}));
    let mut s = from_elsewhere(&mut made, dir.path());
    let found = check(&mut s, json!({}));
    let corner = 17.5 * 17.5 / 2.0;
    assert_eq!(steps("gusset", &found, box_volume(2.5, 2.0 * corner)), ["stock", "shell_1", "rib_1"]);
    let edit = tried(&mut s, json!({"rib_1": 3}), json!([]));
    assert!((after(&edit) - box_volume(2.5, 3.0 * corner)).abs() < 1e-3 && edit["broken"] == json!([]), "{edit}");
    // It ends at the next face there is. Beside the body it came from that is one of that body, so
    // it is made in a design of its own, and here nothing is left of it.
    let before = all_of(&mut s);
    let why = s.execute("import.rebuild_timeline", &json!({"here": true})).unwrap_err().to_string();
    assert!(why.contains("`Rib 1` runs on to the next body"), "{why}");
    assert!(all_of(&mut s) == before);
    let (_, mut own) = rebuild(&mut s, dir.path(), json!({}));
    near(&mut own, box_volume(2.5, 2.0 * corner));
}

/// A boss on the floor of a cavity that a rib joins to a wall, lower than it or as high, and with a
/// bore in it.
#[test]
fn a_boss_joined_to_a_wall_by_a_rib_is_read_with_it() {
    let dir = tempfile::tempdir().unwrap();
    for (level, bored) in [(12.0, false), (14.0, false), (14.0, true)] {
        let mut made = open_box();
        run(&mut made, "solid.cylinder", json!({"base": [20, 25, 1], "axis": [0, 0, 1], "radius": 4, "height": 13, "operation": "join"}));
        walls(&mut made, level, &[[[1.0, 25.0], [18.0, 25.0]]], 2.0, 0.0);
        let mut want = vec!["stock", "shell_1", "boss_1"];
        if bored {
            bore(&mut made, [20.0, 25.0, 4.0], [0.0, 0.0, 1.0], 3.0, 10.0);
            want.push("hole_1");
        }
        want.push("rib_1");
        let mut s = from_elsewhere(&mut made, dir.path());
        let whole = volume(&mut s);
        let found = check(&mut s, json!({}));
        let name = format!("{level} mm high, bored: {bored}");
        assert_eq!(steps(&name, &found, whole), want, "{name}");
        // Between the wall at 2.5 mm and the round of the boss, which comes 4 − √(16 − (t/2)²) nearer
        // at its sides: 13.5·t + 4·t − the part of the circle as wide as it.
        let area = |t: f64| {
            let half = t / 2.0;
            13.5 * t + 4.0 * t - (half * (16.0 - half * half).sqrt() + 16.0 * (half / 4.0).det_asin())
        };
        let more = (area(3.0) - area(2.0)) * (level - 2.5);
        let edit = tried(&mut s, json!({"rib_1": 3}), json!([]));
        assert!((after(&edit) - whole - more).abs() < 1e-3 && edit["broken"] == json!([]), "{name}: {edit}");
    }
}

/// Of a converted mesh its surfaces are fitted ones: read the same where they fit, also the cones in
/// the corners.
#[test]
fn a_housing_from_a_mesh_has_the_same_steps() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = as_mesh(&mut housing(3.0, 2.0, 2.0), dir.path());
    let found = check(&mut s, json!({}));
    assert_eq!(steps("housing", &found, 12_239.116), ["stock", "draft_1", "shell_1", "rib_1"]);
    let edit = tried(&mut s, json!({"shell_1": 3}), json!([]));
    assert!((after(&edit) - 17_104.716).abs() < 1e-2, "{edit}");

    let plain = Casting { rounds: [6.0, 0.0], ..CASTING };
    let mut s = as_mesh(&mut casting(plain), dir.path());
    let found = check(&mut s, json!({}));
    assert!(found["status"] == "matches", "{found}");
    for id in ["fillet_1", "draft_1", "shell_1", "boss_1", "boss_2", "hole_1", "hole_2", "rib_1"] {
        step(&found, id);
    }
    assert_eq!(size(&found, "draft_1")[1], 2.0);
    let edit = tried(&mut s, json!({"draft_1": 3}), json!([]));
    let want = volume(&mut casting(Casting { draft: 3.0, ..plain }));
    assert!((after(&edit) - want).abs() < 1e-3 * want, "{edit}, not {want}");
}
