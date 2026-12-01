//! Tests for manufacturing intent (#21070, RFC 0023) with print bridges as its first kind: the
//! modes, the search on exact geometry, the user's choices, the settings, and what an STL or 3MF
//! export adds. The expected values are derived by hand from each fixture's geometry.

use serde_json::{Value, json};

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

/// The design is made by printing.
fn fdm(s: &mut Session) {
    run(s, "intent.mode.set", json!({"mode": "fdm"}));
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
    assert!(b["detected"] == true && b["active"] == true, "{b}");
    // The disc is the narrow hole's circle (diameter 6) at the step plane z = 4 over the axis.
    assert!(near(b["radius_mm"].as_f64().unwrap_or(0.), 3.), "{b}");
    let at = b["at"].as_array().expect("at");
    assert!(near(at[0].as_f64().unwrap_or(0.), 15.) && near(at[1].as_f64().unwrap_or(0.), 15.) && near(at[2].as_f64().unwrap_or(0.), 4.), "{b}");
    // Printing the other way up turns the same part's step into one that faces up: nothing to bridge.
    run(&mut down, "intent.settings.set", json!({"direction": [0, 0, -1]}));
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
    run(&mut s, "intent.settings.set", json!({"direction": [0, 1, 0]}));
    assert!(detect(&mut s).is_empty());
}

#[test]
fn the_mode_and_settings_are_saved_checked_and_undoable() {
    let mut s = Session::default();
    assert!(s.doc.manufacturing_intent.is_default());
    // Settings belong to a mode: none has none to set.
    assert!(s.execute("intent.settings.set", &json!({"layer_height": 0.3})).is_err());
    fdm(&mut s);
    let r = run(&mut s, "intent.settings.set", json!({"layer_height": 0.3}));
    assert!(near(r["fdm"]["layer_height"].as_f64().unwrap_or(0.), 0.3) && r["fdm"]["direction"] == json!([0.0, 0.0, 1.0]), "{r}");
    for bad in [
        json!({"layer_height": 0}),
        json!({"layer_height": 50}),
        json!({"direction": [0, 0, 0]}),
        json!({"direction": "up"}),
        json!({"layer_height": "x"}),
        json!({"mode": "cnc", "layer_height": 0.3}),
    ] {
        assert!(s.execute("intent.settings.set", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("intent.mode.set", &json!({"mode": "laser"})).is_err());
    assert!(s.execute("intent.mode.set", &json!({})).is_err());
    assert!(near(s.doc.manufacturing_intent.fdm.layer_height, 0.3));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.manufacturing_intent.is_default());
}

/// The positions of every object of a 3MF the export wrote.
fn objects(path: &std::path::Path) -> Vec<Vec<f64>> {
    let bytes = std::fs::read(path).expect("the 3MF was written");
    let (objects, _) = solidcraft_io::read_3mf(&bytes).expect("a readable 3MF");
    objects.iter().map(|o| o.positions.iter().map(|p| p.z).collect()).collect()
}

#[test]
fn a_3mf_export_adds_a_layer_thick_disc_only_with_the_option_and_step_never_does() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    run(&mut s, "intent.settings.set", json!({"layer_height": 0.25}));
    // Default: the design has an active bridge, so the file holds the plate and the disc.
    let with = dir.path().join("with.3mf");
    run(&mut s, "file.export_3mf", json!({"path": with.to_string_lossy()}));
    let objs = objects(&with);
    assert_eq!(objs.len(), 2, "plate and disc");
    // The disc lies between z = 4 and z = 4 + the layer height.
    let disc = objs.iter().find(|zs| zs.iter().all(|z| *z >= 4. - 1e-6 && *z <= 4.25 + 1e-6)).expect("the disc");
    let (lo, hi) = disc.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
    assert!(near(lo, 4.) && near(hi, 4.25), "{lo} {hi}");
    // Off by the option, or by the user's choice: the plate alone.
    let without = dir.path().join("without.3mf");
    run(&mut s, "file.export_3mf", json!({"path": without.to_string_lossy(), "apply_intent": false}));
    assert_eq!(objects(&without).len(), 1);
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "off"}));
    let off = dir.path().join("off.3mf");
    run(&mut s, "file.export_3mf", json!({"path": off.to_string_lossy()}));
    assert_eq!(objects(&off).len(), 1);
    // Switched on again: the disc is back, and asking for it where no bridge applies adds nothing.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "on"}));
    let on = dir.path().join("on.3mf");
    run(&mut s, "file.export_3mf", json!({"path": on.to_string_lossy(), "apply_intent": true}));
    assert_eq!(objects(&on).len(), 2);
    // The design never holds the disc, and a STEP file is the plate as before.
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(!serde_json::to_string(&*s.doc).unwrap_or_default().contains("Print bridge"));
    let step_with = dir.path().join("with.step");
    run(&mut s, "file.export_step", json!({"path": step_with.to_string_lossy()}));
    let mut plain = plate(true);
    let step_plain = dir.path().join("plain.step");
    run(&mut plain, "file.export_step", json!({"path": step_plain.to_string_lossy()}));
    let count = |p: &std::path::Path, what: &str| std::fs::read_to_string(p).unwrap_or_default().matches(what).count();
    for what in ["ADVANCED_FACE", "MANIFOLD_SOLID_BREP", "CYLINDRICAL_SURFACE"] {
        assert_eq!(count(&step_with, what), count(&step_plain, what), "{what}");
    }
    // Asking for the intent in a format no kind has anything to say in adds nothing and is no error.
    let step_asked = dir.path().join("asked.step");
    run(&mut s, "file.export", json!({"path": step_asked.to_string_lossy(), "apply_intent": true}));
    assert_eq!(count(&step_asked, "ADVANCED_FACE"), count(&step_plain, "ADVANCED_FACE"));
    assert!(s.execute("file.export", &json!({"path": dir.path().join("b.step").to_string_lossy(), "apply_intent": "yes"})).is_err());
}

