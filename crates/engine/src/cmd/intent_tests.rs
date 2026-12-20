//! Tests for manufacturing intent (#21070, RFC 0023) with print bridges as its first kind: the
//! setups, the search on exact geometry, the user's choices, the profile, and what an export from
//! a setup adds (File > Export adds nothing). The expected values are derived by hand from each
//! fixture's geometry.

use cad_geom::det::DetMath;
use serde_json::{Value, json};

use solidcraft_doc::FabricationMode;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 30 x 30 x 10 plate from the origin with a 6 mm hole through it at (15, 15) and an 11 mm
/// counterbore 4 mm deep. `from_below` cuts it from the bottom face, upward, so the counterbore
/// opens downward: when printed with +Z up, the step at z = 4 hangs over it and the hole of
/// radius 3 rises from it. Otherwise it is cut from the top face, so the step at z = 6 faces up.
fn plate(from_below: bool) -> Session {
    plate_with(from_below, 4.0, 6.0)
}

/// [`plate`] with the counterbore `depth` deep and the narrow hole `diameter` mm across.
fn plate_with(from_below: bool, depth: f64, diameter: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    let at = if from_below { json!({"position": [15, 15, 0], "direction": [0, 0, 1]}) } else { json!({"position": [15, 15, 10]}) };
    let mut hole = json!({"diameter": diameter, "type": "counterbore", "cb_diameter": 11, "cb_depth": depth});
    for (k, v) in at.as_object().cloned().unwrap_or_default() {
        hole[k] = v;
    }
    run(&mut s, "solid.hole", hole);
    fdm(&mut s);
    s
}

/// The design is made by printing: an FDM setup named `FDM` (the first setup is the active one).
fn fdm(s: &mut Session) {
    run(s, "intent.setup.add", json!({"name": "FDM", "process": "fdm"}));
}

/// Make the plate's bridge a one-layer floor (the default for a hole this wide is criss-cross),
/// held by the face under `point`.
fn floor_style(s: &mut Session, point: [f64; 3]) {
    run(s, "intent.set", json!({"body": "Plate", "point": point, "value": {"mode": "fdm", "text": "floor"}}));
}

fn detect(s: &mut Session) -> Vec<Value> {
    run(s, "intent.detect", json!({}))["items"].as_array().cloned().unwrap_or_default()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn a_counterbore_facing_up_needs_no_bridge_and_one_facing_down_does() {
    let mut up = plate(false);
    assert!(detect(&mut up).is_empty(), "the step faces up and the bed holds the bottom");
    let mut down = plate(true);
    let found = detect(&mut down);
    assert_eq!(found.len(), 1, "{found:?}");
    let b = &found[0];
    assert_eq!(b["kind"], "print_bridge");
    assert_eq!(b["variant"], "step");
    assert_eq!(b["state"], "auto");
    assert!(b["detected"] == true && b["active"] == true && b["status"] == "ok" && b.get("reason").is_none(), "{b}");
    // The disc is the narrow hole's circle (diameter 6) at the step plane z = 4 over the axis.
    assert!(near(b["radius_mm"].as_f64().unwrap_or(0.), 3.), "{b}");
    let at = b["at"].as_array().expect("at");
    assert!(near(at[0].as_f64().unwrap_or(0.), 15.) && near(at[1].as_f64().unwrap_or(0.), 15.) && near(at[2].as_f64().unwrap_or(0.), 4.), "{b}");
    // Printing the other way up turns the same part's step into one that faces up: nothing to bridge.
    run(&mut down, "intent.setup.set", json!({"direction": [0, 0, -1]}));
    assert!(detect(&mut down).iter().all(|b| b["variant"] != "step"), "{:?}", detect(&mut down));
}

#[test]
fn a_hole_picked_cycles_auto_off_on_auto_and_the_model_never_changes() {
    let mut s = plate(true);
    let body_before = s.model.state().bodies.len();
    let before = serde_json::to_string(&s.model.state().bodies.iter().map(|b| b.body.face_count()).collect::<Vec<_>>()).unwrap_or_default();
    // A point on the step's ring (between radius 3 and 5.5 at z = 4), as a click on the face gives.
    let pick = json!({"body": "Plate", "point": [19.0, 15.0, 4.0]});
    let mut seen = Vec::new();
    for _ in 0..3 {
        let r = run(&mut s, "intent.set", pick.clone());
        seen.push((r["item"]["state"].as_str().unwrap_or("").to_string(), r["item"]["active"].as_bool().unwrap_or(false)));
    }
    assert_eq!(seen, [("off".to_string(), false), ("on".to_string(), true), ("auto".to_string(), true)]);
    // Off is saved with the design; auto is not.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [15.0, 18.0, 4.0], "state": "off"}));
    assert_eq!(s.doc.manufacturing_intent.items.len(), 1);
    assert!(!detect(&mut s)[0]["active"].as_bool().unwrap_or(true));
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [15.0, 18.0, 4.0], "state": "auto"}));
    assert!(s.doc.manufacturing_intent.items.is_empty());
    assert_eq!(s.model.state().bodies.len(), body_before);
    let after = serde_json::to_string(&s.model.state().bodies.iter().map(|b| b.body.face_count()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(before, after, "the bodies are the same");
    // A pick that is no hole's is refused and changes nothing.
    let e = s.execute("intent.set", &json!({"body": "Plate", "point": [1.0, 1.0, 10.0]})).unwrap_err().to_string();
    assert!(e.contains("no manufacturing intent"), "{e}");
    // The choice undoes.
    let n = s.undo.len();
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [15.0, 18.0, 4.0], "state": "off"}));
    assert_eq!(s.undo.len(), n + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.manufacturing_intent.items.is_empty());
}

#[test]
fn an_auto_hole_stops_being_found_after_an_edit_and_a_saved_choice_says_so() {
    let mut s = plate(true);
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "off"}));
    assert_eq!(detect(&mut s).len(), 1);
    // Fill the counterbore (a 10 x 10 x 4 block joined over it): the step is gone, and the hole
    // above it is now a blind hole from the top with a floor that faces up.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "corner": [10, 10, 0], "operation": "join"}));
    assert!(detect(&mut s).is_empty(), "{:?}", detect(&mut s));
    let listed = run(&mut s, "intent.list", json!({}));
    let all = listed["items"].as_array().cloned().unwrap_or_default();
    assert_eq!(all.len(), 1, "{listed}");
    assert!(all[0]["detected"] == false && all[0]["active"] == false && all[0]["state"] == "off", "{listed}");
    // Lost: the hole it named is gone, whatever the user's choice; the reason says why.
    assert!(all[0]["status"] == "lost" && all[0]["reason"].as_str().is_some_and(|r| r.contains("face is gone")), "{listed}");
    assert_eq!(listed["active"], 0);
}

