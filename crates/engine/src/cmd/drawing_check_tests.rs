use std::path::PathBuf;
use std::sync::Arc;

use solidcraft_derive::json;
use solidcraft_doc::naming;
use solidcraft_geom::cell::{Content, Format, Part, Source};
use solidcraft_geom::title_block::{CellKind, default_block};

use super::*;
use crate::drawing_scene::tests::{front_and_top, reopened, with_the_model};
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// `drawing.check`'s reply, held to its schema, its findings in sheet order, then by the id of the
/// record each names.
fn checked(s: &mut Session, p: Value) -> Value {
    let reply = run(s, CHECK, p);
    let schema = output_schema_for::<CheckResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let sheets: Vec<String> = s.drawing("test").unwrap().sheets.iter().map(|sheet| ids::encode(sheet.id)).collect();
    let key = |f: &Value| (sheets.iter().position(|id| f["sheet"] == json!(id)).unwrap(), id(&f["object"]["id"]));
    let keys: Vec<_> = reply["findings"].as_array().unwrap().iter().map(key).collect();
    assert!(keys.is_sorted(), "{reply}");
    reply
}

#[test]
fn a_shaded_view_reports_the_part_it_could_not_tessellate() {
    for mixed in [true, false] {
        let (mut s, sheet, view) = crate::drawing_scene::tests::shaded_with_failed_part(mixed);
        let reply = checked(&mut s, json!({"sheet": ids::encode(sheet)}));
        assert_eq!(of_kind(&reply, "failed"), [named("view", &json!(ids::encode(view)))], "{reply}");
        let failure = reply["findings"].as_array().unwrap().iter().find(|f| f["kind"] == "failed").unwrap();
        let why = failure["why"].as_str().unwrap();
        assert!(why.contains("Broken") && why.contains("missing boss boundary"), "{why}");
    }
}

/// Each finding as (kind, the kind of what it names, its id), sorted.
fn found(reply: &Value) -> Vec<(String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let one = |f: &Value| (text(&f["kind"]), text(&f["object"]["kind"]), text(&f["object"]["id"]));
    let mut all: Vec<_> = reply["findings"].as_array().unwrap().iter().map(one).collect();
    all.sort();
    all
}

/// What the findings of `kind` name, as (kind of record, id), sorted.
fn of_kind(reply: &Value, kind: &str) -> Vec<(String, String)> {
    found(reply).into_iter().filter(|(k, ..)| k == kind).map(|(_, what, id)| (what, id)).collect()
}

fn named(what: &str, id: &Value) -> (String, String) {
    (what.to_string(), id.as_str().unwrap().to_string())
}

fn id(v: &Value) -> u64 {
    ids::decode(v.as_str().unwrap()).unwrap()
}

/// A folder of this test's own.
fn folder(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-drawing-check-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A plate 100 x 60 x 10 mm from the origin, called Plate, with a 2 mm chamfer on its top front
/// edge: the session and the chamfer's feature.
fn plate() -> (Session, Value) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    let chamfer = run(&mut s, "solid.chamfer", json!({"edges": [[50, 0, 10]], "distance": 2, "body": "Plate"}))["feature"].clone();
    (s, chamfer)
}

/// A drawing of `s`'s design, open, its first sheet documenting the design, with a title block of
/// two fields, the component's name and its part number (which the design doesn't have), and text
/// in every other cell, with nothing typed over any (a new sheet's template types its tolerances
/// note over one); and a front view at 1:1. The sheet and the view.
fn drawn(s: &mut Session) -> (u64, u64) {
    drawn_with(s, ["name", "part_number"])
}

/// [`drawn`], the block's first two text cells reading the component's fields `keys`.
fn drawn_with(s: &mut Session, keys: [&str; 2]) -> (u64, u64) {
    let sheet = id(&run(s, "drawing.create", json!({}))["sheets"][0]["id"]);
    let mut block = default_block();
    let mut fields = keys.map(|key| (Source::Component, key)).into_iter();
    for cell in &mut block.cells {
        if let CellKind::Text(text) = &mut cell.kind {
            text.content = Content(vec![match fields.next() {
                Some((source, key)) => Part::Field { source, key: key.into(), format: Format::default() },
                None => Part::Text("Filled".into()),
            }]);
        }
    }
    let design = ids::encode(s.drawing("test").unwrap().sources[0].id);
    let set = json!({"sheet": ids::encode(sheet), "title_block": block, "title_block_overrides": null, "documents": {"source": design}});
    run(s, "drawing.sheet.set", set);
    let view = id(&run(s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "scale": "1:1"}))["view"]);
    (sheet, view)
}

/// The names of the block's first two text cells: the name field's and the part number field's.
fn field_cells(s: &Session) -> [String; 2] {
    let block = s.drawing("test").unwrap().sheets[0].title_block.clone().unwrap();
    let mut texts = block.cells.iter().filter(|c| matches!(c.kind, CellKind::Text(_))).map(|c| c.name.clone());
    [texts.next().unwrap(), texts.next().unwrap()]
}

/// A length dimension on `view` of the edge through `point`.
fn length(s: &mut Session, view: u64, point: [f64; 3]) -> Value {
    run(s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": {"length": {"edge": point}}}))["dimension"].clone()
}

/// The issue's case: a drawing with one lost dimension and an empty part number field lists both,
/// and nothing else. Before the chamfer is deleted only the field is listed: a part drawing with
/// no parts list lists no row without a balloon.
#[test]
fn a_lost_dimension_and_an_empty_part_number_are_listed_and_nothing_else() {
    let (mut s, chamfer) = plate();
    let (sheet, view) = drawn(&mut s);
    let width = length(&mut s, view, [50.0, 0.0, 0.0]);
    let on_chamfer = length(&mut s, view, [50.0, 0.0, 8.0]);
    let reply = checked(&mut s, json!({}));
    let block = ("empty_field".to_string(), "title_block".to_string(), ids::encode(sheet));
    assert_eq!(found(&reply), std::slice::from_ref(&block), "{reply}");
    let field = &reply["findings"][0];
    let [_, part_number] = field_cells(&s);
    let expected = (json!(part_number), json!("component.part_number"), json!(ids::encode(sheet)));
    assert_eq!((field["cell"].clone(), field["field"].clone(), field["sheet"].clone()), expected, "{reply}");
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": chamfer}));
    });
    let reply = checked(&mut s, json!({}));
    let lost = ("lost".to_string(), "dimension".to_string(), on_chamfer.as_str().unwrap().to_string());
    let mut both = vec![block, lost];
    both.sort();
    assert_eq!(found(&reply), both, "{reply}");
    assert_eq!(reply["counts"], json!([{"kind": "lost", "count": 1}, {"kind": "empty_field", "count": 1}]), "{reply}");
    assert!(reply["findings"].as_array().unwrap().iter().all(|f| !f["why"].as_str().unwrap().is_empty()), "{reply}");
    // Coverage is its own list. The lost dimension named the chamfer, which is gone, so it covers
    // nothing; the other covers the plate.
    let plate = s.doc.features[0].id;
    assert_eq!(coverage(&reply), [(plate, "covered".to_string(), vec![named("dimension", &width)])], "{reply}");
    assert_eq!(reply["coverage_counts"], json!([{"state": "covered", "count": 1}]), "{reply}");
}

/// A title block's sheet metal fields on a part that isn't sheet metal are listed as empty, each by
/// its key; on a sheet metal part they read the sheet and nothing is listed.
#[test]
fn sheet_metal_fields_are_empty_on_a_part_that_isnt_sheet_metal() {
    let (mut s, _) = plate();
    let (sheet, _) = drawn_with(&mut s, ["thickness", "sheet_rule"]);
    let reply = checked(&mut s, json!({}));
    let on = json!(ids::encode(sheet));
    let mut empty: Vec<String> = reply["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "empty_field" && f["sheet"] == on)
        .map(|f| f["field"].as_str().unwrap().to_string())
        .collect();
    empty.sort();
    assert_eq!(empty, ["component.sheet_rule", "component.thickness"], "{reply}");
    // A 100 x 60 base flange of the default rule: both read, so neither is listed.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    drawn_with(&mut s, ["thickness", "sheet_rule"]);
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "empty_field").is_empty(), "{reply}");
}

/// Typed text over a value hides it; typed into an empty field, it fills it and is no finding. A
/// dimension whose text is typed over hides its value too, and one on a suppressed feature is
/// listed so.
#[test]
fn overrides_and_suppressed_references_are_listed() {
    let (mut s, chamfer) = plate();
    let (sheet, view) = drawn(&mut s);
    let width = length(&mut s, view, [50.0, 0.0, 0.0]);
    let on_chamfer = length(&mut s, view, [50.0, 0.0, 8.0]);
    let [name, part_number] = field_cells(&s);
    let typed = json!({name.clone(): "Typed name", part_number: "PN-7"});
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block_overrides": typed}));
    run(&mut s, "drawing.dimension.edit", json!({"dimension": width, "set": {"override_text": "SEE NOTE"}}));
    with_the_model(&mut s, |s| {
        run(s, "timeline.suppress", json!({"feature": chamfer, "suppressed": true}));
    });
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "overridden"), [named("dimension", &width), named("title_block", &json!(ids::encode(sheet)))], "{reply}");
    assert_eq!(of_kind(&reply, "suppressed"), [named("dimension", &on_chamfer)], "{reply}");
    assert_eq!(found(&reply).len(), 3, "nothing else: {reply}");
    let cell = reply["findings"].as_array().unwrap().iter().find(|f| f["object"]["kind"] == "title_block").unwrap()["cell"].clone();
    assert_eq!(cell, json!(name));
}

/// A deferred drawing whose model moved on lists its view and dimension as out of date.
#[test]
fn a_held_view_and_its_dimension_are_out_of_date() {
    let (mut s, _) = plate();
    let (_, view) = drawn(&mut s);
    let width = length(&mut s, view, [50.0, 0.0, 0.0]);
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    assert!(of_kind(&checked(&mut s, json!({})), "out_of_date").is_empty());
    with_the_model(&mut s, |s| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
    });
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("dimension", &width), named("view", &json!(ids::encode(view)))];
    expected.sort();
    assert_eq!(of_kind(&reply, "out_of_date"), expected, "{reply}");
}

/// A deferred drawing whose model moved on lists a sketch drawn on its sheet and a fill of it as out
/// of date, each by its own kind, beside the view: a held drawing solves no sketch and paints no fill
/// again, so the sheet shows them as they last were.
#[test]
fn a_held_sheets_sketch_and_fill_are_out_of_date_by_their_kinds() {
    let (mut s, _) = plate();
    let (sheet, view) = drawn(&mut s);
    let sketch = run(&mut s, "drawing.sketch.create", json!({"owner": ids::encode(sheet)}))["sketch"].clone();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, 10], "p1": [55, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let boundary = run(&mut s, "drawing.fill.profiles", json!({"sketch": sketch}))["fill_profiles"]["boundaries"][0].clone();
    let filled = run(&mut s, "drawing.sketch.fill", json!({"sketch": sketch, "boundary": boundary, "paint": {"kind": "solid"}}));
    let fill = filled["fills"][0]["fill"].clone();
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    assert!(of_kind(&checked(&mut s, json!({})), "out_of_date").is_empty());
    // The check beside the window runs on a copy: it too finds an unchanged sketch and fill up to date.
    let beside = checked(&mut s.scratch_as_shown(), json!({}));
    assert!(of_kind(&beside, "out_of_date").is_empty(), "{beside}");
    // Once the drawing has been closed for a model change and opened again, the copy still answers as
    // the window does.
    with_the_model(&mut s, |s| {
        run(s, "body.rename", json!({"body": "Plate", "name": "Base plate"}));
    });
    let window = checked(&mut s, json!({}));
    let beside = checked(&mut s.scratch_as_shown(), json!({}));
    assert!(of_kind(&window, "out_of_date").contains(&named("view", &json!(ids::encode(view)))), "{window}");
    assert_eq!(of_kind(&beside, "out_of_date"), of_kind(&window, "out_of_date"), "{beside}");
    with_the_model(&mut s, |s| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
    });
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("fill", &fill), named("sketch", &sketch), named("view", &json!(ids::encode(view)))];
    expected.sort();
    assert_eq!(of_kind(&reply, "out_of_date"), expected, "{reply}");
}

/// A deferred drawing whose model moved on lists a note on its view as out of date, as a note, beside
/// the view and its dimension, each by the kind the sheet listed it as; a note on the sheet reads no
/// model, so it is never listed.
#[test]
fn a_held_views_note_is_out_of_date_as_a_note() {
    let (mut s, _) = plate();
    let (sheet, view) = drawn(&mut s);
    let width = length(&mut s, view, [50.0, 0.0, 0.0]);
    let note = note_on(&mut s, view, [50.0, 0.0, 8.0]);
    run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [20, 20], "content": "General"}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    assert!(of_kind(&checked(&mut s, json!({})), "out_of_date").is_empty());
    with_the_model(&mut s, |s| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
    });
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("dimension", &width), named("note", &note), named("view", &json!(ids::encode(view)))];
    expected.sort();
    assert_eq!(of_kind(&reply, "out_of_date"), expected, "{reply}");
}

/// A deferred drawing is checked as its sheet shows the model: a bar added since it was drawn neither
/// pushes the held view off its sheet nor is drawn by it, until the drawing is updated.
#[test]
fn a_held_sheet_is_checked_as_it_shows_the_model() {
    let (mut s, _) = plate();
    let (_, view) = drawn(&mut s);
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    with_the_model(&mut s, |s| {
        run(s, "solid.box", json!({"length": 900, "width": 10, "height": 10, "corner": [0, 80, 0], "body_name": "Bar", "operation": "new"}));
    });
    let bar = s.doc.features.last().unwrap().id;
    let view = json!(ids::encode(view));
    let held = checked(&mut s, json!({}));
    assert_eq!(of_kind(&held, "out_of_date"), [named("view", &view)], "{held}");
    assert!(of_kind(&held, "outside_sheet").is_empty(), "{held}");
    assert_eq!(coverage_of(&held, bar)["state"], json!("not_applicable"), "{held}");
    run(&mut s, "drawing.update", json!({}));
    let now = checked(&mut s, json!({}));
    assert_eq!(of_kind(&now, "outside_sheet"), [named("view", &view)], "{now}");
    assert_eq!(coverage_of(&now, bar)["state"], json!("not_covered"), "{now}");
}

/// A section view whose saved cutting line a model change leaves off its part shows the part uncut,
/// and is listed with why until the line crosses it again.
#[test]
fn a_section_line_the_part_has_left_is_listed() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 60, "height": 10, "body_name": "Plate"}));
    let sheet = run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}))["sheets"][0]["id"].clone();
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 100]}));
    let line = json!({"kind": "full", "points": [[80, -10], [80, 70]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [300.0, 200.0]}}))["view"].clone();
    let listed = |s: &mut Session| of_kind(&checked(s, json!({})), "failed");
    assert!(listed(&mut s).is_empty(), "{}", checked(&mut s, json!({})));
    with_the_model(&mut s, |s| {
        run(s, "parameters.change", json!({"name": "L", "expression": "50 mm"}));
    });
    assert_eq!(listed(&mut s), [named("view", &section)]);
    let reply = checked(&mut s, json!({}));
    assert!(reply.to_string().contains("the cutting line doesn't cross any part of the parent view"), "{reply}");
    with_the_model(&mut s, |s| {
        run(s, "parameters.change", json!({"name": "L", "expression": "100 mm"}));
    });
    assert!(listed(&mut s).is_empty(), "{}", checked(&mut s, json!({})));
}

/// A detail view whose region a model change leaves round empty paper is listed, with its border or
/// without: on the sheet only its label shows that anything should be there.
#[test]
fn a_detail_view_the_part_has_left_is_listed() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 60, "height": 10, "body_name": "Plate"}));
    let sheet = run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}))["sheets"][0]["id"].clone();
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 100]}));
    // Round the middle of the plate's far end.
    let boundary = json!({"circle": {"centre": [100, 30], "radius": 4}});
    let detail =
        run(&mut s, "drawing.view.detail", json!({"parent": top["view"], "boundary": boundary, "place": {"at": [300.0, 200.0]}}))["view"].clone();
    let listed = |s: &mut Session| of_kind(&checked(s, json!({})), "failed");
    assert!(listed(&mut s).is_empty(), "{}", checked(&mut s, json!({})));
    with_the_model(&mut s, |s| {
        run(s, "parameters.change", json!({"name": "L", "expression": "50 mm"}));
    });
    assert_eq!(listed(&mut s), [named("view", &detail)]);
    let reply = checked(&mut s, json!({}));
    assert!(reply.to_string().contains("the detail's region shows nothing of its parent view"), "{reply}");
    run(&mut s, "drawing.view.edit", json!({"view": detail, "set": {"border": true}}));
    assert_eq!(listed(&mut s), [named("view", &detail)]);
    with_the_model(&mut s, |s| {
        run(s, "parameters.change", json!({"name": "L", "expression": "100 mm"}));
    });
    assert!(listed(&mut s).is_empty(), "{}", checked(&mut s, json!({})));
}

/// A cutting line can cross a round part's box and miss the part: that is listed too.
#[test]
fn a_section_line_beside_a_round_part_is_listed() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "20 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": "R", "height": 10, "body_name": "Disc"}));
    let sheet = run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}))["sheets"][0]["id"].clone();
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 100]}));
    let line = json!({"kind": "full", "points": [[-15, 30], [30, -15]], "arrows": "right"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [300.0, 200.0]}}))["view"].clone();
    let listed = |s: &mut Session| of_kind(&checked(s, json!({})), "failed");
    assert!(listed(&mut s).is_empty(), "{}", checked(&mut s, json!({})));
    with_the_model(&mut s, |s| {
        run(s, "parameters.change", json!({"name": "R", "expression": "10 mm"}));
    });
    assert_eq!(listed(&mut s), [named("view", &section)]);
    with_the_model(&mut s, |s| {
        run(s, "parameters.change", json!({"name": "R", "expression": "20 mm"}));
    });
    assert!(listed(&mut s).is_empty(), "{}", checked(&mut s, json!({})));
}

