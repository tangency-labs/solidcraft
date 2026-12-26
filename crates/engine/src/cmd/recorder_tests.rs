use serde_json::{Value, json};

use crate::Session;
use crate::schema::ParamCheck;

fn strict_session() -> Session {
    Session { param_check: ParamCheck::Strict, ..Session::default() }
}

fn volume_mm3(s: &mut Session) -> f64 {
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    m["total"]["volume_mm3"].as_f64().unwrap_or(0.0)
}

#[test]
fn live_record_emit_preflight_and_single_undo_replay_reproduces_exact_volume() {
    let mut s = strict_session();
    let started = s.execute("recorder.start", &json!({ "name": "Plate With Boss" })).unwrap();
    assert_eq!(started["state"], "recording");
    assert_eq!(started["steps"], 0);

    // Record a 40 x 30 x 10 mm base box + a 20 x 10 x 5 mm extruded boss on top.
    s.execute("solid.box", &json!({ "length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate" })).unwrap();
    s.execute("sketch.create", &json!({ "plane": "XY", "offset": 10 })).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({ "p0": [10, 10], "p1": [30, 20] })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({ "distance": 5, "operation": "join" })).unwrap();

    // Read-only commands and failed commands must be skipped by default.
    s.execute("inspect.measure", &json!({})).unwrap();
    assert!(s.execute("solid.box", &json!({ "length": 10, "width": 10 })).is_err());

    let stopped = s.execute("recorder.stop", &json!({})).unwrap();
    assert_eq!(stopped["state"], "idle");
    assert_eq!(stopped["steps"], 5);
    assert_eq!(stopped["enabled_steps"], 5);

    let expected_volume = 40.0 * 30.0 * 10.0 + 20.0 * 10.0 * 5.0; // 13,000 mm^3
    assert!((volume_mm3(&mut s) - expected_volume).abs() < 1e-3);

    let inspected = s.execute("recorder.inspect", &json!({})).unwrap();
    let ts = inspected["typescript"].as_str().unwrap().to_owned();
    assert!(ts.contains("solid.box("), "{ts}");
    assert!(ts.contains("sketch.rectangle.two_point("), "{ts}");
    assert!(ts.contains("solid.extrude("), "{ts}");

    // Preflight on the emitted TypeScript passes cleanly.
    let pre = s.execute("recorder.preflight", &json!({ "source": &ts })).unwrap();
    assert_eq!(pre["ok"], true, "{pre:?}");
    assert_eq!(pre["commands_checked"], 5);
    assert_eq!(pre["issues"].as_array().unwrap().len(), 0);

    // Replay the TypeScript on a fresh empty design and verify exact geometry + single Undo step.
    let mut fresh = strict_session();
    assert_eq!(fresh.undo.len(), 0);
    let replayed = fresh.execute("recorder.replay", &json!({ "source": &ts })).unwrap();
    assert_eq!(replayed["commands_run"], 5);
    assert_eq!(replayed["changed"], true);
    assert!((volume_mm3(&mut fresh) - expected_volume).abs() < 1e-3);
    assert_eq!(fresh.undo.len(), 1, "entire replay collapses to one Undo step");

    // One single edit.undo restores the empty design cleanly.
    fresh.execute("edit.undo", &json!({})).unwrap();
    assert!(fresh.doc.features.is_empty());
    assert_eq!(volume_mm3(&mut fresh), 0.0);
}

#[test]
fn undo_and_redo_collapse_recorded_steps_cleanly() {
    let mut s = strict_session();
    s.execute("recorder.start", &json!({ "collapse_undo": true })).unwrap();

    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "body_name": "A" })).unwrap();
    s.execute("solid.box", &json!({ "length": 20, "width": 20, "height": 5, "corner": [30, 0, 0], "body_name": "B" })).unwrap();
    assert_eq!(s.recorder.steps.len(), 2);

    // Undo pops step B cleanly.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.recorder.steps.len(), 1);
    assert_eq!(s.recorder.steps[0].params["body_name"], "A");

    // Immediate Redo restores step B cleanly.
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.recorder.steps.len(), 2);
    assert_eq!(s.recorder.steps[1].params["body_name"], "B");

    // Undo again and take a new path: cylinder C replaces B in the recording.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("solid.cylinder", &json!({ "diameter": 10, "height": 12, "base": [25, 0, 0], "body_name": "C" })).unwrap();
    assert_eq!(s.recorder.steps.len(), 2);
    assert_eq!(s.recorder.steps[0].command, "solid.box");
    assert_eq!(s.recorder.steps[1].command, "solid.cylinder");
}

