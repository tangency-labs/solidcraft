use super::*;
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::edge_indication::Direction;
use solidcraft_geom::paper::{Item, ObjectKind};
use solidcraft_kernel::api::record::Vec3;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse: {reply}"),
        Err(e) => e.to_string(),
    }
}

/// An 80 × 40 × 30 box with a 6 mm hole along Y, on a front view at 1:1: its top front edge, and
/// the hole's circle.
fn fixture() -> (Session, String, usize, usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    let state = s.model.state();
    let pick = |point| solidcraft_kernel::pick_edges(&state.body("Box").unwrap().body, &[solidcraft_kernel::EdgePick::Point(point)]).unwrap()[0];
    let (top, hole) = (pick(Vec3::new(40.0, 0.0, 30.0)), pick(Vec3::new(46.0, 0.0, 15.0)));
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(37705)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([200.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, ids::encode(id), top, hole)
}

fn edge(index: usize) -> Value {
    json!({"body": "Box", "index": index})
}

fn one(sign: &str, size_mm: f64) -> Value {
    json!({"limits": {"one": {"sign": sign, "size_mm": size_mm}}})
}

fn two(upper_mm: f64, lower_mm: f64) -> Value {
    json!({"limits": {"two": {"upper_mm": upper_mm, "lower_mm": lower_mm}}})
}

/// Adds one on `index` at [10, 25] and gives back its id.
fn added(s: &mut Session, view: &str, index: usize, indication: Value) -> String {
    let reply = run(s, ADD, json!({"view": view, "edge": edge(index), "at": [10, 25], "indication": indication}));
    assert_eq!(reply["status"], "ok", "{reply}");
    reply["edge_indication"].as_str().unwrap().to_owned()
}

fn json_of(s: &Session) -> String {
    s.drawing("test").unwrap().to_json().unwrap()
}

/// The first sheet once every font and view is ready.
fn settled(s: &mut Session) -> crate::drawing_scene::SheetView {
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
    while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
        answer = crate::drawing_scene::extract(s, sheet).unwrap();
    }
    crate::drawing_scene::extract(s, sheet).unwrap()
}

fn items(view: &crate::drawing_scene::SheetView, id: &str) -> Vec<Item> {
    let id = ids::decode(id).unwrap();
    let group = view.scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::EdgeIndication);
    group.unwrap_or_else(|| panic!("no edge indication drawn: {:?}", view.annotation_failures)).items.clone()
}

/// What the symbol writes, the lower limit first.
fn texts(view: &crate::drawing_scene::SheetView, id: &str) -> Vec<String> {
    let text = |item: &Item| match item {
        Item::Text(run) => Some(run.text.clone()),
        _ => None,
    };
    items(view, id).iter().filter_map(text).collect()
}

#[test]
fn add_edit_inspect_remove_dry_run_and_undo() {
    let (mut s, view, top, hole) = fixture();
    let before = json_of(&s);
    let asked = json!({"view": view, "edge": edge(top), "at": [10, 25], "indication": one("plus", 0.3)});
    let mut dry = asked.clone();
    dry["dry_run"] = json!(true);
    let dry = run(&mut s, ADD, dry);
    assert_eq!((&dry["dry_run"], &dry["status"]), (&json!(true), &json!("ok")));
    assert_eq!(json_of(&s), before, "a dry run changes nothing");

    let reply = run(&mut s, ADD, asked);
    let id = reply["edge_indication"].clone();
    assert_eq!((&reply["view"], &reply["status"]), (&json!(view), &json!("ok")));
    assert!(reply.get("attention").is_none(), "{reply}");
    for unset in ["along", "direction", "all_round"] {
        assert!(!reply["record"].to_string().contains(unset), "{unset} is not saved until it is set: {reply}");
    }
    assert!(reply["text"].as_str().unwrap().contains("0 to +0.3 mm"), "{reply}");
    assert_eq!(run(&mut s, INSPECT, json!({"edge_indication": id}))["record"], reply["record"]);
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["edge_indications"], json!([reply["record"]]));

    let reads: Vec<&str> = COMMANDS.iter().filter(|command| command.effect == craft_plugin::Effect::Read).map(|command| command.id).collect();
    assert_eq!(reads, [INSPECT], "it is the one that only reads");

    let saved = json_of(&s);
    let set = json!({"at": [15, 30], "along": 0.25, "indication": {"limits": {"two": {"upper_mm": -0.1, "lower_mm": -0.5}}, "direction": "vertical", "all_round": true}});
    let dry = run(&mut s, EDIT, json!({"edge_indication": id, "set": set, "dry_run": true}));
    assert_eq!(dry["changed"], json!(["along", "at", "indication"]));
    assert_eq!(json_of(&s), saved);
    run(&mut s, EDIT, json!({"edge_indication": id, "set": set}));
    let edited = run(&mut s, INSPECT, json!({"edge_indication": id}));
    assert_eq!((&edited["record"]["at"], &edited["record"]["along"]), (&json!([15.0, 30.0]), &json!(0.25)));
    assert_eq!(edited["record"]["indication"], set["indication"]);

    // The same values again are no change and no undo step; another edge starts without `along`.
    let same = json_of(&s);
    assert_eq!(run(&mut s, EDIT, json!({"edge_indication": id, "set": set}))["changed"], json!([]));
    assert_eq!(json_of(&s), same);
    assert_eq!(run(&mut s, EDIT, json!({"edge_indication": id, "set": {"edge": edge(hole)}}))["changed"], json!(["edge", "along"]));
    assert!(run(&mut s, INSPECT, json!({"edge_indication": id}))["record"].get("along").is_none());

    assert_eq!(run(&mut s, REMOVE, json!({"edge_indication": id}))["changed"], json!(["removed"]));
    assert!(s.drawing("test").unwrap().edge_indications.is_empty());
    for _ in 0..4 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(json_of(&s), before, "one undo step each");
}

