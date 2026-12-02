use serde_json::json;
use solidcraft_doc::drawing::Drawing;

use super::*;
use crate::schema::tests::conforms;
use crate::tests::Folder;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = output_schema_for::<RevisionsResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// `id` refuses `p`, leaving the drawing and the undo steps as they were: why.
fn refused(s: &mut Session, id: &str, p: Value) -> String {
    let (record, steps) = (s.drawing("test").ok().cloned(), s.undo.len());
    let message = s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} accepted {p}"));
    assert_eq!((s.drawing("test").ok().cloned(), s.undo.len()), (record, steps), "{id} {p}");
    message
}

/// A box's drawing, open.
fn drawing_session() -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    s
}

/// Adds a row with `set`: its id.
fn add(s: &mut Session, set: Value) -> String {
    run(s, ADD, json!({"set": set}))["row"].as_str().unwrap().to_string()
}

/// The rows `drawing.inspect` lists, and the next revision.
fn listed(s: &mut Session) -> Value {
    s.execute("drawing.inspect", &json!({})).unwrap()["revisions"].clone()
}

fn revisions(reply: &Value) -> Vec<&str> {
    reply["rows"].as_array().unwrap().iter().map(|r| r["revision"].as_str().unwrap()).collect()
}

/// A new row gets the next revision, after the highest the drawing has had: 1, 2, 3; after a
/// revision typed as 5, 6; after deleting row 2, still after the highest. The texts given are the
/// row's own; each command is one undo step, and an edit that changes nothing is none.
#[test]
fn rows_take_the_next_revision_and_keep_what_is_typed() {
    let mut s = drawing_session();
    let empty = listed(&mut s);
    assert_eq!((&empty["rows"], &empty["next"]), (&json!([]), &json!("1")), "{empty}");
    let steps = s.undo.len();
    let first = add(&mut s, json!({"description": "First issue", "designer": "CW", "date": "2026-10-29"}));
    assert_eq!(s.undo.len(), steps + 1, "one undo step, texts and all");
    let second = add(&mut s, json!({}));
    let third = add(&mut s, json!({}));
    let shown = listed(&mut s);
    assert_eq!((revisions(&shown), shown["next"].as_str()), (vec!["1", "2", "3"], Some("4")));
    assert_eq!(
        shown["rows"][0],
        json!({"row": first, "revision": "1", "description": "First issue", "designer": "CW", "checker": "", "date": "2026-10-29", "hidden": false})
    );
    let edited = run(&mut s, EDIT, json!({"row": third, "set": {"revision": "5", "checker": "JB", "hidden": true}}));
    assert_eq!(edited["changed"], json!(["revision", "checker", "hidden"]));
    assert_eq!(edited["next"], "6");
    let steps = s.undo.len();
    let same = run(&mut s, EDIT, json!({"row": third, "set": {"revision": "5"}}));
    assert!(same.get("changed").is_none() && s.undo.len() == steps, "nothing changed, no step: {same}");
    let deleted = run(&mut s, DELETE, json!({"row": second}));
    assert_eq!((revisions(&deleted), deleted["next"].as_str()), (vec!["1", "5"], Some("6")));
    run(&mut s, DELETE, json!({"row": third}));
    assert_eq!(listed(&mut s)["next"], "2", "the highest left is 1");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(revisions(&listed(&mut s)), ["1", "2", "5"], "undo puts both back where they were");
    let record = &s.drawing("test").unwrap().revisions;
    assert_eq!(record.newest(None).map(|r| r.revision.as_str()), Some("5"), "a hidden row is still the newest");
    assert_eq!(record.table_rows(None).len(), 2, "but the table leaves it out");
}