/// A 100 x 60 x 10 mm plate, with length L, and front and left views separated by the default
/// 20 mm gap. Both views fit on A3 even after their scale doubles.
fn plate_views() -> (Session, Value, Value) {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 60, "height": 10, "body_name": "Plate"}));
    let sheet = run(&mut s, "drawing.create", json!({"projection": "first", "omit_first_sheet_title_block": true}))["sheets"][0]["id"].clone();
    let front = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "position_mm": [250, 180], "scale": "1:1"}))["view"].clone();
    let left = run(&mut s, "drawing.view.projected", json!({"parent": front, "side": "left"}))["view"].clone();
    (s, front, left)
}

/// Each sheet says what it holds of the record limit and what each view's lines count, so a sheet
/// near the limit is seen before an export refuses it (#28280).
#[test]
fn each_sheet_reports_its_records_against_the_limit() {
    let (mut s, front, left) = plate_views();
    let empty = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let reply = checked(&mut s, json!({}));
    let sheets = reply["records"].as_array().unwrap();
    assert_eq!(sheets.len(), 2, "{reply}");
    assert_eq!((&sheets[1]["sheet"], sheets[1]["views"].as_array().map(Vec::len)), (&empty, Some(0)), "{reply}");
    let limit = solidcraft_geom::paper::MAX_RECORDS as u64;
    assert!(sheets.iter().all(|sheet| sheet["limit"] == json!(limit)), "{reply}");
    let views = sheets[0]["views"].as_array().unwrap();
    // A sheet's views come in id order, and ids are random, so the two views are compared as a set.
    let mut listed: Vec<_> = views.iter().map(|v| v["view"].as_str().unwrap()).collect();
    let mut placed = [front.as_str().unwrap(), left.as_str().unwrap()];
    listed.sort_unstable();
    placed.sort_unstable();
    assert_eq!(listed, placed, "{reply}");
    let of = |v: &Value| v["records"].as_u64().unwrap();
    // A view's group, and at least the four lines of the plate's outline with their stroke.
    assert!(views.iter().all(|v| of(v) >= 6), "{reply}");
    // The sheet holds its views and its border besides; a sheet with no view still holds its border.
    assert!(of(&sheets[0]) > views.iter().map(of).sum::<u64>() && of(&sheets[0]) < limit, "{reply}");
    assert!(of(&sheets[1]) > 0, "{reply}");
    // One sheet asked for is one sheet reported.
    let one = checked(&mut s, json!({"sheet": empty}));
    assert_eq!(one["records"], json!([sheets[1]]), "{one}");
}

/// Change the plate's length in the model, then reopen its drawing.
fn change_plate_length(s: &mut Session, expression: &str) {
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(s, "drawing.close", json!({}));
    run(s, "parameters.change", json!({"name": "L", "expression": expression}));
    run(s, "drawing.open", json!({"drawing": drawing}));
}

/// A scale change can use up the default gap without leaving the sheet (#19881). Check lists
/// both views, without changing the drawing or its manually placed centres.
#[test]
fn overlapping_views_after_a_scale_change_are_listed_without_moving_them() {
    let (mut s, front, left) = plate_views();
    assert!(of_kind(&checked(&mut s, json!({})), "overlapping_views").is_empty());
    let edit = run(&mut s, "drawing.view.edit", json!({"view": front, "set": {"scale": "2:1"}}));
    assert!(edit["outside"].as_array().is_none_or(Vec::is_empty), "{edit}");
    let boundary = |s: &mut Session, view: &Value| run(s, "drawing.view.inspect", json!({"view": view}))["boundary_mm"].clone();
    assert_eq!(boundary(&mut s, &front), json!({"min": [150.0, 170.0], "max": [350.0, 190.0]}));
    assert_eq!(boundary(&mut s, &left), json!({"min": [90.0, 170.0], "max": [210.0, 190.0]}));
    let drawing = s.drawing("test").unwrap().clone();
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("view", &front), named("view", &left)];
    expected.sort();
    assert_eq!(of_kind(&reply, "overlapping_views"), expected, "{reply}");
    assert_eq!(reply["counts"], json!([{"kind": "overlapping_views", "count": 2}]), "{reply}");
    assert_eq!(checked(&mut s, json!({})), reply);
    assert_eq!(s.drawing("test").unwrap().as_ref(), drawing.as_ref());
}

#[test]
fn overlapping_views_are_check_only_and_keep_export_and_print_warnings() {
    let (mut s, front, left) = plate_views();
    run(&mut s, "drawing.view.edit", json!({"view": front, "set": {"scale": "2:1"}}));
    let sheet = ids::encode(s.drawing(CHECK).unwrap().sheets[0].id);
    let mut expected = vec![named("view", &front), named("view", &left)];
    expected.sort();
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "overlapping_views"), expected, "{reply}");
    assert!(of_kind(&reply, "outside_sheet").is_empty(), "{reply}");

    let export = run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "svg"}));
    assert!(export["svg"].as_str().is_some_and(|svg| svg.contains("<svg")), "{export}");
    assert!(export.get("outside_sheet").is_none(), "{export}");
    let printed = crate::cmd::drawing_export::print_pdf(&mut s).unwrap();
    assert!(printed.bytes.starts_with(b"%PDF-"));
    assert!(printed.outside_sheet.is_empty(), "{:?}", printed.outside_sheet);

    // A real paper-edge warning must survive; only the overlap diagnostic is Check-only.
    let note = run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": [1000, 20], "content": "Margin"}))["note"].clone();
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "overlapping_views"), expected, "{reply}");
    assert_eq!(of_kind(&reply, "outside_sheet"), [named("note", &note)], "{reply}");
    let outside = Value::Array(reply["findings"].as_array().unwrap().iter().filter(|finding| finding["kind"] == "outside_sheet").cloned().collect());
    let export = run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "svg"}));
    assert!(export["svg"].as_str().is_some_and(|svg| svg.contains("<svg")), "{export}");
    assert_eq!(export["outside_sheet"], outside, "{export}");
    let printed = crate::cmd::drawing_export::print_pdf(&mut s).unwrap();
    assert!(printed.bytes.starts_with(b"%PDF-"));
    assert_eq!(serde_json::to_value(&printed.outside_sheet).unwrap(), outside);
}

/// A revolved section lies over its parent view on purpose (#37702), so the two are not listed as
/// overlapping, nor is a dimension of either as lying over the other. A removed one put over a view is,
/// as any view would be.
#[test]
fn a_revolved_section_over_its_parent_is_no_overlap() {
    let (mut s, front, _) = plate_views();
    let line = json!({"kind": "full", "points": [[50, -10], [50, 20]], "arrows": "right"});
    let revolved = run(&mut s, "drawing.view.section", json!({"parent": front, "line": line, "cut_only": "revolved"}));
    // The front view is 200..300 mm across on the sheet, the section 220..280. The plate's end is
    // dimensioned at 250, through the section, and the section's height at 290, through the front view.
    let of_end = json!({"view": front, "kind": {"length": {"edge": [0, 0, 5]}}, "offset_mm": -50});
    let of_height = json!({"view": revolved["view"], "kind": {"overall": {"body": "Plate", "direction": "vertical"}}, "offset_mm": -10});
    for (dimension, at) in [(of_end, 250.0), (of_height, 290.0)] {
        let reply = run(&mut s, "drawing.dimension.add", dimension);
        let across = reply["layout"]["dimension_lines"][0][0][0].as_f64().unwrap();
        assert!((across - at).abs() < 1e-9, "{reply}");
    }
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "overlapping_views").is_empty(), "{reply}");
    let over = json!({"parent": front, "line": line, "cut_only": "removed", "place": {"at": [250, 180]}});
    let removed = run(&mut s, "drawing.view.section", over)["view"].clone();
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "overlapping_views").contains(&named("view", &removed)), "{reply}");
}

/// Moving the views apart restores a 10 mm gap at 2:1. Growing L by 20 mm then grows the front
/// view by 40 paper mm, closing that gap and overlapping the left view by 10 mm (#19881).
#[test]
fn overlapping_views_after_a_model_edit_are_listed() {
    let (mut s, front, left) = plate_views();
    run(&mut s, "drawing.view.edit", json!({"view": front, "set": {"scale": "2:1"}}));
    run(&mut s, "drawing.view.move", json!({"view": left, "to_mm": [80, 180]}));
    assert!(of_kind(&checked(&mut s, json!({})), "overlapping_views").is_empty());
    change_plate_length(&mut s, "120 mm");
    let boundary = |s: &mut Session, view: &Value| run(s, "drawing.view.inspect", json!({"view": view}))["boundary_mm"].clone();
    assert_eq!(boundary(&mut s, &front), json!({"min": [130.0, 170.0], "max": [370.0, 190.0]}));
    assert_eq!(boundary(&mut s, &left), json!({"min": [20.0, 170.0], "max": [140.0, 190.0]}));
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("view", &front), named("view", &left)];
    expected.sort();
    assert_eq!(of_kind(&reply, "overlapping_views"), expected, "{reply}");
    assert!(of_kind(&reply, "outside_sheet").is_empty(), "{reply}");
}

/// The front boundary is [200, 300] x [175, 185]; the left view is 60 x 10 mm. A gap, an
/// edge contact, and a corner contact are clear. An area shared with two peers lists each view
/// once, with its peers in numeric id order, regardless of the scene objects' order.
#[test]
fn overlapping_views_exclude_contact_and_report_each_view_once_in_order() {
    let (mut s, front, left) = plate_views();
    for at in [[150, 180], [170, 180], [170, 190], [250, 190], [250, 200]] {
        run(&mut s, "drawing.view.move", json!({"view": left, "to_mm": at, "break_alignment": true}));
        let reply = checked(&mut s, json!({}));
        assert!(of_kind(&reply, "overlapping_views").is_empty(), "{at:?}: {reply}");
    }
    run(&mut s, "drawing.view.move", json!({"view": left, "to_mm": [230, 180]}));
    let third = run(&mut s, "drawing.view.projected", json!({"parent": front, "side": "right", "place": {"at": [250, 180]}}))["view"].clone();
    let drawing = s.drawing("test").unwrap().clone();
    let sheet_id = drawing.sheets[0].id;
    let sheet = ids::encode(sheet_id);
    let mut views = [front, left, third];
    views.sort_by_key(id);
    let reply = checked(&mut s, json!({}));
    let expected: Vec<_> = views
        .iter()
        .map(|view| {
            let peers: Vec<_> = views.iter().filter(|peer| *peer != view).map(|peer| peer.as_str().unwrap()).collect();
            json!({"kind": "overlapping_views", "sheet": sheet, "object": {"kind": "view", "id": view},
               "why": format!("its boundary overlaps views: {}", peers.join(", "))})
        })
        .collect();
    assert_eq!(reply["findings"], json!(expected), "{reply}");
    assert_eq!(reply["counts"], json!([{"kind": "overlapping_views", "count": 3}]), "{reply}");
    assert_eq!(checked(&mut s, json!({"sheet": sheet}))["findings"], reply["findings"]);
    assert_eq!(s.drawing("test").unwrap().as_ref(), drawing.as_ref());
    let mut shown = crate::drawing_scene::as_shown(&mut s, &drawing, sheet_id).unwrap();
    shown.objects.reverse();
    assert_eq!(serde_json::to_value(on_sheet(&drawing, sheet_id, shown).unwrap()).unwrap(), reply["findings"]);
    assert_eq!(checked(&mut s, json!({})), reply);
    run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
    run(&mut s, "drawing.view.base", json!({"sheet": "Other", "position_mm": [250, 180], "scale": "1:1"}));
    assert!(of_kind(&checked(&mut s, json!({"sheet": "Other"})), "overlapping_views").is_empty());
    assert_eq!(of_kind(&checked(&mut s, json!({})), "overlapping_views").len(), 3);
}

/// A held drawing still shows the separated views until Update draws the larger plate.
#[test]
fn overlapping_views_are_checked_as_the_deferred_sheet_shows_them() {
    let (mut s, front, left) = plate_views();
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    change_plate_length(&mut s, "160 mm");
    let held = checked(&mut s, json!({}));
    assert!(of_kind(&held, "overlapping_views").is_empty(), "{held}");
    assert_eq!(of_kind(&held, "out_of_date").len(), 2, "{held}");
    run(&mut s, "drawing.update", json!({}));
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("view", &front), named("view", &left)];
    expected.sort();
    assert_eq!(of_kind(&reply, "overlapping_views"), expected, "{reply}");
}

/// A view of a design with nothing to draw shows nothing: its one box, drawn, then suppressed (a
/// drawing of an empty design isn't made at all).
#[test]
fn a_view_with_nothing_to_measure_is_listed() {
    let mut s = Session::default();
    let block = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}))["feature"].clone();
    let sheet = run(&mut s, "drawing.create", json!({}))["sheets"][0]["id"].clone();
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:1"}))["view"].clone();
    with_the_model(&mut s, |s| {
        run(s, "timeline.suppress", json!({"feature": block, "suppressed": true}));
    });
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "nothing_shown"), [named("view", &view)], "{reply}");
}

/// A view of a configuration row the design no longer has shows nothing, and nor do the views that
/// follow it: each is listed, saying why (#13048).
#[test]
fn a_view_of_a_deleted_configuration_row_is_listed() {
    let (mut s, _, [front, top], _) = crate::drawing_scene::tests::configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    with_the_model(&mut s, |s| {
        run(s, "config.row", json!({"name": "Long", "delete": true}));
    });
    let reply = checked(&mut s, json!({}));
    let mut views = vec![named("view", &json!(ids::encode(front))), named("view", &json!(ids::encode(top)))];
    views.sort();
    assert_eq!(of_kind(&reply, "nothing_shown"), views, "{reply}");
    let whys: Vec<&Value> = reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "nothing_shown").map(|f| &f["why"]).collect();
    assert_eq!(whys, [&json!("the configuration it draws is no longer in the design"); 2], "{reply}");
}

fn object_of(kind: CheckedKind, id: u64) -> CheckedObject {
    CheckedObject { kind, id: ids::encode(id) }
}

/// Every status a reference can have gives its own kind, or none when it is found and measured,
/// and a view that can't be drawn is listed with why.
#[test]
fn each_status_gives_its_kind() {
    let cases = [
        (Status::Ok, None),
        (Status::Overridden, Some(FindingKind::Overridden)),
        (Status::Ambiguous(Vec::new()), Some(FindingKind::Ambiguous)),
        (Status::Suppressed, Some(FindingKind::Suppressed)),
        (Status::Failed("no".into()), Some(FindingKind::Failed)),
        (Status::Lost("gone".into(), Vec::new()), Some(FindingKind::Lost)),
        (Status::Unmeasurable("flat".into()), Some(FindingKind::Unmeasurable)),
    ];
    let dimension = object_of(CheckedKind::Dimension, 5);
    for (status, kind) in cases {
        let finding = status_finding(7, dimension.clone(), status.clone());
        assert_eq!(finding.as_ref().map(|f| f.kind), kind, "{status:?}");
        assert!(finding.is_none_or(|f| !f.why.is_empty() && f.sheet == ids::encode(7) && f.object == dimension), "{status:?}");
    }
    let failed = ViewState {
        uncut_bodies: None,
        view: 9,
        status: ViewStatus::Failed("too many lines".into()),
        stats: None,
        why: None,
        label: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        records: None,
        left_out: None,
        cuts_nothing: false,
    };
    let finding = view_finding(7, &failed).unwrap();
    assert_eq!((finding.kind, finding.why.as_str(), finding.object), (FindingKind::Failed, "too many lines", object_of(CheckedKind::View, 9)));
    assert!(view_finding(7, &ViewState { status: ViewStatus::Drawn, ..failed.clone() }).is_none());
    // A section view that is drawn but leaves two cut bodies unhatched is listed once for each.
    let whys = ["Cap isn't hatched: too many lines", "Pin isn't hatched: too many lines"];
    let unhatched = ViewState { status: ViewStatus::Drawn, unhatched: whys.map(String::from).to_vec(), ..failed.clone() };
    let listed: Vec<_> = unhatched_findings(7, &unhatched).map(|f| (f.kind, f.object, f.why)).collect();
    assert_eq!(listed, whys.map(|why| (FindingKind::Failed, object_of(CheckedKind::View, 9), why.to_string())));
    // A drawn view that leaves its perforations' holes out (#38911) says so.
    let left_out =
        ViewState { status: ViewStatus::Drawn, left_out: Some(crate::drawing_scene::ViewOmission::Perforations("40 holes".into())), ..failed };
    let finding = view_finding(7, &left_out).unwrap();
    assert_eq!((finding.kind, finding.why.as_str(), finding.object), (FindingKind::Failed, "40 holes", object_of(CheckedKind::View, 9)));
    // A table the sheet leaves out is a finding with its reason; one drawn with a remark is none.
    let table = |drawn, failed, why: &str| TableState { table: 4, drawn, failed, why: Some(why.into()) };
    for left_out in [table(false, true, "its parts list is gone"), table(false, false, "too many records")] {
        let finding = table_finding(7, &left_out).unwrap();
        assert_eq!((finding.kind, finding.object, finding.sheet), (FindingKind::Failed, object_of(CheckedKind::Table, 4), ids::encode(7)));
        assert_eq!(Some(finding.why), left_out.why);
    }
    assert!(table_finding(7, &table(true, false, "two rows are hidden")).is_none());
    assert!(!table_finding(7, &TableState { table: 4, drawn: false, failed: true, why: None }).unwrap().why.is_empty());
}

