use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn len(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

/// A 40 x 30 x 5 plate (its own component) with a 6 mm hole at x = `hx` (a parameter, 20 mm),
/// and a pin (another component) held on the hole by a rigid joint.
fn pinned(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "hx", "expression": "20 mm"}));
    run(s, "component.create", json!({"name": "Plate"}));
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0, 0, 0]}));
    run(s, "solid.hole", json!({"position": ["hx", 15, 5], "diameter": 6}));
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": "Pin"}));
    run(s, "solid.cylinder", json!({"base": [100, 0, 0], "axis": [0, 0, 1], "radius": 3, "height": 12, "operation": "new"}));
    run(s, "component.activate", json!({"component": "root"}));
    run(
        s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": "Plate", "circle": [23, 15, 4.5]}, "b": {"occurrence": "Pin", "circle": [103, 0, 1]}, "name": "Seat"}),
    );
}

#[test]
fn a_sweep_reports_where_a_hole_and_its_joint_are_lost_and_leaves_the_design_alone() {
    let mut s = crate::session();
    pinned(&mut s);
    let r = run(&mut s, "inspect.parameter_sweep", json!({"parameter": "hx", "values": [10, "30 mm", 80]}));
    let results = r["results"].as_array().cloned().unwrap_or_default();
    assert_eq!(results.len(), 3, "{r}");
    // Inside the plate the hole and the pin's joint hold.
    for v in &results[..2] {
        assert_eq!(v["ok"], json!(true), "{v}");
        assert!(v["ms"].as_f64().is_some_and(|ms| ms >= 0.0), "{v}");
    }
    // Off the plate the joint has no hole to seat on.
    let off = &results[2];
    assert_eq!(off["ok"], json!(false), "{off}");
    assert!(len(&off["joints_lost"]) + len(&off["failed"]) > 0, "{off}");
    assert_eq!((r["summary"]["values"].as_u64(), r["summary"]["ok"].as_u64()), (Some(3), Some(2)), "{r}");
    // The design is as it was.
    assert_eq!(s.doc.params.iter().find(|p| p.name == "hx").map(|p| p.expr.as_str()), Some("20 mm"));
    assert!(s.model.results.iter().all(|x| x.error.is_none()));
}

