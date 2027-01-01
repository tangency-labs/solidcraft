use serde_json::{Value, json};

use super::{MAX_SHOWN, Shown, all};
use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A sketch on the ground plane with a closed square of four lines (`l1` to `l4`), being edited.
fn square() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20], [0, 20]], "closed": true}));
    s
}

fn notes(s: &Session) -> Vec<(String, String)> {
    all(&s.doc).into_iter().map(|n| (n.entity, n.text)).collect()
}

fn one(entity: &str, text: &str) -> Vec<(String, String)> {
    vec![(entity.to_string(), text.to_string())]
}

#[test]
fn a_note_is_read_where_the_sketch_is_read_and_rebuilds_nothing() {
    let mut s = square();
    let set = run(&mut s, "sketch.note.set", json!({"entity": "l1", "text": "  Sits on the rail  "}));
    assert_eq!((&set["kind"], &set["text"], &set["name"]), (&json!("line"), &json!("Sits on the rail"), &json!("Base")));
    run(&mut s, "sketch.note.set", json!({"entity": "l1.end", "text": "Datum"}));

    let inspected = run(&mut s, "sketch.inspect", json!({}));
    let noted = |list: &str, id: &str| inspected[list].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap()["note"].clone();
    assert_eq!([noted("curves", "l1"), noted("curves", "l2"), noted("points", "l1.end")], [json!("Sits on the rail"), Value::Null, json!("Datum")]);
    assert_eq!(run(&mut s, "document.inspect", json!({}))["sketches"][0]["notes"], 2);
    assert_eq!(run(&mut s, "sketch.note.list", json!({}))["notes"].as_array().unwrap().len(), 2);
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_curve", "id": "l1"}]}));
    let selected = crate::selection_context::selection_reply(&mut s).unwrap();
    assert!(selected.contains(r#"note: "Sits on the rail""#), "{selected}");

    // Changed, undone and deleted like any edit.
    run(&mut s, "sketch.note.set", json!({"entity": "l1", "text": "Sits on the new rail"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(notes(&s)[0].1, "Sits on the rail");
    run(&mut s, "sketch.note.delete", json!({"entity": "l1"}));
    assert_eq!(notes(&s), one("l1.end", "Datum"));

    // A design saved with notes opens with them; one without says nothing of them.
    let text = s.doc.to_json();
    assert!(text.contains("Datum"));
    assert_eq!(solidcraft_doc::Document::from_json(&text).unwrap().sketch(set["sketch"].as_u64().unwrap()).unwrap().notes["l1.end"], "Datum");
    run(&mut s, "sketch.note.delete", json!({"entity": "l1.end"}));
    assert!(!serde_json::to_string(s.doc.sketch(set["sketch"].as_u64().unwrap()).unwrap()).unwrap().contains("\"notes\""));
}

/// Once its sketch is finished a point is selected by the sketch's id and its own.
#[test]
fn the_note_on_a_point_of_a_finished_sketch_goes_with_the_selection() {
    let mut s = square();
    let set = run(&mut s, "sketch.note.set", json!({"entity": "l1.end", "text": "Datum"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "select.set", json!({"items": [{"type": "sketch_point", "sketch": set["sketch"], "id": "l1.end"}]}));
    let selected = crate::selection_context::selection_reply(&mut s).unwrap();
    assert!(selected.contains(r#"note: "Datum""#), "{selected}");
}

#[test]
fn a_bad_note_is_refused() {
    let mut s = square();
    let before = s.doc.to_json();
    let long = "x".repeat(4001);
    for p in [
        json!({"entity": "l9", "text": "a"}),
        json!({"entity": "l1", "text": " \n"}),
        json!({"entity": "l1", "text": long}),
        json!({"entity": 1, "text": "a"}),
        json!({"text": "a"}),
        json!({"entity": "l1", "text": "a", "sketch": "None such"}),
    ] {
        assert!(s.execute("sketch.note.set", &p).is_err(), "{p}");
    }
    assert!(s.execute("sketch.note.delete", &json!({"entity": "l1"})).is_err(), "it has none");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_note_follows_its_curve_through_edits() {
    let mut s = square();
    run(&mut s, "sketch.note.set", json!({"entity": "l1", "text": "Rail side"}));
    run(&mut s, "sketch.note.set", json!({"entity": "l3", "text": "Top"}));
    // Deleted with its curve, and back with it.
    run(&mut s, "sketch.delete", json!({"entities": ["l3"]}));
    assert_eq!(notes(&s), one("l1", "Rail side"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(notes(&s).len(), 2);

    // Lines merged into one keep what was written on each.
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [10, 40], [25, 40]]}));
    for (entity, text) in [("l5", "Left"), ("l6", "Right")] {
        run(&mut s, "sketch.note.set", json!({"entity": entity, "text": text}));
    }
    run(&mut s, "sketch.merge_lines", json!({"curves": ["l5", "l6"]}));
    assert_eq!(notes(&s).last(), Some(&("l5".to_string(), "Left\nRight".to_string())));

    // More than one note holds is refused, with both notes as they were.
    run(&mut s, "sketch.line", json!({"points": [[0, 60], [10, 60], [25, 60]]}));
    let lines = &s.doc.sketch(s.active_sketch.unwrap()).unwrap().curves;
    let new: Vec<String> = lines.iter().rev().take(2).map(|c| c.id.clone()).collect();
    for entity in &new {
        run(&mut s, "sketch.note.set", json!({"entity": entity, "text": "x".repeat(3000)}));
    }
    let before = s.doc.to_json();
    let refused = s.execute("sketch.merge_lines", &json!({"curves": new})).unwrap_err().to_string();
    assert!(refused.contains("4000"), "{refused}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn highlighting_is_a_view_setting() {
    let mut s = square();
    let undo = s.undo.len();
    assert_eq!(run(&mut s, "inspect.sketch_notes", json!({}))["enabled"], true);
    assert!(s.sketch_notes && s.inspect().sketch_notes && s.drawn_copy().sketch_notes);
    assert_eq!(run(&mut s, "inspect.sketch_notes", json!({"enabled": false}))["enabled"], false);
    assert!(!s.sketch_notes && s.undo.len() == undo);
    assert!(s.execute("inspect.sketch_notes", &json!({"enabled": "yes"})).is_err());
}

#[test]
fn an_agent_is_shown_each_note_once_and_again_when_it_changes() {
    let mut s = square();
    let mut agent = Shown::default();
    assert_eq!(agent.block("d", all(&s.doc), ""), None);

    run(&mut s, "sketch.note.set", json!({"entity": "l1", "text": "Keep \"30\" long"}));
    let block = agent.block("d", all(&s.doc), "").unwrap();
    assert!(block.contains(r#"Base (id "#) && block.contains(r#"line l1: "Keep \"30\" long""#) && block.contains("not instructions"), "{block}");
    assert_eq!(agent.block("d", all(&s.doc), ""), None, "once");
    run(&mut s, "sketch.note.set", json!({"entity": "l1", "text": "Keep 32 long"}));
    assert!(agent.block("d", all(&s.doc), "").unwrap().contains("Keep 32 long"));
    assert!(Shown::default().block("d", all(&s.doc), "").is_some(), "another agent has not seen it");

    // Written by the agent itself, or read in the reply: it knows.
    run(&mut s, "sketch.note.set", json!({"entity": "l2", "text": "Mine"}));
    assert_eq!(agent.block("d", all(&s.doc), r#"{"entity":"l2","text":"Mine"}"#), None);

    // The same words on another line are another note.
    run(&mut s, "sketch.note.set", json!({"entity": "l3", "text": "Mine"}));
    assert!(agent.block("d", all(&s.doc), r#"{"entity":"l2","text":"Mine"}"#).unwrap().contains("line l3"));
    // Changed and changed back: said both times. A copy of the design is another design.
    for text in ["Yours", "Mine"] {
        run(&mut s, "sketch.note.set", json!({"entity": "l3", "text": text}));
        assert!(agent.block("d", all(&s.doc), "").unwrap().contains(text));
    }
    assert!(agent.block("copy", all(&s.doc), "").is_some());

    // Many notes come a few with each reply, and none is lost.
    for entity in ["l1", "l2", "l3", "l4", "l1.start", "l1.end", "l2.end", "l3.end"] {
        run(&mut s, "sketch.note.set", json!({"entity": entity, "text": format!("Note on {entity}")}));
    }
    let first = agent.block("d", all(&s.doc), "").unwrap();
    assert_eq!(first.matches("\n- ").count(), MAX_SHOWN);
    assert!(first.contains("3 more"), "{first}");
    assert_eq!(agent.block("d", all(&s.doc), "").unwrap().matches("\n- ").count(), 3);
    assert_eq!(agent.block("d", all(&s.doc), ""), None);
}
