use crate::tests::{id_of, sheet_of, w23_add_parts_list, w23_assert_table_on_paper};
use cad_values::Vec2;
use solidcraft_derive::json;

use super::*;
use crate::drawing_scene::tests::{reopened, with_the_model};
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = output_schema_for::<TableResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply) || id == DELETE, "{id}: {reply}");
    reply
}

/// `id` refuses `p`, leaving the drawing and the undo steps as they were: why.
fn refused(s: &mut Session, id: &str, p: Value) -> String {
    let (record, steps) = (s.drawing("test").ok().cloned(), s.undo.len());
    let message = s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} accepted {p}"));
    assert_eq!((s.drawing("test").ok().cloned(), s.undo.len()), (record, steps), "{id} {p}");
    message
}

/// A plate and a bolt placed twice in the design, its Bolt inside a component, and a drawing, open.
fn assembly() -> Session {
    let mut s = Session::default();
    for (name, part) in [("Plate", "P-100"), ("Bolt", "B-200")] {
        s.execute("component.create", &json!({"name": name})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": name})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.metadata.set", &json!({"component": name, "part_number": part})).unwrap();
    }
    s.execute("occurrence.copy", &json!({"component": "Bolt", "translate": [0, 50, 0]})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    s
}

fn inspected(s: &mut Session, id: u64) -> Value {
    let reply = s.execute(INSPECT, &json!({"table": ids::encode(id)})).unwrap();
    let schema = output_schema_for::<InspectResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// The open drawing's first sheet drawn: what it says of table `id`, and the box round its lines.
fn on_sheet(s: &Session, id: u64) -> (crate::drawing_scene::TableState, Option<Aabb2>) {
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap();
    let state = built.tables.iter().find(|t| t.table == id).cloned().unwrap();
    (state, built.objects.iter().find(|o| o.object == id).map(|o| o.bounds_mm))
}

/// Where the open drawing's first sheet anchors its tables.
fn space(s: &Session) -> Aabb2 {
    crate::drawing_table_paper::drawing_space(&s.drawing("test").unwrap().sheets[0])
}

fn near(a: Vec2, b: Vec2) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
}

/// Table `id` of `s`'s drawing with `change` made to its record, put in as a design file could hold it.
fn put_table(s: &mut Session, id: u64, change: impl FnOnce(&mut SheetTable)) {
    let mut d = (**s.drawing("test").unwrap()).clone();
    let at = d.tables.index_of(id).unwrap();
    change(Arc::make_mut(d.tables.get_mut(at).unwrap()));
    s.doc_mut().put_drawing(Arc::new(d));
}

/// The new parts list starts as the plan says: top right, headings on top, QTY, rows of 7 mm, listing
/// the design. A revision table starts at the bottom left. Each is one undo step, and reads back.
#[test]
fn a_new_table_has_its_defaults_and_saves() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let steps = s.undo.len();
    let list = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(s.undo.len(), steps + 1);
    let record = &list["record"];
    assert_eq!(record["place"], json!({"anchor": {"corner": "top_right", "offset_mm": [0.0, 0.0]}}), "{record}");
    assert_eq!((&record["table"]["heading"], &record["table"]["row_height_mm"]), (&json!("top"), &json!(7.0)));
    assert_eq!(record["table"]["columns"][1]["heading"], json!({"message": "drawing.paper.heading.quantity"}), "QTY, in the drawing's language");
    let names: Vec<_> = record["table"]["columns"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["item", "quantity", "name", "description", "material", "mass", "ballooned"], "a new list has no finish column");
    assert_eq!((&record["table"]["columns"][6]["name"], &record["table"]["columns"][6]["printed"]), (&json!("ballooned"), &json!(false)));
    // Never on paper: the sheet draws the list, but never this column.
    let svg = s.execute("drawing.export", &json!({"sheet": sheet, "format": "svg"})).unwrap();
    assert!(!svg["svg"].as_str().unwrap().to_lowercase().contains("ballooned"), "{svg}");
    assert_eq!(record["kind"]["parts_list"]["of"]["component"], json!(0));
    assert_eq!(record["kind"]["parts_list"]["mass"], json!({"unit": "kg", "decimals": 2}));
    let revisions = run(&mut s, ADD, json!({"sheet": "Sheet 1", "kind": "revision"}));
    assert_eq!(revisions["record"]["place"]["anchor"]["corner"], json!("bottom_left"), "{revisions}");
    assert_eq!(revisions["record"]["kind"], json!("revision"));
    assert_eq!(revisions.get("warnings"), None);

    let d = s.drawing("test").unwrap().clone();
    assert_eq!(d.tables.len(), 2);
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), *d);
    let listed = s.execute("drawing.inspect", &json!({})).unwrap();
    assert_eq!(listed["sheets"][0]["tables"].as_array().map(Vec::len), Some(2), "{listed}");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap().tables.len(), 1);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(*s.drawing("test").unwrap().clone(), *d);
}

/// A parts list draws at the top right of the drawing space, its heading and two rows 7 mm each by
/// the defaults; a revision table with no rows yet at the bottom left. Each is its own kind of object
/// in the scene, and the scene and an export both say each one is drawn.
#[test]
fn a_table_draws_where_its_record_says() {
    use solidcraft_geom::paper::ObjectKind;

    let mut s = assembly();
    let sheet = sheet_of(&s);
    let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let revisions = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"})));
    let drawing = space(&s);

    let (state, bounds) = on_sheet(&s, list);
    assert_eq!((state.drawn, state.failed, &state.why), (true, false, &None), "{state:?}");
    let bounds = bounds.unwrap();
    assert!(near(bounds.max, drawing.max), "{bounds:?} {drawing:?}");
    assert!((bounds.size().y - 3.0 * 7.0).abs() < 1e-9 && bounds.size().x > 0.0, "a heading and two rows: {bounds:?}");
    let (state, bounds) = on_sheet(&s, revisions);
    assert!(state.drawn, "{state:?}");
    assert!(near(bounds.unwrap().min, drawing.min), "{bounds:?} {drawing:?}");
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
    // A sheet's tables paint from its top down, whatever ids they have.
    let kinds: Vec<_> = built.objects.iter().filter(|o| o.object == list || o.object == revisions).map(|o| (o.object, o.kind)).collect();
    assert_eq!(kinds, [(list, ObjectKind::PartsList), (revisions, ObjectKind::RevisionTable)]);

    let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    let scene = s.execute("drawing.scene", &json!({"sheet": sheet})).unwrap();
    assert!(conforms(schema.as_value(), schema.as_value(), &scene), "{scene}");
    let words = |reply: &Value| reply["tables"].as_array().unwrap().iter().map(|t| (t["status"].clone(), t["drawn"].clone())).collect::<Vec<_>>();
    assert_eq!(words(&scene), vec![(json!("ok"), json!(true)); 2], "{scene}");
    let exported = s.execute("drawing.export", &json!({"sheet": sheet, "format": "svg"})).unwrap();
    assert_eq!(words(&exported), words(&scene), "{exported}");
    assert_eq!(exported["svg"], s.execute("drawing.export", &json!({"sheet": sheet, "format": "svg"})).unwrap()["svg"], "the same bytes");
}

/// Every kind of table a sheet saves is a table on the sheet (`ObjectKind::is_table`), so each
/// snaps to the drawing border, the title block and the other tables when placed or dragged. The
/// match names every kind with no catch-all: a table kind added later can't build until it is added
/// here, and to `kinds`.
#[test]
fn every_kind_of_table_is_a_table_on_the_sheet() {
    use solidcraft_doc::drawing::table::Kind;

    let mut s = assembly();
    let sheet = sheet_of(&s);
    let kinds = ["parts_list", "revision"];
    for kind in kinds {
        run(&mut s, ADD, json!({"sheet": sheet, "kind": kind}));
    }
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(d.tables.len(), kinds.len());
    for record in d.tables.iter() {
        match record.kind {
            Kind::PartsList(_) | Kind::Revision => {}
        }
        let kind = crate::drawing_table_paper::kind_of(record);
        assert!(kind.is_table(), "{kind:?}");
    }
}

/// A design of one part, with no component placed, lists that part (#19883): a row for it, item 1,
/// one of it, its heading and that row drawn.
#[test]
fn a_design_of_one_part_lists_the_part() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let sheet = sheet_of(&s);
    let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let reply = inspected(&mut s, list);
    assert_eq!((reply["status"].as_str(), reply["listed"].as_u64()), (Some("ok"), Some(1)), "{reply}");
    let rows = reply["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{reply}");
    let bounds = on_sheet(&s, list).1.unwrap();
    assert!((bounds.size().y - 2.0 * 7.0).abs() < 1e-9, "a heading and one row: {bounds:?}");
}

/// A part too light for the column's decimals is listed with two significant digits, never as zero.
#[test]
fn a_parts_list_never_prints_a_small_part_as_weighing_nothing() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 8, "width": 8, "height": 8, "body_name": "Pin"})).unwrap();
    s.execute("material.assign", &json!({"bodies": ["Pin"], "material": "Steel"})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let sheet = sheet_of(&s);
    let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let d = s.drawing("test").unwrap().clone();
    let table = d.tables.by_id(list).unwrap();
    let lettering = PaperFonts::new(&d.font, &d.language, true);
    let placed = place(&s, &d, table, drawing_space(&d.sheets[0]), &lettering).ok().unwrap();
    let words: Vec<&str> = placed.layout.rows.iter().flat_map(|row| &row.cells).flat_map(|cell| &cell.lines).map(|line| line.text.as_str()).collect();
    assert!(words.contains(&"0.0040"), "{words:?}");
}

/// A quantity worked out as 0.1 + 0.2 pieces is printed as 0.3, a tiny one with its digits, and the
/// bill of materials keeps the number itself (#46072).
#[test]
fn a_parts_list_prints_a_quantity_without_rounding_noise() {
    for (expression, printed, number) in [("0.1 + 0.2", "0.3", 0.1 + 0.2), ("0.1 + 0.7", "0.8", 0.1 + 0.7), ("0.0000025", "0.0000025", 0.0000025)] {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 8, "width": 8, "height": 8})).unwrap();
        s.execute("component.create", &json!({"name": "Clips", "virtual": true, "bom_quantity": expression})).unwrap();
        let bom = s.execute("assembly.bom", &json!({})).unwrap();
        assert!(bom["rows"].as_array().unwrap().iter().any(|row| row["quantity"] == json!(number)), "{bom}");
        s.execute("drawing.create", &json!({})).unwrap();
        let sheet = sheet_of(&s);
        let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
        let d = s.drawing("test").unwrap().clone();
        let table = d.tables.by_id(list).unwrap();
        let lettering = PaperFonts::new(&d.font, &d.language, true);
        let placed = place(&s, &d, table, drawing_space(&d.sheets[0]), &lettering).ok().unwrap();
        let words: Vec<&str> =
            placed.layout.rows.iter().flat_map(|row| &row.cells).flat_map(|cell| &cell.lines).map(|line| line.text.as_str()).collect();
        assert!(words.contains(&printed), "{expression}: {words:?}");
    }
}

/// A new parts list has no FINISH column, so its width and columns are what they were; a column named
/// `finish` added through the table's columns shows each part's finish property, or its free `finish`
/// property when it has none, and nothing for a part with neither.
#[test]
fn a_parts_list_starts_without_a_finish_column_and_prints_the_finish_once_added() {
    let mut s = assembly();
    // The model changes only with the drawing closed.
    let drawing = ids::encode(s.open_drawing.unwrap());
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("component.metadata.set", &json!({"component": "Plate", "finish": "Powder coat, RAL 9005, matt"})).unwrap();
    s.execute("component.metadata.set", &json!({"component": "Bolt", "properties": {"finish": "Zinc plate"}})).unwrap();
    s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
    let sheet = sheet_of(&s);
    let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let words = |s: &Session| {
        let d = s.drawing("test").unwrap().clone();
        let table = d.tables.by_id(list).unwrap();
        let lettering = PaperFonts::new(&d.font, &d.language, true);
        let placed = place(s, &d, table, drawing_space(&d.sheets[0]), &lettering).ok().unwrap();
        std::iter::once(&placed.layout.heading)
            .chain(&placed.layout.rows)
            .flat_map(|row| &row.cells)
            .flat_map(|cell| &cell.lines)
            .map(|line| line.text.clone())
            .collect::<Vec<String>>()
    };
    let before = words(&s);
    assert!(!before.iter().any(|w| w == "FINISH" || w == "Zinc plate" || w == "Powder coat, RAL 9005, matt"), "{before:?}");
    assert!(!s.drawing("test").unwrap().tables.by_id(list).unwrap().table.columns.iter().any(|c| c.name == "finish"));
    // The existing add-column workflow: the material's column, named for the finish.
    let columns = s.drawing("test").unwrap().tables.by_id(list).unwrap().table.columns.clone();
    let material = columns.iter().position(|c| c.name == "material").unwrap();
    let mut finish: Value = serde_json::to_value(&columns[material]).unwrap();
    finish["name"] = json!("finish");
    finish["heading"] = json!("FINISH");
    finish["content"] = serde_json::from_str(&finish["content"].to_string().replace("material", "finish")).unwrap();
    let mut all = serde_json::to_value(&columns).unwrap();
    all.as_array_mut().unwrap().insert(material + 1, finish);
    run(&mut s, EDIT, json!({"table": ids::encode(list), "set": {"columns": all}}));
    let after = words(&s);
    for word in ["FINISH", "Powder coat, RAL 9005, matt", "Zinc plate"] {
        assert!(after.iter().any(|w| w == word), "{word} in {after:?}");
    }
}