#[test]
fn a_sweep_reports_a_sketch_plane_that_turns_over() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "tilt", "name": "Tilted"}));
    run(&mut s, "sketch.create", json!({"plane": "Tilted", "name": "OnTilted"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "inspect.parameter_sweep", json!({"parameter": "tilt", "from": 30, "to": 150, "steps": 2}));
    let results = r["results"].as_array().cloned().unwrap_or_default();
    assert_eq!(results.len(), 3, "{r}");
    assert_eq!(results[1]["ok"], json!(true), "60° from where it is: {r}");
    let turned = &results[2]["sketches_flipped"];
    assert!(len(turned) == 1 && turned[0]["name"] == json!("OnTilted") && turned[0]["degrees"].as_f64().is_some_and(|d| d > 119.0), "{r}");
    assert_eq!(r["summary"]["sketches_flipped"].as_u64(), Some(1), "{r}");
}

#[test]
fn a_sweep_refuses_what_it_cannot_sweep() {
    let mut s = crate::session();
    pinned(&mut s);
    for bad in [
        json!({"parameter": "nope", "values": [1]}),
        json!({"parameter": "hx"}),
        json!({"parameter": "hx", "values": []}),
        json!({"parameter": "hx", "values": [null]}),
        json!({"parameter": "hx", "from": 1, "to": 2, "steps": 0}),
        json!({"parameter": "hx", "from": 1, "to": 2, "steps": 200}),
        json!({"parameter": "hx", "from": 1, "to": 2, "steps": 500}),
        json!({"parameter": "hx", "from": "a", "to": 2}),
    ] {
        assert!(s.execute("inspect.parameter_sweep", &bad).is_err(), "{bad}");
    }
}

#[test]
fn variants_rebuild_together_start_from_the_original_and_report_regressions() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "depth", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "span", "width": "depth", "height": 5}));
    run(&mut s, "parameters.change", json!({"name": "depth", "expression": "15 mm"}));
    run(&mut s, "edit.undo", json!({}));
    let dirty = s.is_dirty();
    let inspect = json!({"measure": false});
    let before = run(&mut s, "document.inspect", inspect.clone());
    let r = run(
        &mut s,
        "inspect.parameter_variants",
        json!({"variants": [
            {"name": "Wide", "set": {"span": 60, "depth": "span / 2"}},
            {"name": "Invalid expression", "set": {"span": "1 +"}},
            {"name": "Broken solid", "set": {"span": 0}},
            {"name": "Deep", "set": {"depth": "20 mm"}}
        ]}),
    );
    let assert_volume = |m: &Value, expected: f64| {
        assert!((m["volume_mm3"].as_f64().unwrap_or_default() - expected).abs() < 0.01, "{m}");
        assert_eq!(m["bodies"], 1, "{m}");
        assert!(m["mass_g"].as_f64().is_some_and(|x| x > 0.0), "{m}");
    };
    assert_volume(&r["baseline"], 2000.0);
    assert_eq!(r["results"][0]["ok"], true, "{r}");
    assert_volume(&r["results"][0]["metrics"], 9000.0);
    assert_eq!(r["results"][1]["ok"], false, "{r}");
    assert!(r["results"][1]["error"].is_string(), "{r}");
    assert_eq!(r["results"][2]["ok"], false, "{r}");
    assert_eq!(len(&r["results"][2]["diagnostics"]["failed"]), 1, "{r}");
    assert!(r["results"][2].get("metrics").is_none(), "{r}");
    assert_eq!(r["results"][3]["name"], "Deep", "{r}");
    assert_eq!(r["results"][3]["ok"], true, "{r}");
    assert_volume(&r["results"][3]["metrics"], 4000.0);

    let after = run(&mut s, "document.inspect", inspect);
    assert_eq!(before["redo"], 1, "{before}");
    for field in ["params", "bodies", "timeline", "undo", "redo"] {
        assert_eq!(before[field], after[field], "{field}");
    }
    assert_eq!(s.is_dirty(), dirty);
}

