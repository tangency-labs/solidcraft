//! Tests for the print bridges (#21070): the search on exact geometry, the user's choices, the
//! settings, and the floors an STL or 3MF export adds. The expected values are derived by hand
//! from each fixture's geometry.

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
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    let at = if from_below { json!({"position": [15, 15, 0], "direction": [0, 0, 1]}) } else { json!({"position": [15, 15, 10]}) };
    let mut hole = json!({"diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4});
    for (k, v) in at.as_object().cloned().unwrap_or_default() {
        hole[k] = v;
    }
    run(&mut s, "solid.hole", hole);
    s
}

fn detect(s: &mut Session) -> Vec<Value> {
    run(s, "intent.print_bridges.detect", json!({}))["bridges"].as_array().cloned().unwrap_or_default()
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
    assert_eq!(b["kind"], "step");
    assert_eq!(b["state"], "auto");
    assert!(b["detected"] == true && b["active"] == true, "{b}");
    // The disc is the narrow hole's circle (diameter 6) at the step plane z = 4 over the axis.
    assert!(near(b["radius_mm"].as_f64().unwrap_or(0.), 3.), "{b}");
    let at = b["at"].as_array().expect("at");
    assert!(near(at[0].as_f64().unwrap_or(0.), 15.) && near(at[1].as_f64().unwrap_or(0.), 15.) && near(at[2].as_f64().unwrap_or(0.), 4.), "{b}");
    // Printing the other way up turns the same part's step into one that faces up: nothing to bridge.
    run(&mut down, "intent.print_settings.set", json!({"direction": [0, 0, -1]}));
    assert!(detect(&mut down).iter().all(|b| b["kind"] != "step"), "{:?}", detect(&mut down));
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
        let r = run(&mut s, "intent.print_bridges.set", pick.clone());
        seen.push((r["bridge"]["state"].as_str().unwrap_or("").to_string(), r["bridge"]["active"].as_bool().unwrap_or(false)));
    }
    assert_eq!(seen, [("off".to_string(), false), ("on".to_string(), true), ("auto".to_string(), true)]);
    // Off is saved with the design; auto is not.
    run(&mut s, "intent.print_bridges.set", json!({"body": "Plate", "point": [15.0, 18.0, 4.0], "state": "off"}));
    assert_eq!(s.doc.print_intent.bridges.len(), 1);
    assert!(!detect(&mut s)[0]["active"].as_bool().unwrap_or(true));
    run(&mut s, "intent.print_bridges.set", json!({"body": "Plate", "point": [15.0, 18.0, 4.0], "state": "auto"}));
    assert!(s.doc.print_intent.bridges.is_empty());
    assert_eq!(s.model.state().bodies.len(), body_before);
    let after = serde_json::to_string(&s.model.state().bodies.iter().map(|b| b.body.face_count()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(before, after, "the bodies are the same");
    // A pick that is no hole's is refused and changes nothing.
    let e = s.execute("intent.print_bridges.set", &json!({"body": "Plate", "point": [1.0, 1.0, 10.0]})).unwrap_err().to_string();
    assert!(e.contains("no print bridge"), "{e}");
    // The choice undoes.
    let n = s.undo.len();
    run(&mut s, "intent.print_bridges.set", json!({"body": "Plate", "point": [15.0, 18.0, 4.0], "state": "off"}));
    assert_eq!(s.undo.len(), n + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.print_intent.bridges.is_empty());
}

#[test]
fn an_auto_hole_stops_being_found_after_an_edit_and_a_saved_choice_says_so() {
    let mut s = plate(true);
    run(&mut s, "intent.print_bridges.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "off"}));
    assert_eq!(detect(&mut s).len(), 1);
    // Fill the counterbore (a 10 x 10 x 4 block joined over it): the step is gone, and the hole
    // above it is now a blind hole from the top with a floor that faces up.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "corner": [10, 10, 0], "operation": "join"}));
    assert!(detect(&mut s).is_empty(), "{:?}", detect(&mut s));
    let listed = run(&mut s, "intent.print_bridges.list", json!({}));
    let all = listed["bridges"].as_array().cloned().unwrap_or_default();
    assert_eq!(all.len(), 1, "{listed}");
    assert!(all[0]["detected"] == false && all[0]["active"] == false && all[0]["state"] == "off", "{listed}");
    assert_eq!(listed["active"], 0);
}

#[test]
fn a_horizontal_hole_roof_is_found_and_its_strip_fits_the_layer() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    // A 10 mm hole through the block along Y at height 10.
    run(&mut s, "solid.hole", json!({"position": [15, 0, 10], "direction": [0, 1, 0], "diameter": 10}));
    let found = detect(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["kind"], "roof");
    assert!(near(found[0]["radius_mm"].as_f64().unwrap_or(0.), 5.));
    // The strip sits where the wall has turned 45 degrees from the vertical: 5 sin 45 above the axis.
    let z = found[0]["at"][2].as_f64().unwrap_or(0.);
    assert!((z - (10. + 5. * std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-6, "{z}");
    // Printing along Y makes the hole vertical: no roof.
    run(&mut s, "intent.print_settings.set", json!({"direction": [0, 1, 0]}));
    assert!(detect(&mut s).is_empty());
}

#[test]
fn the_settings_are_saved_checked_and_undoable() {
    let mut s = Session::default();
    assert!(s.doc.print_intent.is_default());
    let r = run(&mut s, "intent.print_settings.set", json!({"layer_height": 0.3}));
    assert!(near(r["layer_height"].as_f64().unwrap_or(0.), 0.3) && r["direction"] == json!([0.0, 0.0, 1.0]), "{r}");
    for bad in [
        json!({"layer_height": 0}),
        json!({"layer_height": 50}),
        json!({"direction": [0, 0, 0]}),
        json!({"direction": "up"}),
        json!({"layer_height": "x"}),
    ] {
        assert!(s.execute("intent.print_settings.set", &bad).is_err(), "{bad}");
    }
    assert!(near(s.doc.print_intent.layer_height, 0.3));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.print_intent.is_default());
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
    run(&mut s, "intent.print_settings.set", json!({"layer_height": 0.25}));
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
    run(&mut s, "file.export_3mf", json!({"path": without.to_string_lossy(), "print_bridges": false}));
    assert_eq!(objects(&without).len(), 1);
    run(&mut s, "intent.print_bridges.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "off"}));
    let off = dir.path().join("off.3mf");
    run(&mut s, "file.export_3mf", json!({"path": off.to_string_lossy()}));
    assert_eq!(objects(&off).len(), 1);
    // Switched on again: the disc is back, and asking for it where no bridge applies adds nothing.
    run(&mut s, "intent.print_bridges.set", json!({"body": "Plate", "point": [19.0, 15.0, 4.0], "state": "on"}));
    let on = dir.path().join("on.3mf");
    run(&mut s, "file.export_3mf", json!({"path": on.to_string_lossy(), "print_bridges": true}));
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
    let e = s.execute("file.export", &json!({"path": dir.path().join("a.step").to_string_lossy(), "print_bridges": true})).unwrap_err().to_string();
    assert!(e.contains("print_bridges"), "{e}");
}

#[test]
fn an_stl_export_adds_the_disc_too() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut s = plate(true);
    let facets = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().matches("facet normal").count();
    let with = dir.path().join("with.stl");
    run(&mut s, "file.export_stl", json!({"path": with.to_string_lossy(), "ascii": true}));
    let without = dir.path().join("without.stl");
    run(&mut s, "file.export_stl", json!({"path": without.to_string_lossy(), "ascii": true, "print_bridges": false}));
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
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    // A 2 mm hole (radius 1): its strip has 1 - sin 45 = 0.29 mm of room, less than a 0.5 mm layer.
    run(&mut s, "solid.hole", json!({"position": [15, 0, 10], "direction": [0, 1, 0], "diameter": 2}));
    run(&mut s, "intent.print_settings.set", json!({"layer_height": 0.5}));
    let state = s.world_state().expect("state");
    let mut copy = s.doc.painted(&state);
    let added = super::with_bridges(&s, &mut copy, &[], None).expect("a copy to add to");
    assert!(added.names.is_empty(), "{:?}", added.names);
    assert!(added.warnings.iter().any(|w| w.contains("does not fit")), "{:?}", added.warnings);
}
