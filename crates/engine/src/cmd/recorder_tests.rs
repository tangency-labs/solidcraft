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
    // Includes the synthesized `model.select` query between `solid.box` and `solid.fillet`.
    assert!(ts.contains("model.select("), "{ts}");
    assert_eq!(replayed["commands_run"], 3);
    assert_eq!(replayed["changed"], true);
    assert_eq!(fresh.doc.features.len(), 2);
    assert!(volume_mm3(&mut fresh) > 7000.0 && volume_mm3(&mut fresh) < 8000.0);
}

#[test]
fn recorder_strips_view_rebinds_sketch_and_compound_feature_tags() {
    let mut s = strict_session();
    // Distractor box and sketch so the recorded resources are named Body2 / Sketch2.
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [-40, 0, 0] })).unwrap();
    s.execute("sketch.create", &json!({ "plane": "XY" })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    s.execute("recorder.start", &json!({})).unwrap();
    let created = s.execute("solid.box", &json!({ "length": 30, "width": 20, "height": 10, "corner": [0, 0, 0], "operation": "new" })).unwrap();
    let body = created["created_bodies"][0].as_str().unwrap().to_owned();
    let box_feat = created["feature"].as_u64().unwrap();

    let sk = s.execute("sketch.create", &json!({ "plane": "XY", "offset": 10 })).unwrap();
    let sk_name = sk["name"].as_str().unwrap().to_owned();
    assert_eq!(sk_name, "Sketch2");
    s.execute("sketch.point", &json!({ "point": [10, 10], "id": "pt1" })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.hole", &json!({ "body": &body, "sketch": &sk_name, "points": ["pt1"], "diameter": 6, "depth": 10 })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();

    let expected_vol = 30.0 * 20.0 * 10.0 - std::f64::consts::PI * 3.0 * 3.0 * 10.0;
    let recorded_vol = {
        let m = s.execute("inspect.measure", &json!({ "bodies": [&body] })).unwrap();
        m["total"]["volume_mm3"].as_f64().unwrap()
    };
    assert!((recorded_vol - expected_vol).abs() < 5.0, "recorded={recorded_vol} expected={expected_vol}");

    let ts = s.recorder.emit_typescript();
    assert!(ts.contains("const sketch1 = step2.name ?? \"Sketch2\";"), "{ts}");
    assert!(ts.contains("sketch: sketch1"), "{ts}");

    // Preflight passes cleanly and replay on an empty design matches volume exactly.
    let pre = s.execute("recorder.preflight", &json!({ "source": &ts })).unwrap();
    assert_eq!(pre["ok"], true, "{pre:?}");
    let mut fresh = strict_session();
    fresh.execute("recorder.replay", &json!({ "source": &ts })).unwrap();
    assert!((volume_mm3(&mut fresh) - recorded_vol).abs() < 1e-3);

    // Compound `|` topology tag rebinding rewrites every bound `F<id>:` segment, and
    // transient `view` tab ids are stripped from `sketch.create*` parameters.
    let mut compound_rec = crate::recorder::Recorder::default();
    compound_rec.start(None, None, None, false);
    let box_step_spec = crate::find_command("solid.box").unwrap();
    let sketch_create_spec = crate::find_command("sketch.create").unwrap();
    let fillet_step_spec = crate::find_command("solid.fillet").unwrap();
    compound_rec.note_command(
        box_step_spec,
        &json!({ "length": 10, "width": 10, "height": 10 }),
        &json!({ "created_bodies": ["Body3"], "feature": box_feat }),
        true,
        false,
        None,
        None,
        None,
    );
    compound_rec.note_command(
        sketch_create_spec,
        &json!({ "plane": "XY", "offset": 10, "view": 7 }),
        &json!({ "name": "Sketch2" }),
        true,
        false,
        None,
        None,
        None,
    );
    let compound_tag = format!("F{box_feat}:+z|F{box_feat}:-x");
    compound_rec.note_command(
        fillet_step_spec,
        &json!({ "body": "Body3", "edges": [compound_tag], "radius": 1 }),
        &json!({}),
        true,
        false,
        None,
        None,
        None,
    );
    let compound_ts = compound_rec.emit_typescript();
    assert!(!compound_ts.contains("view:"), "transient view param leaked:\n{compound_ts}");
    assert!(compound_ts.contains("`F${step1.feature}:+z|F${step1.feature}:-x`"), "{compound_ts}");

    // Mirrored (`@F<id>.<n>`) and nested `blend(...)` topology tags rebind every feature id.
    let mut mirror_rec = crate::recorder::Recorder::default();
    mirror_rec.start(None, None, None, false);
    let mirror_spec = crate::find_command("solid.mirror").unwrap();
    mirror_rec.note_command(
        box_step_spec,
        &json!({ "length": 10, "width": 10, "height": 10 }),
        &json!({ "created_bodies": ["Body2"], "feature": 4 }),
        true,
        false,
        None,
        None,
        None,
    );
    mirror_rec.note_command(
        mirror_spec,
        &json!({ "bodies": ["Body2"], "plane": "YZ" }),
        &json!({ "created_bodies": ["Body2 (2)"], "feature": 7 }),
        true,
        false,
        None,
        None,
        None,
    );
    mirror_rec.note_command(
        fillet_step_spec,
        &json!({
            "body": "Body2 (2)",
            "faces": ["F4:+z@F7.1", "F7:blend(F4:bore:base@F7.2|F4:bore:side:0@F7.2)"],
            "radius": 1
        }),
        &json!({}),
        true,
        false,
        None,
        None,
        None,
    );
    let mirror_ts = mirror_rec.emit_typescript();
    assert!(mirror_ts.contains("`F${step1.feature}:+z@F${step2.feature}.1`"), "{mirror_ts}");
    assert!(
        mirror_ts
            .contains("`F${step2.feature}:blend(F${step1.feature}:bore:base@F${step2.feature}.2|F${step1.feature}:bore:side:0@F${step2.feature}.2)`"),
        "{mirror_ts}"
    );

    // `path_sketch`, `path_body`, `face_body`, and `targets` are also rebound cleanly.
    let mut sweep_rec = crate::recorder::Recorder::default();
    sweep_rec.start(None, None, None, false);
    let sweep_spec = crate::find_command("solid.sweep").unwrap();
    sweep_rec.note_command(
        box_step_spec,
        &json!({ "length": 10, "width": 10, "height": 10 }),
        &json!({ "created_bodies": ["Body5"], "feature": 9 }),
        true,
        false,
        None,
        None,
        None,
    );
    sweep_rec.note_command(sketch_create_spec, &json!({ "plane": "XY" }), &json!({ "name": "Sketch4" }), true, false, None, None, None);
    sweep_rec.note_command(
        sweep_spec,
        &json!({ "path_sketch": "Sketch4", "path_body": "Body5", "targets": ["Body5"], "face_body": "Body5" }),
        &json!({}),
        true,
        false,
        None,
        None,
        None,
    );
    let sweep_ts = sweep_rec.emit_typescript();
    assert!(sweep_ts.contains("path_sketch: sketch1"), "{sweep_ts}");
    assert!(sweep_ts.contains("path_body: body1"), "{sweep_ts}");
    assert!(sweep_ts.contains("face_body: body1"), "{sweep_ts}");
    assert!(sweep_ts.contains("targets: [body1]"), "{sweep_ts}");
}

#[test]
fn recorder_rebinds_planes_axes_points_components_origins_and_joints() {
    let mut rec = crate::recorder::Recorder::default();
    rec.start(None, None, None, false);

    let plane_spec = crate::find_command("construct.plane.offset").unwrap();
    let axis_spec = crate::find_command("construct.axis.two_planes").unwrap();
    let point_spec = crate::find_command("construct.point.three_planes").unwrap();
    let comp_spec = crate::find_command("component.create").unwrap();
    let activate_spec = crate::find_command("component.activate").unwrap();
    let origin_spec = crate::find_command("joint.origin").unwrap();
    let joint_spec = crate::find_command("joint.create").unwrap();
    let limits_spec = crate::find_command("joint.limits").unwrap();
    let sketch_spec = crate::find_command("sketch.create").unwrap();
    let revolve_spec = crate::find_command("solid.revolve").unwrap();

    rec.note_command(plane_spec, &json!({ "base": "XY", "offset": 12 }), &json!({ "name": "Plane2" }), true, false, None, None, None);
    rec.note_command(sketch_spec, &json!({ "plane": "Plane2" }), &json!({ "name": "Sketch2" }), true, false, None, None, None);
    rec.note_command(axis_spec, &json!({ "plane1": "Plane2", "plane2": "XZ" }), &json!({ "name": "Axis2" }), true, false, None, None, None);
    rec.note_command(revolve_spec, &json!({ "axis": "Axis2", "angle": 180 }), &json!({}), true, false, None, None, None);
    rec.note_command(
        point_spec,
        &json!({ "plane1": "Plane2", "plane2": "XZ", "plane3": "YZ" }),
        &json!({ "name": "Point2" }),
        true,
        false,
        None,
        None,
        None,
    );
    rec.note_command(
        point_spec,
        &json!({ "plane1": "Plane2", "point1": "Point2", "plane2": "XZ", "plane3": "YZ" }),
        &json!({ "name": "Point3" }),
        true,
        false,
        None,
        None,
        None,
    );
    rec.note_command(comp_spec, &json!({}), &json!({ "name": "Component2" }), true, false, None, None, None);
    rec.note_command(activate_spec, &json!({ "component": "Component2" }), &json!({}), true, false, None, None, None);
    rec.note_command(origin_spec, &json!({ "component": "Component2" }), &json!({ "origin": "Origin2" }), true, false, None, None, None);
    rec.note_command(
        joint_spec,
        &json!({ "type": "revolute", "a": "Origin2", "b": "Origin1" }),
        &json!({ "name": "Revolute Joint2" }),
        true,
        false,
        None,
        None,
        None,
    );
    rec.note_command(limits_spec, &json!({ "joint": "Revolute Joint2", "min": 0, "max": 90 }), &json!({}), true, false, None, None, None);

    let ts = rec.emit_typescript();
    assert!(ts.contains("const plane1 = step1.name ?? \"Plane2\";"), "{ts}");
    assert!(ts.contains("plane: plane1"), "{ts}");
    assert!(ts.contains("plane1: plane1"), "{ts}");
    assert!(ts.contains("const axis1 = step3.name ?? \"Axis2\";"), "{ts}");
    assert!(ts.contains("axis: axis1"), "{ts}");
    assert!(ts.contains("const point1 = step5.name ?? \"Point2\";"), "{ts}");
    assert!(ts.contains("point1: point1"), "{ts}");
    assert!(ts.contains("const comp1 = step7.name ?? \"Component2\";"), "{ts}");
    assert!(ts.contains("component: comp1"), "{ts}");
    assert!(ts.contains("const origin1 = step9.origin ?? \"Origin2\";"), "{ts}");
    assert!(ts.contains("a: origin1"), "{ts}");
    assert!(ts.contains("const joint1 = step10.name ?? \"Revolute Joint2\";"), "{ts}");
    assert!(ts.contains("joint: joint1"), "{ts}");

    // Live replay: auto-named construction plane on occupied design replays on empty design.
    let mut s = strict_session();
    s.execute("construct.plane.offset", &json!({ "base": "XY", "offset": 5 })).unwrap();
    s.execute("recorder.start", &json!({ "name": "AutoPlane" })).unwrap();
    let pl = s.execute("construct.plane.offset", &json!({ "base": "XY", "offset": 15 })).unwrap();
    let pl_name = pl["name"].as_str().unwrap().to_owned();
    assert_eq!(pl_name, "Plane2");
    s.execute("sketch.create", &json!({ "plane": pl_name })).unwrap();
    s.execute("sketch.circle.center", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({ "distance": 10, "operation": "new" })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();
    let expected = volume_mm3(&mut s);

    let live_ts = s.recorder.emit_typescript();
    assert!(live_ts.contains("const plane1 = step1.name ?? \"Plane2\";"), "{live_ts}");
    assert!(live_ts.contains("plane: plane1"), "{live_ts}");
    let mut fresh = strict_session();
    fresh.execute("recorder.replay", &json!({ "source": live_ts })).unwrap();
    assert!((volume_mm3(&mut fresh) - expected).abs() < 1e-3);
}

#[test]
fn recorder_keeps_sketch_edit_and_drawing_sketch_context_commands() {
    let mut s = strict_session();
    // Distractor Sketch1 so the recorded sketch is Sketch2.
    s.execute("sketch.create", &json!({ "plane": "XY" })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    s.execute("recorder.start", &json!({ "name": "SketchEditReplay" })).unwrap();
    let sk = s.execute("sketch.create", &json!({ "plane": "XY" })).unwrap();
    let sk_name = sk["name"].as_str().unwrap().to_owned();
    assert_eq!(sk_name, "Sketch2");
    s.execute("sketch.rectangle.two_point", &json!({ "p0": [0, 0], "p1": [20, 20] })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("sketch.edit", &json!({ "sketch": &sk_name })).unwrap();
    s.execute("sketch.circle.center", &json!({ "center": [10, 10], "radius": 4 })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({ "sketch": &sk_name, "distance": 10, "operation": "new" })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();
    let expected = volume_mm3(&mut s);

    let ts = s.recorder.emit_typescript();
    assert!(ts.contains("const sketch1 = step1.name ?? \"Sketch2\";"), "{ts}");
    assert!(ts.contains("sketch.edit({ sketch: sketch1 });"), "{ts}");

    let mut fresh = strict_session();
    fresh.execute("recorder.replay", &json!({ "source": &ts })).unwrap();
    assert!((volume_mm3(&mut fresh) - expected).abs() < 1e-3);
}

#[test]
fn recorder_rebinds_numeric_sketch_ids_and_feature_ids_from_ui_calls() {
    let mut s = strict_session();
    // Distractors so recorded sketch and feature ids differ from a fresh empty design.
    s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [-40, 0, 0] })).unwrap();
    s.execute("sketch.create", &json!({ "plane": "XY" })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    s.execute("recorder.start", &json!({ "name": "UiNumericSketchEdit" })).unwrap();
    let sk = s.execute("sketch.create", &json!({ "plane": "XY" })).unwrap();
    let sk_id = sk["sketch"].as_u64().unwrap();
    assert!(sk_id > 1, "expected distractor to shift sketch id, got {sk_id}");
    s.execute("sketch.circle.center", &json!({ "center": [0, 0], "radius": 8 })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    // UI passes numeric `sketch: <id>` to sketch.edit and solid.extrude.
    s.execute("sketch.edit", &json!({ "restore_marker": null, "sketch": sk_id })).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({ "p0": [20, -5], "p1": [35, 5] })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let ext = s.execute("solid.extrude", &json!({ "sketch": sk_id, "distance": 10, "operation": "new" })).unwrap();
    let feat_id = ext["feature"].as_u64().unwrap();

    // Re-open the same sketch by numeric id and redefine the extrude referencing both ids.
    s.execute("sketch.edit", &json!({ "restore_marker": null, "sketch": sk_id })).unwrap();
    s.execute("sketch.circle.center", &json!({ "center": [50, 0], "radius": 4 })).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute(
        "timeline.redefine",
        &json!({ "command": "solid.extrude", "feature": feat_id, "params": { "sketch": sk_id, "distance": 12, "operation": "new" } }),
    )
    .unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();

    let ts = s.recorder.emit_typescript();
    assert!(ts.contains("const step1 = sketch.create("), "{ts}");
    assert!(ts.contains("sketch: step1.sketch"), "{ts}");
    assert!(ts.contains("feature: step"), "{ts}");
    assert!(!ts.contains(&format!("sketch: {sk_id}")), "hardcoded numeric sketch id leaked:\n{ts}");

    let mut fresh = strict_session();
    fresh.execute("recorder.replay", &json!({ "source": &ts })).unwrap();
    assert!(volume_mm3(&mut fresh) > 0.0);
}

#[test]
fn phase2_semantic_pick_synthesis_input_promotion_and_capability_audit() {
    let mut s = strict_session();
    // Pre-existing distractor body (used to verify external picks fall back to `exact`).
    let ext = s.execute("solid.box", &json!({ "length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0] })).unwrap();
    let ext_body = ext["created_bodies"][0].as_str().unwrap().to_owned();
    let ext_top = s.execute("model.faces", &json!({ "body": &ext_body })).unwrap()["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"].as_str().is_some_and(|n| n.ends_with(":+z")))
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();

    s.execute("recorder.start", &json!({ "name": "Phase2Boss" })).unwrap();
    let created = s.execute("solid.box", &json!({ "length": 20, "width": 20, "height": 12, "operation": "new" })).unwrap();
    let new_body = created["created_bodies"][0].as_str().unwrap().to_owned();
    let new_top = s.execute("model.faces", &json!({ "body": &new_body })).unwrap()["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"].as_str().is_some_and(|n| n.ends_with(":+z")))
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();

    // Internal face pick synthesizes a verified unique `model.select` query.
    s.execute("solid.fillet", &json!({ "body": &new_body, "faces": [&new_top], "radius": 2 })).unwrap();
    // External pre-existing face pick falls back transparently to `exact`.
    s.execute("solid.fillet", &json!({ "body": &ext_body, "faces": [&ext_top], "radius": 1 })).unwrap();
    s.execute("recorder.stop", &json!({})).unwrap();

    let insp = s.execute("recorder.inspect", &json!({})).unwrap();
    assert_eq!(insp["capability_audit"], "pure_modelling");
    let steps = insp["steps"].as_array().unwrap();
    let box_id = steps[0]["id"].as_u64().unwrap();
    let fillet_id = steps[1]["id"].as_u64().unwrap();
    assert_eq!(steps[1]["pick_hints"][0]["mode"], "semantic", "{steps:?}");
    assert_eq!(steps[2]["pick_hints"][0]["mode"], "exact", "{steps:?}");

    // Verify synthesized `model.select` TS passes preflight.
    let ts_sem = insp["typescript"].as_str().unwrap().to_owned();
    assert!(ts_sem.contains("const sel1 = model.select("), "{ts_sem}");
    assert!(ts_sem.contains("sel1.matches[0].name"), "{ts_sem}");
    let pre = s.execute("recorder.preflight", &json!({ "source": &ts_sem })).unwrap();
    assert_eq!(pre["ok"], true, "{pre:?}");

    // Disable external chamfer step, promote `length` and `radius`, and replay with overrides.
    s.execute("recorder.edit_step", &json!({ "id": steps[2]["id"], "enabled": false })).unwrap();
    let p1 = s.execute("recorder.promote_input", &json!({ "step_id": box_id, "param": "length", "mode": "input" })).unwrap();
    assert_eq!(p1["input_name"], "length");
    let p2 =
        s.execute("recorder.promote_input", &json!({ "step_id": fillet_id, "param": "radius", "mode": "input", "input_name": "fillet_r" })).unwrap();
    assert_eq!(p2["input_name"], "fillet_r");
    assert_eq!(p2["promoted_count"], 2);

    let ts_inp = s.execute("recorder.inspect", &json!({})).unwrap()["typescript"].as_str().unwrap().to_owned();
    assert!(ts_inp.contains("interface Inputs {"), "{ts_inp}");
    assert!(ts_inp.contains("length: inputs.length"), "{ts_inp}");
    assert!(ts_inp.contains("radius: inputs.fillet_r"), "{ts_inp}");

    let mut fresh = strict_session();
    fresh.recorder = s.recorder.clone();
    fresh.execute("recorder.replay", &json!({ "inputs": { "length": 30, "fillet_r": 1 } })).unwrap();
    let v_override = volume_mm3(&mut fresh);
    // 30 x 20 x 12 = 7200 minus small r=1 top-face fillet (< 200 mm^3).
    assert!(v_override > 7000.0 && v_override < 7200.0, "unexpected override volume {v_override}");
    assert_eq!(fresh.undo.len(), 1);

    // Reverting to literal removes the promoted input cleanly.
    let rev = s.execute("recorder.promote_input", &json!({ "step_id": box_id, "param": "length", "mode": "literal" })).unwrap();
    assert_eq!(rev["promoted_count"], 1);

    // Strict schema rejects unknown keys on recorder.promote_input.
    assert!(s.execute("recorder.promote_input", &json!({ "step_id": box_id, "param": "length", "mode": "input", "extra": 1 })).is_err());

    // Capability audit escalates to `session_script` when a session/document command is recorded.
    let mut cap_rec = crate::recorder::Recorder::default();
    cap_rec.start(None, None, None, false);
    let units_spec = crate::find_command("document.units").unwrap();
    cap_rec.note_command(units_spec, &json!({ "units": "in" }), &json!({}), true, false, None, None, None);
    assert_eq!(cap_rec.capability_audit(), crate::schema::recorder::CapabilityTier::SessionScript);
}
