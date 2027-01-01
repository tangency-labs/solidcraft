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
    assert!(moved["moved"].as_array().unwrap().iter().all(|m| m["step"] == "hole_1"), "{moved}");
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
    let (_, mut opened) = rebuild(&mut s, dir.path(), asked);
    assert_eq!(opened.world_state().unwrap().bodies.len(), 1, "one body");
    near(&mut opened, 8904.0);
    change(&mut opened, "wide", "44 mm");
    near(&mut opened, 8904.0 + 4.0 * 240.0);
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