/// A note on the chamfer's edge is lost with it; a note on the sheet reads no model.
#[test]
fn a_lost_note_is_listed() {
    let (mut s, chamfer) = plate();
    let (sheet, view) = drawn(&mut s);
    let edge = json!({"edge": {"view": ids::encode(view), "edge": [50, 0, 8]}});
    let note = run(&mut s, "drawing.note.add", json!({"anchor": edge, "at": [60, 40], "content": "Break"}))["note"].clone();
    run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [20, 20], "content": "General"}));
    assert!(of_kind(&checked(&mut s, json!({})), "lost").is_empty());
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": chamfer}));
    });
    assert_eq!(of_kind(&checked(&mut s, json!({})), "lost"), [named("note", &note)]);
}

/// A finish mark: a line, and two texts that prompt for the roughness, one of them also reading the
/// sheet's number.
fn finish_mark(s: &mut Session) -> Value {
    let field = |source: &str, key: &str| json!({"field": {"source": source, "key": key}});
    let pieces = json!([
        {"stroke": {"path": [{"type": "line", "a": [0, 0], "b": [8, 0]}], "line": "visible"}},
        {"text": {"at": [0, 1], "content": [{"text": "Ra "}, field("prompt", "ra")]}},
        {"text": {"at": [0, 5], "content": [field("prompt", "ra"), {"text": " on "}, field("sheet", "number")]}}
    ]);
    run(s, "drawing.symbol.define", json!({"name": "Finish", "pieces": pieces}))["symbol"].clone()
}

/// A placed symbol on the chamfer's edge is lost with it, as a note is (#13063); one on the sheet
/// reads no model. A prompt a placement doesn't answer is one empty field, however many of its
/// texts read it; an answered one, and the sheet's own fields, are none.
#[test]
fn a_lost_placement_and_its_unanswered_prompt_are_listed() {
    let (mut s, chamfer) = plate();
    let (sheet, view) = drawn(&mut s);
    let mark = finish_mark(&mut s);
    let edge = json!({"edge": {"view": ids::encode(view), "edge": [50, 0, 8]}});
    let on_edge = run(&mut s, "drawing.symbol.place", json!({"symbol": mark, "anchor": edge, "at": [60, 40]}))["placement"].clone();
    let answered = json!({"symbol": mark, "anchor": {"sheet": ids::encode(sheet)}, "at": [20, 20], "answers": {"ra": "1.6"}});
    run(&mut s, "drawing.symbol.place", answered);
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "lost").is_empty(), "{reply}");
    let block = ("title_block".to_string(), ids::encode(sheet));
    assert_eq!(of_kind(&reply, "empty_field"), [named("symbol", &on_edge), block], "{reply}");
    let finding = reply["findings"].as_array().unwrap().iter().find(|f| f["object"]["kind"] == "symbol").unwrap();
    assert_eq!((&finding["field"], &finding["why"]), (&json!("prompt.ra"), &json!("prompt.ra has no value")), "{finding}");
    assert!(finding.get("cell").is_none(), "{finding}");
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": chamfer}));
    });
    assert_eq!(of_kind(&checked(&mut s, json!({})), "lost"), [named("symbol", &on_edge)]);
}

/// A feature control frame the sheet leaves out, here one whose tolerance rounds to nothing at the
/// frame's 4 decimals, is failed as a placed symbol the sheet can't draw is; the frame it draws isn't.
#[test]
fn a_frame_the_sheet_leaves_out_is_listed_as_failed() {
    let (mut s, _) = plate();
    let (_, view) = drawn(&mut s);
    let add = |tolerance: f64| {
        let controls = json!({"edge": [100, 30, 10]});
        json!({"view": ids::encode(view), "controls": controls, "at": [10, 40], "characteristic": "flatness", "tolerance_mm": tolerance})
    };
    run(&mut s, "drawing.gdt.frame.add", add(0.05));
    let left_out = run(&mut s, "drawing.gdt.frame.add", add(0.00001))["frame"].clone();
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "failed"), [named("feature_frame", &left_out)], "{reply}");
    let finding = reply["findings"].as_array().unwrap().iter().find(|f| f["object"]["id"] == left_out).unwrap();
    assert!(finding["why"].as_str().unwrap().contains("round to zero"), "{finding}");
}

/// A component, Bolt, of a 10 x 10 x 40 mm box called Shank, placed once; a drawing of the design,
/// open, with a front view at 1:1 and a parts list on its sheet. The view, the list and the Bolt's
/// occurrence.
fn assembly() -> (Session, Value, Value, u64) {
    let mut s = Session::default();
    let at = run(&mut s, "component.create", json!({"name": "Bolt"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sheet = run(&mut s, "drawing.create", json!({}))["sheets"][0]["id"].clone();
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:1"}))["view"].clone();
    let table = run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}))["table"].clone();
    (s, view, table, at)
}

/// A parts list row no balloon points at is listed, by its item, and only with its sheet; a balloon
/// on it takes it off, and once the balloon's part is gone the balloon is lost and the row listed
/// again.
#[test]
fn a_parts_list_row_without_a_balloon_is_listed() {
    let (mut s, view, table, at) = assembly();
    let rows = |reply: &Value| -> Vec<Value> {
        let rows = reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "not_ballooned");
        rows.map(|f| json!([f["object"], f["item"]])).collect()
    };
    let row = json!([{"kind": "table", "id": table}, "1"]);
    let reply = checked(&mut s, json!({}));
    assert_eq!(rows(&reply), std::slice::from_ref(&row), "{reply}");
    run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
    assert!(rows(&checked(&mut s, json!({"sheet": "Other"}))).is_empty());
    let edge = json!({"point": [5, 0, 0], "path": [at]});
    let balloon = run(&mut s, "drawing.balloon.add", json!({"view": view, "edge": edge, "at": [80, 20]}))["balloon"].clone();
    let reply = checked(&mut s, json!({}));
    assert_eq!((rows(&reply), of_kind(&reply, "lost")), (vec![], vec![]), "{reply}");
    let mut d = (**s.drawing("test").unwrap()).clone();
    d.balloons.first_mut().map(Arc::make_mut).unwrap().edge.path = vec![999];
    s.doc_mut().put_drawing(Arc::new(d));
    let reply = checked(&mut s, json!({}));
    assert_eq!((rows(&reply), of_kind(&reply, "lost")), (vec![row], vec![named("balloon", &balloon)]), "{reply}");
}

/// A balloon moved off the paper is outside the sheet, as a dimension or a note is: a balloon is one
/// of the sheet's objects since balloons came to the sheet. One on the paper isn't listed.
#[test]
fn a_balloon_off_the_paper_is_listed() {
    let (mut s, view, _, at) = assembly();
    let edge = json!({"point": [5, 0, 0], "path": [at]});
    let balloon = run(&mut s, "drawing.balloon.add", json!({"view": view, "edge": edge, "at": [80, 20]}))["balloon"].clone();
    assert!(of_kind(&checked(&mut s, json!({})), "outside_sheet").is_empty());
    run(&mut s, "drawing.balloon.edit", json!({"balloon": balloon, "set": {"at": [1000, 20]}}));
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "outside_sheet"), [named("balloon", &balloon)], "{reply}");
}

/// A deferred drawing whose model moved on lists its view's balloon as out of date, as a balloon, as
/// it does a held view's dimension.
#[test]
fn a_held_views_balloon_is_out_of_date_as_a_balloon() {
    let (mut s, view, _, at) = assembly();
    let edge = json!({"point": [5, 0, 0], "path": [at]});
    let balloon = run(&mut s, "drawing.balloon.add", json!({"view": view, "edge": edge, "at": [80, 20]}))["balloon"].clone();
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    assert!(of_kind(&checked(&mut s, json!({})), "out_of_date").is_empty());
    with_the_model(&mut s, |s| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [40, 60, 0], "body_name": "Tower", "operation": "new"}));
    });
    let reply = checked(&mut s, json!({}));
    let mut expected = vec![named("balloon", &balloon), named("view", &view)];
    expected.sort();
    assert_eq!(of_kind(&reply, "out_of_date"), expected, "{reply}");
}

/// A deferred drawing whose model moved on lists what its held view shows as out of date only: a
/// balloon and a note on an edge a fillet takes away are not lost while the sheet shows them as they
/// last were, as a dimension there is read as the sheet shows it, its typed text included. Once the
/// drawing is updated, the balloon and the note are lost, and nothing is out of date.
#[test]
fn a_held_views_balloon_and_note_are_out_of_date_not_lost() {
    let (mut s, view, _, at) = assembly();
    let edge = json!({"point": [5, 0, 0], "path": [at]});
    let balloon = run(&mut s, "drawing.balloon.add", json!({"view": view, "edge": edge, "at": [80, 20]}))["balloon"].clone();
    let anchor = json!({"edge": {"view": view, "edge": edge}});
    let note = run(&mut s, "drawing.note.add", json!({"anchor": anchor, "at": [60, 40], "content": "Note"}))["note"].clone();
    let top = json!({"length": {"edge": {"point": [5, 0, 40], "path": [at]}}});
    let typed = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": top}))["dimension"].clone();
    run(&mut s, "drawing.dimension.edit", json!({"dimension": typed, "set": {"override_text": "SEE NOTE"}}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = checked(&mut s, json!({}));
    assert_eq!((of_kind(&before, "out_of_date"), of_kind(&before, "lost")), (vec![], vec![]), "{before}");
    with_the_model(&mut s, |s| {
        run(s, "component.activate", json!({"component": "Bolt"}));
        run(s, "solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 2, "body": "Shank"}));
        run(s, "component.activate", json!({"component": "root"}));
    });
    let on_the_edge = |reply: &Value| found(reply).into_iter().filter(|(_, what, _)| what == "balloon" || what == "note").collect::<Vec<_>>();
    let listed = |kind: &str| [named("balloon", &balloon), named("note", &note)].map(|(what, id)| (kind.to_string(), what, id)).to_vec();
    let held = checked(&mut s, json!({}));
    assert_eq!(on_the_edge(&held), listed("out_of_date"), "each once, as out of date: {held}");
    let mut expected = vec![named("balloon", &balloon), named("dimension", &typed), named("note", &note), named("view", &view)];
    expected.sort();
    assert_eq!(of_kind(&held, "out_of_date"), expected, "{held}");
    assert_eq!(of_kind(&held, "overridden"), [named("dimension", &typed)], "the dimension as the sheet shows it: {held}");
    run(&mut s, "drawing.update", json!({}));
    let now = checked(&mut s, json!({}));
    assert!(of_kind(&now, "out_of_date").is_empty(), "{now}");
    assert_eq!(on_the_edge(&now), listed("lost"), "{now}");
}

/// A view moved off its sheet's drawing space, a note on it with it, and an image off the paper, are outside the sheet;
/// `sheet` narrows the check to one sheet, by id or name, a lost note in a view included.
#[test]
fn what_leaves_the_sheet_is_listed_one_sheet_at_a_time() {
    let (mut s, chamfer) = plate();
    let (sheet, view) = drawn(&mut s);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"place": {"at": [-500, 100]}}}));
    let edge = json!({"edge": {"view": ids::encode(view), "edge": [50, 0, 8]}});
    let note = run(&mut s, "drawing.note.add", json!({"anchor": edge, "at": [60, 40], "content": "Break"}))["note"].clone();
    let other = run(&mut s, "drawing.sheet.add", json!({"name": "Other"}))["sheet"].clone();
    let file = folder("outside").join("logo.png");
    std::fs::write(&file, crate::drawing_pictures::tests::png(4, 2)).unwrap();
    let image = run(&mut s, "drawing.image.add", json!({"sheet": other, "file": file, "rect_mm": [-60, -40, -20, -10]}))["image"].clone();
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": chamfer}));
    });
    let all = checked(&mut s, json!({}));
    let view = json!(ids::encode(view));
    let mut expected = vec![named("image", &image), named("note", &note), named("view", &view)];
    expected.sort();
    assert_eq!((of_kind(&all, "outside_sheet"), of_kind(&all, "lost")), (expected, vec![named("note", &note)]), "{all}");
    let others = checked(&mut s, json!({"sheet": "Other"}));
    assert_eq!((of_kind(&others, "outside_sheet"), of_kind(&others, "lost")), (vec![named("image", &image)], vec![]), "{others}");
    let first = checked(&mut s, json!({"sheet": ids::encode(sheet)}));
    assert!(first["findings"].as_array().unwrap().iter().all(|f| f["sheet"] == json!(ids::encode(sheet))), "{first}");
    assert_eq!(
        (of_kind(&first, "outside_sheet"), of_kind(&first, "lost")),
        (vec![named("note", &note), named("view", &view)], vec![named("note", &note)])
    );
    assert!(s.execute(CHECK, &json!({"sheet": "Nowhere"})).is_err());
}

/// A dimension whose line is moved off the paper is outside the sheet, as a table is, whatever it
/// lists: the check reads their bounds from the sheet's objects.
#[test]
fn a_dimension_off_the_paper_is_listed() {
    let (mut s, _) = plate();
    let (sheet, view) = drawn(&mut s);
    let dimension = length(&mut s, view, [50.0, 0.0, 8.0]);
    assert!(of_kind(&checked(&mut s, json!({})), "outside_sheet").is_empty());
    run(&mut s, "drawing.dimension.edit", json!({"dimension": dimension, "set": {"offset_mm": 1000}}));
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "outside_sheet"), [named("dimension", &dimension)], "{reply}");
    for kind in ["parts_list", "revision"] {
        let set = json!({"place": {"at": [-500, 100]}});
        let table = run(&mut s, "drawing.table.add", json!({"sheet": ids::encode(sheet), "kind": kind, "set": set}))["table"].clone();
        let reply = checked(&mut s, json!({}));
        assert!(of_kind(&reply, "outside_sheet").contains(&named("table", &table)), "{kind}: {reply}");
    }
}

/// A sheet's drawing space, and the box round `table` on it as the sheet shows it.
fn space_and_table(s: &mut Session, table: &Value) -> (Aabb2, Aabb2) {
    let drawing = s.drawing(CHECK).unwrap().clone();
    let sheet = drawing.sheets[0].id;
    let shown = crate::drawing_scene::as_shown(s, &drawing, sheet).unwrap();
    let placed = shown.objects.iter().find(|placed| placed.object == id(table)).unwrap().bounds_mm;
    (Room::on(crate::drawing_view::paper(&drawing, sheet, CHECK).unwrap().as_ref(), CHECK).unwrap().space, placed)
}

/// The issue's case (#44556): a parts list in the corner of the frame grows with a long name. Once
/// it reaches past the frame across from its corner it is listed, though it is still on the paper.
#[test]
fn a_parts_list_too_wide_for_the_frame_is_listed() {
    for (letters, over) in [(20, false), (69, true)] {
        let mut s = Session::default();
        let name = "M".repeat(letters);
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 12, "body_name": name}));
        run(&mut s, "component.from_bodies", json!({"bodies": [name]}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": name}));
        run(&mut s, "drawing.create", json!({"template": "iso-a3-assembly", "omit_first_sheet_title_block": true}));
        let table = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"}))["table"].clone();
        let (space, placed) = space_and_table(&mut s, &table);
        assert_eq!((placed.min.x < space.min.x, placed.min.x > 0.0), (over, true), "{letters}: {placed:?}");
        let reply = checked(&mut s, json!({}));
        let expected = if over { vec![named("table", &table)] } else { Vec::new() };
        assert_eq!(of_kind(&reply, "outside_sheet"), expected, "{letters}: {reply}");
    }
}

/// A table is held to the frame on the two sides across from the corner it is placed by: past
/// either it is listed, up to it it isn't. The sides at its corner are where they were put, so a
/// table moved into the margin by hand isn't listed, as a view label isn't.
#[test]
fn a_table_is_held_to_the_frame_across_from_its_corner() {
    let (mut s, _) = plate();
    let (sheet, _) = drawn(&mut s);
    for kind in ["parts_list", "revision"] {
        let table = run(&mut s, "drawing.table.add", json!({"sheet": ids::encode(sheet), "kind": kind}))["table"].clone();
        let (space, placed) = space_and_table(&mut s, &table);
        let (free, size) = (space.size() - placed.size(), placed.size());
        assert!(free.x > 10.0 && free.y > 10.0, "{space:?} {placed:?}");
        let size_mm = s.drawing(CHECK).unwrap().sheets[0].sheet.size_mm().unwrap();
        let paper = Aabb2 { min: Vec2::ZERO, max: size_mm };
        let mut listed = |place: Value| {
            run(&mut s, "drawing.table.edit", json!({"table": table, "set": {"place": place}}));
            let (_, now) = space_and_table(&mut s, &table);
            assert!(paper.contains(now.min) && paper.contains(now.max), "{place}: {now:?}");
            of_kind(&checked(&mut s, json!({})), "outside_sheet").contains(&named("table", &table))
        };
        for (corner, right, up) in [("top_left", 1.0, -1.0), ("top_right", -1.0, -1.0), ("bottom_left", 1.0, 1.0), ("bottom_right", -1.0, 1.0)] {
            // Moved by `x` and `y` away from its corner; negative is into the margin at the corner.
            let mut at = |x: f64, y: f64| listed(json!({"anchor": {"corner": corner, "offset_mm": [right * x, up * y]}}));
            let reached = [at(0.0, 0.0), at(free.x, free.y), at(free.x + 2.0, 0.0), at(0.0, free.y + 2.0), at(-2.0, 0.0), at(0.0, -2.0)];
            assert_eq!(reached, [false, false, true, true, false, false], "{kind} {corner}");
        }
        // Placed by its top left.
        let mut at = |x: f64, y: f64| listed(json!({"at": [x, y]}));
        let reached = [
            at(space.min.x, space.max.y),
            at(space.max.x - size.x + 2.0, space.max.y),
            at(space.min.x, space.min.y + size.y - 2.0),
            at(space.min.x - 2.0, space.max.y + 2.0),
        ];
        assert_eq!(reached, [false, true, true, false], "{kind}");
        run(&mut s, "drawing.table.delete", json!({"table": table}));
    }
}