/// The rows are saved with the drawing, their ids as every drawing id is written, and read back as
/// they were; a drawing with no rows saves no revisions, as one saved before them.
#[test]
fn rows_are_saved_with_the_drawing() {
    let folder = Folder::new("drawing-revisions");
    let mut s = drawing_session();
    let empty: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
    assert!(empty.get("revisions").is_none(), "{empty}");
    let row = add(&mut s, json!({"description": "Holes added"}));
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    let v: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(v["revisions"]["rows"][0]["id"], json!(row));
    // Revisions are a change of drawing format 2 (folded for 0.45.0-rc.1): the drawing is
    // written at 2 or later and no longer names the change as pending.
    let format = v["format"].as_str().and_then(|f| solidcraft_doc::format::DRAWING.version_of(f));
    assert!(format.is_some_and(|n| n >= 2), "{}", v["format"]);
    assert!(!v["format_pending"].as_array().is_some_and(|names| names.contains(&json!("revisions"))), "{}", v["format_pending"]);
    assert_eq!(Drawing::from_json(&saved).unwrap().revisions, s.drawing("test").unwrap().revisions);
    // A damaged record is refused as the drawing is read, and one kept per sheet isn't a drawing's yet.
    for (path, bad) in [("/revisions/rows/0/revision", json!("A\nB")), ("/revisions/per_sheet", json!(true))] {
        let mut damaged = v.clone();
        *damaged.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = bad;
        assert!(Drawing::from_json(&damaged.to_string()).is_err(), "{path}");
    }
    // A record kept per sheet, each row on a sheet of the drawing, keeps its own rules: the drawing refuses it.
    let mut per_sheet = v.clone();
    per_sheet["revisions"]["per_sheet"] = json!(true);
    per_sheet["revisions"]["rows"][0]["sheet"] = v["sheets"][0]["id"].clone();
    let why = Drawing::from_json(&per_sheet.to_string()).unwrap_err().to_string();
    assert!(why.contains("one revision record for all its sheets"), "{why}");
    s.execute("file.save", &json!({"path": folder.path("box.solidcraft")})).unwrap();
    let mut opened = Session::default();
    opened.execute("doc.open", &json!({"path": folder.path("box.solidcraft")})).unwrap();
    assert_eq!(opened.doc.drawings[0].revisions, s.drawing("test").unwrap().revisions);
    // A row's id is one of the drawing's: no other object may take it, so no new id is it either.
    let mut d = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(&mut d.sheets[0]).id = ids::decode(&row).unwrap();
    assert!(d.validate().unwrap_err().to_string().contains("two objects have the id"));
}

/// Deleting a row names the revision tags bound to it, which keep the revision they showed.
#[test]
fn a_deleted_row_names_the_tags_it_leaves() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let tag = d.allocate_id(&mut s.ids).unwrap();
    let sheet = d.sheets[0].id;
    Arc::make_mut(&mut d.revisions).add_tag(ids::decode(&row).unwrap(), tag, sheet, [10.0, 20.0]).unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    let deleted = run(&mut s, DELETE, json!({"row": row}));
    assert_eq!(deleted["tags_lost"], json!([ids::encode(tag)]));
    let record = &s.drawing("test").unwrap().revisions;
    assert_eq!(record.tags()[0].lost.as_deref(), Some("1"));
}

/// What the revision commands refuse, each with the drawing and the undo steps unchanged.
#[test]
fn hostile_revision_calls_are_refused() {
    let mut s = Session::default();
    assert!(refused(&mut s, ADD, json!({})).contains("open a drawing first"));
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let long = "x".repeat(70_000);
    for (cmd, p) in [
        (EDIT, json!({"row": ids::encode(99), "set": {"date": "today"}})),
        (EDIT, json!({"row": 7, "set": {}})),
        (EDIT, json!({"row": null, "set": {}})),
        (EDIT, json!({"row": row})),
        (EDIT, json!({"row": row, "set": {"revision": "A\nB"}})),
        (EDIT, json!({"row": row, "set": {"description": "bell \u{7}"}})),
        (EDIT, json!({"row": row, "set": {"description": long}})),
        (EDIT, json!({"row": row, "set": {"hidden": "yes"}})),
        (EDIT, json!({"row": row, "set": {"date": null}})),
        (EDIT, json!({"row": row, "set": {"colour": "red"}})),
        (ADD, json!({"set": {"revision": "1\n2"}})),
        (ADD, json!({"set": null})),
        (ADD, json!({"row": row})),
        (DELETE, json!({"row": ids::encode(99)})),
        (DELETE, json!({})),
    ] {
        refused(&mut s, cmd, p);
    }
    // A record holds at most 1000 rows.
    for _ in 1..solidcraft_geom::revision::MAX_ROWS {
        add(&mut s, json!({}));
    }
    assert!(refused(&mut s, ADD, json!({})).contains("at most 1000 rows"));
}

/// Sessions seeded alike give rows the same ids.
#[test]
fn a_rows_id_comes_from_the_sessions_seed() {
    let made = |seed: u64| {
        let mut s = drawing_session();
        s.seed_ids(seed);
        [add(&mut s, json!({})), add(&mut s, json!({}))]
    };
    assert_eq!(made(7), made(7));
    assert_ne!(made(7), made(8));
}

