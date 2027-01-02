//! Note commands (#1631): add, edit, delete, list, undo, and persistence.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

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

/// A linked note can be part of the requirements: marking it leaves its link, moving it or letting its link go leaves
/// the mark, and a list of one kind has each note where it is now.
#[test]
fn a_linked_note_can_be_part_of_the_requirements() {
    let mut s = crate::session();
    let block = json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block", "operation": "new"});
    run(&mut s, "solid.box", block);
    run(&mut s, "note.add", json!({"anchor": [50, 0, 0], "text": "Ask about the finish"}));
    let linked = json!({"text": "Ream after plating", "link": {"body": "Block", "offset": [1, 2, 3]}, "requirement": true});
    let required = run(&mut s, "note.add", linked)["note"].as_u64().unwrap();
    let of_kind = |s: &mut Session, requirement: bool| -> Vec<Value> {
        run(s, "note.list", json!({"requirement": requirement}))["notes"].as_array().unwrap().clone()
    };
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [100, 0, 0]}));
    let listed = of_kind(&mut s, true);
    assert_eq!((listed.len(), &listed[0]["id"], &listed[0]["link"]["status"]), (1, &json!(required), &json!("ok")));
    assert_at(&listed[0], [101.0, 2.0, 3.0]);
    assert_at(&of_kind(&mut s, false)[0], [50.0, 0.0, 0.0]);

    run(&mut s, "note.update", json!({"note": required, "requirement": false}));
    assert_eq!(of_kind(&mut s, false)[1]["link"]["body"], "Block");
    run(&mut s, "note.update", json!({"note": required, "requirement": true}));
    run(&mut s, "note.update", json!({"note": required, "anchor": [105, 5, 5]}));
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_str(&saved).unwrap());
    reopened.refresh();
    for s in [&mut s, &mut reopened] {
        let listed = of_kind(s, true);
        assert_eq!((&listed[0]["link"]["body"], &listed[0]["link"]["status"]), (&json!("Block"), &json!("ok")));
        assert_at(&listed[0], [105.0, 5.0, 5.0]);
    }
    run(&mut s, "note.update", json!({"note": required, "link": false}));
    assert_eq!((of_kind(&mut s, true).len(), &of_kind(&mut s, true)[0]["link"]), (1, &Value::Null));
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

/// The notes as `note.list` reads them.
fn listed(s: &mut Session) -> Vec<Value> {
    run(s, "note.list", json!({}))["notes"].as_array().unwrap().clone()
}

fn assert_at(note: &Value, want: [f64; 3]) {
    let got: Vec<f64> = note["anchor"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{got:?} is not {want:?}: {note}");
}

/// A stem 20 mm high (parameter `height`) and 10 mm in radius on the XY plane; its feature's id.
fn stem(s: &mut Session) -> u64 {
    run(s, "parameters.add", json!({"name": "height", "expression": "20 mm"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(s, "solid.extrude", json!({"distance": "height", "name": "Stem"}))["feature"].as_u64().unwrap()
}

/// #34414: a note linked to the face, edge or corner its anchor lies on follows it through an edit.
/// Its saved anchor follows too, in the edit's own undo step, so once the geometry is gone the note
/// stays at its last good place, lost, and it is found again when the geometry comes back.
#[test]
fn a_linked_note_follows_its_geometry_and_stays_at_its_last_good_place_when_lost() {
    // 45° round the rim, clear of the circle's seam, where its edge has a vertex.
    const RIM: f64 = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    let mut s = crate::session();
    let stem = stem(&mut s);
    for (at, text) in [([3.0, 4.0, 20.0], "Top"), ([RIM, RIM, 20.0], "Rim"), ([RIM, RIM, 10.0], "Side"), ([50.0, 50.0, 50.0], "Air")] {
        run(&mut s, "note.add", json!({"anchor": at, "text": text, "link": true}));
    }
    run(&mut s, "note.add", json!({"anchor": [3.0, 4.0, 20.0], "text": "Point"}));
    let kinds: Vec<Value> = listed(&mut s).iter().map(|n| n["link"]["kind"].clone()).collect();
    assert_eq!(kinds, [json!("face"), json!("edge"), json!("face"), Value::Null, Value::Null], "a point on nothing, and one not linked, stay points");

    let steps = s.undo.len();
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "30 mm"}));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let notes = listed(&mut s);
    assert_at(&notes[0], [3.0, 4.0, 30.0]);
    assert_at(&notes[1], [RIM, RIM, 30.0]);
    assert_at(&notes[2], [RIM, RIM, 10.0]);
    assert_at(&notes[4], [3.0, 4.0, 20.0]);
    assert!(notes[..3].iter().all(|n| n["link"]["status"] == "ok"), "{notes:?}");

    run(&mut s, "timeline.suppress", json!({"feature": stem, "suppressed": true}));
    let notes = listed(&mut s);
    assert_eq!(notes[0]["link"]["status"], "lost");
    assert!(notes[0]["link"]["why"].as_str().is_some_and(|why| why.contains("suppressed")), "{}", notes[0]);
    assert_at(&notes[0], [3.0, 4.0, 30.0]);
    assert_at(&notes[1], [RIM, RIM, 30.0]);
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_str(&saved).unwrap());
    assert_at(&listed(&mut reopened)[0], [3.0, 4.0, 30.0]);

    run(&mut s, "timeline.suppress", json!({"feature": stem, "suppressed": false}));
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "12 mm"}));
    assert_at(&listed(&mut s)[0], [3.0, 4.0, 12.0]);
    run(&mut s, "edit.undo", json!({}));
    assert_at(&listed(&mut s)[0], [3.0, 4.0, 30.0]);
}