/// An offset moves an anchored table; a heading at the bottom keeps the same corner of the outline;
/// a free place names the outline's top left. A change of paper takes an anchored table along and
/// leaves a free one where it was.
#[test]
fn a_tables_place_follows_its_record_and_the_paper() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let table = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let free = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"place": {"at": [30, 200]}}})));
    let at = on_sheet(&s, table).1.unwrap();
    let was_free = on_sheet(&s, free).1.unwrap();
    assert!(near(Vec2::new(was_free.min.x, was_free.max.y), Vec2::new(30.0, 200.0)), "{was_free:?}");

    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"place": {"anchor": {"corner": "top_right", "offset_mm": [-5, -7]}}}}));
    let moved = on_sheet(&s, table).1.unwrap();
    assert!(near(moved.max, at.max + Vec2::new(-5.0, -7.0)), "{moved:?} {at:?}");
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"heading": "bottom"}}));
    let bottom = on_sheet(&s, table).1.unwrap();
    assert!(near(bottom.max, moved.max) && near(bottom.min, moved.min), "the same outline: {bottom:?} {moved:?}");

    // An assembly's drawing starts on A2: the paper grows to A1, set as a user sets it.
    let a2 = space(&s);
    s.execute("drawing.sheet.set", &json!({"sheet": sheet, "size": {"standard": "a1"}})).unwrap();
    let grown = space(&s).max - a2.max;
    assert!(grown.x > 0.0, "{grown:?}");
    assert!(near(on_sheet(&s, table).1.unwrap().max, bottom.max + grown), "it follows the paper");
    assert_eq!(on_sheet(&s, free).1, Some(was_free), "a free one stays");
}

/// Tables are anchored inside a sheet's drawing border, and on its paper when it has none.
#[test]
fn a_tables_space_is_inside_the_drawing_border() {
    let s = assembly();
    let mut sheet = (*s.drawing("test").unwrap().sheets[0]).clone();
    let paper = sheet.sheet.size_mm().unwrap();
    let border = sheet.border.as_ref().unwrap().layout(&sheet.sheet).unwrap().drawing_border;
    let space = crate::drawing_table_paper::drawing_space(&sheet);
    assert_eq!((space.min, space.max), (border.min, border.max));
    assert!(space.min.x > 0.0 && space.max.x < paper.x, "{space:?}");
    sheet.border = None;
    let bare = crate::drawing_table_paper::drawing_space(&sheet);
    assert_eq!((bare.min, bare.max), (Vec2::ZERO, paper));
}

/// A list of a component the design no longer has can't be read: it says why and draws nothing, the
/// sheet's other table still draws, and inspect says the same.
#[test]
fn a_table_that_cant_be_read_says_why_and_the_sheet_still_draws() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let good = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let bad = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    put_table(&mut s, bad, |table| {
        if let Kind::PartsList(list) = &mut table.kind {
            list.of.component = 999_999;
        }
    });
    let (state, bounds) = on_sheet(&s, bad);
    assert_eq!((state.drawn, state.failed, bounds), (false, true, None), "{state:?}");
    assert!(state.why.as_deref().is_some_and(|why| why.contains("999999")), "{state:?}");
    assert!(on_sheet(&s, good).0.drawn);
    let reply = inspected(&mut s, bad);
    assert_eq!((reply["status"].as_str(), reply.get("outline_mm")), (Some("failed"), None), "{reply}");
    assert_eq!(reply["why"].as_str(), state.why.as_deref());
    let scene = s.execute("drawing.scene", &json!({"sheet": sheet})).unwrap();
    let said = scene["tables"].as_array().unwrap().iter().find(|t| t["table"] == json!(ids::encode(bad))).cloned().unwrap();
    assert_eq!((said["status"].as_str(), said["drawn"].as_bool()), (Some("failed"), Some(false)), "{said}");
}

/// A parts list a file made that lists another design's file says why it can't be read and draws
/// nothing: it is never filled with the parts of the design the drawing is in (`Session::drawn`).
#[test]
fn a_list_of_a_linked_design_is_never_filled_from_this_one() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let table = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let linked = d.sources.iter().map(|source| source.id).max().unwrap() + 1;
    d.sources.push(solidcraft_doc::drawing::Source { id: linked, path: Some("plate.solidcraft".into()) });
    s.doc_mut().put_drawing(Arc::new(d));
    put_table(&mut s, table, |table| {
        if let Kind::PartsList(list) = &mut table.kind {
            list.of.source = linked;
        }
    });
    s.drawing("test").unwrap().validate().unwrap();
    let (state, bounds) = on_sheet(&s, table);
    assert_eq!((state.drawn, state.failed, bounds), (false, true, None), "{state:?}");
    assert!(state.why.as_deref().is_some_and(|why| why.contains("linked design")), "{state:?}");
    let reply = inspected(&mut s, table);
    assert_eq!((reply["status"].as_str(), reply["listed"].as_u64()), (Some("failed"), Some(0)), "{reply}");
}

/// An override may name its row by the part number the row shows: it is saved under that row's key,
/// so it holds when the list's order changes. One that names no row is kept as given, and said
/// (#29787).
#[test]
fn an_override_names_its_row_by_part_number() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let overrides = json!([{"row": "B-200", "column": "name", "text": "Bolt, M10"}, {"row": "Z-999", "column": "name", "text": "Lost"}]);
    let reply = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"overrides": overrides}}));
    let id = id_of(&reply);
    let d = s.drawing("test").unwrap();
    let record = d.tables.by_id(id).unwrap();
    let rows = crate::drawing_table_paper::rows_of(&s, d, record).unwrap();
    let bolt = rows.iter().find(|row| row.fields.get("part_number").is_some_and(|number| number == "B-200")).unwrap();
    let saved: Vec<(&str, &str)> = record.table.overrides.iter().map(|o| (o.row.as_str(), o.text.as_str())).collect();
    assert_eq!(saved, [(bolt.key.as_str(), "Bolt, M10"), ("Z-999", "Lost")], "{reply}");
    let said = |reply: &Value| reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let warnings = said(&reply);
    assert_eq!(warnings.iter().filter(|w| w.contains("`Z-999` names no row")).count(), 1, "{reply}");
    assert!(!warnings.iter().any(|w| w.contains("B-200")), "{reply}");

    // Edit says the same; an override by key, or none given, says nothing.
    let key = bolt.key.clone();
    let edited = run(&mut s, EDIT, json!({"table": ids::encode(id), "set": {"overrides": [{"row": "P-100", "column": "name", "text": "Plate"}]}}));
    let saved = &s.drawing("test").unwrap().tables.by_id(id).unwrap().table.overrides;
    assert!(saved.len() == 1 && saved[0].row != "P-100" && saved[0].row != key, "{edited}");
    assert!(!said(&edited).iter().any(|w| w.contains("names")), "{edited}");
    let edited = run(&mut s, EDIT, json!({"table": ids::encode(id), "set": {"overrides": [{"row": key, "column": "name", "text": "Bolt"}]}}));
    assert!(!said(&edited).iter().any(|w| w.contains("names")), "{edited}");
    let edited = run(&mut s, EDIT, json!({"table": ids::encode(id), "set": {"heading": "bottom"}}));
    assert!(!said(&edited).iter().any(|w| w.contains("names")), "{edited}");
}

/// Inspect gives what a placed table shows: its outline (the scene's box round it), each row with its
/// key and rectangle, a cell an override changed with the value it replaced, named by its column even
/// past a column that isn't printed, a filter that leaves nothing, and a word wider than its column.
/// It changes nothing.
#[test]
fn inspect_says_where_a_table_is_and_what_it_shows() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let table = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();
    let reply = inspected(&mut s, table);
    assert_eq!((reply["status"].as_str(), reply["listed"].as_u64()), (Some("ok"), Some(2)), "{reply}");
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));
    let bounds = on_sheet(&s, table).1.unwrap();
    let outline: Vec<f64> = reply["outline_mm"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert_eq!(outline, [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y]);
    let rows = reply["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let top = |row: &Value| row["rect_mm"][3].as_f64().unwrap();
    assert!((top(&rows[0]) - (outline[3] - 7.0)).abs() < 1e-9 && (top(&rows[1]) - (outline[3] - 14.0)).abs() < 1e-9, "{reply}");

    // DESCRIPTION, before MATERIAL, off the paper: the override still names MATERIAL.
    let mut columns = s.drawing("test").unwrap().tables.by_id(table).unwrap().table.columns.clone();
    columns.iter_mut().filter(|c| c.name == "description").for_each(|c| c.printed = false);
    let key = rows[0]["key"].as_str().unwrap().to_string();
    let overrides = json!([{"row": key, "column": "material", "text": "By hand"}]);
    let set = json!({"columns": serde_json::to_value(&columns).unwrap(), "overrides": overrides});
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": set}));
    let reply = inspected(&mut s, table);
    let changed = &reply["overrides"][0];
    assert_eq!((&changed["row"], &changed["column"], &changed["text"]), (&json!(key), &json!("material"), &json!("By hand")), "{reply}");

    let filter = json!({"text": [{"column": "name", "contains": "no such part"}]});
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"filter": filter, "overrides": []}}));
    let reply = inspected(&mut s, table);
    assert_eq!((reply["listed"].as_u64(), reply.get("rows")), (Some(2), None), "the filter leaves nothing: {reply}");

    columns.iter_mut().filter(|c| c.name == "name").for_each(|c| c.width_mm = Some(3.0));
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"filter": {}, "columns": serde_json::to_value(&columns).unwrap()}}));
    let reply = inspected(&mut s, table);
    assert!(reply["warnings"].as_array().unwrap().iter().any(|w| w["column"] == "name" && w["warning"] == "width"), "{reply}");
}

/// The window's sheet keeps its tables until what they read changes: drawn as a build draws them,
/// read again for a table's edit and not for nothing, and showing a part's new name once it opens again.
#[test]
fn the_window_keeps_a_table_until_what_it_reads_changes() {
    let mut s = assembly();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let table = id_of(&run(&mut s, ADD, json!({"sheet": ids::encode(sheet), "kind": "parts_list"})));
    let settled = |s: &mut Session| {
        crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) {}
        let view = crate::drawing_scene::extract(s, sheet).unwrap();
        let d = s.drawing("test").unwrap().clone();
        assert_eq!(*view.scene, crate::drawing_scene::build(s, &d, sheet).unwrap().scene, "as a build draws it");
        view
    };
    let first = settled(&mut s);
    assert!(first.tables.iter().any(|t| t.table == table && t.drawn), "{:?}", first.tables);
    assert_eq!(settled(&mut s).generation, first.generation, "nothing read again");

    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"row_height_mm": 9.0}}));
    let edited = settled(&mut s);
    assert_ne!(edited.generation, first.generation);
    // The model changes only with the drawing closed. Opened again, the list reads the part's new name.
    let drawing = ids::encode(s.open_drawing.unwrap());
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("component.rename", &json!({"component": "Bolt", "name": "Long bolt"})).unwrap();
    s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
    settled(&mut s);
    let d = s.drawing("test").unwrap().clone();
    let lettering = PaperFonts::new(&d.font, &d.language, true);
    let placed = place(&s, &d, d.tables.by_id(table).unwrap(), drawing_space(&d.sheets[0]), &lettering).ok().unwrap();
    let names: Vec<_> = placed.layout.rows.iter().flat_map(|row| &row.cells).flat_map(|cell| &cell.lines).map(|line| line.text.as_str()).collect();
    assert!(names.contains(&"Long bolt"), "the list shows the part's new name: {names:?}");
}

/// A table's words stand in its cells: each line on its baseline, its left, middle or right at the
/// anchor its layout gives as its column aligns. The scene carries their fonts, the export draws
/// each one, and a redraw gives the same scene.
#[test]
fn a_tables_words_stand_where_their_cells_say() {
    use solidcraft_geom::cell::HAlign;
    use solidcraft_geom::paper::Item;

    let mut s = assembly();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let table = id_of(&run(&mut s, ADD, json!({"sheet": ids::encode(sheet), "kind": "parts_list"})));
    let mut words = 0;
    for (align, along) in [(HAlign::Left, 0.0), (HAlign::Centre, 0.5), (HAlign::Right, 1.0)] {
        put_table(&mut s, table, |record| record.table.columns.iter_mut().for_each(|column| column.align = align.into()));
        let d = s.drawing("test").unwrap().clone();
        let scene = crate::drawing_scene::build(&s, &d, sheet).unwrap().scene;
        let lettering = PaperFonts::new(&d.font, &d.language, true);
        let record = d.tables.by_id(table).unwrap();
        let placed = place(&s, &d, record, drawing_space(&d.sheets[0]), &lettering).ok().unwrap();
        let group = scene.groups.iter().find(|g| g.object == table).unwrap();
        let mut runs: Vec<_> = group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run) } else { None }).collect();
        let lines: Vec<_> =
            std::iter::once(&placed.layout.heading).chain(&placed.layout.rows).flat_map(|row| &row.cells).flat_map(|cell| &cell.lines).collect();
        assert!(lines.iter().any(|line| line.text == "Bolt") && lines.iter().any(|line| line.text == "QTY"), "{lines:?}");
        assert_eq!(lines.len(), runs.len(), "{align:?}");
        words = lines.len();
        for line in lines {
            let at = runs.iter().position(|run| run.text == line.text && (run.origin.y - line.at.y).abs() < 1e-9).unwrap();
            let run = runs.swap_remove(at);
            assert!((run.origin.x + run.reach() * along - line.at.x).abs() < 1e-9, "{align:?} {line:?} {:?}", run.origin);
            assert_eq!(run.angle, 0.0);
        }
        assert!(!scene.fonts.is_empty());
        assert_eq!(scene, crate::drawing_scene::build(&s, &d, sheet).unwrap().scene, "the same scene on a redraw");
    }
    let exported = s.execute("drawing.export", &json!({"sheet": ids::encode(sheet), "format": "svg"})).unwrap();
    let svg = exported["svg"].as_str().unwrap();
    let group = svg.split(&format!("data-object=\"{table}\"")).nth(1).unwrap().split("</g>").next().unwrap();
    assert_eq!(group.matches("<path fill=\"#000\" stroke=\"none\" d=\"").count(), words, "each word is in the file: {group}");
}