#[test]
fn an_stl_export_adds_the_disc_too() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    let facets = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().matches("facet normal").count();
    let with = dir.path().join("with.stl");
    run(&mut s, "file.export_stl", json!({"path": with.to_string_lossy(), "ascii": true}));
    let without = dir.path().join("without.stl");
    run(&mut s, "file.export_stl", json!({"path": without.to_string_lossy(), "ascii": true, "apply_intent": false}));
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
}

#[test]
fn a_roof_strip_too_thick_for_its_hole_is_left_out_with_a_warning() {
    let mut s = Session::default();
    fdm(&mut s);
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    // A 2 mm hole (radius 1): its strip has 1 - sin 45 = 0.29 mm of room, less than a 0.5 mm layer.
    run(&mut s, "solid.hole", json!({"position": [15, 0, 10], "direction": [0, 1, 0], "diameter": 2}));
    run(&mut s, "intent.settings.set", json!({"layer_height": 0.5}));
    let state = s.world_state().expect("state");
    let mut copy = s.doc.painted(&state);
    let added = crate::intent::apply_on_copy(&s.doc, &mut copy, &[], solidcraft_io::Format::ThreeMf, None).expect("a copy to add to");
    assert!(added.names.is_empty(), "{:?}", added.names);
    assert!(added.warnings.iter().any(|w| w.contains("does not fit")), "{:?}", added.warnings);
}

/// A plate whose counterbore step needs a floor, with no mode chosen: the design as it always was.
fn plain_plate() -> Session {
    let mut s = plate(true);
    run(&mut s, "intent.mode.set", json!({"mode": "none"}));
    s
}

fn written_objects(s: &mut Session, dir: &std::path::Path, name: &str, extra: Value) -> usize {
    let path = dir.join(name);
    let mut p = json!({"path": path.to_string_lossy()});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    run(s, "file.export_3mf", p);
    objects(&path).len()
}

#[test]
fn mode_none_exports_unchanged_fdm_adds_bridges_and_cnc_does_not() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plain_plate();
    // Mode none (the default of every design): nothing is found, drawn or added, even when asked.
    assert!(detect(&mut s).is_empty());
    assert_eq!(written_objects(&mut s, dir.path(), "none.3mf", json!({})), 1);
    assert_eq!(written_objects(&mut s, dir.path(), "none-asked.3mf", json!({"apply_intent": true})), 1);
    assert!(s.doc.manufacturing_intent.is_default(), "an export never writes to the design");
    // FDM: the step of the counterbore gets its floor, by default.
    run(&mut s, "intent.mode.set", json!({"mode": "fdm"}));
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    assert_eq!(written_objects(&mut s, dir.path(), "fdm.3mf", json!({})), 2);
    assert_eq!(written_objects(&mut s, dir.path(), "fdm-off.3mf", json!({"apply_intent": false})), 1);
    // CNC has no print bridge: the file is the plate alone, and the choices made are kept.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "on"}));
    run(&mut s, "intent.mode.set", json!({"mode": "cnc"}));
    assert!(detect(&mut s).is_empty());
    assert_eq!(written_objects(&mut s, dir.path(), "cnc.3mf", json!({})), 1);
    assert_eq!(s.doc.manufacturing_intent.items.len(), 1);
    run(&mut s, "intent.mode.set", json!({"mode": "fdm"}));
    assert_eq!(written_objects(&mut s, dir.path(), "fdm-again.3mf", json!({})), 2);
    // The mode can be asked about without being switched to.
    run(&mut s, "intent.mode.set", json!({"mode": "none"}));
    let asked = run(&mut s, "intent.detect", json!({"mode": "fdm"}));
    assert_eq!(asked["items"].as_array().map(Vec::len), Some(1), "{asked}");
}