#[test]
fn variants_refuse_unknown_names_and_unbounded_or_ambiguous_input() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "40 mm"}));
    let candidate = json!({"name": "Wide", "set": {"span": 60}});
    for p in [
        json!({"variants": []}),
        json!({"variants": vec![candidate.clone(); 13]}),
        json!({"variants": [candidate.clone(), {"name": " Wide ", "set": {"span": 70}}]}),
        json!({"variants": [candidate, {"name": "Unknown", "set": {"missing": 2}}]}),
        json!({"variants": [{"name": "Blank", "set": {"span": " "}}]}),
        json!({"variants": [{"name": "Nothing to change"}]}),
        json!({"variants": [{"name": "Empty", "suppress": {}}]}),
        json!({"variants": [{"name": "Unknown feature", "suppress": {"Missing": true}}]}),
        json!({"variants": [{"name": "Not a switch", "suppress": {"Box1": "yes"}}]}),
        json!({"variants": [{"name": "Extra", "set": {"span": 60}, "typo": true}]}),
    ] {
        assert!(s.execute("inspect.parameter_variants", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc.param("span").map(|p| p.expr.as_str()), Some("40 mm"));
}

/// #27925: a variant switches features on and off in its copy, alone or with parameters, and says
/// whether a feature that is off in the design would build.
#[test]
fn variants_switch_features_on_and_off_in_their_copy() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "span", "width": 10, "height": 5, "corner": [0, 0, 0]}));
    let edge = json!([[0, 0, 2.5]]);
    let small = run(&mut s, "solid.fillet", json!({"edges": edge, "radius": 1}))["feature"].as_u64().expect("a fillet");
    run(&mut s, "timeline.suppress", json!({"feature": small, "suppressed": true}));
    run(&mut s, "timeline.rename", json!({"feature": small, "name": "Small round"}));
    let peg = run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [100, 0, 0], "operation": "new"}))["feature"].clone();
    let inspect = json!({"measure": false});
    let before = run(&mut s, "document.inspect", inspect.clone());

    let mut by_id = serde_json::Map::new();
    by_id.insert(peg.to_string(), json!(true));
    let r = run(
        &mut s,
        "inspect.parameter_variants",
        json!({"variants": [
            {"name": "Round on", "suppress": {"Small round": false}},
            {"name": "Peg off", "suppress": by_id},
            {"name": "Both, wide", "set": {"span": 60}, "suppress": {"Small round": false, peg.to_string(): true}},
            {"name": "As it is", "suppress": {"Small round": true}},
        ]}),
    );
    // A round of 1 mm on an edge 5 mm high takes (1 - pi / 4) x 5 mm3 off.
    let round = (1.0 - std::f64::consts::FRAC_PI_4) * 5.0;
    let volume = |m: &Value| m["volume_mm3"].as_f64().unwrap_or_default();
    assert!((volume(&r["baseline"]) - 2008.0).abs() < 0.01, "{r}");
    for (i, expected, bodies) in [(0, 2008.0 - round, 2), (1, 2000.0, 1), (2, 3000.0 - round, 1), (3, 2008.0, 2)] {
        let v = &r["results"][i];
        assert_eq!(v["ok"], true, "{v}");
        assert!((volume(&v["metrics"]) - expected).abs() < 0.01, "{expected}: {v}");
        assert_eq!(v["metrics"]["bodies"], bodies, "{v}");
    }

    let after = run(&mut s, "document.inspect", inspect);
    for field in ["params", "bodies", "timeline", "undo", "redo"] {
        assert_eq!(before[field], after[field], "{field}");
    }
    // One feature under its name and its id.
    let twice = json!({"variants": [{"name": "Twice", "suppress": {"Small round": true, small.to_string(): false}}]});
    assert!(s.execute("inspect.parameter_variants", &twice).is_err());
}

/// #27925: a feature that is off in the design and would fail is reported for its variant, with no
/// metrics; the next variant still runs.
#[test]
fn variants_report_a_feature_that_fails_once_switched_on() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "tall", "expression": "2 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 5, "corner": [0, 0, 0]}));
    let peg =
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": "tall", "corner": [100, 0, 0], "operation": "new"}))["feature"].clone();
    run(&mut s, "timeline.suppress", json!({"feature": peg, "suppressed": true}));
    run(&mut s, "parameters.change", json!({"name": "tall", "expression": "0 mm"}));
    let on: serde_json::Map<String, Value> = [(peg.to_string(), json!(false))].into_iter().collect();
    let r = run(
        &mut s,
        "inspect.parameter_variants",
        json!({"variants": [{"name": "No height", "suppress": on}, {"name": "With height", "set": {"tall": 3}, "suppress": on}]}),
    );
    assert_eq!(r["results"][0]["ok"], false, "{r}");
    assert_eq!(r["results"][0]["diagnostics"]["failed"][0]["feature"], peg, "{r}");
    assert!(r["results"][0].get("metrics").is_none(), "{r}");
    assert_eq!(r["results"][1]["ok"], true, "{r}");
    assert_eq!(r["results"][1]["metrics"]["bodies"], 2, "{r}");
    assert_eq!(s.doc.features.iter().filter(|f| f.suppressed).count(), 1);

    // Behind the history marker it isn't built, so switching it on is an error; off is as it is.
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    let off: serde_json::Map<String, Value> = [(peg.to_string(), json!(true))].into_iter().collect();
    let r =
        run(&mut s, "inspect.parameter_variants", json!({"variants": [{"name": "Behind", "suppress": on}, {"name": "Stays off", "suppress": off}]}));
    assert_eq!(r["results"][0]["ok"], false, "{r}");
    assert!(r["results"][0]["error"].as_str().is_some_and(|e| e.contains("history marker")), "{r}");
    assert_eq!(r["results"][1]["ok"], true, "{r}");
}