/// A moved anchor keeps a linked note linked, `link: false` lets the link go where the note is, and
/// `link: true` links it there.
#[test]
fn a_notes_link_is_changed_by_note_update() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    let id = run(&mut s, "note.add", json!({"anchor": [0, 0, 20], "text": "x", "link": true}))["note"].clone();
    assert_eq!(listed(&mut s)[0]["link"]["kind"], "corner");
    run(&mut s, "note.update", json!({"note": id, "anchor": [10, 10, 20]}));
    assert_eq!(listed(&mut s)[0]["link"]["kind"], "face");
    run(&mut s, "note.update", json!({"note": id, "text": "y"}));
    assert_eq!(listed(&mut s)[0]["link"]["kind"], "face", "other edits leave the link");
    run(&mut s, "note.update", json!({"note": id, "link": false}));
    assert!(listed(&mut s)[0].get("link").is_none());
    run(&mut s, "note.update", json!({"note": id, "anchor": [12, 10, 20]}));
    assert!(listed(&mut s)[0].get("link").is_none(), "a point stays a point");
    run(&mut s, "note.update", json!({"note": id, "link": true}));
    assert_eq!(listed(&mut s)[0]["link"]["kind"], "face");
    for link in [json!("Block"), json!({"body": "Nope"}), json!({"feature": 999}), json!({"face": 3}), json!({"body": "Block", "path": [77]})] {
        assert!(s.execute("note.update", &json!({"note": id, "link": link})).is_err(), "{link}");
    }
    let both = json!({"note": id, "anchor": [0, 0, 0], "link": {"body": "Block", "offset": [1, 2, 3]}});
    assert!(s.execute("note.update", &both).is_err(), "one place, not two");
    assert_eq!(listed(&mut s)[0]["link"]["kind"], "face", "a refusal changes nothing");
}

/// A note a little way off a face is not on it: it stays a point and is not moved onto the face.
#[test]
fn a_point_near_a_face_is_not_linked_to_it() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "note.add", json!({"anchor": [10, 10, 20.5], "text": "above", "link": true}));
    let notes = listed(&mut s);
    assert!(notes[0].get("link").is_none(), "{}", notes[0]);
    assert_at(&notes[0], [10.0, 10.0, 20.5]);
}

/// A renamed body keeps its notes, and a deleted one loses them, whatever is named so later.
#[test]
fn a_link_follows_a_renamed_body() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "note.add", json!({"anchor": [10, 10, 20], "text": "face", "link": true}));
    run(&mut s, "note.add", json!({"text": "body", "link": {"body": "Block", "offset": [1, 2, 3]}}));
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Base"}));
    let notes = listed(&mut s);
    assert!(notes.iter().all(|n| n["link"]["body"] == "Base" && n["link"]["status"] == "ok"), "{notes:?}");
    assert_at(&notes[1], [1.0, 2.0, 3.0]);
}

