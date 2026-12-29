use solidcraft_derive::json;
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
    assert_eq!(record.table_rows(None, Default::default()).len(), 2, "but the table leaves it out");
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
    // A record holds at most 1000 rows. The other 999 go straight into the record: adding them one
    // command at a time answered each with every row so far, 500,000 rows in all (#25666).
    let mut d = (**s.drawing("test").unwrap()).clone();
    for _ in 1..solidcraft_geom::revision::MAX_ROWS {
        let id = d.allocate_id(&mut s.ids).unwrap();
        Arc::make_mut(&mut d.revisions).add(None, id).unwrap();
    }
    s.doc_mut().put_drawing(Arc::new(d));
    assert_eq!(listed(&mut s)["rows"].as_array().unwrap().len(), solidcraft_geom::revision::MAX_ROWS);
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

/// The ribbon's Add Drawing Revision (`drawing.revision`) adds a row as `drawing.revision.add` does:
/// the next revision, the texts given, one undo step.
#[test]
fn the_ribbons_add_drawing_revision_adds_a_row() {
    let mut s = drawing_session();
    let steps = s.undo.len();
    let reply = run(&mut s, "drawing.revision", json!({"set": {"description": "First issue", "designer": "RB", "date": "15/12/2026"}}));
    assert!(reply["row"].as_str().is_some(), "{reply}");
    assert_eq!(s.undo.len(), steps + 1);
    let shown = listed(&mut s);
    assert_eq!((revisions(&shown), shown["next"].as_str()), (vec!["1"], Some("2")), "{shown}");
    assert_eq!(shown["rows"][0]["description"], json!("First issue"), "{shown}");
}

/// Sets how the drawing's dates print.
fn dates_as(s: &mut Session, format: &str) {
    s.execute("drawing.set", &json!({"dates": format})).unwrap();
}

/// A row's date typed over in the drawing's format (#22084) is saved as a day, as a new row's is.
#[test]
fn a_date_edited_in_the_drawings_format_is_saved_as_a_day() {
    let mut s = drawing_session();
    dates_as(&mut s, "day_month_year_slash");
    let row = add(&mut s, json!({}));
    let edited = run(&mut s, EDIT, json!({"row": row, "set": {"date": "03/04/2026"}}));
    assert_eq!(edited["rows"][0]["date"], "2026-04-03");
}

/// A revision issued with a date in the drawing's format (#22084) is saved with a day.
#[test]
fn a_date_issued_in_the_drawings_format_is_saved_as_a_day() {
    let mut s = drawing_session();
    dates_as(&mut s, "month_day_year_slash");
    let issued = run(&mut s, REVISE, json!({"set": {"date": "03/04/2026"}}));
    assert_eq!(issued["rows"][0]["date"], "2026-03-04");
}

/// The revision table on the sheet prints a saved day in the drawing's format (#22084), and in the
/// new one when the format changes.
#[test]
fn the_revision_table_prints_its_dates_in_the_drawings_format() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let mut s = drawing_session();
    add(&mut s, json!({"date": "2026-04-03"}));
    s.execute("drawing.table.add", &json!({"sheet": "Sheet 1", "kind": "revision"})).unwrap();
    for (format, printed) in [("iso", "2026-04-03"), ("day_month_year_slash", "03/04/2026"), ("day_month_year_dot", "03.04.2026")] {
        dates_as(&mut s, format);
        let d = s.drawing("test").unwrap().clone();
        let scene = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap().scene;
        let table = scene.groups.iter().find(|g| g.kind == ObjectKind::RevisionTable).expect("the table is on the sheet");
        let texts: Vec<&str> =
            table.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.as_str()) } else { None }).collect();
        assert!(texts.contains(&printed), "{format}: {texts:?}");
    }
}

/// The texts of the revision table on the open drawing's first sheet.
fn printed(s: &Session) -> Vec<String> {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let d = s.drawing("test").unwrap().clone();
    let scene = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap().scene;
    let table = scene.groups.iter().find(|g| g.kind == ObjectKind::RevisionTable).expect("the table is on the sheet");
    table.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None }).collect()
}