/// A saved drawing with rows typed by hand, some labels no numbering can read, opens and is revised:
/// every old row stays as it was, field by field, and the new one follows the highest number.
#[test]
fn revising_keeps_every_row_as_typed() {
    let mut s = drawing_session();
    for typed in ["5", "B-2", "rev C"] {
        add(&mut s, json!({"revision": typed, "description": format!("was {typed}"), "date": "not a date"}));
    }
    let before = listed(&mut s)["rows"].clone();
    let reply = run(&mut s, REVISE, json!({"set": {"description": "Tender"}}));
    let after = listed(&mut s);
    assert_eq!(after["rows"].as_array().unwrap()[..3], before.as_array().unwrap()[..], "the old rows are untouched");
    assert_eq!(after["rows"][3]["revision"], json!("6"), "after the highest number");
    assert_eq!(reply["issued"][0]["revision"], json!("6"), "{reply}");
    assert_eq!(after["issued"][0]["description"], json!("Tender"));
    assert_eq!(after["issued"][0]["date"], json!(""), "nothing is filled in");
    assert_eq!(after["issued"][0]["designer"], json!(""));
    assert_eq!(after["issued"][0].get("version"), None, "there is no version yet");
    assert_eq!(reply.get("version"), None);
    assert_eq!(reply["next"], json!("7"), "an issued revision isn't given out again");
}

/// Issuing a row changes nothing in it; twice is refused; the copy keeps what it read through an
/// edit, a hide and a delete, and its revision isn't given out again. One undo step, undone and
/// redone. It saves and opens again: the regression for a copy sharing its row's id.
#[test]
fn an_issued_copy_keeps_what_it_read() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({"description": "First"}));
    let before = listed(&mut s)["rows"].clone();
    let steps = s.undo.len();
    let reply = run(&mut s, REVISE, json!({"row": row}));
    assert_eq!(s.undo.len(), steps + 1, "one step");
    assert_eq!(reply["rows"], before, "the row is as it was");
    assert_eq!(reply["issued"][0]["row"], json!(row));
    assert!(refused(&mut s, REVISE, json!({"row": row})).contains("issued once"));
    assert!(refused(&mut s, REVISE, json!({"row": row, "set": {"date": "x"}})).contains("as it reads"));
    assert!(refused(&mut s, REVISE, json!({"row": ids::encode(1 << 41)})).contains("no row"));

    let edited = run(&mut s, EDIT, json!({"row": row, "set": {"description": "Changed"}}));
    assert_eq!(edited["warnings"], json!(["its issued copy keeps what it read"]), "{edited}");
    let unchanged = run(&mut s, EDIT, json!({"row": row, "set": {"description": "Changed"}}));
    assert_eq!(unchanged.get("warnings"), None, "nothing changed, nothing to say");
    run(&mut s, EDIT, json!({"row": row, "set": {"hidden": true}}));
    let gone = run(&mut s, DELETE, json!({"row": row}));
    assert_eq!(gone["issued"][0]["description"], json!("First"), "{gone}");
    assert_eq!(gone["next"], json!("2"), "its revision isn't given out again");

    // The record with the copy passes its rules, and reads back after a save.
    let d = s.drawing("test").unwrap().clone();
    d.validate().unwrap();
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), *d);

    let count = s.drawing("test").unwrap().revisions.issued().len();
    while s.undo.len() > steps {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(s.drawing("test").unwrap().revisions.issued().len(), 0, "undone");
    while s.execute("edit.redo", &json!({})).is_ok() {}
    assert_eq!(s.drawing("test").unwrap().revisions.issued().len(), count, "redone");
}

/// Two rows issued in one session, each with the version the session gave, and a version that isn't
/// one line refused with nothing changed.
#[test]
fn a_revision_names_the_version_it_was_issued_against() {
    let mut s = drawing_session();
    let version = |change: &str| ModelVersion { path: "parts/bracket.solidcraft".into(), change: change.into() };
    let first = revise_against(&mut s, &json!({"set": {"description": "One"}}), Some(version("kpqmzrts"))).unwrap();
    assert_eq!(first["version"], json!({"path": "parts/bracket.solidcraft", "change": "kpqmzrts"}), "{first}");
    assert_eq!(first["issued"][0]["version"]["change"], json!("kpqmzrts"));
    assert_eq!(first["rows"][0].get("version"), None, "a row has none, only its copy");
    let second = revise_against(&mut s, &json!({}), None).unwrap();
    assert_eq!(second["issued"].as_array().map(Vec::len), Some(2), "{second}");
    assert_eq!(second["issued"][1].get("version"), None);

    let (record, steps) = (s.drawing("test").unwrap().clone(), s.undo.len());
    for bad in [version("x\ny"), ModelVersion { path: "a\nb".into(), change: "c".into() }] {
        assert!(revise_against(&mut s, &json!({}), Some(bad)).is_err());
    }
    assert_eq!((s.drawing("test").unwrap(), s.undo.len()), (&record, steps), "nothing changed");
    s.drawing("test").unwrap().validate().unwrap();
}