/// A new table's headings print in the drawing's language (#19884), on the window's sheet as a build
/// draws them, and a change of the language reprints them; a word no catalog has prints its English.
/// A heading someone typed, saved as plain text as a 0.49.0 drawing saved every heading, prints as
/// typed in every language.
#[test]
fn a_tables_headings_print_in_the_drawings_language_and_typed_ones_as_typed() {
    use solidcraft_geom::paper::Item;

    crate::paper_words::install_test_catalogs();
    let mut s = assembly();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let table = id_of(&run(&mut s, ADD, json!({"sheet": ids::encode(sheet), "kind": "parts_list"})));
    let printed_in = |s: &mut Session, language: &str| {
        s.execute("drawing.set", &json!({"language": language})).unwrap();
        crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) {}
        let view = crate::drawing_scene::extract(s, sheet).unwrap();
        let d = s.drawing("test").unwrap().clone();
        assert_eq!(*view.scene, crate::drawing_scene::build(s, &d, sheet).unwrap().scene, "as a build draws it");
        let group = view.scene.groups.iter().find(|g| g.object == table).unwrap();
        group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None }).collect::<Vec<_>>()
    };
    let has = |words: &[String], word: &str| words.iter().any(|one| one == word);
    let french = printed_in(&mut s, "fr");
    assert!(has(&french, "REP") && has(&french, "QTÉ") && has(&french, "NAME") && !has(&french, "QTY"), "{french:?}");
    let german = printed_in(&mut s, "de");
    assert!(has(&german, "POS.") && has(&german, "MENGE") && !has(&german, "QTÉ"), "{german:?}");

    let mut columns = serde_json::to_value(&s.drawing("test").unwrap().tables.by_id(table).unwrap().table.columns).unwrap();
    let quantity = columns.as_array_mut().unwrap().iter_mut().find(|column| column["name"] == "quantity").unwrap();
    assert_eq!(quantity["heading"], json!({"message": "drawing.paper.heading.quantity"}));
    quantity["heading"] = json!("Stück");
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"columns": columns}}));
    for (language, item) in [("de", "POS."), ("fr", "REP"), ("en", "ITEM")] {
        let printed = printed_in(&mut s, language);
        assert!(has(&printed, "Stück") && has(&printed, item), "{language}: {printed:?}");
        assert!(!["MENGE", "QTÉ", "QTY"].iter().any(|word| has(&printed, word)), "{language}: {printed:?}");
    }
    let saved = serde_json::to_value(&s.drawing("test").unwrap().tables.by_id(table).unwrap().table.columns).unwrap();
    assert_eq!(saved.as_array().unwrap().iter().find(|column| column["name"] == "quantity").unwrap()["heading"], "Stück");
}

/// A parts list of an untitled design names its one row by the design's default name in the drawing's
/// language (#19884), as the design's tab shows it, and a change of the language reprints it. A name
/// someone typed prints as typed, even another language's word for Untitled.
#[test]
fn a_parts_list_names_an_untitled_design_in_the_drawings_language_and_a_typed_name_as_typed() {
    use solidcraft_geom::paper::Item;

    crate::paper_words::install_test_catalogs();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let table = id_of(&run(&mut s, ADD, json!({"sheet": ids::encode(sheet), "kind": "parts_list"})));
    let printed_in = |s: &mut Session, language: &str| {
        s.execute("drawing.set", &json!({"language": language})).unwrap();
        let d = s.drawing("test").unwrap().clone();
        let scene = crate::drawing_scene::build(s, &d, sheet).unwrap().scene;
        let group = scene.groups.iter().find(|g| g.object == table).unwrap();
        group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.clone()) } else { None }).collect::<Vec<_>>()
    };
    let has = |words: &[String], word: &str| words.iter().any(|one| one == word);
    assert_eq!(s.doc.name, "Untitled");
    for (language, name) in [("fr", "Sans titre"), ("de", "Ohne Titel"), ("en", "Untitled")] {
        let printed = printed_in(&mut s, language);
        assert!(has(&printed, name), "{language}: {printed:?}");
        assert!(["Sans titre", "Ohne Titel", "Untitled"].iter().filter(|other| has(&printed, other)).count() == 1, "{language}: {printed:?}");
    }
    s.doc_mut().name = "Sans titre".into();
    for language in ["de", "en"] {
        let printed = printed_in(&mut s, language);
        assert!(has(&printed, "Sans titre") && !has(&printed, "Ohne Titel"), "{language}: {printed:?}");
    }
}

/// A word no font can set is left off and its table says why; the table and the rest of its words
/// still draw. Here an override puts an unassigned code point in one cell.
#[test]
fn a_word_no_font_can_set_is_left_off_and_says_why() {
    use solidcraft_geom::paper::Item;

    let mut s = assembly();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let table = id_of(&run(&mut s, ADD, json!({"sheet": ids::encode(sheet), "kind": "parts_list"})));
    let texts = |s: &Session| {
        let d = s.drawing("test").unwrap().clone();
        let scene = crate::drawing_scene::build(s, &d, sheet).unwrap().scene;
        let group = scene.groups.iter().find(|g| g.object == table).cloned().unwrap();
        group.items.iter().filter(|item| matches!(item, Item::Text(_))).count()
    };
    let plain = texts(&s);
    assert_eq!(on_sheet(&s, table).0.why, None);
    let key = inspected(&mut s, table)["rows"][0]["key"].as_str().unwrap().to_string();
    // U+FFFF, a noncharacter no font maps: Unifont draws a box for unassigned code points (#26297).
    let overrides = json!([{"row": key, "column": "name", "text": "\u{FFFF}"}]);
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"overrides": overrides}}));
    let (state, bounds) = on_sheet(&s, table);
    assert!(state.drawn && !state.failed && bounds.is_some(), "{state:?}");
    assert!(state.why.as_deref().is_some_and(|why| why.contains('\u{FFFF}') && why.contains("can't set")), "{state:?}");
    assert_eq!(texts(&s) + 1, plain, "only that word goes");
    let scene = s.execute("drawing.scene", &json!({"sheet": ids::encode(sheet)})).unwrap();
    assert_eq!((&scene["tables"][0]["status"], &scene["tables"][0]["drawn"]), (&json!("ok"), &json!(true)), "{scene}");
    assert!(scene["tables"][0]["why"].as_str().is_some(), "{scene}");
}

/// The window's sheet never waits for the search for a font to fall back to: a table's word in a
/// script the drawing's font lacks leaves the table off until the search answers, and the settled
/// sheet is the one `build` gives (which waits). The character is this test's alone, so no other
/// test has searched for it first.
#[test]
fn a_tables_word_waits_for_its_font_off_the_windows_thread() {
    let mut s = assembly();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let table = id_of(&run(&mut s, ADD, json!({"sheet": ids::encode(sheet), "kind": "parts_list"})));
    crate::drawing_scene::extract(&mut s, sheet).unwrap();
    let key = inspected(&mut s, table)["rows"][0]["key"].as_str().unwrap().to_string();
    let overrides = json!([{"row": key, "column": "name", "text": "Bolt \u{30f5}"}]);
    run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"overrides": overrides}}));
    let started = std::time::Instant::now();
    let mut answer = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    assert!(answer.waiting_for_fonts, "the answer says its text is waiting");
    assert!(answer.tables.iter().all(|t| t.table != table), "off the sheet while it waits: {:?}", answer.tables);
    while crate::drawing_scene::step(&mut s) || answer.waiting_for_fonts {
        assert!(started.elapsed().as_secs() < 120, "the sheet never settled");
        std::thread::yield_now();
        answer = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    }
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(*answer.scene, crate::drawing_scene::build(&s, &d, sheet).unwrap().scene);
    assert!(answer.tables.iter().any(|t| t.table == table && t.drawn), "{:?}", answer.tables);
}

/// A list's sheet documents the component it starts with.
#[test]
fn a_new_list_lists_what_its_sheet_documents() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let bolt = s.doc.find_component("Bolt").unwrap();
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    s.execute("drawing.sheet.set", &json!({"sheet": sheet, "documents": {"source": source, "component": bolt}})).unwrap();
    let list = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(list["record"]["kind"]["parts_list"]["of"]["component"], json!(bolt), "{list}");
    let named = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"list": {"component": "root"}}}));
    assert_eq!(named["record"]["kind"]["parts_list"]["of"]["component"], json!(0), "{named}");
}

/// A component name two components share is refused as ambiguous, with both ids, not as a name
/// the design hasn't.
#[test]
fn a_list_of_a_component_name_two_components_share_says_so() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let (plate, bolt) = (s.doc.find_component("Plate").unwrap(), s.doc.find_component("Bolt").unwrap());
    s.doc_mut().components.iter_mut().filter(|c| c.id == plate).for_each(|c| c.name = "Bolt".into());
    let why = refused(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"list": {"component": "Bolt"}}}));
    assert!(why.contains("ambiguous component `Bolt`") && why.contains(&format!("{}, {}", plate.min(bolt), plate.max(bolt))), "{why}");
}

/// Placing a list saves what its view shows, once: the same numbers, one numbering however many lists
/// show the view, and the step after it doesn't save them again. A list of another view numbers that
/// view. An undo puts back the drawing and keeps the numbers, as a drawing's step puts back only the
/// drawing; no model is evaluated for it.
#[test]
fn placing_a_list_keeps_the_numbers_its_view_shows() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    // A model read, so with the drawing closed for it.
    let shown = |s: &mut Session| {
        let drawing = ids::encode(s.open_drawing.unwrap());
        s.execute("drawing.close", &json!({})).unwrap();
        let rows = s.execute("assembly.bom", &json!({"levels": "flat"})).unwrap()["rows"].clone();
        s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
        rows
    };
    let before = shown(&mut s);
    assert!(s.doc.assembly.item_numbers.is_empty());
    let (revision, model) = (s.revision, s.model.state());
    run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert!(Arc::ptr_eq(&model, &s.model.state()), "the model isn't evaluated");
    assert!(s.revision > revision);
    assert_eq!(s.doc.assembly.item_numbers.len(), 1);
    let rows = |v: &Value| v.as_array().unwrap().iter().map(|r| (r["item"].clone(), r["part_number"].clone())).collect::<Vec<_>>();
    assert_eq!(rows(&shown(&mut s)), rows(&before), "what it showed");

    let numbers = s.doc.assembly.item_numbers.clone();
    let second = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(s.doc.assembly.item_numbers, numbers, "one numbering for one view");
    let (one, two) = (s.drawing("test").unwrap().tables[0].kind.clone(), s.drawing("test").unwrap().tables[1].kind.clone());
    assert_eq!(one, two, "{second}");

    run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"list": {"levels": "top"}}}));
    assert_eq!(s.doc.assembly.item_numbers.len(), 2);
    let edited = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    run(&mut s, EDIT, json!({"table": ids::encode(edited), "set": {"list": {"levels": "all"}}}));
    assert_eq!(s.doc.assembly.item_numbers.len(), 3, "an edit to another view numbers that one");

    let numbers = s.doc.assembly.item_numbers.clone();
    while !s.drawing("test").unwrap().tables.is_empty() {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(s.doc.assembly.item_numbers, numbers, "the design's, not the drawing's");
}

/// A revision table numbers nothing, and a list a renumbered view keeps its numbers.
#[test]
fn a_saved_numbering_stays_as_it_is() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"}));
    assert!(s.doc.assembly.item_numbers.is_empty());
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("assembly.bom.renumber", &json!({"levels": "flat", "start": 10, "step": 10})).unwrap();
    let numbers = s.doc.assembly.item_numbers.clone();
    let drawing = ids::encode(s.doc.drawings[0].id);
    s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
    run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(s.doc.assembly.item_numbers, numbers);
}

const RENUMBER: &str = "drawing.parts_list.renumber";

/// `drawing.parts_list.renumber` with `p`: its reply, which conforms to the output schema the command declares.
fn renumber(s: &mut Session, p: Value) -> Value {
    let reply = s.execute(RENUMBER, &p).unwrap_or_else(|e| panic!("{RENUMBER} {p}: {e}"));
    let output = crate::find_command(RENUMBER).and_then(|c| c.output).unwrap_or_else(|| panic!("{RENUMBER} declares its output"));
    let schema = output();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

fn item(item: &str, part_number: &str) -> (String, String) {
    (item.into(), part_number.into())
}

/// A reply's rows as (item, part number), in its order: "1.2" for a row under row 1.
fn replied(reply: &Value) -> Vec<(String, String)> {
    let rows = reply["rows"].as_array().unwrap();
    rows.iter().map(|r| (r["item"].to_string().trim_matches('"').to_string(), r["part_number"].as_str().unwrap().to_string())).collect()
}

/// What parts list `id` prints, row by row, as (item, part number).
fn shown(s: &Session, id: u64) -> Vec<(String, String)> {
    let d = s.drawing("test").unwrap().clone();
    let table = d.tables.by_id(id).unwrap();
    let sheet = d.sheets.iter().find(|sheet| sheet.id == table.sheet).unwrap();
    let placed = place(s, &d, table, drawing_space(sheet), &PaperFonts::new(&d.font, &d.language, true)).ok().unwrap();
    let field = |fields: &std::collections::BTreeMap<String, String>, name: &str| fields.get(name).cloned().unwrap_or_default();
    placed.rows.iter().map(|row| (field(&row.fields, "item"), field(&row.fields, "part_number"))).collect()
}

/// [`gapped`]'s list renumbered with the defaults: its gaps closed in the order it shows.
fn closed() -> Vec<(String, String)> {
    vec![item("1", "B-200"), item("2", "A-050"), item("3", "G-400")]
}

/// `assembly`'s parts list, placed when it lists B-200 1 and P-100 2; then, in the model, a Bracket
/// (A-050, a 10 mm box at x = 100) takes 3, a virtual Grease (G-400) 4, and the Plate deleted leaves
/// the list at 1, 3, 4 (@sshwarts on #3874). By part number A-050 comes first, so a renumber in list
/// order moves the rows. The session, the list's id and the Bracket's occurrence.
fn gapped() -> (Session, u64, u64) {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let bracket = with_the_model(&mut s, |s| {
        let made = s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Bracket"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.metadata.set", &json!({"component": "Bracket", "part_number": "A-050"})).unwrap();
        s.execute("component.create", &json!({"name": "Grease", "virtual": true})).unwrap();
        s.execute("component.metadata.set", &json!({"component": "Grease", "part_number": "G-400"})).unwrap();
        s.execute("component.delete", &json!({"component": "Plate"})).unwrap();
        made["occurrence"].as_u64().unwrap()
    });
    assert_eq!(shown(&s, list), [item("1", "B-200"), item("3", "A-050"), item("4", "G-400")]);
    (s, list, bracket)
}

