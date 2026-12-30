//! A design open for viewing (#36919): what is loaded, by the kernel's own counters, and that
//! nothing it answers differs from the design opened in full.
#![allow(clippy::unwrap_used)]

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// Two subassemblies: Left holds a 40 x 30 x 10 housing and a 20 x 10 x 5 bracket, Right a
/// 50 x 20 x 2 lid and the same bracket a quarter turn about Z.
fn assembly() -> Session {
    let mut s = Session::default();
    let part = |s: &mut Session, name: &str, parent: &str, size: [f64; 3]| {
        run(s, "component.create", json!({"name": name, "parent": parent, "grounded": false}));
        let [length, width, height] = size;
        run(s, "solid.box", json!({"length": length, "width": width, "height": height, "body_name": format!("{name} body"), "name": name}));
        run(s, "component.activate", json!({"component": 0}));
    };
    for name in ["Left", "Right"] {
        run(&mut s, "component.create", json!({"name": name, "activate": false, "grounded": false}));
    }
    part(&mut s, "Housing", "Left", [40.0, 30.0, 10.0]);
    part(&mut s, "Bracket", "Left", [20.0, 10.0, 5.0]);
    part(&mut s, "Lid", "Right", [50.0, 20.0, 2.0]);
    let copy = run(&mut s, "occurrence.copy", json!({"component": "Bracket", "parent": "Right"}))["occurrence"].clone();
    run(&mut s, "occurrence.move", json!({"occurrence": copy, "translate": [100, 0, 0], "angle": 90, "axis": [0, 0, 1], "capture": true}));
    s
}

/// `s` saved in a folder of its own.
fn saved(s: &mut Session, params: Value) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assembly.sc").to_string_lossy().into_owned();
    let mut p = json!({"path": path});
    for (key, value) in params.as_object().unwrap() {
        p[key] = value.clone();
    }
    run(s, "file.save_as", p);
    (dir, path)
}

fn opened(path: &str, for_viewing: bool) -> (Session, Value) {
    let mut s = Session::default();
    let reply = run(&mut s, "doc.open", json!({"path": path, "for_viewing": for_viewing}));
    (s, reply)
}

/// Which components' own bodies are loaded, by name.
fn loaded(s: &mut Session) -> Vec<String> {
    let reply = run(s, "document.geometry", json!({"components": true}));
    let of = reply["components"].as_array().unwrap();
    of.iter().filter(|c| c["loaded"] == c["bodies"]).map(|c| c["name"].as_str().unwrap().to_owned()).collect()
}

/// Every placed body's volume and box, as measured.
fn measured(s: &mut Session) -> Value {
    run(s, "inspect.measure", json!({}))["bodies"].take()
}

fn volumes(s: &mut Session, component: &str) -> Vec<f64> {
    let bodies = measured(s);
    let of = bodies.as_array().unwrap().iter().filter(|b| b["name"].as_str().unwrap().contains(component));
    of.map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
}

#[test]
fn a_design_opens_for_viewing_with_no_exact_geometry_loaded() {
    let (_dir, path) = saved(&mut assembly(), json!({}));
    let (mut s, reply) = opened(&path, true);
    assert!(reply.get("warnings").is_none(), "{reply}");
    let counts = run(&mut s, "document.geometry", json!({}));
    assert_eq!((&counts["viewing"], &counts["bodies"], &counts["shapes"], &counts["shapes_loaded"]), (&json!(true), &json!(3), &json!(3), &json!(0)));
    // The display is made without loading: 12 triangles a box, for each of the four placed ones.
    let world = solidcraft_doc::world_state(&s.doc, &s.model.state()).unwrap();
    assert_eq!(world.bodies.iter().map(|b| b.mesh().triangles.len()).sum::<usize>(), 4 * 12);
    assert_eq!(loaded(&mut s), Vec::<String>::new());

    let (mut full, _) = opened(&path, false);
    assert_eq!(run(&mut full, "document.geometry", json!({}))["viewing"], json!(false));
    assert_eq!(measured(&mut s), measured(&mut full));
}

/// The issue's first check: changing the repeated part loads neither unrelated part, and both
/// placements show the change.
#[test]
fn editing_a_repeated_part_leaves_unrelated_parts_stored_and_changes_every_placement() {
    let (_dir, path) = saved(&mut assembly(), json!({}));
    let (mut s, _) = opened(&path, true);
    let loads = run(&mut s, "document.load_geometry", json!({"components": ["Bracket"]}));
    assert_eq!((&loads["newly_loaded"], &loads["loaded"], &loads["dependencies"]), (&json!(1), &json!(["Bracket body"]), &json!([])));
    assert_eq!(loaded(&mut s), ["Bracket"]);
    run(&mut s, "timeline.edit", json!({"feature": "Bracket", "set": {"length": 30}}));
    assert_eq!(loaded(&mut s), ["Bracket"]);
    // 30 x 10 x 5, twice; the others as they were.
    for (component, expected) in [("Bracket", vec![1500.0; 2]), ("Housing", vec![12000.0]), ("Lid", vec![2000.0])] {
        let found = volumes(&mut s, component);
        assert_eq!(found.len(), expected.len(), "{component}");
        assert!(found.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-6), "{component}: {found:?}");
    }
}