#[test]
fn a_horizontal_hole_roof_is_found_and_its_strip_fits_the_layer() {
    let mut s = Session::default();
    fdm(&mut s);
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    // A 10 mm hole through the block along Y at height 10.
    run(&mut s, "solid.hole", json!({"position": [15, 0, 10], "direction": [0, 1, 0], "diameter": 10}));
    let found = detect(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["variant"], "roof");
    assert!(near(found[0]["radius_mm"].as_f64().unwrap_or(0.), 5.));
    // The strip sits where the wall has turned 45 degrees from the vertical: 5 sin 45 above the axis.
    let z = found[0]["at"][2].as_f64().unwrap_or(0.);
    assert!((z - (10. + 5. * std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-6, "{z}");
    // Printing along Y makes the hole vertical: no roof.
    run(&mut s, "intent.setup.set", json!({"direction": [0, 1, 0]}));
    assert!(detect(&mut s).is_empty());
}

#[test]
fn setups_are_added_changed_activated_removed_checked_and_undoable() {
    let mut s = Session::default();
    assert!(s.doc.manufacturing_intent.is_default());
    // No setup: nothing to set, nothing found, and the reply says so.
    assert!(s.execute("intent.setup.set", &json!({"layer_height": 0.3})).is_err());
    assert!(detect(&mut s).is_empty());
    // The first setup is the active one by itself, with the profile defaults.
    let r = run(&mut s, "intent.setup.add", json!({"name": "FDM", "process": "fdm"}));
    let first = &r["setup"];
    assert!(first["id"] == "setup-1" && first["active"] == true && first["process"] == "fdm", "{r}");
    assert!(near(first["layer_height"].as_f64().unwrap_or(0.), 0.2) && near(first["line_width"].as_f64().unwrap_or(0.), 0.45), "{r}");
    assert!(near(first["min_wall"].as_f64().unwrap_or(0.), 0.8) && first["direction"] == json!([0.0, 0.0, 1.0]), "{r}");
    let r = run(&mut s, "intent.setup.add", json!({"name": "Mill", "process": "cnc"}));
    assert!(r["setup"]["id"] == "setup-2" && r["setup"]["active"] == false && r["setups"].as_array().map(Vec::len) == Some(2), "{r}");
    // The active one is changed by default; others by name or id.
    let r = run(&mut s, "intent.setup.set", json!({"layer_height": 0.3, "min_wall": 1.2, "name": "Prusa PLA"}));
    assert!(near(r["setup"]["layer_height"].as_f64().unwrap_or(0.), 0.3) && r["setup"]["name"] == "Prusa PLA", "{r}");
    assert!(near(s.doc.manufacturing_intent.setups[0].profile.min_wall, 1.2));
    run(&mut s, "intent.setup.set", json!({"setup": "Mill", "name": "Machine shop"}));
    for bad in [
        json!({"layer_height": 0}),
        json!({"layer_height": 50}),
        json!({"direction": [0, 0, 0]}),
        json!({"direction": "up"}),
        json!({"layer_height": "x"}),
        json!({"line_width": 0}),
        json!({"min_wall": -1}),
        json!({"process": "laser"}),
        json!({"name": ""}),
        json!({"name": "Machine shop"}),
        json!({"body": "Nothing"}),
        json!({"setup": "nope", "layer_height": 0.3}),
    ] {
        assert!(s.execute("intent.setup.set", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("intent.setup.add", &json!({"name": "Machine shop", "process": "cnc"})).is_err(), "names are unique");
    assert!(s.execute("intent.setup.add", &json!({"name": "X", "process": "laser"})).is_err());
    assert!(s.execute("intent.setup.add", &json!({"name": "X"})).is_err());
    assert!(near(s.doc.manufacturing_intent.setups[0].profile.layer_height, 0.3));
    // Activating: the process the view and the commands read follows it.
    run(&mut s, "intent.setup.activate", json!({"setup": "setup-2"}));
    assert_eq!(s.doc.fabrication_mode(), FabricationMode::Cnc);
    let none = run(&mut s, "intent.setup.activate", json!({}));
    assert!(none["setup"].is_null() && s.doc.active_setup().is_none(), "{none}");
    assert!(s.execute("intent.setup.activate", &json!({"setup": "nope"})).is_err());
    // Removing one keeps the items, and the active one going leaves none active.
    run(&mut s, "intent.setup.activate", json!({"setup": "Prusa PLA"}));
    run(&mut s, "intent.setup.remove", json!({"setup": "Prusa PLA"}));
    assert!(s.doc.active_setup().is_none() && s.doc.manufacturing_intent.setups.len() == 1);
    assert!(s.execute("intent.setup.remove", &json!({"setup": "Prusa PLA"})).is_err());
    // Everything undoes.
    while !s.undo.is_empty() {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(s.doc.manufacturing_intent.is_default());
}

#[test]
fn a_setup_for_one_body_leaves_the_others_out() {
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Spare"}));
    run(&mut s, "intent.setup.add", json!({"name": "Spare only", "process": "fdm", "body": "Spare"}));
    assert_eq!(detect(&mut s).len(), 1, "the active setup is for the whole design");
    let r = run(&mut s, "intent.detect", json!({"setup": "Spare only"}));
    assert!(r["items"].as_array().is_some_and(Vec::is_empty), "{r}");
    run(&mut s, "intent.setup.set", json!({"setup": "Spare only", "body": "Plate"}));
    assert_eq!(run(&mut s, "intent.detect", json!({"setup": "Spare only"}))["items"].as_array().map(Vec::len), Some(1));
    // An export from it covers only its body.
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("plate-only.3mf");
    run(&mut s, "intent.setup.export", json!({"setup": "Spare only", "path": path.to_string_lossy()}));
    assert_eq!(objects(&path).len(), 2, "the plate and its floor, not the spare");
    run(&mut s, "intent.setup.set", json!({"setup": "Spare only", "body": ""}));
    assert_eq!(s.doc.manufacturing_intent.setups[1].target, solidcraft_doc::SetupTarget::Design);
}

#[test]
fn renaming_a_body_renames_the_setup_target_that_names_it() {
    let mut s = plate(true);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Spare"}));
    run(&mut s, "intent.setup.add", json!({"name": "Plate only", "process": "fdm", "body": "Plate"}));
    run(&mut s, "body.rename", json!({"body": "Plate", "name": "Slab"}));
    let setups = &s.doc.manufacturing_intent.setups;
    assert_eq!(setups[0].target, solidcraft_doc::SetupTarget::Design, "a whole-design setup stays");
    assert_eq!(setups[1].target, solidcraft_doc::SetupTarget::Body { body: "Slab".to_string() });
    run(&mut s, "body.rename", json!({"body": "Spare", "name": "Other"}));
    assert_eq!(s.doc.manufacturing_intent.setups[1].target, solidcraft_doc::SetupTarget::Body { body: "Slab".to_string() });
}

/// A batch rename must read every original name once, including setup targets and item ids.
#[test]
fn swapping_two_body_names_swaps_their_manufacturing_intent() {
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Spare"}));
    run(&mut s, "intent.setup.add", json!({"name": "Plate only", "process": "fdm", "body": "Plate"}));
    run(&mut s, "intent.setup.add", json!({"name": "Spare only", "process": "fdm", "body": "Spare"}));
    let plate_item = s.doc.manufacturing_intent.items[0].clone();
    let mut spare_item = plate_item.clone();
    spare_item.target.body = "Spare".into();
    spare_item.id = format!("{}:Spare:{}", spare_item.kind, spare_item.target.faces[0]);
    spare_item.visible = false;
    s.doc_mut().manufacturing_intent.items.push(spare_item.clone());
    s.doc_mut().rename_body_keys_batch(&[("Plate".into(), "Spare".into()), ("Spare".into(), "Plate".into())]);
    let intent = &s.doc.manufacturing_intent;
    assert_eq!(intent.setups[0].target, solidcraft_doc::SetupTarget::Design);
    assert_eq!(intent.setups[1].target, solidcraft_doc::SetupTarget::Body { body: "Spare".into() });
    assert_eq!(intent.setups[2].target, solidcraft_doc::SetupTarget::Body { body: "Plate".into() });
    let mut expected_plate = plate_item;
    expected_plate.target.body = "Spare".into();
    expected_plate.id = format!("{}:Spare:{}", expected_plate.kind, expected_plate.target.faces[0]);
    spare_item.target.body = "Plate".into();
    spare_item.id = format!("{}:Plate:{}", spare_item.kind, spare_item.target.faces[0]);
    assert_eq!(intent.items, [expected_plate, spare_item]);
}

/// The positions of every object of a 3MF the export wrote.
fn objects(path: &std::path::Path) -> Vec<Vec<f64>> {
    let bytes = std::fs::read(path).expect("the 3MF was written");
    let (objects, _) = solidcraft_io::read_3mf(&bytes).expect("a readable 3MF");
    objects.iter().map(|o| o.positions.iter().map(|p| p.z).collect()).collect()
}

/// Export from the active setup to `dir/name` (the extension says the format), with `extra` keys.
fn from_setup(s: &mut Session, dir: &std::path::Path, name: &str, extra: Value) -> Value {
    let path = dir.join(name);
    let mut p = json!({"path": path.to_string_lossy()});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    run(s, "intent.setup.export", p)
}

/// How many objects the setup's 3MF holds.
fn setup_objects(s: &mut Session, dir: &std::path::Path, name: &str, extra: Value) -> usize {
    from_setup(s, dir, name, extra);
    objects(&dir.join(name)).len()
}

/// A plain 3MF export of the active design.
fn plain_objects(s: &mut Session, dir: &std::path::Path, name: &str) -> usize {
    let path = dir.join(name);
    run(s, "file.export_3mf", json!({"path": path.to_string_lossy()}));
    objects(&path).len()
}

#[test]
fn a_setup_export_adds_a_layer_thick_disc_and_file_export_never_does() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "intent.setup.set", json!({"layer_height": 0.25}));
    // File > Export writes the plain design unless it is asked for the intent.
    assert_eq!(plain_objects(&mut s, dir.path(), "plain.3mf"), 1);
    // From the setup the file holds the plate and the disc, and the reply says what it did.
    let r = from_setup(&mut s, dir.path(), "with.3mf", json!({}));
    assert!(r["applied"] == 1 && r["skipped"] == json!([]) && r["lost"] == json!([]) && r["setup"] == "setup-1", "{r}");
    let objs = objects(&dir.path().join("with.3mf"));
    assert_eq!(objs.len(), 2, "plate and disc");
    // The disc lies between z = 4 and z = 4 + the layer height.
    let disc = objs.iter().find(|zs| zs.iter().all(|z| *z >= 4. - 1e-6 && *z <= 4.25 + 1e-6)).expect("the disc");
    let (lo, hi) = disc.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
    assert!(near(lo, 4.) && near(hi, 4.25), "{lo} {hi}");
    // Off by the user's choice: the plate alone. Switched on again: the disc is back.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "off"}));
    assert_eq!(setup_objects(&mut s, dir.path(), "off.3mf", json!({})), 1);
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "on"}));
    assert_eq!(setup_objects(&mut s, dir.path(), "on.3mf", json!({})), 2);
    // The design never holds the disc.
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(!serde_json::to_string(&*s.doc).unwrap_or_default().contains("Print bridge"));
    // STEP too: File > Export's STEP is the plate as before, the setup's STEP has the floor as well.
    let (plain_step, setup_step) = (dir.path().join("plain.step"), dir.path().join("setup.step"));
    run(&mut s, "file.export_step", json!({"path": plain_step.to_string_lossy()}));
    let r = run(&mut s, "intent.setup.export", json!({"path": setup_step.to_string_lossy()}));
    assert_eq!(r["applied"], 1, "{r}");
    let mut untouched = plate(true);
    let reference = dir.path().join("reference.step");
    run(&mut untouched, "file.export_step", json!({"path": reference.to_string_lossy()}));
    let count = |p: &std::path::Path, what: &str| std::fs::read_to_string(p).unwrap_or_default().matches(what).count();
    for what in ["ADVANCED_FACE", "MANIFOLD_SOLID_BREP", "CYLINDRICAL_SURFACE"] {
        assert_eq!(count(&plain_step, what), count(&reference, what), "{what}: File > Export is plain by default");
    }
    assert!(count(&setup_step, "MANIFOLD_SOLID_BREP") > count(&plain_step, "MANIFOLD_SOLID_BREP"), "the setup's STEP holds the floor");
    // The option that used to switch it is gone, and so is the mode.
    assert!(s.execute("intent.mode.set", &json!({"mode": "fdm"})).is_err());
}