/// A front view at 1:1 on `sheet`, and a balloon in it on the Bracket's bottom front edge: the balloon's id.
fn ballooned(s: &mut Session, sheet: &str, bracket: u64) -> String {
    let view = s.execute("drawing.view.base", &json!({"sheet": sheet, "scale": "1:1"})).unwrap()["view"].clone();
    let edge = json!({"point": [105, 0, 0], "path": [bracket]});
    let added = s.execute("drawing.balloon.add", &json!({"view": view, "edge": edge, "at": [60, 40]})).unwrap();
    added["balloon"].as_str().unwrap().to_string()
}

/// The item balloon `id` shows.
fn balloon_item(s: &mut Session, id: &str) -> Value {
    s.execute("drawing.balloon.inspect", &json!({"balloon": id})).unwrap()["item"].clone()
}

/// A renumber with its defaults (start 1, step 1, order item) closes the gaps in the order the sheet
/// shows; balloons on every sheet follow, and nothing is evaluated.
#[test]
fn a_parts_list_renumber_closes_its_gaps_and_balloons_follow() {
    let (mut s, list, bracket) = gapped();
    let first = sheet_of(&s);
    let second = s.execute("drawing.sheet.add", &json!({"name": "Sheet 2"})).unwrap()["sheet"].as_str().unwrap().to_string();
    let balloons = [ballooned(&mut s, &first, bracket), ballooned(&mut s, &second, bracket)];
    for balloon in &balloons {
        assert_eq!(balloon_item(&mut s, balloon), json!("3"), "{balloon}");
    }
    let (evaluations, model) = (s.evaluations, s.model.state());
    let reply = renumber(&mut s, json!({}));
    assert_eq!(replied(&reply), closed(), "{reply}");
    assert_eq!((&reply["table"], &reply["levels"], &reply["numbered"]), (&json!(ids::encode(list)), &json!("flat"), &json!(true)), "{reply}");
    assert_eq!(shown(&s, list), closed(), "what the sheet prints");
    for balloon in &balloons {
        assert_eq!(balloon_item(&mut s, balloon), json!("2"), "{balloon}: every sheet's balloon reads the new number");
    }
    assert_eq!(s.evaluations, evaluations, "item numbers change no geometry");
    assert!(Arc::ptr_eq(&model, &s.model.state()), "the model isn't evaluated");
}

/// A renumber is one undo step of the drawing that Ctrl+Z in Drawing takes back and redo puts back;
/// Design's undo leaves it, a save keeps it, and a renumber changing nothing adds no step.
#[test]
fn a_parts_list_renumber_is_one_undo_step_of_the_drawing() {
    let (mut s, list, _) = gapped();
    let gaps = shown(&s, list);
    let (steps, evaluations, model) = (s.undo.len(), s.evaluations, s.model.state());
    renumber(&mut s, json!({}));
    assert_eq!(s.undo.len(), steps + 1, "one step");
    assert_eq!(s.undo.last().map(|step| step.part), Some(s.open_drawing), "a step of the drawing");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s, list), gaps, "Ctrl+Z in Drawing puts the numbers back");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(shown(&s, list), closed(), "redo renumbers again");
    assert_eq!(s.evaluations, evaluations, "neither evaluates the model");
    assert!(Arc::ptr_eq(&model, &s.model.state()));

    // A model step after it, undone in Design, takes only that step.
    s.model_focus = true;
    s.execute("component.metadata.set", &json!({"component": "Bolt", "description": "Bolt M6"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let bolt = s.doc.components.iter().find(|c| c.name == "Bolt").unwrap();
    assert_eq!(bolt.metadata.description(), None, "Design's undo took its own step");
    assert_eq!(shown(&s, list), closed(), "and left the drawing's renumber");
    s.model_focus = false;

    let drawing = s.open_drawing.unwrap();
    let opened = reopened(&mut s, drawing, "renumbered.solidcraft");
    assert_eq!(shown(&opened, list), closed(), "saved with the design");
    let steps = s.undo.len();
    assert_eq!(replied(&renumber(&mut s, json!({}))), closed());
    assert_eq!(s.undo.len(), steps, "nothing changed, no step");
}

/// A list whose view has no saved numbers (Design's undo took back the step before it was placed:
/// the list stays, the numbers go) renumbered from 10: Ctrl+Z in Drawing puts back the numbers it
/// showed, the view unnumbered again, and redo puts 10 back (CodeRabbit on #22861).
#[test]
fn a_first_renumber_of_an_unnumbered_view_is_undone_to_the_numbers_it_showed() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    s.model_focus = true;
    s.execute("component.metadata.set", &json!({"component": "Bolt", "description": "Bolt M6"})).unwrap();
    s.model_focus = false;
    let list = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    s.model_focus = true;
    s.execute("edit.undo", &json!({})).unwrap();
    s.model_focus = false;
    assert!(s.doc.assembly.item_numbers.is_empty(), "Design's undo took the saved numbers");
    let before = shown(&s, list);
    assert_eq!(before, [item("1", "B-200"), item("2", "P-100")]);
    renumber(&mut s, json!({"start": 10}));
    let renumbered = [item("10", "B-200"), item("11", "P-100")];
    assert_eq!(shown(&s, list), renumbered);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s, list), before, "Ctrl+Z in Drawing puts back the numbers it showed");
    assert!(s.doc.assembly.item_numbers.is_empty(), "and the view is unnumbered again");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(shown(&s, list), renumbered, "redo renumbers again");
}

/// A renumber inside a batch that is coalesced into one undo step (as Move/Copy does) keeps the
/// views it renumbered: one Ctrl+Z in Drawing puts the numbers back with the batch's other change.
#[test]
fn a_renumber_coalesced_into_one_step_is_undone_with_it() {
    let (mut s, list, _) = gapped();
    let gaps = shown(&s, list);
    let steps = s.undo.len();
    let table = ids::encode(list);
    let commands = vec![(RENUMBER.to_string(), json!({"table": table})), (EDIT.to_string(), json!({"table": table, "set": {"row_height_mm": 9.0}}))];
    let mut prepared = s.scratch().compute_commands(&commands, None).unwrap();
    prepared.coalesce_undo("Renumber and edit");
    s.accept_commands(prepared).unwrap();
    assert_eq!((shown(&s, list), s.undo.len()), (closed(), steps + 1), "both commands, one step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s, list), gaps, "one Ctrl+Z puts the numbers back");
    let height = &s.drawing("test").unwrap().tables.by_id(list).unwrap().table.row_height_mm;
    assert_eq!(*height, 7.0, "and the row height");
}

/// A drawing undo puts back only the view its renumber changed: a view renumbered in Design since
/// keeps its numbers, and a part added in between keeps a number of its own.
#[test]
fn a_drawing_undo_puts_back_only_the_views_it_renumbered() {
    let (mut s, flat, _) = gapped();
    let gaps = shown(&s, flat);
    let sheet = sheet_of(&s);
    let top = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"list": {"levels": "top"}}})));
    assert_eq!(replied(&renumber(&mut s, json!({"table": ids::encode(flat)}))), closed());
    s.model_focus = true;
    s.execute("assembly.bom.renumber", &json!({"levels": "top", "start": 10})).unwrap();
    s.execute("component.create", &json!({"name": "Washer", "activate": false})).unwrap();
    s.execute("component.metadata.set", &json!({"component": "Washer", "part_number": "W-500"})).unwrap();
    s.model_focus = false;
    let renumbered = shown(&s, top);
    assert_eq!(renumbered, [item("10", "A-050"), item("11", "B-200"), item("12", "G-400"), item("13", "W-500")]);

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s, top), renumbered, "the top view keeps the numbers Design gave it");
    let back = shown(&s, flat);
    assert_eq!(back[..3], gaps[..], "the flat view's numbers from before the renumber: {back:?}");
    let mut numbers: Vec<&str> = back.iter().map(|(n, _)| n.as_str()).collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), back.len(), "no two rows share a number: {back:?}");
    assert!(back.iter().any(|(_, part_number)| part_number == "W-500"), "the new part keeps a row: {back:?}");
}

/// A renumber takes a start and a step, the list's order by part number and the list's own view (in
/// all levels, within each parent), keeps locked rows, and finds its list.
#[test]
fn a_parts_list_renumber_takes_start_step_order_and_the_lists_view() {
    let (mut s, list, _) = gapped();
    let table = ids::encode(list);
    let r = renumber(&mut s, json!({"table": table, "start": 10, "step": 5}));
    assert_eq!(replied(&r), [item("10", "B-200"), item("15", "A-050"), item("20", "G-400")], "{r}");
    let r = renumber(&mut s, json!({"table": table, "order": "list"}));
    assert_eq!(replied(&r), [item("1", "A-050"), item("2", "B-200"), item("3", "G-400")], "by part number: {r}");
    assert_eq!(shown(&s, list), replied(&r));
    // A locked row keeps its number, and the others skip it.
    s.execute("assembly.bom.item.set", &json!({"levels": "flat", "row": "2", "locked": true})).unwrap();
    let r = renumber(&mut s, json!({"table": table, "start": 2}));
    assert_eq!(replied(&r), [item("2", "B-200"), item("3", "A-050"), item("4", "G-400")], "{r}");
    let flat = shown(&s, list);

    // A list of all levels: each level numbered on its own, within its parent; the flat view is left alone.
    with_the_model(&mut s, |s| {
        s.execute("component.create", &json!({"name": "Frame", "activate": false})).unwrap();
        s.execute("component.metadata.set", &json!({"component": "Frame", "part_number": "F-600"})).unwrap();
        s.execute("occurrence.copy", &json!({"component": "Bolt", "parent": "Frame", "translate": [0, 0, 50]})).unwrap();
    });
    let sheet = sheet_of(&s);
    let all = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"list": {"levels": "all"}}})));
    let r = renumber(&mut s, json!({"table": ids::encode(all), "start": 2, "step": 2}));
    assert_eq!(r["levels"], json!("all"), "{r}");
    assert_eq!(replied(&r), [item("2", "A-050"), item("4", "B-200"), item("6", "F-600"), item("6.2", "B-200"), item("8", "G-400")], "{r}");
    assert_eq!(shown(&s, list), flat, "another view's numbers stay");

    // With several lists it needs one named; a sheet with one list gives it.
    let e = s.execute(RENUMBER, &json!({})).unwrap_err().to_string();
    assert!(e.contains(&ids::encode(list)) && e.contains(&ids::encode(all)), "names the lists: {e}");
    let e = s.execute(RENUMBER, &json!({"sheet": sheet})).unwrap_err().to_string();
    assert!(e.contains(&ids::encode(list)) && e.contains(&ids::encode(all)), "names the sheet's lists: {e}");
    let second = s.execute("drawing.sheet.add", &json!({"name": "Sheet 2"})).unwrap()["sheet"].as_str().unwrap().to_string();
    let top = id_of(&run(&mut s, ADD, json!({"sheet": second, "kind": "parts_list", "set": {"list": {"levels": "top"}}})));
    let r = renumber(&mut s, json!({"sheet": "Sheet 2"}));
    assert_eq!((&r["table"], &r["levels"]), (&json!(ids::encode(top)), &json!("top")), "the sheet's only list: {r}");
}