#[test]
fn faces_edges_and_measurements_are_those_of_the_design_opened_in_full() {
    let (_dir, path) = saved(&mut assembly(), json!({}));
    let (mut s, _) = opened(&path, true);
    let (mut full, _) = opened(&path, false);
    for (command, p) in [("model.faces", json!({"body": "Bracket body"})), ("model.edges", json!({"body": "Bracket body"}))] {
        assert_eq!(run(&mut s, command, p.clone()), run(&mut full, command, p), "{command}");
        assert_eq!(loaded(&mut s), ["Bracket"], "{command}");
    }
}

#[test]
fn going_back_to_viewing_keeps_unsaved_changes_and_undo() {
    let (_dir, path) = saved(&mut assembly(), json!({}));
    let (mut s, _) = opened(&path, true);
    run(&mut s, "timeline.edit", json!({"feature": "Bracket", "set": {"length": 30}}));
    let before = s.doc.clone();
    let released = run(&mut s, "document.release_geometry", json!({}));
    assert_eq!((&released["recomputed"], &released["shapes_loaded"], &released["viewing"]), (&json!(0), &json!(0), &json!(true)));
    assert_eq!(*s.doc, *before);
    assert!(s.is_dirty());
    assert_eq!(volumes(&mut s, "Bracket").iter().sum::<f64>().round(), 3000.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(volumes(&mut s, "Bracket").iter().sum::<f64>().round(), 2000.0);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(volumes(&mut s, "Bracket").iter().sum::<f64>().round(), 3000.0);
}

/// A body another part's feature reads is loaded with it, and named.
#[test]
fn loading_a_part_names_what_its_features_read() {
    let mut s = assembly();
    run(&mut s, "solid.combine", json!({"target": "Housing body", "tools": ["Lid body"], "operation": "cut", "keep_tools": true}));
    let (_dir, path) = saved(&mut s, json!({}));
    let (mut s, _) = opened(&path, true);
    let loads = run(&mut s, "document.load_geometry", json!({"components": ["Housing"]}));
    assert_eq!((&loads["loaded"], &loads["dependencies"]), (&json!(["Housing body"]), &json!(["Lid body"])));
    assert_eq!(loaded(&mut s), ["Housing", "Lid"]);
    // A subassembly takes what is placed in it along; everything leaves nothing stored.
    let loads = run(&mut s, "document.load_geometry", json!({"components": ["Right"]}));
    assert_eq!(loads["loaded"], json!(["Bracket body", "Lid body"]));
    assert_eq!(run(&mut s, "document.load_geometry", json!({"all": true}))["viewing"], json!(false));
}

#[test]
fn a_file_without_a_model_opens_in_full_and_says_so() {
    let (_dir, path) = saved(&mut assembly(), json!({"cache": false}));
    let mut s = Session::default();
    let reply = run(&mut s, "doc.open", json!({"path": path, "for_viewing": true, "reuse_import": false}));
    assert!(reply["warnings"].to_string().contains("Opened in full"), "{reply}");
    assert_eq!(run(&mut s, "document.geometry", json!({}))["viewing"], json!(false));
    // Going to viewing works all the same, from the model just evaluated.
    assert_eq!(run(&mut s, "document.release_geometry", json!({}))["shapes_loaded"], json!(0));
}

#[test]
fn a_design_open_for_viewing_saves_the_same_model() {
    let (dir, path) = saved(&mut assembly(), json!({}));
    let (mut s, _) = opened(&path, true);
    let copy = dir.path().join("copy.sc").to_string_lossy().into_owned();
    run(&mut s, "file.save_as", json!({"path": copy}));
    assert_eq!(loaded(&mut s), Vec::<String>::new());
    let (mut again, reply) = opened(&copy, false);
    assert!(reply.get("warnings").is_none(), "{reply}");
    assert_eq!(again.model.recomputed, 0);
    assert_eq!(measured(&mut again), measured(&mut opened(&path, false).0));
}

#[test]
fn load_geometry_refuses_what_it_cannot_find() {
    let mut s = assembly();
    for p in [json!({}), json!({"all": true, "bodies": ["Lid body"]}), json!({"bodies": ["Nothing"]}), json!({"components": ["Nothing"]})] {
        assert!(s.execute("document.load_geometry", &p).is_err(), "{p}");
    }
}