#[test]
fn file_export_and_save_as_mesh_are_plain_unless_asked_for_the_intent() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    assert_eq!(s.doc.fabrication_mode(), FabricationMode::Fdm, "an FDM setup is active and the step needs a floor");
    // Without the option (and with it false) no screen, no surprise: the plain design.
    assert_eq!(plain_objects(&mut s, dir.path(), "export.3mf"), 1);
    let path = dir.path().join("file-export.3mf");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    assert_eq!(objects(&path).len(), 1);
    let off = dir.path().join("off.3mf");
    run(&mut s, "file.export", json!({"path": off.to_string_lossy(), "manufacturing_intent": false}));
    assert_eq!(objects(&off).len(), 1);
    let saved = dir.path().join("saved.3mf");
    run(&mut s, "file.save_mesh", json!({"path": saved.to_string_lossy(), "format": "3mf"}));
    assert_eq!(objects(&saved).len(), 1);
    let facets = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().matches("facet normal").count();
    let (stl, nominal) = (dir.path().join("a.stl"), dir.path().join("b.stl"));
    run(&mut s, "file.export_stl", json!({"path": stl.to_string_lossy(), "ascii": true}));
    run(&mut plate(true), "file.export_stl", json!({"path": nominal.to_string_lossy(), "ascii": true}));
    assert_eq!(facets(&stl), facets(&nominal));
}

#[test]
fn file_export_with_manufacturing_intent_matches_the_setup_export_and_the_screen() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "intent.setup.set", json!({"layer_height": 0.25}));
    // With the option: the plate and its floor, the floor between z = 4 and 4.25 (as intent.setup.export writes it).
    let with = dir.path().join("with.3mf");
    run(&mut s, "file.export", json!({"path": with.to_string_lossy(), "manufacturing_intent": true}));
    let objs = objects(&with);
    assert_eq!(objs.len(), 2, "plate and floor");
    let floor = objs.iter().find(|zs| zs.iter().all(|z| *z >= 4. - 1e-6 && *z <= 4.25 + 1e-6)).expect("the floor");
    let (lo, hi) = floor.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
    assert!(near(lo, 4.) && near(hi, 4.25), "{lo} {hi}");
    let again = dir.path().join("again.3mf");
    run(&mut s, "intent.setup.export", json!({"path": again.to_string_lossy()}));
    assert_eq!(objects(&again).len(), objs.len(), "the same code path as the setup's export");
    // Save As Mesh and an STL and a STEP take it too; the design never holds the floor.
    let saved = dir.path().join("saved.3mf");
    run(&mut s, "file.save_mesh", json!({"path": saved.to_string_lossy(), "format": "3mf", "manufacturing_intent": true}));
    assert_eq!(objects(&saved).len(), 2);
    let facets = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().matches("facet normal").count();
    let (stl, plain) = (dir.path().join("with.stl"), dir.path().join("plain.stl"));
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy(), "format": "stla", "manufacturing_intent": true}));
    run(&mut s, "file.export", json!({"path": plain.to_string_lossy(), "format": "stla"}));
    assert!(facets(&stl) > facets(&plain), "{} {}", facets(&stl), facets(&plain));
    let (step, plain_step) = (dir.path().join("with.step"), dir.path().join("plain.step"));
    run(&mut s, "file.export", json!({"path": step.to_string_lossy(), "manufacturing_intent": true}));
    run(&mut s, "file.export", json!({"path": plain_step.to_string_lossy()}));
    let solids = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().matches("MANIFOLD_SOLID_BREP").count();
    assert!(solids(&step) > solids(&plain_step), "the STEP holds the floor too");
    assert_eq!(s.model.state().bodies.len(), 1);
    // Only the bodies asked for are written, and the floor of a body that is left out is too.
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 60, 0], "operation": "new", "body_name": "Spare"}));
    let spare = dir.path().join("spare.3mf");
    run(&mut s, "file.export", json!({"path": spare.to_string_lossy(), "manufacturing_intent": true, "bodies": ["Spare"]}));
    assert_eq!(objects(&spare).len(), 1);
    let all = dir.path().join("all.3mf");
    run(&mut s, "file.export", json!({"path": all.to_string_lossy(), "manufacturing_intent": true}));
    assert_eq!(objects(&all).len(), 3, "plate, floor and spare");
    // Other formats take no intent and say so; a non-boolean is refused.
    let obj = dir.path().join("x.obj");
    let e = s.execute("file.export", &json!({"path": obj.to_string_lossy(), "manufacturing_intent": true})).unwrap_err().to_string();
    assert!(e.contains("manufacturing_intent") && e.contains("STL, 3MF and STEP"), "{e}");
    assert!(s.execute("file.export", &json!({"path": with.to_string_lossy(), "manufacturing_intent": "yes"})).is_err());
}