/// A note follows the construction plane it is linked to, at its offset along the plane's x, y and
/// normal, and any other feature until that feature is suppressed.
#[test]
fn a_note_follows_a_construction_plane_or_a_feature() {
    let mut s = crate::session();
    let stem = stem(&mut s);
    let plane = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "height"}))["feature"].as_u64().unwrap();
    run(&mut s, "note.add", json!({"text": "plane", "link": {"feature": plane, "offset": [5, 6, 2]}}));
    run(&mut s, "note.add", json!({"anchor": [1, 2, 3], "text": "feature", "link": {"feature": stem}}));
    let notes = listed(&mut s);
    assert_eq!((&notes[0]["link"]["kind"], &notes[1]["link"]["kind"]), (&json!("plane"), &json!("feature")));
    assert_at(&notes[0], [5.0, 6.0, 22.0]);
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "30 mm"}));
    assert_at(&listed(&mut s)[0], [5.0, 6.0, 32.0]);
    let id = notes[0]["id"].clone();
    run(&mut s, "note.update", json!({"note": id, "anchor": [0, 0, 30]}));
    let notes = listed(&mut s);
    assert_eq!(notes[0]["link"]["feature"], json!(plane), "a moved note stays on its plane");
    assert_at(&notes[1], [1.0, 2.0, 3.0]);
    run(&mut s, "timeline.suppress", json!({"feature": plane, "suppressed": true}));
    run(&mut s, "timeline.suppress", json!({"feature": stem, "suppressed": true}));
    let notes = listed(&mut s);
    assert!(notes.iter().all(|n| n["link"]["status"] == "lost"), "{notes:?}");
    assert_at(&notes[0], [0.0, 0.0, 30.0]);
}

/// A note on a part moves with the part, on the placement it was put on, and is lost with that
/// placement: it never moves to another one.
#[test]
fn a_note_follows_the_placement_of_a_part_it_is_on() {
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": part}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let mut far = solidcraft_doc::IDENTITY;
    far[3][0] = 100.0;
    let second = s.doc_mut().add_occurrence(part, 0, far).unwrap();
    s.refresh();
    let first = s.doc.occurrences.iter().find(|o| o.id != second).unwrap().id;
    run(&mut s, "note.add", json!({"anchor": [10, 10, 20], "text": "first", "link": true}));
    run(&mut s, "note.add", json!({"anchor": [110, 10, 20], "text": "second", "link": true}));
    run(&mut s, "note.add", json!({"text": "body", "link": {"body": "Block", "path": [second], "offset": [1, 2, 3]}}));
    let notes = listed(&mut s);
    assert_eq!((&notes[0]["link"]["path"], &notes[1]["link"]["path"]), (&json!([first]), &json!([second])));
    assert_at(&notes[2], [101.0, 2.0, 3.0]);

    s.doc_mut().occurrences.iter_mut().find(|o| o.id == second).unwrap().transform[3][1] = 500.0;
    s.refresh();
    let notes = listed(&mut s);
    assert_at(&notes[0], [10.0, 10.0, 20.0]);
    assert_at(&notes[1], [110.0, 510.0, 20.0]);
    assert_at(&notes[2], [101.0, 502.0, 3.0]);

    s.doc_mut().occurrences.retain(|o| o.id != first);
    s.refresh();
    let notes = listed(&mut s);
    assert_eq!((&notes[0]["link"]["status"], &notes[1]["link"]["status"]), (&json!("lost"), &json!("ok")));
    assert_at(&notes[0], [10.0, 10.0, 20.0]);
}

/// A split face keeps its note on the nearest piece and says it was split; an edge cut in two, the
/// same.
#[test]
fn a_note_on_a_split_edge_takes_the_nearest_piece_and_says_so() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "note.add", json!({"anchor": [21, 0, 20], "text": "edge", "link": true}));
    run(&mut s, "note.add", json!({"anchor": [20, 10, 20], "text": "face", "link": true}));
    assert_eq!(listed(&mut s)[0]["link"]["kind"], "edge");
    // A slot through the top, 18 to 26 along the block: its nearer side is at 18.
    let slot = json!({"length": 8, "width": 40, "height": 10, "corner": [18, -5, 15], "operation": "cut"});
    run(&mut s, "solid.box", slot);
    let notes = listed(&mut s);
    assert_eq!(notes[0]["link"]["status"], "ambiguous", "{}", notes[0]);
    assert!(notes[0]["link"]["why"].as_str().is_some_and(|why| why.contains("split")), "{}", notes[0]);
    assert_at(&notes[0], [18.0, 0.0, 20.0]);
    assert_eq!(notes[1]["link"]["status"], "ok", "both pieces are still the one flat face: {}", notes[1]);
    assert_at(&notes[1], [18.0, 10.0, 20.0]);
}

