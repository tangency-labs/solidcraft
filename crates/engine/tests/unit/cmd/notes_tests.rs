//! Note commands (#1631): add, edit, delete, list, undo, and persistence.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

#[test]
fn add_update_delete_and_list_round_trip() {
    let mut s = crate::session();
    let added = run(&mut s, "note.add", json!({"anchor": [10.0, 20.0, 30.0], "text": "Check clearance here."}));
    let id = added["note"].as_u64().unwrap();
    assert!(id > 0);

    let listed = run(&mut s, "note.list", json!({}));
    let notes = listed["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["id"], json!(id));
    assert_eq!(notes[0]["text"], "Check clearance here.");
    assert_eq!(notes[0]["anchor"], json!([10.0, 20.0, 30.0]));
    assert_eq!(notes[0]["hidden"], json!(false));

    run(&mut s, "note.update", json!({"note": id, "text": "Adjust this diameter after the test print.", "hidden": true}));
    let listed = run(&mut s, "note.list", json!({}));
    assert_eq!(listed["notes"][0]["text"], "Adjust this diameter after the test print.");
    assert_eq!(listed["notes"][0]["hidden"], json!(true));

    run(&mut s, "note.update", json!({"note": id, "anchor": [1.0, 2.0, 3.0]}));
    assert_eq!(run(&mut s, "note.list", json!({}))["notes"][0]["anchor"], json!([1.0, 2.0, 3.0]));

    assert_eq!(run(&mut s, "note.delete", json!({"note": id})), json!({"deleted": id}));
    assert!(run(&mut s, "note.list", json!({}))["notes"].as_array().unwrap().is_empty());
}

#[test]
fn notes_survive_a_save_and_reopen() {
    let mut s = crate::session();
    run(&mut s, "note.add", json!({"anchor": [0.0, 0.0, 5.0], "text": "Extra thickness added for strength."}));
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let reopened = crate::session_new(serde_json::from_str(&saved).unwrap());
    assert_eq!(reopened.doc.notes.len(), 1);
    assert_eq!(reopened.doc.notes[0].text, "Extra thickness added for strength.");
}

#[test]
fn undo_undoes_note_changes() {
    let mut s = crate::session();
    run(&mut s, "note.add", json!({"anchor": [0.0, 0.0, 0.0], "text": "first"}));
    run(&mut s, "note.add", json!({"anchor": [1.0, 0.0, 0.0], "text": "second"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.notes.len(), 1);
    assert_eq!(s.doc.notes[0].text, "first");
    let id = s.doc.notes[0].id;
    run(&mut s, "note.update", json!({"note": id, "text": "renamed"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.notes[0].text, "first");
}

#[test]
fn ids_are_never_reused() {
    let mut s = crate::session();
    let a = run(&mut s, "note.add", json!({"anchor": [0.0, 0.0, 0.0], "text": "a"}))["note"].as_u64().unwrap();
    run(&mut s, "note.delete", json!({"note": a}));
    let b = run(&mut s, "note.add", json!({"anchor": [0.0, 0.0, 0.0], "text": "b"}))["note"].as_u64().unwrap();
    assert_ne!(a, b);
}

/// A note can be added without naming an anchor: it lands where the selection points, and at
/// the origin when nothing is selected (#16015).
#[test]
fn note_add_without_an_anchor_lands_the_note_where_the_selection_points() {
    // Nothing selected: the note lands at the origin.
    let mut s = crate::session();
    let added = run(&mut s, "note.add", json!({"text": "Check clearance here."}));
    let id = added["note"].as_u64().unwrap();
    let listed = run(&mut s, "note.list", json!({}));
    assert_eq!(listed["notes"][0]["id"], json!(id));
    assert_eq!(listed["notes"][0]["anchor"], json!([0.0, 0.0, 0.0]));

    // A picked face: the note lands at the point the face was picked at.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"}));
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "Box", "point": [5.0, 10.0, 30.0]}]}));
    run(&mut s, "note.add", json!({"text": "On the top face."}));
    let listed = run(&mut s, "note.list", json!({}));
    assert_eq!(listed["notes"][0]["anchor"], json!([5.0, 10.0, 30.0]));
}