/// A setup for one body covers none of the bodies asked for: the export writes them as they are,
/// not every body's intent (an empty covered list is not "all").
#[test]
fn an_export_of_bodies_the_setup_does_not_cover_adds_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 60, 0], "operation": "new", "body_name": "Spare"}));
    run(&mut s, "intent.setup.set", json!({"body": "Plate"}));
    let spare = dir.path().join("spare.3mf");
    run(&mut s, "file.export", json!({"path": spare.to_string_lossy(), "manufacturing_intent": true, "bodies": ["Spare"]}));
    assert_eq!(objects(&spare).len(), 1, "the plate's floor is not added to the spare alone");
}

#[test]
fn file_export_with_manufacturing_intent_and_no_active_setup_is_plain() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "intent.setup.activate", json!({}));
    assert!(s.doc.active_setup().is_none());
    let path = dir.path().join("none.3mf");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "manufacturing_intent": true}));
    assert_eq!(objects(&path).len(), 1, "no active setup: the plain design, not an error");
    let saved = dir.path().join("none-saved.3mf");
    run(&mut s, "file.save_mesh", json!({"path": saved.to_string_lossy(), "format": "3mf", "manufacturing_intent": true}));
    assert_eq!(objects(&saved).len(), 1);
}

#[test]
fn a_lost_item_stops_file_export_with_the_intent_unless_export_anyway() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "corner": [10, 10, 0], "operation": "join"}));
    let blocked = dir.path().join("blocked.3mf");
    let e = s.execute("file.export", &json!({"path": blocked.to_string_lossy(), "manufacturing_intent": true})).unwrap_err().to_string();
    assert!(e.contains("lost") && e.contains("print_bridge") && e.contains("bore:side"), "the report names the item: {e}");
    assert!(!blocked.exists(), "nothing was written");
    let e = s.execute("file.save_mesh", &json!({"path": blocked.to_string_lossy(), "format": "3mf", "manufacturing_intent": true})).unwrap_err();
    assert!(e.to_string().contains("lost"), "{e}");
    // The plain design is not blocked by it.
    let plain = dir.path().join("plain.3mf");
    run(&mut s, "file.export", json!({"path": plain.to_string_lossy()}));
    assert_eq!(objects(&plain).len(), 1);
    // Told to go on, the file is written without the item.
    let anyway = dir.path().join("anyway.3mf");
    run(&mut s, "file.export", json!({"path": anyway.to_string_lossy(), "manufacturing_intent": true, "export_anyway": true}));
    assert_eq!(objects(&anyway).len(), 1);
}

#[test]
fn a_file_laid_on_its_print_face_carries_the_floor_with_its_plate() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    // The top face is the print face: laying turns the plate over (z becomes 10 - z), floor and all.
    run(&mut s, "body.print_face", json!({"body": "Plate", "point": [5.0, 5.0, 10.0]}));
    let path = dir.path().join("laid.3mf");
    run(&mut s, "file.save_mesh", json!({"path": path.to_string_lossy(), "format": "3mf", "lay_on_print_faces": true, "manufacturing_intent": true}));
    let objs = objects(&path);
    assert_eq!(objs.len(), 2, "plate and floor");
    let floor = objs.iter().find(|zs| zs.iter().all(|z| *z > 5.0)).expect("the floor moved with its plate");
    let (lo, hi) = floor.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
    assert!(near(lo, 5.8) && near(hi, 6.0), "{lo} {hi}");
}

#[test]
fn an_stl_setup_export_adds_the_disc_too() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    let facets = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().matches("facet normal").count();
    let with = dir.path().join("with.stl");
    run(&mut s, "intent.setup.export", json!({"path": with.to_string_lossy(), "format": "stla"}));
    let without = dir.path().join("without.stl");
    run(&mut s, "file.export_stl", json!({"path": without.to_string_lossy(), "ascii": true}));
    assert!(facets(&with) > facets(&without), "{} {}", facets(&with), facets(&without));
    // The default layer height, 0.2 mm: the disc's top face lies at z = 4.2 and nothing else of the plate does.
    let heights = |p: &std::path::Path| -> Vec<f64> {
        std::fs::read_to_string(p)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().strip_prefix("vertex "))
            .filter_map(|v| v.split_whitespace().nth(2).and_then(|z| z.parse::<f64>().ok()))
            .collect()
    };
    assert!(heights(&with).iter().any(|z| (z - 4.2).abs() < 1e-5), "the disc's top");
    assert!(!heights(&without).iter().any(|z| (z - 4.2).abs() < 1e-5), "the plate alone has no face at 4.2");
    // A format that is not one of the four, and a path that says none, are refused.
    assert!(s.execute("intent.setup.export", &json!({"path": dir.path().join("x.obj").to_string_lossy()})).is_err());
    assert!(s.execute("intent.setup.export", &json!({"path": dir.path().join("x.stl"), "format": "obj"})).is_err());
}

#[test]
fn a_lost_item_stops_the_setup_export_unless_export_anyway() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    assert_eq!(setup_objects(&mut s, dir.path(), "fine.3mf", json!({})), 2);
    // Fill the counterbore: the step is gone and the saved choice (the style) has nothing to hold.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "corner": [10, 10, 0], "operation": "join"}));
    assert!(detect(&mut s).is_empty());
    let path = dir.path().join("blocked.3mf");
    let e = s.execute("intent.setup.export", &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("lost") && e.contains("print_bridge") && e.contains("bore:side"), "the report names the item: {e}");
    assert!(!path.exists(), "nothing was written");
    // Told to go on, it writes the file without the item and still names it.
    let r = from_setup(&mut s, dir.path(), "anyway.3mf", json!({"export_anyway": true}));
    assert_eq!(objects(&dir.path().join("anyway.3mf")).len(), 1, "{r}");
    assert!(r["applied"] == 0 && r["lost"].as_array().map(Vec::len) == Some(1) && r["lost"][0]["kind"] == "print_bridge", "{r}");
    // An item switched off is not lost: the user said it never applies.
    run(&mut s, "intent.set", json!({"body": "Plate", "face": r["lost"][0]["target"][0], "state": "off"}));
    let ok = from_setup(&mut s, dir.path(), "off.3mf", json!({}));
    assert_eq!(ok["lost"], json!([]), "{ok}");
}

/// A counterbore's criss-cross layers must fit in the counterbore under the step (z = 4, the
/// counterbore reaching down to the bed at z = 0): the default is two layers, so 5 mm layers (the
/// grid puts the second's top at 5) leave no room for them, and the status names a layer height
/// that does fit.
#[test]
fn a_counterbore_floor_that_does_not_fit_before_the_far_end_of_the_hole_no_longer_fits() {
    let mut s = plate(true);
    run(&mut s, "intent.setup.set", json!({"layer_height": 5.0}));
    let found = detect(&mut s);
    assert_eq!(found[0]["status"], "no_longer_fits", "{found:?}");
    let fits = found[0]["fits_mm"].as_f64().unwrap_or(0.0);
    assert!(fits > 0.0 && fits < 5.0, "{found:?}");
    assert!(found[0]["reason"].as_str().is_some_and(|r| r.contains("does not fit")), "{found:?}");
    // The layer height it names does fit.
    run(&mut s, "intent.setup.set", json!({"layer_height": fits}));
    assert_eq!(detect(&mut s)[0]["status"], "ok");
    // Fine layers fit with room to spare.
    run(&mut s, "intent.setup.set", json!({"layer_height": 0.2}));
    let found = detect(&mut s);
    assert!(found[0]["status"] == "ok" && found[0].get("fits_mm").is_none(), "{found:?}");
}