#[test]
fn pause_resume_and_edit_step_control_what_is_captured_and_emitted() {
    let mut s = strict_session();
    s.execute("recorder.start", &json!({})).unwrap();
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "body_name": "First" })).unwrap();

    let paused = s.execute("recorder.pause", &json!({})).unwrap();
    assert_eq!(paused["state"], "paused");
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Skipped" })).unwrap();

    let resumed = s.execute("recorder.resume", &json!({})).unwrap();
    assert_eq!(resumed["state"], "recording");
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Third" })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();

    let steps = s.execute("recorder.inspect", &json!({})).unwrap()["steps"].as_array().unwrap().clone();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["params"]["body_name"], "First");
    assert_eq!(steps[1]["params"]["body_name"], "Third");

    // Disable step 1 and verify emitted code skips it.
    let id1 = steps[0]["id"].as_u64().unwrap();
    let edited = s.execute("recorder.edit_step", &json!({ "id": id1, "enabled": false })).unwrap();
    assert_eq!(edited["enabled"], false);
    assert_eq!(edited["enabled_steps"], 1);
    let ts = s.execute("recorder.inspect", &json!({})).unwrap()["typescript"].as_str().unwrap().to_owned();
    assert!(!ts.contains("First") && ts.contains("Third"), "{ts}");

    // Delete step 1.
    let del = s.execute("recorder.edit_step", &json!({ "id": id1, "delete": true })).unwrap();
    assert_eq!(del["deleted"], true);
    assert_eq!(del["steps"], 1);

    // Unknown step id is refused.
    assert!(s.execute("recorder.edit_step", &json!({ "id": 99999, "enabled": false })).is_err());
}

#[test]
fn preflight_reports_all_command_and_key_mistakes_in_one_pass() {
    let mut s = strict_session();
    let bad_ts = r#"
parameters.lsit({});
solid.box({ length: 20, width: 10, hieght: 5 });
recorder.start({});
"#;
    let res = s.execute("recorder.preflight", &json!({ "source": bad_ts })).unwrap();
    assert_eq!(res["ok"], false);
    let issues = res["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 3, "{issues:?}");

    assert_eq!(issues[0]["kind"], "unknown_command");
    assert_eq!(issues[0]["line"], 2);
    assert_eq!(issues[0]["suggestion"], "parameters.list");

    assert_eq!(issues[1]["kind"], "unknown_key");
    assert_eq!(issues[1]["line"], 3);
    assert_eq!(issues[1]["key"], "hieght");
    assert_eq!(issues[1]["suggestion"], "height");

    assert_eq!(issues[2]["kind"], "refused_command");
    assert_eq!(issues[2]["line"], 4);

    // Non-erasable TypeScript syntax is refused at its exact line.
    let syn = s.execute("recorder.preflight", &json!({ "source": "const x = 1;\nenum Mode { A }\n" })).unwrap();
    assert_eq!(syn["ok"], false);
    assert_eq!(syn["issues"][0]["kind"], "syntax");
    assert_eq!(syn["issues"][0]["line"], 2);
}

#[test]
fn failed_replay_rolls_back_atomically_and_leaves_design_untouched() {
    let mut s = strict_session();
    let script = r#"
solid.box({ length: 20, width: 20, height: 10, body_name: "ShouldRollBack" });
solid.box({ length: 10, width: 10 });
"#;
    let err = s.execute("recorder.replay", &json!({ "source": script })).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("line 3") || msg.contains("solid.box"), "{msg}");
    assert!(s.doc.features.is_empty(), "rolled back design has no features");
    assert_eq!(s.undo.len(), 0, "failed replay adds no Undo step");
}