/// Revisions are numbered from 1 unless set to start at 0, never lettered: a revision typed with a
/// letter is kept as typed and warned about by nothing, and letters are refused as a numbering.
#[test]
fn a_drawing_numbers_its_revisions() {
    let mut s = drawing_session();
    assert_eq!(listed(&mut s)["numbering"], json!({"start": 1}));
    assert_eq!(listed(&mut s)["next"], json!("1"));
    let set = |s: &mut Session, numbering: Value| s.execute("drawing.set", &json!({"revision_numbering": numbering}));
    set(&mut s, json!({"start": 0})).unwrap();
    let listed_now = listed(&mut s);
    assert_eq!((&listed_now["numbering"], &listed_now["next"]), (&json!({"start": 0}), &json!("0")), "{listed_now}");
    add(&mut s, json!({}));
    let row = add(&mut s, json!({}));
    assert_eq!(listed(&mut s)["next"], json!("2"));
    let typed = run(&mut s, EDIT, json!({"row": row, "set": {"revision": "B"}}));
    assert_eq!((&typed["rows"][1]["revision"], typed.get("warnings")), (&json!("B"), None), "{typed}");
    assert_eq!(typed["next"], json!("1"), "the next follows the highest number");

    let (record, steps) = (s.drawing("test").unwrap().clone(), s.undo.len());
    for bad in [json!({"start": 2}), json!("letters"), json!({"numbers": {"start": 1}}), json!({}), json!(1), json!(null)] {
        assert!(set(&mut s, bad.clone()).is_err(), "{bad}");
    }
    assert_eq!((s.drawing("test").unwrap(), s.undo.len()), (&record, steps));
    // No change makes no step.
    set(&mut s, json!({"start": 0})).unwrap();
    assert_eq!(s.undo.len(), steps);
}

/// A tag is added on a sheet, shows its row's revision or its own text, moves and is deleted, each
/// one step. A deleted row leaves it showing what it had. Inspect lists it, it saves and reads back.
#[test]
fn a_revision_tag_sits_on_a_sheet_and_shows_its_row() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let added = run(&mut s, TAG_ADD, json!({"row": row, "sheet": sheet, "at": [100.0, 50.0]}));
    let tag = added["tag"].as_str().unwrap().to_string();
    assert_eq!(
        added["tags"],
        json!([{"tag": tag, "row": row, "sheet": sheet, "at": [100.0, 50.0], "size_mm": 8.3, "shows": "1", "lost": false}]),
        "{added}"
    );
    assert_eq!(listed(&mut s)["tags"][0]["tag"], json!(tag));

    let edited = run(&mut s, TAG_EDIT, json!({"tag": tag, "set": {"at": [120.0, 60.0], "size_mm": 8.0, "text": "A"}}));
    assert_eq!(
        (&edited["tags"][0]["at"], &edited["tags"][0]["size_mm"], &edited["tags"][0]["shows"]),
        (&json!([120.0, 60.0]), &json!(8.0), &json!("A")),
        "{edited}"
    );
    let cleared = run(&mut s, TAG_EDIT, json!({"tag": tag, "set": {"text": null}}));
    assert_eq!(cleared["tags"][0]["shows"], json!("1"), "{cleared}");
    let steps = s.undo.len();
    run(&mut s, TAG_EDIT, json!({"tag": tag, "set": {"text": null}}));
    assert_eq!(s.undo.len(), steps, "nothing changed, no step");

    let d = s.drawing("test").unwrap().clone();
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), *d);

    let gone = run(&mut s, DELETE, json!({"row": row}));
    assert_eq!((&gone["tags"][0]["shows"], &gone["tags"][0]["lost"]), (&json!("1"), &json!(true)), "{gone}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(listed(&mut s)["tags"][0]["lost"], json!(false), "undo binds it again");

    let deleted = run(&mut s, TAG_DELETE, json!({"tag": tag}));
    assert_eq!(deleted.get("tags"), None, "{deleted}");
}