#[test]
fn a_roof_strip_too_thick_for_its_hole_is_left_out_with_a_warning() {
    let mut s = Session::default();
    fdm(&mut s);
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    // A 2 mm hole (radius 1): its strip has 1 - sin 45 = 0.29 mm of room, less than a 0.5 mm layer.
    run(&mut s, "solid.hole", json!({"position": [15, 0, 10], "direction": [0, 1, 0], "diameter": 2}));
    run(&mut s, "intent.setup.set", json!({"layer_height": 0.5}));
    let state = s.world_state().expect("state");
    let mut copy = s.doc.painted(&state);
    let setup = s.doc.active_setup().cloned().expect("a setup");
    let added = crate::intent::apply_on_copy(&s.doc, &mut copy, &[], solidcraft_io::Format::ThreeMf, &setup).expect("a copy to add to");
    assert!(added.names.is_empty(), "{:?}", added.names);
    assert!(added.warnings.iter().any(|w| w.contains("does not fit")), "{:?}", added.warnings);
    // It is skipped with its report, and the status says what does fit.
    assert_eq!(added.skipped.len(), 1, "{:?}", added.skipped);
    assert!(added.skipped[0].reason.contains("does not fit"), "{:?}", added.skipped);
    let found = detect(&mut s);
    assert_eq!(found[0]["status"], "no_longer_fits", "{found:?}");
    let fits = found[0]["fits_mm"].as_f64().unwrap_or(0.);
    assert!(fits > 0.28 && fits < 0.30, "the room is the layer height that does fit: {found:?}");
    assert!(found[0]["reason"].as_str().is_some_and(|r| r.contains("does not fit")), "{found:?}");
    // A layer that fits makes it OK again, with no fits value.
    run(&mut s, "intent.setup.set", json!({"layer_height": 0.2}));
    let found = detect(&mut s);
    assert!(found[0]["status"] == "ok" && found[0].get("fits_mm").is_none(), "{found:?}");
}

/// A plate whose counterbore step needs a floor, with an FDM setup that is not the active one.
fn plain_plate() -> Session {
    let mut s = plate(true);
    run(&mut s, "intent.setup.activate", json!({}));
    s
}

#[test]
fn a_setups_process_decides_what_is_found_and_the_choices_outlive_a_change_of_process() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plain_plate();
    // No active setup (the default of every design): nothing is found, drawn or added.
    assert!(detect(&mut s).is_empty());
    assert!(s.doc.manufacturing_intent.setups.len() == 1 && s.doc.active_setup().is_none());
    assert_eq!(plain_objects(&mut s, dir.path(), "none.3mf"), 1);
    // The setup can be asked about without being active.
    let asked = run(&mut s, "intent.detect", json!({"setup": "FDM"}));
    assert_eq!(asked["items"].as_array().map(Vec::len), Some(1), "{asked}");
    // FDM: the step of the counterbore gets its floor in an export from the setup.
    run(&mut s, "intent.setup.activate", json!({"setup": "FDM"}));
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    assert_eq!(setup_objects(&mut s, dir.path(), "fdm.3mf", json!({})), 2);
    assert_eq!(plain_objects(&mut s, dir.path(), "fdm-plain.3mf"), 1, "File > Export is plain by default");
    // CNC has no print bridge: the file is the plate alone, and the choices made are kept.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "on"}));
    run(&mut s, "intent.setup.set", json!({"process": "cnc"}));
    assert!(detect(&mut s).is_empty());
    assert_eq!(setup_objects(&mut s, dir.path(), "cnc.3mf", json!({})), 1);
    assert_eq!(s.doc.manufacturing_intent.items.len(), 1);
    run(&mut s, "intent.setup.set", json!({"process": "fdm"}));
    assert_eq!(setup_objects(&mut s, dir.path(), "fdm-again.3mf", json!({})), 2);
    // A setup whose process is none has nothing to say either.
    run(&mut s, "intent.setup.set", json!({"process": "none"}));
    assert!(detect(&mut s).is_empty());
    assert_eq!(setup_objects(&mut s, dir.path(), "none-setup.3mf", json!({})), 1);
}

#[test]
fn an_on_override_where_no_rule_finds_anything_uses_the_picked_circle_with_a_warning() {
    let dir = tempfile::tempdir().expect("a temp folder");
    // Cut from the top, the counterbore's step faces up: no rule finds a hole that needs a floor.
    let mut s = plate(false);
    assert!(detect(&mut s).is_empty());
    // A pick that is on no circle is refused, whatever it asks for.
    let e = s.execute("intent.set", &json!({"body": "Plate", "point": [1.0, 1.0, 10.0], "state": "on"})).unwrap_err().to_string();
    assert!(e.contains("no manufacturing intent"), "{e}");
    // On at the circle where the narrow hole meets the step (z = 6) takes that circle as the floor.
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [18.0, 15.0, 6.0], "state": "on", "value": {"mode": "fdm", "text": "floor"}}));
    let item = &r["item"];
    assert!(item["state"] == "on" && item["active"] == true && item["detected"] == false && item["variant"] == "picked", "{r}");
    assert!(near(item["radius_mm"].as_f64().unwrap_or(0.), 3.), "{r}");
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "a warning line: {r}");
    assert_eq!(s.doc.manufacturing_intent.items.len(), 1);
    // The export from the setup adds a floor from the picked circle's plane (z = 6, the bed at 0: 6.0 to 6.2) and says so.
    let out = from_setup(&mut s, dir.path(), "picked.3mf", json!({}));
    let objs = objects(&dir.path().join("picked.3mf"));
    assert_eq!(objs.len(), 2, "{out}");
    let disc = objs.iter().find(|zs| zs.iter().all(|z| *z >= 6. - 1e-6 && *z <= 6.2 + 1e-6)).expect("the floor");
    assert!(disc.iter().any(|z| near(*z, 6.2)), "{disc:?}");
    assert!(out["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("picked")))), "{out}");
    // It survives a save and keeps its eye; a saved on whose circle is gone is listed, not drawn.
    assert_eq!(run(&mut s, "intent.list", json!({}))["items"][0]["variant"], "picked");
    // Auto forgets it as it does any choice (its style value too).
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [18.0, 15.0, 6.0], "state": "auto", "value": {"mode": "fdm"}}));
    assert!(s.doc.manufacturing_intent.items.is_empty());
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [18.0, 15.0, 6.0], "state": "auto"}));
    assert!(r["item"]["state"] == "auto" && r["item"]["detected"] == false && r["item"]["active"] == false, "{r}");
    // With no active setup the refusal says why.
    run(&mut s, "intent.setup.activate", json!({}));
    let e = s.execute("intent.set", &json!({"body": "Plate", "point": [19.0, 15.0, 4.0]})).unwrap_err().to_string();
    assert!(e.contains("no active setup"), "{e}");
}

#[test]
fn an_items_eye_hides_it_from_the_view_not_from_the_export() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    let drawn = |s: &mut Session| {
        let world = s.world_state().expect("state");
        crate::intent::overlays(&s.doc, &world).expect("overlays")
    };
    let seen = drawn(&mut s);
    assert_eq!((seen.found, seen.active, seen.items.len()), (1, 1, 1));
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "visible": false}));
    assert_eq!(r["item"]["visible"], false);
    assert_eq!(r["item"]["state"], "auto", "the eye is not the state");
    assert_eq!(s.doc.manufacturing_intent.items.len(), 1, "a hidden item is saved");
    let hidden = drawn(&mut s);
    assert_eq!((hidden.found, hidden.active, hidden.items.len()), (1, 1, 0));
    assert_eq!(setup_objects(&mut s, dir.path(), "hidden.3mf", json!({})), 2, "hidden, still applied");
    // Off is a different thing: drawn dim, not applied.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "visible": true, "state": "off"}));
    let off = drawn(&mut s);
    assert_eq!((off.active, off.items.len(), off.items.first().map(|i| i.active)), (0, 1, Some(false)));
    // No active setup, nothing drawn.
    run(&mut s, "intent.setup.activate", json!({}));
    assert!(drawn(&mut s).items.is_empty());
}