#[test]
fn hostile_params_are_refused_without_saving() {
    let (mut s, view, top, _) = fixture();
    let id = added(&mut s, &view, top, one("plus", 0.3));
    let before = json_of(&s);
    let with = |field: &str, value: Value| {
        let mut p = json!({"view": view, "edge": edge(top), "at": [10, 25], "indication": one("plus", 0.3)});
        p[field] = value;
        p
    };
    let asked = [
        with("view", json!("not_an_id")),
        with("edge", edge(100_000)),
        with("edge", json!({"body": "Nobody", "index": 0})),
        with("at", json!([f64::NAN, 25.0])),
        with("at", json!([1e300, 25.0])),
        with("along", json!(1.5)),
        with("along", json!(-0.1)),
        with("extra", json!(1)),
        with("indication", one("plus", 0.0)),
        with("indication", one("minus", -0.3)),
        with("indication", one("either", 1e9)),
        with("indication", one("about", 0.3)),
        with("indication", two(0.1, 0.3)),
        with("indication", two(0.3, 0.0)),
        with("indication", json!({"limits": {"one": {"sign": "plus", "size_mm": 0.3}}, "direction": "sideways"})),
        // Nothing left of it at the four decimals the drawing writes, or both limits the same.
        with("indication", one("plus", 0.000_01)),
        with("indication", two(0.300_02, 0.300_01)),
    ];
    for params in asked {
        refused(&mut s, ADD, params.clone());
        assert_eq!(json_of(&s), before, "{params}");
    }
    refused(&mut s, EDIT, json!({"edge_indication": id, "set": {"indication": one("plus", 0.0)}}));
    refused(&mut s, EDIT, json!({"edge_indication": id, "set": {"along": 2.0}}));
    for command in [INSPECT, REMOVE] {
        refused(&mut s, command, json!({"edge_indication": "0000000000000"}));
        refused(&mut s, command, json!({"edge_indication": view}));
    }
    assert_eq!(json_of(&s), before);
}

/// The model losing the edge costs the symbol only its leader: it stays on the sheet, can still be
/// moved and changed, and is reported until its edge is back or replaced.
#[test]
fn a_lost_edge_keeps_the_symbol_and_is_reported() {
    let (mut s, view, top, hole) = fixture();
    let id = added(&mut s, &view, hole, one("minus", 0.2));
    let whole = items(&settled(&mut s), &id).len();
    run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": true}));
    let lost = run(&mut s, INSPECT, json!({"edge_indication": id}));
    assert_eq!(lost["status"], "suppressed");
    assert_eq!(lost["attention"].as_array().unwrap().len(), 1, "{lost}");
    let without = items(&settled(&mut s), &id).len();
    assert!(without > 0 && without < whole, "its leader is gone, the symbol is not: {without} of {whole}");

    let finding = |s: &mut Session| {
        let check = run(s, "drawing.check", json!({}));
        let object = json!({"kind": "edge_indication", "id": id});
        check["findings"].as_array().unwrap().iter().find(|f| f["object"] == object).cloned()
    };
    assert!(finding(&mut s).is_some());
    run(&mut s, EDIT, json!({"edge_indication": id, "set": {"at": [20, 30], "indication": one("minus", 0.4)}}));
    refused(&mut s, EDIT, json!({"edge_indication": id, "set": {"edge": edge(hole)}}));

    // Another edge, or its own back, puts it right.
    run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": false}));
    assert_eq!(finding(&mut s), None);
    run(&mut s, EDIT, json!({"edge_indication": id, "set": {"edge": edge(top)}}));
    assert_eq!(run(&mut s, INSPECT, json!({"edge_indication": id}))["status"], "ok");
    assert_eq!(items(&settled(&mut s), &id).len(), whole);
}