/// A block of 40 × 30 × 20 mm with a note on its top face, on an edge, on a corner and on the body
/// itself, in that order; and where each is.
fn noted_block(s: &mut Session) -> [[f64; 3]; 4] {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    for at in [[10, 10, 20], [21, 0, 20], [40, 0, 20]] {
        run(s, "note.add", json!({"anchor": at, "text": "x", "link": true}));
    }
    run(s, "note.add", json!({"text": "body", "link": {"body": "Block", "offset": [1, 2, 3]}}));
    let kinds: Vec<Value> = listed(s).iter().map(|n| n["link"]["kind"].clone()).collect();
    assert_eq!(kinds, [json!("face"), json!("edge"), json!("corner"), json!("body")]);
    [[10., 10., 20.], [21., 0., 20.], [40., 0., 20.], [1., 2., 3.]]
}

/// Every note is found, each where `want` puts it.
fn assert_all_at(s: &mut Session, want: [[f64; 3]; 4], when: &str) {
    let notes = listed(s);
    assert!(notes.iter().all(|n| n["link"]["status"] == "ok"), "{when}: {notes:?}");
    for (note, want) in notes.iter().zip(want) {
        assert_at(note, want);
    }
}

/// #34414: a Move changes its body's geometry, not its placement. Every note stays on its spot of the
/// body: moved, turned, moved by a parameter, cut after it, and with the Move taken away.
#[test]
fn a_linked_note_stays_on_its_spot_when_its_body_is_moved_or_turned() {
    let shifted = |at: [[f64; 3]; 4], x: f64| at.map(|p| [p[0] + x, p[1], p[2]]);
    let mut s = crate::session();
    let at = noted_block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "shift", "expression": "500 mm"}));
    let moved = run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": ["shift", 0, 0]}))["feature"].clone();
    assert_all_at(&mut s, shifted(at, 500.0), "moved");
    run(&mut s, "parameters.change", json!({"name": "shift", "expression": "60 mm"}));
    assert_all_at(&mut s, shifted(at, 60.0), "moved by a parameter");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [85, 20, 15], "operation": "cut"}));
    assert_all_at(&mut s, shifted(at, 60.0), "cut after the Move");
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_str(&saved).unwrap());
    assert_all_at(&mut reopened, shifted(at, 60.0), "reopened");
    run(&mut s, "parameters.change", json!({"name": "shift", "expression": "70 mm"}));
    assert_all_at(&mut s, shifted(at, 70.0), "moved again under the cut");
    run(&mut s, "timeline.suppress", json!({"feature": moved, "suppressed": true}));
    assert_all_at(&mut s, at, "the Move suppressed");

    let mut s = crate::session();
    let at = noted_block(&mut s);
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": "90 deg"}));
    assert_all_at(&mut s, at.map(|p| [-p[1], p[0], p[2]]), "turned");
    let id = listed(&mut s)[3]["id"].clone();
    run(&mut s, "note.update", json!({"note": id, "anchor": [-5, 6, 7]}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [0, 0, 10]}));
    assert_at(&listed(&mut s)[3], [-5.0, 6.0, 17.0]);
}