/// Overlays are not geometry: a ray through a floor's place meets exactly what it met before, and
/// the model has no body for the view's floor.
#[test]
fn an_overlay_is_no_geometry_a_ray_through_it_meets_the_model() {
    let mut s = plain_plate();
    let rays = json!([
        // Through the narrow hole, where the floor sits (z 4 to 4.2): the hole is open, so nothing.
        {"origin": [16.5, 15, 20], "dir": [0, 0, -1]},
        // Through the counterbore from below, into the same floor.
        {"origin": [16.5, 15, -20], "dir": [0, 0, 1]},
        // Beside the hole: the plate's top face.
        {"origin": [19, 15, 20], "dir": [0, 0, -1]},
    ]);
    let before = run(&mut s, "view.pick", json!({"rays": rays, "all": true}));
    let bodies_before = s.world_state().map(|w| w.bodies.len()).unwrap_or(0);
    run(&mut s, "intent.setup.activate", json!({"setup": "FDM"}));
    assert_eq!(detect(&mut s).len(), 1, "the floor is there for the view");
    let world = s.world_state().expect("state");
    let shown = crate::intent::overlays(&s.doc, &world).expect("overlays");
    assert_eq!(shown.items.len(), 1, "and drawn");
    let after = run(&mut s, "view.pick", json!({"rays": rays, "all": true}));
    assert_eq!(before, after, "picking ignores the overlay");
    let none = |i: usize| after["hits"][i].is_null() || after["hits"][i].as_array().is_some_and(Vec::is_empty);
    assert!(none(0) && none(1), "{after}");
    assert_eq!(after["hits"][2][0]["body"], "Plate", "{after}");
    assert_eq!(world.bodies.len(), bodies_before, "the model holds no body for it");
}

/// What the export's copy gains: the volume of the bodies added to it, and how many.
fn added(s: &mut Session) -> (f64, usize) {
    let state = s.world_state().expect("state");
    let mut copy = s.doc.painted(&state);
    let setup = s.doc.active_setup().cloned().expect("a setup");
    let added = crate::intent::apply_on_copy(&s.doc, &mut copy, &[], solidcraft_io::Format::ThreeMf, &setup).expect("a copy to add to");
    let volume = added.names.iter().map(|n| copy.bodies.iter().find(|b| &b.name == n).and_then(|b| b.body.volume_at(1e-6)).expect("a volume")).sum();
    (volume, added.names.len())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs()
}

/// Where a floor lies along the layers: a step at 3.3 mm in 0.2 mm layers gives a floor from 3.3
/// to 3.6 (the next layer boundary at or above 3.5), a step on the grid (3.2) gives 3.2 to 3.4.
#[test]
fn a_floor_fills_one_whole_layer_on_the_grid() {
    for (depth, top) in [(3.3, 3.6), (3.2, 3.4)] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut s = plate_with(true, depth, 6.0);
        floor_style(&mut s, [19.0, 15.0, depth]);
        from_setup(&mut s, dir.path(), "grid.3mf", json!({}));
        let objs = objects(&dir.path().join("grid.3mf"));
        let disc = objs.iter().find(|zs| zs.iter().all(|z| *z >= depth - 1e-6 && *z <= top + 1e-6)).expect("the floor");
        let (lo, hi) = disc.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
        assert!(near(lo, depth) && near(hi, top), "{depth}: {lo} to {hi}");
    }
}

/// The criss-cross bridge: two layers in the counterbore under the step, no drilling. The first is the
/// counterbore's outline (radius 5.5) less a slot as wide as the hole (radius 3), the second the
/// outline less a square the hole's diameter on a side; the step is on the grid (z = 4), so each
/// is 0.2 mm thick.
#[test]
fn a_criss_cross_bridge_has_the_slot_and_the_square_openings() {
    let (big, small, layer) = (5.5_f64, 3.0_f64, 0.2);
    let disc = std::f64::consts::PI * big * big;
    let slot = 2.0 * (small * (big * big - small * small).sqrt() + big * big * (small / big).det_asin());
    let first = disc - slot;
    let second = disc - 4.0 * small * small;
    // The default for a hole this wide (6 mm, at least two 0.45 mm lines across) is criss-cross.
    let mut s = plate(true);
    let (volume, count) = added(&mut s);
    assert!(count >= 2, "two slabs at least: {count}");
    assert!(close(volume, (first + second) * layer), "{volume} against {}", (first + second) * layer);
    // Said so, it is the same.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "value": {"mode": "fdm", "text": "criss_cross"}}));
    assert!(close(added(&mut s).0, (first + second) * layer));
    // The floor style is one disc of the hole's radius.
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    let (volume, count) = added(&mut s);
    assert_eq!(count, 1);
    assert!(close(volume, std::f64::consts::PI * small * small * layer), "{volume}");
    // A style that is neither is refused.
    assert!(s.execute("intent.set", &json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "value": {"mode": "fdm", "text": "zigzag"}})).is_err());
    // The line width of the profile moves the threshold: lines 3.5 mm wide make a 6 mm hole too narrow for criss-cross.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "value": {"mode": "fdm"}}));
    run(&mut s, "intent.setup.set", json!({"line_width": 3.5}));
    assert_eq!(added(&mut s).1, 1, "a floor, the hole is under two line widths");
}

/// The criss-cross layers stand in the counterbore, under the step (z = 4), where they close the
/// opening the ledge would bridge; above the step the plate is solid round the hole and they would
/// add nothing. The layers are 0.2 mm thick on the grid, so the two lie between 3.6 and 4, the
/// first (a slot's two half moons) under the second.
#[test]
fn the_criss_cross_layers_stand_in_the_counterbore_under_the_step() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    from_setup(&mut s, dir.path(), "criss.3mf", json!({}));
    let objs = objects(&dir.path().join("criss.3mf"));
    let (plate_zs, layers): (Vec<_>, Vec<_>) = objs.iter().partition(|zs| zs.iter().any(|z| *z > 4.0 + 1e-6));
    assert_eq!(plate_zs.len(), 1, "the plate alone rises past the step: {objs:?}");
    assert!(layers.len() >= 2, "the layers are separate solids: {objs:?}");
    let (lo, hi) = layers.iter().flat_map(|zs| zs.iter()).fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
    assert!(near(lo, 3.6) && near(hi, 4.0), "the layers lie between 3.6 and 4: {lo} to {hi}");
    // Off the grid (a step at 3.3 in 0.2 mm layers), the second layer ends on the boundary above the step.
    let mut off = plate_with(true, 3.3, 6.0);
    from_setup(&mut off, dir.path(), "off.3mf", json!({}));
    let objs = objects(&dir.path().join("off.3mf"));
    let hi = objs.iter().filter(|zs| zs.iter().all(|z| *z <= 3.5 + 1e-6)).flat_map(|zs| zs.iter().copied()).fold(f64::MIN, f64::max);
    assert!(near(hi, 3.4), "the layer boundary at or above 3.3 is 3.4: {hi}");
}

/// The default style follows the hole's size: a hole under two line widths across (0.9 mm) gets
/// the floor.
#[test]
fn the_default_style_picks_by_the_holes_diameter() {
    let layer = 0.2;
    let mut thin = plate_with(true, 4.0, 0.8);
    let (volume, count) = added(&mut thin);
    assert_eq!(count, 1, "a floor");
    assert!(close(volume, std::f64::consts::PI * 0.4 * 0.4 * layer), "{volume}");
    let mut wide = plate_with(true, 4.0, 1.0);
    assert!(added(&mut wide).1 >= 2, "criss-cross");
}

/// The plate's volume.
fn plate_volume(s: &Session) -> f64 {
    s.model.state().body("Plate").and_then(|b| b.body.volume_at(1e-6)).expect("a volume")
}

/// What the two bridge layers of a counterbore of radius `rc` over a hole of radius `r`, each
/// `layer` thick, take out: the slot (out to the counterbore's wall) and the square, both 0.02 mm
/// wider than the hole, each less the bore's disc.
fn layers_volume(rc: f64, r: f64, layer: f64) -> f64 {
    let q = r + 0.01;
    let slot = 2.0 * (q * (rc * rc - q * q).sqrt() + rc * rc * (q / rc).det_asin());
    layer * (slot - std::f64::consts::PI * r * r) + layer * (4.0 * q * q - std::f64::consts::PI * r * r)
}