/// A sheet's delete counts its tags as what is on it and takes them with `contents: delete`; a tag
/// on another sheet stays. An unknown sheet, row or tag, and a place or size past the rules, are
/// refused with nothing changed.
#[test]
fn a_sheets_delete_takes_its_tags_and_hostile_tags_are_refused() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let second = s.execute("drawing.sheet.add", &json!({"name": "Other"})).unwrap()["sheet"].as_str().unwrap().to_string();
    let on_first = run(&mut s, TAG_ADD, json!({"row": row, "sheet": first, "at": [10.0, 10.0]}))["tag"].clone();
    let on_second = run(&mut s, TAG_ADD, json!({"row": row, "sheet": "Other", "at": [20.0, 20.0]}))["tag"].clone();
    // An edit moves a tag to another sheet, by name or id.
    let moved = run(&mut s, TAG_EDIT, json!({"tag": on_first, "set": {"sheet": "Other"}}));
    assert_eq!(moved["tags"][0]["sheet"], json!(second), "{moved}");
    run(&mut s, TAG_EDIT, json!({"tag": on_first, "set": {"sheet": first}}));

    let held = s.execute("drawing.sheet.delete", &json!({"sheet": second})).unwrap_err().to_string();
    assert!(held.contains("revision tag"), "{held}");
    s.execute("drawing.sheet.delete", &json!({"sheet": second, "contents": "delete"})).unwrap();
    let left = listed(&mut s);
    assert_eq!(left["tags"].as_array().map(Vec::len), Some(1));
    assert_eq!(left["tags"][0]["tag"], on_first);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(listed(&mut s)["tags"][1]["tag"], on_second, "undo brings it back");

    for bad in [
        json!({"row": "0000000000000", "sheet": first, "at": [0.0, 0.0]}),
        json!({"row": row, "sheet": "no such", "at": [0.0, 0.0]}),
        json!({"row": row, "sheet": first, "at": [1e300, 0.0]}),
        json!({"row": row, "sheet": first, "at": [0.0, 0.0], "size_mm": 0.5}),
        json!({"row": row, "sheet": first, "at": [0.0, 0.0], "size_mm": 51.0}),
        json!({"row": row, "sheet": first, "at": [0.0, 0.0], "text": "x\ny"}),
        json!({"row": row, "sheet": first}),
    ] {
        refused(&mut s, TAG_ADD, bad);
    }
    refused(&mut s, TAG_EDIT, json!({"tag": on_first, "set": {"sheet": "no such"}}));
    refused(&mut s, TAG_EDIT, json!({"tag": on_first, "set": {"at": [1e300, 0.0]}}));
    refused(&mut s, TAG_EDIT, json!({"tag": "0000000000000", "set": {"at": [0.0, 0.0]}}));
    refused(&mut s, TAG_DELETE, json!({"tag": "0000000000000"}));
}

/// A tag draws on its sheet as one revision tag group, its triangle and the revision it shows, and
/// the scene lists it as drawn. Its own text replaces the revision; a deleted row leaves it drawn as
/// it was; a tag too small for its text keeps its triangle and says why; a tag on another sheet is
/// in that sheet's scene only; a deleted tag leaves the scene.
#[test]
fn a_revision_tag_draws_on_its_sheet() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let tag = run(&mut s, TAG_ADD, json!({"row": row, "sheet": sheet, "at": [100.0, 50.0], "size_mm": 10.0}))["tag"].as_str().unwrap().to_string();
    let scene = |s: &mut Session, sheet: &str| {
        let reply = s.execute("drawing.scene", &json!({"sheet": sheet})).unwrap();
        let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
        reply
    };
    // Each revision tag group's object and the kinds of its items.
    let drawn = |reply: &Value| -> Vec<(Value, Vec<String>)> {
        let kinds = |g: &Value| g["items"].as_array().unwrap().iter().map(|i| i["kind"].as_str().unwrap().to_string()).collect();
        let groups = reply["scene"]["groups"].as_array().unwrap().iter().filter(|g| g["kind"] == "revision_tag");
        groups.map(|g| (g["object"].clone(), kinds(g))).collect()
    };
    // A paper scene names its groups' objects by number.
    let object = json!(s.drawing("test").unwrap().revisions.tags()[0].id);
    let shown = scene(&mut s, &sheet);
    assert_eq!(drawn(&shown), [(object.clone(), vec!["stroke".to_string(), "text".to_string()])], "{shown}");
    assert_eq!(shown["tags"], json!([{"tag": tag, "drawn": true}]));
    assert!(shown["objects"].as_array().unwrap().iter().any(|o| o["kind"] == "revision_tag" && o["object"] == json!(tag)));

    // Its own text, then its row deleted: drawn as it was.
    run(&mut s, TAG_EDIT, json!({"tag": tag, "set": {"text": "AB"}}));
    run(&mut s, DELETE, json!({"row": row}));
    let lost = scene(&mut s, &sheet);
    assert_eq!((drawn(&lost).len(), &lost["tags"]), (1, &json!([{"tag": tag, "drawn": true}])), "{lost}");

    // Too small for its text: its triangle alone, and why.
    run(&mut s, TAG_EDIT, json!({"tag": tag, "set": {"size_mm": 1.0}}));
    let small = scene(&mut s, &sheet);
    assert_eq!(drawn(&small), [(object, vec!["stroke".to_string()])], "{small}");
    assert!(small["tags"][0]["why"].as_str().is_some_and(|why| why.contains("at least")), "{small}");

    // On another sheet: only there.
    let other = s.execute("drawing.sheet.add", &json!({"name": "Other"})).unwrap()["sheet"].as_str().unwrap().to_string();
    run(&mut s, TAG_EDIT, json!({"tag": tag, "set": {"sheet": "Other", "size_mm": 10.0}}));
    assert!(drawn(&scene(&mut s, &sheet)).is_empty() && scene(&mut s, &sheet).get("tags").is_none());
    assert_eq!(drawn(&scene(&mut s, &other)).len(), 1);

    run(&mut s, TAG_DELETE, json!({"tag": tag}));
    assert!(drawn(&scene(&mut s, &other)).is_empty());
}