/// #34414: a body moved into a part, and out of it, stays where it is in the design, and so do its
/// notes, on the placement it is in now. Suppressing the step that moved it doesn't lose them.
#[test]
fn a_linked_note_stays_put_when_its_body_moves_into_or_out_of_a_part() {
    let mut s = crate::session();
    let at = noted_block(&mut s);
    let part = run(&mut s, "component.create", json!({"name": "Part", "parent": 0}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrences.iter().find(|o| o.component == part).unwrap().id;
    let mut far = solidcraft_doc::IDENTITY;
    far[3][0] = 100.0;
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == placed).unwrap().transform = far;
    s.refresh();
    let into = run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": part}))["features"][0].clone();
    assert_all_at(&mut s, at, "into the part");
    assert!(listed(&mut s).iter().all(|n| n["link"]["path"] == json!([placed])), "{:?}", listed(&mut s));
    run(&mut s, "timeline.suppress", json!({"feature": into, "suppressed": true}));
    assert_all_at(&mut s, at, "the step suppressed");
    run(&mut s, "timeline.suppress", json!({"feature": into, "suppressed": false}));

    s.doc_mut().occurrences.iter_mut().find(|o| o.id == placed).unwrap().transform[3][1] = 7.0;
    s.refresh();
    let at = at.map(|p| [p[0], p[1] + 7.0, p[2]]);
    assert_all_at(&mut s, at, "the part moved");
    run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": 0}));
    assert_all_at(&mut s, at, "out of the part");
}

/// #34414: a note on the nearest piece of a split edge stays on that piece's spot when the body goes
/// elsewhere: the pieces are compared with where the note was on the body, not in the design.
#[test]
fn a_note_on_a_split_edge_keeps_its_spot_when_the_part_moves() {
    let slot = json!({"length": 8, "width": 40, "height": 10, "corner": [18, -5, 15], "operation": "cut"});
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": part}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "note.add", json!({"anchor": [21, 0, 20], "text": "edge", "link": true}));
    run(&mut s, "solid.box", slot);
    assert_at(&listed(&mut s)[0], [18.0, 0.0, 20.0]);
    s.doc_mut().occurrences.iter_mut().find(|o| o.component == part).unwrap().transform[3][0] += 25.0;
    s.refresh();
    let notes = listed(&mut s);
    assert_eq!(notes[0]["link"]["status"], "ambiguous", "{}", notes[0]);
    assert_at(&notes[0], [43.0, 0.0, 20.0]);
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [25, 0, 0]}));
    assert_at(&listed(&mut s)[0], [68.0, 0.0, 20.0]);
}

/// #34414: a note whose body is gone is not moved onto another body that took its name.
#[test]
fn moving_a_note_never_links_it_to_another_body_of_the_same_name() {
    let mut s = crate::session();
    let block = run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}))["feature"].clone();
    let id = run(&mut s, "note.add", json!({"text": "body", "link": {"body": "Block", "offset": [1, 2, 3]}}))["note"].clone();
    run(&mut s, "timeline.delete", json!({"feature": block}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Block"}));
    assert_eq!(listed(&mut s)[0]["link"]["status"], "lost");
    let refused = s.execute("note.update", &json!({"note": id, "anchor": [4, 5, 6]})).unwrap_err().to_string();
    assert!(refused.contains("link: false"), "{refused}");
    assert_eq!(listed(&mut s)[0]["link"]["status"], "lost", "a refusal changes nothing");
    run(&mut s, "note.update", json!({"note": id, "anchor": [4, 5, 6], "link": false}));
    assert_at(&listed(&mut s)[0], [4.0, 5.0, 6.0]);
}

/// #34414: an edit that takes a body away and gives its name to another body of the same feature
/// loses the notes on the one gone, where they were. The other body's notes go along with its name.
#[test]
fn a_note_is_lost_when_an_edit_gives_its_bodys_name_to_another() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Feet"}));
    for x in [0, 40] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 20]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let both = json!([{"point": [10, 10]}, {"point": [50, 10]}]);
    let feet =
        |profiles: Value, names: Value| json!({"sketch": "Feet", "distance": 10, "profiles": profiles, "operation": "new", "body_names": names});
    let made = run(&mut s, "solid.extrude", feet(both.clone(), json!(["Foot", "Leg"])))["feature"].clone();
    run(&mut s, "note.add", json!({"text": "body", "link": {"body": "Foot", "offset": [1, 2, 3]}}));
    run(&mut s, "note.add", json!({"anchor": [10, 10, 10], "text": "face", "link": true}));
    run(&mut s, "note.add", json!({"anchor": [50, 10, 10], "text": "leg", "link": true}));
    let edit = |s: &mut Session, params: Value| run(s, "timeline.redefine", json!({"feature": made, "command": "solid.extrude", "params": params}));
    let check = |s: &mut Session, want: [(&str, &str); 3], when: &str| {
        let notes = listed(s);
        let now: Vec<_> = notes.iter().map(|n| (n["link"]["body"].as_str().unwrap(), n["link"]["status"].as_str().unwrap())).collect();
        assert_eq!(now, want, "{when}");
        for (note, at) in notes.iter().zip([[1.0, 2.0, 3.0], [10.0, 10.0, 10.0], [50.0, 10.0, 10.0]]) {
            assert_at(note, at);
        }
    };
    let before = [("Foot", "ok"), ("Foot", "ok"), ("Leg", "ok")];
    check(&mut s, before, "made");

    edit(&mut s, feet(both, json!(["Leg", "Foot"])));
    check(&mut s, [("Leg", "ok"), ("Leg", "ok"), ("Foot", "ok")], "names traded");
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, before, "undone");

    edit(&mut s, feet(json!([{"point": [50, 10]}]), json!(["Foot"])));
    let after = [("Foot", "lost"), ("Foot", "lost"), ("Foot", "ok")];
    check(&mut s, after, "name taken");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut reopened, after, "reopened");
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, before, "undone again");
}