#[test]
fn a_file_laid_on_print_faces_still_gets_its_floors() {
    // Sending to a slicer lays the bodies on their print faces; the intent is applied like a
    // file export's, and each floor turns with its body.
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    assert_eq!(written_objects(&mut s, dir.path(), "laid.3mf", json!({"lay_on_print_faces": true})), 2);
    assert_eq!(written_objects(&mut s, dir.path(), "laid-off.3mf", json!({"lay_on_print_faces": true, "apply_intent": false})), 1);
    run(&mut s, "intent.mode.set", json!({"mode": "none"}));
    assert_eq!(written_objects(&mut s, dir.path(), "laid-none.3mf", json!({"lay_on_print_faces": true})), 1);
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
    // The export adds a floor from the picked circle's plane (z = 6, the bed at 0: 6.0 to 6.2) and says so.
    let path = dir.path().join("picked.3mf");
    let out = run(&mut s, "file.export_3mf", json!({"path": path.to_string_lossy()}));
    let objs = objects(&path);
    assert_eq!(objs.len(), 2, "{out}");
    let disc = objs.iter().find(|zs| zs.iter().all(|z| *z >= 6. - 1e-6 && *z <= 6.2 + 1e-6)).expect("the floor");
    assert!(disc.iter().any(|z| near(*z, 6.2)), "{disc:?}");
    let state = s.world_state().expect("state");
    let mut copy = s.doc.painted(&state);
    let made = crate::intent::apply_on_copy(&s.doc, &mut copy, &[], solidcraft_io::Format::ThreeMf, None).expect("a copy");
    assert!(made.warnings.iter().any(|w| w.contains("picked")), "{:?}", made.warnings);
    // It survives a save and keeps its eye; a saved on whose circle is gone is listed, not drawn.
    assert_eq!(run(&mut s, "intent.list", json!({}))["items"][0]["variant"], "picked");
    // Auto forgets it as it does any choice (its style value too).
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [18.0, 15.0, 6.0], "state": "auto", "value": {"mode": "fdm"}}));
    assert!(s.doc.manufacturing_intent.items.is_empty());
    // With the mode none the refusal says why.
    run(&mut s, "intent.mode.set", json!({"mode": "none"}));
    let e = s.execute("intent.set", &json!({"body": "Plate", "point": [19.0, 15.0, 4.0]})).unwrap_err().to_string();
    assert!(e.contains("mode is none"), "{e}");
}

#[test]
fn an_items_eye_hides_it_from_the_view_not_from_the_export() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    floor_style(&mut s, [19.0, 15.0, 4.0]);
    let drawn = |s: &mut Session| {
        let world = s.world_state().expect("state");
        crate::intent::overlays(&s.doc, &world, s.doc.fabrication_mode()).expect("overlays")
    };
    let seen = drawn(&mut s);
    assert_eq!((seen.found, seen.active, seen.items.len()), (1, 1, 1));
    let r = run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "visible": false}));
    assert_eq!(r["item"]["visible"], false);
    assert_eq!(r["item"]["state"], "auto", "the eye is not the state");
    assert_eq!(s.doc.manufacturing_intent.items.len(), 1, "a hidden item is saved");
    let hidden = drawn(&mut s);
    assert_eq!((hidden.found, hidden.active, hidden.items.len()), (1, 1, 0));
    assert_eq!(written_objects(&mut s, dir.path(), "hidden.3mf", json!({})), 2, "hidden, still applied");
    // Off is a different thing: drawn dim, not applied.
    run(&mut s, "intent.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "visible": true, "state": "off"}));
    let off = drawn(&mut s);
    assert_eq!((off.active, off.items.len(), off.items.first().map(|i| i.active)), (0, 1, Some(false)));
    // No mode, nothing drawn.
    run(&mut s, "intent.mode.set", json!({"mode": "none"}));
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
    run(&mut s, "intent.mode.set", json!({"mode": "fdm"}));
    assert_eq!(detect(&mut s).len(), 1, "the floor is there for the view");
    let world = s.world_state().expect("state");
    let shown = crate::intent::overlays(&s.doc, &world, s.doc.fabrication_mode()).expect("overlays");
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
    let added = crate::intent::apply_on_copy(&s.doc, &mut copy, &[], solidcraft_io::Format::ThreeMf, None).expect("a copy to add to");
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
        let path = dir.path().join("grid.3mf");
        run(&mut s, "file.export_3mf", json!({"path": path.to_string_lossy()}));
        let objs = objects(&path);
        let disc = objs.iter().find(|zs| zs.iter().all(|z| *z >= depth - 1e-6 && *z <= top + 1e-6)).expect("the floor");
        let (lo, hi) = disc.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
        assert!(near(lo, depth) && near(hi, top), "{depth}: {lo} to {hi}");
    }
}

/// The criss-cross bridge: two layers over the counterbore, no drilling. The first is the
/// counterbore's outline (radius 5.5) less a slot as wide as the hole (radius 3), the second the
/// outline less a square the hole's diameter on a side; the step is on the grid (z = 4), so each
/// is 0.2 mm thick.
#[test]
fn a_criss_cross_bridge_has_the_slot_and_the_square_openings() {
    let (big, small, layer) = (5.5_f64, 3.0_f64, 0.2);
    let disc = std::f64::consts::PI * big * big;
    let slot = 2.0 * (small * (big * big - small * small).sqrt() + big * big * (small / big).asin());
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