/// A plate with a counterbore cut from below (`extra` adds to the hole's parameters), the way an
/// older design has it: with `bridge` of 0.2 mm saved on the hole when `bridged`. A new hole
/// cannot set the flag, so the design is written as the old build wrote it and opened.
fn old_plate(extra: Value, bridged: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    let mut hole = json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        hole[k] = v;
    }
    run(&mut s, "solid.hole", hole);
    if !bridged {
        return s;
    }
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).expect("the design's JSON");
    let mut bridged = 0;
    for f in v["features"].as_array_mut().expect("features") {
        if f["type"] == "hole" {
            f["hole"]["bridge"] = json!("0.2 mm");
            bridged += 1;
        }
    }
    assert_eq!(bridged, 1);
    Session::new(solidcraft_doc::Document::from_json(&v.to_string()).expect("an old design opens"))
}

fn hole_id(s: &Session) -> u64 {
    s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. })).map(|f| f.id).expect("a hole")
}

/// An older design's bridged counterbore keeps its two cut layers: the volume is the plain
/// counterbore's less the layers, through all, blind and with a drill point, after saving and
/// reopening, and after the hole is edited (a new hole cannot set the flag, an old one keeps it).
#[test]
fn an_old_bridged_counterbore_keeps_its_cut_layers() {
    for (extra, rc, r) in [
        (json!({}), 5.5, 3.0),
        (json!({"depth": 8}), 5.5, 3.0),
        (json!({"depth": 8, "tip_angle": "118 deg"}), 5.5, 3.0),
        (json!({"diameter": 5}), 5.5, 2.5),
    ] {
        let plain = old_plate(extra.clone(), false);
        let old = old_plate(extra.clone(), true);
        let cut = layers_volume(rc, r, 0.2);
        assert!(close(plate_volume(&plain) - plate_volume(&old), cut), "{extra}: {} vs {}", plate_volume(&plain) - plate_volume(&old), cut);
        let saved = old.doc.to_json();
        assert!(saved.contains("\"bridge\""), "the design keeps the flag");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&saved).expect("reopens"));
        assert!(close(plate_volume(&reopened), plate_volume(&old)), "the layers survive reopening");
    }
    // Edited with the Hole command (as its dialog does), the hole keeps what it had.
    let mut old = old_plate(json!({}), true);
    let id = hole_id(&old);
    let params = json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 5, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4});
    run(&mut old, "timeline.redefine", json!({"feature": id, "command": "solid.hole", "params": params}));
    assert!(old.doc.to_json().contains("\"bridge\""), "an edit keeps the old hole's layers");
    let plain = old_plate(json!({"diameter": 5}), false);
    assert!(close(plate_volume(&plain) - plate_volume(&old), layers_volume(5.5, 2.5, 0.2)));
}

/// A new hole cannot set a printing bridge: it is manufacturing intent now.
#[test]
fn a_new_hole_cannot_set_a_bridge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    let hole = json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4, "bridge": "0.2 mm"});
    let refused = s.execute("solid.hole", &hole).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("manufacturing intent") && refused.contains("intent.set") && refused.contains("intent.move_from_hole"), "{refused}");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. })), "no hole was made");
    let mut null = hole.clone();
    null["bridge"] = Value::Null;
    run(&mut s, "solid.hole", null);
    assert!(!s.doc.to_json().contains("\"bridge\""));
}

/// Move to manufacturing intent: the flag is cleared, the model grows by the layers it cut, a
/// criss-cross print bridge is on in an active FDM setup, and one undo puts all of it back.
#[test]
fn move_from_hole_turns_the_flag_into_an_on_criss_cross_item_and_undoes_in_one_step() {
    let plain_volume = plate_volume(&old_plate(json!({}), false));
    let mut s = old_plate(json!({}), true);
    let old_volume = plate_volume(&s);
    let cut = layers_volume(5.5, 3.0, 0.2);
    assert!(close(plain_volume - old_volume, cut));
    assert!(s.doc.manufacturing_intent.is_default(), "an old design has no manufacturing intent");
    let id = hole_id(&s);
    let n = s.undo.len();
    let r = run(&mut s, "intent.move_from_hole", json!({"feature": id}));
    assert_eq!(s.undo.len(), n + 1, "one undo step");
    assert!(!s.doc.to_json().contains("\"bridge\""), "the hole no longer has the flag");
    assert!(close(plate_volume(&s), plain_volume) && plate_volume(&s) > old_volume, "the model has the layers' volume back");
    let intent = &s.doc.manufacturing_intent;
    assert_eq!(intent.setups.len(), 1, "{intent:?}");
    assert_eq!((intent.setups[0].process, intent.setups[0].name.as_str()), (FabricationMode::Fdm, "Print"));
    assert!(near(intent.setups[0].profile.layer_height, 0.2), "the flag's layer height");
    assert_eq!(intent.active_setup.as_deref(), Some(intent.setups[0].id.as_str()), "the setup is active");
    assert_eq!(intent.items.len(), 1, "{intent:?}");
    assert_eq!((intent.items[0].kind.as_str(), intent.items[0].state), ("print_bridge", solidcraft_doc::IntentState::On));
    assert_eq!(r["items"][0]["style"], "criss_cross", "{r}");
    assert_eq!((r["items"][0]["state"].as_str(), r["items"][0]["active"].as_bool()), (Some("on"), Some(true)), "{r}");
    assert!(near(r["layer_mm"].as_f64().unwrap_or_default(), 0.2), "{r}");
    assert_eq!(r["shows_intent"], true, "the window is told to show what moved: {r}");
    // Nothing is left to move.
    assert!(s.execute("intent.move_from_hole", &json!({"feature": id})).is_err());
    // One undo restores the flag, the volume and the intent.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.to_json().contains("\"bridge\""), "the flag is back");
    assert!(close(plate_volume(&s), old_volume), "the layers are cut again");
    assert!(s.doc.manufacturing_intent.is_default(), "the setup and the item are gone");
}

/// A setup that does not cover the body the hole cuts is refused: that body would lose its
/// printing layers with no print bridge to give them back.
#[test]
fn move_from_hole_refuses_a_setup_that_does_not_cover_the_body_it_cuts() {
    let mut s = old_plate(json!({}), true);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Spare"}));
    run(&mut s, "intent.setup.add", json!({"name": "Spare only", "process": "fdm", "body": "Spare"}));
    let id = hole_id(&s);
    let before = s.doc.to_json();
    let refused = s.execute("intent.move_from_hole", &json!({"feature": id})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("does not cover") && refused.contains("nothing was changed"), "{refused}");
    assert_eq!(s.doc.to_json(), before, "the design is as it was");
}

/// A hole that cuts a body the setup covers and one it does not is refused whole: the coverage is
/// read from every body the hole cuts, so the covered one cannot hide the other.
#[test]
fn move_from_hole_refuses_a_hole_that_cuts_a_covered_and_an_uncovered_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Twin"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4}),
    );
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).expect("the design's JSON");
    for f in v["features"].as_array_mut().expect("features") {
        if f["type"] == "hole" {
            f["hole"]["bridge"] = json!("0.2 mm");
        }
    }
    let mut s = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).expect("an old design opens"));
    run(&mut s, "intent.setup.add", json!({"name": "Plate only", "process": "fdm", "body": "Plate"}));
    let id = hole_id(&s);
    let before = s.doc.to_json();
    let refused = s.execute("intent.move_from_hole", &json!({"feature": id})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("does not cover") && refused.contains("Twin") && refused.contains("nothing was changed"), "{refused}");
    assert!(!refused.contains("`Plate`"), "{refused}");
    assert_eq!(s.doc.to_json(), before, "the design is as it was");
}