/// #34414: edits left for later keep each note's place once they are evaluated, whatever evaluates
/// them: a link lost after that leaves its note there.
#[test]
fn a_linked_note_keeps_its_place_when_a_deferred_edit_is_evaluated() {
    let mut s = crate::session();
    let block = run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}))["feature"].clone();
    run(&mut s, "note.add", json!({"anchor": [10, 10, 20], "text": "Top", "link": true}));
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", json!({"feature": block, "set": {"height": "35"}}));
    s.set_defer_edit_refreshes(false);
    assert_at(&listed(&mut s)[0], [10.0, 10.0, 35.0]);
    assert_eq!(s.doc.notes[0].anchor.z, 35.0, "saved, not only shown");
    run(&mut s, "timeline.suppress", json!({"feature": block, "suppressed": true}));
    assert_at(&listed(&mut s)[0], [10.0, 10.0, 35.0]);
}

/// #34414: so it is after a deferred change of a parameter, evaluated with the edit after it or on its own.
#[test]
fn a_linked_note_keeps_its_place_when_a_deferred_parameter_is_evaluated() {
    for with_an_edit in [false, true] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
        let block = run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Block"}))["feature"].clone();
        run(&mut s, "note.add", json!({"anchor": [10, 10, 20], "text": "Top", "link": true}));
        s.set_defer_edit_refreshes(true);
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "35 mm"}));
        if with_an_edit {
            run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": "50"}}));
        }
        s.set_defer_edit_refreshes(false);
        assert_at(&listed(&mut s)[0], [10.0, 10.0, 35.0]);
        assert_eq!(s.doc.notes[0].anchor.z, 35.0, "saved, with an edit: {with_an_edit}");
    }
}

/// #34414: a note stays on its spot of the body when the body is aligned, as when it is moved: by a
/// shift, by a turn, and with a Move and a transfer after the Align.
#[test]
fn a_linked_note_stays_on_its_spot_when_its_body_is_aligned() {
    let mut s = crate::session();
    let at = noted_block(&mut s);
    let shifted = run(&mut s, "solid.align", json!({"bodies": ["Block"], "from": [0, 0, 0], "to": [500, 0, 0]}))["feature"].clone();
    let far = at.map(|p| [p[0] + 500.0, p[1], p[2]]);
    assert_all_at(&mut s, far, "aligned");
    let saved = s.model.saved(&s.doc).expect("a checked model keeps its cache");
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("the saved model is taken");
    assert_all_at(&mut s, far, "read from the saved model");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [525, 20, 15], "operation": "cut"}));
    assert_all_at(&mut s, far, "cut after the Align");
    run(&mut s, "timeline.suppress", json!({"feature": shifted, "suppressed": true}));
    assert_all_at(&mut s, at, "the Align suppressed");

    let mut s = crate::session();
    let at = noted_block(&mut s);
    let level = json!({"origin": [0, 0, 0], "normal": [0, 0, 1]});
    run(&mut s, "solid.align", json!({"bodies": ["Block"], "from_plane": level, "to_plane": level, "flip": true, "angle": "90 deg"}));
    let turned = at.map(|p| [-p[1], p[0], p[2]]);
    assert_all_at(&mut s, turned, "turned");
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [0, 0, 10]}));
    let raised = turned.map(|p| [p[0], p[1], p[2] + 10.0]);
    assert_all_at(&mut s, raised, "moved after the Align");
    let part = run(&mut s, "component.create", json!({"name": "Part", "parent": 0}))["component"].clone();
    run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": part}));
    assert_all_at(&mut s, raised, "into a part after the Align");
    run(&mut s, "solid.align", json!({"bodies": ["Block"], "from": [0, 0, 0], "to": [0, 7, 0]}));
    assert_all_at(&mut s, raised.map(|p| [p[0], p[1] + 7.0, p[2]]), "aligned again");
}