/// What a renumber can't do is refused, with the drawing, the item numbers and the undo steps as
/// they were. A refusal of one parameter names it; the rest of the wording is the command's own.
#[test]
fn hostile_renumbers_are_refused_with_nothing_changed() {
    assert!(crate::find_command(RENUMBER).is_some_and(|c| c.planned.is_none()), "{RENUMBER} runs, as a command and not a planned entry");
    let (mut s, list, _) = gapped();
    let sheet = sheet_of(&s);
    let table = ids::encode(list);
    let revisions = ids::encode(id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"}))));
    let gone = ids::encode(id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}))));
    run(&mut s, DELETE, json!({"table": gone}));
    let numbers = s.doc.assembly.item_numbers.clone();
    let long = "x".repeat(10_000);
    for (p, named) in [
        (json!({"table": table, "start": 0}), Some("start")),
        (json!({"table": table, "start": -1}), Some("start")),
        (json!({"table": table, "start": 1.5}), Some("start")),
        (json!({"table": table, "start": "1"}), Some("start")),
        (json!({"table": table, "start": 1_000_000}), Some("start")),
        (json!({"table": table, "start": {}}), Some("start")),
        (json!({"table": table, "step": 0}), Some("step")),
        (json!({"table": table, "step": [1]}), Some("step")),
        // Three rows from 999999, or by 999999, pass the highest number.
        (json!({"table": table, "start": 999_999}), None),
        (json!({"table": table, "step": 999_999}), None),
        (json!({"table": table, "order": "up"}), Some("order")),
        (json!({"table": table, "order": 1}), Some("order")),
        (json!({"table": table, "colour": "red"}), None),
        (json!({"table": revisions}), Some("table")),
        (json!({"table": gone}), Some("table")),
        (json!({"table": "0000000000000"}), Some("table")),
        (json!({"table": 5}), Some("table")),
        (json!({"table": long}), Some("table")),
        (json!({"sheet": "no such"}), Some("sheet")),
    ] {
        let e = refused(&mut s, RENUMBER, p.clone());
        assert!(named.is_none_or(|key| e.contains(key)), "{p}: {e}");
        assert_eq!(s.doc.assembly.item_numbers, numbers, "{p}");
    }

    // A list of a linked design is never numbered from this one.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let linked = d.sources.iter().map(|source| source.id).max().unwrap() + 1;
    d.sources.push(solidcraft_doc::drawing::Source { id: linked, path: Some("plate.solidcraft".into()) });
    s.doc_mut().put_drawing(Arc::new(d));
    let other = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    put_table(&mut s, other, |table| {
        if let Kind::PartsList(list) = &mut table.kind {
            list.of.source = linked;
        }
    });
    refused(&mut s, RENUMBER, json!({"table": ids::encode(other)}));
    assert_eq!(s.doc.assembly.item_numbers, numbers);

    // With no drawing open there is no list to renumber: refused as every drawing command is then.
    let drawing = ids::encode(s.open_drawing.unwrap());
    s.execute("drawing.close", &json!({})).unwrap();
    let drawings = s.doc.drawings.clone();
    let e = refused(&mut s, RENUMBER, json!({"table": table}));
    assert!(e.contains("open a drawing first"), "{e}");
    assert_eq!((&s.doc.drawings, &s.doc.assembly.item_numbers), (&drawings, &numbers));
    s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
    assert_eq!(replied(&renumber(&mut s, json!({"table": table}))), closed(), "a good call still runs");
    s.drawing("test").unwrap().validate().unwrap();
}

/// Seeded random renumbers, from a pool of hostile and good values for each parameter: none panics,
/// not even inside the command; a refusal says why and changes nothing; a renumber that runs leaves
/// a valid drawing with every item number from 1 to `MAX_ITEM`, and one undo puts the numbers back.
/// The seed is fixed, so the run is the same every time, and it must reach both paths.
#[test]
fn fuzz_renumber_params_never_panic() {
    let (mut s, list, _) = gapped();
    let table = json!(ids::encode(list));
    let long = json!("9".repeat(10_000));
    let numbers = [
        json!(0),
        json!(-1),
        json!(1),
        json!(2),
        json!(7),
        json!(999_999),
        json!(1_000_000),
        json!(1e308),
        json!(-1e308),
        json!(1.5),
        json!(0.000_000_1),
        json!(u64::MAX),
        json!(i64::MIN),
        json!("1"),
        json!(""),
        json!("🙂"),
        json!("１"),
        json!(null),
        json!(true),
        json!([]),
        json!({}),
        long.clone(),
    ];
    let orders = [json!("item"), json!("list"), json!("ITEM"), json!(""), json!("🙂"), json!(1), json!(null), long.clone()];
    let tables = [table.clone(), table, json!("0000000000000"), json!(""), json!(-1), json!(null), long];
    let (mut made, mut refused) = (0, 0);
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..400 {
        let mut p = serde_json::Map::new();
        for (key, pool) in [("start", &numbers[..]), ("step", &numbers[..]), ("order", &orders[..]), ("table", &tables[..])] {
            if next(3) > 0 {
                p.insert(key.into(), pool[next(pool.len())].clone());
            }
        }
        let p = Value::Object(p);
        let before = s.doc.assembly.item_numbers.clone();
        match s.execute(RENUMBER, &p) {
            Err(e) => {
                refused += 1;
                assert!(!matches!(e, crate::EngineError::Internal(..)), "{p}: it panicked inside: {e}");
                assert!(!e.to_string().trim().is_empty(), "{p}: a refusal says why");
                assert_eq!(s.doc.assembly.item_numbers, before, "{p}: refused, nothing changed");
            }
            Ok(_) => {
                made += 1;
                s.drawing("test").unwrap().validate().unwrap_or_else(|e| panic!("{p}: {e}"));
                let all = s.doc.assembly.item_numbers.iter().flat_map(|n| n.items.iter().map(|i| i.number)).collect::<Vec<_>>();
                assert!(all.iter().all(|n| (1..=solidcraft_doc::bom::MAX_ITEM).contains(n)), "{p}: {all:?}");
                s.execute("edit.undo", &json!({})).unwrap();
                assert_eq!(s.doc.assembly.item_numbers, before, "{p}: one undo puts the numbers back");
            }
        }
    }
    println!("fuzz: {made} renumbered, {refused} refused");
    assert!(made >= 10 && refused >= 10, "the pools reach both paths: {made} renumbered, {refused} refused");
}

/// Renumber is greyed, saying why, while the drawing has no parts list, and a call is refused with
/// the same words and nothing changed; a parts list on a sheet turns it on again.
#[test]
fn renumber_is_greyed_while_the_drawing_has_no_parts_list() {
    let (mut s, list, _) = gapped();
    let spec = crate::find_command(RENUMBER).unwrap();
    assert_eq!(spec.allowed(&s), Ok(()), "a drawing with a parts list");
    run(&mut s, DELETE, json!({"table": ids::encode(list)}));
    let why = spec.allowed(&s).unwrap_err();
    assert!(why.contains("no parts list"), "{why}");
    let numbers = s.doc.assembly.item_numbers.clone();
    let e = refused(&mut s, RENUMBER, json!({}));
    assert!(e.contains(&why), "{e}");
    assert_eq!(s.doc.assembly.item_numbers, numbers);
    let sheet = sheet_of(&s);
    run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(spec.allowed(&s), Ok(()), "a parts list placed again");
}

/// A programmatic renumber does its work in the call and opens nothing: no sketch, sheet sketch or edit waits for input after it.
#[test]
fn a_programmatic_renumber_opens_no_dialog() {
    let (mut s, list, _) = gapped();
    let selection = s.selection.clone();
    let reply = renumber(&mut s, json!({"table": ids::encode(list)}));
    assert_eq!(replied(&reply), closed());
    assert!(s.active_sketch.is_none() && s.active_sheet_sketch.is_none() && s.feature_edit_sketch.is_none(), "nothing waits for input");
    assert_eq!(s.selection, selection);
}

/// An edit changes what it names and nothing else, one step, none when nothing changes. A table moves
/// between sheets; a change of paper moves nothing in the record. A sheet's delete counts its tables
/// and takes them, leaving the others'.
#[test]
fn a_table_edits_moves_and_goes_with_its_sheet() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let id = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"})));
    let table = ids::encode(id);
    let set = |s: &mut Session, set: Value| run(s, EDIT, json!({"table": table, "set": set}));

    let edited = set(&mut s, json!({"heading": "bottom", "row_height_mm": 9.0, "place": {"at": [20.0, 30.0]}}));
    assert_eq!((&edited["record"]["table"]["heading"], &edited["record"]["place"]), (&json!("bottom"), &json!({"at": [20.0, 30.0]})), "{edited}");
    assert_eq!(edited["record"]["table"]["columns"][1]["heading"], json!({"message": "drawing.paper.heading.quantity"}), "the rest stays");
    let steps = s.undo.len();
    set(&mut s, json!({"heading": "bottom"}));
    assert_eq!(s.undo.len(), steps, "nothing changed, no step");

    let filter = json!({"only": "parts", "text": [{"column": "name", "contains": "bolt"}]});
    let overrides = json!([{"row": "a-key", "column": "name", "text": "Typed"}]);
    let edited = set(&mut s, json!({"filter": filter, "overrides": overrides}));
    assert_eq!((&edited["record"]["table"]["filter"], &edited["record"]["table"]["overrides"]), (&filter, &overrides), "{edited}");

    let before = s.drawing("test").unwrap().tables.by_id(id).unwrap().clone();
    s.execute("drawing.sheet.set", &json!({"sheet": sheet, "size": {"standard": "a1"}})).unwrap();
    assert_eq!(*s.drawing("test").unwrap().tables.by_id(id).unwrap(), before, "a change of paper moves nothing");

    let other = s.execute("drawing.sheet.add", &json!({"name": "Other"})).unwrap()["sheet"].as_str().unwrap().to_string();
    let moved = set(&mut s, json!({"sheet": "Other"}));
    assert_eq!(moved["sheet"], json!(other), "{moved}");
    let held = s.execute("drawing.sheet.delete", &json!({"sheet": other})).unwrap_err().to_string();
    assert!(held.contains("1 table"), "{held}");
    s.execute("drawing.sheet.delete", &json!({"sheet": other, "contents": "delete"})).unwrap();
    assert!(s.drawing("test").unwrap().tables.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    let id = s.drawing("test").unwrap().tables[0].id;
    let deleted = run(&mut s, DELETE, json!({"table": ids::encode(id)}));
    assert_eq!(deleted, json!({"table": ids::encode(id)}));
    assert!(s.drawing("test").unwrap().tables.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap().tables.len(), 1);
}

/// A list's cells take the paddings it is given (#34899): its rows and columns grow by them, a new table and
/// one of an older drawing have the 1 mm there always was, and a save and reopen keeps them.
#[test]
fn a_table_takes_its_cells_paddings() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let added = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    let table = ids::encode(id_of(&added));
    assert!(added["record"]["table"].get("padding_horizontal_mm").is_none(), "nothing new is saved: {added}");
    let size = |s: &mut Session| {
        let outline: Vec<f64> = serde_json::from_value(s.execute(INSPECT, &json!({"table": table})).unwrap()["outline_mm"].clone()).unwrap();
        (outline[2] - outline[0], outline[3] - outline[1])
    };
    let printed = added["record"]["table"]["columns"].as_array().unwrap().iter().filter(|c| c.get("printed").is_none()).count() as f64;
    let (width, height) = size(&mut s);
    let steps = s.undo.len();
    run(&mut s, EDIT, json!({"table": table, "set": {"padding_horizontal_mm": 1.0, "padding_vertical_mm": 1.0}}));
    assert_eq!(s.undo.len(), steps, "the padding it has: no step");
    let edited = run(&mut s, EDIT, json!({"table": table, "set": {"padding_horizontal_mm": 2.5, "padding_vertical_mm": 3.0}}));
    assert_eq!(edited["record"]["table"]["padding_horizontal_mm"], json!(2.5), "{edited}");
    let (wider, higher) = size(&mut s);
    assert!((wider - width - 3.0 * printed).abs() < 1e-6, "{width} to {wider}, {printed} columns");
    assert!(higher > height + 3.0, "{height} to {higher}");
    let drawing = s.drawing("test").unwrap();
    let back: Drawing = serde_json::from_value(serde_json::to_value(drawing).unwrap()).unwrap();
    assert_eq!(back.tables, drawing.tables);
}

/// A table's id is drawn from the ids the drawing shares, and a damaged file's table is refused.
#[test]
fn hostile_tables_are_refused_with_nothing_changed() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let table = ids::encode(id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}))));
    let revisions = ids::encode(id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"}))));
    for bad in [
        json!({"sheet": "no such", "kind": "revision"}),
        json!({"sheet": sheet, "kind": "chart"}),
        json!({"sheet": sheet}),
        json!({"sheet": sheet, "kind": "revision", "set": {"list": {"levels": "flat"}}}),
        json!({"sheet": sheet, "kind": "parts_list", "set": {"list": {"component": "no such"}}}),
    ] {
        refused(&mut s, ADD, bad);
    }
    let long = "x".repeat(70_000);
    for bad in [
        json!({"columns": []}),
        json!({"columns": "x"}),
        json!({"columns": [{"name": "A b", "heading": "A", "content": []}]}),
        json!({"columns": [{"name": "a", "heading": long, "content": []}]}),
        json!({"heading": "sideways"}),
        // Read as given, null reaches the table and is refused there: it changes nothing.
        json!({"heading": null}),
        json!({"row_height_mm": 0.0}),
        json!({"row_height_mm": -7.0}),
        json!({"row_height_mm": 1e300}),
        json!({"padding_horizontal_mm": -1.0}),
        json!({"padding_vertical_mm": 1e300}),
        json!({"padding_vertical_mm": null}),
        json!({"cap_mm": 8.0}),
        json!({"filter": {"text": [{"column": "nope", "contains": "x"}]}}),
        json!({"overrides": [{"row": "a", "column": "nope", "text": "x"}]}),
        json!({"place": {"at": [1e300, 0.0]}}),
        json!({"place": {"at": [0.0]}}),
        json!({"place": {"anchor": {"corner": "middle"}}}),
        json!({"place": {"anchor": {"corner": "top_left", "offset_mm": [-6000.0, 0.0]}}}),
        json!({"sheet": "no such"}),
        json!({"list": {"levels": "some"}}),
        json!({"list": {"group_by": "colour"}}),
        json!({"list": {"group_children": "yes"}}),
        json!({"list": {"mass": {"unit": "stone", "decimals": 2}}}),
        json!({"list": {"mass": {"unit": "kg", "decimals": 7}}}),
        json!({"list": {"component": [1]}}),
    ] {
        refused(&mut s, EDIT, json!({"table": table, "set": bad}));
    }
    assert!(refused(&mut s, EDIT, json!({"table": revisions, "set": {"list": {}}})).contains("parts list"));
    refused(&mut s, EDIT, json!({"table": "0000000000000", "set": {}}));
    refused(&mut s, DELETE, json!({"table": "0000000000000"}));
    s.drawing("test").unwrap().validate().unwrap();
}