/// #27925: a configuration rule that a variant's parameter switches is applied, and what the
/// variant says about the same feature wins over it.
#[test]
fn a_variants_own_switch_wins_over_a_configuration_rule() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "span", "width": 10, "height": 5, "corner": [0, 0, 0]}));
    let peg = run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [100, 0, 0], "operation": "new"}))["feature"].clone();
    run(&mut s, "config.row", json!({"name": "Only"}));
    run(
        &mut s,
        "config.rule",
        json!({"rule": {"id": "long", "name": "Long", "condition": {"type": "parameter", "parameter": "span", "operator": "gt", "expression": "50"},
            "effect": {"type": "drive_suppression", "feature": peg, "value": true}}}),
    );
    let on: serde_json::Map<String, Value> = [(peg.to_string(), json!(false))].into_iter().collect();
    let r = run(
        &mut s,
        "inspect.parameter_variants",
        json!({"variants": [{"name": "The rule", "set": {"span": 60}}, {"name": "Against it", "set": {"span": 60}, "suppress": on}]}),
    );
    assert_eq!(r["results"][0]["metrics"]["bodies"], 1, "{r}");
    assert_eq!(r["results"][1]["metrics"]["bodies"], 2, "{r}");
}

#[test]
fn a_selected_variant_exports_both_mesh_formats_without_editing_the_design() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "span", "width": 10, "height": 5}));
    // Removed when the test ends, also when an assertion fails.
    let dir = tempfile::Builder::new().prefix("solidcraft-variant-export-").tempdir_in(solidcraft_io::vfs::temp_dir()).unwrap();
    let stl = dir.path().join("wide.stl");
    let three_mf = dir.path().join("wide.3mf");
    let unknown = json!({
        "variants": [{"name": "Wide", "set": {"span": 60}}],
        "export": {"variant": "Missing", "paths": [&stl, &three_mf]}
    });
    assert!(s.execute("inspect.parameter_variants", &unknown).is_err());
    let r = run(
        &mut s,
        "inspect.parameter_variants",
        json!({
            "variants": [{"name": "Small", "set": {"span": 20}}, {"name": "Wide", "set": {"span": 60}}],
            "export": {"variant": "Wide", "paths": [&stl, &three_mf]}
        }),
    );
    assert!(r["results"][0].get("export").is_none(), "{r}");
    let files = r["results"][1]["export"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{r}");
    for (path, reply) in [stl, three_mf].iter().zip(files) {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(reply["bytes"].as_u64(), Some(bytes.len() as u64), "{reply}");
        assert_eq!(solidcraft_io::mesh_import_feature(&bytes, &path.to_string_lossy()).unwrap().body_names.len(), 1);
    }
    assert_eq!(s.doc.param("span").map(|p| p.expr.as_str()), Some("40 mm"));
}

/// Comparing variants only reads; exporting the selected one writes its files, so a `dry_run`
/// batch refuses it as it refuses `file.export`.
#[test]
fn parameter_variants_write_files_only_when_they_export() {
    use solidcraft_engine::control_pending::{effect, reads_only};
    let call = |params: Value| json!({"command": "inspect.parameter_variants", "params": params});
    let variants = json!([{"name": "Wide", "set": {"w": 40}}]);
    for p in [call(json!({"variants": variants})), call(json!({"variants": variants, "export": null}))] {
        assert!(reads_only("engine.execute", &p), "{p}");
    }
    let p = call(json!({"variants": variants, "export": {"variant": "Wide", "paths": ["/tmp/wide.stl"]}}));
    assert_eq!(effect("engine.execute", &p), solidcraft_control::Effect::WritesFile, "{p}");
}