/// A near-border radius and overall width fit with a negative offset. The same measurements
/// with an explicit positive offset keep their placement, even when it takes them off the paper.
#[test]
fn default_radial_and_overall_dimensions_fit_inside_the_sheet_border() {
    let radius = 12.0;
    let rim = radius * std::f64::consts::FRAC_1_SQRT_2;
    let radial = json!({"radial": {"edge": [80.0 - radius + rim, 0.0, 30.0 - radius + rim]}});
    let overall = json!({"overall": {"body": "Box"}});
    for (is_radial, x, kind, value) in [(true, 370.0, radial, radius), (false, 200.0, overall, 80.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
        if is_radial {
            run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": radius, "body": "Box"}));
        }
        let sheet = json!("Sheet 1");
        run(&mut s, "drawing.create", json!({"template": "iso-a3-part", "omit_first_sheet_title_block": true}));
        let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [x, 271.0]}));
        let view = &view["view"];
        let automatic = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": kind}));
        let explicit = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": kind, "offset_mm": 10.0}));
        let drawing = Arc::clone(s.drawing("test").unwrap());
        let sheet_record = &drawing.sheets[0];
        let space = sheet_record.drawing_space().unwrap();
        let shown = crate::drawing_scene::as_shown(&mut s, &drawing, sheet_record.id).unwrap();
        let automatic_id = id(&automatic["dimension"]);
        let bounds = shown.objects.iter().find(|object| object.object == automatic_id).unwrap().bounds_mm;
        assert!(space.contains(bounds.min) && space.contains(bounds.max), "{kind} draws at {bounds:?} outside {space:?}");
        assert!((automatic["value"].as_f64().unwrap() - value).abs() < 1e-9, "{automatic}");
        assert_eq!(automatic["record"]["offset_mm"], json!(-10.0));
        assert_eq!(explicit["record"]["offset_mm"], json!(10.0));
        let reply = checked(&mut s, json!({"sheet": sheet}));
        assert_eq!(of_kind(&reply, "outside_sheet"), [named("dimension", &explicit["dimension"])], "{kind}: {reply}");
    }
}

#[test]
fn an_automatic_view_label_crossing_the_frame_names_its_view() {
    let (mut s, sheet, [_, top]) = front_and_top();
    let view = json!(ids::encode(top));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"place": {"at": [300.0, 220.0]}}}));
    let shown = |s: &mut Session| {
        let drawing = s.drawing(CHECK).unwrap().clone();
        crate::drawing_scene::as_shown(s, &drawing, sheet).unwrap()
    };
    let label_box =
        |scene: &SheetScene| scene.objects.iter().find(|item| item.kind == ObjectKind::ViewLabel && item.object == top).unwrap().bounds_mm;
    let drawing = s.drawing(CHECK).unwrap();
    let record = crate::drawing_view::sheet(drawing, sheet, CHECK).unwrap();
    let room = Room::on(record, CHECK).unwrap();
    let paper_top = record.sheet.size_mm().unwrap().y;
    let centre = drawing.view_centre(top).unwrap();
    let inside = label_box(&shown(&mut s));
    assert!(room.holds(&inside));
    assert!(of_kind(&checked(&mut s, json!({})), "outside_sheet").is_empty());

    // Place the view so the automatic label crosses the frame but stays on the paper.
    let y = centre.y + room.space.max.y + 1.0 - inside.max.y;
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"place": {"at": [centre.x, y]}}}));
    let scene = shown(&mut s);
    let outside = label_box(&scene);
    let boundary = scene.objects.iter().find(|item| item.kind == ObjectKind::View && item.object == top).unwrap().boundary_mm.unwrap();
    assert!(room.holds(&boundary), "{boundary:?}");
    assert!(outside.max.y > room.space.max.y && outside.max.y < paper_top, "{outside:?}");
    assert_eq!(of_kind(&checked(&mut s, json!({})), "outside_sheet"), [named("view_label", &view)]);

    // A manual position in the margin remains legal; one off the paper is still reported.
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"label": {"offset": [0, 0]}}}));
    let offset = room.space.max.y + 1.0 - label_box(&shown(&mut s)).max.y;
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"label": {"offset": [0.0, offset]}}}));
    let manual = label_box(&shown(&mut s));
    assert!(manual.max.y > room.space.max.y && manual.max.y < paper_top, "{manual:?}");
    assert!(of_kind(&checked(&mut s, json!({})), "outside_sheet").is_empty());
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"label": {"offset": [0.0, offset + 25.0]}}}));
    assert_eq!(of_kind(&checked(&mut s, json!({})), "outside_sheet"), [named("view_label", &view)]);
}

#[test]
fn a_detail_outline_in_the_margin_is_not_an_automatic_view_label_finding() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let parent = ids::encode(front);
    let detail = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": parent, "boundary": {"circle": {"centre": [100.0, 20.0], "radius": 10.0}}, "place": {"at": [300.0, 100.0]}}),
    )["view"]
        .clone();
    let detail_id = id(&detail);
    let boxes = |s: &mut Session| {
        let drawing = s.drawing(CHECK).unwrap().clone();
        let scene = crate::drawing_scene::as_shown(s, &drawing, sheet).unwrap();
        let mut objects = scene.objects.iter().filter(|item| item.kind == ObjectKind::ViewLabel && item.object == detail_id);
        let outline = objects.clone().find_map(|item| item.boundary_mm).unwrap();
        let text = objects.find(|item| item.boundary_mm.is_none()).unwrap().bounds_mm;
        (outline, text)
    };
    let drawing = s.drawing(CHECK).unwrap();
    let record = crate::drawing_view::sheet(drawing, sheet, CHECK).unwrap();
    let room = Room::on(record, CHECK).unwrap();
    let paper_top = record.sheet.size_mm().unwrap().y;
    let parent_centre = drawing.view_centre(front).unwrap();
    assert!(drawing.view(detail_id).unwrap().label.as_ref().unwrap().offset.is_none());
    let (outline, _) = boxes(&mut s);
    let detail_label = named("view_label", &detail);
    let findings = |s: &mut Session| {
        of_kind(&checked(s, json!({"sheet": ids::encode(sheet)})), "outside_sheet")
            .into_iter()
            .filter(|finding| finding == &detail_label)
            .collect::<Vec<_>>()
    };

    // Move the mark with its parent. The detail and its automatic text stay where they are.
    let into_margin = parent_centre.y + room.space.max.y + 1.0 - outline.max.y;
    run(&mut s, "drawing.view.edit", json!({"view": parent, "set": {"place": {"at": [parent_centre.x, into_margin]}}}));
    let (mark, label) = boxes(&mut s);
    assert!(mark.max.y > room.space.max.y && mark.max.y < paper_top, "{mark:?}");
    assert!(room.holds(&label), "{label:?}");
    assert!(findings(&mut s).is_empty());

    // The existing paper-edge rule still applies to the very same mark.
    let off_paper = into_margin + paper_top + 1.0 - mark.max.y;
    run(&mut s, "drawing.view.edit", json!({"view": parent, "set": {"place": {"at": [parent_centre.x, off_paper]}}}));
    let (mark, label) = boxes(&mut s);
    assert!(mark.max.y > paper_top, "{mark:?}");
    assert!(room.holds(&label), "{label:?}");
    assert_eq!(findings(&mut s), [detail_label]);
}

/// The check changes nothing: the design and the undo steps are as they were. Its answer is the
/// same twice, the first time with a font search that nothing else asked (the typed letters are
/// Tibetan, in no other test), and the same from a fresh session with nothing cached.
#[test]
fn the_check_changes_nothing_and_answers_the_same() {
    let (mut s, chamfer) = plate();
    let (sheet, view) = drawn(&mut s);
    length(&mut s, view, [50.0, 0.0, 8.0]);
    let [name, _] = field_cells(&s);
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block_overrides": {name: "\u{0f40}\u{0f41}"}}));
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": chamfer}));
    });
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let first = checked(&mut s, json!({}));
    assert!(Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo, "nothing changed");
    assert_eq!(found(&first).len(), 3, "lost, overridden, empty: {first}");
    assert_eq!(checked(&mut s, json!({})), first);
    // Saved under the design's own name: Save As names an untitled design after its file.
    let (drawing, file) = (s.open_drawing.unwrap(), format!("{}.solidcraft", s.doc.name));
    let mut cold = reopened(&mut s, drawing, &file);
    assert_eq!(checked(&mut cold, json!({})), first, "a cold session answers the same");
}

/// Every hostile value in the sheet's place is answered without a panic.
#[test]
fn hostile_check_params_never_panic() {
    let (mut s, _) = plate();
    drawn(&mut s);
    let mut values = crate::tests::hostile_values();
    values.extend([json!(u64::MAX), Value::Array(vec![json!(1); 1000]), json!("x".repeat(600))]);
    let mut internal = Vec::new();
    for value in values {
        let params = json!({"sheet": value});
        if let Err(crate::EngineError::Internal(_, msg)) = s.execute(CHECK, &params) {
            internal.push(format!("{params}: {msg}"));
        }
    }
    assert!(internal.is_empty(), "drawing.check panicked:\n{}", internal.join("\n"));
    assert!(s.execute(CHECK, &json!({"other": 1})).is_err());
}

/// Each feature's coverage as (feature, state, what points at it), in the reply's order.
fn coverage(reply: &Value) -> Vec<(u64, String, Vec<(String, String)>)> {
    let by = |c: &Value| c["by"].as_array().map(|by| by.iter().map(|o| named(o["kind"].as_str().unwrap(), &o["id"])).collect());
    let one = |c: &Value| (c["feature"].as_u64().unwrap(), c["state"].as_str().unwrap().to_string(), by(c).unwrap_or_default());
    reply["coverage"].as_array().unwrap().iter().map(one).collect()
}

/// The coverage entry of `feature`.
fn coverage_of(reply: &Value, feature: u64) -> Value {
    let entries = reply["coverage"].as_array().unwrap();
    entries.iter().find(|c| c["feature"] == json!(feature)).cloned().unwrap_or_else(|| panic!("{feature}: {reply}"))
}

/// The plate of [`plate`] with a hole of radius 2 through it from the front at x 30, z 5, called
/// Hole; its pattern of two, 40 mm apart along X, called Holes; and a sketch on XY that nothing is
/// made from. The session and each feature's id in timeline order: the plate, the chamfer, the
/// hole, the pattern, the sketch.
fn holed() -> (Session, [u64; 5]) {
    let (mut s, _) = plate();
    let hole = json!({"radius": 2, "height": 62, "base": [30, -1, 5], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40, "name": "Holes"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Unused"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    (s, features.try_into().unwrap())
}

/// A note on view `view`'s edge through `point`.
fn note_on(s: &mut Session, view: u64, point: [f64; 3]) -> Value {
    let edge = json!({"edge": {"view": ids::encode(view), "edge": point}});
    run(s, "drawing.note.add", json!({"anchor": edge, "at": [60, 40], "content": "Note"}))["note"].clone()
}

/// The plate's bottom front edge covers the plate and leaves the chamfer, which made a face the
/// view draws, not covered. A note on the hole's rim covers the hole, and a dimension on the
/// second copy's rim covers the pattern. The sketch makes no face: not applicable. Once the
/// bottom front edge is chamfered too, its dimension is lost and still covers the plate, and the
/// new chamfer is not covered.
#[test]
fn each_feature_is_covered_by_what_points_at_a_face_it_made() {
    let (mut s, [plate, chamfer, hole, holes, sketch]) = holed();
    let (_, view) = drawn(&mut s);
    let width = length(&mut s, view, [50.0, 0.0, 0.0]);
    let rim = note_on(&mut s, view, [32.0, 0.0, 5.0]);
    let radial = json!({"view": ids::encode(view), "kind": {"radial": {"edge": [72, 0, 5]}}});
    let copy = run(&mut s, "drawing.dimension.add", radial)["dimension"].clone();
    let reply = checked(&mut s, json!({}));
    let by = |what: &str, id: &Value| vec![named(what, id)];
    let mut expected = vec![
        (plate, "covered".to_string(), by("dimension", &width)),
        (chamfer, "not_covered".to_string(), vec![]),
        (hole, "covered".to_string(), by("note", &rim)),
        (holes, "covered".to_string(), by("dimension", &copy)),
        (sketch, "not_applicable".to_string(), vec![]),
    ];
    assert_eq!(coverage(&reply), expected, "{reply}");
    assert_eq!(coverage_of(&reply, sketch)["why"], json!("no view draws a face it made"), "{reply}");
    assert!(coverage_of(&reply, chamfer).get("why").is_none(), "{reply}");
    let counts = json!([{"state": "covered", "count": 3}, {"state": "not_covered", "count": 1}, {"state": "not_applicable", "count": 1}]);
    assert_eq!(reply["coverage_counts"], counts, "{reply}");
    assert!(reply.get("sheet").is_none(), "{reply}");
    with_the_model(&mut s, |s| {
        run(s, "solid.chamfer", json!({"edges": [[50, 0, 0]], "distance": 1, "body": "Plate"}));
    });
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "lost"), [named("dimension", &width)], "{reply}");
    let bottom = s.doc.features.last().unwrap().id;
    expected.push((bottom, "not_covered".to_string(), vec![]));
    assert_eq!(coverage(&reply), expected, "{reply}");
}

/// With `sheet`, coverage is of that sheet's views and annotations: the hole, which only the
/// other sheet's note points at, is covered there and on the whole drawing, and not covered on
/// the first sheet. A sheet with no view draws nothing. The reply echoes the sheet by id. A
/// dimension between two corners of the plate covers it once.
#[test]
fn coverage_is_of_the_sheet_checked() {
    let (mut s, [plate, _, hole, ..]) = holed();
    let (sheet, first_view) = drawn(&mut s);
    let across = json!({"view": ids::encode(first_view), "kind": {"linear": {"a": [0, 0, 0], "b": [100, 0, 0], "direction": "horizontal"}}});
    let across = run(&mut s, "drawing.dimension.add", across)["dimension"].clone();
    let other = run(&mut s, "drawing.sheet.add", json!({"name": "Other"}))["sheet"].clone();
    let view = id(&run(&mut s, "drawing.view.base", json!({"sheet": other, "scale": "1:1"}))["view"]);
    let rim = note_on(&mut s, view, [32.0, 0.0, 5.0]);
    let state = |reply: &Value, feature: u64| coverage_of(reply, feature)["state"].clone();
    let there = checked(&mut s, json!({"sheet": "Other"}));
    assert_eq!((state(&there, hole), there["sheet"].clone()), (json!("covered"), other), "{there}");
    assert_eq!(coverage_of(&there, hole)["by"], json!([{"kind": "note", "id": rim}]), "{there}");
    assert_eq!(state(&there, plate), json!("not_covered"), "{there}");
    let first = checked(&mut s, json!({"sheet": ids::encode(sheet)}));
    assert_eq!((state(&first, hole), first["sheet"].clone()), (json!("not_covered"), json!(ids::encode(sheet))), "{first}");
    assert_eq!(coverage_of(&first, plate)["by"], json!([{"kind": "dimension", "id": across}]), "{first}");
    assert_eq!(state(&checked(&mut s, json!({})), hole), json!("covered"));
    run(&mut s, "drawing.sheet.add", json!({"name": "Empty"}));
    let empty = checked(&mut s, json!({"sheet": "Empty"}));
    assert!(coverage(&empty).iter().all(|(_, state, _)| state == "not_applicable"), "{empty}");
}

/// The bolt's shank is not covered while the view draws it; hidden from the view it is not
/// applicable, and so it is when the bolt is a reference part, each with why.
#[test]
fn a_hidden_part_and_a_reference_part_are_not_applicable() {
    let (mut s, view, _, at) = assembly();
    let shank = s.doc.features.last().unwrap().id;
    // A plate at the root stays in the view: a view that would draw nothing can't be made.
    with_the_model(&mut s, |s| {
        run(s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "corner": [40, 0, 0], "body_name": "Base", "operation": "new"}));
    });
    let entry = |s: &mut Session| {
        let entry = coverage_of(&checked(s, json!({})), shank);
        (entry["state"].clone(), entry["why"].clone())
    };
    assert_eq!(entry(&mut s), (json!("not_covered"), Value::Null));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"hide": [[at]]}}));
    assert_eq!(entry(&mut s), (json!("not_applicable"), json!("no view draws a face it made")));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"hide": null}}));
    with_the_model(&mut s, |s| {
        run(s, "component.metadata.set", json!({"component": "Bolt", "bom_type": "reference"}));
    });
    assert_eq!(entry(&mut s), (json!("not_applicable"), json!("only reference parts draw it")));
}

/// A suppressed feature and a rolled back one are not applicable, each with why.
#[test]
fn suppressed_and_rolled_back_features_are_not_applicable() {
    let (mut s, [_, _, _, holes, sketch]) = holed();
    drawn(&mut s);
    let why = |reply: &Value, feature: u64| {
        let entry = coverage_of(reply, feature);
        (entry["state"].clone(), entry["why"].clone())
    };
    with_the_model(&mut s, |s| {
        run(s, "timeline.suppress", json!({"feature": holes, "suppressed": true}));
    });
    assert_eq!(why(&checked(&mut s, json!({})), holes), (json!("not_applicable"), json!("it is suppressed")));
    with_the_model(&mut s, |s| {
        run(s, "timeline.suppress", json!({"feature": holes, "suppressed": false}));
        run(s, "timeline.rollback", json!({"position": 3}));
    });
    let reply = checked(&mut s, json!({}));
    for feature in [holes, sketch] {
        assert_eq!(why(&reply, feature), (json!("not_applicable"), json!("it is rolled back")), "{reply}");
    }
}