/// The cap is reduced on this test's thread so two real bodies cross the report boundary.
#[test]
fn move_from_hole_refuses_an_uncovered_body_after_the_report_limit() {
    let _limit = crate::intent::report_test_limit::Guard::set(1);
    let mut s = migration_pair(false);
    let plain = migration_pair_plain(false);
    let setup = plain.doc.manufacturing_intent.active().unwrap();
    let whole = solidcraft_doc::IntentSetup { target: solidcraft_doc::SetupTarget::Design, ..setup.clone() };
    let world = plain.world_state().unwrap();
    let report = crate::intent::report(&plain.doc, &world, &whole, Some("print_bridge")).unwrap();
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].body, "Plate");
    let found = crate::intent::kind("print_bridge").unwrap().detect(&crate::intent::Ctx::of(&plain.doc, &world, &whole)).unwrap();
    assert!(found.iter().skip(1).any(|f| f.body == "Twin"), "the uncovered body is beyond the cap");
    assert_migration_pair_refused(&mut s);
}

/// The upper slab is cut only by the shaft: it has no step for detection to report. Coverage
/// must therefore come from the hole result even though the covered plate supplies a finding.
#[test]
fn move_from_hole_refuses_an_uncovered_cut_without_a_bridge_finding() {
    let plain = migration_pair_plain(true);
    let setup = plain.doc.manufacturing_intent.active().unwrap();
    let whole = solidcraft_doc::IntentSetup { target: solidcraft_doc::SetupTarget::Design, ..setup.clone() };
    let world = plain.world_state().unwrap();
    let found = crate::intent::kind("print_bridge").unwrap().detect(&crate::intent::Ctx::of(&plain.doc, &world, &whole)).unwrap();
    assert!(found.iter().any(|f| f.body == "Plate"));
    assert!(found.iter().all(|f| f.body != "Twin"));
    assert_migration_pair_refused(&mut migration_pair(true));
}

fn migration_pair_plain(shaft_only: bool) -> Session {
    let mut s = Session::default();
    for (name, z, height) in [("Plate", 0, 10), ("Twin", if shaft_only { 6 } else { 0 }, if shaft_only { 4 } else { 10 })] {
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": height, "corner": [0, 0, z], "body_name": name}));
    }
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4}),
    );
    run(&mut s, "intent.setup.add", json!({"name": "Plate only", "process": "fdm", "body": "Plate"}));
    s
}

fn migration_pair(shaft_only: bool) -> Session {
    let s = migration_pair_plain(shaft_only);
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for f in v["features"].as_array_mut().unwrap() {
        if f["type"] == "hole" {
            f["hole"]["bridge"] = json!("0.2 mm");
        }
    }
    Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap())
}

fn assert_migration_pair_refused(s: &mut Session) {
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let id = hole_id(s);
    let refused = s.execute("intent.move_from_hole", &json!({"feature": id})).unwrap_err().to_string();
    assert!(refused.contains("does not cover") && refused.contains("Twin") && refused.contains("nothing was changed"), "{refused}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
}

/// Coverage is read from every body the hole cuts, wherever it comes in the order: with many
/// bodies cut, the setup covering the first and the uncovered ones last, the refusal still names
/// the last (the report's item limit, 10,000, cannot be reached in a test; the check does not use
/// the report, and also not the detection's findings, which skip a bridge whose faces have no name).
#[test]
fn move_from_hole_refuses_an_uncovered_body_late_in_a_long_list_of_bodies() {
    let mut s = Session::default();
    let names: Vec<String> = (0..12).map(|i| format!("B{i:02}")).collect();
    for n in &names {
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": n}));
    }
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 15, 0], "direction": [0, 0, 1], "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4}),
    );
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).expect("the design's JSON");
    for f in v["features"].as_array_mut().expect("features") {
        if f["type"] == "hole" {
            f["hole"]["bridge"] = json!("0.2 mm");
        }
    }
    let mut s = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).expect("an old design opens"));
    run(&mut s, "intent.setup.add", json!({"name": "First only", "process": "fdm", "body": "B00"}));
    let id = hole_id(&s);
    let before = s.doc.to_json();
    let refused = s.execute("intent.move_from_hole", &json!({"feature": id})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("does not cover") && refused.contains("nothing was changed"), "{refused}");
    for n in &names[1..] {
        assert!(refused.contains(&format!("`{n}`")), "{n} is named: {refused}");
    }
    assert!(!refused.contains("`B00`"), "{refused}");
    assert_eq!(s.doc.to_json(), before, "the design is as it was");
}

/// With an FDM setup already there, it takes the item (and is made active); a hole without a
/// bridge is refused.
#[test]
fn move_from_hole_uses_an_fdm_setup_that_is_there_and_refuses_a_hole_without_a_bridge() {
    let mut s = old_plate(json!({}), true);
    run(&mut s, "intent.setup.add", json!({"name": "Mill", "process": "cnc"}));
    run(&mut s, "intent.setup.add", json!({"name": "Printer", "process": "fdm", "layer_height": 0.3}));
    let id = hole_id(&s);
    let r = run(&mut s, "intent.move_from_hole", json!({"feature": id}));
    let intent = &s.doc.manufacturing_intent;
    assert_eq!(intent.setups.len(), 2, "no setup is added");
    assert_eq!(intent.active().map(|x| x.name.as_str()), Some("Printer"), "the FDM setup is active now");
    assert_eq!(intent.items.len(), 1);
    assert!(r["param_warnings"].to_string().contains("layer height"), "{r}");
    let mut plain = old_plate(json!({}), false);
    let id = hole_id(&plain);
    let refused = plain.execute("intent.move_from_hole", &json!({"feature": id})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("printing bridge"), "{refused}");
    assert!(plain.doc.manufacturing_intent.is_default(), "nothing changed");
}

#[test]
fn intent_set_and_list_report_the_style_of_a_print_bridge() {
    let mut s = plate(true);
    // The default for a hole this wide is criss-cross; list and set both say so.
    let items = detect(&mut s);
    assert_eq!(items[0]["style"], "criss_cross", "{items:?}");
    let listed = run(&mut s, "intent.list", json!({}));
    assert_eq!(listed["items"][0]["style"], "criss_cross", "{listed}");
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "value": {"mode": "fdm", "text": "floor"}}));
    assert_eq!(r["item"]["style"], "floor", "{r}");
    assert_eq!(run(&mut s, "intent.list", json!({}))["items"][0]["style"], "floor");
    // Changing only the state keeps the style; the other style can be set back.
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "on"}));
    assert_eq!((r["item"]["style"].as_str(), r["item"]["state"].as_str()), (Some("floor"), Some("on")), "{r}");
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "value": {"mode": "fdm", "text": "criss_cross"}}));
    assert_eq!(r["item"]["style"], "criss_cross", "{r}");
}

#[test]
fn a_floor_export_reports_no_raw_mesher_text() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    for format in ["stl", "3mf"] {
        let r = from_setup(&mut s, dir.path(), &format!("floor.{format}"), json!({}));
        let text = r["warnings"].to_string();
        assert!(!text.contains("shaping stopped") && !text.contains("(Points)"), "{text}");
    }
}

#[test]
fn mesh_notes_about_added_bridges_are_put_in_plain_words() {
    let added = vec!["Print bridge 1".to_string()];
    let notes = vec![
        "Print bridge 1: face 0: its shaping stopped at a bound (Points) with the 25° asked reached (smallest angle 29.30°)".to_string(),
        "Print bridge 1: face 2: smallest angle 20.00°, short of the 25° asked (stopped by: Points)".to_string(),
        "Plate: face 3: its shaping stopped at a bound (Points) with the 25° asked reached (smallest angle 27.00°)".to_string(),
    ];
    let out = super::bridge_mesh_notes(notes, &added);
    assert_eq!(out.len(), 2, "{out:?}");
    assert!(out[0].starts_with("`Print bridge 1`: its mesh is a little coarser") && !out[0].contains("Points"), "{out:?}");
    assert!(out[1].starts_with("Plate: face 3"), "other bodies' notes pass unchanged: {out:?}");
}