/// Too large a design to list still places the list, says so, and saves no numbering.
#[test]
fn a_view_that_cant_be_numbered_still_places_its_list() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let mut doc = (*s.doc).clone();
    let Some(first) = doc.occurrences.first().cloned() else { panic!("an occurrence") };
    doc.occurrences =
        (0..=solidcraft_doc::MAX_PLACEMENTS as u64).map(|i| solidcraft_doc::Occurrence { id: 1_000_000 + i, ..first.clone() }).collect();
    s.doc = Arc::new(doc);
    let reply = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert!(reply["warnings"][0].as_str().is_some_and(|w| w.contains("can still move")), "{reply}");
    assert!(s.doc.assembly.item_numbers.is_empty());
    assert_eq!(s.drawing("test").unwrap().tables.len(), 1);
}

/// A sheet metal plate, 100 x 60 x 2, as the component `Plate` placed once in the design.
fn sheet_part() -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "Test", "thickness": "2 mm", "k_factor": "0.44", "bend_radius": "2 mm", "gap": "0.5 mm", "active": true});
    s.execute("sheet.manage_rules", &rule).unwrap();
    s.execute("component.create", &json!({"name": "Plate"})).unwrap();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"})).unwrap();
    s.execute("sheet.convert", &json!({"body": "Plate", "face": [50, 30, 2]})).unwrap();
    s
}

fn fit(s: &mut Session, p: Value) {
    s.execute("sheet.hardware", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
}

/// The rows a parts list of the design has (with or without its hardware rows), as (key, name, description, part number, count).
fn listed_rows(s: &Session, hardware: bool) -> Vec<(String, String, String, String, String)> {
    let list = PartsList {
        of: SheetComponent { source: 1, component: 0 },
        view: Default::default(),
        group: Default::default(),
        fold: false,
        purchased_contents: false,
        mass: MassFormat::default(),
        hardware,
    };
    let state = s.model.state();
    let mut tree = solidcraft_doc::bom::Tree::new(&s.doc, &state);
    let bom = solidcraft_doc::bom::list_with(&mut tree, &list.request(), true).unwrap();
    let counted = if hardware { tree.press_in_hardware(&bom) } else { Vec::new() };
    let field = |row: &solidcraft_geom::table::Row, key: &str| row.fields.get(key).cloned().unwrap_or_default();
    list.rows_with(&bom, "mm", solidcraft_doc::display_units::DecimalMarker::Point, &counted, &|kind| {
        crate::paper_words::hardware_name("en", kind).to_string()
    })
    .iter()
    .map(|row| (row.key.clone(), field(row, "name"), field(row, "description"), field(row, "part_number"), field(row, "count")))
    .collect()
}

/// A parts list counts the press-in hardware of the parts it lists: two M5 flush nuts and one M4 x 10 mm stud
/// are two rows, each a purchased part with the catalogue part id, counted 2 and 1; a list saved without
/// the flag has the component's row alone, as it always had.
#[test]
fn a_parts_list_counts_the_press_in_hardware_of_its_parts() {
    let mut s = sheet_part();
    fit(&mut s, json!({"kind": "flush_nut", "thread": "M5", "position": [20, 30, 2]}));
    fit(&mut s, json!({"kind": "flush_nut", "thread": "M5", "position": [80, 30, 2]}));
    fit(&mut s, json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [50, 45, 2]}));
    let without = listed_rows(&s, false);
    assert_eq!(without.len(), 1, "{without:?}");
    let rows = listed_rows(&s, true);
    assert_eq!(&rows[..1], &without[..], "the component's row is first and unchanged");
    let hardware: Vec<(&str, &str, &str, &str, &str)> =
        rows[1..].iter().map(|r| (r.0.as_str(), r.1.as_str(), r.2.as_str(), r.3.as_str(), r.4.as_str())).collect();
    assert_eq!(
        hardware,
        [("hardware:flush-nut.m5", "Flush nut M5", "M5", "flush-nut.m5", "2"), ("hardware:stud.m4:10", "Stud M4", "M4 \u{d7} 10 mm", "stud.m4", "1"),]
    );
}

/// A parts list names its press-in hardware in the drawing's language and writes its sizes with the
/// drawing's decimal mark (#22084); in a drawing saved before that, in English with a point.
#[test]
fn hardware_rows_are_named_in_the_drawings_language() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    crate::paper_words::install_test_catalogs();
    let mut s = sheet_part();
    fit(&mut s, json!({"kind": "flush_nut", "thread": "M5", "position": [20, 30, 2]}));
    fit(&mut s, json!({"kind": "stud", "thread": "M4", "length": "10.5 mm", "position": [50, 45, 2]}));
    s.execute("drawing.create", &json!({"language": crate::paper_words::PSEUDO})).unwrap();
    let sheet = sheet_of(&s);
    run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    let printed = |s: &Session| {
        let d = s.drawing("test").unwrap().clone();
        let scene = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap().scene;
        let list = scene.groups.iter().find(|group| group.kind == ObjectKind::PartsList).expect("the list is on the sheet");
        let texts = list.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.as_str()) } else { None });
        texts.collect::<Vec<_>>().join(" ")
    };
    let text = printed(&s);
    assert!(text.contains("‹Flush nut› M5") && text.contains("‹Stud› M4") && text.contains("M4 \u{d7} 10.5 mm"), "{text}");
    s.execute("drawing.set", &json!({"profile": "iso_129_1"})).unwrap();
    assert!(printed(&s).contains("M4 \u{d7} 10,5 mm"), "{}", printed(&s));
    s.edit_drawing("test", |d| {
        d.prints_as_saved = true;
        Ok(())
    })
    .unwrap();
    let text = printed(&s);
    assert!(text.contains("Flush nut M5") && !text.contains("‹Flush nut›") && text.contains("M4 \u{d7} 10.5 mm"), "{text}");
}

/// Every copy of a patterned nut is a nut to fit; a nut whose hole a later cut removed is not.
#[test]
fn hardware_rows_count_every_pattern_copy_and_skip_a_cut_away_hole() {
    let mut s = sheet_part();
    fit(&mut s, json!({"kind": "nut", "thread": "M3", "position": [20, 15, 2], "name": "Nut"}));
    s.execute("solid.pattern.rectangular", &json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15})).unwrap();
    fit(&mut s, json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 40, 2]}));
    let counts = |s: &Session| listed_rows(s, true).into_iter().skip(1).map(|r| (r.3, r.4)).collect::<Vec<_>>();
    assert_eq!(counts(&s), [("nut.m3".to_string(), "3".to_string()), ("stud.m4".to_string(), "1".to_string())]);
    s.execute("solid.box", &json!({"corner": [60, 30, -5], "length": 20, "width": 20, "height": 20, "operation": "cut"})).unwrap();
    assert_eq!(counts(&s), [("nut.m3".to_string(), "3".to_string())], "the stud's hole is gone");
}

/// A part placed twice is listed with its hardware twice over.
#[test]
fn hardware_rows_multiply_by_the_quantity_of_the_part() {
    let mut s = sheet_part();
    fit(&mut s, json!({"kind": "flush_nut", "thread": "M5", "position": [20, 30, 2]}));
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    s.execute("occurrence.copy", &json!({"component": "Plate", "translate": [0, 100, 0]})).unwrap();
    let rows = listed_rows(&s, true);
    assert_eq!(rows[0].4, "2", "{rows:?}");
    assert_eq!((rows[1].0.as_str(), rows[1].4.as_str()), ("hardware:flush-nut.m5", "2"), "{rows:?}");
}

/// A part typed as 4 pieces a placement (`bom_quantity`) is four plates, each with its nuts: the
/// hardware rows count 4 per placement, not 1. A length or a part fraction of a piece counts one.
#[test]
fn hardware_rows_multiply_by_the_typed_pieces_of_the_part() {
    let mut s = sheet_part();
    fit(&mut s, json!({"kind": "flush_nut", "thread": "M5", "position": [20, 30, 2]}));
    fit(&mut s, json!({"kind": "flush_nut", "thread": "M5", "position": [80, 30, 2]}));
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let nuts = |s: &mut Session, quantity: &str| {
        s.execute("component.metadata.set", &json!({"component": "Plate", "bom_quantity": quantity})).unwrap();
        listed_rows(s, true).into_iter().find(|r| r.0 == "hardware:flush-nut.m5").map(|r| r.4)
    };
    assert_eq!(nuts(&mut s, "4").as_deref(), Some("8"), "4 plates of 2 nuts");
    s.execute("occurrence.copy", &json!({"component": "Plate", "translate": [0, 100, 0]})).unwrap();
    assert_eq!(nuts(&mut s, "4").as_deref(), Some("16"), "2 placements of 4 plates of 2 nuts");
    assert_eq!(nuts(&mut s, "2.5").as_deref(), Some("4"), "a part fraction: each placement one plate");
    assert_eq!(nuts(&mut s, "1500 mm").as_deref(), Some("4"), "a length: each placement one plate");
}

/// A new parts list shows its hardware rows; a saved list without the flag does not, and saves no flag.
#[test]
fn a_new_parts_list_shows_hardware_and_an_old_one_does_not() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let reply = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(reply["record"]["kind"]["parts_list"]["press_in_hardware"], json!(true), "{reply}");
    let table = id_of(&reply);
    let off = run(&mut s, EDIT, json!({"table": ids::encode(table), "set": {"list": {"press_in_hardware": false}}}));
    assert_eq!(off["record"]["kind"]["parts_list"].get("press_in_hardware"), None, "{off}");
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    let Some(Kind::PartsList(list)) = s.drawing("test").unwrap().tables.by_id(table).map(|t| t.kind.clone()) else { panic!("no list") };
    assert!(!list.hardware && !saved.contains("press_in_hardware"));
}

/// The two balloons and revision tag are on the very sheet being exported.
fn w23_assert_assembly_annotations(s: &Session, balloons: &[u64; 2], tag: u64) {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap();
    for &id in balloons {
        let state = built.balloons.iter().find(|b| b.balloon == id).unwrap();
        assert!(state.drawn && state.why.is_none(), "{state:?}");
        assert_eq!(state.row.item(), Some("2"));
        let group = built.scene.groups.iter().find(|g| g.object == id).unwrap();
        assert_eq!(group.kind, ObjectKind::Balloon);
        assert!(group.items.iter().any(|i| matches!(i, Item::Text(run) if run.text == "2")));
        assert!(group.items.iter().any(|i| matches!(i, Item::Fill { .. })));
    }
    let state = built.tags.iter().find(|t| t.tag == tag).unwrap();
    assert!(state.drawn && state.why.is_none(), "{state:?}");
    let group = built.scene.groups.iter().find(|g| g.object == tag).unwrap();
    assert_eq!(group.kind, ObjectKind::RevisionTag);
    assert!(group.items.iter().any(|i| matches!(i, Item::Text(run) if run.text == "3")));
    let triangle = group
        .items
        .iter()
        .find_map(|i| match i {
            Item::Stroke { path, closed: true, .. } => Some(path),
            _ => None,
        })
        .unwrap();
    assert_eq!(triangle.len(), 3);
    let mut centre = Vec2::ZERO;
    for seg in triangle {
        let Seg2::Line { a, .. } = seg else { panic!("revision tag is not a triangle") };
        centre += *a;
    }
    assert!(near(centre / 3.0, Vec2::new(200.0, 120.0)), "{centre:?}");
}