/// A drawing saved before it had a date format (#22084) opens in the computer's: its rows keep their
/// dates and print them as they were typed, whichever order each is in, and a new date is kept as
/// typed too. Choosing a format shows the days saved in ISO's form in it, leaves the other texts as
/// they are, is one undo step, and is kept when the design is saved and opened again. A new drawing
/// is in ISO's.
#[test]
fn an_older_drawing_keeps_its_dates_until_a_format_is_chosen() {
    let folder = Folder::new("drawing-dates");
    let mut s = drawing_session();
    assert_eq!(s.execute("drawing.inspect", &json!({})).unwrap()["dates"], "iso", "a new drawing's");
    s.execute("drawing.table.add", &json!({"sheet": "Sheet 1", "kind": "revision"})).unwrap();
    let typed = ["21/12/2026", "12/21/2026", "2026-12-21", "TBC"];
    dates_as(&mut s, "computer");
    for date in typed {
        add(&mut s, json!({"date": date}));
    }
    // As a build just before the change saved it: no date format, drawing format 35, and the other
    // changes of drawing format 36 in its list, so this one alone runs as it opens.
    let mut saved: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
    saved.as_object_mut().unwrap().remove("dates");
    saved["format"] = json!("solidcraft-drawing/35");
    saved["format_pending"] = json!(["alternate-unit", "centre-lines-catch-up", "paper-text-messages", "start-alignment"]);
    let older = Drawing::from_json(&saved.to_string()).unwrap();
    assert_eq!(older.dates, DateFormat::Computer);
    s.doc_mut().put_drawing(Arc::new(older));

    let dates = |s: &mut Session| listed(s)["rows"].as_array().unwrap().iter().map(|row| row["date"].clone()).collect::<Vec<_>>();
    assert_eq!(dates(&mut s), typed, "as they were typed");
    let on_paper = printed(&s);
    assert!(typed.iter().all(|date| on_paper.iter().any(|text| text == date)), "{on_paper:?}");
    let row = add(&mut s, json!({"date": "01/02/2027"}));
    assert_eq!(dates(&mut s)[4], "01/02/2027", "still text");
    run(&mut s, DELETE, json!({"row": row}));

    let steps = s.undo.len();
    dates_as(&mut s, "day_month_year_dot");
    assert_eq!(s.undo.len(), steps + 1);
    assert_eq!(dates(&mut s), typed, "a row's date stays as saved");
    let on_paper = printed(&s);
    for text in ["21/12/2026", "12/21/2026", "21.12.2026", "TBC"] {
        assert!(on_paper.iter().any(|shown| shown == text), "{text}: {on_paper:?}");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap().dates, DateFormat::Computer, "undone");
    s.execute("edit.redo", &json!({})).unwrap();

    let id = ids::encode(s.drawing("test").unwrap().id);
    s.execute("file.save", &json!({"path": folder.path("dates.solidcraft")})).unwrap();
    let mut opened = Session::default();
    opened.execute("doc.open", &json!({"path": folder.path("dates.solidcraft")})).unwrap();
    opened.execute("drawing.open", &json!({"drawing": id})).unwrap();
    assert_eq!(opened.drawing("test").unwrap().dates, DateFormat::DayMonthYearDot, "saved and reopened");
    assert_eq!(dates(&mut opened), typed);
}

/// A date is read in the drawing's order when it can only mean one day, whatever separates it (#22084),
/// and kept as typed when it could mean two or none there, by each command that takes a row's texts,
/// whose warning names the form that is one day. One undo step, as any other.
#[test]
fn a_date_that_could_be_two_days_is_kept_as_typed_with_a_warning() {
    let mut s = drawing_session();
    let row = add(&mut s, json!({"date": "21/12/2026"}));
    assert_eq!(listed(&mut s)["rows"][0]["date"], "2026-12-21", "one day only");
    dates_as(&mut s, "day_month_year_slash");
    run(&mut s, EDIT, json!({"row": row, "set": {"date": "2.1.2027"}}));
    assert_eq!(listed(&mut s)["rows"][0]["date"], "2027-01-02", "in the drawing's order");
    dates_as(&mut s, "iso");
    let set = json!({"date": "02/12/2026"});
    for (id, p) in [
        (ADD, json!({"set": set})),
        ("drawing.revision", json!({"set": set})),
        (REVISE, json!({"set": set})),
        (EDIT, json!({"row": row, "set": set})),
        ("drawing.revision_table", json!({"sheet": "Sheet 1", "first": set})),
    ] {
        // Revision Table's first row is only for a drawing with none.
        if id == "drawing.revision_table" {
            run(&mut s, DELETE, json!({"row": row}));
        }
        let steps = s.undo.len();
        let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        let warnings = reply["warnings"].as_array().cloned().unwrap_or_default();
        let [why] = &warnings[..] else { panic!("{id}: one warning: {reply}") };
        let why = why.as_str().unwrap();
        assert!(why.contains("02/12/2026") && why.contains("YYYY-MM-DD"), "{id}: {why}");
        assert_eq!(s.undo.len(), steps + 1, "{id}");
        assert_eq!(s.drawing("test").unwrap().revisions.rows().last().unwrap().date, "02/12/2026", "{id}");
        s.execute("edit.undo", &json!({})).unwrap();
    }
}