/// A body imported from STEP names the faces it made from its own history (`F<import>:face:<k>`),
/// so they are exact, and an import nothing points at is not covered. A block lifted by Align keeps
/// its faces' exact names too (#20288), so it is not covered either, rather than unknown.
#[test]
fn imported_and_aligned_faces_are_named_from_exact_history() {
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    let step = solidcraft_io::export(&source.model.state(), &[], solidcraft_io::Format::STEP, "Plate").unwrap();
    let imported = solidcraft_io::step_import_feature(&step, "plate.step").unwrap();
    let mut doc = solidcraft_doc::Document::new("Imported plate");
    let import = doc.add_feature(imported.kind, None).unwrap();
    doc.feature_mut(import).unwrap().body_names = imported.body_names;
    let mut s = Session::new(doc);
    drawn(&mut s);
    let reply = checked(&mut s, json!({}));
    assert_eq!(coverage(&reply), [(import, "not_covered".to_string(), vec![])], "{reply}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.align", json!({"bodies": ["Plate"], "from": [0, 0, 0], "to": [0, 0, 2], "name": "Lift"}));
    let block = s.doc.features[0].id;
    drawn(&mut s);
    let reply = checked(&mut s, json!({}));
    assert_eq!(coverage_of(&reply, block)["state"], json!("not_covered"), "{reply}");
}

/// A feature drawn by two bodies, one of them moved since by Align: both keep the feature's exact
/// face names (#20288), so its faces can be dimensioned and it is not covered. The plate is split
/// across X and one piece lifted.
#[test]
fn a_feature_drawn_by_a_split_and_aligned_plate_is_not_covered() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.split_body", json!({"body": "Plate", "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "solid.align", json!({"bodies": ["Plate (1)"], "from": [0, 0, 0], "to": [0, 0, 2], "name": "Lift"}));
    let block = s.doc.features[0].id;
    let state = s.model.state();
    let drawn_so = |exact: bool| {
        state.bodies.iter().any(|b| {
            let made_by_block = |name: &String| coverage::made_by(name) == Some(block);
            naming::face_names(b).iter().enumerate().any(|(i, name)| made_by_block(name) && naming::face_name_exact(b, i) == exact)
        })
    };
    assert!(drawn_so(true) && !drawn_so(false), "both pieces keep the block's exact names");
    drawn(&mut s);
    let reply = checked(&mut s, json!({}));
    assert_eq!(coverage_of(&reply, block)["state"], json!("not_covered"), "{reply}");
}

/// A flat strip extended by Surface Extend is rebuilt without face history (the feature that made
/// it stays its face's maker, but its name is found by geometry): the strip's coverage is unknown,
/// with why, and no feature is not covered. A 10 x 20 mm sheet whose top edge is extended 5 mm.
#[test]
fn faces_named_from_geometry_give_unknown() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let line = line["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let strip = run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
    let block = strip["feature"].as_u64().unwrap();
    run(&mut s, "surface.extend", json!({"body": "Strip", "edges": [[5, 0, 20]], "distance": "5 mm"}));
    let state = s.model.state();
    let from_geometry = state
        .bodies
        .iter()
        .any(|b| naming::face_names(b).iter().enumerate().any(|(i, name)| coverage::made_by(name) == Some(block) && !naming::face_name_exact(b, i)));
    assert!(from_geometry, "the extended strip's faces are named from geometry");
    drawn(&mut s);
    let reply = checked(&mut s, json!({}));
    let entry = coverage_of(&reply, block);
    assert_eq!(entry["state"], json!("unknown"), "{reply}");
    assert!(!entry["why"].as_str().unwrap().is_empty(), "{reply}");
    assert!(coverage(&reply).iter().all(|(_, state, _)| state != "not_covered"), "{reply}");
}

/// A saved dimension whose edge name is hostile covers nothing and never panics; the note on the
/// hole still covers it.
#[test]
fn hostile_saved_names_cover_nothing() {
    let (mut s, [plate, _, hole, ..]) = holed();
    let (_, view) = drawn(&mut s);
    length(&mut s, view, [50.0, 0.0, 0.0]);
    note_on(&mut s, view, [32.0, 0.0, 5.0]);
    let deep = "F1:inner:".repeat(64);
    let long = "x".repeat(2 << 20);
    let wide = vec!["F1:-y|F99:-z"; 1000].join("|");
    for name in ["", "|", "F1", "F99:top|F1:-y", "Plate:face:0|Plate:face:1", deep.as_str(), long.as_str(), wide.as_str()] {
        let mut d = (**s.drawing("test").unwrap()).clone();
        let dimension = d.dimensions.first_mut().map(Arc::make_mut).unwrap();
        let solidcraft_doc::drawing::dimension::DimensionKind::Length { edge, .. } = &mut dimension.kind else { panic!("a length") };
        edge.name = name.to_string();
        s.doc_mut().put_drawing(Arc::new(d));
        let reply = s.execute(CHECK, &json!({})).unwrap_or_else(|e| panic!("{}: {e}", name.len()));
        assert_eq!(coverage_of(&reply, hole)["state"], json!("covered"), "{}", name.len());
        assert_ne!(coverage_of(&reply, plate)["state"], json!("covered"), "{}", name.len());
    }
}

/// A note placed off the paper is outside the sheet, as a dimension is: a note is one of the sheet's
/// objects since notes came to the sheet (#13060). One on the paper isn't listed.
#[test]
fn a_note_off_the_paper_is_listed() {
    let (mut s, _) = plate();
    let (sheet, _) = drawn(&mut s);
    let note = |s: &mut Session, at: [f64; 2]| {
        run(s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": at, "content": "General"}))["note"].clone()
    };
    note(&mut s, [20.0, 20.0]);
    assert!(of_kind(&checked(&mut s, json!({})), "outside_sheet").is_empty());
    let off = note(&mut s, [1000.0, 20.0]);
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "outside_sheet"), [named("note", &off)], "{reply}");
}

/// A note that prints nothing, its one field having no value, isn't on the paper or off it: it is never
/// outside the sheet.
#[test]
fn a_note_that_prints_nothing_is_not_outside_the_sheet() {
    let (mut s, _) = plate();
    let (sheet, _) = drawn(&mut s);
    let content = json!([{"field": {"source": "component", "key": "part_number"}}]);
    run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": ids::encode(sheet)}, "at": [20, 20], "content": content}));
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "outside_sheet").is_empty(), "{reply}");
    assert!(of_kind(&reply, "failed").is_empty(), "{reply}");
}

/// The stored field parts are small; only their expanded value crosses the paper-text limit.
/// Trailing spaces in the sheet name keep glyph work small and are preserved by its name rule.
#[test]
fn a_sheet_note_refused_after_field_expansion_is_reported_when_checking_and_exporting() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let sheet_name = format!("I{}", " ".repeat(64));
    let limit = solidcraft_sketch::MAX_PAPER_TEXT_CHARS;
    assert_eq!(63 * sheet_name.chars().count() + 1, limit);
    run(&mut s, "drawing.create", json!({"standard_views": false, "first_sheet_name": sheet_name, "omit_first_sheet_title_block": true}));
    let sheet = ids::encode(s.drawing(CHECK).unwrap().sheets[0].id);
    let content = |tail: &str| {
        let mut parts = vec![Part::Field { source: Source::Sheet, key: "name".into(), format: Format::default() }; 63];
        parts.push(Part::Text(tail.into()));
        Content(parts)
    };
    let [drawn, refused] = [(20, "I"), (40, "II")].map(|(y, tail)| {
        let stored = content(tail);
        assert_eq!(stored.0.len(), solidcraft_geom::cell::MAX_PARTS);
        stored.validate().unwrap();
        run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": [20, y], "content": stored, "cap_mm": 0.5}))["note"].clone()
    });
    s.drawing(CHECK).unwrap().validate().unwrap();
    let drawing = s.open_drawing.unwrap();
    let mut s = reopened(&mut s, drawing, "expanded-sheet-note.sc");
    s.drawing(CHECK).unwrap().validate().unwrap();
    for (note, tail) in [(&drawn, "I"), (&refused, "II")] {
        let saved = run(&mut s, "drawing.note.inspect", json!({"note": note}));
        assert_eq!(saved["record"]["content"], json!(content(tail)), "{saved}");
        assert_eq!(saved["text"].as_str().unwrap().chars().count(), limit + tail.len() - 1, "{saved}");
    }
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "failed"), [named("note", &refused)], "{reply}");
    let finding = reply["findings"].as_array().unwrap().iter().find(|f| f["kind"] == "failed").unwrap();
    assert!(finding["why"].as_str().unwrap().contains(&format!("a text on paper is at most {limit} characters")), "{finding}");
    let export = run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "svg"}));
    let notes = export["notes"].as_array().unwrap();
    let state = |id: &Value| notes.iter().find(|entry| &entry["note"] == id).unwrap();
    assert_eq!(state(&drawn)["drawn"], true);
    assert_eq!(state(&refused)["drawn"], false);
    assert_eq!(state(&refused)["status"], "ok");
    assert_eq!(state(&refused)["why"], finding["why"]);
}

/// [`plate`] with a component, Bolt, a 10 mm cube above it, on revolute joint Turn about Z, and an
/// exploded view, Apart, that moves the Bolt up 50 mm; [`drawn`]'s sheet and front view, with what
/// `annotate` adds on that view; then the view set by `apart`, as a file can hold it. The session, the
/// view, and the plate's feature.
fn drawn_apart(
    annotate: impl FnOnce(&mut Session, u64),
    apart: impl FnOnce(&Session, &mut solidcraft_doc::drawing_view::ViewOverrides),
) -> (Session, u64, u64) {
    let (mut s, _) = plate();
    let bolt = run(&mut s, "component.create", json!({"name": "Bolt"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20], "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // An exploded view pulls components apart, so the design needs two.
    run(&mut s, "component.create", json!({"name": "Nut"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 20], "body_name": "Nut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": bolt, "translate": [0, 0, 50]}]}));
    let at = json!({"occurrence": 0, "point": [0, 0, 20], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "name": "Turn", "a": 0, "b": "Bolt", "at": at}));
    let plate = s.doc.features[0].id;
    let (_, view) = drawn(&mut s);
    annotate(&mut s, view);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == view).unwrap();
    apart(&s, &mut Arc::make_mut(record).settings);
    s.doc_mut().put_drawing(Arc::new(d));
    (s, view, plate)
}

/// [`drawn_apart`] with the view drawing Apart.
fn exploded(annotate: impl FnOnce(&mut Session, u64)) -> (Session, u64, u64) {
    drawn_apart(annotate, |s, set| set.exploded = Some(solidcraft_doc::drawing_view::Exploded::View(s.doc.assembly.exploded[0].id)))
}

/// [`drawn_apart`] with the view in a position of its own: Turn at half a radian.
fn posed(annotate: impl FnOnce(&mut Session, u64)) -> (Session, u64, u64) {
    use solidcraft_doc::drawing_view::{JointPose, Pose};
    drawn_apart(annotate, |s, set| {
        let turn = s.doc.assembly.joints.iter().find(|j| j.name == "Turn").unwrap().id;
        set.pose = Some(Pose::Joints(vec![JointPose { joint: turn, values: vec![0.5] }].into()));
    })
}

/// The why of each finding of `kind`, as (kind of record, id, why), sorted.
fn whys(reply: &Value, kind: &str) -> Vec<(String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let of = reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == kind);
    let mut all: Vec<_> = of.map(|f| (text(&f["object"]["kind"]), text(&f["object"]["id"]), text(&f["why"]))).collect();
    all.sort();
    all
}

/// A dimension on a view drawing an exploded view is checked as any view's (#13048): it is drawn, so
/// nothing lists it out of date.
#[test]
fn a_dimension_on_an_exploded_view_is_checked_as_any_views() {
    let (mut s, ..) = exploded(|s, view| {
        length(s, view, [50.0, 0.0, 0.0]);
    });
    let reply = checked(&mut s, json!({}));
    assert!(whys(&reply, "out_of_date").is_empty(), "{reply}");
}

/// A dimension on a view in a position of its own is checked as any view's, as an exploded view's is:
/// not out of date, and it covers the plate, whose bottom front edge it measures.
#[test]
fn a_dimension_on_a_posed_view_is_checked_as_any_views_and_covers_its_feature() {
    let mut width = Value::Null;
    let (mut s, _, plate) = posed(|s, view| width = length(s, view, [50.0, 0.0, 0.0]));
    let reply = checked(&mut s, json!({}));
    assert!(whys(&reply, "out_of_date").is_empty(), "{reply}");
    assert_eq!(coverage_of(&reply, plate)["by"], json!([{"kind": "dimension", "id": width}]), "{reply}");
}

/// A dimension on a view drawing an exploded view covers the plate, whose bottom front edge it
/// measures, and still does once the view is drawn assembled again.
#[test]
fn a_dimension_on_an_exploded_view_covers_its_feature_drawn_either_way() {
    let mut width = Value::Null;
    let (mut s, view, plate) = exploded(|s, view| width = length(s, view, [50.0, 0.0, 0.0]));
    let reply = checked(&mut s, json!({}));
    assert_eq!(coverage_of(&reply, plate)["by"], json!([{"kind": "dimension", "id": width}]), "{reply}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"exploded": "assembled"}}));
    let reply = checked(&mut s, json!({}));
    assert_eq!(coverage_of(&reply, plate)["by"], json!([{"kind": "dimension", "id": width}]), "{reply}");
}

/// A note's branch that loses its edge is a finding of its own, naming the branch by its number; the
/// note's anchor, on the view itself, stands.
#[test]
fn a_notes_lost_branch_is_listed_by_its_number() {
    let (mut s, chamfer) = plate();
    let (_, view) = drawn(&mut s);
    let add =
        json!({"anchor": {"view": ids::encode(view)}, "at": [60, 40], "content": "Break", "branches": [{"edge": [50, 0, 0]}, {"edge": [50, 0, 8]}]});
    let note = run(&mut s, "drawing.note.add", add)["note"].clone();
    assert!(of_kind(&checked(&mut s, json!({})), "lost").is_empty());
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": chamfer}));
    });
    let reply = checked(&mut s, json!({}));
    let lost = whys(&reply, "lost");
    assert_eq!(lost.iter().map(|(kind, id, _)| (kind.as_str(), id.as_str())).collect::<Vec<_>>(), [("note", note.as_str().unwrap())], "{reply}");
    assert!(lost[0].2.starts_with("branch 2: "), "{reply}");
}

/// A note covers what each of its leaders points at: a branch on the chamfer's edge covers the
/// chamfer, though the note's anchor is the view itself.
#[test]
fn a_notes_branch_covers_the_feature_it_points_at() {
    let (mut s, chamfer) = plate();
    let (_, view) = drawn(&mut s);
    let add = json!({"anchor": {"view": ids::encode(view)}, "at": [60, 40], "content": "Break", "branches": [{"edge": [50, 0, 8]}]});
    let note = run(&mut s, "drawing.note.add", add)["note"].clone();
    let reply = checked(&mut s, json!({}));
    let entry = coverage_of(&reply, chamfer.as_u64().unwrap());
    assert_eq!((&entry["state"], &entry["by"]), (&json!("covered"), &json!([{"kind": "note", "id": note}])), "{reply}");
}

/// A note on the model of a view drawing an exploded view is checked as any view's note, as a
/// dimension there is: not out of date, and it covers the plate, whose bottom front edge it points at.
#[test]
fn a_note_on_an_exploded_view_is_checked_as_any_views_and_covers_its_feature() {
    let mut note = Value::Null;
    let (mut s, _, plate) = exploded(|s, view| note = note_on(s, view, [50.0, 0.0, 0.0]));
    let reply = checked(&mut s, json!({}));
    assert!(whys(&reply, "out_of_date").is_empty(), "{reply}");
    assert_eq!(coverage_of(&reply, plate)["by"], json!([{"kind": "note", "id": note}]), "{reply}");
}

/// Automatic groups belong to a view, but are absent from selectable objects; check their accepted
/// paper geometry once per view and preserve the identities of manual annotations.
#[test]
fn automatic_mark_findings_name_the_view_and_check_accepted_geometry() {
    use crate::drawing_scene::{AnnotationFailure, SheetObject};
    use cad_values::Seg2;
    use solidcraft_geom::paper::Group;

    let (mut s, _) = plate();
    let (sheet, view) = drawn(&mut s);
    let d = s.drawing("test").unwrap().clone();
    let mut shown = crate::drawing_scene::build(&s, &d, sheet).unwrap();
    let manual = view + 100_000;
    let line = |id| Group {
        object: id,
        kind: ObjectKind::CentreMark,
        items: vec![Item::Stroke {
            path: vec![Seg2::Line { a: Vec2::new(-2.0, 10.0), b: Vec2::new(2.0, 10.0) }],
            closed: false,
            width_mm: 0.18,
            pattern: None,
        }],
    };
    shown.scene.groups.extend([line(view), line(view), line(manual)]);
    shown.objects.push(SheetObject {
        object: manual,
        kind: ObjectKind::CentreMark,
        bounds_mm: Aabb2 { min: Vec2::new(-2.0, 10.0), max: Vec2::new(2.0, 10.0) },
        boundary_mm: None,
    });
    shown.annotation_failures.extend([
        AnnotationFailure { object: view, view, kind: ObjectKind::CentreMark, reason: "automatic failure".into() },
        AnnotationFailure { object: manual, view, kind: ObjectKind::CentreMark, reason: "manual failure".into() },
    ]);
    let findings = on_sheet(&d, sheet, shown).unwrap();
    let count = |kind, what, id| findings.iter().filter(|f| f.kind == kind && f.object.kind == what && f.object.id == ids::encode(id)).count();
    assert_eq!(count(FindingKind::OutsideSheet, CheckedKind::View, view), 1);
    assert_eq!(count(FindingKind::OutsideSheet, CheckedKind::CentreMark, manual), 1);
    assert_eq!(count(FindingKind::Failed, CheckedKind::View, view), 1);
    assert_eq!(count(FindingKind::Failed, CheckedKind::CentreMark, manual), 1);
    assert_eq!(count(FindingKind::Failed, CheckedKind::CentreMark, view), 0);
}