/// Limits are saved in millimetres and written as the drawing writes a length, with a real minus.
#[test]
fn limits_are_written_in_the_drawings_units_and_number_format() {
    let (mut s, view, top, hole) = fixture();
    let id = added(&mut s, &view, top, two(0.3, -0.05));
    run(&mut s, "drawing.set", json!({"profile": "iso_decimal_point"}));
    let first = settled(&mut s);
    assert_eq!(texts(&first, &id), ["−0.05", "+0.3"]);
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    assert_eq!(texts(&settled(&mut s), &id), ["−0,05", "+0,3"], "a decimal comma draws it again");
    run(&mut s, "drawing.set", json!({"profile": "iso_decimal_point", "units": "in"}));
    let inches = settled(&mut s);
    assert_ne!(inches.generation, first.generation);
    assert_eq!(texts(&inches, &id), ["−0.002", "+0.0118"]);

    // 0.001 mm is something in millimetres and nothing at four decimals of an inch.
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    run(&mut s, EDIT, json!({"edge_indication": id, "set": {"indication": one("either", 0.001)}}));
    assert_eq!(texts(&settled(&mut s), &id), ["±0.001"]);
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let inspected = run(&mut s, INSPECT, json!({"edge_indication": id}));
    assert_eq!((&inspected["status"], inspected["attention"].as_array().unwrap().len()), (&json!("ok"), 1));
    let check = run(&mut s, "drawing.check", json!({}));
    assert!(check["findings"].as_array().unwrap().iter().any(|f| f["object"]["id"] == id && f["kind"] == "failed"), "{check}");

    // It would be as unwritable at another edge, so that waits for a limit too; moving it doesn't.
    let before = json_of(&s);
    refused(&mut s, EDIT, json!({"edge_indication": id, "set": {"edge": edge(hole)}}));
    assert_eq!(json_of(&s), before);
    run(&mut s, EDIT, json!({"edge_indication": id, "set": {"at": [20, 30], "along": 0.25}}));
    run(&mut s, EDIT, json!({"edge_indication": id, "set": {"edge": edge(hole), "indication": one("either", 0.3)}}));
    assert!(run(&mut s, INSPECT, json!({"edge_indication": id})).get("attention").is_none());
}

/// The symbol follows its view and its part, and grows with the drawing's text height.
#[test]
fn the_symbol_follows_the_view_the_part_and_the_text_height() {
    let (mut s, view, top, _) = fixture();
    let id = added(&mut s, &view, top, one("plus", 0.3));
    let bounds = |s: &mut Session, id: &str| {
        let shown = settled(s);
        let raw = ids::decode(id).unwrap();
        shown.objects.iter().find(|o| o.object == raw).unwrap().bounds_mm
    };
    let first = bounds(&mut s, &id);
    run(&mut s, "drawing.view.move", json!({"view": view, "to_mm": [230, 140]}));
    let moved = bounds(&mut s, &id);
    for (was, is, by) in [(first.min.x, moved.min.x, 30.0), (first.max.x, moved.max.x, 30.0), (first.min.y, moved.min.y, -10.0)] {
        assert!((is - was - by).abs() < 1e-6, "{first:?} to {moved:?}");
    }
    run(&mut s, "drawing.set", json!({"text_height": 7.0}));
    assert!(bounds(&mut s, &id).max.y > moved.max.y + 3.0);
}