/// Recipes 3, 5 and 6 of #11773 on the W23 assembly sheet, from its command script. An assembly's
/// drawing starts on A2. The first-level parts list, placed at (330, 250), keeps items 1, 2 and 3 for
/// BP-100 1, HL-300 2 and SC-M6 4; with the second holder deleted only HL-300 drops to 1, and undo
/// brings it back. Revision rows 1, 2 and 3 with row 2 deleted leave 1 and 3, next 4, and a tag on 3
/// at (200, 120) shows 3. Moving the second holder changes none of it, nor the drawing's record. The
/// sheet exports the same SVG after save and reopen. Every model edit is made with the drawing closed.
#[test]
fn the_assembly_sheet_keeps_its_parts_list_revisions_and_tag_through_the_model() {
    let (mut s, named) = crate::tests::w23_assembly_sheet();
    let second = named["second_holder"];
    let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));

    exec(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
    let created = exec(&mut s, "drawing.create", json!({}));
    assert_eq!(created["sheets"][0]["size_mm"], json!([594.0, 420.0]), "an assembly's drawing starts on A2: {created}");
    let drawing = s.drawing("test").unwrap().id;
    let sheet = sheet_of(&s);
    let top =
        exec(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let list = w23_add_parts_list(&mut s, json!("Sheet 1"));
    let list = list["table"].clone();
    let list_id = ids::decode(list.as_str().unwrap()).unwrap();
    let revision_table = id_of(&run(&mut s, ADD, json!({"sheet": "Sheet 1", "kind": "revision"})));
    let balloons =
        [(named["first_holder"], [50.0, 10.0, 40.0], [0.0, 60.0]), (second, [50.0, 50.0, 40.0], [40.0, 60.0])].map(|(holder, point, at)| {
            let reply =
                exec(&mut s, "drawing.balloon.add", json!({"view": top, "edge": {"point": point, "path": [holder, named["block"]]}, "at": at}));
            assert_eq!(reply["status"], "ok", "{reply}");
            ids::decode(reply["balloon"].as_str().unwrap()).unwrap()
        });
    assert_ne!(balloons[0], balloons[1]);
    let contract: Value = serde_json::from_str(include_str!("../../../../tests/fixtures/w23-assembly-sheet/cases.json")).unwrap();
    let assembly: Value = serde_json::from_str(include_str!("../../../../tests/fixtures/w23-assembly-sheet/assembly.json")).unwrap();
    let recipe = &contract["cases"].as_array().unwrap().iter().find(|c| c["id"] == "W23-AS-03").unwrap()["expect"];
    let parts_on_paper = |s: &Session, when: &str| {
        let expected = recipe[when]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let name = assembly["commands"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["command"] == "component.metadata.set" && c["params"]["part_number"] == row["part_number"])
                    .unwrap()["params"]["component"]
                    .as_str()
                    .unwrap();
                vec![
                    row["item"].as_str().unwrap().to_owned(),
                    row["part_number"].as_str().unwrap().to_owned(),
                    name.to_owned(),
                    row["description"].as_str().unwrap().to_owned(),
                    row["quantity"].to_string(),
                ]
            })
            .collect::<Vec<_>>();
        w23_assert_table_on_paper(s, list_id, &["item", "part_number", "name", "description", "quantity"], &expected);
    };
    let revisions_on_paper = |s: &Session, wanted: &[&str]| {
        let values = [("1", "First issue", "2026-11-03"), ("2", "Withdrawn", "2026-11-04"), ("3", "Holder moved", "2026-11-05")];
        let expected = wanted
            .iter()
            .map(|number| {
                let (n, description, date) = values.iter().find(|v| v.0 == *number).unwrap();
                [*n, *description, "BS", *date].map(String::from).to_vec()
            })
            .collect::<Vec<_>>();
        w23_assert_table_on_paper(s, revision_table, &["revision", "description", "designer", "date"], &expected);
    };
    parts_on_paper(&s, "rows");
    let mut rows = Vec::new();
    for (description, date) in [("First issue", "2026-11-03"), ("Withdrawn", "2026-11-04"), ("Holder moved", "2026-11-05")] {
        rows.push(exec(&mut s, "drawing.revision.add", json!({"set": {"description": description, "designer": "BS", "date": date}}))["row"].clone());
    }
    let three = exec(&mut s, "drawing.inspect", json!({}))["revisions"].clone();
    let numbers = |r: &Value| r["rows"].as_array().unwrap().iter().map(|r| r["revision"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((numbers(&three), three["next"].as_str()), (vec!["1".to_string(), "2".into(), "3".into()], Some("4")), "{three}");
    revisions_on_paper(&s, &["1", "2", "3"]);
    exec(&mut s, "drawing.revision.delete", json!({"row": rows[1]}));
    revisions_on_paper(&s, &["1", "3"]);
    let tag = exec(&mut s, "drawing.revision.tag.add", json!({"row": rows[2], "sheet": sheet, "at": [200.0, 120.0]}))["tag"].clone();

    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    // The list's items as the drawing has them, its revisions, and the drawing's record.
    let printed = |s: &mut Session| {
        let inspect = exec(s, "drawing.inspect", json!({}));
        let on_list = inspect["parts_lists"].as_array().unwrap().iter().find(|l| l["table"] == list).cloned().unwrap_or_else(|| panic!("{inspect}"));
        let items: Vec<String> = on_list["ballooned"].as_array().unwrap_or_else(|| panic!("{on_list}")).iter().map(|r| text(&r["item"])).collect();
        (items, inspect["revisions"].clone(), s.drawing("test").unwrap().to_json().unwrap())
    };
    // The first level as the model counts it: item, part number, count. A model read, so with the drawing closed.
    let counted = |s: &mut Session| {
        let top = crate::drawing_scene::tests::with_the_model(s, |s| exec(s, "assembly.bom", json!({"levels": "top"})));
        let rows = top["rows"].as_array().unwrap().iter();
        rows.map(|r| (text(&r["item"]), r["part_number"].as_str().unwrap().to_string(), r["count"].as_u64().unwrap())).collect::<Vec<_>>()
    };
    let on_the_model = crate::drawing_scene::tests::in_the_model;
    let first_level =
        |holders: u64| vec![("1".to_string(), "BP-100".to_string(), 1), ("2".into(), "HL-300".into(), holders), ("3".into(), "SC-M6".into(), 4)];

    let tag_id = ids::decode(tag.as_str().unwrap()).unwrap();
    w23_assert_assembly_annotations(&s, &balloons, tag_id);
    let (items, revisions, record) = printed(&mut s);
    assert_eq!(items, ["1", "2", "3"], "the list's items on the sheet");
    assert_eq!(counted(&mut s), first_level(2), "the hand counts");
    assert_eq!((numbers(&revisions), revisions["next"].as_str()), (vec!["1".to_string(), "3".into()], Some("4")), "{revisions}");
    let tags = &revisions["tags"];
    assert_eq!(
        (&tags[0]["tag"], &tags[0]["shows"], &tags[0]["lost"], &tags[0]["at"]),
        (&tag, &json!("3"), &json!(false), &json!([200.0, 120.0])),
        "{tags}"
    );

    // The second holder deleted: only HL-300 drops to 1, every item stays; undone, back to 2.
    on_the_model(&mut s, "selection.delete", json!({"occurrences": [second]}));
    assert_eq!(counted(&mut s), first_level(1), "the second holder deleted");
    parts_on_paper(&s, "rows_after_delete");
    revisions_on_paper(&s, &["1", "3"]);
    assert_eq!(printed(&mut s), (items.clone(), revisions.clone(), record.clone()), "the drawing as it was");
    on_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(counted(&mut s), first_level(2), "undone");
    parts_on_paper(&s, "rows");
    w23_assert_assembly_annotations(&s, &balloons, tag_id);

    // The second holder moved 30 mm along Y: the list, the revisions, the tag and the record stay.
    on_the_model(&mut s, "occurrence.move", json!({"occurrence": second, "space": "world", "translate": [0, 30, 0]}));
    assert_eq!(counted(&mut s), first_level(2));
    assert_eq!(printed(&mut s), (items.clone(), revisions.clone(), record.clone()), "a model edit leaves the drawing alone");

    // Saved and opened again: the same SVG, list, revisions, tag and record. By kind of line, so the
    // colours below are written (an export is all black when not asked, #18991).
    let svg = |s: &mut Session| exec(s, "drawing.export", json!({"sheet": "Sheet 1", "lines": "kinds"}))["svg"].as_str().unwrap().to_string();
    parts_on_paper(&s, "rows");
    revisions_on_paper(&s, &["1", "3"]);
    w23_assert_assembly_annotations(&s, &balloons, tag_id);
    // Saved, the design takes its file's name, which its title block shows (#19009): the sheet is
    // exported once it has its name.
    let mut opened = crate::drawing_scene::tests::reopened(&mut s, drawing, "assembly.solidcraft");
    let before = svg(&mut s);
    // The lists' and the tag's words stay in the ink, as the title block's do; a balloon's number takes the
    // words' colour, as a note's does (#18989).
    let ink = "<path fill=\"#000\" stroke=\"none\" d=\"";
    let [r, g, b] = solidcraft_io::paper::SheetLines::LIGHT.text;
    let words = format!("<path fill=\"#{r:02X}{g:02X}{b:02X}\" stroke=\"none\" d=\"");
    for (object, outlines) in [(list_id, ink), (revision_table, ink), (balloons[0], words.as_str()), (balloons[1], words.as_str()), (tag_id, ink)] {
        let marker = format!("data-object=\"{object}\"");
        let group = before.split(&marker).nth(1).unwrap_or_else(|| panic!("missing object {object} in SVG")).split("</g>").next().unwrap();
        assert!(group.contains(outlines), "missing filled outlines for object {object}");
    }
    assert_eq!(svg(&mut opened), before, "the same SVG after save and reopen");
    parts_on_paper(&opened, "rows");
    revisions_on_paper(&opened, &["1", "3"]);
    w23_assert_assembly_annotations(&opened, &balloons, tag_id);
    assert_eq!(printed(&mut opened), (items, revisions, record), "opened again");
    assert_eq!(counted(&mut opened), first_level(2));
}

/// With #19179 the assembly can change while its drawing is open. The W23 sheet's
/// first-level list and both balloons follow the edit without closing or reopening.
#[test]
fn the_open_assembly_sheet_follows_a_deleted_holder() {
    let (mut s, named) = crate::tests::w23_assembly_sheet();
    let first = named["first_holder"];
    let second = named["second_holder"];
    let block = named["block"];
    let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    exec(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
    let created = exec(&mut s, "drawing.create", json!({}));
    assert_eq!(created["sheets"][0]["size_mm"], json!([594.0, 420.0]));
    let open = s.open_drawing;
    assert!(open.is_some());
    let sheet = sheet_of(&s);
    let top = exec(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let list = id_of(&w23_add_parts_list(&mut s, json!(sheet)));
    let balloons = [(first, [50.0, 10.0, 40.0], [0.0, 60.0]), (second, [50.0, 50.0, 40.0], [40.0, 60.0])].map(|(holder, point, at)| {
        let reply = exec(
            &mut s,
            "drawing.balloon.add",
            json!({"view": top, "edge": {"point": point, "path": [holder, block]}, "at": at, "parts_list": ids::encode(list)}),
        );
        assert_eq!((&reply["status"], &reply["occurrence"]), (&json!("ok"), &json!([holder, block])), "{reply}");
        reply["balloon"].as_str().unwrap().to_owned()
    });
    assert_ne!(balloons[0], balloons[1]);
    let counts = |holders: &str| [["1", "BP-100", "1"], ["2", "HL-300", holders], ["3", "SC-M6", "4"]].map(|row| row.map(String::from).to_vec());
    let inspect = |s: &mut Session, balloon: &str| exec(s, "drawing.balloon.inspect", json!({"balloon": balloon}));
    let check_sheet = |s: &mut Session, holders: &str, lost: bool| {
        assert_eq!(s.open_drawing, open);
        w23_assert_table_on_paper(s, list, &["item", "part_number", "quantity"], &counts(holders));
        let scene = exec(s, "drawing.scene", json!({"sheet": sheet}));
        for (i, balloon) in balloons.iter().enumerate() {
            let removed = lost && i == 1;
            let info = inspect(s, balloon);
            let word = scene["balloons"].as_array().unwrap().iter().find(|b| b["balloon"] == json!(balloon)).unwrap();
            let id = ids::decode(balloon).unwrap();
            let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|g| g["object"] == json!(id)).unwrap();
            assert_eq!(info["occurrence"], json!([if i == 0 { first } else { second }, block]));
            assert_eq!(info["status"], if removed { "lost" } else { "ok" });
            assert_eq!(info["row_status"], if removed { "not_found" } else { "ok" });
            assert_eq!((&word["status"], &word["row_status"], &word["drawn"]), (&info["status"], &info["row_status"], &json!(true)));
            assert_eq!(group["kind"], "balloon");
            let items = group["items"].as_array().unwrap();
            let text = items.iter().filter(|item| item["kind"] == "text").collect::<Vec<_>>();
            let fills = items.iter().filter(|item| item["kind"] == "fill").count();
            if removed {
                assert!(text.is_empty() && fills == 0, "{group}");
                assert!(items.iter().any(|item| item["kind"] == "stroke" && item["closed"] == true), "{group}");
            } else {
                assert_eq!((&info["item"], &word["item"]), (&json!("2"), &json!("2")));
                assert_eq!(info["parts_list"], json!(ids::encode(list)));
                assert_eq!(text.len(), 1);
                assert_eq!(text[0]["text"], "2");
                assert_eq!(fills, 1);
            }
        }
        assert_eq!(s.drawing("test").unwrap().balloons.len(), 2);
    };
    exec(&mut s, "drawing.update", json!({}));
    check_sheet(&mut s, "2", false);
    let before = inspect(&mut s, &balloons[1])["record"].clone();
    exec(&mut s, "selection.delete", json!({"occurrences": [second]}));
    assert_eq!(s.open_drawing, open, "the model edit must not close the sheet");
    exec(&mut s, "drawing.update", json!({}));
    check_sheet(&mut s, "1", true);
    assert_eq!(inspect(&mut s, &balloons[1])["record"], before, "the lost balloon keeps its original reference");
}

/// Unlike the explicit refresh above, this covers automatic refresh without
/// `drawing.update`, a stale deferred view until refreshed, and dimension state.
#[test]
fn the_open_assembly_sheet_tracks_dimensions_in_both_update_modes() {
    for deferred in [false, true] {
        let (mut s, named) = crate::tests::w23_assembly_sheet();
        let first = named["first_holder"];
        let second = named["second_holder"];
        let block = named["block"];
        let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        exec(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
        let created = exec(&mut s, "drawing.create", json!({}));
        assert_eq!(created["sheets"][0]["size_mm"], json!([594.0, 420.0]));
        let open = s.open_drawing;
        assert!(open.is_some());
        let sheet = sheet_of(&s);
        let top =
            exec(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
        let list = id_of(&w23_add_parts_list(&mut s, json!(sheet)));
        let balloons = [(first, [50.0, 10.0, 40.0], [0.0, 60.0]), (second, [50.0, 50.0, 40.0], [40.0, 60.0])].map(|(holder, point, at)| {
            let reply = exec(
                &mut s,
                "drawing.balloon.add",
                json!({"view": top, "edge": {"point": point, "path": [holder, block]}, "at": at, "parts_list": ids::encode(list)}),
            );
            assert_eq!((&reply["status"], &reply["occurrence"]), (&json!("ok"), &json!([holder, block])), "{reply}");
            reply["balloon"].as_str().unwrap().to_owned()
        });
        assert_ne!(balloons[0], balloons[1]);
        let dims = [(first, [50.0, 10.0, 40.0]), (second, [50.0, 50.0, 40.0])].map(|(holder, point)| {
            let reply =
                exec(&mut s, "drawing.dimension.add", json!({"view": top, "kind": {"length": {"edge": {"point": point, "path": [holder, block]}}}}));
            assert_eq!(reply["status"], "ok", "{reply}");
            reply
        });
        assert_ne!(dims[0]["dimension"], dims[1]["dimension"]);
        let check_dims = |s: &mut Session, lost: bool| {
            for (i, dim) in dims.iter().enumerate() {
                let read = exec(s, "drawing.dimension.inspect", json!({"dimension": dim["dimension"]}));
                assert_eq!(read["status"], if lost && i == 1 { "lost" } else { "ok" }, "{read}");
                assert_eq!(read["record"], dim["record"]);
                if !lost || i == 0 {
                    assert_eq!(read["value"], dim["value"]);
                }
            }
        };
        let counts = |holders: &str| [["1", "BP-100", "1"], ["2", "HL-300", holders], ["3", "SC-M6", "4"]].map(|row| row.map(String::from).to_vec());
        let inspect = |s: &mut Session, balloon: &str| exec(s, "drawing.balloon.inspect", json!({"balloon": balloon}));
        let check_sheet = |s: &mut Session, holders: &str, lost: bool| {
            assert_eq!(s.open_drawing, open);
            w23_assert_table_on_paper(s, list, &["item", "part_number", "quantity"], &counts(holders));
            let scene = exec(s, "drawing.scene", json!({"sheet": sheet}));
            for (i, balloon) in balloons.iter().enumerate() {
                let removed = lost && i == 1;
                let info = inspect(s, balloon);
                let word = scene["balloons"].as_array().unwrap().iter().find(|b| b["balloon"] == json!(balloon)).unwrap();
                let id = ids::decode(balloon).unwrap();
                let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|g| g["object"] == json!(id)).unwrap();
                assert_eq!(info["occurrence"], json!([if i == 0 { first } else { second }, block]));
                assert_eq!(info["status"], if removed { "lost" } else { "ok" });
                assert_eq!(info["row_status"], if removed { "not_found" } else { "ok" });
                assert_eq!((&word["status"], &word["row_status"], &word["drawn"]), (&info["status"], &info["row_status"], &json!(true)));
                assert_eq!(group["kind"], "balloon");
                let items = group["items"].as_array().unwrap();
                let text = items.iter().filter(|item| item["kind"] == "text").collect::<Vec<_>>();
                let fills = items.iter().filter(|item| item["kind"] == "fill").count();
                if removed {
                    assert!(text.is_empty() && fills == 0, "{group}");
                    assert!(items.iter().any(|item| item["kind"] == "stroke" && item["closed"] == true), "{group}");
                } else {
                    assert_eq!((&info["item"], &word["item"]), (&json!("2"), &json!("2")));
                    assert_eq!(info["parts_list"], json!(ids::encode(list)));
                    assert_eq!(text.len(), 1);
                    assert_eq!(text[0]["text"], "2");
                    assert_eq!(fills, 1);
                }
            }
            assert_eq!(s.drawing("test").unwrap().balloons.len(), 2);
        };
        exec(&mut s, "drawing.set", json!({"updates": if deferred {"deferred"} else {"automatic"}}));
        exec(&mut s, "drawing.update", json!({}));
        check_sheet(&mut s, "2", false);
        check_dims(&mut s, false);
        let before = inspect(&mut s, &balloons[1])["record"].clone();
        exec(&mut s, "selection.delete", json!({"occurrences": [second]}));
        assert_eq!(s.open_drawing, open, "the model edit must not close the sheet");
        let status = exec(&mut s, "drawing.status", json!({}));
        assert!(status["waiting"].as_u64().unwrap() > 0, "{status}");
        if deferred {
            let held = exec(&mut s, "drawing.scene", json!({"sheet": sheet}));
            assert!(held["out_of_date"].as_array().unwrap().contains(&top), "{held}");
            exec(&mut s, "drawing.update", json!({}));
        }
        check_sheet(&mut s, "1", true);
        check_dims(&mut s, true);
        assert_eq!(inspect(&mut s, &balloons[1])["record"], before, "the lost balloon keeps its original reference");
    }
}

/// #28974: a second (and third) parts list added to a sheet without an explicit `place` stacks
/// clear of existing tables on that sheet rather than landing on top of the first, while a list
/// on another sheet still starts at the corner and an explicit `place` is kept verbatim.
#[test]
fn default_placed_tables_keep_clear_of_existing_tables_on_the_sheet() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let first_reply = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    let second_reply = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    let third_reply = run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list"}));
    assert_eq!(first_reply["record"]["place"], json!({"anchor": {"corner": "top_right", "offset_mm": [0.0, 0.0]}}));
    assert_eq!(second_reply["record"]["place"]["anchor"]["corner"], json!("top_right"));
    assert_eq!(third_reply["record"]["place"]["anchor"]["corner"], json!("top_right"));

    let (first, second, third) = (id_of(&first_reply), id_of(&second_reply), id_of(&third_reply));
    let b1 = on_sheet(&s, first).1.expect("first table bounds");
    let b2 = on_sheet(&s, second).1.expect("second table bounds");
    let b3 = on_sheet(&s, third).1.expect("third table bounds");
    let room = Room::on(&s.drawing("test").unwrap().sheets[0], "test").unwrap();
    for (label, b) in [("first", b1), ("second", b2), ("third", b3)] {
        assert!(room.holds(&b), "{label} table stays inside drawing space and off title block: {b:?}");
    }
    assert!((b1.min.y - b2.max.y - TABLE_GAP_MM).abs() < 1e-6, "second stacks below first by {TABLE_GAP_MM} mm: {b1:?} vs {b2:?}");
    assert!((b2.min.y - b3.max.y - TABLE_GAP_MM).abs() < 1e-6, "third stacks below second by {TABLE_GAP_MM} mm: {b2:?} vs {b3:?}");
    assert!((b1.max.x - b2.max.x).abs() < 1e-6 && (b2.max.x - b3.max.x).abs() < 1e-6);

    // A second revision table stacks above the first at the bottom left.
    let rev1 = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"})));
    let rev2 = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"})));
    let r1 = on_sheet(&s, rev1).1.expect("first revision bounds");
    let r2 = on_sheet(&s, rev2).1.expect("second revision bounds");
    assert!(room.holds(&r1) && room.holds(&r2), "revision tables stay inside room: {r1:?} {r2:?}");
    assert!((r2.min.y - r1.max.y - TABLE_GAP_MM).abs() < 1e-6, "second revision stacks above first: {r1:?} vs {r2:?}");

    // An explicit `place` is preserved verbatim even when it matches an existing table.
    let explicit = run(
        &mut s,
        ADD,
        json!({"sheet": sheet, "kind": "parts_list", "set": {"place": {"anchor": {"corner": "top_right", "offset_mm": [0.0, 0.0]}}}}),
    );
    assert_eq!(explicit["record"]["place"], json!({"anchor": {"corner": "top_right", "offset_mm": [0.0, 0.0]}}));

    // Another sheet with no tables yet still starts at top_right [0, 0].
    let sheet2 = s.execute("drawing.sheet.add", &json!({})).unwrap()["sheet"].as_str().unwrap().to_string();
    let on_other = run(&mut s, ADD, json!({"sheet": sheet2, "kind": "parts_list"}));
    assert_eq!(on_other["record"]["place"], json!({"anchor": {"corner": "top_right", "offset_mm": [0.0, 0.0]}}));
}

/// #28974: when no vertical room remains above the title block on the right margin, a second
/// default-placed parts list shifts left along the top edge instead of overlapping the first
/// table or the title block.
#[test]
fn default_placed_parts_list_shifts_left_when_right_column_hits_title_block() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    // Make the first parts list tall enough that a second identical list cannot fit above the title block.
    let first = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"row_height_mm": 70.0}})));
    let second = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "parts_list", "set": {"row_height_mm": 70.0}})));
    let b1 = on_sheet(&s, first).1.expect("first tall table bounds");
    let b2 = on_sheet(&s, second).1.expect("second tall table bounds");
    let room = Room::on(&s.drawing("test").unwrap().sheets[0], "test").unwrap();
    assert!(room.holds(&b1) && room.holds(&b2), "both tables fit off the title block: {b1:?} {b2:?}");
    let shared = b1.intersection(&b2).size();
    assert!(shared.x <= 1e-6 || shared.y <= 1e-6, "tables must not overlap: {b1:?} vs {b2:?}");
    assert!((b1.min.x - b2.max.x - TABLE_GAP_MM).abs() < 1e-6, "second shifted left by {TABLE_GAP_MM} mm: {b1:?} vs {b2:?}");
    assert!((b1.max.y - b2.max.y).abs() < 1e-6, "second stays aligned with the top margin: {b1:?} vs {b2:?}");
}

