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

/// `browser.toggle_notes`: every component's notes at once, a sub-assembly's too, by the Notes
/// folder keys the Annotations folder's menu uses, one undo step each way. A note's own eye and the
/// other annotation filters stay as they are.
#[test]
fn toggle_notes_hides_and_shows_every_components_notes() {
    let mut s = crate::session();
    let sub = run(&mut s, "component.create", json!({"name": "Sub"}))["component"].as_u64().unwrap();
    let part = run(&mut s, "component.create", json!({"name": "Part", "parent": sub}))["component"].as_u64().unwrap();
    for component in [0, sub, part] {
        run(&mut s, "note.add", json!({"text": "Shown", "component": component}));
    }
    let own = run(&mut s, "note.add", json!({"text": "Off", "component": part, "hidden": true}))["note"].as_u64().unwrap();
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/dimensions"], "visible": false}));
    let keys: Vec<String> = [0, sub, part].iter().map(|c| format!("c{c}/annotations/notes")).collect();
    let steps = s.undo.len();

    assert_eq!(run(&mut s, "browser.toggle_notes", json!({})), json!({"visible": false, "changed": 3}));
    assert!(keys.iter().all(|k| s.folder_hidden(k)));
    assert_eq!(s.undo.len(), steps + 1, "one undo step for all");

    let shown = run(&mut s, "browser.toggle_notes", json!({}));
    assert_eq!(shown, json!({"visible": true, "changed": 3, "still_hidden": [{"note": own, "hidden": true}]}));
    assert!(keys.iter().all(|k| !s.folder_hidden(k)));
    assert!(s.folder_hidden("c0/annotations/dimensions"), "the dimensions stay hidden");
    assert_eq!(s.doc.notes.iter().filter(|n| n.hidden).count(), 1, "each note keeps its own eye");
    assert_eq!(s.undo.len(), steps + 2);
    run(&mut s, "edit.undo", json!({}));
    assert!(keys.iter().all(|k| s.folder_hidden(k)), "Undo hides them again");
    run(&mut s, "edit.redo", json!({}));
    assert!(keys.iter().all(|k| !s.folder_hidden(k)), "Redo shows them");
}

/// The view draws the notes of a component whose placement is hidden, so they count as shown: the
/// first press hides them, never a show that changes nothing.
#[test]
fn toggle_notes_hides_the_notes_of_a_hidden_component() {
    let mut s = crate::session();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    run(&mut s, "note.add", json!({"text": "Plate", "component": plate}));
    let placement = s.doc.occurrences[0].id;
    run(&mut s, "browser.visibility", json!({"paths": [[placement]], "visible": false}));
    assert!(!s.occurrence_visible(&[placement]));
    assert_eq!(run(&mut s, "browser.toggle_notes", json!({})), json!({"visible": false, "changed": 1}));
    assert_eq!(run(&mut s, "browser.toggle_notes", json!({})), json!({"visible": true, "changed": 1}));
    assert!(!s.occurrence_visible(&[placement]), "the component stays hidden");
}

/// One Notes folder still shown means notes show, so they are all hidden; `visible` asks for a
/// state, and asking for the one in place leaves no undo step.
#[test]
fn toggle_notes_hides_the_rest_and_takes_a_state() {
    let mut s = crate::session();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    run(&mut s, "note.add", json!({"text": "Root"}));
    run(&mut s, "note.add", json!({"text": "Plate", "component": plate}));
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/notes"], "visible": false}));
    assert_eq!(run(&mut s, "browser.toggle_notes", json!({})), json!({"visible": false, "changed": 1}));
    let steps = s.undo.len();
    assert_eq!(run(&mut s, "browser.toggle_notes", json!({"visible": false})), json!({"visible": false, "changed": 0}));
    assert_eq!(s.undo.len(), steps);
    assert_eq!(run(&mut s, "browser.toggle_notes", json!({"visible": true})), json!({"visible": true, "changed": 2}));
    assert!(s.execute("browser.toggle_notes", &json!({"visible": 1})).is_err());
}

/// What a show leaves out of the view is said: a hidden Annotations folder and a hidden annotation
/// plane keep their notes hidden, and the command changes neither.
#[test]
fn toggle_notes_says_what_a_hidden_folder_or_plane_keeps_out() {
    let mut s = crate::session();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    let plane = run(&mut s, "annotation.plane.add", json!({"component": plate, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let root = run(&mut s, "note.add", json!({"text": "Root"}))["note"].as_u64().unwrap();
    let on_plane = run(&mut s, "note.add", json!({"text": "On the plane", "plane": plane}))["note"].as_u64().unwrap();
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations"], "visible": false}));
    run(&mut s, "annotation.plane.edit", json!({"plane": plane, "set": {"hidden": true}}));
    let steps = s.undo.len();
    let done = run(&mut s, "browser.toggle_notes", json!({}));
    let kept = json!([{"note": root, "folder": "c0/annotations"}, {"note": on_plane, "plane": plane}]);
    assert_eq!(done, json!({"visible": true, "changed": 0, "still_hidden": kept}));
    assert!(s.folder_hidden("c0/annotations"));
    assert_eq!(s.undo.len(), steps, "nothing changed, so no undo step");
}

#[test]
fn toggle_notes_with_no_note_changes_nothing() {
    let mut s = crate::session();
    let enabled = |s: &Session| crate::find_command("browser.toggle_notes").unwrap().info(s).enabled;
    assert!(!enabled(&s));
    let refused = s.execute("browser.toggle_notes", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("the design has no notes"), "{refused}");
    assert!(s.undo.is_empty() && s.visibility.hidden_folders.is_empty());
    run(&mut s, "note.add", json!({"text": "x"}));
    assert!(enabled(&s));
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