#[test]
fn move_delete_and_every_export_format() {
    let (mut s, view, top, _) = fixture();
    let folder = crate::tests::Folder::new("edge-indication-export");
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let exported = |s: &mut Session, format: &str| {
        let path = folder.path(&format!("sheet.{format}"));
        run(s, "drawing.export", json!({"sheet": sheet, "format": format, "path": path}));
        std::fs::read(&path).unwrap()
    };
    let formats = ["svg", "pdf", "dxf", "png"];
    let before = formats.map(|format| exported(&mut s, format));
    let id = added(&mut s, &view, top, two(0.3, -0.1));
    for (format, before) in formats.into_iter().zip(before) {
        assert_ne!(exported(&mut s, format), before, "{format} draws it");
    }
    let dxf = String::from_utf8(exported(&mut s, "dxf")).unwrap();
    assert!(dxf.contains("0.3") || dxf.contains("0,3"), "a DXF keeps the limits as text");

    let raw = ids::decode(&id).unwrap();
    run(&mut s, "drawing.object.move", json!({"objects": [id], "by_mm": [12.0, -5.0]}));
    let at = s.drawing("test").unwrap().edge_indication(raw).unwrap().at;
    assert!((at[0] - 22.0).abs() < 1e-9 && (at[1] - 20.0).abs() < 1e-9, "{at:?}");

    // On its own, and with its view.
    for object in [&id, &view] {
        let gone = run(&mut s, "selection.delete", json!({"items": [{"type": "drawing", "drawing": drawing, "object": object}]}));
        assert_eq!(gone["edge_indications"], json!([id]));
        assert!(s.drawing("test").unwrap().edge_indications.is_empty());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.drawing("test").unwrap().edge_indications.len(), 1);
    }
}

/// A burr's direction is the way it goes on paper, so a view turned by a quarter swaps it and one
/// turned by a half doesn't.
#[test]
fn turning_the_view_turns_the_place_and_the_direction() {
    let (mut s, view, top, _) = fixture();
    let mut asked = one("plus", 0.3);
    asked["direction"] = json!("horizontal");
    let id = ids::decode(&added(&mut s, &view, top, asked)).unwrap();
    let mut expect = |rotation: i32, at: [f64; 2], direction: Direction| {
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"rotation": rotation}}));
        let edge = s.drawing("test").unwrap().edge_indication(id).unwrap().clone();
        assert!((edge.at[0] - at[0]).abs() < 1e-9 && (edge.at[1] - at[1]).abs() < 1e-9, "{rotation}: {:?}", edge.at);
        assert_eq!(edge.indication.direction, Some(direction), "{rotation}");
    };
    expect(90, [-25.0, 10.0], Direction::Vertical);
    expect(270, [25.0, -10.0], Direction::Vertical);
    expect(0, [10.0, 25.0], Direction::Horizontal);
}