#[test]
fn export_writes_valid_typescript_and_json_command_scripts() {
    let mut s = strict_session();
    s.execute("recorder.start", &json!({ "name": "Simple Cube" })).unwrap();
    s.execute("solid.box", &json!({ "length": 15, "width": 15, "height": 15, "body_name": "Cube" })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();

    let dir = std::env::temp_dir().join(format!("solidcraft-recorder-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let ts_path = dir.join("cube.ts");
    let json_path = dir.join("cube.json");

    let exp_ts = s.execute("recorder.export", &json!({ "format": "ts_script", "path": ts_path })).unwrap();
    assert_eq!(exp_ts["format"], "ts_script");
    assert_eq!(exp_ts["steps"], 1);
    assert!(ts_path.is_file());

    let exp_json = s.execute("recorder.export", &json!({ "format": "script_json", "path": json_path })).unwrap();
    assert_eq!(exp_json["format"], "script_json");
    assert_eq!(exp_json["steps"], 1);
    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(parsed["commands"][0]["command"], "solid.box");

    // Replaying the exported JSON command script through Session::run_script builds the exact 15^3 cube.
    let mut check = strict_session();
    check.run_script(&parsed).unwrap();
    assert!((volume_mm3(&mut check) - 3375.0).abs() < 1e-3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strict_contracts_reject_unknown_keys_on_recorder_commands() {
    let mut s = strict_session();
    assert!(s.execute("recorder.start", &json!({ "bogus": true })).is_err());
    assert!(s.execute("recorder.preflight", &json!({ "src": "1" })).is_err());
    assert!(s.execute("recorder.replay", &json!({ "code": "1" })).is_err());
    assert!(s.execute("recorder.export", &json!({ "fmt": "ts_script" })).is_err());
}

#[test]
fn undo_collapses_past_read_steps_and_multiline_name_stays_commented() {
    let mut s = strict_session();
    s.execute("recorder.start", &json!({ "name": "Plate\nWith Boss", "include_reads": true, "collapse_undo": true })).unwrap();
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "body_name": "A" })).unwrap();
    s.execute("inspect.measure", &json!({})).unwrap();
    assert_eq!(s.recorder.steps.len(), 2);

    // Undoing removes the Box step even though inspect.measure was recorded after it.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.recorder.steps.len(), 1);
    assert_eq!(s.recorder.steps[0].command, "inspect.measure");

    // Multi-line recording name stays fully commented so preflight passes.
    let ts = s.recorder.emit_typescript();
    assert!(ts.contains("// Plate\n// With Boss"), "{ts}");
    let pre = s.execute("recorder.preflight", &json!({ "source": ts })).unwrap();
    assert_eq!(pre["ok"], true, "{pre:?}");
}

#[test]
fn accept_commands_captures_computed_dialog_transactions_and_file_scope_registers_export() {
    let mut s = strict_session();
    s.execute("recorder.start", &json!({})).unwrap();
    let computed = s
        .scratch()
        .compute_commands(&[("solid.box".to_owned(), json!({ "length": 12, "width": 8, "height": 5, "body_name": "DialogBox" }))], None)
        .unwrap();
    s.accept_commands(computed).unwrap();
    assert_eq!(s.recorder.steps.len(), 1);
    assert_eq!(s.recorder.steps[0].command, "solid.box");
    assert_eq!(s.recorder.steps[0].params["body_name"], "DialogBox");

    // Plugin file-command group includes recorder.export.
    assert_eq!(crate::plugin::command_group_for("recorder.export", &json!({})), Some("file"));
}

#[test]
fn recorded_body_creation_rebinds_body_name_so_fillet_replays_on_empty_design() {
    let mut s = strict_session();
    // Create two unrelated boxes first so the recorded box is auto-named `Body3`.
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [-40, 0, 0] })).unwrap();
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [-20, 0, 0] })).unwrap();

    s.execute("recorder.start", &json!({})).unwrap();
    let created = s.execute("solid.box", &json!({ "length": 20, "width": 20, "height": 20, "operation": "new" })).unwrap();
    let body3 = created["created_bodies"][0].as_str().unwrap().to_owned();
    assert_eq!(body3, "Body3");
    let faces = s.execute("model.faces", &json!({ "body": &body3 })).unwrap();
    let top_face = faces["faces"][0]["name"].as_str().unwrap().to_owned();
    s.execute("solid.fillet", &json!({ "body": body3, "faces": [top_face], "radius": "2 mm" })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();

    let ts = s.recorder.emit_typescript();
    assert!(ts.contains("const body1 = step1.created_bodies?.[0]"), "{ts}");
    assert!(ts.contains("body: body1"), "{ts}");

    // Preflight passes cleanly on the bound TypeScript.
    let pre = s.execute("recorder.preflight", &json!({ "source": &ts })).unwrap();
    assert_eq!(pre["ok"], true, "{pre:?}");

    // Replay on a completely empty design (where Box becomes Body1, not Body3) succeeds cleanly!
    let mut fresh = strict_session();
    let replayed = fresh.execute("recorder.replay", &json!({ "source": &ts })).unwrap();
    assert_eq!(replayed["commands_run"], 2);
    assert_eq!(replayed["changed"], true);
    assert_eq!(fresh.doc.features.len(), 2);
    assert!(volume_mm3(&mut fresh) > 7000.0 && volume_mm3(&mut fresh) < 8000.0);
}