/// A note is held to the paper by the extent its alignment gives it: one at 15 mm from the sheet's
/// edge is on it when it starts there, and half off it when it is centred there or ends there; starting
/// 34 mm from the right edge of the A2 sheet (594 mm) it runs off that side.
#[test]
fn a_note_is_checked_where_its_alignment_puts_it() {
    let (mut s, _, _, _) = assembly();
    let params = json!({"anchor": {"sheet": "Sheet 1"}, "at": [15, 60], "content": "2 x 8.5mm Holes - Smooth Bore"});
    let note = run(&mut s, "drawing.note.add", params)["note"].clone();
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "outside_sheet").is_empty(), "{reply}");
    for align in ["centre", "right"] {
        run(&mut s, "drawing.note.edit", json!({"note": note, "set": {"align": align}}));
        let reply = checked(&mut s, json!({}));
        assert_eq!(of_kind(&reply, "outside_sheet"), [named("note", &note)], "{align}: {reply}");
    }
    run(&mut s, "drawing.note.edit", json!({"note": note, "set": {"align": "left", "at": [560, 60]}}));
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "outside_sheet"), [named("note", &note)], "{reply}");
}

/// A note on the sheet is listed when its text lies over a view's lines, naming the view (#34905). The
/// front view is a rectangle [200, 300] x [175, 185]: a 3.5 mm text inside it, or beside it, touches
/// none of its lines and isn't listed; one across its left side is.
#[test]
fn a_note_over_a_views_lines_is_listed_and_one_on_blank_paper_is_not() {
    let (mut s, front, _) = plate_views();
    let add = json!({"anchor": {"sheet": "Sheet 1"}, "at": [210, 180], "content": "General notes"});
    let note = run(&mut s, "drawing.note.add", add)["note"].clone();
    for at in [[210, 180], [210, 200]] {
        run(&mut s, "drawing.note.edit", json!({"note": note, "set": {"at": at}}));
        let reply = checked(&mut s, json!({}));
        assert_eq!(reply["findings"], json!([]), "{at:?}: {reply}");
    }
    run(&mut s, "drawing.note.edit", json!({"note": note, "set": {"at": [195, 180]}}));
    let reply = checked(&mut s, json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let why = format!("it is drawn over the lines of views: {}", front.as_str().unwrap());
    let expected = json!([{"kind": "overlapping_views", "sheet": sheet, "object": {"kind": "note", "id": note}, "why": why}]);
    assert_eq!(reply["findings"], expected, "{reply}");
}

/// A note's leader may cross the view it points at: from a text above the front view to the plate's
/// bottom edge it runs over the top edge, and nothing is listed. The same note's text moved onto the
/// top edge, 5 mm above the view's centre, is listed with its own view (#34905).
#[test]
fn a_notes_own_leader_over_its_view_is_not_listed_and_its_text_is() {
    let (mut s, front, _) = plate_views();
    let edge = json!({"edge": {"view": front, "edge": [50, 0, 0]}});
    let note = run(&mut s, "drawing.note.add", json!({"anchor": edge, "at": [10, 30], "content": "Break"}))["note"].clone();
    let reply = checked(&mut s, json!({}));
    assert_eq!(reply["findings"], json!([]), "{reply}");
    run(&mut s, "drawing.note.edit", json!({"note": note, "set": {"at": [10, 5]}}));
    let reply = checked(&mut s, json!({}));
    let why = format!("it is drawn over the lines of views: {}", front.as_str().unwrap());
    assert_eq!(whys(&reply, "overlapping_views"), [("note".to_string(), note.as_str().unwrap().to_string(), why)], "{reply}");
}

/// A round view is met where its circle runs, not by the box round it: a letter in the middle of an
/// 80 mm disc and one in the blank corner of its box (51 mm from the centre) aren't listed; one on its
/// rim is (#34905).
#[test]
fn a_note_inside_a_circle_or_in_the_corner_of_its_box_is_not_listed() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 10, "base": [0, 0, 0], "axis": "Z", "body_name": "Disc"}));
    run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}));
    let top = json!({"sheet": "Sheet 1", "view": "top", "position_mm": [250, 180], "scale": "1:1"});
    run(&mut s, "drawing.view.base", top);
    let add = json!({"anchor": {"sheet": "Sheet 1"}, "at": [250, 180], "align": "centre", "content": "A"});
    let note = run(&mut s, "drawing.note.add", add)["note"].clone();
    for (at, over) in [([250, 180], false), ([286, 216], false), ([290, 180], true)] {
        run(&mut s, "drawing.note.edit", json!({"note": note, "set": {"at": at}}));
        let reply = checked(&mut s, json!({}));
        let expected = if over { vec![named("note", &note)] } else { Vec::new() };
        assert_eq!(of_kind(&reply, "overlapping_views"), expected, "{at:?}: {reply}");
    }
}

/// A parts list whose bottom edge only touches the front view's top edge, y = 185, isn't listed; one
/// 9 mm lower lies over the front view and the left view beside it, and names both (#34905).
#[test]
fn a_parts_list_over_views_is_listed_and_one_touching_a_view_is_not() {
    let (mut s, front, left) = plate_views();
    let list = |s: &mut Session, y: i32| {
        let set = json!({"place": {"at": [170, y]}});
        run(s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": set}))["table"].clone()
    };
    // Its heading and its one row are 7 mm each. It starts at x = 170, over the left view's [120, 180], and is
    // wider than the 30 mm to the front view's [200, 300].
    list(&mut s, 199);
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "overlapping_views").is_empty(), "{reply}");
    let over = list(&mut s, 190);
    let reply = checked(&mut s, json!({}));
    let mut views = [front, left];
    views.sort_by_key(id);
    let why = format!("it is drawn over the lines of views: {}, {}", views[0].as_str().unwrap(), views[1].as_str().unwrap());
    assert_eq!(whys(&reply, "overlapping_views"), [("table".to_string(), over.as_str().unwrap().to_string(), why)], "{reply}");
}

/// The issue's case (#34905): a shaded isometric view with its edges, a note across the plate's long front
/// edges and a parts list across its back right edge: both are listed. An "A" on the shaded top face, touching no
/// line, isn't. Shaded without its edges the view is a picture alone, whose rectangle holds blank paper
/// too, so nothing on it is listed.
#[test]
fn a_note_and_a_parts_list_over_a_shaded_views_edges_are_listed() {
    let (mut s, _) = plate();
    run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}));
    let iso = json!({"sheet": "Sheet 1", "view": "iso", "position_mm": [250, 180], "scale": "1:1", "visual_style": "shaded_visible"});
    let view = run(&mut s, "drawing.view.base", iso)["view"].clone();
    let add = |s: &mut Session, at: [i32; 2], content: &str| {
        run(s, "drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": at, "content": content}))["note"].clone()
    };
    let note = add(&mut s, [195, 180], "General notes");
    add(&mut s, [236, 188], "A");
    let set = json!({"place": {"at": [240, 190]}});
    let table = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": set}))["table"].clone();
    let reply = checked(&mut s, json!({}));
    assert_eq!(of_kind(&reply, "overlapping_views"), [named("note", &note), named("table", &table)], "{reply}");
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"visual_style": "shaded"}}));
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "overlapping_views").is_empty(), "{reply}");
}

/// The Bolt of [`assembly`] on a sheet with no title block: its front view is [245, 255] x [130, 170], and
/// a parts list [220, 280] x [200, 240] stands above it, with a line between its two rows at y = 220 and
/// one column of texts, NAME and Bolt, that start 1.35 mm from its left side at the middle of each row.
/// The rest of each row is blank. The view, the list and the Bolt's occurrence.
fn list_above_a_view() -> (Session, Value, Value, u64) {
    let mut s = Session::default();
    let at = run(&mut s, "component.create", json!({"name": "Bolt"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "position_mm": [250, 150], "scale": "1:1"}))["view"].clone();
    let name = json!([{"field": {"source": "row", "key": "name"}}]);
    let columns = json!([{"name": "name", "heading": "NAME", "content": name, "width_mm": 60}]);
    let set = json!({"columns": columns, "row_height_mm": 20, "place": {"at": [220, 240]}});
    let table = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": set}))["table"].clone();
    (s, view, table, at)
}

/// Symbols of one piece or two: Tag, "A1" in a circle of radius 6 mm; Bar, a level line 20 mm long;
/// Frame, a rectangle 70 x 50 mm; and Word, "General". Each is centred on its insertion point.
fn marks(s: &mut Session) -> [Value; 4] {
    let line = |a: [i32; 2], b: [i32; 2]| json!({"type": "line", "a": a, "b": b});
    let circle = json!([{"type": "arc", "center": [0, 0], "radius": 6, "start": 0, "sweep": std::f64::consts::TAU}]);
    let sides = json!([line([-35, -25], [35, -25]), line([35, -25], [35, 25]), line([35, 25], [-35, 25]), line([-35, 25], [-35, -25])]);
    let text = |text: &str| json!({"text": {"at": [0, 0], "content": [{"text": text}], "align": "centre"}});
    let stroke = |path: Value, closed: bool| json!({"stroke": {"path": path, "closed": closed, "line": "visible"}});
    [
        ("Tag", json!([stroke(circle, true), text("A1")])),
        ("Bar", json!([stroke(json!([line([-10, 0], [10, 0])]), false)])),
        ("Frame", json!([stroke(sides, true)])),
        ("Word", json!([text("General")])),
    ]
    .map(|(name, pieces)| run(s, "drawing.symbol.define", json!({"name": name, "pieces": pieces}))["symbol"].clone())
}

/// Places `symbol` and checks: what the findings of `kind` say of it. It is taken off the sheet again.
fn marked(s: &mut Session, symbol: &Value, anchor: Value, at: [i32; 2], angle: i32, kind: &str) -> Vec<String> {
    let place = json!({"symbol": symbol, "anchor": anchor, "at": at, "angle": angle});
    let placed = run(s, "drawing.symbol.place", place)["placement"].clone();
    let reply = checked(s, json!({}));
    run(s, "drawing.symbol.placed.delete", json!({"placement": placed}));
    let found = whys(&reply, kind).into_iter();
    found.map(|(what, id, why)| if (what, id) == named("symbol", &placed) { why } else { panic!("{reply}") }).collect()
}

/// A balloon whose circle lies on a parts list, and one past the list whose leader runs through it, are
/// listed with the list (#34905). One below the list, one that touches its lower side, and one whose
/// leader passes the list's corner, only the box round it reaching over the list, aren't.
#[test]
fn a_balloon_or_its_leader_over_a_parts_list_is_listed() {
    let (mut s, view, table, at) = list_above_a_view();
    let edge = json!({"point": [5, 0, 0], "path": [at]});
    let balloon = run(&mut s, "drawing.balloon.add", json!({"view": view, "edge": edge, "at": [0, 40]}))["balloon"].clone();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let why = format!("it is drawn over parts lists: {}", table.as_str().unwrap());
    let listed = json!([{"kind": "overlapping_tables", "sheet": sheet, "object": {"kind": "balloon", "id": balloon}, "why": why}]);
    for (at, over) in [([0, 40], false), ([0, 45], false), ([-60, 90], false), ([0, 70], true), ([0, 105], true)] {
        run(&mut s, "drawing.balloon.edit", json!({"balloon": balloon, "set": {"at": at}}));
        let reply = checked(&mut s, json!({}));
        assert_eq!(reply["findings"], if over { listed.clone() } else { json!([]) }, "{at:?}: {reply}");
    }
}

/// A note on the line between a parts list's rows, across its left side, or on a word in it is listed
/// with the list (#34905). A remark on the blank paper of a cell and a note beside the list aren't. Over
/// two lists a note is listed once, with both in numeric id order.
#[test]
fn a_note_over_a_parts_lists_lines_or_texts_is_listed_and_one_in_a_blank_cell_is_not() {
    let (mut s, _, table, _) = list_above_a_view();
    let add = json!({"anchor": {"sheet": "Sheet 1"}, "at": [250, 205], "content": "OK"});
    let note = run(&mut s, "drawing.note.add", add)["note"].clone();
    let over = |s: &mut Session, at: [i32; 2]| {
        run(s, "drawing.note.edit", json!({"note": note, "set": {"at": at}}));
        whys(&checked(s, json!({})), "overlapping_tables")
    };
    let listed = |tables: &str| {
        let (what, id) = named("note", &note);
        [(what, id, format!("it is drawn over parts lists: {tables}"))]
    };
    for at in [[250, 205], [250, 230], [285, 210]] {
        assert!(over(&mut s, at).is_empty(), "{at:?}");
    }
    for at in [[250, 220], [216, 235], [222, 210]] {
        assert_eq!(over(&mut s, at), listed(table.as_str().unwrap()), "{at:?}");
    }
    let set = json!({"place": {"at": [250, 225]}});
    let second = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list", "set": set}))["table"].clone();
    let mut tables = [table, second];
    tables.sort_by_key(id);
    let both = format!("{}, {}", tables[0].as_str().unwrap(), tables[1].as_str().unwrap());
    // On the first list's row line and across the second's left side.
    assert_eq!(over(&mut s, [246, 220]), listed(&both));
}

/// A placed symbol is listed with the parts list when its text lies on the list's lines or its line runs
/// through a word of the list (#34905). A symbol's lines over the list's lines alone, a text in the blank
/// part of a cell, and a frame round the whole list aren't.
#[test]
fn a_symbol_over_a_parts_list_is_listed_where_a_text_is_hit() {
    let (mut s, _, table, _) = list_above_a_view();
    let [tag, bar, frame, _] = marks(&mut s);
    let why = format!("it is drawn over parts lists: {}", table.as_str().unwrap());
    let cases =
        [(&tag, [250, 220], true), (&bar, [225, 210], true), (&tag, [250, 205], false), (&bar, [280, 210], false), (&frame, [250, 220], false)];
    for (symbol, at, over) in cases {
        let found = marked(&mut s, symbol, json!({"sheet": "Sheet 1"}), at, 0, "overlapping_tables");
        assert_eq!(found, if over { vec![why.clone()] } else { Vec::new() }, "{at:?}");
    }
}

/// A placed symbol whose text lies on a view's lines is listed with the view, on the sheet or on that view
/// (#34905). Its lines may lie on the line they mark, and its text beside the line, so neither is. A text
/// set at a slant beside a view's corner isn't listed either, though the upright box round it holds the
/// corner; across the view's top side it is.
#[test]
fn a_symbols_text_over_a_views_lines_is_listed_and_its_lines_are_not() {
    let (mut s, view, ..) = list_above_a_view();
    let [tag, bar, _, word] = marks(&mut s);
    let why = format!("it is drawn over the lines of views: {}", view.as_str().unwrap());
    let (on_sheet, on_view) = (json!({"sheet": "Sheet 1"}), json!({"view": view}));
    let cases = [
        (&tag, &on_sheet, [245, 150], 0, true),
        (&tag, &on_view, [-5, 0], 0, true),
        (&tag, &on_sheet, [260, 150], 0, false),
        (&bar, &on_sheet, [255, 150], 0, false),
        (&word, &on_sheet, [250, 170], 45, true),
        (&word, &on_sheet, [242, 173], 45, false),
    ];
    for (symbol, anchor, at, angle, over) in cases {
        let found = marked(&mut s, symbol, anchor.clone(), at, angle, "overlapping_views");
        assert_eq!(found, if over { vec![why.clone()] } else { Vec::new() }, "{at:?}: {anchor}");
    }
}

/// A drawing as the program lays it out has no overlap to list (#34905): a sheet with its border and title
/// block, a view, two parts lists and a revision table where they go by default, with a balloon and a note
/// beside the view.
#[test]
fn a_drawing_laid_out_by_default_has_no_overlap() {
    let (mut s, view, table, at) = assembly();
    for kind in ["parts_list", "revision"] {
        run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": kind}));
    }
    let edge = json!({"point": [5, 0, 0], "path": [at]});
    run(&mut s, "drawing.balloon.add", json!({"view": view, "edge": edge, "at": [80, 20], "parts_list": table}));
    run(&mut s, "drawing.note.add", json!({"anchor": {"view": view}, "at": [40, -20], "content": "General notes"}));
    let reply = checked(&mut s, json!({}));
    assert!(found(&reply).iter().all(|(kind, ..)| !kind.starts_with("overlapping")), "{reply}");
}

/// A check made on a copy beside the window hands back what it drew: the next one draws nothing,
/// a changed view is the only one drawn again, and a new dimension draws none. The counts are of
/// views drawn on this thread; the copy's answer is the session's own.
#[test]
fn a_check_on_a_copy_draws_only_the_views_that_changed() {
    use crate::drawing_scene::built_views;
    let (mut s, _) = plate();
    let (sheet, front) = drawn(&mut s);
    // A second view of its own, so rescaling the first leaves it as it was.
    run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [300, 200]}));
    s.drawing_scenes = Default::default();
    // The check the window makes: on a copy, whose drawn views the session then keeps.
    let beside = |s: &mut Session| {
        let mut copy = s.scratch_as_shown();
        built_views::take();
        let reply = checked(&mut copy, json!({}));
        let drawn = built_views::take();
        s.take_drawing_read(copy);
        (reply, drawn)
    };
    let (first, drawn_first) = beside(&mut s);
    assert_eq!(drawn_first, 2, "{first}");
    let (again, drawn_again) = beside(&mut s);
    assert_eq!((drawn_again, &again), (0, &first), "an unchanged drawing draws nothing");
    built_views::take();
    assert_eq!(checked(&mut s, json!({})), first);
    assert_eq!(built_views::take(), 0, "nor does the session's own check");

    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "1:2"}}));
    assert_eq!(beside(&mut s).1, 1, "only the view rescaled");

    length(&mut s, front, [50.0, 0.0, 0.0]);
    assert_eq!(beside(&mut s).1, 0, "a dimension draws no view");
}