/// A 40 x 20 mm outline, its lower-left corner at `[x, y]`.
fn outline(x: f64, y: f64) -> Value {
    json!([[x, y], [x + 40.0, y], [x + 40.0, y + 20.0], [x, y + 20.0]])
}

/// The first corner of each arc of the scene's group for `cloud`, in order round it.
fn cloud_starts(reply: &Value, cloud: &Value) -> Vec<(f64, f64)> {
    let groups = reply["scene"]["groups"].as_array().unwrap();
    // A paper scene names its groups' objects by number.
    let object = json!(ids::decode(cloud.as_str().unwrap()).unwrap());
    let group = groups.iter().find(|g| g["object"] == object && g["kind"] == "revision_cloud").unwrap_or_else(|| panic!("{reply}"));
    let item = &group["items"][0];
    assert_eq!((&item["kind"], &item["closed"]), (&json!("stroke"), &json!(true)), "{item}");
    let start = |seg: &Value| {
        let (c, r, t) = (&seg["center"], seg["radius"].as_f64().unwrap(), seg["start"].as_f64().unwrap());
        (c[0].as_f64().unwrap() + r * t.cos(), c[1].as_f64().unwrap() + r * t.sin())
    };
    item["path"].as_array().unwrap().iter().map(start).collect()
}