#[test]
fn bad_calls_are_refused() {
    let mut s = crate::session();
    // Empty or missing text.
    assert!(s.execute("note.add", &json!({"anchor": [0.0, 0.0, 0.0], "text": "   "})).is_err());
    assert!(s.execute("note.add", &json!({"anchor": [0.0, 0.0, 0.0]})).is_err());
    // A non-finite anchor.
    assert!(s.execute("note.add", &json!({"anchor": [f64::NAN, 0.0, 0.0], "text": "x"})).is_err());
    // Unknown note id.
    assert!(s.execute("note.update", &json!({"note": 999, "text": "x"})).is_err());
    assert!(s.execute("note.delete", &json!({"note": 999})).is_err());
    // An update that changes nothing.
    run(&mut s, "note.add", json!({"anchor": [0.0, 0.0, 0.0], "text": "x"}));
    let id = s.doc.notes[0].id;
    assert!(s.execute("note.update", &json!({"note": id})).is_err());
    assert_eq!(s.doc.notes[0].text, "x");
}

/// RFC 0025 §4.1: a note on an annotation plane is the plane's component's, and goes with the plane.
#[test]
fn a_note_on_an_annotation_plane_is_its_components_and_goes_with_the_plane() {
    let mut s = crate::session();
    let component = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    let plane = run(&mut s, "annotation.plane.add", json!({"component": component, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "note.add", json!({"anchor": [1.0, 2.0, 3.0], "text": "Deburr", "plane": plane}));
    let listed = run(&mut s, "note.list", json!({}));
    assert_eq!((&listed["notes"][0]["component"], &listed["notes"][0]["plane"]), (&json!(component), &json!(plane)));
    assert!(s.execute("note.add", &json!({"text": "Other", "plane": plane, "component": 0})).is_err(), "the plane's component, or none");
    assert!(s.execute("note.add", &json!({"text": "Other", "plane": 999999})).is_err(), "no such plane");
    assert!(s.execute("note.add", &json!({"text": "Other", "component": 999999})).is_err(), "no such component");
    let root = run(&mut s, "note.add", json!({"text": "Root"}))["note"].as_u64().unwrap();
    let listed = run(&mut s, "note.list", json!({}));
    assert_eq!(listed["notes"][1]["component"], json!(0), "a note on no plane is the root's, as before");
    assert!(listed["notes"][1].get("plane").is_none());
    run(&mut s, "annotation.plane.delete", json!({"plane": plane}));
    let ids: Vec<u64> = run(&mut s, "note.list", json!({}))["notes"].as_array().unwrap().iter().map(|n| n["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, [root], "the plane's note went with it");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "note.list", json!({}))["notes"].as_array().unwrap().len(), 2, "one step, which Undo brings back");
}

/// Deleting a component takes its annotation planes and the notes on the part or on those planes,
/// as it takes its images and decals; notes of the root and of other components stay.
#[test]
fn deleting_a_component_takes_its_notes_and_annotation_planes() {
    let mut s = crate::session();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    let other = run(&mut s, "component.create", json!({"name": "Other", "parent": 0}))["component"].as_u64().unwrap();
    let plane = run(&mut s, "annotation.plane.add", json!({"component": plate, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let kept_plane = run(&mut s, "annotation.plane.add", json!({"component": other, "on": {"view": "top"}}))["plane"].as_u64().unwrap();
    run(&mut s, "note.add", json!({"anchor": [1.0, 2.0, 3.0], "text": "On the plane", "plane": plane}));
    run(&mut s, "note.add", json!({"anchor": [1.0, 2.0, 3.0], "text": "On the plate", "component": plate}));
    let root = run(&mut s, "note.add", json!({"anchor": [1.0, 2.0, 3.0], "text": "Root"}))["note"].as_u64().unwrap();
    let elsewhere = run(&mut s, "note.add", json!({"anchor": [1.0, 2.0, 3.0], "text": "Elsewhere", "plane": kept_plane}))["note"].as_u64().unwrap();
    run(&mut s, "component.delete", json!({"component": plate}));
    let ids: Vec<u64> = run(&mut s, "note.list", json!({}))["notes"].as_array().unwrap().iter().map(|n| n["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, [root, elsewhere], "the plate's notes went with it");
    let planes: Vec<u64> =
        run(&mut s, "annotation.plane.list", json!({}))["planes"].as_array().unwrap().iter().map(|p| p["plane"].as_u64().unwrap()).collect();
    assert_eq!(planes, [kept_plane], "its annotation plane went with it, not left as a lost one");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "note.list", json!({}))["notes"].as_array().unwrap().len(), 4, "one step, which Undo brings back");
    assert_eq!(run(&mut s, "annotation.plane.list", json!({}))["planes"].as_array().unwrap().len(), 2);
}

/// #36559: a note is personal unless `requirement` is set, on adding or later; `note.list` lists
/// both kinds or one, each change is one undo step, and a design keeps the flag when saved.
#[test]
fn a_note_can_be_part_of_the_requirements() {
    let mut s = crate::session();
    let personal = run(&mut s, "note.add", json!({"anchor": [0.0, 0.0, 0.0], "text": "Ask about the finish"}))["note"].as_u64().unwrap();
    let required =
        run(&mut s, "note.add", json!({"anchor": [1.0, 0.0, 0.0], "text": "Ream after plating", "requirement": true}))["note"].as_u64().unwrap();
    let ids = |s: &mut Session, params: Value| -> Vec<u64> {
        run(s, "note.list", params)["notes"].as_array().unwrap().iter().map(|n| n["id"].as_u64().unwrap()).collect()
    };
    let listed = run(&mut s, "note.list", json!({}));
    assert_eq!((&listed["notes"][0]["requirement"], &listed["notes"][1]["requirement"]), (&json!(false), &json!(true)));
    assert_eq!(ids(&mut s, json!({})), [personal, required], "without the filter, every note");
    assert_eq!(ids(&mut s, json!({"requirement": true})), [required]);
    assert_eq!(ids(&mut s, json!({"requirement": false})), [personal]);

    // Changing the text leaves the flag; changing the flag leaves the text, and Undo takes it back.
    run(&mut s, "note.update", json!({"note": required, "text": "Ream after plating, both holes"}));
    assert_eq!(ids(&mut s, json!({"requirement": true})), [required]);
    run(&mut s, "note.update", json!({"note": personal, "requirement": true}));
    assert_eq!(ids(&mut s, json!({"requirement": true})), [personal, required]);
    assert_eq!(s.doc.notes[0].text, "Ask about the finish");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(ids(&mut s, json!({"requirement": true})), [required]);
    run(&mut s, "note.update", json!({"note": required, "requirement": false}));
    assert!(ids(&mut s, json!({"requirement": true})).is_empty(), "a personal note again");
    run(&mut s, "edit.undo", json!({}));

    let saved = serde_json::to_string(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_str(&saved).unwrap());
    assert_eq!(ids(&mut reopened, json!({"requirement": true})), [required]);

    // Only true or false: a caller that has its parameters checked is refused anything else.
    s.param_check = crate::schema::ParamCheck::Strict;
    for (id, params) in [
        ("note.add", json!({"text": "x", "requirement": "yes"})),
        ("note.update", json!({"note": required, "requirement": 1})),
        ("note.list", json!({"requirement": "all"})),
    ] {
        assert!(s.execute(id, &params).is_err(), "{id} {params}");
    }
    assert_eq!(s.doc.notes.len(), 2);
}

/// #40210: a note's color is set, changed and taken away, each one undo step, and saved.
#[test]
fn a_note_keeps_its_color() {
    let mut s = crate::session();
    let id = run(&mut s, "note.add", json!({"anchor": [0, 0, 0], "text": "Deburr", "color": "red"}))["note"].clone();
    run(&mut s, "note.add", json!({"anchor": [1, 0, 0], "text": "Plain"}));
    let color = |s: &mut crate::Session, i: usize| run(s, "note.list", json!({}))["notes"][i].get("color").cloned();
    assert_eq!((color(&mut s, 0), color(&mut s, 1)), (Some(json!("red")), None));
    run(&mut s, "note.update", json!({"note": id, "color": "green"}));
    run(&mut s, "note.update", json!({"note": id, "text": "Deburr all edges"}));
    assert_eq!(color(&mut s, 0), Some(json!("green")), "a new text keeps the color");
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_str(&saved).unwrap());
    assert_eq!(color(&mut reopened, 0), Some(json!("green")));
    run(&mut s, "note.update", json!({"note": id, "color": "default"}));
    assert_eq!(color(&mut s, 0), None);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(color(&mut s, 0), Some(json!("green")));
    assert!(s.execute("note.update", &json!({"note": id, "color": "teal"})).is_err());
    assert_eq!(color(&mut s, 0), Some(json!("green")));
}