/// The assembly of #43638: a Base of aluminium and three steel Bolts, the first and its two copies; and a
/// drawing of it, open, with a front view that shows configuration `shows` and a parts list. `Default`,
/// which has all three, is active; `One bolt` leaves the copies out, `Two bolts` the first copy, `No bolts`
/// all three, `Loose` the Base and the first copy, and `Same` none. The view, the list and the sheet.
fn bolted(shows: &str) -> (Session, Value, Value, Value) {
    let mut s = Session::default();
    let bolt = run(&mut s, "component.create", json!({"name": "Bolt"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 100, "body_name": "Shank"}));
    run(&mut s, "material.assign", json!({"bodies": ["Shank"], "material": "Steel"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = run(&mut s, "component.create", json!({"name": "Base"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, -20], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Aluminum"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let [second, third] =
        [20, 40].map(|x| run(&mut s, "occurrence.copy", json!({"component": "Bolt", "translate": [x, 0, 0]}))["occurrence"].clone());
    run(&mut s, "config.configure", json!({"occurrences": [bolt, second, third, base]}));
    let [first, second, third, base] = [bolt, second, third, base].map(|occurrence| format!("suppress_occurrence:{occurrence}"));
    for (name, values) in [
        ("One bolt", json!({&second: true, &third: true})),
        ("Two bolts", json!({&second: true})),
        ("No bolts", json!({&first: true, &second: true, &third: true})),
        ("Loose", json!({&base: true, &second: true})),
        ("Same", json!({})),
    ] {
        run(&mut s, "config.row", json!({"name": name, "values": values}));
    }
    run(&mut s, "config.activate", json!({"row": "Default"}));
    let sheet = run(&mut s, "drawing.create", json!({}))["sheets"][0]["id"].clone();
    let base = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [120, 200], "configuration": shows});
    let view = run(&mut s, "drawing.view.base", base)["view"].clone();
    let list = run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}))["table"].clone();
    (s, view, list, sheet)
}

/// The `why` of the only `other_configuration` finding on `on`.
fn other_why(reply: &Value, on: &Value) -> String {
    let all = whys(reply, "other_configuration");
    let on: Vec<&(String, String, String)> = all.iter().filter(|(_, id, _)| *id == on.as_str().unwrap()).collect();
    assert_eq!(on.len(), 1, "{reply}");
    on[0].2.clone()
}

/// With every view on the sheet of `One bolt` and `Default` active, the title block's mass and the list's
/// quantity are `Default`'s, and each is listed with both numbers and what to do (#43638). Its material is
/// the same in both and isn't listed. A view of the active configuration beside it, or that configuration
/// made active, leaves nothing to list, and so does another sheet; a mass typed over isn't the design's.
#[test]
fn a_sheet_that_shows_only_another_configuration_says_which_numbers_arent_its() {
    let (mut s, _, list, sheet) = bolted("One bolt");
    let reply = checked(&mut s, json!({}));
    let mut both = vec![named("title_block", &sheet), named("table", &list)];
    both.sort();
    assert_eq!(of_kind(&reply, "other_configuration"), both, "{reply}");
    let advice = "activate `One bolt` before the drawing is printed or exported, or show in the views what is active";
    let from = "from the active configuration `Default`, but every view on the sheet shows `One bolt`";
    assert_eq!(other_why(&reply, &sheet), format!("its mass is \"0.37 kg\", {from}, where it is \"0.21 kg\": {advice}"));
    let quantity = other_why(&reply, &list);
    assert!(quantity.starts_with("its quantity in row ") && quantity.contains(" is \"3\", ") && quantity.contains("where it is \"1\""), "{quantity}");
    let finding = |on: &Value| {
        let of = |f: &&Value| f["kind"] == "other_configuration" && f["object"]["id"] == *on;
        reply["findings"].as_array().unwrap().iter().find(of).unwrap().clone()
    };
    assert!(finding(&sheet)["cell"].is_string() && finding(&list)["item"].is_string(), "{reply}");
    // One look changes nothing, and only the sheet asked for is told of.
    assert_eq!(checked(&mut s, json!({})), reply);
    let other = run(&mut s, "drawing.sheet.add", json!({"name": "Other"}))["sheet"].clone();
    assert!(of_kind(&checked(&mut s, json!({"sheet": other})), "other_configuration").is_empty());

    let cell = finding(&sheet)["cell"].as_str().unwrap().to_string();
    run(&mut s, "drawing.sheet.set", json!({"sheet": sheet, "title_block_overrides": {cell: "0.21 kg"}}));
    let typed = checked(&mut s, json!({}));
    assert_eq!(of_kind(&typed, "other_configuration"), [named("table", &list)], "{typed}");
    run(&mut s, "drawing.sheet.set", json!({"sheet": sheet, "title_block_overrides": null}));

    let base = json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 80]});
    let beside = run(&mut s, "drawing.view.base", base)["view"].clone();
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "other_configuration").is_empty(), "one view of the active configuration: {reply}");
    run(&mut s, "drawing.view.edit", json!({"view": beside, "set": {"configuration": "One bolt"}}));
    assert_eq!(of_kind(&checked(&mut s, json!({})), "other_configuration"), both);
    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "One bolt"})));
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "other_configuration").is_empty(), "the one shown is active: {reply}");
}

/// An export and a print of the sheet say of its title block and its parts list what the check does, in the
/// check's order (#43638).
#[test]
fn an_export_and_a_print_list_the_numbers_of_another_configuration_as_the_check_does() {
    let (mut s, _, list, sheet) = bolted("One bolt");
    let reply = checked(&mut s, json!({}));
    let found: Vec<Value> = reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "other_configuration").cloned().collect();
    let mut both = vec![named("title_block", &sheet), named("table", &list)];
    both.sort();
    assert_eq!(of_kind(&reply, "other_configuration"), both, "{reply}");
    let export = run(&mut s, "drawing.export", json!({"sheet": sheet}));
    assert_eq!(export["other_configuration"], json!(found), "{export}");
    let folder = folder("other-configuration");
    let print = run(&mut s, "drawing.print", json!({"path": folder.join("Drawing.pdf").to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(print["other_configuration"], json!(found), "{print}");
}

/// [`other_configuration`] makes a copy of the design only for a sheet whose every view shows another
/// configuration, one for each configuration, however many views show it, and none for a sheet with a view
/// of the active configuration, as the design is or by its name (#43638). Only its own copies are counted
/// here: no sheet is drawn or exported.
#[test]
fn a_sheet_of_the_active_configuration_makes_no_copy_of_the_design() {
    let (mut s, view, _, sheet) = bolted("One bolt");
    let read = |s: &Session| {
        let d = s.drawing("test").unwrap().clone();
        let mut sessions = ViewSessions::new(s);
        let found = other_configuration(s, &mut sessions, &d, &[id(&sheet)]).len();
        (found, sessions.copies())
    };
    assert_eq!(read(&s), (2, 1));
    let base = json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 80], "configuration": "One bolt"});
    let top = run(&mut s, "drawing.view.base", base)["view"].clone();
    assert_eq!(read(&s), (2, 1), "two views of one configuration");
    run(&mut s, "drawing.view.edit", json!({"view": top, "set": {"configuration": "active"}}));
    assert_eq!(read(&s), (0, 0), "one of them as the design is");
    for view in [&view, &top] {
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Default"}}));
    }
    assert_eq!(read(&s), (0, 0), "both of the active configuration by its name");
}

/// The mass by hand, as a title block prints it, of a steel rod (7.85 g/cm³) 64 mm across and `length` long with
/// an M64x6 thread cut along it: the thread takes, in each pitch P = 6, a ring as deep as 5H/8 (H = P√3/2),
/// 7P/8 wide at the surface and P/4 at its root.
fn rod_by_hand(length: f64) -> String {
    let (pitch, pi) = (6.0, std::f64::consts::PI);
    let (wide, narrow, deep) = (7.0 * pitch / 8.0, pitch / 4.0, 5.0 / 8.0 * pitch * 3f64.sqrt() / 2.0);
    let middle = 32.0 - deep / 3.0 * (wide + 2.0 * narrow) / (wide + narrow);
    let ring = (wide + narrow) / 2.0 * deep * 2.0 * pi * middle;
    format!("{:.2} kg", (pi * 32.0 * 32.0 - ring / pitch) * length * 7.85e-6)
}

/// The rod of [`rod_by_hand`], and a drawing of it, open, with a parts list and two views of `Same`. `Default`,
/// which is active, and `Same` have it 24 mm long, `Long` 36 mm and `Half` 12 mm; `Blank` suppresses its
/// thread. The two views and the sheet.
fn threaded_rod() -> (Session, [Value; 2], Value) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "l", "expression": "24 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 32, "height": "l", "body_name": "Rod"}));
    run(&mut s, "material.assign", json!({"bodies": ["Rod"], "material": "Steel"}));
    run(&mut s, "solid.thread", json!({"face": [32, 0, 12], "designation": "M64x6", "modeled": true}));
    run(&mut s, "config.configure", json!({"params": ["l"], "features": ["Thread1"]}));
    for (name, length) in [("Same", "24 mm"), ("Long", "36 mm"), ("Half", "12 mm")] {
        run(&mut s, "config.row", json!({"name": name, "values": {"l": length}}));
    }
    run(&mut s, "config.row", json!({"name": "Blank", "values": {"suppress:Thread1": true}}));
    drawn_twice(s, "Same")
}

/// A drawing of `s`, open, with `Default` active, a parts list and two views of `shows`. The two views and the sheet.
fn drawn_twice(mut s: Session, shows: &str) -> (Session, [Value; 2], Value) {
    run(&mut s, "config.activate", json!({"row": "Default"}));
    let sheet = run(&mut s, "drawing.create", json!({}))["sheets"][0]["id"].clone();
    run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}));
    let views = [100.0, 200.0].map(|x| {
        let base = json!({"sheet": sheet, "view": "front", "scale": "1:2", "position_mm": [x, 150], "configuration": shows});
        run(&mut s, "drawing.view.base", base)["view"].clone()
    });
    (s, views, sheet)
}

/// Each of `views` of configuration `shows`, with thread symbols as `symbols` says.
fn show(s: &mut Session, views: &[Value; 2], shows: &str, symbols: [bool; 2]) {
    for (view, symbols) in views.iter().zip(symbols) {
        run(s, "drawing.view.edit", json!({"view": view, "set": {"configuration": shows, "thread_symbols": symbols}}));
    }
}

/// What [`other_configuration`] tells of `sheet`'s title block and of its parts list, and how many copies of
/// the design it makes.
fn others_on(s: &Session, sheet: &Value) -> ([Option<String>; 2], usize) {
    let d = s.drawing("test").unwrap().clone();
    let mut sessions = ViewSessions::new(s);
    let found = other_configuration(s, &mut sessions, &d, &[id(sheet)]);
    let told = [CheckedKind::TitleBlock, CheckedKind::Table].map(|kind| {
        let mut of: Vec<String> = found.iter().filter(|f| f.object.kind == kind).map(|f| f.why.clone()).collect();
        assert!(of.len() < 2, "{of:?}");
        of.pop()
    });
    (told, sessions.copies())
}

/// A sheet whose views draw their modelled threads as symbols is told of another configuration without a
/// thread being cut for it (#43638): the design and the configuration are both read with the threads as
/// symbols. `Same` has nothing to list, and `Long` is told to have a different mass, with no number, as
/// that one is of uncut threads. Where a view has the threads cut, whichever of the two it is, its copy is the
/// only one made, and the mass is the one a title block prints.
#[test]
fn a_view_with_thread_symbols_tells_of_another_configuration_without_cutting_a_thread() {
    use solidcraft_doc::drawing_view::ViewConfiguration;
    let (short, long) = (rod_by_hand(24.0), rod_by_hand(36.0));
    assert_eq!((short.as_str(), long.as_str()), ("0.54 kg", "0.81 kg"), "0.61 kg and 0.91 kg with no thread cut");
    let (mut s, views, sheet) = threaded_rod();
    for symbols in [[true, true], [true, false], [false, true]] {
        show(&mut s, &views, "Same", symbols);
        let uncut = symbols == [true, true];
        assert_eq!(others_on(&s, &sheet), ([None, None], if uncut { 2 } else { 1 }), "symbols {symbols:?}");
    }
    for symbols in [[true, true], [true, false], [false, true], [false, false]] {
        show(&mut s, &views, "Long", symbols);
        let uncut = symbols == [true, true];
        let (told, copies) = others_on(&s, &sheet);
        let [Some(block), Some(list)] = &told else { panic!("symbols {symbols:?}: {told:?}") };
        let there = if uncut { "different".to_string() } else { format!("\"{long}\"") };
        let why = format!(
            "its mass is \"{short}\", from the active configuration `Default`, but every view on the sheet shows `Long`, where it is {there}:"
        );
        assert!(block.starts_with(&why), "symbols {symbols:?}: {block}");
        assert!(list.starts_with("its mass in row 1 is ") && list.contains("where it is different") == uncut, "symbols {symbols:?}: {list}");
        assert_eq!(copies, if uncut { 2 } else { 1 }, "symbols {symbols:?}");
    }

    // The two copies are the configuration's and the design's own, both with the symbols.
    show(&mut s, &views, "Long", [true, true]);
    {
        let d = s.drawing("test").unwrap().clone();
        let mut sessions = ViewSessions::new(&s);
        other_configuration(&s, &mut sessions, &d, &[id(&sheet)]);
        let mut view = d.resolve_view(id(&views[0])).unwrap();
        for configuration in [view.configuration.value, ViewConfiguration::Active] {
            view.configuration.value = configuration;
            let choice = sessions.choice(&view);
            assert!(sessions.made(&choice).is_some(), "{configuration:?}");
        }
    }

    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "Long"})));
    let cells = run(&mut s, "drawing.inspect", json!({}))["sheets"][0]["title_block_cells"].clone();
    let mass = cells.as_array().unwrap().iter().find(|cell| cell["name"] == "mass").unwrap();
    assert_eq!(mass["text"], long, "as the sheet prints once `Long` is active");
}

/// A configuration that suppresses every modelled thread has nothing uncut with the symbols: its mass is the
/// one it prints, so it is given, from one copy (#43638). That mass is also the design's own with no
/// thread cut, which is no reason to say nothing.
#[test]
fn another_configuration_with_no_thread_has_its_mass_given_with_thread_symbols() {
    let (mut s, views, sheet) = threaded_rod();
    show(&mut s, &views, "Blank", [true, true]);
    let blank = format!("{:.2} kg", std::f64::consts::PI * 32.0 * 32.0 * 24.0 * 7.85e-6);
    let (told, copies) = others_on(&s, &sheet);
    let [Some(block), Some(list)] = &told else { panic!("{told:?}") };
    assert!(block.contains(&format!("every view on the sheet shows `Blank`, where it is \"{blank}\":")), "{block}");
    assert!(list.starts_with("its mass in row 1 is ") && !list.contains("different"), "{list}");
    assert_eq!((blank.as_str(), copies), ("0.61 kg", 1));
}

/// A thread the active configuration suppresses and the one shown has (#46919): the title block's mass is told of
/// with the one of `Same`, its thread cut, as with the symbols the two would weigh the same.
#[test]
fn a_thread_only_another_configuration_has_is_told_of_with_thread_symbols() {
    let (mut s, views, sheet) = threaded_rod();
    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "Blank"})));
    show(&mut s, &views, "Same", [true, true]);
    let (told, copies) = others_on(&s, &sheet);
    let [Some(block), Some(list)] = &told else { panic!("{told:?}") };
    let why = "its mass is \"0.61 kg\", from the active configuration `Blank`, but every view on the sheet shows `Same`, where it is";
    assert!(block.starts_with(&format!("{why} \"{}\":", rod_by_hand(24.0))), "{block}");
    assert!(list.starts_with("its mass in row 1 is ") && !list.contains("different"), "{list}");
    assert_eq!(copies, 1);
}

/// Two rods of [`rod_by_hand`], 24 mm long, with the threads T and U, and the drawing of [`drawn_twice`] of `One`,
/// which suppresses T. In `Short` U is 12 mm long, in `Fade` it fades out over 18 mm instead of 1 mm, and in `Moved` its
/// rod is further away.
fn two_threaded_rods() -> (Session, [Value; 2], Value) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "24 mm"}));
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "100 mm"}));
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "1 mm"}));
    for (name, base, x, length, fade) in [("T", json!(0), 0, "24 mm", "1 mm"), ("U", json!("x"), 100, "t", "r")] {
        let rod = json!({"radius": 32, "height": 24, "base": [base, 0, 0], "operation": "new", "body_name": format!("Rod {name}")});
        run(&mut s, "solid.cylinder", rod);
        let (face, from) = ([x + 32, 0, 12], [x + 32, 0, 24]);
        let thread = json!({"name": name, "face": face, "designation": "M64x6", "modeled": true, "length": length, "from": from, "ease_out": fade});
        run(&mut s, "solid.thread", thread);
    }
    run(&mut s, "material.assign", json!({"bodies": ["Rod T", "Rod U"], "material": "Steel"}));
    run(&mut s, "config.configure", json!({"params": ["t", "x", "r"], "features": ["T"]}));
    run(&mut s, "config.row", json!({"name": "One", "values": {"suppress:T": true}}));
    for (name, param, value) in [("Short", "t", "12 mm"), ("Fade", "r", "18 mm"), ("Moved", "x", "150 mm")] {
        run(&mut s, "config.row", json!({"name": name, "values": {param: value}}));
    }
    drawn_twice(s, "One")
}

/// A configuration that suppresses one of two threads is told of also where its views have thread symbols (#43638),
/// though with no thread cut it weighs what the design does.
#[test]
fn another_configuration_with_one_of_two_threads_is_told_of_with_thread_symbols() {
    let (mut s, views, sheet) = two_threaded_rods();
    show(&mut s, &views, "One", [true, true]);
    let (told, _) = others_on(&s, &sheet);
    let [Some(block), Some(list)] = &told else { panic!("{told:?}") };
    assert!(block.starts_with("its mass is \"1.08 kg\", from the active configuration `Default`, "), "{block}");
    assert!(list.starts_with("its mass in row 1 is \"1.08"), "{list}");
}