/// A revision cloud on a sheet is listed, edited, saved, undone and deleted; a row's delete leaves
/// it showing the revision it had. Each command is one undo step, and an edit that changes nothing
/// is none.
#[test]
fn a_revision_cloud_sits_on_a_sheet_and_shows_its_row() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let steps = s.undo.len();
    let added = run(&mut s, CLOUD_ADD, json!({"row": row, "sheet": sheet, "points": outline(100.0, 50.0)}));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let cloud = added["cloud"].as_str().unwrap().to_string();
    assert_eq!(
        added["clouds"],
        json!([{"cloud": cloud, "row": row, "sheet": sheet, "points": outline(100.0, 50.0), "arc_mm": 10.0, "shows": "1", "lost": false}]),
        "{added}"
    );
    assert_eq!(listed(&mut s)["clouds"][0]["cloud"], json!(cloud));

    let edited = run(&mut s, CLOUD_EDIT, json!({"cloud": cloud, "set": {"points": outline(10.0, 10.0), "arc_mm": 5.0}}));
    assert_eq!((&edited["clouds"][0]["points"], &edited["clouds"][0]["arc_mm"]), (&outline(10.0, 10.0), &json!(5.0)), "{edited}");
    let steps = s.undo.len();
    run(&mut s, CLOUD_EDIT, json!({"cloud": cloud, "set": {"arc_mm": 5.0}}));
    assert_eq!(s.undo.len(), steps, "nothing changed, no step");

    let d = s.drawing("test").unwrap().clone();
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), *d);

    let gone = run(&mut s, DELETE, json!({"row": row}));
    assert_eq!(gone["clouds_lost"], json!([cloud]), "{gone}");
    assert_eq!((&gone["clouds"][0]["shows"], &gone["clouds"][0]["lost"]), (&json!("1"), &json!(true)), "{gone}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(listed(&mut s)["clouds"][0]["lost"], json!(false), "undo binds it again");

    let deleted = run(&mut s, CLOUD_DELETE, json!({"cloud": cloud}));
    assert_eq!(deleted.get("clouds"), None, "{deleted}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(listed(&mut s)["clouds"][0]["cloud"], json!(cloud), "undo brings it back");
}

/// A cloud on a sheet draws there, in the thin line after the sheet's tags and under the title
/// block, starting on its first corner; the scene lists it. A cloud in a view stands from the view's
/// centre: it moves with the view, and the view's delete takes it. A sheet's delete counts its
/// clouds and takes them with `contents: delete`.
#[test]
fn a_revision_cloud_draws_on_its_sheet_and_moves_with_its_view() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let on_sheet = run(&mut s, CLOUD_ADD, json!({"row": row, "sheet": sheet, "points": outline(100.0, 50.0)}))["cloud"].clone();
    let tag = run(&mut s, TAG_ADD, json!({"row": row, "sheet": sheet, "at": [300.0, 50.0]}))["tag"].clone();
    let scene = |s: &mut Session| s.execute("drawing.scene", &json!({"sheet": sheet})).unwrap();

    let reply = scene(&mut s);
    assert_eq!(reply["clouds"], json!([{"cloud": on_sheet, "drawn": true}]), "{reply}");
    assert_eq!(reply["tags"], json!([{"tag": tag, "drawn": true}]), "{reply}");
    let starts = cloud_starts(&reply, &on_sheet);
    assert_eq!(starts.len(), 12, "4 + 2 + 4 + 2 chords of 10 mm");
    for (k, (x, y)) in [(100.0, 50.0), (110.0, 50.0), (120.0, 50.0), (130.0, 50.0), (140.0, 50.0)].into_iter().enumerate() {
        assert!((starts[k].0 - x).abs() < 1e-9 && (starts[k].1 - y).abs() < 1e-9, "arc {k}: {:?}", starts[k]);
    }
    let groups = reply["scene"]["groups"].as_array().unwrap();
    let at = groups.iter().position(|g| g["kind"] == "revision_cloud").unwrap();
    assert_eq!(groups[at - 1]["kind"], "revision_tag", "the sheet's tags, then its clouds");
    assert_eq!(groups[at + 1]["kind"], "title_block", "the clouds go under the title block");
    assert!(reply["objects"].as_array().unwrap().iter().any(|o| o["object"] == on_sheet && o["kind"] == "revision_cloud"), "a hit finds it");

    let view = s.execute("drawing.view.base", &json!({"sheet": sheet, "position_mm": [200, 150]})).unwrap()["view"].clone();
    let in_view = run(&mut s, CLOUD_ADD, json!({"row": row, "view": view, "points": outline(-20.0, -10.0)}))["cloud"].clone();
    assert_eq!(listed(&mut s)["clouds"][1]["view"], view);
    run(&mut s, EDIT, json!({"row": row, "set": {"revision": "B"}}));
    assert_eq!(listed(&mut s)["clouds"][1]["shows"], "B", "it lists under revision B");
    assert_eq!(scene(&mut s)["clouds"][1], json!({"cloud": in_view, "drawn": true}));
    // The start is worked out from the arc's centre, radius and angle, so it is compared within 1e-9, as above.
    let near = |at: (f64, f64), want: (f64, f64)| (at.0 - want.0).abs() < 1e-9 && (at.1 - want.1).abs() < 1e-9;
    let first = |s: &mut Session| cloud_starts(&scene(s), &in_view)[0];
    let at = first(&mut s);
    assert!(near(at, (180.0, 140.0)), "from the view's centre: {at:?}");
    s.execute("drawing.view.edit", &json!({"view": view, "set": {"place": {"at": [230.0, 150.0]}}})).unwrap();
    let at = first(&mut s);
    assert!(near(at, (210.0, 140.0)), "moved with its view by 30 mm: {at:?}");

    let d = s.drawing("test").unwrap().clone();
    let pick = json!({"type": "drawing", "drawing": ids::encode(d.id), "object": view});
    s.execute("selection.delete", &json!({"items": [pick]})).unwrap();
    let left = listed(&mut s)["clouds"].clone();
    assert_eq!(left.as_array().map(Vec::len), Some(1), "{left}");
    assert_eq!(left[0]["cloud"], on_sheet);
    s.execute("edit.undo", &json!({})).unwrap();

    let other = s.execute("drawing.sheet.add", &json!({"name": "Other"})).unwrap()["sheet"].clone();
    let on_other = run(&mut s, CLOUD_ADD, json!({"row": row, "sheet": "Other", "points": outline(0.0, 0.0)}))["cloud"].clone();
    let held = s.execute("drawing.sheet.delete", &json!({"sheet": other})).unwrap_err().to_string();
    assert!(held.contains("revision cloud"), "{held}");
    s.execute("drawing.sheet.delete", &json!({"sheet": other, "contents": "delete"})).unwrap();
    let left: Vec<Value> = listed(&mut s)["clouds"].as_array().unwrap().iter().map(|c| c["cloud"].clone()).collect();
    assert_eq!(left, [on_sheet, in_view], "the other sheet's cloud {on_other} went with it");
}