/// #26831: on a sheet whose zones move the drawing border in (an explicit ASME standard), tables
/// added with no `place` are kept clear of one another, of the title block and of the zone strip
/// in the sheet as it is drawn, not in its stored border.
#[test]
fn default_placed_tables_keep_clear_in_an_asme_sheets_drawing_space() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    s.execute("drawing.gdt.standard", &json!({"standard": "asme"})).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let resolved = d.resolved_sheet(&d.sheets[0]).unwrap();
    let drawn = d.sheet_drawing_space(&d.sheets[0]).unwrap();
    assert_ne!(drawn, crate::drawing_table_paper::drawing_space(&d.sheets[0]), "the ASME zones move the drawing border in");
    let room = Room::on(&resolved, "test").unwrap();
    let mut placed = Vec::new();
    for (kind, set) in [
        ("parts_list", json!({"row_height_mm": 70.0})),
        ("parts_list", json!({"row_height_mm": 70.0})),
        ("revision", json!({})),
        ("revision", json!({})),
    ] {
        let id = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": kind, "set": set})));
        let b = on_sheet(&s, id).1.expect("table bounds");
        assert!(room.holds(&b), "{kind} stays inside the drawn drawing space and off the title block: {b:?} in {drawn:?}");
        placed.push(b);
    }
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            let shared = a.intersection(b).size();
            assert!(shared.x <= 1e-6 || shared.y <= 1e-6, "tables must not overlap: {a:?} vs {b:?}");
        }
    }
}

/// The ribbon's Revision Table puts the drawing's revision table on the sheet it names, at its
/// bottom left, as `drawing.table.add` with kind `revision` does, in one undo step; a sheet the
/// drawing hasn't got is refused and changes nothing.
#[test]
fn revision_table_puts_the_revision_table_on_the_sheet() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let steps = s.undo.len();
    let added = run(&mut s, REVISION_TABLE, json!({"sheet": sheet}));
    assert_eq!(added["record"]["kind"], json!("revision"), "{added}");
    assert_eq!(added["record"]["place"]["anchor"]["corner"], json!("bottom_left"), "{added}");
    assert_eq!((s.undo.len(), s.drawing("test").unwrap().tables.len()), (steps + 1, 1));
    let before = s.drawing("test").unwrap().clone();
    assert!(refused(&mut s, REVISION_TABLE, json!({"sheet": "Nowhere"})).contains("Nowhere"));
    assert!(s.execute(REVISION_TABLE, &json!({"sheet": sheet, "kind": "revision"})).is_err(), "it takes only the sheet");
    assert_eq!(*s.drawing("test").unwrap().clone(), *before);
}

/// The ribbon's Revision Table (`drawing.revision_table`) puts a revision table on the sheet named,
/// at the bottom left, as one undo step.
#[test]
fn the_ribbons_revision_table_goes_on_the_sheet() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let steps = s.undo.len();
    let placed = run(&mut s, "drawing.revision_table", json!({"sheet": sheet}));
    assert_eq!(placed["record"]["kind"], json!("revision"), "{placed}");
    assert_eq!(placed["record"]["place"]["anchor"]["corner"], json!("bottom_left"), "{placed}");
    assert_eq!(s.undo.len(), steps + 1);
    assert_eq!(s.drawing("test").unwrap().tables.len(), 1);
}

/// The first row placed with a revision table takes its date as any row does (#22084): one typed in
/// the drawing's date format is saved as a day.
#[test]
fn a_revision_tables_first_row_saves_its_date_as_a_day() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    s.execute("drawing.set", &json!({"dates": "day_month_year_slash"})).unwrap();
    run(&mut s, REVISION_TABLE, json!({"sheet": sheet, "first": {"date": "03/04/2026"}}));
    assert_eq!(s.drawing("test").unwrap().revisions.rows()[0].date, "2026-04-03");
}

/// A revision table placed with its first row clears the tables already on the sheet with that row
/// in it: an empty revision table at the bottom left, then the ribbon's Revision Table with a first
/// row. Both tables list the row, so both are a row taller; the new one stacks a gap above the
/// first instead of overlapping it by the row it adds.
#[test]
fn a_revision_table_with_its_first_row_stacks_clear_of_the_others() {
    let mut s = assembly();
    let sheet = sheet_of(&s);
    let first = id_of(&run(&mut s, ADD, json!({"sheet": sheet, "kind": "revision"})));
    let row = json!({"description": "First Issue", "date": "16/12/2026", "designer": "R. Brown"});
    let second = id_of(&run(&mut s, REVISION_TABLE, json!({"sheet": sheet, "first": row})));
    assert_eq!(s.drawing("test").unwrap().revisions.rows().len(), 1, "the first row is added");
    let a = on_sheet(&s, first).1.expect("first table bounds");
    let b = on_sheet(&s, second).1.expect("second table bounds");
    let shared = a.intersection(&b).size();
    assert!(shared.x <= 1e-6 || shared.y <= 1e-6, "tables must not overlap: {a:?} vs {b:?}");
    assert!((b.min.y - a.max.y - TABLE_GAP_MM).abs() < 1e-6, "the second stacks a gap above the first: {a:?} vs {b:?}");
}