/// A view copied to another sheet takes its edge indications with it, each with an id of its own.
#[test]
fn a_view_copied_to_a_sheet_takes_its_edge_indications() {
    let (mut s, view, top, _) = fixture();
    let id = ids::decode(&added(&mut s, &view, top, two(-0.1, -0.5))).unwrap();
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let before = json_of(&s);
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": view, "sheet": sheet}))["view"].clone();
    let copy = ids::decode(copy.as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let original = d.edge_indication(id).unwrap();
    assert_eq!((ids::encode(original.view), d.edge_indications.len()), (view, 2));
    let copied = d.edge_indications.iter().find(|e| e.view == copy).unwrap();
    assert_eq!(EdgeIndication { id, view: original.view, ..(**copied).clone() }, *original);
    assert_ne!(copied.id, id);
    let check = run(&mut s, "drawing.check", json!({}));
    assert!(!check["findings"].to_string().contains(&ids::encode(copied.id)), "{check}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(json_of(&s), before);
}

/// The host's geometry never stands in for another design's: a view that comes to show one keeps
/// the record, draws nothing and says so, and takes no new one.
#[test]
fn a_view_of_another_design_draws_none_and_says_so() {
    let (mut s, view, top, _) = fixture();
    let id = ids::decode(&added(&mut s, &view, top, one("plus", 0.3))).unwrap();
    assert!(settled(&mut s).scene.groups.iter().any(|g| g.object == id));
    let folder = crate::tests::Folder::new("edge-indication-another-design");
    let path = folder.path("foreign.sc");
    let mut foreign = Session::default();
    run(&mut foreign, "solid.box", json!({"length": 24, "width": 12, "height": 8, "body_name": "Foreign"}));
    run(&mut foreign, "file.save", json!({"path": path}));
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    drawing.sources[0].path = Some(path);
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(drawing));
    let drawing = s.drawing("test").unwrap().clone();
    let once = crate::drawing_scene::build(&s, &drawing, drawing.sheets[0].id).unwrap();
    let shown = settled(&mut s);
    for (scene, failures) in [(&once.scene, &once.annotation_failures), (shown.scene.as_ref(), &shown.annotation_failures)] {
        assert!(!scene.groups.iter().any(|g| g.object == id));
        assert!(failures.iter().any(|f| f.object == id && f.reason.contains("another design")), "{failures:?}");
    }
    let why = refused(&mut s, ADD, json!({"view": view, "edge": edge(top), "at": [10, 25], "indication": one("plus", 0.3)}));
    assert!(why.contains("another design"), "{why}");
}

/// The kinds of `drawing.check`'s findings on edge indication `id`.
fn findings(s: &mut Session, id: &str) -> Vec<String> {
    let check = run(s, "drawing.check", json!({}));
    let on_it = check["findings"].as_array().unwrap().iter().filter(|f| f["object"] == json!({"kind": "edge_indication", "id": id}));
    on_it.map(|f| f["kind"].as_str().unwrap().to_owned()).collect()
}

/// An edge is read on the open design as it is now, so a view that shows another configuration would
/// get a leader to where its edge is not: it keeps the record, draws nothing and says so once, and
/// takes no new one. Back on the active configuration the symbol is as it was.
#[test]
fn a_view_of_another_configuration_draws_none_and_says_so_once() {
    let (mut s, _, [front, _], _) = crate::drawing_scene::tests::configured_front_and_top();
    let view = ids::encode(front);
    let asked = json!({"view": view, "edge": [50, 0, 20], "at": [10, 25], "indication": one("plus", 0.3)});
    let id = run(&mut s, ADD, asked.clone())["edge_indication"].as_str().unwrap().to_owned();
    let raw = ids::decode(&id).unwrap();
    let whole = items(&settled(&mut s), &id);
    assert_eq!(findings(&mut s, &id), Vec::<String>::new());

    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Long"}}));
    let drawing = s.drawing("test").unwrap().clone();
    let once = crate::drawing_scene::build(&s, &drawing, drawing.sheets[0].id).unwrap();
    let shown = settled(&mut s);
    for (scene, failures) in [(&once.scene, &once.annotation_failures), (shown.scene.as_ref(), &shown.annotation_failures)] {
        assert!(!scene.groups.iter().any(|g| g.object == raw));
        assert!(failures.iter().any(|f| f.object == raw && f.reason.contains("configuration")), "{failures:?}");
    }
    assert_eq!(findings(&mut s, &id), ["failed"]);
    let inspected = run(&mut s, INSPECT, json!({"edge_indication": id}));
    assert!(inspected["attention"][0].as_str().unwrap().contains("configuration"), "{inspected}");
    assert!(refused(&mut s, ADD, asked).contains("configuration"));
    assert!(refused(&mut s, EDIT, json!({"edge_indication": id, "set": {"edge": [50, 0, 0]}})).contains("configuration"));

    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "active"}}));
    assert_eq!(items(&settled(&mut s), &id), whole);
}

/// A deferred drawing shows an edge indication as it last was, leader and all: a change to the model
/// leaves it out of date and nothing else until Update.
#[test]
fn a_held_views_edge_indication_is_out_of_date_not_suppressed() {
    let (mut s, view, top, hole) = fixture();
    let both = [added(&mut s, &view, hole, one("minus", 0.2)), added(&mut s, &view, top, one("plus", 0.3))];
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let shown = settled(&mut s);
    let whole = both.each_ref().map(|id| items(&shown, id));
    assert_eq!(both.each_ref().map(|id| findings(&mut s, id)), [vec![], Vec::<String>::new()]);

    run(&mut s, "timeline.suppress", json!({"feature": "Hole", "suppressed": true}));
    for id in &both {
        assert_eq!(findings(&mut s, id), ["out_of_date"]);
    }
    let shown = settled(&mut s);
    assert_eq!(both.each_ref().map(|id| items(&shown, id)), whole, "the sheet shows them as they were");

    run(&mut s, "drawing.update", json!({}));
    assert_eq!(both.each_ref().map(|id| findings(&mut s, id)), [vec!["suppressed".to_owned()], vec![]]);
}