/// What a cloud is on, its row and its outline are checked: each refusal leaves the drawing and
/// the undo steps as they were.
#[test]
fn hostile_revision_clouds_are_refused() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let cloud = run(&mut s, CLOUD_ADD, json!({"row": row, "sheet": sheet, "points": outline(0.0, 0.0)}))["cloud"].clone();
    for bad in [
        json!({"row": row, "points": outline(0.0, 0.0)}),
        json!({"row": row, "sheet": sheet, "view": "0000000000000", "points": outline(0.0, 0.0)}),
        json!({"row": row, "view": "0000000000000", "points": outline(0.0, 0.0)}),
        json!({"row": row, "view": ids::encode(12345), "points": outline(0.0, 0.0)}),
        json!({"row": row, "sheet": "no such", "points": outline(0.0, 0.0)}),
        json!({"row": "0000000000000", "sheet": sheet, "points": outline(0.0, 0.0)}),
        json!({"row": row, "sheet": sheet, "points": [[0.0, 0.0], [10.0, 0.0]]}),
        json!({"row": row, "sheet": sheet, "points": [[0.0, 0.0], [1e300, 0.0], [0.0, 10.0]]}),
        json!({"row": row, "sheet": sheet, "points": [[0.0, 0.0], [20.0, 20.0], [20.0, 0.0], [0.0, 30.0]]}),
        json!({"row": row, "sheet": sheet, "points": outline(0.0, 0.0), "arc_mm": 0.5}),
        json!({"row": row, "sheet": sheet, "points": outline(0.0, 0.0), "arc_mm": 51.0}),
        json!({"row": row, "sheet": sheet, "points": [[0.0, 0.0], [2600.0, 0.0], [2600.0, 2600.0], [0.0, 2600.0]], "arc_mm": 1.0}),
        json!({"row": row, "sheet": sheet}),
    ] {
        refused(&mut s, CLOUD_ADD, bad);
    }
    refused(&mut s, CLOUD_EDIT, json!({"cloud": cloud, "set": {"points": [[0.0, 0.0]]}}));
    refused(&mut s, CLOUD_EDIT, json!({"cloud": cloud, "set": {"arc_mm": -1.0}}));
    refused(&mut s, CLOUD_EDIT, json!({"cloud": "0000000000000", "set": {"arc_mm": 5.0}}));
    refused(&mut s, CLOUD_DELETE, json!({"cloud": "0000000000000"}));
    // 0 is never an id, so the cases above are refused before any lookup. Ids spelled right that
    // name nothing: the drawing's one row's and one cloud's id plus one.
    let next = |id: &str| ids::encode(ids::decode(id).unwrap().checked_add(1).unwrap_or(1));
    let (no_row, no_cloud) = (next(&row), next(cloud.as_str().unwrap()));
    let e = refused(&mut s, CLOUD_ADD, json!({"row": no_row, "sheet": sheet, "points": outline(0.0, 0.0)}));
    assert!(e.contains("no row has that id"), "{e}");
    for (id, p) in [(CLOUD_EDIT, json!({"cloud": no_cloud, "set": {"arc_mm": 5.0}})), (CLOUD_DELETE, json!({"cloud": no_cloud}))] {
        let e = refused(&mut s, id, p.clone());
        assert!(e.contains("no cloud has that id"), "{p}: {e}");
    }
}

/// A hostile value in each slot of each cloud command's parameters: never a panic, and the drawing
/// keeps its rules.
#[test]
fn hostile_cloud_params_never_panic() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let cloud = run(&mut s, CLOUD_ADD, json!({"row": row, "sheet": sheet, "points": outline(0.0, 0.0)}))["cloud"].clone();
    let add_slots = ["", "/row", "/sheet", "/points", "/points/0", "/points/0/0", "/arc_mm"];
    let set_slots = ["", "/cloud", "/set", "/set/points", "/set/points/2", "/set/points/2/1", "/set/arc_mm"];
    let calls = [
        (CLOUD_ADD, json!({"row": row, "sheet": sheet, "points": outline(0.0, 0.0), "arc_mm": 5.0}), &add_slots[..]),
        (CLOUD_ADD, json!({"row": row, "view": "0000000000001", "points": outline(0.0, 0.0)}), &["/view"][..]),
        (CLOUD_EDIT, json!({"cloud": cloud, "set": {"points": outline(0.0, 0.0), "arc_mm": 5.0}}), &set_slots[..]),
        (CLOUD_DELETE, json!({"cloud": cloud}), &["", "/cloud"][..]),
    ];
    let mut values = crate::tests::hostile_values();
    values.extend([Value::Array(vec![json!([1, 2]); 1000]), json!([1e308, 0]), json!("x".repeat(600))]);
    let mut internal = Vec::new();
    for (cmd, template, slots) in calls {
        for (slot, value) in slots.iter().flat_map(|slot| values.iter().map(move |value| (slot, value))) {
            let mut p = template.clone();
            if let Some(place) = p.pointer_mut(slot) {
                *place = value.clone();
            }
            let mut copy = s.scratch();
            if let Err(crate::EngineError::Internal(_, msg)) = copy.execute(cmd, &p) {
                internal.push(format!("{cmd} {p}: {msg}"));
            }
            copy.doc.drawings.iter().for_each(|d| d.validate().unwrap());
        }
    }
    assert!(internal.is_empty(), "cloud commands panicked:\n{}", internal.join("\n"));
}