/// `aligned-body-form-0.76.0.sc` was saved by SolidCraft 0.76.0: `Block` aligned 500 mm along x, and a
/// Form Surface in place of the round top of `Support`, a cylinder an Align turned 90 degrees. The Form's
/// rim is saved in the frame of its support without the Align: with the turn in that frame, the Form
/// is refused.
/// The design opens and rebuilds as it was saved, with a window and without one, and a note put on
/// the aligned block stays on its spot when the block is made again (#34414).
#[test]
fn a_design_with_an_align_saved_by_0_76_0_builds_the_same_and_keeps_new_notes_in_place() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/aligned-body-form-0.76.0.sc");
    let bodies = |state: &solidcraft_doc::ModelState| -> Vec<(String, f64, Vec3)> {
        let measured = state.bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap()));
        measured.map(|(name, m)| (name, m.volume, m.centroid)).collect()
    };
    let (_, saved) = solidcraft_io::read_design_with_stale_model(&std::fs::read(&path).unwrap()).expect("0.76.0's saved model");
    let want = bodies(&saved.final_state().unwrap());
    assert_eq!(want.len(), 2);
    for window in [true, false] {
        for early in [true, false] {
            let when = format!("window {window}, noted before the rebuild ends {early}");
            let mut s = crate::session();
            if window {
                s.open_stale = Some(Box::new(|_| ()));
            }
            run(&mut s, "doc.open", json!({"path": path}));
            let note = |s: &mut Session| {
                run(s, "note.add", json!({"anchor": [510, 10, 20], "text": "face", "link": true}));
                run(s, "note.add", json!({"text": "body", "link": {"body": "Block", "offset": [1, 2, 3]}}));
            };
            if early {
                note(&mut s);
            }
            assert_eq!(s.settle_recheck(true), Vec::<String>::new(), "{when}");
            if !early {
                note(&mut s);
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
            assert_eq!(s.doc.features.len(), 5, "{when}: nothing is kept as saved");
            for ((name, volume, at), (was, was_volume, was_at)) in bodies(&s.model.state()).iter().zip(&want) {
                assert_eq!(name, was, "{when}");
                assert!((volume - was_volume).abs() < 1e-6, "{when}: {name} {volume} {was_volume}");
                assert!(at.dist(*was_at) < 1e-6, "{when}: {name} {at:?} {was_at:?}");
            }
            let notes = listed(&mut s);
            assert_at(&notes[0], [510.0, 10.0, 20.0]);
            assert_at(&notes[1], [501.0, 2.0, 3.0]);
            let block = s.doc.features[0].id;
            run(&mut s, "timeline.edit", json!({"feature": block, "set": {"height": "25"}}));
            let notes = listed(&mut s);
            assert!(notes.iter().all(|n| n["link"]["status"] == "ok"), "{when}: {notes:?}");
            assert_at(&notes[0], [510.0, 10.0, 25.0]);
            assert_at(&notes[1], [501.0, 2.0, 3.0]);
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        }
    }
}

/// #34414: a saved model of a design with an Align says that its bodies hold what the Align did to
/// them. One without that, from an older version, is not taken: the design is evaluated again.
#[test]
fn a_saved_model_without_what_an_align_did_is_evaluated_again() {
    use solidcraft_doc::Model;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    let plain = s.model.saved(&s.doc).unwrap();
    assert!(plain.records.get("align_records").is_none() && Model::adopt(&s.doc, &plain).is_ok(), "no Align: no mark, and none needed");
    run(&mut s, "solid.align", json!({"bodies": ["Block"], "from": [0, 0, 0], "to": [500, 0, 0]}));
    let mut saved = s.model.saved(&s.doc).unwrap();
    assert!(Model::adopt(&s.doc, &saved).is_ok() && Model::adopt_from_another_build(&s.doc, &saved).is_ok());
    saved.records.as_object_mut().unwrap().remove("align_records");
    assert!(Model::adopt(&s.doc, &saved).is_err() && Model::adopt_from_another_build(&s.doc, &saved).is_err());
    assert!(Model::adopt_final_only(&s.doc, &saved).is_ok(), "a linked design is read as before");
}