/// A configuration with other threads that weighs what the design does with none cut, as one of them is suppressed,
/// shorter or fades out over more of its length, is read with them cut (#43638): what is told is what is told
/// beside a view with them cut. One whose threads are only in another place isn't, and has nothing to list.
#[test]
fn another_configuration_with_other_threads_has_its_mass_given_with_thread_symbols() {
    let (mut s, views, sheet) = two_threaded_rods();
    for (shows, mass) in [("One", "1.15 kg"), ("Short", "1.11 kg"), ("Fade", "1.11 kg")] {
        show(&mut s, &views, shows, [false, false]);
        let (cut, copies) = others_on(&s, &sheet);
        let why = format!("every view on the sheet shows `{shows}`, where it is \"{mass}\":");
        assert!(cut.iter().all(Option::is_some) && cut[0].as_ref().is_some_and(|block| block.contains(&why)), "{cut:?}");
        assert_eq!(copies, 1, "{shows}");
        show(&mut s, &views, shows, [true, true]);
        assert_eq!(others_on(&s, &sheet), (cut, 3), "{shows}: with the symbols, and then with its threads cut");
    }
    show(&mut s, &views, "Moved", [true, true]);
    assert_eq!(others_on(&s, &sheet), ([None, None], 2), "no thread is cut for it");
}

/// A configuration that places other parts than the active one is read with its threads cut where the two weigh the
/// same uncut (#43638): a part left out keeps its thread. Threaded is the rod of [`rod_by_hand`], and Plain
/// one with no thread. `Cut` places a Threaded, `Blank` a Plain, `Mixed` one of each and `Pair` two Threaded.
#[test]
fn another_configuration_with_a_plain_part_for_a_threaded_one_is_told_of_with_thread_symbols() {
    let mut s = Session::default();
    let [threaded, plain] = [("Threaded", 0), ("Plain", 100)].map(|(name, x)| {
        let placed = run(&mut s, "component.create", json!({"name": name}))["occurrence"].clone();
        run(&mut s, "solid.cylinder", json!({"radius": 32, "height": 24, "base": [x, 0, 0], "operation": "new", "body_name": name}));
        run(&mut s, "material.assign", json!({"bodies": [name], "material": "Steel"}));
        if name == "Threaded" {
            run(&mut s, "solid.thread", json!({"face": [32, 0, 12], "designation": "M64x6", "modeled": true}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        placed
    });
    let second = run(&mut s, "occurrence.copy", json!({"component": "Threaded", "translate": [200, 0, 0]}))["occurrence"].clone();
    run(&mut s, "config.configure", json!({"occurrences": [threaded, plain, second]}));
    let [threaded, plain, second] = [threaded, plain, second].map(|occurrence| format!("suppress_occurrence:{occurrence}"));
    for (name, values) in [
        ("Cut", json!({&plain: true, &second: true})),
        ("Blank", json!({&threaded: true, &second: true})),
        ("Mixed", json!({&second: true})),
        ("Pair", json!({&plain: true})),
    ] {
        run(&mut s, "config.row", json!({"name": name, "values": values}));
    }
    let (mut s, views, sheet) = drawn_twice(s, "Cut");
    for (active, shows, now, there) in
        [("Cut", "Blank", "0.54 kg", "0.61 kg"), ("Blank", "Cut", "0.61 kg", "0.54 kg"), ("Mixed", "Pair", "1.15 kg", "1.08 kg")]
    {
        with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": active})));
        show(&mut s, &views, shows, [false, false]);
        let (cut, _) = others_on(&s, &sheet);
        let [Some(block), Some(_)] = &cut else { panic!("{active}, {shows}: {cut:?}") };
        assert!(block.starts_with(&format!("its mass is \"{now}\"")) && block.contains(&format!("where it is \"{there}\":")), "{block}");
        show(&mut s, &views, shows, [true, true]);
        assert_eq!(others_on(&s, &sheet).0, cut, "{active}, {shows}: with the symbols");
    }
}

/// A configuration with another thread of the same size on the same length of its rod is read with it cut (#43638): as
/// symbols they are listed alike. `Default` has T, which stops square, `Listed` the cosmetic C and `Runout` S, which
/// fades out. U is on a second rod.
#[test]
fn another_configuration_with_another_thread_of_the_same_size_has_its_mass_given_with_thread_symbols() {
    let mut s = Session::default();
    for (name, x) in [("Rod", 0), ("Rod U", 100)] {
        run(&mut s, "solid.cylinder", json!({"radius": 32, "height": 24, "base": [x, 0, 0], "operation": "new", "body_name": name}));
    }
    run(&mut s, "material.assign", json!({"bodies": ["Rod", "Rod U"], "material": "Steel"}));
    run(&mut s, "solid.thread", json!({"name": "U", "face": [132, 0, 12], "designation": "M64x6", "modeled": true}));
    for (name, modeled) in [("S", true), ("C", false), ("T", true)] {
        let mut thread =
            json!({"name": name, "face": [32, 0, 12], "designation": "M64x6", "modeled": modeled, "length": "18 mm", "from": [32, 0, 24]});
        if name == "S" {
            thread["ease_out"] = json!("standard");
        }
        run(&mut s, "solid.thread", thread);
        if name != "T" {
            run(&mut s, "timeline.suppress", json!({"feature": name, "suppressed": true}));
        }
    }
    run(&mut s, "config.configure", json!({"features": ["T", "C", "S"]}));
    for (name, other) in [("Listed", "suppress:C"), ("Runout", "suppress:S")] {
        run(&mut s, "config.row", json!({"name": name, "values": {"suppress:T": true, other: false}}));
    }
    let (mut s, views, sheet) = drawn_twice(s, "Listed");
    for (shows, mass) in [("Listed", "1.15 kg"), ("Runout", "1.08 kg")] {
        show(&mut s, &views, shows, [false, false]);
        let (cut, _) = others_on(&s, &sheet);
        let [Some(block), Some(_)] = &cut else { panic!("{shows}: {cut:?}") };
        assert!(block.starts_with("its mass is \"1.10 kg\"") && block.contains(&format!("where it is \"{mass}\":")), "{block}");
        show(&mut s, &views, shows, [true, true]);
        assert_eq!(others_on(&s, &sheet), (cut, 3), "{shows}: with the symbols, and then with its threads cut");
    }
}

/// A parts list that picks its rows by their mass is told of a quantity that is different in another configuration
/// shown only with thread symbols (#43638): of two threaded bolts `One` has one, and the filter lets the bolt
/// through with its thread cut and without.
#[test]
fn a_quantity_in_a_list_filtered_by_mass_is_told_of_another_configuration_with_thread_symbols() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.cylinder", json!({"radius": 32, "height": 24, "body_name": "Rod"}));
    run(&mut s, "material.assign", json!({"bodies": ["Rod"], "material": "Steel"}));
    run(&mut s, "solid.thread", json!({"face": [32, 0, 12], "designation": "M64x6", "modeled": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": "Bolt", "translate": [100, 0, 0]}))["occurrence"].clone();
    run(&mut s, "config.configure", json!({"occurrences": [second]}));
    let suppressed = format!("suppress_occurrence:{second}");
    run(&mut s, "config.row", json!({"name": "One", "values": {&suppressed: true}}));
    let (mut s, views, sheet) = drawn_twice(s, "One");
    show(&mut s, &views, "One", [true, true]);
    filter_by_mass(&mut s, "0.");
    let ([_, list], _) = others_on(&s, &sheet);
    let list = list.unwrap();
    assert!(list.starts_with("its quantity in row 1 is \"2\", ") && list.contains("where it is \"1\""), "{list}");
}

/// The rows of the drawing's parts list, only those whose mass has `mass` in its text.
fn filter_by_mass(s: &mut Session, mass: &str) {
    let list = ids::encode(s.drawing("test").unwrap().tables.iter().next().unwrap().id);
    let filter = json!({"text": [{"column": "mass", "contains": mass}]});
    run(s, "drawing.table.edit", json!({"table": list, "set": {"filter": filter}}));
}

/// A parts list that picks its rows by their mass would have others with the threads uncut, so beside a
/// configuration shown only with thread symbols it isn't told to lack a row, or to have one that configuration
/// hasn't (#43638): `Same` has the same row, whether the filter is for the mass with the threads cut or for the
/// one without. A mass is told to be different as in any list. Beside a view with them cut the rows are compared.
#[test]
fn a_list_filtered_by_mass_lacks_no_row_of_another_configuration_with_thread_symbols() {
    let (mut s, views, sheet) = threaded_rod();
    show(&mut s, &views, "Same", [true, true]);
    for mass in ["0.54", "0.61"] {
        filter_by_mass(&mut s, mass);
        assert_eq!(others_on(&s, &sheet).0, [None, None], "the rows of {mass} kg");
    }
    filter_by_mass(&mut s, "0.54");
    for (symbols, copies) in [([true, true], 3), ([true, false], 1)] {
        show(&mut s, &views, "Long", symbols);
        let (told, made) = others_on(&s, &sheet);
        let [Some(block), Some(list)] = &told else { panic!("{told:?}") };
        assert!(block.contains(&format!("where it is \"{}\":", rod_by_hand(36.0))), "{block}");
        assert!(list.contains("where the list has no such row"), "{list}");
        assert_eq!(made, copies, "{symbols:?}");
    }
}

/// A parts list that picks its rows by their mass is told of a part that only another configuration has, shown with
/// thread symbols (#43638): beside a threaded Bolt of 0.54 kg, or 0.61 kg uncut, `More` has a Plate of 0.30 kg, which
/// `Less` leaves out. In `Thick` the Plate has 0.61 kg, and a list of the rows with 0.3 in their mass has none, also one
/// that doesn't print the masses. The sheet has no other mass.
#[test]
fn a_list_filtered_by_mass_lacks_a_part_of_another_configuration_with_thread_symbols() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "12 mm"}));
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.cylinder", json!({"radius": 32, "height": 24, "body_name": "Rod"}));
    run(&mut s, "solid.thread", json!({"face": [32, 0, 12], "designation": "M64x6", "modeled": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 32, "height": "h", "base": [100, 0, 0], "operation": "new", "body_name": "Disc"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "material.assign", json!({"bodies": ["Rod", "Disc"], "material": "Steel"}));
    run(&mut s, "config.configure", json!({"params": ["h"], "occurrences": [plate]}));
    let plate = format!("suppress_occurrence:{plate}");
    for (name, values) in [("Less", json!({&plate: true})), ("More", json!({&plate: false})), ("Thick", json!({"h": "24 mm"}))] {
        run(&mut s, "config.row", json!({"name": name, "values": values}));
    }
    run(&mut s, "config.activate", json!({"row": "Less"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = run(&mut s, "drawing.sheet.add", json!({"name": "List"}))["sheet"].clone();
    let list = run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}))["table"].clone();
    let views = [100.0, 200.0].map(|x| {
        let base = json!({"sheet": sheet, "view": "front", "scale": "1:2", "position_mm": [x, 150], "configuration": "More"});
        run(&mut s, "drawing.view.base", base)["view"].clone()
    });
    for mass in ["0.3", "0."] {
        filter_by_mass(&mut s, mass);
        for symbols in [[false, false], [true, true]] {
            show(&mut s, &views, "More", symbols);
            let (told, _) = others_on(&s, &sheet);
            let [None, Some(why)] = &told else { panic!("the rows of {mass} kg, {symbols:?}: {told:?}") };
            assert!(why.starts_with("it has no row for `Plate`, which is in the views"), "{why}");
        }
    }
    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "More"})));
    filter_by_mass(&mut s, "0.3");
    let mut columns = json!(s.drawing("test").unwrap().tables.iter().next().unwrap().table.columns);
    let mass = columns.as_array_mut().unwrap().iter_mut().find(|column| column["name"] == "mass").unwrap();
    mass["printed"] = json!(false);
    run(&mut s, "drawing.table.edit", json!({"table": list, "set": {"columns": columns}}));
    for symbols in [[false, false], [true, true]] {
        show(&mut s, &views, "Thick", symbols);
        let (told, _) = others_on(&s, &sheet);
        let [None, Some(why)] = &told else { panic!("the masses not printed, {symbols:?}: {told:?}") };
        assert!(why.starts_with("its quantity in row ") && why.contains("where the list has no such row"), "{why}");
    }
}

/// Two configurations shown, one of them only with thread symbols: each has what can be said of it (#43638).
#[test]
fn a_mass_of_cut_threads_is_given_beside_another_configuration_with_symbols() {
    let (mut s, [symbols, cut], sheet) = threaded_rod();
    run(&mut s, "drawing.view.edit", json!({"view": symbols, "set": {"configuration": "Long", "thread_symbols": true}}));
    run(&mut s, "drawing.view.edit", json!({"view": cut, "set": {"configuration": "Half"}}));
    let why = other_why(&checked(&mut s, json!({})), &sheet);
    let half = rod_by_hand(12.0);
    assert!(why.contains("different in `Long`") && why.contains(&format!("\"{half}\" in `Half`")), "{why}");
}

/// What a view does to where the parts are is left out of what its configuration prints (#43638): with
/// its exploded view deleted it is a placeholder, and the sheet is still told of, from one copy, also
/// beside a second view of that configuration, exploded or not.
#[test]
fn a_sheet_of_another_configuration_is_told_of_when_its_exploded_view_is_gone() {
    let (mut s, view, _, sheet) = bolted("One bolt");
    let assembled = others_on(&s, &sheet);
    assert!(matches!(assembled, ([Some(_), Some(_)], 1)), "{assembled:?}");
    let [apart, gone] = ["Apart", "Gone"].map(|name| {
        let moves = json!([{"occurrence": "Base", "translate": [0, 0, -30]}]);
        with_the_model(&mut s, |s| run(s, "explode.create", json!({"name": name, "moves": moves})))["view"].clone()
    });
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"exploded": gone}}));
    assert_eq!(others_on(&s, &sheet), assembled, "exploded");
    with_the_model(&mut s, |s| run(s, "explode.delete", json!({"view": gone})));
    assert_eq!(others_on(&s, &sheet), assembled, "its exploded view deleted");
    let base = json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 80], "configuration": "One bolt"});
    let top = run(&mut s, "drawing.view.base", base)["view"].clone();
    assert_eq!(others_on(&s, &sheet), assembled, "beside a view with its parts in place");
    run(&mut s, "drawing.view.edit", json!({"view": top, "set": {"exploded": apart}}));
    assert_eq!(others_on(&s, &sheet), assembled, "beside an exploded one");
}

/// A configuration with the same numbers has nothing to list. Views of two others are listed with both
/// names, where the number is neither's; and a list that lacks the part the views show says so (#43638).
#[test]
fn a_number_is_listed_only_where_no_configuration_shown_has_it() {
    let (mut s, view, list, sheet) = bolted("Same");
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "other_configuration").is_empty(), "{reply}");

    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "One bolt"}}));
    let base = json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 80], "configuration": "Two bolts"});
    let top = run(&mut s, "drawing.view.base", base)["view"].clone();
    let why = other_why(&checked(&mut s, json!({})), &sheet);
    assert!(why.contains("the views on the sheet show `One bolt`, `Two bolts`, where it is \"0.21 kg\" in `One bolt`, \"0.29 kg\" in `Two bolts`: activate the configuration this sheet is of"), "{why}");
    run(&mut s, "drawing.view.edit", json!({"view": top, "set": {"configuration": "Same"}}));
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "other_configuration").is_empty(), "the numbers are those of `Same`, which a view shows: {reply}");

    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "No bolts"})));
    let why = other_why(&checked(&mut s, json!({})), &list);
    assert!(why.starts_with("it has no row for `Bolt`, which is in the views: it lists the active configuration `No bolts`"), "{why}");
}

/// A list is told of by its first row in the list's order that differs, whether the list has that row
/// or not (#43667's review): `Loose` lacks the Base, the first row of `Same`, and has a Bolt less.
#[test]
fn a_list_is_told_of_by_its_first_row_that_differs() {
    let (mut s, _, list, _) = bolted("Same");
    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "Loose"})));
    let why = other_why(&checked(&mut s, json!({})), &list);
    assert!(why.starts_with("it has no row for `Base`, which is in the views"), "{why}");
}

/// A list that gathers by part number keeps its row when a configuration puts another part of that
/// number in the place of the first (#43667's review): the same numbers are no finding, and a
/// different quantity is told with the one of the configuration shown, not as a row that isn't there.
#[test]
fn a_row_of_a_part_number_is_the_same_row_when_its_parts_change() {
    let mut s = Session::default();
    let [left, right] = [("Left", 0), ("Right", 30)].map(|(name, x)| {
        let at = run(&mut s, "component.create", json!({"name": name}))["occurrence"].clone();
        let shank = format!("Shank {name}");
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 100, "corner": [x, 0, 0], "operation": "new", "body_name": shank}));
        run(&mut s, "material.assign", json!({"bodies": [shank], "material": "Steel"}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": "B-1"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        at
    });
    run(&mut s, "config.configure", json!({"occurrences": [left, right]}));
    let [left, right] = [left, right].map(|occurrence| format!("suppress_occurrence:{occurrence}"));
    for (name, values) in [("Default", json!({&right: true})), ("Other", json!({&left: true})), ("Both", json!({&left: false, &right: false}))] {
        run(&mut s, "config.row", json!({"name": name, "values": values}));
    }
    run(&mut s, "config.activate", json!({"row": "Default"}));
    let sheet = run(&mut s, "drawing.create", json!({}))["sheets"][0]["id"].clone();
    let base = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [120, 200], "configuration": "Other"});
    let view = run(&mut s, "drawing.view.base", base)["view"].clone();
    let list = run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}))["table"].clone();
    let reply = checked(&mut s, json!({}));
    assert!(of_kind(&reply, "other_configuration").is_empty(), "{reply}");
    // From one part to both of that number, and from both to the one that isn't the first.
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Both"}}));
    let why = other_why(&checked(&mut s, json!({})), &list);
    assert!(why.starts_with("its quantity in row 1 is \"1\", ") && why.contains("where it is \"2\""), "{why}");
    with_the_model(&mut s, |s| run(s, "config.activate", json!({"row": "Both"})));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Other"}}));
    let why = other_why(&checked(&mut s, json!({})), &list);
    assert!(why.starts_with("its quantity in row 1 is \"2\", ") && why.contains("where it is \"1\""), "{why}");
}
