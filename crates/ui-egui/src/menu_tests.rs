//! Context menu tests: what the menus offer for each target, and that their items act.

use crate::test_support::sample_app;
use cad_values::Vec3;
use egui::pos2;
use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::geom::prelude::*;

use crate::context_menu::{self, Target};
use crate::ui_kit::Item;
use crate::viewport::Hit;
use crate::{Services, SolveApp};

/// W71: a weld's menu enters a test's result with a day on it, and takes the last one away.
#[test]
fn a_weld_s_menu_enters_a_test_result_w71() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let target = Target::Weld { id: app.session.doc.welds[0].id };
    let items = |app: &SolveApp| context_menu::entries(app, &target).into_iter().filter(|i| i.id == "weld.inspection").collect::<Vec<_>>();
    // five methods with three results each, and nothing to take away yet
    let take = |app: &SolveApp| find(&items(app), "Take Away the Last").enabled;
    assert_eq!((items(&app).len(), take(&app)), (16, false));
    act(&mut app, &target, "Rejected");
    let kept = app.session.doc.welds[0].tests.clone();
    assert_eq!((kept.len(), kept[0].method.as_str(), kept[0].result.name()), (1, "VT", "rejected"));
    assert!(kept[0].date.is_some() && kept[0].validate().is_ok(), "{kept:?}");
    assert!(take(&app));
    act(&mut app, &target, "Take Away the Last");
    assert!(app.session.doc.welds[0].tests.is_empty());
}

/// T283: a weld's menu marks how far its review is and ticks the mark it has.
#[test]
fn a_weld_s_menu_marks_its_review_t283() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let target = Target::Weld { id: app.session.doc.welds[0].id };
    let ticked = |app: &SolveApp| -> Vec<String> {
        let marks = context_menu::entries(app, &target).into_iter().filter(|i| i.id == "weld.review");
        marks.filter(|i| i.checked == Some(true)).map(|i| i.label).collect()
    };
    assert_eq!(ticked(&app), ["None"]);
    act(&mut app, &target, "Approved");
    assert_eq!(ticked(&app), ["Approved"]);
    assert_eq!(app.session.doc.welds[0].review.map(|r| r.name()), Some("approved"));
}

/// W43: the Welds folder's menu sets the design's execution class and ticks the one it has; None takes it away, in one
/// undo step. Started from the command search it says the class.
#[test]
fn the_welds_folder_sets_the_execution_class_w43() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let menu = |folder: &str| Target::Folder { component: 0, folder: folder.into(), scope: "c0".into() };
    let ticked = |app: &SolveApp| -> Vec<String> {
        let classes = context_menu::entries(app, &menu("welds")).into_iter().filter(|i| i.id == "weld.execution_class");
        classes.filter(|i| i.checked == Some(true)).map(|i| i.label).collect()
    };
    let class = |app: &SolveApp| app.session.doc.weld_execution_class.map(|c| c.name());
    assert_eq!((ticked(&app), class(&app)), (vec!["None".to_owned()], None));
    act(&mut app, &menu("welds"), "EXC3");
    assert_eq!((ticked(&app), class(&app)), (vec!["EXC3".to_owned()], Some("EXC3")));
    act(&mut app, &menu("welds"), "None");
    assert_eq!((ticked(&app), class(&app)), (vec!["None".to_owned()], None));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(class(&app), Some("EXC3"), "one undo step");
    app.start("weld.execution_class");
    assert!(app.status.as_ref().is_some_and(|(said, ..)| said.contains("EXC3")), "{:?}", app.status);
    assert!(context_menu::entries(&app, &menu("weld_symbols")).iter().all(|i| i.id != "weld.execution_class"));
}

#[test]
fn properties_leave_with_the_document_but_survive_a_failed_open() {
    let mut app = sample_app();
    app.menu.props = Some(("Prior body".into(), json!({"volume_mm3":42})));
    app.start("config.table");
    assert!(app.dialog.is_some());
    assert!(app.run("doc.open", json!({"path":"__missing_properties_regression__.solidcraft"})).is_err());
    assert!(app.menu.props.is_some());
    assert!(app.dialog.is_some());
    app.run("file.new", json!({"name":"New design"})).unwrap();
    assert!(app.menu.props.is_none());
    assert!(app.dialog.is_none());
    app.menu.props = Some(("New design".into(), json!({})));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(app.menu.props.is_none());
    app.menu.props = Some(("Blank design".into(), json!({})));
    crate::documents::adopt(&mut app, solidcraft_engine_app::session());
    assert!(app.menu.props.is_none());
}

fn find(items: &[Item], label: &str) -> Item {
    items
        .iter()
        .find(|i| i.label == label)
        .cloned()
        .unwrap_or_else(|| panic!("no `{label}` in {:?}", items.iter().map(|i| &i.label).collect::<Vec<_>>()))
}

/// Run the item labelled `label` of the target's menu or one of its flyouts.
fn act(app: &mut SolveApp, t: &Target, label: &str) {
    let item = find(&context_menu::entries(app, t), label);
    context_menu::run_item(app, &item, pos2(0.0, 0.0));
}

#[test]
fn linked_component_opens_its_part_in_a_tab_and_reports_a_missing_source() {
    let mut h = crate::scenario::Harness::new();
    let part = h.dir.join("part.solidcraft");
    let assembly = h.dir.join("assembly.solidcraft");
    let mut source = solidcraft_engine_app::session();
    source.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    let inserted = h.app.run("component.insert_design", json!({"path": part})).unwrap();
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    let other_part = h.dir.join("other-part.solidcraft");
    let mut other_source = solidcraft_engine_app::session();
    other_source.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    other_source.execute("file.save", &json!({"path": other_part})).unwrap();
    let other = h.app.run("component.insert_design", json!({"path": other_part})).unwrap();
    let other_component = other["component"].as_u64().unwrap();
    h.app.run("file.save", json!({"path": assembly})).unwrap();

    h.app.tree.picked_components = vec![component, other_component];
    let linked = Target::Component { id: component };
    let row = context_menu::items(&h.app, &linked);
    assert!(row.iter().any(|item| item.label == "Open Linked Design"));
    let placed = context_menu::items(&h.app, &Target::Occurrence { path: vec![occurrence] });
    assert!(placed.iter().any(|item| item.label == "Open Linked Design"));
    assert!(!context_menu::items(&h.app, &Target::Component { id: 0 }).iter().any(|item| item.label == "Open Linked Design"));

    act(&mut h.app, &linked, "Open Linked Design");
    // The part opens in the background. A count of frames is no bound for that: frames are quick
    // while a loaded machine is slow to read the file. Wait as `Harness::settle` waits for a load.
    let began = std::time::Instant::now();
    while h.app.session.path.as_deref() != part.to_str() && began.elapsed() < std::time::Duration::from_secs(120) {
        h.frame();
    }
    assert_eq!(h.app.session.path.as_deref(), part.to_str());
    assert_eq!(h.app.docs.count(), 2);
    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.session.path.as_deref(), assembly.to_str());

    std::fs::remove_file(&part).unwrap();
    act(&mut h.app, &linked, "Open Linked Design");
    assert_eq!(h.app.docs.count(), 2);
    assert_eq!(h.app.session.path.as_deref(), assembly.to_str());
    assert!(h.app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains("Linked design not found")));
}

fn body(app: &SolveApp) -> String {
    app.session.model.state().bodies[0].name.clone()
}

#[test]
fn empty_space_offers_view_items_and_greys_out_undo() {
    let mut app = sample_app();
    app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    app.session.undo.clear();
    let items = context_menu::items(&app, &Target::Viewport);
    assert!(!find(&items, "Undo").enabled, "nothing to undo");
    assert!(find(&items, "Fit").enabled);
    assert_eq!(context_menu::radial_items(&app).len(), 8);
    assert!(!context_menu::radial_items(&app)[0].enabled, "no command to repeat yet");
    // Hide Origin toggles.
    context_menu::run_item(&mut app, &find(&items, "Hide Origin"), pos2(0.0, 0.0));
    assert!(!app.origin_shown());
}

/// Measure sits at the top level of the empty-space menu too (#27137), as it does on a face or
/// an edge: it opens Measure, which asks for what to measure, one right-click away.
#[test]
fn the_empty_space_menu_offers_measure() {
    let mut app = sample_app();
    let items = context_menu::items(&app, &Target::Viewport);
    let measure = find(&items, "Measure");
    assert_eq!(measure.id, "inspect.measure");
    assert!(measure.enabled, "Measure is offered on empty space");
    // Beside the modelling entries it joins: after Fillet, before Undo.
    let at = |label: &str| items.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("no `{label}`"));
    assert!(at("Fillet") < at("Measure") && at("Measure") < at("Undo"), "{:?}", items.iter().map(|i| &i.label).collect::<Vec<_>>());
    // A plane under the cursor gets this same menu (#3032), so it offers Measure too.
    app.menu.plane = Some("XY".into());
    let on_plane = context_menu::items(&app, &Target::Viewport);
    assert!(on_plane.iter().any(|i| i.id == "inspect.measure"), "a plane under the cursor offers Measure too");
}

#[test]
fn appearance_browser_action_targets_the_clicked_body() {
    let mut app = sample_app();
    let b = body(&app);
    app.run("select.clear", json!({})).unwrap();
    act(&mut app, &Target::Body { name: b.clone() }, "Appearance");
    let dialog = app.dialog.as_ref().unwrap();
    assert!(matches!(dialog.kind, crate::dialogs::Kind::Appearance(_)));
    assert_eq!(dialog.inputs[0].items, vec![solidcraft_engine::Sel::Body { name: b }]);
}

#[test]
fn appearance_component_action_assigns_an_inherited_look() {
    let mut app = sample_app();
    let created = app.run("component.create", json!({"name": "Painted part"})).unwrap();
    let id = created["component"].as_u64().unwrap();
    act(&mut app, &Target::Component { id }, "Appearance");
    let d = app.dialog.clone().unwrap();
    let commands = crate::dialogs::apply_commands(&app, &d).unwrap();
    assert_eq!(commands[0].1["components"], json!(["Painted part"]));
    for (id, p) in commands {
        app.run(&id, p).unwrap();
    }
    assert!(app.session.doc.appearances.components.contains_key(&id));
}

/// A right-click on a sketch curve in the viewport reaches the sketch's own menu, the one the
/// browser row opens, Edit Sketch among it.
#[test]
fn a_sketch_curve_in_the_viewport_offers_the_sketch_menu() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let (sketch, curve) = {
        let st = app.session.world_state().unwrap();
        let ss = st.sketches.first().expect("the design has one sketch");
        (ss.feature, ss.sketch.curves.first().expect("the rectangle drew curves").id.clone())
    };
    app.run("select.set", json!({"items": [{"type": "external_sketch_curve", "sketch": sketch, "id": curve}]})).unwrap();
    let items = context_menu::items(&app, &Target::Viewport);
    // Item for item the browser row's menu, with Normal to Selection for the picked curve after
    // Look At, and the viewport's Clear Selection at the end.
    let row = context_menu::items(&app, &Target::Sketch { id: sketch });
    let labels = |v: &[Item]| v.iter().map(|i| i.label.clone()).collect::<Vec<_>>();
    let mut expected = labels(&row);
    let look_at = expected.iter().position(|label| label == "Look At").expect("the sketch's menu has Look At");
    expected.insert(look_at + 1, "Normal to Selection".to_string());
    expected.extend([String::new(), "Clear Selection".to_string()]);
    assert_eq!(labels(&items), expected);
    let edit = find(&items, "Edit Sketch");
    assert_eq!(edit.id, "ui.editSketch");
    assert_eq!(edit.params, Some(json!({"sketch": sketch})));
    assert!(edit.enabled);
    context_menu::run_item(&mut app, &edit, pos2(0.0, 0.0));
    assert_eq!(app.session.active_sketch, Some(sketch), "Edit Sketch opens the sketch that was right-clicked");
    // The sketch is open now: the viewport offers the sketch-editing menu, not a second Edit Sketch.
    let editing = context_menu::items(&app, &Target::Viewport);
    assert!(find(&editing, "Finish Sketch").enabled);
    assert!(!editing.iter().any(|i| i.label == "Edit Sketch"), "{:?}", labels(&editing));
}

/// A right-click on a line of the open sketch that is not selected picks it, and its menu offers
/// the line types of the sketch panel's Line Type buttons, Centerline among them (#24827).
#[test]
fn right_click_on_an_unselected_sketch_line_offers_its_line_types() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    let sketch = app.session.active_sketch.expect("the sketch is open");
    app.run("sketch.line", json!({"points": [[0, 0], [40, 0]]})).unwrap();
    app.run("select.clear", json!({})).unwrap();
    app.viewport.hover = Some(Hit::SketchCurve { sketch, id: "l1".into(), straight: true, point: Vec3::new(20.0, 0.0, 0.0), ink_frame: None });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert!(app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::SketchCurve { id, .. } if id == "l1")));
    let items = context_menu::items(&app, &Target::Viewport);
    for label in ["Normal / Construction", "Centerline", "Infinite Line"] {
        assert!(find(&items, label).enabled, "{label}");
    }
    context_menu::run_item(&mut app, &find(&items, "Centerline"), pos2(0.0, 0.0));
    let sk = app.session.doc.sketch(sketch).expect("the sketch");
    assert!(sk.curves.iter().any(|c| c.id == "l1" && c.centerline), "the menu's Centerline makes the line a centerline");
}

/// A right-click inside a finished sketch's closed shape (a profile) keeps Extrude and Revolve for
/// that profile, and also offers the sketch's own entries, Edit Sketch and Redefine Sketch Plane
/// among them (#22106).
#[test]
fn a_sketch_profile_in_the_viewport_offers_the_sketch_menu() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.world_state().unwrap().sketches.first().expect("the design has one sketch").feature;
    app.run("select.set", json!({"items": [{"type": "profile", "sketch": sketch, "index": 0}]})).unwrap();
    let items = context_menu::items(&app, &Target::Viewport);
    let labels = items.iter().map(|i| i.label.clone()).collect::<Vec<_>>();
    // Extrude and Revolve act on the selected profile, as before, and appear once each.
    assert_eq!(find(&items, "Extrude").id, "solid.extrude");
    assert_eq!(find(&items, "Revolve").id, "solid.revolve");
    assert_eq!(labels.iter().filter(|l| *l == "Extrude").count(), 1, "{labels:?}");
    assert_eq!(labels.iter().filter(|l| *l == "Revolve").count(), 1, "{labels:?}");
    let redefine = find(&items, "Redefine Sketch Plane");
    assert_eq!(redefine.params, Some(json!({"sketch": sketch})));
    let edit = find(&items, "Edit Sketch");
    assert_eq!(edit.params, Some(json!({"sketch": sketch})));
    assert!(edit.enabled);
    context_menu::run_item(&mut app, &edit, pos2(0.0, 0.0));
    assert_eq!(app.session.active_sketch, Some(sketch), "Edit Sketch opens the sketch whose profile was right-clicked");
}

/// With profiles of two sketches selected, the sketch entries follow the profile under the
/// right-click, not the first one selected (#22106).
#[test]
fn a_profile_menu_with_two_sketches_selected_follows_the_profile_under_the_pointer() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, p0, p1) in [("First", [0, 0], [40, 30]), ("Second", [60, 0], [100, 30])] {
        app.run("sketch.create", json!({"plane": "XY", "name": name})).unwrap();
        app.run("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
    }
    let id = |app: &SolveApp, name: &str| app.session.doc.features.iter().find(|f| f.name == name).unwrap().id;
    let (first, second) = (id(&app, "First"), id(&app, "Second"));
    let items = json!([{"type": "profile", "sketch": first, "index": 0}, {"type": "profile", "sketch": second, "index": 0}]);
    app.run("select.set", json!({"items": items})).unwrap();
    let edit_params = |app: &SolveApp| find(&context_menu::items(app, &Target::Viewport), "Edit Sketch").params;
    // No profile under the pointer (the menu opened another way): the first selected one.
    assert_eq!(edit_params(&app), Some(json!({"sketch": first})));
    app.menu.profile_sketch = Some(second);
    assert_eq!(edit_params(&app), Some(json!({"sketch": second})));
    let redefine = find(&context_menu::items(&app, &Target::Viewport), "Redefine Sketch Plane");
    assert_eq!(redefine.params, Some(json!({"sketch": second})));
}

#[test]
fn edit_sketch_in_place_follows_edit_sketch_and_requires_one_built_sketch() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let mut sketches = Vec::new();
    for name in ["Base", "Guide"] {
        sketches.push(app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap()["sketch"].as_u64().unwrap());
        app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
    }
    let id = sketches[0];
    app.run("select.set", json!({"items":[{"type":"profile","sketch":id,"index":0}]})).unwrap();
    for target in [Target::Sketch { id }, Target::Timeline { feature: id }, Target::Viewport] {
        let items = context_menu::items(&app, &target);
        let edit = items.iter().position(|item| item.label == "Edit Sketch").unwrap();
        assert_eq!(items[edit + 1].label, "Edit Sketch in Place");
        assert_eq!(items[edit + 1].params, Some(json!({"sketch":id})));
        assert!(items[edit + 1].enabled);
    }
    app.run("select.set", json!({"items":[{"type":"feature","id":id},{"type":"feature","id":sketches[1]}]})).unwrap();
    for target in [Target::Sketch { id }, Target::Timeline { feature: id }] {
        assert!(!find(&context_menu::items(&app, &target), "Edit Sketch in Place").enabled);
    }
    app.run("select.clear", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch":"Guide","distance":10})).unwrap();
    app.edit_sketch(sketches[1]);
    assert_eq!(app.session.doc.marker, Some(2));
    for target in [Target::Sketch { id }, Target::Timeline { feature: id }] {
        let items = context_menu::items(&app, &target);
        assert!(!find(&items, "Edit Sketch in Place").enabled);
        assert!(find(&items, "Edit Sketch").enabled);
    }
    // A stale menu action must not finish Guide and restore its marker either.
    app.open_sketch(id, None, None, crate::SketchOpen::InPlace);
    assert_eq!(app.session.active_sketch, Some(sketches[1]));
    assert_eq!(app.session.doc.marker, Some(2));
    app.finish_sketch();
    assert_eq!(app.session.doc.marker, None);
    assert!(find(&context_menu::items(&app, &Target::Sketch { id }), "Edit Sketch in Place").enabled);
    app.run("timeline.roll_to", json!({"position":0})).unwrap();
    let items = context_menu::items(&app, &Target::Timeline { feature: id });
    assert!(!find(&items, "Edit Sketch in Place").enabled);
    assert!(find(&items, "Edit Sketch").enabled);
}

#[test]
fn brush_3d_from_the_context_menu_discards_an_untouched_empty_sketch() {
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    assert!(h.app.session.doc.feature(sketch).is_some(), "the scripted sketch is retained");

    act(&mut h.app, &Target::Sketch { id: sketch }, "3D Brush");
    assert_eq!(h.app.session.active_sketch, Some(sketch));
    assert!(h.app.tool.as_ref().is_some_and(|tool| tool.cmd == crate::brush_3d::COMMAND));
    h.app.finish_sketch();
    h.settle();

    assert!(h.app.session.doc.feature(sketch).is_none());
}

/// The History bar names the edit item as the Browser does: Edit Sketch on a sketch, Edit
/// Feature on any other feature (#14366).
#[test]
fn the_history_bar_offers_edit_sketch_on_a_sketch() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch": "Base", "distance": 10, "name": "Block"})).unwrap();
    let id = |app: &SolveApp, name: &str| app.session.doc.features.iter().find(|f| f.name == name).unwrap().id;
    let (sketch, block) = (id(&app, "Base"), id(&app, "Block"));
    let labels = |v: &[Item]| v.iter().map(|i| i.label.clone()).collect::<Vec<_>>();
    let on_sketch = context_menu::items(&app, &Target::Timeline { feature: sketch });
    assert!(!on_sketch.iter().any(|i| i.label == "Edit Feature"), "{:?}", labels(&on_sketch));
    let edit = find(&on_sketch, "Edit Sketch");
    assert_eq!((&*edit.icon, edit.params.clone()), ("sketch", Some(json!({"feature": sketch}))));
    let on_block = context_menu::items(&app, &Target::Timeline { feature: block });
    assert!(find(&on_block, "Edit Feature").enabled);
    assert!(!on_block.iter().any(|i| i.label == "Edit Sketch"), "{:?}", labels(&on_block));
    context_menu::run_item(&mut app, &edit, pos2(0.0, 0.0));
    assert_eq!(app.session.active_sketch, Some(sketch), "Edit Sketch opens the sketch that was right-clicked");
}

/// Solid geometry in the selection keeps the body menu: a right-click on a face offers the
/// face's commands even when a sketch curve is selected as well.
#[test]
fn a_selected_face_keeps_the_body_menu_beside_a_sketch_curve() {
    let mut app = sample_app();
    let b = body(&app);
    let sketch = app.session.world_state().unwrap().sketches.first().expect("the sample design has sketches").feature;
    let items = json!([
        {"type": "face", "body": b, "index": 0, "point": [0, 0, 0]},
        {"type": "external_sketch_curve", "sketch": sketch, "id": "l1"},
    ]);
    app.run("select.set", json!({"items": items})).unwrap();
    let items = context_menu::items(&app, &Target::Viewport);
    assert!(find(&items, "Press Pull").enabled);
    assert!(find(&items, "Edit Profile Sketch").enabled);
    assert!(!items.iter().any(|i| i.label == "Redefine Sketch Plane"), "the face menu, not the sketch menu");
}

/// With faces or edges of two bodies selected, Properties and Save As Mesh take both bodies, as
/// Show/Hide and Opacity do.
#[test]
fn face_and_edge_menus_take_every_selected_body_for_properties_and_mesh() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("One", 0), ("Two", 20)] {
        app.run("solid.box", json!({"body_name":name,"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new"})).unwrap();
    }
    let faces = json!([
        {"type": "face", "body": "One", "index": 0, "point": [0, 0, 0]},
        {"type": "face", "body": "Two", "index": 0, "point": [20, 0, 0]},
    ]);
    let edges = json!([
        {"type": "edge", "body": "One", "point": [5, 0, 10]},
        {"type": "edge", "body": "Two", "point": [25, 0, 10]},
    ]);
    let mut seen = Vec::new();
    for (items, labels) in [(faces, &["Properties", "Save As Mesh"][..]), (edges, &["Save As Mesh"][..])] {
        app.run("select.set", json!({ "items": items })).unwrap();
        let menu = context_menu::items(&app, &Target::Viewport);
        for label in labels {
            seen.push(find(&menu, label).params.unwrap()["bodies"].clone());
        }
    }
    assert_eq!(seen, vec![json!(["One", "Two"]); 3]);
}

/// A right-click on a face or edge that is part of a multi-selection keeps the whole selection:
/// the pick keeps a point of its own, so the face is compared by body and index (#3733).
#[test]
fn right_click_on_a_selected_face_keeps_the_multi_selection() {
    let mut app = sample_app();
    let b = body(&app);
    app.run(
        "select.set",
        json!({"items": [
            {"type": "face", "body": b, "index": 0, "point": [1, 2, 3]},
            {"type": "face", "body": b, "index": 1, "point": [4, 5, 6]},
        ]}),
    )
    .unwrap();
    app.viewport.hover = Some(Hit::Face { body: b.clone(), index: 0, point: Vec3::new(9.0, 9.0, 9.0) });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert_eq!(app.session.selection.len(), 2, "the right-click keeps the faces it is about: {:?}", app.session.selection);
    // A face outside the selection is still picked, so its menu is about the face under the cursor.
    app.viewport.hover = Some(Hit::Face { body: b, index: 2, point: Vec3::new(9.0, 9.0, 9.0) });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert_eq!(app.session.selection.len(), 1, "a face outside the selection is picked: {:?}", app.session.selection);
}

/// A right-click on a face of a selected body keeps the whole selection: the body is what is
/// selected, so the menu is about the bodies and the face under the cursor does not replace them
/// (#5849).
#[test]
fn right_click_on_a_face_of_a_selected_body_keeps_the_bodies() {
    let mut app = sample_app();
    let first = body(&app);
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0]})).unwrap();
    let second = app.session.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| *n != first).expect("a second body");
    let both = vec![solidcraft_engine::Sel::Body { name: first.clone() }, solidcraft_engine::Sel::Body { name: second.clone() }];
    app.run("select.set", json!({"items": [{"type": "body", "name": first}, {"type": "body", "name": second}]})).unwrap();
    // A face of the first body: both bodies stay selected, and the menu stays the bodies' menu.
    app.viewport.hover = Some(Hit::Face { body: first.clone(), index: 0, point: Vec3::new(9.0, 9.0, 9.0) });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert_eq!(app.session.selection, both, "the right-click keeps the bodies it is about");
    assert!(!context_menu::items(&app, &Target::Viewport).iter().any(|i| i.label == "Create Sketch"), "the bodies' menu, not the face menu");
    // An edge and a vertex of a selected body count the same way.
    app.viewport.hover = Some(Hit::Edge { body: first.clone(), index: 0, mid: Vec3::new(9.0, 9.0, 9.0), point: Vec3::new(9.0, 9.0, 9.0) });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert_eq!(app.session.selection, both, "an edge of a selected body keeps the bodies");
    // A face of a body outside the selection is still picked, so the menu is about that face.
    app.run("select.set", json!({"items": [{"type": "body", "name": first}]})).unwrap();
    app.viewport.hover = Some(Hit::Face { body: second, index: 0, point: Vec3::new(9.0, 9.0, 9.0) });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert!(
        matches!(app.session.selection.as_slice(), [solidcraft_engine::Sel::Face { .. }]),
        "a face of an unselected body is picked: {:?}",
        app.session.selection
    );
}

#[test]
fn face_menu_hides_and_finds_the_body() {
    let mut app = sample_app();
    let b = body(&app);
    app.run("select.set", json!({"items": [{"type": "face", "body": b, "index": 0, "point": [0, 0, 0]}]})).unwrap();
    let items = context_menu::items(&app, &Target::Viewport);
    for l in ["Create Sketch", "Offset Plane", "Press Pull", "Extrude", "Measure", "Find in Browser", "Find in Timeline"] {
        assert!(find(&items, l).enabled, "{l}");
    }
    assert!(find(&items, "Appearance").enabled);
    context_menu::run_item(&mut app, &find(&items, "Find in Timeline"), pos2(0.0, 0.0));
    assert!(matches!(app.session.selection.as_slice(), [solidcraft_engine::Sel::Feature { .. }]));
    context_menu::run_item(&mut app, &find(&items, "Show/Hide"), pos2(0.0, 0.0));
    assert_eq!(app.session.visibility.hidden_bodies, vec![b]);
}

/// A curved face, or several faces, offer Press Pull where a flat face offers Create Sketch, Extrude
/// and Offset Plane; nothing that cannot act on the faces is listed.
#[test]
fn face_menu_lists_only_what_acts_on_the_faces() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    app.run("solid.hole", json!({"position":[20,15,20],"diameter":8})).unwrap();
    let count = app.session.world_state().unwrap().body("Plate").map(|b| solidcraft_engine::doc::naming::face_names(b).len()).unwrap_or(0);
    let planar = |app: &SolveApp, i: usize| crate::dialogs::planar_face(&app.session, "Plate", i).is_some();
    let flat: Vec<usize> = (0..count).filter(|&i| planar(&app, i)).collect();
    let curved = (0..count).find(|&i| !planar(&app, i)).expect("the hole has a curved wall");
    let face = |i: usize| json!({"type": "face", "body": "Plate", "index": i, "point": [0, 0, 0]});
    let labels = |app: &mut SolveApp, faces: Vec<serde_json::Value>| {
        app.run("select.set", json!({ "items": faces })).unwrap();
        let items = context_menu::items(app, &Target::Viewport);
        assert!(items.iter().all(|i| i.enabled || i.id == "-"), "a greyed-out item in {:?}", items.iter().map(|i| &i.label).collect::<Vec<_>>());
        items.into_iter().map(|i| i.label).collect::<Vec<_>>()
    };
    let one = labels(&mut app, vec![face(flat[0])]);
    for l in ["Create Sketch", "Extrude", "Offset Plane", "Look At", "Print Face", "Press Pull", "Export Face as DXF…"] {
        assert!(one.iter().any(|x| x == l), "no `{l}` for a flat face in {one:?}");
    }
    for faces in [vec![face(curved)], vec![face(flat[0]), face(flat[1])]] {
        let got = labels(&mut app, faces);
        for l in ["Create Sketch", "Extrude", "Offset Plane", "Print Face", "Export Face as DXF…"] {
            assert!(!got.iter().any(|x| x == l), "`{l}` in {got:?}");
        }
        assert_eq!(got.iter().filter(|x| *x == "Press Pull").count(), 1, "{got:?}");
        assert!(got.iter().position(|x| x == "Press Pull") < got.iter().position(|x| x == "Shell"), "{got:?}");
    }
}

/// #21776: Export Face as DXF offers the body's name, then writes the right-clicked face.
#[test]
fn export_face_as_dxf_writes_the_face_to_the_file_picked() {
    let mut h = crate::scenario::Harness::new();
    let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let (seen, dir) = (offered.clone(), h.dir.clone());
    h.app.services.pick_save = Some(Box::new(move |name, _| {
        seen.borrow_mut().push(name.to_string());
        Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
    }));
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("select.set", json!({"items": [{"type": "face", "body": "Plate", "point": [20, 15, 20]}]})).unwrap();
    let items = context_menu::items(&h.app, &Target::Viewport);
    context_menu::run_item(&mut h.app, &find(&items, "Export Face as DXF…"), pos2(0.0, 0.0));
    h.frames(3);
    assert_eq!(*offered.borrow(), ["Plate.dxf"]);
    let text = std::fs::read_to_string(h.dir.join("Plate.dxf")).unwrap();
    assert_eq!(solidcraft_engine::io::read_dxf(&text).unwrap().len(), 4);
    // With its top taken off the box is a surface body, which has no such export.
    h.app.run("face.delete", json!({"faces": [[20, 15, 20]], "heal": false})).unwrap();
    h.app.run("select.set", json!({"items": [{"type": "face", "body": "Plate", "point": [20, 0, 10]}]})).unwrap();
    let items = context_menu::items(&h.app, &Target::Viewport);
    assert!(items.iter().any(|i| i.label == "Create Sketch"), "a flat face is selected");
    assert!(!items.iter().any(|i| i.label == "Export Face as DXF…"), "offered for a surface body");
}

#[test]
fn body_menu_isolates_renames_locks_and_deletes() {
    let mut app = sample_app();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0]})).unwrap();
    let b = body(&app);
    let t = Target::Body { name: b.clone() };
    let items = context_menu::items(&app, &t);
    context_menu::run_item(&mut app, &find(&items, "Isolate"), pos2(0.0, 0.0));
    assert_eq!(app.session.visibility.hidden_bodies.len(), 1, "the other body is hidden");
    assert!(!app.session.visibility.hidden_bodies.contains(&b));
    // Rename through the rename box.
    context_menu::run_item(&mut app, &find(&items, "Rename"), pos2(10.0, 10.0));
    context_menu::finish_rename(&mut app, Some("Base"), true).unwrap();
    assert!(app.session.model.state().body("Base").is_some());
    // Locked bodies can't be moved or deleted.
    let t = Target::Body { name: "Base".into() };
    act(&mut app, &t, "Lock");
    let items = context_menu::items(&app, &t);
    assert!(!find(&items, "Delete").enabled && !find(&items, "Move/Copy").enabled);
    context_menu::run_item(&mut app, &find(&items, "Unlock"), pos2(0.0, 0.0));
    let n = app.session.model.state().bodies.len();
    act(&mut app, &t, "Delete");
    assert_eq!(app.session.model.state().bodies.len(), n - 1);
}

/// #12341: Rename on a body row that is part of a selection of several bodies renames the whole
/// selection: the first body takes the name, the others the numbered names after it. A body
/// alone still renames on its own.
#[test]
fn body_menu_rename_on_a_selection_renames_every_selected_body() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (i, n) in ["A", "B", "C"].iter().enumerate() {
        app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10 * i, 0, 0], "body_name": n})).unwrap();
    }
    let names = |app: &SolveApp| app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let has = |items: &[Item], label: &str| items.iter().any(|i| i.label == label);
    // With one body selected, the menu has Rename alone, as before.
    app.run("select.set", json!({"items": [{"type": "body", "name": "C"}]})).unwrap();
    let items = context_menu::items(&app, &Target::Body { name: "C".into() });
    assert!(!has(&items, "Rename Selected Bodies"));
    assert_eq!(find(&items, "Rename").shortcut, "F2");
    app.run("select.set", json!({"items": [{"type": "body", "name": "A"}, {"type": "body", "name": "C"}]})).unwrap();
    // The row right-clicked is C, one of the two selected bodies. Rename renames C alone, as it
    // did before #12341.
    let items = context_menu::items(&app, &Target::Body { name: "C".into() });
    assert!(find(&items, "Rename").enabled);
    assert_eq!(find(&items, "Rename").shortcut, "", "F2 renames the selection, not only C");
    context_menu::run_item(&mut app, &find(&items, "Rename"), pos2(10.0, 10.0));
    context_menu::finish_rename(&mut app, Some("Green"), true).unwrap();
    assert_eq!(names(&app), ["A", "B", "Green"]);
    // Rename Selected Bodies, beside it, renames both selected bodies.
    let items = context_menu::items(&app, &Target::Body { name: "Green".into() });
    let all = find(&items, "Rename Selected Bodies");
    assert!(all.enabled);
    assert_eq!(all.shortcut, "F2");
    context_menu::run_item(&mut app, &all, pos2(10.0, 10.0));
    context_menu::finish_rename(&mut app, Some("Red"), true).unwrap();
    assert_eq!(names(&app), ["Red", "B", "Red (2)"]);
    // A row outside the selection has Rename alone, and it renames only itself.
    let items = context_menu::items(&app, &Target::Body { name: "B".into() });
    assert!(!has(&items, "Rename Selected Bodies"));
    context_menu::run_item(&mut app, &find(&items, "Rename"), pos2(10.0, 10.0));
    context_menu::finish_rename(&mut app, Some("Blue"), true).unwrap();
    assert_eq!(names(&app), ["Red", "Blue", "Red (2)"]);
}

/// #12341: F2 on several selected bodies opens one Rename box, and Enter renames them all.
#[test]
fn f2_on_several_selected_bodies_renames_them_all() {
    let mut h = crate::scenario::Harness::new();
    for (i, n) in ["A", "B", "C"].iter().enumerate() {
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10 * i, 0, 0], "body_name": n})).unwrap();
    }
    let all = ["A", "B", "C"].map(|n| json!({"type": "body", "name": n}));
    h.app.run("select.set", json!({"items": all})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "F2"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some(), "F2 opens the Rename box");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "Test"})).unwrap();
    h.frames(1);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Test", "Test (2)", "Test (3)"], "status {:?}", h.app.status);
}

/// #8120: Isolate on a body or component menu toggles to Unisolate and restores the rest.
#[test]
fn isolate_on_body_and_component_menus_toggles_unisolate() {
    let mut app = sample_app();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0]})).unwrap();
    let kept = body(&app);
    let t = Target::Body { name: kept.clone() };
    // #3504: each entry shows its key.
    assert!(context_menu::items(&app, &t).iter().any(|i| i.label == "Isolate" && i.shortcut == crate::ui_kit::chord_label("Ctrl+I")));
    act(&mut app, &t, "Isolate");
    assert!(!app.session.visibility.hidden_bodies.is_empty());
    let after = context_menu::items(&app, &t);
    assert!(
        after.iter().any(|i| i.label == "Exit Isolation" && i.shortcut == crate::ui_kit::chord_label("Ctrl+Shift+I")),
        "same menu offers Exit Isolation"
    );
    // On what is already all that shows, Isolate would change nothing: Exit Isolation alone.
    assert!(!after.iter().any(|i| i.label == "Isolate"), "only Exit Isolation on the isolated body");
    let other = app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| n != &kept).unwrap();
    app.run("browser.visibility", json!({"items": [kept.clone(), other], "visible": true, "isolate": true})).unwrap();
    let wider = context_menu::items(&app, &t);
    assert!(
        wider.iter().any(|i| i.label == "Isolate") && wider.iter().any(|i| i.label == "Exit Isolation"),
        "inside a wider isolation Isolate narrows it"
    );
    act(&mut app, &t, "Exit Isolation");
    assert!(app.session.visibility.hidden_bodies.is_empty(), "Unisolate restores every body");

    let made = app.run("component.from_bodies", json!({"bodies": [kept.clone()]})).unwrap();
    let component = made["components"][0]["component"].as_u64().unwrap();
    let other =
        app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| n != &kept).expect("root still has the second body");
    let ct = Target::Component { id: component };
    act(&mut app, &ct, "Isolate");
    assert!(app.session.visibility.hidden_bodies.contains(&other));
    assert!(context_menu::items(&app, &ct).iter().any(|i| i.label == "Exit Isolation"));
    act(&mut app, &ct, "Exit Isolation");
    assert!(app.session.visibility.hidden_bodies.is_empty());
}

#[test]
fn properties_measure_the_body() {
    let mut app = sample_app();
    let b = body(&app);
    let items = context_menu::items(&app, &Target::Body { name: b });
    context_menu::run_item(&mut app, &find(&items, "Properties"), pos2(0.0, 0.0));
    let (_, v) = app.menu.props.clone().unwrap();
    assert!(v["total"]["volume_mm3"].as_f64().unwrap() > 1000.0);
    assert!(v["total"]["mass_g"].as_f64().unwrap() > 0.0);
}

#[test]
fn component_properties_measure_one_assembly_placement() {
    let mut session = solidcraft_engine_app::session();
    let component = session.execute("component.create", &json!({"name": "Subassembly"})).unwrap()["component"].as_u64().unwrap();
    session.execute("component.create", &json!({"name": "Block"})).unwrap();
    session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    session.execute("occurrence.copy", &json!({"component": component, "translate": [100, 0, 0]})).unwrap();
    let mut app = SolveApp::new(session, Services::default());
    act(&mut app, &Target::Component { id: component }, "Properties");
    let (title, properties) = app.menu.props.as_ref().unwrap();
    assert_eq!(title, "Subassembly");
    assert_eq!(properties["body_count"], 1);
    assert!((properties["total"]["volume_mm3"].as_f64().unwrap() - 1000.0).abs() < 1e-6);
    assert!((properties["total"]["center_of_mass"][0].as_f64().unwrap() - 5.0).abs() < 1e-6);
    act(&mut app, &Target::Component { id: 0 }, "Properties");
    assert_eq!(app.menu.props.as_ref().unwrap().1["body_count"], 2);
}

#[test]
fn sketch_menu_hides_and_moves_to_another_plane() {
    let mut app = sample_app();
    let id = app.session.doc.features.iter().find(|f| f.name == "Holes").unwrap().id;
    let t = Target::Sketch { id };
    let items = context_menu::items(&app, &t);
    let vis = crate::browser::sketch_visible(&app, id);
    context_menu::run_item(&mut app, &find(&items, "Show/Hide"), pos2(0.0, 0.0));
    assert_eq!(crate::browser::sketch_visible(&app, id), !vis);
    context_menu::run_item(&mut app, &find(&items, "Show Dimension"), pos2(0.0, 0.0));
    assert_eq!(app.session.visibility.shown_dimensions, vec![id]);
    assert!(find(&context_menu::items(&app, &t), "Hide Dimension").enabled);
    context_menu::run_item(&mut app, &find(&items, "Edit Sketch"), pos2(0.0, 0.0));
    assert_eq!(app.session.active_sketch, Some(id));
    app.finish_sketch();
    context_menu::run_item(&mut app, &find(&items, "Redefine Sketch Plane"), pos2(0.0, 0.0));
    assert_eq!(app.tree.redefine, Some(id));
}

/// Replace Sketch (#11125): a sketch row's flyout lists the design's other sketches, one of which
/// gives this sketch its contents, then a design file to take one from; that file's sketches are
/// listed the same way.
#[test]
fn sketch_menu_replaces_a_sketch_with_another_sketchs_contents() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "Small"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    app.finish_sketch();
    app.run("sketch.create", json!({"plane": "XY", "name": "Round"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [0, 0], "diameter": 6})).unwrap();
    app.finish_sketch();
    let small = app.session.doc.find_feature("Small").unwrap().id;
    let t = Target::Sketch { id: small };
    let replace = find(&context_menu::items(&app, &t), "Replace Sketch");
    assert!(replace.enabled);
    let labels: Vec<&str> = replace.children.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Round", "", "From a Design File…"]);
    act(&mut app, &t, "Round");
    assert_eq!(app.session.doc.sketch(small).unwrap().curves.len(), 1, "the circle took the square's place");
    assert_eq!(app.session.doc.find_feature("Small").map(|f| f.id), Some(small));

    let dir = std::env::temp_dir().join(format!("solidcraft-menu-replace-sketch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Other.sc").to_string_lossy().to_string();
    let mut other = solidcraft_engine_app::session();
    other.execute("sketch.create", &json!({"plane": "XY", "name": "Lines"})).unwrap();
    other.execute("sketch.line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    other.execute("sketch.finish", &json!({})).unwrap();
    other.execute("sketch.create", &json!({"plane": "XY", "name": "Slot"})).unwrap();
    other.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [4, 2]})).unwrap();
    other.execute("sketch.finish", &json!({})).unwrap();
    other.execute("file.save_as", &json!({"path": path})).unwrap();
    let sketches: Vec<(u64, String)> = other.doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
    let file = Target::ReplaceSketchFile { sketch: small, path: path.clone(), sketches };
    assert!(context_menu::check_target(&app, &file).is_ok());
    act(&mut app, &file, "Slot");
    assert_eq!(app.session.doc.sketch(small).unwrap().curves.len(), 4, "the file's rectangle took the circle's place");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A script or the control channel may replace the sketch being edited: a constraint tool's
/// first pick named the old contents, so it is dropped, and the next click starts afresh rather
/// than constraining whichever new curve took that id.
#[test]
fn replacing_the_sketch_being_edited_drops_the_tools_picks() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "Round"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [0, 0], "diameter": 6})).unwrap();
    app.finish_sketch();
    app.run("sketch.create", json!({"plane": "XY", "name": "Small"})).unwrap();
    let square: Vec<String> = app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap()["curves"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c.as_str().map(str::to_string))
        .collect();
    let small = app.session.active_sketch.unwrap();
    let mut tool = crate::tools::Tool::for_command("sketch.constraint.parallel").unwrap();
    tool.picks.push(square[0].clone());
    app.tool = Some(tool);
    app.run("sketch.replace", json!({"sketch": small, "from": "Round"})).unwrap();
    let tool = app.tool.as_ref().expect("the tool stays");
    assert!(tool.picks.is_empty(), "{:?}", tool.picks);
    // Another sketch's replacement leaves the tool alone.
    app.tool.as_mut().unwrap().picks.push("x".into());
    let round = app.session.doc.find_feature("Round").unwrap().id;
    app.run("sketch.replace", json!({"sketch": round, "from": "Small"})).unwrap();
    assert_eq!(app.tool.as_ref().unwrap().picks, vec!["x".to_string()]);
}

#[test]
fn a_selected_arc_offers_an_arc_length_dimension() {
    // #6039: the arc length dimension existed as a command, but nothing in the UI led to it.
    let mut app = sample_app();
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]})).unwrap();
    app.run("sketch.circle.center", json!({"center": [40, 0], "radius": 5})).unwrap();
    let ids: Vec<String> = {
        let st = app.session.model.state();
        let ss = st.sketch(app.session.active_sketch.unwrap()).unwrap();
        ss.sketch.curves.iter().map(|c| c.id.clone()).collect()
    };
    let select = |app: &mut SolveApp, id: &str| app.run("select.set", json!({"items": [{"type": "sketch_curve", "id": id}]})).unwrap();
    select(&mut app, &ids[1]);
    assert!(!context_menu::items(&app, &Target::Viewport).iter().any(|i| i.label == "Arc Length Dimension"), "a circle has no arc length");
    select(&mut app, &ids[0]);
    let item = find(&context_menu::items(&app, &Target::Viewport), "Arc Length Dimension");
    assert!(item.enabled);
    // #31378: D is Sketch Dimension's key, which makes a radius, so the row shows no key
    assert!(item.shortcut.is_empty(), "{:?}", item.shortcut);
    assert!(!find(&context_menu::items(&app, &Target::Viewport), "Sketch Dimension").shortcut.is_empty());
    context_menu::run_item(&mut app, &item, pos2(0.0, 0.0));
    let st = app.session.model.state();
    let ss = st.sketch(app.session.active_sketch.unwrap()).unwrap();
    let len = ss.sketch.constraints.iter().find_map(|c| match c.kind {
        solidcraft_engine::sketch::ConstraintKind::ArcLength { value, .. } => Some(value),
        _ => None,
    });
    // A quarter of a circle of radius 10.
    assert!(len.is_some_and(|l| (l - 5.0 * std::f64::consts::PI).abs() < 1e-5), "{:?}", ss.sketch.constraints);
    assert!(ss.report.ok());
}

#[test]
fn sketch_entities_offer_the_constraints_that_fit() {
    let mut app = sample_app();
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [10, 1]]})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 5], [10, 7]]})).unwrap();
    let ids: Vec<String> = {
        let st = app.session.model.state();
        let ss = st.sketch(app.session.active_sketch.unwrap()).unwrap();
        ss.sketch.curves.iter().map(|c| c.id.clone()).collect()
    };
    app.run("select.set", json!({"items": ids.iter().map(|i| json!({"type": "sketch_curve", "id": i})).collect::<Vec<_>>()})).unwrap();
    let items = context_menu::items(&app, &Target::Viewport);
    let par = find(&items, "Parallel");
    assert!(find(&items, "Finish Sketch").enabled);
    context_menu::run_item(&mut app, &par, pos2(0.0, 0.0));
    let st = app.session.model.state();
    let ss = st.sketch(app.session.active_sketch.unwrap()).unwrap();
    assert!(ss.sketch.constraints.iter().any(|c| format!("{:?}", c.kind).contains("Parallel")), "{:?}", ss.sketch.constraints);
}

#[test]
fn sketch_dimension_menu_deletes_only_the_dimension_and_supports_undo() {
    for (driven, preselected) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let line = h.app.run("sketch.line", json!({"points":[[0,0],[30,0]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let horizontal = h.app.run("sketch.constrainer", json!({"entities":[line]})).unwrap()["constraint"].as_str().unwrap().to_owned();
        let dimension = h.app.run("sketch.dimension", json!({"entities":[line],"value":30})).unwrap();
        let id = dimension["created"]["dimensions"][0].as_str().unwrap();
        if driven {
            h.app.run("sketch.toggle_driven", json!({"constraint":id})).unwrap();
        }
        let saved = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        if preselected {
            h.step(&json!({"click":{"dimension":id}})).unwrap();
        }
        h.step(&json!({"click":{"dimension":id},"button":"right"})).unwrap();
        assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::SketchConstraint { id: id.to_owned() }]);
        let menu = h.call("ui.menu", json!({}));
        assert!(menu["result"]["items"].as_array().unwrap().iter().any(|i| i["id"] == "ui.delete" && i["enabled"] == true), "{menu}");
        assert_eq!(h.call("ui.menuPick", json!({"item":"ui.delete"}))["ok"], true);
        let after = h.app.run("sketch.inspect", json!({})).unwrap();
        assert_eq!(after["curves"].as_array().unwrap().len(), 1);
        assert_eq!(after["curves"][0]["id"], line);
        assert_eq!(after["constraints"].as_array().unwrap().len(), 1);
        assert_eq!(after["constraints"][0]["id"], horizontal);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), saved);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.run("sketch.inspect", json!({})).unwrap(), after);
    }
}

#[test]
fn sketch_constraint_menu_keeps_the_selection_and_respects_pick_filters() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let line =
        h.app.run("sketch.line", json!({"points":[[0,0],[30,0]],"connect":false,"infer":false})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    let horizontal = h.app.run("sketch.constrainer", json!({"entities":[line]})).unwrap()["constraint"].as_str().unwrap().to_owned();
    let dimension = h.app.run("sketch.dimension", json!({"entities":[line],"value":30})).unwrap();
    let id = dimension["created"]["dimensions"][0].as_str().unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));

    // An empty selection, including a dimension whose picking is disabled, has no Delete.
    assert!(!context_menu::items(&h.app, &Target::Viewport).iter().any(|i| i.id == "ui.delete"));
    h.app.ui.pick_off.push("dimensions".into());
    h.step(&json!({"click":{"dimension":id},"button":"right"})).unwrap();
    assert!(h.app.session.selection.is_empty());
    assert!(!context_menu::items(&h.app, &Target::Viewport).iter().any(|i| i.id == "ui.delete"));
    h.call("ui.menu", json!({"close":true}));
    h.app.ui.pick_off.clear();

    // A non-dimensional constraint can be deleted too. Right-clicking a dimension already
    // in a multi-selection retains all the selected constraints for the same Delete action.
    for ids in [vec![horizontal.clone()], vec![horizontal.clone(), id.to_owned()]] {
        let selection: Vec<_> = ids.iter().map(|id| solidcraft_engine::Sel::SketchConstraint { id: id.clone() }).collect();
        h.app.session.selection = selection.clone();
        if ids.len() > 1 {
            h.step(&json!({"click":{"dimension":id},"button":"right"})).unwrap();
            assert_eq!(h.app.session.selection, selection);
        }
        let item = find(&context_menu::items(&h.app, &Target::Viewport), "Delete");
        assert!(item.enabled);
        context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
        let after = h.app.run("sketch.inspect", json!({})).unwrap();
        assert_eq!(after["curves"].as_array().unwrap().len(), 1);
        assert_eq!(after["constraints"].as_array().unwrap().len(), 2 - ids.len());
        h.app.run("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn component_menu_activates_grounds_and_pastes() {
    let mut app = sample_app();
    let b = body(&app);
    app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
    let c = app.session.doc.components[0].id;
    let t = Target::Component { id: c };
    act(&mut app, &t, "Activate");
    assert_eq!(app.session.active_component, c);
    let rows = context_menu::items(&app, &t);
    let ids: Vec<_> = rows.iter().map(|i| i.id.as_str()).collect();
    let movement = ids.iter().position(|id| *id == "ui.moveOccurrence").expect("Move/Copy stays on the menu");
    assert_eq!(ids.get(movement + 1), Some(&"ui.group.placement"), "Placement follows Move/Copy");
    assert!(find(&rows, "Placement").children.iter().any(|i| i.id == "occurrence.ground"), "Ground sits in the Placement flyout");
    let own: Vec<_> = find(&rows, "Component").children.iter().map(|i| i.id.clone()).collect();
    for id in ["ui.rename", "ui.appearance", "ui.material", "component.cycle_color", "component.create", "ui.properties", "ui.partProperties"] {
        assert!(own.iter().any(|o| o == id) && !ids.contains(&id), "{id} sits in the Component flyout only");
    }
    assert!(find(&rows, "Organize").children.iter().any(|i| i.id == "ui.newGroup"), "New Group sits with the browser tree's entries");
    assert!(ids.contains(&"ui.pasteNew"), "Paste New stays with the clipboard");
    // The design's first part comes in grounded (#2804); the menu frees it and grounds it again.
    assert!(app.session.doc.occurrence_of(c).unwrap().grounded);
    act(&mut app, &t, "Unground");
    assert!(!app.session.doc.occurrence_of(c).unwrap().grounded);
    assert!(find(&context_menu::items(&app, &t), "Move/Copy").enabled, "free");
    act(&mut app, &t, "Ground");
    assert!(app.session.doc.occurrence_of(c).unwrap().grounded);
    assert!(!find(&context_menu::items(&app, &t), "Move/Copy").enabled, "grounded");
    // Paste New pastes an independent copy of the copied component into another one (here the
    // design): it is off until a component is copied, and never into itself.
    let placement = Target::Occurrence { path: app.session.doc.first_path(c) };
    app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: app.session.doc.first_path(c) }];
    act(&mut app, &placement, "Copy");
    assert_eq!(app.copied_placements.len(), 1, "{:?}", app.status);
    let design = Target::Component { id: 0 };
    assert!(find(&context_menu::entries(&app, &design), "Paste New").enabled);
    act(&mut app, &design, "Paste New");
    assert_eq!(app.session.doc.components.len(), 2);
}

/// The Browser's Hide action takes every selected component or placement rather than only
/// the row under the pointer. Each action uses one visibility command (#18716).
#[test]
fn browser_hide_applies_to_selected_components_and_occurrences() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("Base", 0), ("Lid", 25)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    for name in ["Base", "Lid"] {
        app.run("component.from_bodies", json!({"bodies":[name]})).unwrap();
    }
    let ids: Vec<u64> = app.session.doc.components.iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), 2);
    let (a, b) = (ids[0], ids[1]);
    app.tree.picked_components = ids;
    let bodies = crate::browser::selected_component_bodies(&app, a);
    assert_eq!(bodies.len(), 2);

    let menu = Target::Component { id: a };
    let hide = find(&context_menu::items(&app, &menu), "Show/Hide");
    let listed: Vec<String> = serde_json::from_value(hide.params.as_ref().unwrap()["bodies"].clone()).unwrap();
    assert_eq!(listed.len(), 2, "the menu acts on both components");
    let before = app.session.undo.len();
    context_menu::run_item(&mut app, &hide, pos2(0.0, 0.0));
    assert!(bodies.iter().all(|body| app.session.visibility.hidden_bodies.contains(body)), "{:?}", app.session.visibility.hidden_bodies);
    assert_eq!(app.session.undo.len(), before + 1, "the batch is one undo step");

    // The same selection rule applies to instances, whose paths distinguish copies.
    let paths: Vec<Vec<u64>> = [a, b].into_iter().map(|id| app.session.doc.first_path(id)).collect();
    app.run("select.set", json!({"items":paths.iter().map(|path| json!({"type":"occurrence","path":path})).collect::<Vec<_>>()})).unwrap();
    assert_eq!(crate::browser::selected_occurrence_paths(&app, &paths[0]), paths);
    let row = Target::Occurrence { path: paths[0].clone() };
    let hide = find(&context_menu::items(&app, &row), "Show/Hide");
    assert_eq!(hide.params.as_ref().unwrap()["paths"], json!(paths));
    context_menu::run_item(&mut app, &hide, pos2(0.0, 0.0));
    assert!(paths.iter().all(|path| app.session.occurrence_hidden(path)));

    // An empty component can still open the Show/Hide action when a populated component
    // is selected with it. The batch target set, not the clicked row, enables it.
    let empty = app.run("component.create", json!({"name":"Empty"})).unwrap()["component"].as_u64().unwrap();
    app.tree.picked_components = vec![empty, a];
    let empty_menu = Target::Component { id: empty };
    let item = find(&context_menu::items(&app, &empty_menu), "Show/Hide");
    assert!(item.enabled, "a selected populated component provides a visibility target");
    assert_eq!(item.params.as_ref().unwrap()["bodies"], json!(["Base"]));

    // Clicking a row outside the selection does not change the selected rows.
    assert_eq!(crate::browser::selected_occurrence_paths(&app, &[u64::MAX]), vec![vec![u64::MAX]]);
}

/// #30679: A component's Show/Hide reaches every instance of it, the way its Delete does; only
/// a placement's own row keeps the per-instance eye.
#[test]
fn component_hide_reaches_every_instance() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new_body","body_name":"Box"})).unwrap();
    app.run("component.from_bodies", json!({"bodies":["Box"]})).unwrap();
    let crate_id = app.session.doc.components.iter().map(|c| c.id).max().unwrap();
    let crate_name = app.session.doc.components.iter().find(|c| c.id == crate_id).unwrap().name.clone();
    for x in [30, 60] {
        app.run("occurrence.copy", json!({"component":crate_name,"translate":[x,0,0]})).unwrap();
    }
    let paths: Vec<Vec<u64>> = app.session.doc.occurrences.iter().filter(|o| o.component == crate_id).map(|o| vec![o.id]).collect();
    assert_eq!(paths.len(), 3, "the component sits in three placements");

    // The component menu's Show/Hide hides all three, not just the first placement.
    let menu = Target::Component { id: crate_id };
    let hide = find(&context_menu::items(&app, &menu), "Show/Hide");
    context_menu::run_item(&mut app, &hide, pos2(0.0, 0.0));
    for path in &paths {
        let bodies = app.session.occurrence_bodies(path, false).unwrap();
        assert!(!bodies.is_empty(), "the placement {:?} holds bodies", path);
        assert!(bodies.iter().all(|b| !app.session.body_visible(b)), "the instance at {:?} stays visible: {bodies:?}", path);
    }

    // And the same menu's Show brings all three back.
    let show = find(&context_menu::items(&app, &menu), "Show/Hide");
    context_menu::run_item(&mut app, &show, pos2(0.0, 0.0));
    for path in &paths {
        let bodies = app.session.occurrence_bodies(path, false).unwrap();
        assert!(bodies.iter().all(|b| app.session.body_visible(b)), "the instance at {:?} stays hidden: {bodies:?}", path);
    }
}

/// Export and Save As Mesh on a selected placement row take the bodies of every selected
/// placement, as a selected body row does; a row outside the selection takes its own.
#[test]
fn placement_export_and_mesh_take_every_selected_placement() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("Base", 0), ("Lid", 25), ("Pin", 50)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    for name in ["Base", "Lid", "Pin"] {
        app.run("component.from_bodies", json!({"bodies":[name]})).unwrap();
    }
    let paths: Vec<Vec<u64>> = app.session.doc.components.iter().map(|c| app.session.doc.first_path(c.id)).collect();
    app.run("select.set", json!({"items": paths[..2].iter().map(|path| json!({"type":"occurrence","path":path})).collect::<Vec<_>>()})).unwrap();
    let mut seen = Vec::new();
    for row in [0, 2] {
        let menu = context_menu::entries(&app, &Target::Occurrence { path: paths[row].clone() });
        for id in ["ui.export", "ui.saveMesh", "ui.sendToSlicer"] {
            let item = menu.iter().flat_map(|i| std::iter::once(i).chain(&i.children)).find(|i| i.id == id).unwrap();
            seen.push(item.params.as_ref().unwrap()["bodies"].clone());
        }
    }
    let (both, own) = (json!(["Base", "Lid"]), json!(["Pin"]));
    assert_eq!(seen, [both.clone(), both.clone(), both, own.clone(), own.clone(), own]);
}

/// Physical Material, Export, Save As Mesh and Send to Slicer on a component row among several
/// picked components take the bodies of every picked component, as Show/Hide does; a row outside
/// the selection takes its own, and Export names the file after the component only then.
#[test]
fn component_material_and_export_take_every_picked_component() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("Base", 0), ("Lid", 25), ("Pin", 50)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    for name in ["Base", "Lid", "Pin"] {
        app.run("component.from_bodies", json!({"bodies":[name]})).unwrap();
    }
    let ids: Vec<u64> = app.session.doc.components.iter().map(|c| c.id).collect();
    app.tree.picked_components = ids[..2].to_vec();
    let mut seen = Vec::new();
    for row in [0, 2] {
        let menu = context_menu::entries(&app, &Target::Component { id: ids[row] });
        for id in ["ui.material", "ui.export", "ui.saveMesh", "ui.sendToSlicer"] {
            let item = menu.iter().flat_map(|i| std::iter::once(i).chain(&i.children)).find(|i| i.id == id).unwrap();
            seen.push(item.params.clone().unwrap());
        }
    }
    let (both, own) = (json!({"bodies": ["Base", "Lid"]}), json!({"bodies": ["Pin"]}));
    let own_export = json!({"bodies": ["Pin"], "component": ids[2]});
    assert_eq!(seen, [both.clone(), both.clone(), both.clone(), both, own.clone(), own_export, own.clone(), own]);

    // Base placed a second time: the picked rows take the bodies of that placement too, as
    // Show/Hide does, so none is left out of the exported file.
    let base = app.session.doc.components.iter().find(|c| c.id == ids[0]).unwrap().name.clone();
    app.run("occurrence.copy", json!({"component": base, "translate": [0, 30, 0]})).unwrap();
    app.tree.picked_components = ids[..2].to_vec();
    let shown = crate::browser::selected_component_bodies(&app, ids[0]);
    assert!(shown.len() > 2, "{shown:?}");
    let menu = context_menu::entries(&app, &Target::Component { id: ids[0] });
    for id in ["ui.material", "ui.export", "ui.saveMesh", "ui.sendToSlicer"] {
        let item = menu.iter().flat_map(|i| std::iter::once(i).chain(&i.children)).find(|i| i.id == id).unwrap();
        assert_eq!(item.params.as_ref().unwrap()["bodies"], json!(shown), "{id}");
    }
}

/// #27732: New Group on a component's menu makes a group for that component's bodies; no group
/// holds components. So the menu of a row in a selection of several components or placements
/// leaves New Group out, where it read as a way to group the selection and added an empty group
/// to one component instead. One selected row, a row outside the selection and the design keep it.
#[test]
fn new_group_is_left_off_the_menu_of_several_selected_components() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("Base", 0), ("Lid", 25), ("Pin", 50)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    for name in ["Base", "Lid", "Pin"] {
        app.run("component.from_bodies", json!({"bodies":[name]})).unwrap();
    }
    let ids: Vec<u64> = app.session.doc.components.iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), 3);
    let offered =
        |app: &SolveApp, target: &Target| find(&context_menu::items(app, target), "Organize").children.iter().any(|i| i.id == "ui.newGroup");
    let component = |id: u64| Target::Component { id };

    app.tree.picked_components = vec![ids[0]];
    assert!(offered(&app, &component(ids[0])), "one selected component keeps New Group");
    app.tree.picked_components = vec![ids[0], ids[1]];
    assert!(!offered(&app, &component(ids[0])) && !offered(&app, &component(ids[1])), "no New Group for several selected components");
    assert!(offered(&app, &component(ids[2])), "a component outside the selection keeps New Group");
    assert!(offered(&app, &component(0)), "the design keeps New Group");
    app.tree.picked_components.clear();

    // The same for placements, which the selection holds by path.
    let paths: Vec<Vec<u64>> = ids.iter().map(|id| app.session.doc.first_path(*id)).collect();
    let placement = |i: usize| Target::Occurrence { path: paths[i].clone() };
    let select = |app: &mut SolveApp, picked: &[usize]| {
        let items: Vec<_> = picked.iter().map(|i| json!({"type":"occurrence","path":paths[*i]})).collect();
        app.run("select.set", json!({ "items": items })).unwrap();
    };
    select(&mut app, &[0]);
    assert!(offered(&app, &placement(0)), "one selected placement keeps New Group");
    select(&mut app, &[0, 1]);
    assert!(!offered(&app, &placement(0)) && !offered(&app, &placement(1)), "no New Group for several selected placements");
    assert!(offered(&app, &placement(2)), "a placement outside the selection keeps New Group");
    assert!(app.session.doc.browser_groups.is_empty(), "reading the menus adds no group");
}

#[test]
fn move_shortcut_uses_the_selected_nested_instance_and_pending_position() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let parent = app.run("component.create", json!({"name":"Assembly"})).unwrap()["occurrence"].as_u64().unwrap();
    let child = app.run("component.create", json!({"name":"Carriage"})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length":30,"width":20,"height":10})).unwrap();
    let copy = app.run("occurrence.copy", json!({"occurrence":parent,"translate":[100,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let path = vec![copy, child];
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.run("occurrence.move", json!({"occurrence":child,"path":path,"translate":[5,0,0],"capture":false})).unwrap();
    app.run("select.set", json!({"items":[{"type":"occurrence","path":path}]})).unwrap();
    crate::keymap::bind(&mut app, "solid.move", "Shift+M", false).unwrap();
    crate::keymap::press(&mut app, "M", false);
    assert!(app.dialog.is_none(), "the old shortcut was cleared");
    app.ui.tab = "INSPECT".into();
    crate::keymap::press(&mut app, "Shift+M", false);
    assert_eq!(app.ui.tab, "MODEL", "starting component Move still selects the command's workspace tab");
    let moving = crate::dialogs_move::moving(&app).expect("Move/Copy opens on the component from its rebound shortcut");
    assert_eq!(moving, path, "use the selected copy's path, not the component's first placement");
    assert!(app.tree.capture_prompt.is_none(), "continuing a component move does not ask to capture it first");
    assert!(app.session.pending_moves.contains_key(&child), "its pending move stays until OK");
}

#[test]
fn move_shortcut_respects_grounding_and_keeps_body_selection_as_a_body_move() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let occurrence = app.run("component.create", json!({"name":"Carriage"})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length":30,"width":20,"height":10})).unwrap();
    app.run("occurrence.ground", json!({"occurrence":occurrence,"grounded":true})).unwrap();
    app.run("select.set", json!({"items":[{"type":"occurrence","path":[occurrence]}]})).unwrap();
    crate::keymap::press(&mut app, "M", false);
    assert!(app.dialog.is_none(), "do not fall back to moving the grounded component's bodies");

    app.run("occurrence.ground", json!({"occurrence":occurrence,"grounded":false})).unwrap();
    app.run("select.set", json!({"items":[{"type":"body","name":"Body1"}]})).unwrap();
    crate::keymap::press(&mut app, "M", false);
    assert!(crate::dialogs_move::moving(&app).is_none(), "a body selection still edits geometry");
    let dialog = app.dialog.as_ref().expect("body Move opens");
    assert!(matches!(dialog.kind, crate::dialogs::Kind::Move { .. }));
    assert_eq!(dialog.inputs[0].items, vec![solidcraft_engine::Sel::Body { name: "Body1".into() }]);
}

#[test]
fn component_and_occurrence_menus_cycle_shared_identification_color() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let id = app.run("component.create", json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    let original = app.session.doc.component_identification_color(id);
    assert!(app.session.colored_components.is_none());
    act(&mut app, &Target::Component { id }, "Cycle Component Color");
    let next = app.session.doc.component_identification_color(id);
    assert_ne!(original, next);
    assert!(app.session.colored_components.is_some());
    assert!(app.dialog.is_none());
    let occurrence = app.session.doc.occurrence_of(id).unwrap().id;
    act(&mut app, &Target::Occurrence { path: vec![occurrence] }, "Cycle Component Color");
    assert_ne!(app.session.doc.component_identification_color(id), next);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.component_identification_color(id), next);
}

#[test]
fn pick_runs_an_item_of_the_open_menu() {
    let mut app = sample_app();
    app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    assert!(context_menu::pick(&mut app, "Fit").is_err(), "no menu open");
    context_menu::open_for(&mut app, pos2(500.0, 400.0), Target::Viewport);
    assert!(context_menu::pick(&mut app, "Nope").is_err());
    app.session.undo.clear();
    assert!(context_menu::pick(&mut app, "Undo").is_err(), "disabled");
    assert!(context_menu::pick(&mut app, "ui.origin").is_ok());
    assert!(app.viewport.context_menu.is_none(), "a pick closes the menu");
    assert!(!app.origin_shown());
}

#[test]
fn folder_and_group_menus_make_rename_and_drop_groups() {
    let mut app = sample_app();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0]})).unwrap();
    let names: Vec<String> = app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let items: Vec<_> = names.iter().map(|n| json!({"type": "body", "name": n})).collect();
    app.run("select.set", json!({ "items": items })).unwrap();
    let folder = Target::Folder { component: 0, folder: "bodies".into(), scope: "c0".into() };
    act(&mut app, &folder, "Group Selected");
    let g = app.session.doc.browser_groups[0].clone();
    assert_eq!(g.items.len(), 2);
    // A body's menu offers grouping too while several are selected.
    assert!(context_menu::items(&app, &Target::Body { name: names[0].clone() }).iter().any(|i| i.label == "Group Selected"));
    let t = Target::Group { id: g.id, scope: "c0".into() };
    act(&mut app, &t, "Rename");
    context_menu::finish_rename(&mut app, Some("Parts"), true).unwrap();
    assert_eq!(app.session.doc.browser_groups[0].name, "Parts");
    // Show/Hide hides the group itself: its bodies keep their own state but aren't drawn.
    act(&mut app, &t, "Show/Hide");
    assert!(app.session.visibility.hidden_bodies.is_empty());
    assert!(app.session.folder_hidden(&format!("c0/g{}", g.id)));
    assert!(g.item_keys().all(|b| !app.session.body_visible(b)));
    act(&mut app, &t, "Show/Hide");
    assert!(g.item_keys().all(|b| app.session.body_visible(b)));
    act(&mut app, &t, "Ungroup");
    assert!(app.session.doc.browser_groups.is_empty());
    act(&mut app, &folder, "New Group");
    assert_eq!(app.session.doc.browser_groups[0].items.len(), 0);
}

#[test]
fn browser_folds_are_kept_in_the_preferences() {
    let mut app = sample_app();
    app.tree.collapsed.insert("c0/sketches".into());
    app.tree.expanded.insert("origin".into());
    let prefs = app.prefs();
    let mut other = sample_app();
    other.load_prefs(&prefs);
    assert!(other.tree.collapsed.contains("c0/sketches") && other.tree.expanded.contains("origin"));
}

#[test]
fn expand_and_collapse_all_open_the_browser_tree_from_the_design_menu() {
    let mut app = sample_app();
    let n = app.session.undo.len();
    let root = Target::Component { id: 0 };
    assert!(context_menu::entries(&app, &root).iter().any(|i| i.label == "Expand All" && i.id == "browser.expand_all"));
    assert!(context_menu::entries(&app, &root).iter().any(|i| i.label == "Expand All Visible" && i.id == "browser.expand_visible"));
    act(&mut app, &root, "Collapse All");
    assert!(app.tree.collapsed.contains("c0/bodies"), "{:?}", app.tree.collapsed);
    assert!(!app.tree.collapsed.contains("c0"), "the design row stays open: {:?}", app.tree.collapsed);
    assert_eq!(app.session.undo.len(), n);
    act(&mut app, &root, "Expand All");
    assert!(!app.tree.collapsed.contains("c0/bodies"), "{:?}", app.tree.collapsed);
    assert!(app.tree.expanded.contains("origin") && app.tree.expanded.contains("c0/features"), "{:?}", app.tree.expanded);
    assert_eq!(app.session.undo.len(), n);

    act(&mut app, &root, "Expand All Visible");
    assert!(!app.tree.collapsed.contains("c0/bodies"), "{:?}", app.tree.collapsed);
    assert!(app.tree.collapsed.contains("docsettings") && app.tree.collapsed.contains("namedviews") && app.tree.collapsed.contains("c0/features"));
    assert_eq!(app.session.undo.len(), n);

    let created = app.run("component.create", json!({"name": "Part"})).unwrap();
    let occ = created["occurrence"].as_u64().unwrap();
    let child = app.run("component.create", json!({"name": "Inner", "parent_path": [occ]})).unwrap()["occurrence"].as_u64().unwrap();
    let path = vec![occ];
    act(&mut app, &Target::Occurrence { path: path.clone() }, "Collapse Below");
    assert!(app.tree.collapsed.contains(&format!("o:{occ}/{child}")), "its children fold: {:?}", app.tree.collapsed);
    assert!(!app.tree.collapsed.contains(&format!("o:{occ}")), "the clicked row stays open: {:?}", app.tree.collapsed);
    assert!(!app.tree.collapsed.contains("c0/bodies"), "a placement's collapse leaves the rest of the tree: {:?}", app.tree.collapsed);
    act(&mut app, &Target::Occurrence { path: path.clone() }, "Expand Below");
    assert!(!app.tree.collapsed.contains(&format!("o:{occ}/{child}")), "{:?}", app.tree.collapsed);

    app.run("browser.visibility", json!({"paths": [[occ, child]], "visible": false})).unwrap();
    act(&mut app, &Target::Occurrence { path: path.clone() }, "Expand Visible Below");
    assert!(!app.tree.collapsed.contains(&format!("o:{occ}")), "{:?}", app.tree.collapsed);
    assert!(app.tree.collapsed.contains(&format!("o:{occ}/{child}")), "hidden child placement collapses: {:?}", app.tree.collapsed);

    // #11866: Collapse All on a nested placement rolls up the whole tree, every placement at every
    // level, as it does from the design row; the design row stays open.
    act(&mut app, &root, "Expand All");
    act(&mut app, &Target::Occurrence { path: vec![occ, child] }, "Collapse All");
    for key in ["c0/bodies".to_string(), format!("o:{occ}"), format!("o:{occ}/{child}")] {
        assert!(app.tree.collapsed.contains(&key), "{key} folds: {:?}", app.tree.collapsed);
    }
    assert!(!app.tree.collapsed.contains("c0"), "the design row stays open: {:?}", app.tree.collapsed);
    assert!(!app.tree.expanded.contains("origin"), "{:?}", app.tree.expanded);
}

#[test]
fn hide_all_sketches_from_the_design_menu_is_one_undo_step() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let sketch = |app: &mut SolveApp, name, x| {
        let id = app.run("sketch.create", json!({"plane": "XY", "name": name})).unwrap()["sketch"].as_u64().unwrap();
        app.run("sketch.circle.center", json!({"center": [x, 0], "radius": 5})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        id
    };
    let root_sketch = sketch(&mut app, "RootSketch", 0);
    let component = app.run("component.create", json!({"name": "Part"})).unwrap()["component"].as_u64().unwrap();
    let nested_sketch = sketch(&mut app, "PartSketch", 20);
    app.run("component.activate", json!({"component": 0})).unwrap();
    assert_eq!(app.session.doc.feature(root_sketch).unwrap().component, 0);
    assert_eq!(app.session.doc.feature(nested_sketch).unwrap().component, component);

    let shown = |app: &SolveApp| [root_sketch, nested_sketch].map(|id| solidcraft_engine::view::sketch_shown(&app.session, id));
    assert_eq!(shown(&app), [true, true]);
    let undo = app.session.undo.len();
    act(&mut app, &Target::Component { id: 0 }, "Hide All Sketches");
    assert_eq!(shown(&app), [false, false]);
    assert_eq!(app.session.undo.len(), undo + 1);

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shown(&app), [true, true]);

    // #31115: with everything showing the menu keeps Show All Sketches away, as it does Show All
    // Bodies; once hidden, the way back comes from the same menu at the same scope in one undo step.
    let entries = context_menu::entries(&app, &Target::Component { id: 0 });
    assert!(!entries.iter().any(|i| i.label == "Show All Sketches"));
    act(&mut app, &Target::Component { id: 0 }, "Hide All Sketches");
    let entries = context_menu::entries(&app, &Target::Component { id: 0 });
    assert!(entries.iter().any(|i| i.label == "Show All Sketches"));
    let undo = app.session.undo.len();
    act(&mut app, &Target::Component { id: 0 }, "Show All Sketches");
    assert_eq!(shown(&app), [true, true]);
    assert_eq!(app.session.undo.len(), undo + 1);
}

/// #31115 review: an Extrude hides the sketch it consumes (#9954) without touching the hidden
/// lists, yet Show All Sketches brings it back — the design menu offers the way back whenever a
/// sketch's eye is off, as the Sketches folder's own eye already reads it (#29117).
#[test]
fn show_all_sketches_returns_the_sketch_an_extrude_consumed() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.features.last().unwrap().id;
    app.run("solid.extrude", json!({"sketch": sketch, "distance": 5})).unwrap();
    assert!(!solidcraft_engine::view::sketch_shown(&app.session, sketch), "the consumed sketch is hidden");
    let root = Target::Component { id: 0 };
    assert!(context_menu::entries(&app, &root).iter().any(|i| i.label == "Show All Sketches"));
    act(&mut app, &root, "Show All Sketches");
    assert!(solidcraft_engine::view::sketch_shown(&app.session, sketch), "Show All Sketches brings it back");
}

/// #31623 review: the history rolled back before the sketch leaves the model without it, and the
/// command restores only what the model holds — so the menu keeps Show All Sketches away instead of
/// offering an entry that succeeds without changing anything. Rolled forward again, the consumed
/// sketch is targetable and the way back comes.
#[test]
fn show_all_sketches_skips_a_sketch_the_history_rolled_back_before() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.features.last().unwrap().id;
    app.run("solid.extrude", json!({"sketch": sketch, "distance": 5})).unwrap();
    let root = Target::Component { id: 0 };
    app.run("timeline.roll_to", json!({"position": 0})).unwrap();
    assert!(app.session.model.state().sketches.is_empty(), "the rolled-back model holds no sketches");
    assert!(!context_menu::entries(&app, &root).iter().any(|i| i.label == "Show All Sketches"));
    app.run("timeline.roll_to", json!({"position": "end"})).unwrap();
    assert!(context_menu::entries(&app, &root).iter().any(|i| i.label == "Show All Sketches"));
    act(&mut app, &root, "Show All Sketches");
    assert!(solidcraft_engine::view::sketch_shown(&app.session, sketch), "Show All Sketches brings it back");
}

#[test]
fn delete_key_handles_every_kind_and_asks_about_dependents() {
    use solidcraft_engine::Sel;
    let mut app = sample_app();
    app.run("construct.plane.offset", json!({"base": "XY", "offset": 10})).unwrap();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0]})).unwrap();
    let n = app.session.doc.features.len();
    // A body and a construction plane together: one undo step, no question.
    let b = app.session.model.state().bodies.last().unwrap().name.clone();
    app.run("select.set", json!({"items": [{"type": "body", "name": b}, {"type": "plane", "name": "Plane1"}]})).unwrap();
    crate::delete::delete_selection(&mut app);
    assert!(app.menu.confirm.is_none());
    assert!(app.session.model.state().body(&b).is_none());
    assert!(app.session.doc.find_feature("Plane1").is_none());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), n);
    // A sketch with features built on it: the confirmation lists them first.
    let sk = app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
    app.run("select.set", json!({"items": [Sel::Feature { id: sk }]})).unwrap();
    crate::delete::delete_selection(&mut app);
    let pending = app.menu.confirm.clone().expect("asks first");
    assert!(pending.report["deleted"].as_array().unwrap().len() > 1);
    assert!(crate::delete::confirm(&mut app, false));
    assert_eq!(app.session.doc.features.len(), n, "cancel keeps everything");
    crate::delete::delete_selection(&mut app);
    crate::delete::confirm(&mut app, true);
    assert!(app.session.doc.features.len() < n);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.features.len(), n);
    // A face its neighbours can't close (a side of the plate): refused, nothing changes.
    let body = &app.session.model.state().bodies[0];
    let face = body.body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.x < -0.99)).unwrap();
    let b0 = body.name.clone();
    app.run("select.set", json!({"items": [{"type": "face", "body": b0, "index": face.index, "point": face.centroid}]})).unwrap();
    crate::delete::delete_selection(&mut app);
    assert!(app.status.as_ref().is_some_and(|s| s.0.contains("Delete Face")), "{:?}", app.status);
    assert_eq!(app.session.doc.features.len(), n);
}

/// #9079: Modify ▸ Delete with nothing selected says what to pick, not the command's parameter
/// error, and changes nothing; with something selected it deletes it, as the Delete key does.
/// With a body to pick it opens Delete in its Bodies mode instead, Faces beside it (#22513).
#[test]
fn modify_delete_with_nothing_selected_asks_for_a_pick() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("construct.plane.offset", json!({"base": "XY", "offset": 10})).unwrap();
    app.run("select.clear", json!({})).unwrap();
    let n = app.session.doc.features.len();
    app.start("timeline.delete");
    assert!(app.dialog.is_none(), "no body to pick");
    let (message, _, error) = app.status.clone().expect("a hint");
    assert!(!error && message == app.tr_by_id("ui.delete_select_first"), "{message:?} error: {error}");
    assert!(!message.contains('`'), "no parameter names: {message}");
    assert_eq!(app.session.doc.features.len(), n, "nothing deleted");
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"})).unwrap();
    app.run("select.clear", json!({})).unwrap();
    let n = app.session.doc.features.len();
    app.start("timeline.delete");
    assert!(matches!(app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Remove)), "Delete opens in its Bodies mode");
    assert_eq!(app.session.doc.features.len(), n, "nothing deleted");
    app.dialog = None;
    app.run("select.set", json!({"items": [{"type": "plane", "name": "Plane1"}]})).unwrap();
    app.start("timeline.delete");
    assert!(app.session.doc.find_feature("Plane1").is_none(), "the selection goes");
    assert_eq!(app.session.doc.features.len(), n - 1);
}

#[test]
fn browser_feature_menu_deletes_its_target_and_supports_undo() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("Keep", 0), ("Delete", 30)] {
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
    }
    let keep = app.session.doc.features[0].id;
    let target = app.session.doc.features[1].id;
    // A Browser context menu acts on its row, even when another feature is selected.
    app.session.selection = vec![solidcraft_engine::Sel::Feature { id: keep }];
    let saved = app.session.doc.to_json();
    let undo = app.session.undo.len();
    act(&mut app, &Target::Feature { id: target }, "Delete");
    assert!(app.menu.confirm.is_none());
    assert!(app.session.doc.feature(keep).is_some());
    assert!(app.session.doc.feature(target).is_none());
    assert_eq!(app.session.undo.len(), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.to_json(), saved);
    app.run("edit.redo", json!({})).unwrap();
    assert!(app.session.doc.feature(keep).is_some());
    assert!(app.session.doc.feature(target).is_none());
    assert!(!find(&context_menu::items(&app, &Target::Feature { id: target }), "Delete").enabled);
    assert!(!find(&context_menu::items(&app, &Target::Feature { id: target }), "Rename").enabled);
}

#[test]
fn browser_feature_menu_renames_its_target_and_supports_undo() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for x in [0, 30] {
        app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0]})).unwrap();
    }
    let keep = app.session.doc.features[0].id;
    let target = app.session.doc.features[1].id;
    let keep_name = app.session.doc.feature(keep).unwrap().name.clone();
    let target_name = app.session.doc.feature(target).unwrap().name.clone();
    app.session.selection = vec![solidcraft_engine::Sel::Feature { id: keep }];
    let saved = app.session.doc.to_json();
    let undo = app.session.undo.len();
    act(&mut app, &Target::Feature { id: target }, "Rename");
    assert_eq!(app.menu.rename.as_ref().unwrap().text, target_name);
    context_menu::finish_rename(&mut app, Some("Cancelled"), false).unwrap();
    assert_eq!(app.session.doc.to_json(), saved);
    assert_eq!(app.session.undo.len(), undo);
    act(&mut app, &Target::Feature { id: target }, "Rename");
    context_menu::finish_rename(&mut app, Some("Renamed feature"), true).unwrap();
    assert!(app.menu.rename.is_none());
    assert_eq!(app.session.doc.feature(target).unwrap().name, "Renamed feature");
    assert_eq!(app.session.doc.feature(keep).unwrap().name, keep_name);
    assert_eq!(app.session.undo.len(), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.to_json(), saved);
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(app.session.doc.feature(target).unwrap().name, "Renamed feature");
}

/// A refused name keeps the Rename box open with the reason on the status line, as the
/// browser's inline editor does (#10654); `ui.rename` answers with the refusal.
#[test]
fn a_refused_rename_keeps_the_rename_box_open_and_says_why() {
    let mut h = crate::scenario::Harness::new();
    for name in ["Base", "Lid"] {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "name": name})).unwrap();
    }
    let lid = h.app.session.doc.find_feature("Lid").unwrap().id;
    context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Feature(lid), pos2(300.0, 200.0));
    h.frames(2);
    h.step(&json!({"text": "Base"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some() && crate::scenario::rect_of("rename:name").is_some(), "the box stays open after a refused rename");
    let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
    assert!(error && text.contains("another feature is called"), "{text}");
    assert_eq!(h.app.session.doc.feature(lid).unwrap().name, "Lid");
    // The typed name can be corrected at once, without clicking the box first.
    h.step(&json!({"text": "Top"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_none());
    assert_eq!(h.app.session.doc.feature(lid).unwrap().name, "Top");
}

/// `ui.rename` answers a refused name with the reason and leaves the rename in progress.
#[test]
fn ui_rename_answers_a_refused_name_with_the_reason() {
    let mut h = crate::scenario::Harness::new();
    for name in ["Base", "Lid"] {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "name": name})).unwrap();
    }
    let lid = h.app.session.doc.find_feature("Lid").unwrap().id;
    context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Feature(lid), pos2(300.0, 200.0));
    let reply = h.call("ui.rename", json!({"text": "Base"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].as_str().is_some_and(|e| e.contains("another feature is called")), "{reply}");
    assert!(h.app.menu.rename.is_some(), "the rename is still in progress");
    assert_eq!(h.call("ui.rename", json!({"text": "Top"}))["ok"], true);
    assert!(h.app.menu.rename.is_none());
    assert_eq!(h.app.session.doc.feature(lid).unwrap().name, "Top");
}

/// After a refused `ui.rename` the box takes the keyboard again with the name selected, as after
/// a refused Enter: the next keystrokes replace the name.
#[test]
fn a_refused_ui_rename_selects_the_name_for_the_next_keystrokes() {
    let mut h = crate::scenario::Harness::new();
    for name in ["Base", "Lid"] {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "name": name})).unwrap();
    }
    let lid = h.app.session.doc.find_feature("Lid").unwrap().id;
    context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Feature(lid), pos2(300.0, 200.0));
    h.frames(2);
    assert_eq!(h.call("ui.rename", json!({"text": "Base"}))["ok"], false);
    h.frames(2);
    h.step(&json!({"text": "Top"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_none(), "the corrected name was taken");
    assert_eq!(h.app.session.doc.feature(lid).unwrap().name, "Top");
}

/// A Browser group's refused name keeps the Rename box open with the reason, and `ui.rename`
/// answers with it, as for every other rename.
#[test]
fn a_refused_browser_group_rename_keeps_the_box_open() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    let group =
        ObjectId::from_json(&h.app.run("browser.group", json!({"folder": "bodies", "items": ["Block"], "name": "Held"})).unwrap()["group"]).unwrap();
    context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Group(group), pos2(300.0, 200.0));
    h.frames(2);
    h.step(&json!({"text": "x".repeat(200)})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some() && crate::scenario::rect_of("rename:name").is_some(), "the box stays open after a refused rename");
    let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
    assert!(error && text.contains("1…128 characters"), "{text}");
    let reply = h.call("ui.rename", json!({"text": "y".repeat(200)}));
    assert!(reply["error"].as_str().is_some_and(|e| e.contains("1…128 characters")), "{reply}");
    assert_eq!(h.call("ui.rename", json!({"text": "Kept"}))["ok"], true);
    assert_eq!(h.app.session.doc.browser_group(group).map(|g| g.name.as_str()), Some("Kept"));
}

/// A refused rename is given up when another design is shown: Enter there renames nothing, even
/// a group with the same id.
#[test]
fn a_refused_group_rename_is_given_up_with_its_design() {
    let mut h = crate::scenario::Harness::new();
    let make = |h: &mut crate::scenario::Harness| {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        ObjectId::from_json(&h.app.run("browser.group", json!({"folder": "bodies", "items": ["Block"], "name": "Held"})).unwrap()["group"]).unwrap()
    };
    let group = make(&mut h);
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert_eq!(make(&mut h), group, "the other design's group has the same id");
    crate::documents::switch(&mut h.app, 0);
    h.frames(2);
    context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Group(group), pos2(300.0, 200.0));
    h.frames(2);
    h.step(&json!({"text": "x".repeat(200)})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some(), "refused, so the box stays");
    crate::documents::switch(&mut h.app, 1);
    // Read before the next frame gives it up, the other design's rename is not reported.
    h.app.viewport.context_menu = Some(pos2(10.0, 10.0));
    assert!(context_menu::describe(&h.app)["rename"].is_null(), "{}", context_menu::describe(&h.app));
    h.app.viewport.context_menu = None;
    h.frames(2);
    assert!(h.app.menu.rename.is_none(), "the rename is given up with its design");
    h.step(&json!({"text": "Renamed"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.browser_group(group).map(|g| g.name.as_str()), Some("Held"));
    assert!(h.call("ui.rename", json!({"text": "Renamed"}))["ok"] == false, "no rename is in progress");
}

/// A joint's refused new name keeps the Rename box open with the reason, and the corrected
/// name is taken.
#[test]
fn a_refused_joint_rename_keeps_the_box_open() {
    let mut h = crate::scenario::Harness::new();
    // Two parts, as joints join placements.
    for (name, x) in [("A", 0), ("B", 20)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let id =
        h.app.run("joint.create", json!({"type": "rigid", "name": "Glue", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}})).unwrap()["joint"]
            .as_u64()
            .unwrap();
    context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Joint(id), pos2(300.0, 200.0));
    h.frames(2);
    h.step(&json!({"text": "ł".repeat(129)})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some() && crate::scenario::rect_of("rename:name").is_some(), "the box stays open after a refused rename");
    let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
    assert!(error && text.contains("at most 128 characters"), "{text}");
    h.step(&json!({"text": "Hinge"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.name.as_str()), Some("Hinge"));
}

#[test]
fn browser_feature_menu_confirms_dependent_changes_before_deleting() {
    let mut app = sample_app();
    let target = app.session.doc.features[1].id;
    let saved = app.session.doc.to_json();
    let undo = app.session.undo.len();
    act(&mut app, &Target::Feature { id: target }, "Delete");
    assert!(app.menu.confirm.is_some(), "later features depend on the plate's extrusion");
    assert_eq!(app.session.doc.to_json(), saved);
    assert_eq!(app.session.undo.len(), undo);
    assert!(crate::delete::confirm(&mut app, false));
    assert_eq!(app.session.doc.to_json(), saved);
    act(&mut app, &Target::Feature { id: target }, "Delete");
    assert!(crate::delete::confirm(&mut app, true));
    assert!(app.session.doc.feature(target).is_none());
    assert_eq!(app.session.undo.len(), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.to_json(), saved);
}

#[test]
fn mixed_delete_confirms_before_removing_unselected_sketch_geometry() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let part = app.run("component.create", json!({"name": "Part"})).unwrap()["component"].as_u64().unwrap();
    let sketch = app.run("sketch.create", json!({"plane": "XY", "name": "Marked sketch"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]})).unwrap();
    let stroke = app.run("sketch.brush_3d", json!({"points": [[0, 0, 3], [4, 5, 3]]})).unwrap()["curves"][0].clone();
    assert!(stroke.is_string());
    app.run("sketch.finish", json!({})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();

    let saved = app.session.doc.to_json();
    let params = json!({"components": [part], "items": [{"type": "external_sketch_curve", "sketch": sketch, "id": stroke}]});
    crate::delete::request(&mut app, params.clone());
    let pending = app.menu.confirm.as_ref().expect("asks before deleting the rest of the sketch");
    assert_eq!(pending.report["deleted"], json!(["Marked sketch"]));
    assert_eq!(app.session.doc.to_json(), saved);
    assert!(crate::delete::confirm(&mut app, false));
    assert_eq!(app.session.doc.to_json(), saved);
    crate::delete::request(&mut app, params);
    assert!(crate::delete::confirm(&mut app, true));
    assert!(app.session.doc.feature(sketch).is_none());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.to_json(), saved);
}

#[test]
fn deleting_the_last_ink_stroke_removes_the_empty_sketch_without_confirmation() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let sketch = app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let stroke = app.run("sketch.brush_3d", json!({"points": [[0, 0, 3], [4, 5, 3]]})).unwrap()["curves"][0].clone();
    assert!(stroke.is_string());
    app.run("sketch.finish", json!({})).unwrap();

    crate::delete::request(&mut app, json!({"items": [{"type": "external_sketch_curve", "sketch": sketch, "id": stroke}]}));
    assert!(app.menu.confirm.is_none());
    assert!(app.session.doc.feature(sketch).is_none());
}

#[test]
fn menu_delete_items_use_the_same_path() {
    let mut app = sample_app();
    let b = body(&app);
    let original_volume = solidcraft_engine::kernel::measure(&app.session.world_state().unwrap().body(&b).unwrap().body).unwrap().volume;
    let created = app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
    let c = app.session.doc.components[0].id;
    let transfer = created["components"][0]["feature"].as_u64().unwrap();
    let transfer_name = app.session.doc.feature(transfer).unwrap().name.clone();
    let saved = app.session.doc.to_json();
    act(&mut app, &Target::Component { id: c }, "Delete");
    let confirmation = app.menu.confirm.as_ref().expect("recorded transfer history needs confirmation");
    assert!(confirmation.report["deleted"].as_array().unwrap().iter().any(|name| name.as_str() == Some(transfer_name.as_str())));
    assert!(crate::delete::confirm(&mut app, false));
    assert_eq!(app.session.doc.to_json(), saved, "cancel keeps component and transfer history");
    act(&mut app, &Target::Component { id: c }, "Delete");
    assert!(crate::delete::confirm(&mut app, true));
    assert!(app.session.doc.components.is_empty());
    assert!(app.session.doc.feature(transfer).is_none());
    let restored = app.session.world_state().unwrap();
    assert_eq!(restored.bodies.len(), 1, "the original joined plate stays intact");
    let plate = restored.body(&b).unwrap();
    assert_eq!(plate.component, 0);
    assert!((solidcraft_engine::kernel::measure(&plate.body).unwrap().volume - original_volume).abs() < 1e-6);
    assert!(plate.mesh().contains(cad_values::Vec3::new(40.0, 35.0, 12.0)));
    let mut reopened = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&app.session.doc.to_json()).unwrap());
    reopened.refresh();
    let reopened_state = reopened.world_state().unwrap();
    assert_eq!(reopened_state.bodies.len(), 1);
    assert_eq!(reopened_state.body(&b).unwrap().component, 0);
    assert!((solidcraft_engine::kernel::measure(&reopened_state.body(&b).unwrap().body).unwrap().volume - original_volume).abs() < 1e-6);
    // A sketch from the browser: asks, since its features go too.
    let id = app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
    act(&mut app, &Target::Sketch { id }, "Delete");
    assert!(app.menu.confirm.is_some());
}

#[test]
fn canvas_menu_hides_renames_calibrates_and_deletes() {
    let mut app = sample_app();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data = crate::scenario::image_file(&png);
    let id = ObjectId::from_json(&app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 80})).unwrap()["canvas"]).unwrap();
    let t = Target::Canvas { id };
    act(&mut app, &t, "Show/Hide");
    assert!(!app.session.doc.canvases[0].visible);
    act(&mut app, &t, "Rename");
    context_menu::finish_rename(&mut app, Some("Photo"), true).unwrap();
    assert_eq!(app.session.doc.canvases[0].name, "Photo");
    act(&mut app, &t, "Calibrate");
    let p = app.tree.canvas_panel.clone().unwrap();
    assert!(p.calibrate && (p.distance - 80.0).abs() < 1e-9, "starts from the image's width");
    act(&mut app, &t, "Straighten");
    let p = app.tree.canvas_panel.clone().unwrap();
    assert!(p.straighten && !p.calibrate && p.picks_points() && p.target_angle() == 0.0, "{p:?}");
    act(&mut app, &t, "Delete");
    assert!(app.session.doc.canvases.is_empty());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.canvases.len(), 1);
    // A locked canvas (#12310) can't be edited, calibrated or deleted, from its menu or the Delete key.
    act(&mut app, &t, "Lock");
    assert!(app.session.doc.canvases[0].locked);
    let items = context_menu::items(&app, &t);
    for label in ["Edit Canvas", "Calibrate", "Straighten", "Delete"] {
        let item = find(&items, label);
        assert!(!item.enabled && item.tip.as_deref() == Some(solidcraft_ui_text::tr_by_id("browser.canvas_locked")), "{label}: {item:?}");
    }
    assert!(find(&items, "Show/Hide").enabled && find(&items, "Rename").enabled);
    app.tree.picked_canvases = vec![id];
    crate::delete::delete_selection(&mut app);
    assert_eq!(app.session.doc.canvases.len(), 1, "the locked canvas stays");
    act(&mut app, &t, "Unlock");
    assert!(!app.session.doc.canvases[0].locked);
    // A canvas picked in the browser goes with the Delete key.
    app.tree.picked_canvases = vec![id];
    crate::delete::delete_selection(&mut app);
    assert!(app.session.doc.canvases.is_empty());
}

#[test]
fn deleting_sketch_entities_ignores_a_canvas_removed_by_undo() {
    for include_existing_canvas in [false, true] {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let sketch = app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = app.run("sketch.line", json!({"points": [[0, 0], [30, 10]], "infer": false})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(2u32.to_be_bytes());
        png.extend(2u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let data = crate::scenario::image_file(&png);
        let kept = ObjectId::from_json(&app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 40})).unwrap()["canvas"]).unwrap();
        let removed = ObjectId::from_json(&app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 40})).unwrap()["canvas"]).unwrap();
        // A Browser selection is UI state, so Undo leaves the removed canvas picked.
        app.tree.picked_canvases = vec![removed];
        app.run("edit.undo", json!({})).unwrap();
        assert!(!app.session.doc.canvases.iter().any(|canvas| canvas.id == removed));
        // Inserting a canvas ended the sketch; open it again to delete from it.
        app.run("sketch.edit", json!({"sketch": sketch})).unwrap();
        app.run("select.set", json!({"items": [{"type": "sketch_curve", "id": line}]})).unwrap();
        if include_existing_canvas {
            app.tree.picked_canvases.push(kept);
        }
        crate::delete::delete_selection(&mut app);
        assert!(app.session.model.state().sketch(sketch).unwrap().sketch.curves.is_empty(), "a removed canvas must not block deleting the line");
        assert_eq!(app.session.doc.canvases.iter().any(|canvas| canvas.id == kept), !include_existing_canvas);
        // Deleting the line and any existing selected canvas remains one undoable step.
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.model.state().sketch(sketch).unwrap().sketch.curves.iter().any(|curve| curve.id == line));
        assert!(app.session.doc.canvases.iter().any(|canvas| canvas.id == kept));
        assert!(!app.session.doc.canvases.iter().any(|canvas| canvas.id == removed));
        app.run("select.clear", json!({})).unwrap();
        app.tree.picked_canvases = vec![removed];
        assert!(crate::delete::nothing_to_delete(&app));
        let before = serde_json::to_value(&*app.session.doc).unwrap();
        let revision = app.session.revision;
        crate::delete::delete_selection(&mut app);
        assert_eq!(serde_json::to_value(&*app.session.doc).unwrap(), before);
        assert_eq!(app.session.revision, revision);
    }
}

/// The toolbar's Edit Canvas edits the canvas the user picked in the Browser, not just the
/// first one in the design (#16518).
#[test]
fn edit_canvas_from_the_toolbar_edits_the_picked_canvas() {
    let mut app = sample_app();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data = crate::scenario::image_file(&png);
    let first = ObjectId::from_json(&app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 80})).unwrap()["canvas"]).unwrap();
    let second = ObjectId::from_json(&app.run("canvas.insert", json!({"path": data, "plane": "XZ", "width": 80})).unwrap()["canvas"]).unwrap();
    app.tree.picked_canvases = vec![second];
    assert!(!crate::sketch_tools::start_hook(&mut app, "canvas.edit"));
    let panel = app.tree.canvas_panel.clone().unwrap();
    assert_eq!(panel.canvas, second, "the picked canvas is edited, not the first one");
    app.tree.picked_canvases.clear();
    assert!(!crate::sketch_tools::start_hook(&mut app, "canvas.edit"));
    let panel = app.tree.canvas_panel.clone().unwrap();
    assert_eq!(panel.canvas, first, "with nothing picked, the first canvas is edited");
}

/// The canvas and browser menus keep their items in a fixed order.
#[test]
fn menus_follow_fusion_order() {
    let mut app = sample_app();
    let b = body(&app);
    let order = |items: &[Item], want: &[&str]| {
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        let pos: Vec<usize> = want.iter().map(|w| labels.iter().position(|l| l == w).unwrap_or_else(|| panic!("no `{w}` in {labels:?}"))).collect();
        assert!(pos.windows(2).all(|p| p[0] < p[1]), "{want:?} out of order in {labels:?}");
    };
    app.run("select.set", json!({"items": [{"type": "face", "body": b, "index": 0, "point": [0, 0, 0]}]})).unwrap();
    let face = context_menu::items(&app, &Target::Viewport);
    order(
        &face,
        &[
            "Create Sketch",
            "Extrude",
            "Offset Plane",
            "Shell",
            "Edit Feature",
            "Edit Profile Sketch",
            "Appearance",
            "Properties",
            "Delete",
            "Show/Hide",
            "Find in Browser",
        ],
    );
    assert_eq!(find(&face, "Extrude").shortcut, "E");
    assert!(find(&face, "Edit Profile Sketch").enabled, "the plate's extrude has a sketch");
    let body_menu = context_menu::items(&app, &Target::Body { name: b.clone() });
    order(
        &body_menu,
        &[
            "Move/Copy",
            "Create Components from Bodies",
            "Physical Material",
            "Appearance",
            "Properties",
            "Save As Mesh",
            "Delete",
            "Remove",
            "Rename",
            "Show/Hide",
            "Isolate",
        ],
    );
    let id = app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
    let sketch = context_menu::items(&app, &Target::Sketch { id });
    order(
        &sketch,
        &[
            "Extrude",
            "Edit Sketch",
            "Redefine Sketch Plane",
            "Export DXF…",
            "Delete",
            "Rename",
            "Look At",
            "Hide Profile",
            "Show Dimension",
            "Show/Hide",
            "Find in Timeline",
        ],
    );
    let folder = context_menu::items(&app, &Target::Folder { component: 0, folder: "bodies".into(), scope: "c0".into() });
    order(&folder, &["Create Components from Bodies", "New Group", "Show/Hide", "Show All"]);
    let origin = context_menu::items(&app, &Target::Origin);
    order(&origin, &["Show/Hide", "Show All", "Hide Planes", "Hide Axes"]);
    context_menu::run_item(&mut app, &find(&origin, "Hide Planes"), pos2(0.0, 0.0));
    assert!(["XY", "XZ", "YZ"].iter().all(|p| app.session.visibility.hidden_origin.iter().any(|h| h == p)));
    app.run("select.clear", json!({})).unwrap();
    let empty = context_menu::items(&app, &Target::Viewport);
    order(&empty, &["Pan", "Zoom", "Orbit", "Show All", "Exit Isolation", "Extrude", "Fillet"]);
    context_menu::run_item(&mut app, &find(&empty, "Pan"), pos2(0.0, 0.0));
    assert!(matches!(app.viewport.nav, Some(crate::viewport::NavMode::Pan)));
}

#[test]
fn v_on_a_selected_profile_toggles_its_sketch() {
    let mut app = sample_app();
    let sk = app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
    crate::browser::set_sketch_visible(&mut app, sk, true);
    app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: sk, index: 0 }];
    context_menu::toggle_visibility(&mut app);
    assert!(!crate::browser::sketch_visible(&app, sk), "V on a picked profile hides its sketch");
    context_menu::toggle_visibility(&mut app);
    assert!(crate::browser::sketch_visible(&app, sk), "and shows it again");
}

/// Show/Hide and Lock on a selected canvas row, and Show/Hide on a selected construction plane
/// row, act on every selected one, as V and a joint row do, in one undo step. A row outside the
/// selection acts only on itself.
#[test]
fn show_hide_and_lock_take_every_selected_canvas_and_construction_row() {
    let mut app = sample_app();
    let png = crate::scenario::image_file(&[
        0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0,
    ]);
    let canvases: Vec<ObjectId> = ["XY", "XZ", "YZ"]
        .iter()
        .map(|plane| ObjectId::from_json(&app.run("canvas.insert", json!({"path": png, "plane": plane, "width": 40})).unwrap()["canvas"]).unwrap())
        .collect();
    app.tree.picked_canvases = canvases[..2].to_vec();
    let state = |app: &SolveApp| app.session.doc.canvases.iter().map(|c| (c.visible, c.locked)).collect::<Vec<_>>();
    let row = Target::Canvas { id: canvases[0] };
    for (label, after) in [("Show/Hide", (false, false)), ("Lock", (true, true))] {
        let before = app.session.undo.len();
        act(&mut app, &row, label);
        assert_eq!(state(&app), [after, after, (true, false)], "{label}");
        assert_eq!(app.session.undo.len(), before + 1, "{label} is one undo step");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(state(&app), [(true, false); 3], "{label} undone");
        app.tree.picked_canvases = canvases[..2].to_vec();
    }
    act(&mut app, &Target::Canvas { id: canvases[2] }, "Lock");
    assert_eq!(state(&app), [(true, false), (true, false), (true, true)], "a row outside the selection");
    app.tree.picked_canvases.clear();
    for offset in [5, 10, 15] {
        app.run("construct.plane.offset", json!({"base": "XY", "offset": offset})).unwrap();
    }
    let planes: Vec<(u64, String)> = app.session.doc.features.iter().filter(|f| f.kind.is_construction()).map(|f| (f.id, f.name.clone())).collect();
    app.run("select.set", json!({"items": planes[..2].iter().map(|(id, _)| json!({"type": "feature", "id": id})).collect::<Vec<_>>()})).unwrap();
    let hidden = |app: &SolveApp| planes.iter().map(|(_, name)| app.session.visibility.hidden_origin.contains(name)).collect::<Vec<_>>();
    let mut seen = Vec::new();
    act(&mut app, &Target::Plane { id: planes[2].0 }, "Show/Hide");
    seen.push(hidden(&app));
    act(&mut app, &Target::Plane { id: planes[0].0 }, "Show/Hide");
    seen.push(hidden(&app));
    act(&mut app, &Target::Plane { id: planes[1].0 }, "Show/Hide");
    seen.push(hidden(&app));
    assert_eq!(seen, [[false, false, true], [true, true, true], [false, false, true]], "planes hidden after each Show/Hide");
}

/// A construction plane, axis or point picked as a feature (its Features row or its timeline
/// step) shows and hides with V and with its Features row's menu, as from the Construction folder.
#[test]
fn construction_picked_as_a_feature_shows_and_hides() {
    use solidcraft_engine::doc::FeatureKind;
    let mut app = sample_app();
    app.run("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Lid"})).unwrap();
    app.run("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"})).unwrap();
    app.run("construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"})).unwrap();
    let names = ["Lid", "Pin", "Spine"];
    let ids: Vec<u64> = names.iter().map(|n| app.session.doc.find_feature(n).unwrap().id).collect();
    let hidden = |app: &SolveApp| {
        let mut h = app.session.visibility.hidden_origin.clone();
        h.sort();
        h
    };
    let items: Vec<serde_json::Value> = ids.iter().map(|id| json!({"type": "feature", "id": id})).collect();
    app.run("select.set", json!({ "items": items })).unwrap();
    context_menu::toggle_visibility(&mut app);
    assert_eq!(hidden(&app), names, "V hides the picked construction features");
    context_menu::toggle_visibility(&mut app);
    assert!(hidden(&app).is_empty(), "and shows them again");

    for (id, name) in ids.iter().zip(names) {
        let t = Target::Feature { id: *id };
        assert_eq!(find(&context_menu::items(&app, &t), "Show/Hide").shortcut, "V");
        act(&mut app, &t, "Show/Hide");
        assert_eq!(hidden(&app), [name], "the Features row's Show/Hide hides {name}");
        act(&mut app, &t, "Show/Hide");
        assert!(hidden(&app).is_empty(), "and shows {name} again");
    }
    // Other features' rows keep their menu without Show/Hide.
    let other = app
        .session
        .doc
        .features
        .iter()
        .find(|f| {
            !matches!(
                f.kind,
                FeatureKind::Sketch { .. }
                    | FeatureKind::ConstructionPlane { .. }
                    | FeatureKind::ConstructionAxis { .. }
                    | FeatureKind::ConstructionPoint { .. }
            )
        })
        .map(|f| f.id)
        .unwrap();
    assert!(!context_menu::items(&app, &Target::Feature { id: other }).iter().any(|i| i.label == "Show/Hide"));
}

/// A selected curve or point of a sketch that is not being edited stands for its sketch on V,
/// as a picked profile does.
#[test]
fn v_on_a_selected_sketch_curve_or_point_toggles_its_sketch() {
    let mut app = sample_app();
    let (sketch, curve, point) = {
        let st = app.session.world_state().unwrap();
        let ss = st.sketches.first().expect("the sample design has sketches");
        let curve = ss.sketch.curves.first().expect("the sketch has curves").id.clone();
        let point = ss.sketch.points.first().expect("the sketch has points").id.clone();
        (ss.feature, curve, point)
    };
    for sel in [solidcraft_engine::Sel::ExternalSketchCurve { sketch, id: curve }, solidcraft_engine::Sel::ExternalSketchPoint { sketch, id: point }]
    {
        crate::browser::set_sketch_visible(&mut app, sketch, true);
        app.session.selection = vec![sel.clone()];
        context_menu::toggle_visibility(&mut app);
        assert!(!crate::browser::sketch_visible(&app, sketch), "V on {sel:?} hides its sketch");
        context_menu::toggle_visibility(&mut app);
        assert!(crate::browser::sketch_visible(&app, sketch), "and shows it again");
    }
}

#[test]
fn v_toggles_what_is_selected() {
    let mut app = sample_app();
    let b = body(&app);
    let sk = app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
    app.run("select.set", json!({"items": [{"type": "body", "name": b}, {"type": "plane", "name": "XY"}, {"type": "feature", "id": sk}]})).unwrap();
    crate::browser::set_sketch_visible(&mut app, sk, true);
    context_menu::toggle_visibility(&mut app);
    assert!(app.session.visibility.hidden_bodies.contains(&b) && app.session.visibility.hidden_origin.iter().any(|h| h == "XY"));
    assert!(!crate::browser::sketch_visible(&app, sk));
    context_menu::toggle_visibility(&mut app);
    assert!(app.session.visibility.hidden_bodies.is_empty() && app.session.visibility.hidden_origin.is_empty());
    assert!(crate::browser::sketch_visible(&app, sk));
    // Components picked in the browser hide their bodies.
    app.run("component.from_bodies", json!({"bodies": [b.clone()]})).unwrap();
    app.run("select.clear", json!({})).unwrap();
    app.tree.picked_components = vec![app.session.doc.components[0].id];
    context_menu::toggle_visibility(&mut app);
    assert_eq!(app.session.visibility.hidden_bodies, vec![b]);
    assert_eq!(find(&context_menu::items(&app, &Target::Body { name: body(&app) }), "Show/Hide").shortcut, "V");
}

/// A body clicked in the view is what V hides, not a component picked in the browser before
/// the click: the design row stays picked after activating it, and V hid the whole assembly
/// (#34383).
#[test]
fn v_after_a_click_in_the_view_hides_only_the_clicked_body() {
    let mut app = sample_app();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    let clicked = app.session.model.state().bodies.last().unwrap().name.clone();
    assert!(app.session.model.state().bodies.len() > 1, "the design has other bodies");
    app.tree.picked_components = vec![0];
    crate::viewport::select(&mut app, Some(solidcraft_engine::Sel::Body { name: clicked.clone() }), false, false);
    assert!(app.tree.picked_components.is_empty(), "the click lets go of the picked component");
    context_menu::toggle_visibility(&mut app);
    assert_eq!(app.session.visibility.hidden_bodies, vec![clicked]);
}

/// V pressed with a browser menu open runs that menu's Show/Hide, as its row says, on the row
/// the menu was opened for: a folder, the Origin folder or an origin plane is not selected by
/// the right-click, so V used to act on the selection instead (nothing, or another body).
#[test]
fn v_with_a_menu_open_shows_or_hides_what_the_menu_is_for() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let b = body(&h.app);
    let press_v = |h: &mut crate::scenario::Harness| {
        for pressed in [true, false] {
            h.app.synthetic.push(egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
        }
        while !h.app.synthetic.is_empty() {
            h.frame();
        }
        h.frames(2);
    };
    let open = |h: &mut crate::scenario::Harness, target: Target| {
        context_menu::open_for(&mut h.app, pos2(300.0, 200.0), target);
        h.frames(2);
    };
    // A body selected elsewhere is not what the folder's menu is for.
    h.app.run("select.set", json!({"items": [{"type": "body", "name": b}]})).unwrap();
    let bodies = Target::Folder { component: 0, folder: "bodies".into(), scope: "c0".into() };
    for hidden in [true, false] {
        open(&mut h, bodies.clone());
        press_v(&mut h);
        assert_eq!(h.app.session.folder_hidden("c0/bodies"), hidden, "V on the Bodies folder's menu");
        assert!(h.app.viewport.context_menu.is_none(), "the menu closes as after a click");
        assert!(!h.app.session.visibility.hidden_bodies.contains(&b), "the selected body is left alone");
    }
    let shown = h.app.origin_shown();
    open(&mut h, Target::Origin);
    press_v(&mut h);
    assert_eq!(h.app.origin_shown(), !shown, "V on the Origin folder's menu");
    open(&mut h, Target::OriginPlane { name: "XY".into() });
    press_v(&mut h);
    assert!(h.app.session.visibility.hidden_origin.iter().any(|o| o == "XY"), "V on an origin plane's menu");
    open(&mut h, Target::OriginAxis { name: "Z".into() });
    press_v(&mut h);
    assert!(h.app.session.visibility.hidden_origin.iter().any(|o| o == "Z"), "V on an origin axis's menu (#8382)");
    assert!(!h.app.session.visibility.hidden_bodies.contains(&b));
    // With no menu open, V still flips the selection.
    press_v(&mut h);
    assert!(h.app.session.visibility.hidden_bodies.contains(&b), "V without a menu acts on the selection");
}

/// #14554: V with an origin plane, axis, or point selected in the browser toggles its visibility.
#[test]
fn v_on_selected_origin_plane_axis_or_point_toggles_visibility() {
    let mut h = crate::scenario::Harness::new();
    h.settle();

    // Ensure the Origin folder is open so its items are present.
    if !crate::browser::is_open(&h.app, "origin", false) {
        h.step(&json!({"click": {"handle": "row:Origin"}})).unwrap();
    }

    // Toggle plane XY
    h.step(&json!({"click": {"handle": "row:XY"}})).unwrap();
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }]);
    h.step(&json!({"key": "V"})).unwrap();
    assert!(h.app.session.visibility.hidden_origin.iter().any(|h| h == "XY"), "V hides XY plane");
    h.step(&json!({"key": "V"})).unwrap();
    assert!(!h.app.session.visibility.hidden_origin.iter().any(|h| h == "XY"), "V shows XY plane again");

    // Toggle axis Z
    h.step(&json!({"click": {"handle": "row:Z"}})).unwrap();
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Axis { name: "Z".into(), feature: None }]);
    h.step(&json!({"key": "V"})).unwrap();
    assert!(h.app.session.visibility.hidden_origin.iter().any(|h| h == "Z"), "V hides Z axis");
    h.step(&json!({"key": "V"})).unwrap();
    assert!(!h.app.session.visibility.hidden_origin.iter().any(|h| h == "Z"), "V shows Z axis again");

    // Toggle origin point O
    h.step(&json!({"click": {"handle": "row:O"}})).unwrap();
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Vertex { body: String::new(), point: cad_values::Vec3::ZERO }]);
    h.step(&json!({"key": "V"})).unwrap();
    assert!(h.app.session.visibility.hidden_origin.iter().any(|h| h == "O"), "V hides origin point O");
    h.step(&json!({"key": "V"})).unwrap();
    assert!(!h.app.session.visibility.hidden_origin.iter().any(|h| h == "O"), "V shows origin point O again");

    // Context menu on OriginPoint has Show/Hide bound to V
    let items = context_menu::items(&h.app, &Target::OriginPoint { name: "O".into() });
    assert_eq!(find(&items, "Show/Hide").shortcut, "V");
}

/// #14554: Clicking origin point O in the Browser sends a pick that SNAP_POINTS inputs accept (e.g. Offset Plane).
#[test]
fn origin_point_in_browser_picks_into_snap_points_input() {
    let mut h = crate::scenario::Harness::new();
    h.settle();

    // Start Offset Plane dialog: input 0 is Plane (PLANES), input 1 is "Through point" (SNAP_POINTS).
    h.app.start("construct.plane.offset");
    h.frames(1);
    assert!(h.app.dialog.is_some(), "Offset Plane dialog is open");

    // Activate the "Through point" input which accepts SNAP_POINTS
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 1;

    // Ensure the Origin folder is open
    if !crate::browser::is_open(&h.app, "origin", false) {
        h.step(&json!({"click": {"handle": "row:Origin"}})).unwrap();
    }

    // Clicking O row in the Browser picks into the Through point input
    h.step(&json!({"click": {"handle": "row:O"}})).unwrap();

    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        d.inputs[1].items,
        vec![solidcraft_engine::Sel::Vertex { body: String::new(), point: cad_values::Vec3::ZERO }],
        "Through point input (SNAP_POINTS) takes the origin point O"
    );
}

#[test]
fn view_ribbon_save_view_keeps_the_screen_camera() {
    use solidcraft_viewport::UpAxis;

    let mut app = sample_app();
    app.cam.roll = 0.45;
    app.cam.up = UpAxis::Y;
    let before = app.cam;
    app.start("view.save");
    assert_eq!(app.session.doc.named_views.len(), 1, "the ribbon command saved the view");
    assert_eq!(app.session.doc.named_views[0].roll, before.roll);
    assert_eq!(app.session.doc.named_views[0].up, before.up);

    app.cam.set_view(solidcraft_viewport::StandardView::Top);
    crate::browser::restore_view(&mut app, "Named View1");
    assert_eq!(app.cam_anim.map(|animation| animation.to), Some(before));
}

#[test]
fn start_view_set_home_captures_the_screen_camera() {
    use solidcraft_viewport::UpAxis;

    let mut app = sample_app();
    app.cam.target = [12.0, -4.0, 7.0].into();
    app.cam.yaw = 0.7;
    app.cam.pitch = 0.4;
    app.cam.distance = 135.0;
    app.cam.roll = 0.45;
    app.cam.up = UpAxis::Y;
    let before = app.cam;
    let tab_before = app.ui.tab.clone();

    app.start("view.set_home");

    assert!(!app.status.as_ref().is_some_and(|(_, _, error)| *error), "starting view.set_home must not fail: {:?}", app.status);
    let home = app.session.doc.home_view.as_ref().expect("view.set_home stored the current camera as Home");
    assert_eq!(home.target, before.target);
    assert_eq!(home.distance, before.distance);
    assert_eq!(home.roll, before.roll);
    assert_eq!(home.up, before.up);
    assert_eq!(app.ui.tab, tab_before, "setting Home leaves the active ribbon tab unchanged");

    // Starting the same command from the Command Palette captures the updated on-screen camera.
    app.cam.target = [-3.0, 9.0, 2.0].into();
    app.cam.distance = 210.0;
    crate::shortcut_box::activate_command(&mut app, "view.set_home");
    assert!(
        !app.status.as_ref().is_some_and(|(_, _, error)| *error),
        "activating view.set_home from command palette must not fail: {:?}",
        app.status
    );
    let updated = app.session.doc.home_view.as_ref().expect("command palette updated Home");
    assert_eq!(updated.target, app.cam.target);
    assert_eq!(updated.distance, app.cam.distance);

    // Programmatic execution still enforces the required `camera` parameter.
    assert!(app.session.execute("view.set_home", &json!({})).is_err());
}

#[test]
fn named_views_save_restore_rename_and_delete() {
    let mut app = sample_app();
    act(&mut app, &Target::NamedViews, "New Named View");
    assert_eq!(app.session.doc.named_views.len(), 1);
    let saved = app.cam;
    app.cam.set_view(solidcraft_viewport::StandardView::Top);
    let t = Target::NamedView { name: "Named View1".into() };
    act(&mut app, &t, "Restore");
    assert_eq!(app.cam_anim.map(|a| a.to), Some(saved), "animates back to the saved camera");
    act(&mut app, &t, "Rename");
    context_menu::finish_rename(&mut app, Some("Front detail"), true).unwrap();
    let t = Target::NamedView { name: "Front detail".into() };
    act(&mut app, &t, "Delete");
    assert!(app.session.doc.named_views.is_empty());
    // Standard views restore but can't be renamed or deleted.
    let top = context_menu::items(&app, &Target::NamedView { name: "Top".into() });
    assert!(!find(&top, "Delete").enabled);
    context_menu::run_item(&mut app, &find(&top, "Restore"), pos2(0.0, 0.0));
    assert!(app.cam_anim.is_some());
}

#[test]
fn units_menu_changes_the_design_units_and_new_designs_take_the_preference() {
    let mut app = sample_app();
    let items = context_menu::items(&app, &Target::Units);
    assert_eq!(items.len(), 5);
    act(&mut app, &Target::Units, "in");
    assert_eq!(app.session.doc.units, "in");
    assert!(crate::prefs::show_mm(&app, 25.4, 1).starts_with("1.000 in"));
    app.preferences.default_units = "cm".into();
    crate::documents::new_design(&mut app);
    assert_eq!(app.session.doc.units, "cm");
    assert!(!app.session.is_dirty(), "a fresh design stays unmodified");
}

#[test]
fn an_uncaptured_move_asks_before_the_next_command() {
    let mut app = sample_app();
    let b = body(&app);
    app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
    let occ = app.session.doc.occurrences[0].id;
    app.run("occurrence.ground", json!({"occurrence": occ, "grounded": false})).unwrap();
    app.run("occurrence.move", json!({"occurrence": occ, "translate": [10, 0, 0], "capture": false})).unwrap();
    app.start("sketch.create");
    assert_eq!(app.tree.capture_prompt.as_deref(), Some("sketch.create"), "asks first");
    assert!(app.dialog.is_none());
    crate::browser::answer_capture(&mut app, "cancel").unwrap();
    assert!(app.tree.capture_prompt.is_none() && !app.session.pending_moves.is_empty());
    // Revert, then the command goes ahead.
    app.start("sketch.create");
    crate::browser::answer_capture(&mut app, "revert").unwrap();
    assert!(app.session.pending_moves.is_empty());
    assert!(app.dialog.is_some(), "Create Sketch started");
    assert_eq!(app.session.doc.occurrences[0].transform, solidcraft_engine::doc::IDENTITY);
    // Capture keeps the move.
    app.dialog = None;
    app.run("occurrence.move", json!({"occurrence": occ, "translate": [10, 0, 0], "capture": false})).unwrap();
    app.start("solid.extrude");
    crate::browser::answer_capture(&mut app, "capture").unwrap();
    assert_eq!(app.session.doc.occurrences[0].transform[3][0], 10.0);
    assert!(crate::browser::answer_capture(&mut app, "capture").is_err(), "nothing waits now");
}

/// #9736: a move not captured yet is a change to save. Closing the tab asks "save changes?";
/// Save asks the Capture Position question before it writes, and the close waits for it.
/// Cancel keeps the tab and the move; Capture saves the move and the tab closes. Save As asks
/// the same question first.
#[test]
fn closing_with_an_uncaptured_move_asks_to_save_and_to_capture() {
    let dir = std::env::temp_dir().join(format!("solidcraft-close-pending-move-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("two.sc");
    let mut app = sample_app();
    let b = body(&app);
    app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
    let occ = app.session.doc.occurrences[0].id;
    app.run("occurrence.ground", json!({"occurrence": occ, "grounded": false})).unwrap();
    app.run("file.save_as", json!({"path": path.to_string_lossy()})).unwrap();
    assert!(!crate::documents::any_dirty(&app));
    app.run("occurrence.move", json!({"occurrence": occ, "translate": [10, 0, 0], "capture": false})).unwrap();
    assert!(crate::documents::any_dirty(&app), "the move is a change to save");

    crate::toolbar::save_as(&mut app);
    assert!(app.tree.capture_prompt.as_deref().is_some_and(|q| q.starts_with("__save_as:")), "{:?}", app.tree.capture_prompt);
    assert!(!app.file_picker_busy(), "no file is picked before the answer");
    crate::browser::answer_capture(&mut app, "cancel").unwrap();

    crate::documents::close(&mut app, 0, false);
    assert_eq!(app.docs.closing, Some(0), "asks to save");
    crate::documents::answer_prompt(&mut app, crate::documents::Answer::Save);
    assert_eq!(app.tree.capture_prompt.as_deref(), Some(crate::browser::SAVE));
    assert_eq!(app.docs.closing, Some(0), "the close waits for the answer");
    crate::documents::answer_prompt(&mut app, crate::documents::Answer::DontSave);
    assert_eq!(app.docs.closing, Some(0), "the Capture Position question is the one to answer now");
    crate::browser::answer_capture(&mut app, "cancel").unwrap();
    assert!(app.docs.closing.is_none() && !app.session.pending_moves.is_empty(), "still open, with the move");

    crate::documents::close(&mut app, 0, false);
    crate::documents::answer_prompt(&mut app, crate::documents::Answer::Save);
    crate::browser::answer_capture(&mut app, "capture").unwrap();
    crate::save_job::tick(&mut app, true);
    assert!(app.docs.closing.is_none() && app.session.path.is_none(), "saved and closed: a blank design is left");
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.occurrences[0].transform[3][0], 10.0, "the file holds the move");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn f2_renames_the_selected_item() {
    let mut app = sample_app();
    let b = body(&app);
    app.run("select.set", json!({"items": [{"type": "body", "name": b}]})).unwrap();
    assert!(context_menu::rename_selection(&mut app, pos2(0.0, 0.0)));
    context_menu::finish_rename(&mut app, Some("Base"), true).unwrap();
    assert!(app.session.model.state().body("Base").is_some());
    app.run("select.clear", json!({})).unwrap();
    assert!(!context_menu::rename_selection(&mut app, pos2(0.0, 0.0)), "nothing selected");
}

/// Rename shows F2 wherever F2 renames (bodies, sketches and features, construction geometry,
/// components and placements, groups, canvases), as Cut, Copy, Delete and Show/Hide show their
/// keys; joints and saved views, which F2 does not rename, show none. F2 pressed with such a
/// menu open renames what the menu is for, as its row says: a group or canvas is not selected by
/// the right-click that opens its menu, so F2 would rename the selection instead.
#[test]
fn rename_shows_f2_and_f2_with_a_menu_open_renames_what_the_menu_is_for() {
    use crate::context_menu::RenameWhat;
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let b = body(&h.app);
    let feature = h.app.session.doc.features[0].id;
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 5})).unwrap();
    let plane = h.app.session.doc.features.last().unwrap().id;
    let part = h.app.run("component.create", json!({"name": "Menu part"})).unwrap()["component"].as_u64().unwrap();
    let occurrence = h.app.session.doc.occurrence_of(part).unwrap().id;
    let group =
        ObjectId::from_json(&h.app.run("browser.group", json!({"component": 0, "folder": "bodies", "items": [b]})).unwrap()["group"]).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data = crate::scenario::image_file(&png);
    let canvas = ObjectId::from_json(&h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 80})).unwrap()["canvas"]).unwrap();
    let rename_key = |app: &SolveApp, target: &Target| {
        context_menu::entries(app, target)
            .into_iter()
            .find(|i| i.id == "ui.rename")
            .map(|i| i.shortcut)
            .unwrap_or_else(|| panic!("no Rename row: {target:?}"))
    };
    for target in [
        Target::Body { name: b.clone() },
        Target::Sketch { id: feature },
        Target::Feature { id: feature },
        Target::Plane { id: plane },
        Target::Component { id: part },
        Target::Occurrence { path: vec![occurrence] },
        Target::Group { id: group, scope: "c0".into() },
        Target::Canvas { id: canvas },
    ] {
        assert_eq!(rename_key(&h.app, &target), "F2", "Rename shows F2: {target:?}");
    }
    assert_eq!(rename_key(&h.app, &Target::NamedView { name: "Top".into() }), "F2", "F2 renames a saved view (#15331)");
    let sample = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Hinge Assembly").unwrap();
    let mut assembly = SolveApp::new(Session::default(), Services::default());
    assembly.session.run_script(&(sample.script)()).unwrap();
    let joint = assembly.session.doc.assembly.joints[0].id;
    assert_eq!(rename_key(&assembly, &Target::Joint { id: joint }), "F2", "F2 renames a joint (#15331)");

    let press_f2 = |h: &mut crate::scenario::Harness| {
        for pressed in [true, false] {
            h.app.synthetic.push(egui::Event::Key { key: egui::Key::F2, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
        }
        while !h.app.synthetic.is_empty() {
            h.frame();
        }
    };
    // A body selected elsewhere is not what the group's or the canvas's menu is for.
    h.app.run("select.set", json!({"items": [{"type": "body", "name": b}]})).unwrap();
    for (target, what) in
        [(Target::Group { id: group, scope: "c0".into() }, RenameWhat::Group(group)), (Target::Canvas { id: canvas }, RenameWhat::Canvas(canvas))]
    {
        context_menu::open_for(&mut h.app, pos2(300.0, 200.0), target.clone());
        h.frames(2);
        press_f2(&mut h);
        let renaming = h.app.menu.rename.as_ref().map(|r| r.what.clone());
        assert_eq!(renaming, Some(what), "F2 on the menu of {target:?}");
        assert!(h.app.viewport.context_menu.is_none(), "the menu closes as after a click");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.menu.rename.is_none());
    }
    // With no menu open, F2 still renames the selection.
    h.app.run("select.set", json!({"items": [{"type": "body", "name": b}]})).unwrap();
    h.frames(2);
    press_f2(&mut h);
    assert_eq!(h.app.menu.rename.as_ref().map(|r| r.what.clone()), Some(RenameWhat::Body(b)), "F2 without a menu renames the selection");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_none());
}

/// A double-click on a body's browser row edits its name in the row, like F2 (no floating box);
/// Escape cancels, and a second double-click then commits a new name.
#[test]
fn double_click_on_a_body_row_renames_it_in_the_row() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Block"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(3);
    let at = crate::scenario::handle_at("row:Block").expect("the body has a browser row");
    h.call("ui.click", json!({"x": at.x, "y": at.y, "double": true}));
    h.frames(3);
    let rename = h.app.menu.rename.as_ref().expect("a double-click starts the rename");
    assert!(rename.inline, "the name is edited in its row");
    assert!(matches!(&rename.what, context_menu::RenameWhat::Body(b) if b == "Block"));
    assert!(crate::scenario::handle_at("rename:Block").is_some(), "the row shows its name editor");
    // Escape leaves the name alone.
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_none());
    assert!(h.app.session.model.state().body("Block").is_some());
    // Past egui's double-click window, so this is a new double-click and not a triple.
    h.frames(40);
    let at = crate::scenario::handle_at("row:Block").expect("the row is still there");
    h.call("ui.click", json!({"x": at.x, "y": at.y, "double": true}));
    h.frames(3);
    context_menu::finish_rename(&mut h.app, Some("Base"), true).unwrap();
    assert!(h.app.session.model.state().body("Base").is_some());
}

/// #25147: renaming one body to a name another body has takes the next free number, as several
/// bodies renamed at once do (#12341), so bodies can be named after their filament one after
/// another.
#[test]
fn renaming_a_body_to_a_taken_name_numbers_it() {
    let mut h = crate::scenario::Harness::new();
    for (i, name) in ["White", "A", "B"].into_iter().enumerate() {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20.0 * i as f64, 0, 0], "body_name": name})).unwrap();
    }
    let names = |h: &crate::scenario::Harness| {
        let mut names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        names.sort();
        names
    };
    let rename = |h: &mut crate::scenario::Harness, body: &str| {
        context_menu::start_rename(&mut h.app, context_menu::RenameWhat::Body(body.into()), pos2(300.0, 200.0));
        context_menu::finish_rename(&mut h.app, Some("White"), true)
    };
    rename(&mut h, "A").unwrap();
    rename(&mut h, "B").unwrap();
    assert_eq!(names(&h), ["White", "White (2)", "White (3)"]);
    // A free name is used as it is, and a body keeps its own name.
    rename(&mut h, "White").unwrap();
    assert_eq!(names(&h), ["White", "White (2)", "White (3)"]);
}

/// A command's menu opens Preferences › Keyboard Shortcuts on that command, waiting for the new key.
#[test]
fn a_commands_menu_changes_its_keyboard_shortcut() {
    let mut app = sample_app();
    app.ui.tab = "MODEL".into();
    let items = crate::toolbar_custom::command_items(&app, "solid.extrude");
    assert!(items.iter().any(|i| i.label == "Change Keyboard Shortcut…"), "{:?}", items.iter().map(|i| &i.label).collect::<Vec<_>>());
    act(&mut app, &Target::ToolbarCommand { id: "solid.extrude".into() }, "Change Keyboard Shortcut…");
    assert!(app.prefs_window.shell.open && app.prefs_window.shell.section == crate::prefs::PAGE_SHORTCUTS, "the Keyboard Shortcuts page is open");
    assert!(crate::keymap::capturing(&app), "waiting for the new key");
}

/// A drop-down row's ⋯ opens the command's menu, and the drop-down stays open under it.
#[test]
fn a_dropdown_rows_more_button_opens_its_menu_over_the_open_dropdown() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.ui.tab = "MODEL".into();
    h.frames(4);
    h.step(&serde_json::json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
    h.frames(3);
    h.step(&serde_json::json!({"move":{"handle":"dropdown:solid.extrude"}})).unwrap();
    h.frames(2);
    h.step(&serde_json::json!({"click":{"handle":"dropdown_more:solid.extrude"}})).expect("a ⋯ on the Extrude row");
    h.frames(2);
    assert!(crate::ui_kit::Menu::any_open(&h.ctx), "the row's shared menu is open");
    assert!(crate::scenario::rect_of("menu:ui.toolbarRemove").is_some(), "the Extrude row offers its toolbar actions");
    let open = h.ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open")));
    assert!(open.is_some(), "the drop-down stays open under the menu");
}

#[test]
fn toolbar_pins_removes_reorders_and_keeps_its_layout() {
    use crate::toolbar_custom as tc;
    let mut app = sample_app();
    app.ui.tab = "MODEL".into();
    let ids = |app: &SolveApp, panel: &str| -> Vec<&'static str> {
        let lists = tc::panel_lists("MODEL");
        let (_, cmds, n) = lists.iter().find(|(p, ..)| *p == panel).unwrap();
        tc::buttons(app, "MODEL", panel, cmds, *n).iter().map(|c| c.id).collect()
    };
    let create = ids(&app, "CREATE");
    // Pin a command that isn't a button yet: it lands at the end of its panel.
    let extra =
        tc::panel_lists("MODEL").iter().find(|(p, ..)| *p == "CREATE").unwrap().1.iter().map(|c| c.id).find(|id| !create.contains(id)).unwrap();
    act(&mut app, &Target::ToolbarCommand { id: extra.into() }, "Pin to Toolbar");
    assert_eq!(ids(&app, "CREATE").last(), Some(&extra));
    // Remove a default button.
    act(&mut app, &Target::ToolbarCommand { id: create[0].into() }, "Remove from Toolbar");
    assert!(!ids(&app, "CREATE").contains(&create[0]));
    // Reorder: the pinned one before the second default; then into another panel.
    tc::reorder(&mut app, "MODEL", extra, "CREATE", Some(create[1]));
    assert_eq!(ids(&app, "CREATE")[0], extra);
    tc::reorder(&mut app, "MODEL", extra, "MODIFY", None);
    assert!(!ids(&app, "CREATE").contains(&extra) && ids(&app, "MODIFY").last() == Some(&extra));
    // Pin to Shortcuts goes to the S box's favourites.
    act(&mut app, &Target::ToolbarCommand { id: "solid.extrude".into() }, "Pin to Shortcuts");
    assert!(app.sbox.pinned.iter().any(|p| p == "solid.extrude"));
    // Kept between runs, and exported and imported with the shortcuts.
    let mut other = sample_app();
    other.load_prefs(&app.prefs());
    assert_eq!(other.toolbar_custom, app.toolbar_custom);
    let file = tc::export(&app);
    let mut third = sample_app();
    tc::import(&mut third, &file).unwrap();
    assert_eq!(third.toolbar_custom, app.toolbar_custom);
    assert!(tc::import(&mut third, &json!({"format": "nope"})).is_err());
    // Reset Toolbar puts the tab back.
    act(&mut app, &Target::ToolbarCommand { id: extra.into() }, "Reset Toolbar");
    assert_eq!(ids(&app, "CREATE"), create);
}

/// The Construct panel's default buttons are Plane, Axis and Point (#11340). The old layout, Offset
/// Plane alone, stays one pin and three removals away, and is kept with the `toolbar` preference.
#[test]
fn the_old_construct_layout_is_kept_with_the_toolbar_preference() {
    use crate::toolbar_custom as tc;
    let mut app = sample_app();
    app.ui.tab = "MODEL".into();
    let ids = |app: &SolveApp| -> Vec<&'static str> {
        let lists = tc::panel_lists("MODEL");
        let (_, cmds, n) = lists.iter().find(|(p, ..)| *p == "CONSTRUCT").unwrap();
        tc::buttons(app, "MODEL", "CONSTRUCT", cmds, *n).iter().map(|c| c.id).collect()
    };
    assert_eq!(ids(&app), vec!["construct.plane", "construct.axis", "construct.point"]);
    act(&mut app, &Target::ToolbarCommand { id: "construct.plane.offset".into() }, "Pin to Toolbar");
    for id in ["construct.plane", "construct.axis", "construct.point"] {
        act(&mut app, &Target::ToolbarCommand { id: id.into() }, "Remove from Toolbar");
    }
    assert_eq!(ids(&app), vec!["construct.plane.offset"]);
    let mut reopened = sample_app();
    reopened.ui.tab = "MODEL".into();
    reopened.load_prefs(&app.prefs());
    assert_eq!(ids(&reopened), vec!["construct.plane.offset"], "the old layout comes back with the preferences");
}

#[test]
fn the_workspace_menu_lists_design_drawing_and_render_only() {
    let app = sample_app();
    let items = context_menu::items(&app, &Target::Workspace);
    assert!(find(&items, "Design").enabled);
    assert!(find(&items, "Render").enabled);
    assert!(!items.iter().any(|i| i.label.contains("Generative")));
    // Drawing comes second, right after Design (the owner's order), then Render; workspaces still to
    // come (Animation, Simulation, Manufacture) aren't listed.
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).filter(|l| !l.is_empty()).collect();
    assert_eq!(labels, ["Design", "Drawing", "Render"], "{labels:?}");
}

/// A right-click on a construction plane's browser row opens its menu, like a body's or a
/// sketch's row, and the menu's items act on that plane.
#[test]
fn construction_plane_row_opens_its_menu() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Block"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Cut"})).unwrap();
    let id = h.app.session.doc.find_feature("Cut").map(|f| f.id).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(3);
    let at = crate::scenario::handle_at("row:Cut").expect("the plane has a browser row");
    h.call("ui.click", json!({"x": at.x, "y": at.y, "button": "right"}));
    h.frames(2);
    let menu = h.call("ui.menu", json!({}));
    let menu = &menu["result"];
    assert_eq!(menu["open"], true, "{menu}");
    assert_eq!(menu["target"], json!({"type": "plane", "id": id}), "{menu}");
    let labels: Vec<&str> = menu["items"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).filter(|l| !l.is_empty()).collect();
    assert_eq!(
        labels,
        ["Create Sketch", "Section View", "Edit Feature", "Reset Size", "Delete", "Rename", "Show/Hide", "Zoom to Selection", "Find in Timeline"]
    );
    let reset = menu["items"].as_array().unwrap().iter().find(|i| i["label"] == "Reset Size").unwrap();
    assert_eq!(reset["enabled"], false, "a plane never resized has no size to reset: {reset}");
    assert_eq!(
        h.app.session.selection,
        vec![solidcraft_engine::Sel::Plane { name: "Cut".into(), feature: Some(id) }],
        "the right-click picks the plane"
    );
    context_menu::close(&mut h.app);

    let t = Target::Plane { id };
    act(&mut h.app, &t, "Show/Hide");
    assert!(h.app.session.visibility.hidden_origin.contains(&"Cut".to_string()));
    act(&mut h.app, &t, "Show/Hide");
    assert!(!h.app.session.visibility.hidden_origin.contains(&"Cut".to_string()));
    act(&mut h.app, &t, "Rename");
    context_menu::finish_rename(&mut h.app, Some("Section"), true).unwrap();
    assert!(h.app.session.doc.find_feature("Section").is_some_and(|f| f.id == id));
    act(&mut h.app, &t, "Find in Timeline");
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Feature { id }]);
    act(&mut h.app, &t, "Edit Feature");
    assert!(h.app.dialog.is_some(), "Edit Feature opens the plane's dialog");
    h.app.dialog = None;
    act(&mut h.app, &t, "Delete");
    assert!(h.app.session.doc.feature(id).is_none(), "nothing depends on the plane: it goes at once");
}

/// A right-click on a plane offers a sketch on it (#1354): an origin plane in the viewport (it
/// stays unselected), an origin plane's browser row and a construction plane's row. Picking it
/// starts the sketch on that plane.
#[test]
fn right_click_on_a_plane_offers_a_sketch_on_it() {
    use cad_values::Vec3;
    let normal = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().sketches.first().map(|s| s.plane.normal()).unwrap_or_default();
    for (plane, axis) in [("XY", Vec3::Z), ("XZ", Vec3::Y), ("YZ", Vec3::X)] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.settle();
        let p = h.at(&json!({"plane": plane})).unwrap();
        h.call("ui.menu", json!({"x": p[0], "y": p[1]}));
        let menu = h.call("ui.menu", json!({}))["result"].clone();
        let items = menu["items"].as_array().unwrap();
        let labels: Vec<&str> = items.iter().filter_map(|i| i["label"].as_str()).filter(|l| !l.is_empty()).collect();
        assert_eq!(labels[..5], ["Select Other…", "Create Sketch", "Look At", "Section View", "Pan"], "{plane}: {labels:?}");
        let sketch = items.iter().find(|i| i["label"] == "Create Sketch").unwrap();
        assert_eq!(sketch["params"], json!({"plane": plane}));
        assert!(h.app.session.selection.is_empty(), "the right-click leaves the plane unselected");
        assert_eq!(h.call("ui.menuPick", json!({"item": "Create Sketch"}))["ok"], true);
        assert!(h.app.session.active_sketch.is_some(), "{plane}: picking it starts a sketch");
        assert!(normal(&h).dot(axis).abs() > 0.999, "{plane}: sketched on {:?}", normal(&h));
    }

    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    crate::browser::toggle(&mut h.app, "origin", false);
    h.frames(3);
    let at = crate::scenario::handle_at("row:XZ").expect("the Origin folder lists XZ");
    h.call("ui.click", json!({"x": at.x, "y": at.y, "button": "right"}));
    h.frames(2);
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    assert_eq!(menu["target"], json!({"type": "origin_plane", "name": "XZ"}), "{menu}");
    let t = Target::OriginPlane { name: "XZ".into() };
    act(&mut h.app, &t, "Show/Hide");
    assert!(h.app.session.visibility.hidden_origin.contains(&"XZ".to_string()));
    act(&mut h.app, &t, "Show/Hide");
    assert!(!h.app.session.visibility.hidden_origin.contains(&"XZ".to_string()));
    context_menu::close(&mut h.app);
    // The toolbar's Create Sketch is already waiting for a plane: the menu's replaces it.
    h.app.start("sketch.create");
    assert!(h.app.dialog.is_some());
    act(&mut h.app, &t, "Create Sketch");
    h.frames(3);
    assert!(h.app.dialog.is_none(), "no Create Sketch dialog is left waiting for a plane");
    assert!(normal(&h).dot(Vec3::Y).abs() > 0.999);

    let mut h = crate::scenario::Harness::new();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Cut"})).unwrap();
    let id = h.app.session.doc.find_feature("Cut").map(|f| f.id).unwrap();
    act(&mut h.app, &Target::Plane { id }, "Create Sketch");
    h.frames(3);
    let sketch = h.app.session.active_sketch.and_then(|s| h.app.session.world_state().unwrap().sketch(s).map(|s| s.plane.origin.z));
    assert_eq!(sketch, Some(25.0), "the sketch is on the construction plane");
}

/// A right-click on an origin axis row opens its own menu, with the planes' Show/Hide (#8382).
#[test]
fn right_click_on_an_origin_axis_offers_show_hide() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    crate::browser::toggle(&mut h.app, "origin", false);
    h.frames(3);
    let at = crate::scenario::handle_at("row:Y").expect("the Origin folder lists the Y axis");
    h.call("ui.click", json!({"x": at.x, "y": at.y, "button": "right"}));
    h.frames(2);
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    assert_eq!(menu["target"], json!({"type": "origin_axis", "name": "Y"}), "{menu}");
    let t = Target::OriginAxis { name: "Y".into() };
    let labels: Vec<String> = context_menu::items(&h.app, &t).iter().map(|i| i.label.clone()).collect();
    assert_eq!(labels, ["Show/Hide"], "an axis offers no Create Sketch");
    act(&mut h.app, &t, "Show/Hide");
    assert!(h.app.session.visibility.hidden_origin.contains(&"Y".to_string()), "hidden through the menu");
    act(&mut h.app, &t, "Show/Hide");
    assert!(!h.app.session.visibility.hidden_origin.contains(&"Y".to_string()), "shown again");
}

/// A right-click on empty space leads with Create Sketch too (#3032), in the same place as on a
/// plane: the toolbar's, which asks for the plane or face. Either way the menu offers it once.
#[test]
fn empty_space_leads_with_create_sketch() {
    let mut app = sample_app();
    let items = context_menu::items(&app, &Target::Viewport);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).filter(|l| !l.is_empty()).collect();
    assert_eq!(labels[..3], ["Create Sketch", "Move/Copy", "Pan"], "{labels:?}");
    assert_eq!(items.first().map(|i| i.label.as_str()), Some("Create Sketch"), "first, as on a plane");
    assert!(items.get(1).is_some_and(|i| i.id == "-"), "then a separator, as on a plane");
    assert_eq!(labels.iter().filter(|l| **l == "Create Sketch").count(), 1, "{labels:?}");
    let sketch = find(&items, "Create Sketch");
    assert!(sketch.enabled && sketch.params.is_none(), "{sketch:?}");
    // A plane under the cursor: still one Create Sketch, first, on that plane.
    app.menu.plane = Some("XY".into());
    let on_plane = context_menu::items(&app, &Target::Viewport);
    let sketches: Vec<&Item> = on_plane.iter().filter(|i| i.label == "Create Sketch").collect();
    assert_eq!(sketches.len(), 1);
    assert_eq!(sketches[0].params, Some(json!({"plane": "XY"})));
    assert_eq!(on_plane.first().map(|i| i.label.as_str()), Some("Create Sketch"));
    // Picking the empty-space one starts the toolbar's Create Sketch, waiting for a plane.
    app.menu.plane = None;
    context_menu::run_item(&mut app, &sketch, pos2(0.0, 0.0));
    assert!(matches!(app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Sketch)), "Create Sketch started");
}

/// Create Sketch from a right-click on empty space sketches on the next plane clicked (#3032).
#[test]
fn create_sketch_from_empty_space_sketches_on_the_plane_clicked_next() {
    use cad_values::Vec3;
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.settle();
    let view = h.call("ui.inspect", json!({}))["result"]["viewport"].clone();
    let corner = [view[0].as_f64().unwrap() + 40.0, view[3].as_f64().unwrap() - 40.0];
    h.call("ui.menu", json!({"x": corner[0], "y": corner[1]}));
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    let first = menu["items"].as_array().unwrap().iter().find_map(|i| i["label"].as_str().filter(|l| !l.is_empty()));
    assert_eq!(first, Some("Create Sketch"), "{menu}");
    assert_eq!(h.call("ui.menuPick", json!({"item": "Create Sketch"}))["ok"], true);
    assert!(h.app.session.active_sketch.is_none(), "it waits for a plane or face");
    let p = h.at(&json!({"plane": "XY"})).unwrap();
    h.call("ui.click", json!({"x": p[0], "y": p[1]}));
    h.frames(3);
    let normal = h.app.session.active_sketch.and_then(|s| crate::open_meshing::session_world(&h.app.session).sketch(s).map(|s| s.plane.normal()));
    assert!(normal.is_some_and(|n| n.dot(Vec3::Z).abs() > 0.999), "sketching on XY: {normal:?}");
}

/// Menus opened near the window's bottom right corner, in the viewport or the browser, open up
/// or to the left where they would not fit, ending at the cursor and staying in the window, at
/// any UI scale (#1354).
#[test]
fn menus_near_the_window_corner_open_inward() {
    for scale in [0.7, 1.0, 1.5] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.prefs", json!({"ui_scale": scale}));
        let screen = h.ctx.content_rect();
        let vp = h.app.viewport.rect.unwrap();
        let at = vp.right_bottom() - egui::vec2(40.0, 40.0);
        for target in [None, Some(json!({"type": "origin"}))] {
            let mut params = json!({"x": at.x, "y": at.y});
            if let Some(t) = &target {
                params["target"] = t.clone();
            }
            h.call("ui.menu", params);
            assert_eq!(h.call("ui.menu", json!({}))["result"]["open"], true, "{scale} {target:?}");
            // An auto-sized menu takes a few frames to settle its size.
            h.frames(3);
            let r = crate::ui_kit::Menu::level_rect(&h.ctx, egui::Id::unique("sc_context_menu"), 0).unwrap();
            assert!(screen.contains_rect(r), "{scale} {target:?}: {r:?} outside {screen:?}");
            // Below and right of the cursor where it fits, else ending at it.
            let x = if at.x + r.width() <= screen.right() { at.x } else { at.x - r.width() };
            let y = if at.y + r.height() <= screen.bottom() { at.y } else { at.y - r.height() };
            assert!((r.left() - x).abs() <= 2.0 && (r.top() - y).abs() <= 2.0, "{scale} {target:?}: {r:?} for {at:?} in {screen:?}");
            if target.is_none() {
                assert!((r.bottom() - at.y).abs() <= 2.0, "{scale}: the empty-space menu is too tall for below and opens above");
            }
            context_menu::close(&mut h.app);
            h.frames(2);
        }
    }
}

/// #3313: renaming a body by typing in the Rename box and pressing Enter (or Tab) renames it.
#[test]
fn typing_a_new_body_name_and_enter_renames_it() {
    for confirm in ["Enter", "Tab"] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let b = h.app.session.model.state().bodies[0].name.clone();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": b}]})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "F2"})).unwrap();
        h.frames(2);
        assert!(h.app.menu.rename.is_some(), "F2 opens the Rename box");
        h.step(&json!({"text": "Lid"})).unwrap();
        h.frames(1);
        h.step(&json!({"key": confirm})).unwrap();
        h.frames(2);
        let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Lid"], "{confirm} renames the body; status {:?}", h.app.status);
    }
    // Escape still cancels.
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let b = h.app.session.model.state().bodies[0].name.clone();
    h.app.run("select.set", json!({"items": [{"type": "body", "name": b.clone()}]})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "F2"})).unwrap();
    h.frames(2);
    h.step(&json!({"text": "Lid"})).unwrap();
    h.frames(1);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_none());
    assert_eq!(h.app.session.model.state().bodies[0].name, b, "Escape keeps the old name");
}

#[test]
fn contribution_picked_faces_open_their_own_feature_after_later_modifiers() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    for expected in [1, 2, 3] {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
        app.run("solid.hole", json!({"position":[20,15,20],"diameter":8})).unwrap();
        app.run("solid.fillet", json!({"edges":[[0,0,10]],"radius":2})).unwrap();
        app.run("solid.hole", json!({"position":[32,20,20],"diameter":4})).unwrap();
        let state = app.session.world_state().unwrap();
        let b = state.body("Plate").unwrap();
        let names = solidcraft_engine::doc::naming::face_names(b);
        let index = names.iter().position(|n| n.starts_with(&format!("F{expected}:"))).unwrap();
        let mesh = b.mesh();
        let point = mesh
            .triangles
            .iter()
            .enumerate()
            .find_map(|(i, t)| (mesh.tri_face.get(i).copied() == Some(index as u32)).then(|| mesh.tri(t)).flatten())
            .map(|t| (t[0] + t[1] + t[2]) / 3.0)
            .unwrap_or(Vec3::ZERO);
        let pick = Sel::Face { body: "Plate".into(), index, point };
        app.session.selection = vec![pick.clone()];
        let items = context_menu::items(&app, &Target::Viewport);
        for label in ["Edit Feature", "Find in Timeline"] {
            let item = find(&items, label);
            assert!(item.enabled, "{label}, {expected}: {names:?}");
            assert_eq!(item.params.as_ref().unwrap()["feature"], json!(expected));
        }
        act(&mut app, &Target::Viewport, "Find in Timeline");
        assert_eq!(app.session.selection, vec![Sel::Feature { id: expected }]);
        // The browser lists bodies: a picked face finds its body there, whichever feature made the face.
        app.session.selection = vec![pick.clone()];
        act(&mut app, &Target::Viewport, "Find in Browser");
        assert_eq!(app.session.selection, vec![Sel::Body { name: "Plate".into() }]);
        assert_eq!(app.tree.reveal.as_deref(), Some("Plate"));
        app.session.selection = vec![pick];
        act(&mut app, &Target::Viewport, "Edit Feature");
        assert_eq!(app.dialog.as_ref().unwrap().editing.unwrap().0, expected);
    }
}

#[test]
fn contribution_unresolvable_face_does_not_edit_the_body_creator() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
    app.session.selection = vec![solidcraft_engine::Sel::Face { body: "Plate".into(), index: usize::MAX, point: cad_values::Vec3::ZERO }];
    let items = context_menu::items(&app, &Target::Viewport);
    assert!(!items.iter().any(|i| i.label == "Edit Feature" || i.label == "Find in Timeline"));
    assert!(find(&items, "Find in Browser").enabled, "the body is still known");
}

/// A face of `body` whose persistent name starts with `prefix`, picked at a point on it.
fn pick_face(app: &SolveApp, body: &str, prefix: &str) -> solidcraft_engine::Sel {
    let state = app.session.world_state().unwrap();
    let b = state.body(body).unwrap();
    let names = solidcraft_engine::doc::naming::face_names(b);
    let index = names.iter().position(|n| n.starts_with(prefix)).unwrap_or_else(|| panic!("no `{prefix}` face in {names:?}"));
    let mesh = b.mesh();
    let point = mesh
        .triangles
        .iter()
        .enumerate()
        .find_map(|(i, t)| (mesh.tri_face.get(i).copied() == Some(index as u32)).then(|| mesh.tri(t)).flatten())
        .map(|t| (t[0] + t[1] + t[2]) / 3.0)
        .unwrap_or(Vec3::ZERO);
    solidcraft_engine::Sel::Face { body: body.into(), index, point }
}

/// A body moved into a component keeps Edit Feature, Edit Profile Sketch and Find in Timeline on
/// its faces, and the History lights the face's feature: the features stay in this design's
/// timeline wherever the body sits now, also on a second placement of the component and after a
/// rename (#23190).
#[test]
fn faces_of_a_body_moved_into_a_component_still_open_their_features() {
    use solidcraft_engine::Sel;
    for moved in ["root", "component.from_bodies", "component.move_bodies", "second placement", "renamed"] {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        app.run("solid.extrude", json!({"sketch": "Base", "distance": 20, "name": "Block"})).unwrap();
        let b = body(&app);
        let id = |app: &SolveApp, name: &str| app.session.doc.features.iter().find(|f| f.name == name).unwrap().id;
        let (sketch, block) = (id(&app, "Base"), id(&app, "Block"));
        app.run("solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 2})).unwrap();
        let fillet = app.session.doc.features.last().unwrap().id;
        let b = match moved {
            "component.from_bodies" | "second placement" | "renamed" => {
                let made = app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
                if moved == "second placement" {
                    let component = made["components"][0]["component"].clone();
                    app.run("occurrence.copy", json!({"component": component, "translate": [0, 60, 0]})).unwrap();
                    let state = app.session.world_state().unwrap();
                    let copy = state.bodies.iter().find(|p| p.definition_name() == b && p.name != b).map(|p| p.name.clone());
                    copy.unwrap_or_else(|| panic!("no second copy of {b}"))
                } else if moved == "renamed" {
                    app.run("body.rename", json!({"body": b, "name": "Renamed"})).unwrap();
                    "Renamed".to_string()
                } else {
                    b
                }
            }
            "component.move_bodies" => {
                let made = app.run("component.create", json!({"name": "Holder"})).unwrap();
                app.run(moved, json!({"bodies": [b], "component": made["component"]})).unwrap();
                b
            }
            _ => b,
        };
        let state = app.session.world_state().unwrap();
        let placed = state.body(&b).unwrap();
        assert_eq!(app.session.doc.model_body_component(placed) == 0, moved == "root", "{moved}: the body's component");
        for (prefix, feature, profile) in [(format!("F{fillet}:"), fillet, None), (format!("F{block}:"), block, Some(sketch))] {
            app.session.selection = vec![pick_face(&app, &b, &prefix)];
            let items = context_menu::items(&app, &Target::Viewport);
            for label in ["Edit Feature", "Find in Timeline"] {
                let item = find(&items, label);
                assert!(item.enabled, "{moved}: {label} on {prefix}");
                assert_eq!(item.params.as_ref().unwrap()["feature"], json!(feature), "{moved}: {label} on {prefix}");
            }
            if let Some(sketch) = profile {
                let item = find(&items, "Edit Profile Sketch");
                assert!(item.enabled, "{moved}: Edit Profile Sketch on {prefix}");
                assert_eq!(item.params.as_ref().unwrap()["sketch"], json!(sketch), "{moved}");
            }
            assert_eq!(crate::timeline::picked_feature(&app), Some(feature), "{moved}: the History lights {prefix}'s feature");
            act(&mut app, &Target::Viewport, "Find in Timeline");
            assert_eq!(app.session.selection, vec![Sel::Feature { id: feature }], "{moved}");
        }
        // Last: the editor rolls the timeline back to the feature it edits.
        app.session.selection = vec![pick_face(&app, &b, &format!("F{block}:"))];
        act(&mut app, &Target::Viewport, "Edit Feature");
        assert_eq!(app.dialog.as_ref().unwrap().editing.unwrap().0, block, "{moved}");
    }
}

/// A body transfer says which bodies it moves and the components it moves them from and to, by
/// name, and its menu leads to the component they came from and to the features that built them,
/// which sit in that component's history (#26732).
#[test]
fn a_body_transfer_names_what_it_moves_and_leads_back_to_where_it_was_built() {
    use solidcraft_engine::Sel;
    let mut app = SolveApp::new(Session::default(), Services::default());
    let housing = app.run("component.create", json!({"name": "Housing"})).unwrap()["component"].as_u64().unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "Cap Sketch"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [0, 0], "diameter": 20})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch": "Cap Sketch", "distance": 3, "name": "Cap Disc"})).unwrap();
    let cap = body(&app);
    app.run("solid.fillet", json!({"edges": [[10, 0, 3]], "radius": 0.5, "name": "Cap Round"})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    let to = app.run("component.create", json!({"name": "Cap"})).unwrap()["component"].as_u64().unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    app.run("component.move_bodies", json!({"bodies": [&cap], "component": to})).unwrap();
    let id = |name: &str| app.session.doc.features.iter().find(|f| f.name == name).map(|f| f.id);
    let (sketch, disc, round) = (id("Cap Sketch").unwrap(), id("Cap Disc").unwrap(), id("Cap Round").unwrap());
    let transfer = app.session.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::BodyTransfer { .. })).unwrap();
    let (transfer, kind) = (transfer.id, transfer.kind.clone());

    // The tooltip line both Histories and the Browser row show.
    let tip = crate::timeline::transfer_tip(&app.session.doc, &kind).unwrap();
    assert_eq!(tip, format!("Moves {cap} from Housing to Cap"));
    let shown = crate::timeline::feature_tooltip("BodyTransfer1", "Body transfer", None, false, None, Some(tip.clone()));
    assert!(shown.tail.lines().any(|line| line == tip), "{:?}", shown.tail);
    // Any other feature has none.
    assert_eq!(crate::timeline::transfer_tip(&app.session.doc, &app.session.doc.feature(disc).unwrap().kind), None);

    // The History's menu has both items too.
    let history = crate::timeline::feature_items(&app, transfer);
    assert_eq!(find(&history, "Find Source Component in Browser").params, Some(json!({"component": housing})));
    assert_eq!(find(&history, "Find Body Features in Timeline").params, Some(json!({"transfer": transfer})));
    // Find Source Component in Browser opens the rows down to Housing's placement.
    let items = context_menu::items(&app, &Target::Feature { id: transfer });
    assert_eq!(find(&items, "Find Source Component in Browser").params, Some(json!({"component": housing})));
    act(&mut app, &Target::Feature { id: transfer }, "Find Source Component in Browser");
    let path = app.session.doc.first_path(housing);
    assert_eq!(app.tree.reveal_occurrence, Some(path.clone()));
    assert_eq!(app.session.selection, vec![Sel::Occurrence { path }], "Housing's placement is selected");

    // Find Body Features in Timeline selects the features that built the cap, not the transfer.
    act(&mut app, &Target::Feature { id: transfer }, "Find Body Features in Timeline");
    let mut selected = app.session.selection.clone();
    selected.sort_by_key(|s| format!("{s:?}"));
    let mut built = vec![Sel::Feature { id: disc }, Sel::Feature { id: round }];
    built.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(selected, built, "the sketch {sketch} builds no body itself");

    // A feature that is not a transfer has neither item.
    let labels: Vec<String> = context_menu::items(&app, &Target::Feature { id: disc }).iter().map(|i| i.label.clone()).collect();
    assert!(!labels.iter().any(|l| l == "Find Source Component in Browser" || l == "Find Body Features in Timeline"), "{labels:?}");
}

/// A face of an inserted design keeps its menu: Edit Feature and Find in Timeline act on the
/// feature that placed the design, not on a feature of this design with the same number (#23190).
#[test]
fn faces_of_an_inserted_design_keep_their_menu() {
    let mut h = crate::scenario::Harness::new();
    let part = h.dir.join("part.solidcraft");
    let mut source = solidcraft_engine_app::session();
    source.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("solid.fillet", &json!({"edges": [[0, 0, 10]], "radius": 2})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 2})).unwrap();
    h.app.run("component.from_bodies", json!({"bodies": ["Plate"]})).unwrap();
    let inserted = h.app.run("component.insert_design", json!({"path": part})).unwrap();
    let link = inserted["feature"].as_u64().unwrap();
    let b = inserted["bodies"][0].as_str().unwrap().to_string();
    let state = h.app.session.world_state().unwrap();
    for name in solidcraft_engine::doc::naming::face_names(state.body(&b).unwrap()).iter() {
        h.app.session.selection = vec![pick_face(&h.app, &b, name)];
        let items = context_menu::items(&h.app, &Target::Viewport);
        for label in ["Edit Feature", "Find in Timeline"] {
            assert_eq!(find(&items, label).params.as_ref().unwrap()["feature"], json!(link), "{label} on {name}");
        }
    }
}

#[test]
fn every_context_target_has_identified_icon_rows_including_submenus() {
    fn check(rows: &[Item]) {
        for row in rows {
            assert!(!row.id.is_empty(), "missing menu identity: {row:?}");
            let structural = row.id == "-" || row.id.starts_with('#');
            let planned = row.id == "ui.workspace" && row.shortcut == "coming later";
            assert!(structural || planned || !row.icon.is_empty(), "missing menu icon: {row:?}");
            if !row.icon.is_empty() {
                assert!(!crate::icon_svg::resolve(&row.icon).placeholder, "placeholder: {}", row.icon);
            }
            check(&row.children);
        }
    }
    let mut app = sample_app();
    let feature = app.session.doc.features[0].id;
    app.run("construct.plane.offset", json!({"base":"XY","offset":5})).unwrap();
    let plane = app.session.doc.features.last().unwrap().id;
    let part = app.run("component.create", json!({"name":"Menu part"})).unwrap()["component"].as_u64().unwrap();
    let occurrence = app.session.doc.occurrence_of(part).unwrap().id;
    let group_id =
        ObjectId::from_json(&app.run("browser.group", json!({"component":0,"folder":"bodies","items":[body(&app)]})).unwrap()["group"]).unwrap();
    for target in [
        Target::Viewport,
        Target::Body { name: body(&app) },
        Target::Sketch { id: feature },
        Target::Plane { id: plane },
        Target::Feature { id: feature },
        Target::OriginPlane { name: "XY".into() },
        Target::OriginAxis { name: "Z".into() },
        Target::Component { id: part },
        Target::Occurrence { path: vec![occurrence] },
        Target::Group { id: group_id, scope: "c0".into() },
        Target::Origin,
        Target::Units,
        Target::VisualStyle,
        Target::ViewTool,
        Target::SelectionMode,
        Target::ToolbarCommand { id: "solid.extrude".into() },
        Target::Toolbar,
        Target::HistoryControls,
        Target::Workspace,
        Target::NamedViews,
        Target::ViewGizmo,
        Target::NamedView { name: "Top".into() },
        Target::Canvas { id: ObjectId::numbered(1) },
        Target::Section { plane: 1 },
        Target::Analysis,
        Target::Weld { id: 1 },
        Target::WeldSymbol { id: 1 },
        Target::Folder { component: 0, folder: "bodies".into(), scope: "c0".into() },
        Target::Timeline { feature },
    ] {
        let rows = context_menu::items(&app, &target);
        assert!(!rows.is_empty(), "unexercised target: {target:?}");
        check(&rows);
    }
    let sample = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Hinge Assembly").unwrap();
    let mut assembly = SolveApp::new(Session::default(), Services::default());
    assembly.session.run_script(&(sample.script)()).unwrap();
    assert!(!assembly.session.doc.assembly.joints.is_empty());
    for joint in &assembly.session.doc.assembly.joints {
        let rows = context_menu::items(&assembly, &Target::Joint { id: joint.id });
        assert!(!rows.is_empty());
        check(&rows);
    }
    check(&context_menu::radial_items(&app));
}

/// W862: Rename in a weld's menu (F2, the command search) takes a number or a label; a number another weld has leaves
/// the box open; several picked welds have no Rename. The menu of its symbol's row has the same Rename (W898). Renumber
/// in the Welds folder's menu gives W1 to Wn.
#[test]
fn a_weld_is_renamed_and_the_folder_renumbers_w862() {
    use context_menu::{RenameWhat, finish_rename, rename_selection};
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
    let renumber = |app: &SolveApp| context_menu::items(app, &folder).into_iter().find(|i| i.id == "weld.renumber").unwrap();
    let names = |app: &SolveApp| app.session.doc.welds.iter().map(|w| w.name()).collect::<Vec<_>>();
    assert_eq!(names(&app), ["W1", "W2"]);
    assert!(!renumber(&app).enabled, "in order already");

    let item = find(&context_menu::items(&app, &Target::Weld { id: ids[0] }), "Rename");
    context_menu::run_item(&mut app, &item, pos2(0.0, 0.0));
    assert_eq!(app.menu.rename.as_ref().map(|r| (r.what.clone(), r.text.clone())), Some((RenameWhat::Weld(ids[0]), "W1".into())));
    let told = finish_rename(&mut app, Some("W2"), true).unwrap_err();
    assert!(told.contains("another weld has the number W2 already") && app.menu.rename.is_some(), "{told}");
    finish_rename(&mut app, Some("W7"), true).unwrap();
    assert_eq!(names(&app), ["W7", "W2"]);

    crate::browser::pick_weld(&mut app, ids[1], false);
    assert!(rename_selection(&mut app, pos2(0.0, 0.0)), "F2");
    finish_rename(&mut app, Some("Rib left"), true).unwrap();
    assert_eq!(names(&app), ["W7", "Rib left"]);
    app.start("weld.rename");
    finish_rename(&mut app, Some(""), true).unwrap();
    assert_eq!(names(&app), ["W7", "W2"], "nothing typed: the number again");

    let item = renumber(&app);
    assert!(item.enabled);
    context_menu::run_item(&mut app, &item, pos2(0.0, 0.0));
    assert_eq!(names(&app), ["W1", "W2"]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(names(&app), ["W7", "W2"], "one undo step");

    crate::browser::pick_weld(&mut app, ids[0], false);
    let item = find(&context_menu::items(&app, &Target::WeldSymbol { id: ids[0] }), "Rename");
    context_menu::run_item(&mut app, &item, pos2(0.0, 0.0));
    assert_eq!(app.menu.rename.as_ref().map(|r| (r.what.clone(), r.text.clone())), Some((RenameWhat::Weld(ids[0]), "W7".into())));
    finish_rename(&mut app, Some("Rib"), true).unwrap();
    assert_eq!(names(&app), ["Rib", "W2"], "from the symbol's row");

    crate::browser::pick_weld(&mut app, ids[1], true);
    for target in [Target::Weld { id: ids[0] }, Target::WeldSymbol { id: ids[0] }] {
        assert!(!find(&context_menu::items(&app, &target), "Rename").enabled, "{target:?}");
    }
    assert!(!rename_selection(&mut app, pos2(0.0, 0.0)));
}

/// W87: Ctrl clicks pick several welds; the menu of one of them suppresses, hides and deletes them
/// all in one step each, a symbol's menu deletes the symbols only (Add Symbol brings them back),
/// and a menu on a weld outside the picks acts on it alone.
#[test]
fn a_weld_menu_acts_on_every_picked_weld() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    // the menu is built before it runs: `run_item` needs the app mutably
    let run = |app: &mut SolveApp, target: Target, label: &str| {
        let item = find(&context_menu::items(app, &target), label);
        context_menu::run_item(app, &item, pos2(0.0, 0.0));
    };
    crate::browser::pick_weld(&mut app, ids[0], false);
    crate::browser::pick_weld(&mut app, ids[2], true);
    assert_eq!(crate::browser::selected_welds(&app), [ids[0], ids[2]]);
    let flags = |app: &SolveApp| app.session.doc.welds.iter().map(|w| (w.suppressed, w.symbol_deleted)).collect::<Vec<_>>();
    run(&mut app, Target::Weld { id: ids[2] }, "Suppress");
    assert_eq!(flags(&app), [(true, false), (false, false), (true, false)]);
    run(&mut app, Target::Weld { id: ids[0] }, "Unsuppress");
    run(&mut app, Target::Weld { id: ids[0] }, "Show/Hide");
    assert!(app.session.weld_hidden(ids[0]) && !app.session.weld_hidden(ids[1]) && app.session.weld_hidden(ids[2]));
    run(&mut app, Target::WeldSymbol { id: ids[2] }, "Delete");
    assert_eq!(flags(&app), [(false, true), (false, false), (false, true)], "the symbols go, the welds stay");
    run(&mut app, Target::Weld { id: ids[0] }, &crate::i18n::tr_dyn("ui.weld.add_symbol"));
    assert_eq!(flags(&app), [(false, false); 3]);
    run(&mut app, Target::Weld { id: ids[1] }, "Delete");
    assert_eq!(app.session.doc.welds.iter().map(|w| w.id).collect::<Vec<_>>(), [ids[0], ids[2]], "only the weld the menu was opened on");
}

/// Convert Welds to Bodies and Weld Symbol Look picked in the command search act on the selected
/// weld; with none selected they say so and change nothing.
#[test]
fn weld_commands_from_search_act_on_the_selected_weld_only() {
    crate::i18n::install();
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    app.run("weld.symbol.look", json!({"look": {"font_size": 20}})).unwrap();
    crate::browser::let_go_of_welds(&mut app);
    let steps = app.session.undo.len();
    for command in ["weld.to_bodies", "weld.symbol.look"] {
        app.status = None;
        app.start(command);
        let (text, _, error) = app.status.clone().expect("it says why nothing happens");
        assert!(error && text == crate::i18n::tr_dyn("ui.weld.select_first"), "{command}: {text}");
    }
    assert_eq!(app.session.undo.len(), steps, "nothing changed");
    assert!(app.session.converted_welds().is_empty() && app.session.doc.weld_symbol_look.is_some());
    crate::browser::pick_weld(&mut app, ids[1], false);
    app.start("weld.to_bodies");
    let converted = app.session.converted_welds();
    assert!(converted.contains(&ids[1]) && !converted.contains(&ids[0]), "the selected one alone");
    crate::browser::pick_weld(&mut app, ids[0], false);
    app.start("weld.symbol.look");
    assert!(matches!(app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Weld(state)) if state.editing == Some(ids[0])));
    assert!(app.session.doc.weld_symbol_look.is_some(), "the design's look stays");
}

/// W66: a weld converted to a body has no bead of its own: Next Weld frames that body, and leaves the
/// view where it is while the body is hidden.
#[test]
fn next_weld_frames_the_body_a_weld_was_converted_to() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let made = app.run("weld.to_bodies", json!({"ids": [ids[1]]})).unwrap();
    let body = made["converted"][0]["body"].as_str().unwrap().to_string();
    crate::browser::pick_weld(&mut app, ids[0], false);
    app.pending_fit = None;
    app.start("weld.next");
    assert_eq!(crate::browser::selected_welds(&app), [ids[1]]);
    // T joint 1 runs along y from 80 to 120, so the body made of its bead is centred on 100
    let framed = app.pending_fit.as_ref().expect("the body is framed").1.center();
    assert!((framed.y - 100.0).abs() < 1.0, "{framed:?}");
    app.run("browser.visibility", json!({"items": [body], "visible": false})).unwrap();
    crate::browser::pick_weld(&mut app, ids[0], false);
    app.pending_fit = None;
    app.start("weld.next");
    assert_eq!(crate::browser::selected_welds(&app), [ids[1]]);
    assert!(app.pending_fit.is_none(), "a hidden body is not framed");
}

/// W66: a failed weld that has no bead: Next Weld frames the edge or face picked for it. With the picked part or the
/// weld hidden, the weld suppressed or put aside with its base, in an exploded view, and with the picked part gone, the
/// weld is selected, the view stays and nothing is told as an error.
#[test]
fn next_weld_frames_the_picks_of_a_failed_weld() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let world = app.session.world_state().unwrap();
    let [web, base] = ["Web1", "Base1"].map(|name| world.body(name).unwrap().feature);
    // the web of T joint 1 is set 15 mm up, off its base, and the design opened so: no last good bead
    let lift = |app: &mut SolveApp, z: i32| app.run("timeline.edit", json!({"feature": web, "set": {"corner": [-4, 80, z]}})).unwrap();
    lift(&mut app, 15);
    let doc = (*app.session.doc).clone();
    app.session = Session::new(doc);
    let framed = |app: &mut SolveApp| {
        crate::browser::pick_weld(app, ids[0], false);
        app.pending_fit = None;
        app.start("weld.next");
        assert_eq!(crate::browser::selected_welds(app), [ids[1]]);
        assert!(app.status.as_ref().is_some_and(|s| !s.2), "{:?}", app.status);
        app.pending_fit.as_ref().map(|fit| fit.1.center())
    };
    // the web's foot on its +x side (x = 4) runs along y from 80 to 120, now at z = 15
    let at = framed(&mut app).expect("the picked edge is framed");
    assert!(app.session.weld_problem(ids[1]).is_some() && app.session.weld_bead_names(&[ids[1]]).is_empty());
    assert!((at.x - 4.0).abs() < 1e-3 && (at.y - 100.0).abs() < 1e-3 && (at.z - 15.0).abs() < 1e-3, "{at:?}");

    for on in [false, true] {
        app.run("browser.visibility", json!({"items": ["Web1"], "visible": on})).unwrap();
        assert_eq!(framed(&mut app).is_some(), on, "the web shown: {on}");
    }
    for on in [false, true] {
        app.run("weld.suppress", json!({"ids": [ids[1]], "suppressed": !on})).unwrap();
        assert_eq!(framed(&mut app).is_some(), on, "the weld not suppressed: {on}");
    }
    for on in [false, true] {
        crate::browser::set_welds_shown(&mut app, "welds", &[ids[1]], on);
        assert_eq!(framed(&mut app).is_some(), on, "the weld's eye: {on}");
    }
    // no part moves: that the view is an exploded one is enough
    app.session.exploded.insert(0, solidcraft_engine::doc::IDENTITY);
    assert!(framed(&mut app).is_none(), "an exploded view shows no welds");
    app.session.exploded.clear();
    app.run("timeline.delete", json!({"feature": web})).unwrap();
    assert!(framed(&mut app).is_none(), "the picked part is gone");
    app.run("edit.undo", json!({})).unwrap();
    assert!(framed(&mut app).is_some());

    // back on its base the weld builds; the base suppressed, it is put aside, though its picked web still shows
    lift(&mut app, 0);
    assert!(framed(&mut app).is_some() && app.session.weld_problem(ids[1]).is_none());
    app.run("timeline.suppress", json!({"feature": base, "suppressed": true})).unwrap();
    assert!(framed(&mut app).is_none(), "put aside with its base");
    assert!(app.session.weld_put_aside(ids[1]).is_some() && app.body_visible("Web1"));
}

/// W66: Next Weld and Previous Weld in a weld's menu step from the weld it was opened on, also where several are
/// picked, and frame the one they select; with one weld in the design there is none to step to.
#[test]
fn a_welds_menu_steps_to_the_next_and_previous_weld() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let mut ids = vec![crate::dialogs_weld::tests::tee_weld(&mut app, 0)];
    for label in ["Next Weld", "Previous Weld"] {
        assert!(!find(&context_menu::items(&app, &Target::Weld { id: ids[0] }), label).enabled, "{label}");
    }
    ids.extend((1..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)));
    // the first and the last picked, the last one last
    crate::browser::pick_weld(&mut app, ids[0], false);
    crate::browser::pick_weld(&mut app, ids[2], true);
    for (from, label, to) in [(0, "Next Weld", 1), (1, "Next Weld", 2), (2, "Previous Weld", 1)] {
        app.pending_fit = None;
        act(&mut app, &Target::Weld { id: ids[from] }, label);
        assert_eq!(crate::browser::selected_welds(&app), [ids[to]], "{label} from {from}");
        // T joint n runs along y from 100 n - 20 to 100 n + 20, so its bead is centred on 100 n
        let framed = app.pending_fit.as_ref().expect("the bead is framed").1.center();
        assert!((framed.y - 100.0 * to as f64).abs() < 1.0, "{label} from {from}: {framed:?}");
    }
}

/// W66: Next Weld and Previous Weld go round the welds from the selected one and frame the bead
/// of the one they select; a suppressed one leaves the view, and with a dialog open nothing is picked.
#[test]
fn next_and_previous_weld_select_and_frame_each_weld_in_turn() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    // nothing selected: the first; then on, back past the first to the last, and on to the first
    for (command, want) in [("weld.next", 0), ("weld.next", 1), ("weld.previous", 0), ("weld.previous", 2), ("weld.next", 0)] {
        app.start(command);
        assert_eq!(crate::browser::selected_welds(&app), [ids[want]], "{command}");
        // T joint n runs along y from 100 n - 20 to 100 n + 20, so its bead is centred on 100 n
        let framed = app.pending_fit.as_ref().expect("the bead is framed").1.center();
        assert!((framed.y - 100.0 * want as f64).abs() < 1.0, "{command}: {framed:?}");
    }
    app.run("weld.suppress", json!({"ids": [ids[1]], "suppressed": true})).unwrap();
    app.pending_fit = None;
    app.start("weld.next");
    assert_eq!(crate::browser::selected_welds(&app), [ids[1]]);
    assert!(app.pending_fit.is_none(), "no bead to frame");
    app.start("weld.create");
    assert!(app.dialog.is_some());
    let before = app.tree.selected_weld;
    app.start("weld.next");
    assert!(app.dialog.is_some());
    assert_eq!(app.tree.selected_weld, before, "the open panel keeps its picks");
}

/// W64: Isolate on a weld hides the other welds' beads and no part. Exit Isolation shows them again, but for the one
/// hidden by its eye before, and leaves a part hidden meanwhile as it is. Isolate's key does the same for the
/// picked welds, one undo step.
#[test]
fn isolate_on_a_weld_hides_the_other_beads_alone() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let hidden = |app: &SolveApp| ids.iter().map(|id| app.session.weld_hidden(*id)).collect::<Vec<_>>();
    crate::browser::set_welds_shown(&mut app, "welds", &[ids[2]], false);
    let first = Target::Weld { id: ids[0] };
    act(&mut app, &first, "Isolate");
    assert_eq!(hidden(&app), [false, true, true]);
    assert!(app.session.visibility.hidden_bodies.is_empty(), "every part stays");
    let labels = |app: &SolveApp, t: &Target| context_menu::items(app, t).iter().map(|i| i.label.clone()).collect::<Vec<_>>();
    let offered = |app: &SolveApp, t: &Target| ["Isolate", "Exit Isolation"].map(|label| labels(app, t).iter().any(|l| l == label));
    assert_eq!(offered(&app, &first), [false, true], "the weld alone in view can only be let go");
    assert_eq!(offered(&app, &Target::Weld { id: ids[1] }), [true, true]);
    app.run("browser.visibility", json!({"items": ["Web1"], "visible": false})).unwrap();
    act(&mut app, &first, "Exit Isolation");
    assert_eq!(hidden(&app), [false, false, true], "the third was hidden before");
    assert_eq!(app.session.visibility.hidden_bodies, ["Web1"]);

    crate::browser::pick_weld(&mut app, ids[1], false);
    crate::browser::pick_weld(&mut app, ids[2], true);
    assert!(crate::modules::view_navigation::can_isolate(&app), "the navigation bar's button is live too");
    app.start("browser.isolate");
    assert_eq!(hidden(&app), [true, false, false]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(hidden(&app), [false, false, true]);
    assert!(app.session.visibility.before_isolate.is_none());
}

/// N7: a weld isolated, then a body: the other parts are hidden too, and one Exit Isolation shows every part and every bead again,
/// but for the bead and the part hidden before either.
#[test]
fn a_body_isolated_after_a_weld_leaves_with_it_in_one_step_n7() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let hidden = |app: &SolveApp| ids.iter().map(|id| app.session.weld_hidden(*id)).collect::<Vec<_>>();
    crate::browser::set_welds_shown(&mut app, "welds", &[ids[2]], false);
    app.run("browser.visibility", json!({"items": ["Base2"], "visible": false})).unwrap();
    let first = Target::Weld { id: ids[0] };
    act(&mut app, &first, "Isolate");
    app.run("browser.visibility", json!({"items": ["Web1"], "visible": true, "isolate": true})).unwrap();
    let parts = |app: &SolveApp| ["Base0", "Web1", "Base2"].map(|name| app.session.visibility.hidden_bodies.iter().any(|own| own == name));
    assert_eq!(parts(&app), [true, false, true]);
    act(&mut app, &Target::Viewport, "Exit Isolation");
    assert_eq!((parts(&app), hidden(&app)), ([false, false, true], vec![false, false, true]));
    assert!(app.session.visibility.before_isolate.is_none());
}

/// W64: a weld that is bodies now has no bead for Isolate to hide: its row stays as it is and the status pill, which
/// counts the one bead hidden, leaves it out.
#[test]
fn isolate_on_a_weld_leaves_a_converted_one_alone() {
    use solidcraft_engine::status_items::{StatusId, StatusSetting};
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    app.run("weld.to_bodies", json!({"ids": [ids[2]]})).unwrap();
    act(&mut app, &Target::Weld { id: ids[0] }, "Isolate");
    assert_eq!(ids.iter().map(|id| app.session.weld_hidden(*id)).collect::<Vec<_>>(), [false, true, false]);
    let pill = app.session.status_items().into_iter().find(|item| item.id == StatusId::Isolate).map(|item| item.setting);
    assert_eq!(pill, Some(StatusSetting::Isolate { hidden: 1 }));
    let menu = context_menu::items(&app, &Target::Weld { id: ids[0] });
    assert!(menu.iter().all(|i| i.label != "Isolate"), "its bead alone shows: only Exit Isolation is left");
}

/// W64: a design saved while a weld is isolated opens with the other beads hidden and no Isolate in effect: Exit
/// Isolation in the empty space's menu shows them.
#[test]
fn a_design_saved_with_a_weld_isolated_can_leave_it() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    act(&mut app, &Target::Weld { id: ids[0] }, "Isolate");
    // as opened: the hidden beads are saved, the Isolate is not
    app.session.visibility.before_isolate = None;
    app.session.clear_selection();
    let exit = |app: &SolveApp| find(&context_menu::items(app, &Target::Viewport), "Exit Isolation").enabled;
    assert!(app.session.weld_hidden(ids[1]) && exit(&app));
    act(&mut app, &Target::Viewport, "Exit Isolation");
    assert!(!app.session.weld_hidden(ids[1]) && !exit(&app));
}

/// W64: the Welds folder's eye, closed before Isolate on a weld, opens for it and is closed again by Exit Isolation.
#[test]
fn exit_isolation_closes_the_welds_folder_s_eye_again() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    app.session.set_welds_folder_hidden(true);
    let first = Target::Weld { id: ids[0] };
    act(&mut app, &first, "Isolate");
    assert!(!app.session.welds_folder_hidden());
    act(&mut app, &first, "Exit Isolation");
    assert!(app.session.welds_folder_hidden() && !app.session.weld_hidden(ids[1]));
}

/// W124: V hides what the weld was picked by, its bead or its symbol, and shows it again; each
/// one's menu also names the other; a right-click on a bead in the view opens its weld's menu; and
/// undo brings a hidden bead or symbol back.
#[test]
fn v_and_the_menus_hide_a_welds_bead_or_its_symbol() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let id = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    // (bead hidden, symbol hidden)
    let hidden = |app: &SolveApp| (app.session.weld_hidden(id), app.session.visibility.hidden_weld_symbols.contains(&id));
    for (symbol, after) in [(false, (true, false)), (true, (false, true))] {
        crate::browser::right_click_weld(&mut app, id, symbol);
        context_menu::toggle_visibility(&mut app);
        assert_eq!(hidden(&app), after, "V, picked by its symbol: {symbol}");
        context_menu::toggle_visibility(&mut app);
        assert_eq!(hidden(&app), (false, false), "V again");
        context_menu::toggle_visibility(&mut app);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(hidden(&app), (false, false), "undone");
    }
    let (bead, sign) = (Target::Weld { id }, Target::WeldSymbol { id });
    for (target, label, after) in [
        (&bead, "Hide Symbol", (false, true)),
        (&bead, "Show Symbol", (false, false)),
        (&sign, "Hide Bead", (true, false)),
        (&sign, "Show Bead", (false, false)),
        (&sign, "Show/Hide", (false, true)),
        (&sign, "Show/Hide", (false, false)),
    ] {
        let item = find(&context_menu::items(&app, target), label);
        context_menu::run_item(&mut app, &item, pos2(0.0, 0.0));
        assert_eq!(hidden(&app), after, "{label} on {target:?}");
    }
    assert!(!app.session.weld_beads().is_empty(), "the bead is built");
    let body = app.session.weld_bead_names(&[id])[0].clone();
    app.viewport.hover = Some(Hit::Face { body, index: 0, point: Vec3::new(9.0, 9.0, 9.0) });
    context_menu::open(&mut app, pos2(400.0, 300.0), Default::default());
    assert_eq!(app.menu.target, bead, "a right-click on the bead in the view");
}

/// A right-click on a bead in the view opens the menu of its weld's row, with Select Other for what
/// lies behind the bead, which puts back the selection the click replaced; a right-click on a part
/// opens the view's own menu.
#[test]
fn a_beads_menu_in_the_view_is_its_rows_with_select_other() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let id = crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let labels = |app: &SolveApp| -> Vec<String> {
        context_menu::items(app, &app.menu.target).iter().map(|i| i.label.to_string()).filter(|l| !l.is_empty()).collect()
    };
    app.run("select.set", json!({"items": [{"type": "body", "name": "Base0"}]})).unwrap();
    let before = app.session.selection.clone();
    assert_eq!(before.len(), 1);
    let (at, point) = (pos2(400.0, 300.0), Vec3::new(9.0, 9.0, 9.0));
    assert!(!app.session.weld_beads().is_empty(), "the bead is built");
    let body = app.session.weld_bead_names(&[id])[0].clone();
    app.viewport.hover = Some(Hit::Face { body, index: 0, point });
    context_menu::open(&mut app, at, Default::default());
    assert_eq!(app.menu.target, Target::Weld { id });
    assert_eq!(crate::browser::selected_welds(&app), [id]);
    let in_view = labels(&app);
    context_menu::restore_picked(&mut app, at);
    assert_eq!(app.session.selection, before, "Select Other starts from what was selected");
    context_menu::open_for(&mut app, pos2(20.0, 20.0), Target::Weld { id });
    let row = labels(&app);
    for offered in ["Edit Weld", "Suppress", "Delete"] {
        assert!(row.iter().any(|l| l == offered), "{offered}: {row:?}");
    }
    assert_eq!(in_view[0], "Select Other…");
    assert_eq!(in_view[1..], row[..]);
    app.viewport.hover = Some(Hit::Face { body: "Base0".into(), index: 0, point });
    context_menu::open(&mut app, at, Default::default());
    assert_eq!(app.menu.target, Target::Viewport);
}

/// Select Other starts from what was picked in the Browser as well, whether the right-click fell on
/// a bead or on a part: two welds picked there, then a component.
#[test]
fn select_other_starts_from_what_was_picked_in_the_browser() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids = [0, 1, 2].map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n));
    assert!(!app.session.weld_beads().is_empty(), "the beads are built");
    let bead = app.session.weld_bead_names(&[ids[2]])[0].clone();
    let at = pos2(400.0, 300.0);
    let right_click = |app: &mut SolveApp, body: &str| {
        app.viewport.hover = Some(Hit::Face { body: body.into(), index: 0, point: Vec3::new(9.0, 9.0, 9.0) });
        context_menu::open(app, at, Default::default());
    };
    crate::browser::set_picked_welds(&mut app, vec![ids[0], ids[1]], ids[1]);
    for body in [bead.as_str(), "Base0"] {
        right_click(&mut app, body);
        assert_ne!(crate::browser::selected_welds(&app), ids[..2], "{body}: the click picks what it is on");
        context_menu::restore_picked(&mut app, at);
        assert_eq!(crate::browser::selected_welds(&app), ids[..2], "{body}");
    }
    app.tree.picked_components = vec![7];
    right_click(&mut app, &bead);
    assert!(app.tree.picked_components.is_empty());
    context_menu::restore_picked(&mut app, at);
    assert_eq!(app.tree.picked_components, [7]);
    assert!(crate::browser::selected_welds(&app).is_empty());
}

/// W64: the Welds folder grouped by process and by review mark, one grouping at a time, each off again by the item
/// that is ticked.
#[test]
fn the_welds_folder_groups_by_process_and_by_review_mark_w940() {
    use crate::browser::{WeldGroupsBy, weld_group_label, welds_grouped_by};
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..2).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    app.run("weld.review", json!({"ids": [ids[1]], "review": "checked"})).unwrap();
    let doc = app.session.doc_mut();
    doc.welds[0].settings.process = Some("135".into());
    doc.welds[1].settings.process = None;
    let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
    let labels = |app: &SolveApp| app.session.doc.welds.iter().map(|w| weld_group_label(app, "welds", w)).collect::<Vec<_>>();
    let text = crate::i18n::tr_dyn;
    let (by_process, by_review) = (text("ui.weld.group_by_process"), text("ui.weld.group_by_review"));
    act(&mut app, &folder, &by_process);
    assert_eq!(welds_grouped_by(&app, "welds"), Some(WeldGroupsBy::Process));
    let names = crate::weld_panel::processes_of("fillet");
    let mag = names.iter().find(|(number, _)| *number == "135").unwrap().1;
    assert_eq!(labels(&app), [mag.to_owned(), text("ui.weld.process_group.none")]);
    act(&mut app, &folder, &by_review);
    assert_eq!(labels(&app), [text("ui.weld.review_group.none"), text("ui.weld.review.checked")]);
    let ticked: Vec<bool> = context_menu::items(&app, &folder).iter().filter(|i| i.id == "ui.weldsByKind").map(|i| i.checked == Some(true)).collect();
    assert_eq!(ticked, [false, false, true]);
    act(&mut app, &folder, &by_review);
    assert_eq!(welds_grouped_by(&app, "welds"), None, "the user's groups again");
}

/// W64: the Welds folder's menu lists the welds by status, the ones that do not build first, or by type and size: one
/// of the two at a time.
#[test]
fn the_welds_folder_lists_the_failed_welds_first() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let listed = |app: &SolveApp| {
        app.session.with_weld_beads(app.session.world_state().unwrap());
        crate::browser::welds_by_status(app, &ids, &app.session.converted_welds())
    };
    assert_eq!(listed(&app), [("Built".to_owned(), ids.clone())]);
    // the part one was picked on goes, another weld is suppressed
    app.run("selection.delete", json!({"items": [{"type": "body", "name": "Web1"}]})).unwrap();
    app.run("weld.suppress", json!({"ids": [ids[0]], "suppressed": true})).unwrap();
    let groups = [("Failed", ids[1]), ("Built", ids[2]), ("Suppressed", ids[0])].map(|(name, id)| (name.to_owned(), vec![id]));
    assert_eq!(listed(&app), groups);
    // the part the third was picked on is suppressed: the weld is hidden with it (w529), not failed
    let web = app.session.world_state().unwrap().body("Web2").unwrap().feature;
    app.run("timeline.suppress", json!({"feature": web, "suppressed": true})).unwrap();
    assert_eq!(listed(&app), [("Failed".to_owned(), vec![ids[1]]), ("Suppressed".to_owned(), vec![ids[0], ids[2]])]);

    let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
    let views = |app: &SolveApp| (app.tree.welds_by_status, app.tree.weld_kind_folders.contains("welds"));
    let status = crate::i18n::tr_dyn("ui.weld.group_by_status");
    for (label, after) in [(status.as_str(), (true, false)), ("Group by Type and Size", (false, true)), (status.as_str(), (true, false))] {
        act(&mut app, &folder, label);
        assert_eq!(views(&app), after, "{label}");
    }
    act(&mut app, &folder, &status);
    assert_eq!(views(&app), (false, false), "the user's groups again");
    let symbols = Target::Folder { component: 0, folder: "weld_symbols".into(), scope: "c0".into() };
    assert!(context_menu::items(&app, &symbols).iter().all(|i| i.id != "ui.weldsByStatus"), "symbols have no status");
}

/// W64: a weld on a sheet unfolded flat is hidden until the refold (WS1) and did not fail: it stays under Built, though
/// its lug stands off the flange, which lies down in the flat.
#[test]
fn a_weld_on_a_sheet_unfolded_flat_is_not_listed_as_failed() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let s = &mut app.session;
    // a tray 120 x 90 of 2 mm sheet with a 30 mm flange up along y = 0
    for (command, params) in [
        ("sheet.manage_rules", json!({"name":"S2","thickness":"2 mm","k_factor":0.5,"bend_radius":"2 mm","active":true})),
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 90]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch": "Base"})),
        ("sheet.flange", json!({"edges":[[60,0,2]],"height":"30 mm","angle":"90 deg"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let tray = s.model.state().bodies[0].name.clone();
    // a lug on the flange's outer face, its foot's top edge at z 21, clear of the bend
    let y = s.world_state().unwrap().body(&tray).unwrap().body.exact_bounds().unwrap().min.y;
    let lug = json!({"corner":[40,y - 20.0,15],"length":30,"width":20,"height":6,"operation":"new","touching":"separate","body_name":"Lug"});
    s.execute("solid.box", &lug).unwrap();
    let foot = s.world_state().unwrap().body("Lug").unwrap().body.nearest_edge([55.0, y, 21.0].into(), 1e-6).unwrap().unwrap().0;
    let line = json!([{"body":"Lug","index":foot,"edge":[55.0, y, 21.0]}]);
    s.execute("weld.create", &json!({"weld_type":"fillet","size":{"z":2},"picks":{"line":line}})).unwrap();
    let id = s.doc.welds[0].id;
    let listed = |app: &SolveApp| {
        app.session.with_weld_beads(app.session.world_state().unwrap());
        crate::browser::welds_by_status(app, &[id], &app.session.converted_welds())
    };
    assert_eq!(listed(&app), [("Built".to_owned(), vec![id])]);
    app.session.execute("sheet.unfold", &json!({"body": tray})).unwrap();
    assert_eq!(listed(&app), [("Built".to_owned(), vec![id])]);
    assert!(app.session.weld_shows_last_good(id), "it does not build in the flat, or this tests nothing");
}

/// W41: New Group on picked welds groups them in the Welds folder, a symbol's menu groups the
/// symbols apart; a weld group's menu has no Show/Hide (its eye is its welds'); the folder's menu
/// lists the welds by type and size and back, and a weld's kind reads "Fillet a4".
#[test]
fn picked_welds_go_into_a_new_group_and_the_folder_lists_them_by_kind() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let ids: Vec<u64> = (0..3).map(|n| crate::dialogs_weld::tests::tee_weld(&mut app, n)).collect();
    let run = |app: &mut SolveApp, target: Target, label: &str| {
        let item = find(&context_menu::items(app, &target), label);
        context_menu::run_item(app, &item, pos2(0.0, 0.0));
    };
    crate::browser::pick_weld(&mut app, ids[0], false);
    crate::browser::pick_weld(&mut app, ids[2], true);
    run(&mut app, Target::Weld { id: ids[0] }, "New Group");
    run(&mut app, Target::WeldSymbol { id: ids[1] }, "New Group");
    let groups: Vec<(&str, Vec<String>)> =
        app.session.doc.browser_groups.iter().map(|g| (g.folder.as_str(), g.item_keys().map(str::to_string).collect())).collect();
    assert_eq!(groups, [("welds", vec![ids[0].to_string(), ids[2].to_string()]), ("weld_symbols", vec![ids[1].to_string()])]);
    let group = Target::Group { id: app.session.doc.browser_groups[0].id, scope: "c0".into() };
    assert!(context_menu::items(&app, &group).iter().all(|i| i.id != "ui.folderVisible"), "a weld group shows by its eye");
    assert_eq!(context_menu::check_target(&app, &group), Ok(()));
    let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
    assert_eq!(context_menu::check_target(&app, &folder), Ok(()));
    run(&mut app, folder.clone(), "Group by Type and Size");
    assert!(app.tree.weld_kind_folders.contains("welds") && !app.tree.weld_kind_folders.contains("weld_symbols"));
    run(&mut app, folder, "Group by Type and Size");
    assert!(app.tree.weld_kind_folders.is_empty());
    let mut w = app.session.doc.welds[0].clone();
    let fillet = crate::i18n::tr_dyn("ui.weld.type.fillet");
    w.settings.size.clear();
    assert_eq!(crate::browser::weld_kind_label(&w), fillet);
    w.settings.size.insert("a".into(), 4.0);
    w.settings.size.insert("z".into(), 5.7);
    assert_eq!(crate::browser::weld_kind_label(&w), format!("{fillet} a4"));
    // W62: a weld with its own other side names both sizes
    let mut other = solidcraft_engine::doc::weld::WeldOtherSide::of(&w.settings);
    other.size = [("a".to_owned(), 3.0)].into_iter().collect();
    (w.settings.both_sides, w.settings.other_side) = (true, Some(other));
    assert_eq!(crate::browser::weld_kind_label(&w), format!("{fillet} a4 + {fillet} a3"));
}

#[test]
fn appearance_submenu_swatches_apply_to_the_clicked_body_and_keep_library_action() {
    let mut app = sample_app();
    let name = body(&app);
    let rows = context_menu::items(&app, &Target::Body { name: name.clone() });
    let appearance = find(&rows, "Appearance");
    assert_eq!(appearance.children[0].id, "ui.appearance");
    assert_eq!(appearance.children[0].params, appearance.params);
    let swatch = appearance.children.iter().find(|row| row.swatch.is_some()).unwrap();
    context_menu::run_item(&mut app, swatch, pos2(0.0, 0.0));
    assert_eq!(app.session.doc.appearances.bodies[&name].color, swatch.swatch.unwrap());
}

/// The A key opens the Appearance editor, so the quick looks and Remove override show no key.
#[test]
fn appearance_quick_choices_show_no_shortcut() {
    let app = sample_app();
    let appearance = find(&context_menu::items(&app, &Target::Body { name: body(&app) }), "Appearance");
    assert_eq!(appearance.children[0].shortcut, "A");
    let quick: Vec<_> = appearance.children.iter().filter(|row| row.id == "appearance.assign").collect();
    assert!(quick.len() > 1, "quick looks and Remove override expected");
    for row in quick {
        assert_eq!(row.shortcut, "", "{}", row.label);
    }
}

fn appearance_selection_app() -> SolveApp {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("One", 0), ("Two", 20), ("Other", 40)] {
        app.run("solid.box", json!({"body_name":name,"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new"})).unwrap();
    }
    app.run("appearance.assign", json!({"bodies":["One","Two","Other"],"color":"#245cb4"})).unwrap();
    app.run("select.set", json!({"items":[{"type":"body","name":"One"},{"type":"body","name":"Two"}]})).unwrap();
    app
}

/// #7935: a selected browser row's swatches and Remove override act on the selected bodies;
/// a row outside the selection still acts only on that row. Each action is one undo step.
#[test]
fn appearance_browser_selection_assigns_and_removes_overrides_together() {
    for (clicked, expected) in [("One", vec!["One", "Two"]), ("Two", vec!["One", "Two"]), ("Other", vec!["Other"])] {
        let mut app = appearance_selection_app();
        let target = Target::Body { name: clicked.into() };
        let appearance = find(&context_menu::items(&app, &target), "Appearance");
        let swatch = find(&appearance.children, "Paint - Red");
        let original = app.session.doc.clone();
        let undo = app.session.undo.len();
        context_menu::run_item(&mut app, &swatch, pos2(0.0, 0.0));
        assert_eq!(app.session.undo.len(), undo + 1);
        for name in ["One", "Two", "Other"] {
            let color = if expected.contains(&name) { [196, 40, 36] } else { [36, 92, 180] };
            assert_eq!(app.session.doc.appearances.bodies[name].color, color, "clicked {clicked}, body {name}");
        }
        let assigned = app.session.doc.clone();
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.doc, original);
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.doc, assigned);

        let remove = find(&appearance.children, "Remove override");
        context_menu::run_item(&mut app, &remove, pos2(0.0, 0.0));
        assert_eq!(app.session.undo.len(), undo + 2);
        for name in ["One", "Two", "Other"] {
            assert_eq!(app.session.doc.appearances.bodies.contains_key(name), !expected.contains(&name), "clicked {clicked}, body {name}");
        }
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.doc, assigned);
    }
}

#[test]
fn appearance_browser_selection_reaches_the_editor_without_other_bodies() {
    for (clicked, expected) in [("Two", vec!["One", "Two"]), ("Other", vec!["Other"])] {
        let mut app = appearance_selection_app();
        // A face in the selection must not turn its whole body into another appearance target.
        app.session.selection.push(solidcraft_engine::Sel::Face { body: "Other".into(), index: 0, point: Vec3::ZERO });
        let appearance = find(&context_menu::items(&app, &Target::Body { name: clicked.into() }), "Appearance");
        assert_eq!(appearance.children[0].params, appearance.params, "the library entry and parent use the same targets");
        context_menu::run_item(&mut app, &appearance, pos2(0.0, 0.0));
        let mut dialog = app.dialog.clone().expect("the Appearance editor opens");
        let crate::dialogs::Kind::Appearance(state) = &mut dialog.kind else { panic!("Appearance editor expected") };
        state.color = [196, 40, 36];
        let targets: Vec<_> = expected.iter().map(|name| solidcraft_engine::Sel::Body { name: (*name).into() }).collect();
        assert_eq!(dialog.inputs[0].items, targets);
        for (command, params) in crate::dialogs::apply_commands(&app, &dialog).unwrap() {
            app.run(&command, params).unwrap();
        }
        for name in ["One", "Two", "Other"] {
            let color = if expected.contains(&name) { [196, 40, 36] } else { [36, 92, 180] };
            assert_eq!(app.session.doc.appearances.bodies[name].color, color, "clicked {clicked}, body {name}");
        }
    }
}

/// #26303 and #12746: a selected Browser row acts on all selected bodies, and a row
/// outside the selection acts only on itself.
#[test]
fn a_browser_body_menu_keeps_every_selected_body() {
    let names = ["One", "Two", "Other"];
    for (selection, clicked, expected) in [(&names[..], "Two", &names[..]), (&names[..2], "Other", &names[2..])] {
        let mut app = appearance_selection_app();
        let selected: Vec<_> = selection.iter().map(|name| json!({"type": "body", "name": name})).collect();
        app.run("select.set", json!({"items": selected})).unwrap();
        let row = Target::Body { name: clicked.into() };

        act(&mut app, &row, "Move/Copy");
        let dialog = app.dialog.take().expect("Move/Copy opens");
        let moved = crate::dialogs_move::params(&app, &dialog).unwrap();
        assert_eq!(moved["bodies"], json!(expected), "Move/Copy on {clicked}");

        app.run("select.set", json!({"items": selected})).unwrap();
        act(&mut app, &row, "Create Components from Bodies");
        let listed = app.run("component.list", json!({})).unwrap();
        let components = listed["components"].as_array().unwrap();
        assert_eq!(components.len(), expected.len() + 1, "one component per target plus the root");
        for name in expected {
            assert!(components.iter().any(|c| c["id"] != 0 && c["bodies"] == json!([name])), "missing component for {name}");
        }
        let root = components.iter().find(|c| c["id"] == 0).unwrap();
        let remaining: Vec<_> = names.iter().filter(|name| !expected.contains(name)).collect();
        assert_eq!(root["bodies"], json!(remaining));
    }
}

/// Physical Material, Properties and Lock on a selected Browser row act on all selected bodies,
/// as the row's Appearance and Move/Copy do; a row outside the selection acts only on itself.
#[test]
fn a_browser_body_menu_material_properties_and_lock_take_every_selected_body() {
    for (clicked, expected) in [("Two", vec!["One", "Two"]), ("Other", vec!["Other"])] {
        let mut app = appearance_selection_app(); // One and Two are selected.
        let row = Target::Body { name: clicked.into() };
        let items = context_menu::items(&app, &row);
        for label in ["Physical Material", "Properties", "Lock"] {
            assert_eq!(find(&items, label).params.unwrap()["bodies"], json!(expected), "{label} on {clicked}");
        }
        act(&mut app, &row, "Lock");
        assert_eq!(app.session.visibility.locked_bodies, expected);
    }
    // With one of the two locked, the row locks the other too; then it unlocks both.
    let mut app = appearance_selection_app();
    app.session.visibility.locked_bodies.push("One".into());
    let row = Target::Body { name: "One".into() };
    act(&mut app, &row, "Lock");
    assert_eq!(app.session.visibility.locked_bodies, ["One", "Two"]);
    act(&mut app, &row, "Unlock");
    assert!(app.session.visibility.locked_bodies.is_empty());
}

#[test]
fn a_browser_move_cannot_include_a_locked_sibling() {
    let mut app = appearance_selection_app(); // One and Two are selected.
    app.session.visibility.locked_bodies.push("One".into());
    let can_move = |name: &str| find(&context_menu::items(&app, &Target::Body { name: name.into() }), "Move/Copy").enabled;
    assert!(!can_move("One"));
    assert!(!can_move("Two"));
    assert!(can_move("Other"));
}

/// Runs the Delete of `row`'s Browser menu as a click on it does, through its check and, when
/// asked, its confirmation.
fn delete_from_menu(h: &mut crate::scenario::Harness, row: &Target) {
    // By id: the label counts the items when several go.
    let item = context_menu::items(&h.app, row).into_iter().find(|i| i.id == "ui.delete").unwrap_or_else(|| panic!("no Delete on {row:?}"));
    assert!(item.enabled, "Delete on {row:?}");
    context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
    for _ in 0..40 {
        if h.app.menu.confirm.is_some() {
            crate::delete::confirm(&mut h.app, true);
        }
        h.frames(1);
    }
}

fn shown_bodies(app: &SolveApp, names: &[&str]) -> Vec<String> {
    let world = crate::open_meshing::session_world(&app.session);
    names.iter().filter(|name| world.body(name).is_some()).map(|name| name.to_string()).collect()
}

/// A design with the bodies One, Two, Other and Free and a sketch, Base.
fn bodies_and_sketch() -> (crate::scenario::Harness, u64) {
    let mut h = crate::scenario::Harness::new();
    for (name, x) in [("One", 0), ("Two", 20), ("Other", 40), ("Free", 60)] {
        h.app.run("solid.box", json!({"body_name":name,"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new"})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, -40], "p1": [20, -20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Base").map(|f| f.id).unwrap();
    h.frames(2);
    (h, sketch)
}

/// #29449: Delete on a selected Browser body deletes what the Del key deletes: every selected
/// body, a selected sketch with them, and not a locked body; one Undo brings them back. A row
/// outside the selection deletes only itself.
#[test]
fn browser_body_delete_takes_the_selection_as_the_del_key_does() {
    let all = ["One", "Two", "Other", "Free"];
    for (locked, sketch_too, clicked, gone) in [
        (None, false, "Two", vec!["One", "Two"]),
        (Some("One"), false, "Two", vec!["Two", "Other"]),
        (None, true, "One", vec!["One", "Two"]),
        (None, false, "Free", vec!["Free"]),
    ] {
        let (mut h, sketch) = bodies_and_sketch();
        let mut items = vec![json!({"type": "body", "name": "One"}), json!({"type": "body", "name": "Two"})];
        if locked.is_some() {
            items.push(json!({"type": "body", "name": "Other"}));
        }
        if sketch_too {
            items.push(json!({"type": "feature", "id": sketch}));
        }
        if let Some(name) = locked {
            h.app.session.visibility.locked_bodies.push(name.into());
        }
        h.app.run("select.set", json!({ "items": items })).unwrap();
        let case = format!("clicked {clicked}, locked {locked:?}, sketch {sketch_too}");
        delete_from_menu(&mut h, &Target::Body { name: clicked.into() });
        let kept: Vec<String> = all.iter().filter(|name| !gone.contains(name)).map(|name| name.to_string()).collect();
        assert_eq!(shown_bodies(&h.app, &all), kept, "{case}: {:?}", h.app.status);
        let has_sketch = |h: &crate::scenario::Harness| h.app.session.doc.features.iter().any(|f| f.id == sketch);
        assert_eq!(has_sketch(&h), !sketch_too, "{case}: the sketch goes with the bodies");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(shown_bodies(&h.app, &all), all, "{case}: one Undo");
        assert!(has_sketch(&h), "{case}: Undo brings the sketch back");
    }
    // A whole-body selection goes as its scope, as the Del key sends it, not as a list of names.
    let (mut h, _) = bodies_and_sketch();
    select_every_shown_body(&mut h.app);
    let delete = find(&context_menu::items(&h.app, &Target::Body { name: "Two".into() }), "Delete");
    assert_eq!(delete.params, Some(crate::delete::selection_params(&h.app)));
    assert_eq!(delete.params.as_ref().unwrap()["all_bodies"], json!(true));
}

/// #29449 for the other rows that can be selected several at a time: Delete on a selected
/// construction plane, canvas or joint row deletes every selected one, as the Del key does; a row
/// outside the selection deletes only itself.
#[test]
fn browser_plane_canvas_and_joint_delete_take_every_selected_row() {
    let (mut h, _) = bodies_and_sketch();
    for offset in [5, 10, 15] {
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": offset})).unwrap();
    }
    let planes: Vec<_> = h.app.session.doc.features.iter().filter(|f| f.kind.is_construction()).map(|f| f.id).collect();
    let picks: Vec<_> =
        planes[..2].iter().map(|id| solidcraft_engine::browser_find::construction_sel(h.app.session.doc.feature(*id).unwrap())).collect();
    h.app.session.selection = picks;
    // What is left after each Delete, checked together at the end.
    let mut left = Vec::new();
    for row in [planes[2], planes[0]] {
        delete_from_menu(&mut h, &Target::Plane { id: row });
        left.push(planes.iter().filter(|id| h.app.session.doc.feature(**id).is_some()).count());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        h.app.session.selection =
            planes[..2].iter().map(|id| solidcraft_engine::browser_find::construction_sel(h.app.session.doc.feature(*id).unwrap())).collect();
    }

    h.app.run("select.clear", json!({})).unwrap();
    let png = crate::scenario::image_file(&[
        0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0,
    ]);
    let canvases: Vec<ObjectId> = ["XY", "XZ", "YZ"]
        .iter()
        .map(|plane| ObjectId::from_json(&h.app.run("canvas.insert", json!({"path": png, "plane": plane, "width": 40})).unwrap()["canvas"]).unwrap())
        .collect();
    h.app.tree.picked_canvases = canvases[..2].to_vec();
    delete_from_menu(&mut h, &Target::Canvas { id: canvases[0] });
    left.push(h.app.session.doc.canvases.len());

    // Two joints, between parts of their own.
    for (name, x) in [("A", 100), ("B", 120), ("C", 140), ("D", 160)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    for x in [105, 145] {
        h.app.run("joint.create", json!({"type": "rigid", "a": {"face": [x, 5, 10]}, "b": {"face": [x + 20, 5, 0]}})).unwrap();
    }
    let joints: Vec<u64> = h.app.session.doc.assembly.joints.iter().map(|j| j.id).collect();
    assert_eq!(joints.len(), 2);
    h.app.tree.picked_canvases.clear();
    h.app.tree.picked_joints = joints.clone();
    delete_from_menu(&mut h, &Target::Joint { id: joints[0] });
    left.push(h.app.session.doc.assembly.joints.len());
    // The plane outside the selection, a selected plane, a selected canvas, a selected joint.
    assert_eq!(left, [2, 1, 1, 0], "{:?}", h.app.status);
}

/// #29449: Remove on a selected Browser body removes every selected body that is not locked, in
/// one step; a row outside the selection removes only itself.
#[test]
fn browser_body_remove_takes_every_selected_body() {
    for (clicked, locked, expected) in [("Two", None, vec!["One", "Two"]), ("Other", None, vec!["Other"]), ("Two", Some("One"), vec!["Two", "Other"])]
    {
        let mut app = appearance_selection_app(); // One and Two are selected.
        if let Some(name) = locked {
            app.session.visibility.locked_bodies.push(name.into());
            let all = ["One", "Two", "Other"].map(|name| json!({"type": "body", "name": name}));
            app.run("select.set", json!({ "items": all })).unwrap();
        }
        let remove = find(&context_menu::items(&app, &Target::Body { name: clicked.into() }), "Remove");
        assert_eq!(remove.params.as_ref().unwrap()["bodies"], json!(expected), "Remove on {clicked}, locked {locked:?}");
        assert!(remove.enabled);
    }
    let mut app = appearance_selection_app();
    let before = app.session.undo.len();
    act(&mut app, &Target::Body { name: "Two".into() }, "Remove");
    assert_eq!(shown_bodies(&app, &["One", "Two", "Other"]), ["Other"], "{:?}", app.status);
    assert_eq!(app.session.undo.len(), before + 1, "one undo step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shown_bodies(&app, &["One", "Two", "Other"]), ["One", "Two", "Other"]);
}

/// Three components, Base, Lid and Pin, each with its body.
fn three_parts() -> (crate::scenario::Harness, Vec<u64>) {
    let mut h = crate::scenario::Harness::new();
    for (name, x) in [("Base", 0), ("Lid", 25), ("Pin", 50)] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
        h.app.run("component.from_bodies", json!({"bodies":[name]})).unwrap();
    }
    let ids = h.app.session.doc.components.iter().map(|c| c.id).collect();
    h.frames(2);
    (h, ids)
}

/// #29449: Delete on a selected placement's row, or on a picked component's row, deletes every
/// selected part, as the Del key does; a row outside the selection deletes only its own.
#[test]
fn browser_part_delete_takes_every_selected_part() {
    let placed = |h: &crate::scenario::Harness, ids: &[u64]| ids.iter().map(|id| h.app.session.doc.occurrence_of(*id).is_some()).collect::<Vec<_>>();
    for (by_component, clicked, expected) in [(false, 1, [false, false, true]), (false, 2, [true, true, false]), (true, 1, [false, false, true])] {
        let (mut h, ids) = three_parts();
        let paths: Vec<Vec<u64>> = ids.iter().map(|id| h.app.session.doc.first_path(*id)).collect();
        let row = if by_component {
            h.app.tree.picked_components = ids[..2].to_vec();
            Target::Component { id: ids[clicked] }
        } else {
            let items: Vec<_> = paths[..2].iter().map(|path| json!({"type": "occurrence", "path": path})).collect();
            h.app.run("select.set", json!({ "items": items })).unwrap();
            Target::Occurrence { path: paths[clicked].clone() }
        };
        delete_from_menu(&mut h, &row);
        assert_eq!(placed(&h, &ids), expected, "{row:?}: {:?}", h.app.status);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(placed(&h, &ids), [true, true, true], "{row:?}: one Undo");
    }
}

/// #12334: Save As Mesh and Send to Slicer on a selected browser row open their dialog with every
/// selected body; a row outside the selection, or a lone selected one, opens it with that row only.
#[test]
fn mesh_export_from_a_selected_browser_body_takes_the_selected_bodies() {
    let cases = [
        ("One", vec!["One", "Two"], vec!["One", "Two"]),
        ("Two", vec!["One", "Two"], vec!["One", "Two"]),
        ("Other", vec!["One", "Two"], vec!["Other"]),
        ("One", vec!["One"], vec!["One"]),
    ];
    for label in ["Send to Slicer", "Save As Mesh"] {
        for (clicked, selected, expected) in &cases {
            let mut app = appearance_selection_app();
            // Send to Slicer needs a way to start a program.
            app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
            let items: Vec<_> = selected.iter().map(|name| json!({"type":"body","name":name})).collect();
            app.run("select.set", json!({ "items": items })).unwrap();
            let item = find(&context_menu::items(&app, &Target::Body { name: (*clicked).into() }), label);
            context_menu::run_item(&mut app, &item, pos2(0.0, 0.0));
            let dialog = app.dialog.as_ref().unwrap_or_else(|| panic!("{label} opens its dialog"));
            let bodies: Vec<_> = expected.iter().map(|name| solidcraft_engine::Sel::Body { name: (*name).into() }).collect();
            assert_eq!(dialog.inputs[0].items, bodies, "{label}: clicked {clicked}, selected {selected:?}");
        }
    }
}

#[test]
fn component_export_names_are_opt_in_and_keep_existing_defaults() {
    let mut h = crate::scenario::Harness::new();
    h.app.session.doc_mut().name = "Assembly".into();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "RootBody"})).unwrap();
    let part = h.app.run("component.create", json!({"name": "Bracket", "activate": true})).unwrap();
    let component = part["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "PartBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();

    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let names = seen.clone();
    h.app.services.pick_save = Some(Box::new(move |name, _| {
        names.borrow_mut().push(name.to_string());
        Box::pin(std::future::ready(None))
    }));
    let targets = [
        Target::Component { id: component },
        Target::Occurrence { path: h.app.session.doc.first_path(component) },
        Target::Body { name: "PartBody".into() },
        Target::Component { id: 0 },
    ];
    for target in &targets {
        act(&mut h.app, target, "Export…");
        h.frames(3);
        h.settle();
    }
    let defaults = seen.borrow().clone();
    assert_eq!(defaults[0], "PartBody.step");
    assert_eq!(defaults[1], defaults[0]);
    assert_eq!(defaults[2], defaults[0]);
    h.app.preferences.export_name = "{component}".into();
    seen.borrow_mut().clear();
    for target in &targets {
        act(&mut h.app, target, "Export…");
        h.frames(3);
        h.settle();
    }
    assert_eq!(*seen.borrow(), ["Bracket.step", "Bracket.step", defaults[2].as_str(), defaults[3].as_str()]);
    h.app.preferences.export_name = "{body}".into();
    act(&mut h.app, &targets[0], "Export…");
    h.frames(3);
    h.settle();
    assert_eq!(seen.borrow().last().map(String::as_str), Some("PartBody.step"));
}

/// A selected browser body exports the *full* body selection, just as Save As Mesh and
/// Send to Slicer do (#18902). A body outside the selection exports only itself.
#[test]
fn export_from_a_selected_browser_body_includes_all_selected_bodies() {
    let cases = [
        ("One", vec!["One", "Two"], vec!["One", "Two"]),
        ("Two", vec!["One", "Two"], vec!["One", "Two"]),
        ("Other", vec!["One", "Two"], vec!["Other"]),
        ("One", vec!["One"], vec!["One"]),
        ("Other", vec!["One", "Two", "Other"], vec!["One", "Two", "Other"]),
    ];
    for (clicked, selected, expected) in cases {
        let mut app = appearance_selection_app();
        let items: Vec<_> = selected.iter().map(|name| json!({"type":"body","name":name})).collect();
        app.run("select.set", json!({"items":items})).unwrap();
        let export = find(&context_menu::items(&app, &Target::Body { name: clicked.into() }), "Export…");
        assert_eq!(export.id, "ui.export");
        assert_eq!(export.params.as_ref().unwrap()["bodies"], json!(expected), "clicked {clicked}, selected {selected:?}");
        let mesh = find(&context_menu::items(&app, &Target::Body { name: clicked.into() }), "Save As Mesh");
        assert_eq!(
            export.params.as_ref().unwrap()["bodies"],
            mesh.params.as_ref().unwrap()["bodies"],
            "Export and Save As Mesh target the same bodies"
        );
    }
    let mut app = appearance_selection_app();
    app.run("select.set", json!({"items":[{"type":"body","name":"Two"},{"type":"body","name":"One"}]})).unwrap();
    let export = find(&context_menu::items(&app, &Target::Viewport), "Export…");
    assert_eq!(export.params.as_ref().unwrap()["bodies"], json!(["Two", "One"]), "viewport export also respects selection order");
}

#[test]
fn appearance_parent_click_opens_editor_after_hovering_quick_choices() {
    use crate::scenario::{Harness, rect_of};
    let mut h = Harness::new();
    *h.app = sample_app();
    let name = body(&h.app);
    h.frames(3);
    context_menu::open_for(&mut h.app, pos2(400.0, 180.0), Target::Body { name: name.clone() });
    h.frames(2);
    h.step(&json!({"move":[10, 10]})).unwrap();
    h.step(&json!({"move":{"handle":"menu:ui.menu.modify"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance"}})).unwrap();
    h.frames(2);
    assert!(rect_of("menu:appearance.assign:Aluminum - Satin").is_some(), "hover opens quick choices");
    assert!(h.app.dialog.is_none(), "hover must not open the editor");
    h.step(&json!({"click":{"handle":"menu:ui.appearance"}})).unwrap();
    assert!(h.app.viewport.context_menu.is_none(), "activation closes the context menu");
    let dialog = h.app.dialog.as_ref().expect("parent click opens the full editor");
    assert!(matches!(dialog.kind, crate::dialogs::Kind::Appearance(_)));
    assert_eq!(dialog.inputs[0].items, vec![solidcraft_engine::Sel::Body { name }]);
}

/// The rows of a body menu's Modify submenu, where Appearance is.
fn modify_rows(app: &SolveApp, target: &Target) -> Vec<Item> {
    context_menu::shown(app, target).into_iter().find(|item| item.id == "ui.menu.modify").expect("the menu has Modify").children
}

#[test]
fn appearance_hovered_quick_choice_applies_without_opening_editor() {
    use crate::scenario::Harness;
    let mut h = Harness::new();
    *h.app = sample_app();
    let name = body(&h.app);
    let rows = context_menu::items(&h.app, &Target::Body { name: name.clone() });
    let appearance = find(&rows, "Appearance");
    let swatch = appearance.children.iter().find(|row| row.swatch.is_some()).unwrap();
    h.frames(3);
    context_menu::open_for(&mut h.app, pos2(400.0, 180.0), Target::Body { name: name.clone() });
    h.frames(2);
    h.step(&json!({"move":[10, 10]})).unwrap();
    h.step(&json!({"move":{"handle":"menu:ui.menu.modify"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":format!("menu:{}:{}", swatch.id, swatch.label)}})).unwrap();
    assert_eq!(h.app.session.doc.appearances.bodies[&name].color, swatch.swatch.unwrap());
    assert!(h.app.dialog.is_none(), "quick choice applies directly");
    assert!(h.app.viewport.context_menu.is_none());
}

#[test]
fn appearance_submenu_keyboard_opens_beside_parent_and_left_returns_to_it() {
    use crate::scenario::{Harness, rect_of};
    let mut h = Harness::new();
    *h.app = sample_app();
    h.frames(3);
    let target = Target::Body { name: body(&h.app) };
    let rows = context_menu::shown(&h.app, &target);
    context_menu::open_for(&mut h.app, pos2(400.0, 180.0), target);
    let modify = rows.iter().position(|i| i.id == "ui.menu.modify").unwrap();
    let index = rows[modify].children.iter().position(|i| i.id == "ui.appearance").unwrap();
    crate::ui_kit::Menu::set_cursor(&h.ctx, egui::Id::unique("sc_context_menu"), 0, Some(modify));
    h.frames(2);
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    crate::ui_kit::Menu::set_cursor(&h.ctx, egui::Id::unique("sc_context_menu"), 1, Some(index));
    h.frames(2);
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    let parent = rect_of("menu:ui.appearance").unwrap();
    let child = rect_of("menu:appearance.assign:Aluminum - Satin").unwrap();
    assert!(child.left() >= parent.right() || child.right() <= parent.left(), "submenu overlaps parent: {parent:?}, {child:?}");
    assert!(h.app.dialog.is_none(), "opening submenu must not execute its first child");
    h.step(&json!({"key":"ArrowLeft"})).unwrap();
    h.frames(2);
    assert!(rect_of("menu:appearance.assign:Aluminum - Satin").is_none(), "Left closes the submenu");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.viewport.context_menu.is_none());
}

/// The Appearance flyout opened by hovering its row closes once the pointer moves to another
/// row of the same menu (#6657).
#[test]
fn appearance_submenu_closes_when_the_pointer_moves_to_another_row() {
    use crate::scenario::{Harness, rect_of};
    let mut h = Harness::new();
    *h.app = sample_app();
    h.frames(3);
    let target = Target::Body { name: body(&h.app) };
    let rows = modify_rows(&h.app, &target);
    context_menu::open_for(&mut h.app, pos2(400.0, 180.0), target);
    h.frames(2);
    let flyout = "menu:appearance.assign:Aluminum - Satin";
    h.step(&json!({"move":[10, 10]})).unwrap();
    h.step(&json!({"move":{"handle":"menu:ui.menu.modify"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance"}})).unwrap();
    h.frames(2);
    assert!(rect_of(flyout).is_some(), "hovering Appearance opens its flyout");
    let other = rows.iter().find(|i| i.enabled && i.children.is_empty()).unwrap();
    h.step(&json!({"move":{"handle":format!("menu:{}", other.id)}})).unwrap();
    h.frames(2);
    assert!(rect_of(flyout).is_some(), "passing over {} on the way keeps the flyout for a moment", other.label);
    h.frames(30);
    assert!(rect_of(flyout).is_none(), "resting on {} closes the Appearance flyout", other.label);
    assert!(h.app.viewport.context_menu.is_some(), "the menu itself stays open");
    h.step(&json!({"move":{"handle":"menu:ui.appearance"}})).unwrap();
    h.frames(2);
    assert!(rect_of(flyout).is_some(), "hovering Appearance again reopens it");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.viewport.context_menu.is_none());
    assert!(h.app.dialog.is_none(), "closing the flyout runs nothing");
}

#[test]
fn only_one_row_is_lit_while_a_flyout_is_closing() {
    use crate::scenario::{Harness, rect_of};
    fn lit_rows(h: &Harness, rows: &[Item]) -> Vec<String> {
        fn filled(shape: &egui::Shape, r: egui::Rect, found: &mut bool) {
            match shape {
                egui::Shape::Rect(rect) => *found |= rect.rect == r && rect.fill == solidcraft_theme::Tokens::get().accent_soft,
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| filled(s, r, found)),
                _ => {}
            }
        }
        rows.iter()
            .filter(|i| {
                rect_of(&format!("menu:{}", i.id)).is_some_and(|r| {
                    let mut found = false;
                    h.shapes.iter().for_each(|s| filled(&s.shape, r, &mut found));
                    found
                })
            })
            .map(|i| i.label.clone())
            .collect()
    }
    let mut h = Harness::new();
    *h.app = sample_app();
    h.frames(3);
    let target = Target::Body { name: body(&h.app) };
    let rows = modify_rows(&h.app, &target);
    context_menu::open_for(&mut h.app, pos2(400.0, 180.0), target);
    h.frames(2);
    h.step(&json!({"move":[10, 10]})).unwrap();
    h.step(&json!({"move":{"handle":"menu:ui.menu.modify"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance"}})).unwrap();
    h.frames(2);
    assert_eq!(lit_rows(&h, &rows), vec!["Appearance".to_string()], "the hovered parent of the open flyout is lit");
    let other = rows.iter().find(|i| i.enabled && i.children.is_empty()).unwrap();
    h.step(&json!({"move":{"handle":format!("menu:{}", other.id)}})).unwrap();
    h.frames(2);
    assert!(rect_of("menu:appearance.assign:Aluminum - Satin").is_some(), "the flyout is still closing");
    assert_eq!(lit_rows(&h, &rows), vec![other.label.clone()], "the parent gives up its highlight as soon as the pointer leaves it");
    // On down the menu, over the separator below Appearance (#17668): nothing lights up again,
    // and the flyout closes 0.3 s after the pointer left Appearance, not 0.3 s after the separator.
    h.frames(10);
    let at = rows.iter().position(|i| i.id == "ui.appearance").unwrap();
    let sep = at + rows[at..].iter().position(Item::is_sep).unwrap();
    let above = rect_of(&format!("menu:{}", rows[sep - 1].id)).unwrap();
    let below = rect_of(&format!("menu:{}", rows[sep + 1].id)).unwrap();
    h.step(&json!({"move":[above.center().x, (above.bottom() + below.top()) / 2.0]})).unwrap();
    h.frames(2);
    assert!(lit_rows(&h, &rows).is_empty(), "no row is lit over the separator: {:?}", lit_rows(&h, &rows));
    h.frames(8);
    assert!(rect_of("menu:appearance.assign:Aluminum - Satin").is_none(), "the flyout closed on time over the separator");
    assert!(h.app.viewport.context_menu.is_some(), "the menu itself stays open");
}

/// A component's menu (its Component flyout holds Appearance, which has a flyout of its own),
/// open in a harness with the pointer on the menu.
fn component_menu() -> (crate::scenario::Harness, u64) {
    let mut h = crate::scenario::Harness::new();
    *h.app = sample_app();
    let b = body(&h.app);
    h.app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
    let c = h.app.session.doc.components[0].id;
    h.frames(3);
    context_menu::open_for(&mut h.app, pos2(300.0, 60.0), Target::Component { id: c });
    h.frames(2);
    h.step(&json!({"move":[10, 10]})).unwrap();
    (h, c)
}

#[test]
fn a_flyout_inside_a_flyout_opens_on_hover_and_applies_its_choice() {
    use crate::scenario::rect_of;
    let (mut h, c) = component_menu();
    h.step(&json!({"move":{"handle":"menu:ui.group.component"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance:Appearance"}})).unwrap();
    h.frames(2);
    let swatch = "menu:appearance.assign:Aluminum - Satin";
    assert!(rect_of(swatch).is_some(), "hovering Appearance in the Component flyout opens its quick choices");
    assert!(rect_of("menu:ui.rename:Rename").is_some(), "the Component flyout stays open");
    h.step(&json!({"click":{"handle":swatch}})).unwrap();
    assert!(h.app.session.doc.appearances.components.contains_key(&c), "the choice applies to the component");
    assert!(h.app.viewport.context_menu.is_none());
    assert!(h.app.dialog.is_none(), "a quick choice opens no editor");
}

#[test]
fn keys_walk_into_nested_flyouts_and_left_steps_back_one_level() {
    use crate::scenario::rect_of;
    let (mut h, _) = component_menu();
    let rows = context_menu::items(&h.app, &h.app.menu.target.clone());
    crate::ui_kit::Menu::set_cursor(&h.ctx, egui::Id::unique("sc_context_menu"), 0, rows.iter().position(|i| i.id == "ui.group.component"));
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    assert!(rect_of("menu:ui.rename:Rename").is_some(), "Right opens the Component flyout");
    let own = &find(&rows, "Component").children;
    let downs = own.iter().filter(|i| i.enabled && i.id != "-" && !i.id.starts_with('#')).position(|i| i.id == "ui.appearance").unwrap();
    for _ in 0..downs {
        h.step(&json!({"key":"ArrowDown"})).unwrap();
    }
    h.step(&json!({"key":"ArrowRight"})).unwrap();
    h.frames(2);
    assert!(
        rect_of("menu:appearance.assign:Aluminum - Satin").is_some(),
        "Right on Appearance opens its quick choices: downs={downs}, path={:?}, cursors={:?}, focused={:?}",
        crate::ui_kit::Menu::open_path(&h.ctx, egui::Id::unique("sc_context_menu")),
        (0..3).map(|depth| crate::ui_kit::Menu::cursor(&h.ctx, egui::Id::unique("sc_context_menu"), depth)).collect::<Vec<_>>(),
        h.ctx.memory(|memory| memory.focused())
    );
    assert!(h.app.dialog.is_none(), "opening a flyout runs nothing");
    h.step(&json!({"key":"ArrowLeft"})).unwrap();
    h.frames(2);
    assert!(rect_of("menu:appearance.assign:Aluminum - Satin").is_none(), "Left closes the innermost flyout");
    assert!(rect_of("menu:ui.rename:Rename").is_some(), "and keeps the one it came from");
    h.step(&json!({"key":"ArrowLeft"})).unwrap();
    h.frames(2);
    assert!(rect_of("menu:ui.rename:Rename").is_none(), "Left again closes the Component flyout");
    assert!(h.app.viewport.context_menu.is_some(), "the menu itself stays open");
}

/// Resting on another row of a flyout closes only the flyouts further in (#6657).
#[test]
fn resting_on_another_row_of_a_flyout_closes_only_the_flyout_beyond_it() {
    use crate::scenario::rect_of;
    let (mut h, _) = component_menu();
    h.step(&json!({"move":{"handle":"menu:ui.group.component"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance:Appearance"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.rename:Rename"}})).unwrap();
    h.frames(30);
    assert!(rect_of("menu:appearance.assign:Aluminum - Satin").is_none(), "resting on Rename closes the Appearance flyout");
    assert!(rect_of("menu:ui.rename:Rename").is_some(), "the Component flyout stays open");
}

/// Left from a flyout the pointer opened chooses the row that opened it, so Enter never runs a
/// row the keys chose before.
#[test]
fn left_from_a_hovered_flyout_chooses_the_row_that_opened_it() {
    let (mut h, _) = component_menu();
    let rows = context_menu::items(&h.app, &h.app.menu.target.clone());
    crate::ui_kit::Menu::set_cursor(&h.ctx, egui::Id::unique("sc_context_menu"), 0, rows.iter().position(|i| i.id == "ui.copy"));
    h.step(&json!({"move":{"handle":"menu:ui.group.component"}})).unwrap();
    h.frames(2);
    h.step(&json!({"key":"ArrowLeft"})).unwrap();
    assert_eq!(crate::ui_kit::Menu::cursor(&h.ctx, egui::Id::unique("sc_context_menu"), 0), rows.iter().position(|i| i.id == "ui.group.component"));
    assert!(crate::scenario::rect_of("menu:ui.rename:Rename").is_none(), "the flyout closed");
}

/// Near the right edge a flyout opens to the left, and a flyout inside it opens further left
/// instead of over the menu.
#[test]
fn a_flyout_inside_a_flyout_that_opened_to_the_left_opens_to_the_left() {
    use crate::scenario::rect_of;
    let (mut h, c) = component_menu();
    let right = h.ctx.content_rect().right();
    context_menu::open_for(&mut h.app, pos2(right - crate::ui_kit::LIST_W - 50.0, 60.0), Target::Component { id: c });
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.group.component"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance:Appearance"}})).unwrap();
    h.frames(2);
    let menu = rect_of("menu:ui.group.component").unwrap();
    let own = rect_of("menu:ui.rename:Rename").unwrap();
    let swatch = rect_of("menu:appearance.assign:Aluminum - Satin").unwrap();
    assert!(own.right() <= menu.left(), "the Component flyout opens to the left: {own:?} {menu:?}");
    assert!(swatch.right() <= own.left(), "and the Appearance flyout further left: {swatch:?} {own:?}");
}

/// `ui.menuPick` reaches the entries of every flyout and refuses a row that only opens one.
#[test]
fn menu_pick_runs_flyout_entries_and_refuses_a_row_that_only_opens_one() {
    let (mut h, _) = component_menu();
    assert!(context_menu::pick(&mut h.app, "Organize").is_err());
    assert!(h.app.viewport.context_menu.is_some(), "a refused pick leaves the menu open");
    assert_eq!(context_menu::pick(&mut h.app, "Collapse All").unwrap()["ran"], "browser.collapse_all");
}

/// Every flyout is as tall as its entries: one opened after a shorter one used to keep the shorter
/// one's height and scroll, so its last entries could not be clicked.
#[test]
fn a_flyout_opened_after_a_shorter_one_shows_all_its_entries() {
    let (mut h, _) = component_menu();
    h.step(&json!({"move":{"handle":"menu:ui.group.organize"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.group.component"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"menu:ui.partProperties:ui.part_properties"}})).unwrap();
    assert!(h.app.design_properties.as_ref().is_some_and(|d| d.edits_component()), "the last entry of the Component flyout is reachable");
}

/// A flyout taller than egui's default area size (the quick choices) is measured whole, so it
/// moves up to fit and its last entries can be clicked.
#[test]
fn a_tall_flyout_moves_up_to_fit_and_its_last_entries_can_be_clicked() {
    let (mut h, c) = component_menu();
    h.step(&json!({"move":{"handle":"menu:ui.group.component"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"handle":"menu:ui.appearance:Appearance"}})).unwrap();
    h.frames(3);
    let id = egui::Id::unique("sc_context_menu");
    let menu = crate::ui_kit::Menu::level_rect(&h.ctx, id, 2).unwrap();
    assert!(h.ctx.content_rect().contains_rect(menu), "the tall flyout stays inside its window");
    // Uniform menu rows can make the full palette taller than this window.
    // Reveal the end before clicking a late choice, as a keyboard user can.
    h.step(&json!({"key":"End"})).unwrap();
    h.frames(2);
    let menu = crate::ui_kit::Menu::level_rect(&h.ctx, id, 2).unwrap();
    let glass = crate::scenario::rect_of("menu:appearance.assign:Glass - Smoked").unwrap();
    assert!(menu.contains_rect(glass), "the late choice is visible before it is clicked: {glass:?} in {menu:?}");
    if let Some(down) = crate::scenario::rect_of("menu:scroll_down") {
        assert!(glass.bottom() <= down.top() + 0.5, "the choice is above the scroll control: {glass:?}, {down:?}");
    }
    h.step(&json!({"click":{"handle":"menu:appearance.assign:Glass - Smoked"}})).unwrap();
    assert!(
        h.app.session.doc.appearances.components.contains_key(&c),
        "a late quick choice is reachable: component={c}, applied={:?}, target={:?}, status={:?}, row={glass:?}, menu={menu:?}, scroll_down={:?}, layer={:?}",
        h.app.session.doc.appearances.components.keys().collect::<Vec<_>>(),
        h.app.menu.target,
        h.app.status,
        crate::scenario::rect_of("menu:scroll_down"),
        h.ctx.layer_id_at(glass.center())
    );
}

#[test]
fn narrow_overflow_submenu_keeps_opening_click_and_accepts_the_next_click() {
    use crate::scenario::Harness;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":200,"height":800}));
    h.step(&json!({"click":{"handle":"toolbar:overflow"}})).unwrap();
    h.step(&json!({"widget":"CREATE"})).unwrap();
    assert!(h.app.dialog.is_none(), "opening a submenu must not run Extrude beneath its opener");
    assert!(crate::scenario::handle_at("toolbar:solid.extrude").is_some());
    h.step(&json!({"click":{"handle":"toolbar:solid.extrude"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Extrude { .. })));
}

/// A right-click on a browser row opens its menu, also when the press and the release reach the
/// same frame (a trackpad tap, or a click during a slow frame).
mod browser_rows {
    use egui::{Event, Modifiers, PointerButton, Pos2, vec2};

    use crate::context_menu::Target;
    use crate::scenario::Harness;

    fn harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.session.run_script(&solidcraft_engine::sample::script()).expect("sample");
        h.frames(3);
        h
    }

    /// What a menu is about, without the browser's scope of a folder.
    fn kind(t: &Target) -> String {
        match t {
            Target::Folder { folder, .. } => format!("folder:{folder}"),
            Target::Body { name } => format!("body:{name}"),
            other => format!("{other:?}"),
        }
    }

    fn right(at: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }
    }

    fn right_click(h: &mut Harness, at: Pos2, one_frame: bool) {
        h.frame_with(vec![Event::PointerMoved(at)]);
        if one_frame {
            h.frame_with(vec![right(at, true), right(at, false)]);
        } else {
            h.frame_with(vec![right(at, true)]);
            h.frame_with(vec![right(at, false)]);
        }
        h.frames(4);
    }

    #[test]
    fn a_right_click_on_a_row_opens_its_menu_however_its_events_arrive() {
        let mut h = harness();
        let rows = [("row:Origin", "Origin"), ("row:Bodies", "folder:bodies"), ("row:Plate", "body:Plate"), ("row:Sketches", "folder:sketches")];
        for (row, target) in rows {
            let Some(centre) = crate::scenario::handle_at(row) else { panic!("{row} is not drawn: {:?}", crate::scenario::handles("row:")) };
            // Pointers sit between whole points (trackpads, HiDPI screens).
            for offset in [vec2(0.0, 0.0), vec2(0.25, 0.75), vec2(0.5, 0.5), vec2(0.75, 0.25)] {
                for one_frame in [false, true] {
                    crate::context_menu::close(&mut h.app);
                    h.frames(2);
                    right_click(&mut h, centre + offset, one_frame);
                    let how = if one_frame { "in one frame" } else { "in two frames" };
                    assert!(h.app.viewport.context_menu.is_some(), "{row} at {offset:?}, press and release {how}: the menu did not stay open");
                    assert_eq!(kind(&h.app.menu.target), target, "{row}");
                }
            }
        }
    }

    #[test]
    fn a_click_elsewhere_moves_or_closes_an_open_menu() {
        let mut h = harness();
        // Tall enough that the body's menu opens below its row, leaving the rows above it uncovered.
        h.call("ui.resize", serde_json::json!({"width": 1600, "height": 1200}));
        h.frames(3);
        let half = vec2(0.5, 0.5);
        let plate = crate::scenario::handle_at("row:Plate").expect("Plate row");
        let origin = crate::scenario::handle_at("row:Origin").expect("Origin row");
        right_click(&mut h, plate + half, true);
        assert!(h.app.viewport.context_menu.is_some());
        assert_eq!(h.app.menu.target, Target::Body { name: "Plate".into() });
        // The click goes to a part of the Origin row the open menu does not cover: the menu is
        // placed to fit the window, and a long one reaches up over the rows above Plate.
        let menu = crate::ui_kit::Menu::level_rect(&h.ctx, egui::Id::unique("sc_context_menu"), 0).expect("the Plate menu");
        // The row's handle is 120 pt into the row, so there is room left of a menu opened there.
        let mut on_origin = origin + half;
        let near = menu.expand(16.0);
        if near.contains(on_origin) {
            on_origin.x = near.left() - 8.0;
        }
        assert!(!near.contains(on_origin), "the Origin row is under the menu at {on_origin:?}: {menu:?}");
        right_click(&mut h, on_origin, true);
        assert!(h.app.viewport.context_menu.is_some(), "a right-click on another row opens that row's menu");
        assert_eq!(h.app.menu.target, Target::Origin);

        let empty = h.app.viewport.rect.expect("viewport").right_bottom() - vec2(80.5, 80.5);
        right_click(&mut h, empty, true);
        assert!(h.app.viewport.context_menu.is_some(), "the viewport's menu opens the same way");
        assert_eq!(h.app.menu.target, Target::Viewport);

        let primary = |pressed| Event::PointerButton { pos: origin, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        h.frame_with(vec![Event::PointerMoved(origin)]);
        h.frame_with(vec![primary(true), primary(false)]);
        h.frames(2);
        assert!(h.app.viewport.context_menu.is_none(), "a click outside the menu closes it");
    }
}

/// #8570: Insert Design lists the designs open in other tabs. One click inserts a saved one; one
/// with unsaved changes inserts its saved file and says so; one never saved is greyed out, as there
/// is no file to link. Browse… opens the file picker. Alone, or with the preference off, the
/// button goes straight to the picker, as before. A picked design opens Insert Design's options
/// panel, whose OK inserts it.
#[test]
fn insert_design_offers_the_other_open_designs_then_browse() {
    let mut h = crate::scenario::Harness::new();
    let open = |dir: &std::path::Path, file: &str, size: f64| {
        let path = dir.join(file);
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": size, "width": size, "height": size})).unwrap();
        s.execute("file.save", &json!({"path": path})).unwrap();
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        opened
    };
    let linked = |app: &SolveApp, file: &str| app.session.doc.links.values().filter(|l| l.path.ends_with(file)).count();
    let menu_open = |app: &SolveApp| app.viewport.context_menu.is_some() && app.menu.target == Target::InsertDesign;
    // A picked design opens Insert Design's options panel; its OK inserts it.
    let ok = |h: &mut crate::scenario::Harness| {
        h.frames(2);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::InsertDesign(_))), "the options panel");
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        assert!(h.app.dialog.is_none(), "OK closes the panel: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    };

    // Alone: the picker, as before.
    h.step(&json!({"choose_file": "none.solidcraft"})).unwrap();
    h.app.start("component.insert_design");
    assert!(!menu_open(&h.app));
    h.frames(3);
    ok(&mut h);
    // The picked file is read beside the window (#11593); `run` refuses until that is done (#14390).
    h.settle();
    context_menu::close(&mut h.app);

    let dir = h.dir.clone();
    crate::documents::open_tab(&mut h.app, open(&dir, "bracket.solidcraft", 10.0)).unwrap();
    crate::documents::open_tab(&mut h.app, open(&dir, "plate.solidcraft", 20.0)).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]})).unwrap();
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    crate::documents::switch(&mut h.app, 0);
    h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Base"})).unwrap();

    h.app.start("component.insert_design");
    assert!(menu_open(&h.app));
    let items = context_menu::items(&h.app, &Target::InsertDesign);
    let rows: Vec<(&str, &str, bool)> = items.iter().map(|i| (i.label.as_str(), i.shortcut.as_str(), i.enabled)).collect();
    let names: Vec<String> = h.app.docs.background().map(|s| s.doc.name.clone()).collect();
    assert_eq!(
        rows,
        [
            ("Open designs", "", false),
            (names[0].as_str(), "bracket.solidcraft", true),
            (names[1].as_str(), "Unsaved changes", true),
            (names[2].as_str(), "Not saved yet", false),
            ("", "", false),
            ("Browse…", "", true),
        ],
        "a saved design, one with unsaved changes, one never saved; not the blank new tab"
    );

    // Each is read beside the window, as a file picked under Browse… is (#11593).
    act(&mut h.app, &Target::InsertDesign, &names[0]);
    h.frames(2);
    // The panel's OK, run here so the read is caught before a frame finishes it.
    let Some(crate::dialogs::Kind::InsertDesign(panel)) = h.app.dialog.take().map(|d| d.kind) else { panic!("the options panel") };
    crate::dialogs_insert_design::run(&mut h.app, &panel).unwrap();
    assert!(h.app.file_load.busy(), "the design is read off the window thread");
    h.settle();
    assert_eq!(linked(&h.app, "bracket.solidcraft"), 1);
    assert!(h.app.status.as_ref().is_none_or(|(s, _, _)| !s.contains("unsaved")), "{:?}", h.app.status);
    act(&mut h.app, &Target::InsertDesign, &names[1]);
    ok(&mut h);
    h.settle();
    assert_eq!(linked(&h.app, "plate.solidcraft"), 1);
    assert!(
        h.app.status.as_ref().is_some_and(|(s, _, error)| !*error && s.contains("unsaved changes") && s.contains("Update Links")),
        "{:?}",
        h.app.status
    );

    // Browse…: the picker, for any file on disk.
    h.step(&json!({"choose_file": "bracket.solidcraft"})).unwrap();
    act(&mut h.app, &Target::InsertDesign, "Browse…");
    h.frames(3);
    ok(&mut h);
    h.settle();
    assert_eq!(linked(&h.app, "bracket.solidcraft"), 2);

    // The preference off: straight to the picker.
    h.app.preferences.insert_lists_open_designs = false;
    context_menu::close(&mut h.app);
    h.step(&json!({"choose_file": "plate.solidcraft"})).unwrap();
    h.app.start("component.insert_design");
    assert!(!menu_open(&h.app));
    h.frames(3);
    ok(&mut h);
    h.settle();
    assert_eq!(linked(&h.app, "plate.solidcraft"), 2);
}

/// `ui.menu` opens a menu only on something the design has, as a right-click can (#10745).
#[test]
fn ui_menu_refuses_a_target_the_design_does_not_have() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Blk"})).unwrap();
    let group = h.app.run("browser.group", json!({"component": 0, "folder": "bodies", "items": ["Blk"]})).unwrap()["group"].as_u64().unwrap();
    let bad_group = format!("no group {group} under `c7`");
    // A plane menu is for construction geometry only, not the box.
    let block = h.app.session.doc.features[0].id;
    let bad_plane = format!("no plane `{block}`");
    // A construction axis is construction geometry, so its menu opens.
    h.app.run("construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 30]}, "name": "Spin"})).unwrap();
    let axis = h.app.session.doc.find_feature("Spin").map(|f| f.id).unwrap();
    // A part's folders are drawn under its placement, never under a `c<id>` row of its own.
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap()["component"].as_u64().unwrap();
    let placement = h.app.session.doc.occurrence_of(part).unwrap().id;
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let bad_part = format!("no `bodies` folder of component {part} under `c{part}`");
    // A placement spelt another way (`o:012` for `o:12`) isn't the row's key either.
    let bad_alias = format!("no `bodies` folder of component {part} under `o:0{placement}`");
    h.frames(2);
    for (target, error) in [
        (json!({"type": "body", "name": "NoSuchBody"}), "no body `NoSuchBody`"),
        (json!({"type": "component", "id": 999}), "no component `999`"),
        (json!({"type": "joint", "id": 7}), "no joint `7`"),
        (json!({"type": "timeline", "feature": 999}), "no feature `999`"),
        (json!({"type": "section", "plane": 1}), "no section `1`"),
        (json!({"type": "analysis"}), "no analysis"),
        (json!({"type": "folder", "component": 0, "folder": "drawings", "scope": "c0"}), "no `drawings` folder of component 0 under `c0`"),
        (json!({"type": "folder", "component": 0, "folder": "bodies", "scope": "o:999"}), "no `bodies` folder of component 0 under `o:999`"),
        (json!({"type": "group", "id": group, "scope": "c7"}), bad_group.as_str()),
        (json!({"type": "plane", "id": block}), bad_plane.as_str()),
        (json!({"type": "folder", "component": part, "folder": "bodies", "scope": format!("c{part}")}), bad_part.as_str()),
        (json!({"type": "folder", "component": part, "folder": "bodies", "scope": format!("o:0{placement}")}), bad_alias.as_str()),
    ] {
        let reply = h.call("ui.menu", json!({"x": 150, "y": 400, "target": target}));
        assert_eq!(reply["error"], error, "{target}");
        assert_eq!(h.call("ui.menu", json!({}))["result"], json!({"open": false, "pending": false}), "{target}");
    }
    for target in [
        json!({"type": "body", "name": "Blk"}),
        json!({"type": "plane", "id": axis}),
        json!({"type": "folder", "component": 0, "folder": "bodies", "scope": "c0"}),
        json!({"type": "group", "id": group, "scope": "c0"}),
        json!({"type": "folder", "component": part, "folder": "bodies", "scope": format!("o:{placement}")}),
    ] {
        assert_eq!(h.call("ui.menu", json!({"x": 150, "y": 400, "target": target}))["ok"], true, "{target}");
        assert_eq!(h.call("ui.menu", json!({}))["result"]["open"], true, "{target}");
        h.call("ui.menu", json!({"close": true}));
    }
}

/// The History bar's feature menu is the shared context menu: `ui.menu` reports it after a
/// right-click, `ui.menuPick` runs its items, and a `timeline` target opens it (#10745).
#[test]
fn the_history_bar_feature_menu_is_reported_and_picked() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Blk"})).unwrap();
    // A second feature, so the delete after the marker below takes more than the clicked one.
    h.app.run("solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Spare"})).unwrap();
    h.frames(3);
    let (id, name) = (h.app.session.doc.features[0].id, h.app.session.doc.features[0].name.clone());
    let labels = |menu: &serde_json::Value| -> Vec<String> {
        menu["items"].as_array().into_iter().flatten().filter_map(|i| i["label"].as_str()).map(str::to_string).collect()
    };
    let settle = |h: &mut crate::scenario::Harness| {
        for _ in 0..500 {
            if h.app.deferred.is_none() && h.app.deferred_queue.is_empty() {
                break;
            }
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.frames(1);
    };

    h.step(&json!({"click": {"handle": format!("timeline:{name}")}, "button": "right"})).unwrap();
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    assert_eq!(menu["target"], json!({"type": "timeline", "feature": id}), "{menu}");
    let shown = labels(&menu);
    for label in ["Edit Feature", "Rename", "Suppress Features", "Roll History Marker Here", "Find in Browser", "Copy", "Paste", "Delete"] {
        assert!(shown.iter().any(|l| l == label), "no `{label}` in {shown:?}");
    }
    assert_eq!(h.call("ui.menuPick", json!({"item": "Suppress Features"}))["ok"], true);
    settle(&mut h);
    assert!(h.app.session.doc.feature(id).unwrap().suppressed, "Suppress Features suppressed it");

    // A target opens the same menu, as the right-click did.
    h.call("ui.menu", json!({"x": 400, "y": 900, "target": {"type": "timeline", "feature": id}}));
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    assert!(labels(&menu).iter().any(|l| l == "Unsuppress Features"), "{menu}");
    assert_eq!(h.call("ui.menuPick", json!({"item": "Unsuppress Features"}))["ok"], true);
    settle(&mut h);
    assert!(!h.app.session.doc.feature(id).unwrap().suppressed);
    h.call("ui.menu", json!({"x": 400, "y": 900, "target": {"type": "timeline", "feature": id}}));
    assert_eq!(h.call("ui.menuPick", json!({"item": "Find in Browser"}))["ok"], true);
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Body { name: "Blk".into() }]);

    // After the history marker, Delete and the delete of everything after the marker are two
    // items with their own ids, so each can be picked.
    h.app.run("timeline.roll_to", json!({"position": 0})).unwrap();
    settle(&mut h);
    h.call("ui.menu", json!({"x": 400, "y": 900, "target": {"type": "timeline", "feature": id}}));
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    let ids: Vec<&str> = menu["items"].as_array().into_iter().flatten().filter_map(|i| i["id"].as_str()).collect();
    assert_eq!(ids.iter().filter(|i| **i == "ui.deleteFeatures").count(), 1, "{ids:?}");
    assert_eq!(ids.iter().filter(|i| **i == "ui.deleteAfterMarker").count(), 1, "{ids:?}");
    assert_eq!(h.call("ui.menuPick", json!({"item": "ui.deleteAfterMarker"}))["ok"], true);
    for _ in 0..500 {
        if h.app.delete_check.is_none() && h.app.deferred.is_none() && h.app.deferred_queue.is_empty() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frames(2);
    assert!(h.app.session.doc.features.is_empty(), "the features after the marker are deleted");
}

/// The ids of the "Delete N Features After History Marker" entries in a History bar feature's menu.
fn delete_after_marker_entries(app: &SolveApp, id: u64) -> Vec<serde_json::Value> {
    let items = crate::timeline::feature_items(app, id);
    items.into_iter().filter(|item| item.id == "ui.deleteAfterMarker").map(|item| item.params.unwrap_or_default()).collect()
}

#[test]
fn delete_after_marker_is_offered_only_when_it_deletes_more_than_the_clicked_feature() {
    let mut app = crate::SolveApp::new(Session::default(), Services::default());
    for (i, name) in ["Box1", "Box2", "Box3"].into_iter().enumerate() {
        let corner = [i as f64 * 30.0, 0.0, 0.0];
        app.run("solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 10, "body_name": name})).unwrap();
    }
    let ids: Vec<u64> = app.session.doc.features.iter().map(|f| f.id).collect();
    let (box1, box2, box3) = (ids[0], ids[1], ids[2]);

    // Only Box3 after the marker: Delete in its menu does the same, so no second entry (#23191).
    app.run("timeline.roll_to", json!({"position": 2})).unwrap();
    assert_eq!(delete_after_marker_entries(&app, box3), Vec::<serde_json::Value>::new());
    // A feature before the marker does not offer it, as before: the entry would delete
    // features other than the one the menu is for.
    assert_eq!(delete_after_marker_entries(&app, box1), Vec::<serde_json::Value>::new());
    assert_eq!(delete_after_marker_entries(&app, box2), Vec::<serde_json::Value>::new());

    // Box2 and Box3 after the marker: both of them, from either one's menu, as before.
    app.run("timeline.roll_to", json!({"position": 1})).unwrap();
    for id in [box2, box3] {
        assert_eq!(delete_after_marker_entries(&app, id), vec![json!({"features": [box2, box3]})]);
    }
    assert_eq!(delete_after_marker_entries(&app, box1), Vec::<serde_json::Value>::new());

    // Several selected features: not offered, whatever lies after the marker.
    app.session.selection = vec![solidcraft_engine::Sel::Feature { id: box2 }, solidcraft_engine::Sel::Feature { id: box3 }];
    assert_eq!(delete_after_marker_entries(&app, box3), Vec::<serde_json::Value>::new());
    app.run("timeline.roll_to", json!({"position": 0})).unwrap();
    app.session.selection = vec![solidcraft_engine::Sel::Feature { id: box1 }, solidcraft_engine::Sel::Feature { id: box3 }];
    assert_eq!(delete_after_marker_entries(&app, box3), Vec::<serde_json::Value>::new());
}

#[test]
fn control_polygon_menu_makes_the_spline_sides_pickable() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let spline =
        h.app.run("sketch.spline.control_point", json!({"points":[[0,0],[0,60],[80,60],[80,0]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: spline.clone(), sketch: None }];
    let item = context_menu::items(&h.app, &Target::Viewport)
        .into_iter()
        .find(|item| item.id == "sketch.spline.control_polygon")
        .expect("the spline offers Add Control Polygon");
    context_menu::run_item(&mut h.app, &item, pos2(400.0, 300.0));
    let st = h.app.session.model.state();
    let side = st
        .sketch(sketch)
        .unwrap()
        .sketch
        .curves
        .iter()
        .filter(|curve| curve.spline_control_polygon_of.as_deref() == Some(spline.as_str()))
        .nth(1)
        .unwrap()
        .id
        .clone();
    h.app.session.selection.clear();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.step(&json!({"click":{"sketch":[25,60]}})).unwrap();
    assert!(
        h.app.session.selection.iter().any(|item| matches!(item, solidcraft_engine::Sel::SketchCurve { id, .. } if id == &side)),
        "{:?}",
        h.app.session.selection
    );
}

#[test]
fn drawn_control_polygon_uses_the_palette_checkbox() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"snap":false})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.spline.control_point"})).unwrap();
    for point in [[0, 0], [0, 30], [40, 30], [40, 0]] {
        h.step(&json!({"click":{"sketch":point}})).unwrap();
    }
    h.step(&json!({"click":{"sketch":[40,0]},"button":"right"})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    let check = |h: &crate::scenario::Harness, shown: bool| {
        let state = h.app.session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        let guides: Vec<_> = (0..sk.curves.len()).filter(|&index| sk.is_control_polygon_segment(index)).collect();
        assert_eq!(guides.len(), 3);
        assert_eq!(!sk.view.hide_control_polygons, shown);
        assert!(guides.iter().all(|&index| solidcraft_engine::view::sketch_curve_visible(sk, index) == shown));
    };
    check(&h, true);
    h.step(&json!({"click":{"handle":"sketch_palette:options_fold"}})).unwrap();
    h.settle();
    for shown in [false, true] {
        h.step(&json!({"click":{"handle":"sketch_palette:toggle:show_control_polygons"}})).unwrap();
        h.settle();
        check(&h, shown);
    }
}

/// Opening More in the sketch palette leaves the Line Type buttons as wide as they were: the
/// long label of the "When opening an existing sketch" row no longer widens the label column
/// the Line Type row shares (#27973).
#[test]
fn opening_more_keeps_the_line_type_buttons_their_width() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.settle();
    h.frames(3);
    let buttons = || ["normal", "infinite"].map(|key| crate::scenario::rect_of(key).unwrap());
    let closed = buttons();
    h.step(&json!({"click":{"handle":"sketch_palette:options_fold"}})).unwrap();
    h.settle();
    h.frames(3);
    assert!(crate::scenario::rect_of("sketch_palette:open_view").is_some(), "More is open");
    let open = buttons();
    for (closed, open) in closed.iter().zip(open) {
        assert!((closed.left() - open.left()).abs() < 0.5 && (closed.width() - open.width()).abs() < 0.5, "{closed:?} became {open:?}");
    }
}

/// A right-click menu taller than the window (a spline with stored tangent handles in a short
/// window) stays inside the window and scrolls: its last rows start below the window's bottom
/// edge, and a click on the full-width bar at its bottom brings them into view. A window that
/// has room shows the whole menu without scroll bars (#6511).
#[test]
fn a_menu_taller_than_the_window_scrolls_its_last_rows_into_view() {
    let open = |height: f32| {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1024.0, "height": height}));
        h.frames(2);
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        let curve = h.app.run("sketch.spline.fit_point", json!({"points": [[-40, 0], [-15, 20], [15, -10], [40, 10]]})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        h.app.run("sketch.spline.handles", json!({"curve": curve})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: curve.clone(), sketch: None }];
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.view", json!({"view": "fit"}));
        h.frames(3);
        // A point of the spline between its second and third fit points: the menu opens over it.
        let at = h.at(&json!({"sketch": [8.9077, -6.1787]})).unwrap();
        h.call("ui.move", json!({"x": at[0], "y": at[1]}));
        h.frames(2);
        h.call("ui.menu", json!({"x": at[0], "y": at[1]}));
        h.frames(2);
        assert_eq!(h.call("ui.menu", json!({}))["result"]["open"], true, "the menu opens over the spline {curve}");
        h.frames(4);
        h
    };
    let area = |h: &crate::scenario::Harness| crate::ui_kit::Menu::level_rect(&h.ctx, egui::Id::unique("sc_context_menu"), 0).unwrap();

    let mut h = open(576.0);
    let screen = h.ctx.content_rect();
    let list = context_menu::items(&h.app, &Target::Viewport);
    let ids: Vec<_> = list.iter().map(|i| i.id.as_str()).collect();
    assert!(ids.contains(&"sketch.spline.reset_handles"), "the spline's menu offers Reset Tangent Handles: {ids:?}");
    let last = list.iter().rev().find(|i| !i.is_sep()).unwrap().id.clone();
    let menu = area(&h);
    assert!(screen.contains_rect(menu), "the menu stays in the window: {menu:?} in {screen:?}");
    let last_row = crate::scenario::rect_of(&format!("menu:{last}")).unwrap();
    assert!(last_row.bottom() > menu.bottom(), "the last row starts out of view: {last_row:?} below {menu:?}");
    let down = crate::scenario::rect_of("menu:scroll_down").expect("a menu taller than the window gets a bar to scroll down");
    assert!(menu.contains_rect(down) && down.width() > menu.width() * 0.8, "the bar spans the menu: {down:?} in {menu:?}");
    h.step(&json!({"click": {"handle": "menu:scroll_down"}})).unwrap();
    h.frames(3);
    assert!(h.app.viewport.context_menu.is_some(), "scrolling leaves the menu open");
    let menu = area(&h);
    let down = crate::scenario::rect_of("menu:scroll_down").unwrap();
    let last_row = crate::scenario::rect_of(&format!("menu:{last}")).unwrap();
    assert!(last_row.bottom() <= down.top() + 0.5 && last_row.top() >= menu.top(), "the last row is in view: {last_row:?} above {down:?}");
    assert!(crate::scenario::rect_of("menu:scroll_up").is_some_and(|up| menu.contains_rect(up)), "and a bar scrolls back up");

    let h = open(900.0);
    assert!(crate::scenario::rect_of("menu:scroll_down").is_none(), "a menu with room has no scroll bars");
    let menu = area(&h);
    let last_row = crate::scenario::rect_of(&format!("menu:{last}")).unwrap();
    assert!(menu.contains_rect(last_row), "and shows its last row: {last_row:?} in {menu:?}");
}

/// A base flange and a contour flange are drawn from a sketch: their History bar menu offers
/// Edit Profile Sketch on it, as an extrude's does.
#[test]
fn sheet_flanges_from_a_sketch_offer_edit_profile_sketch() {
    let mut app = crate::SolveApp::new(Session::default(), Services::default());
    app.run("sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.run("sketch.create", json!({"plane": "XZ", "name": "Chain"})).unwrap();
    app.run("sketch.line", json!({"points": [[200, 0], [240, 0], [240, 30]], "ids": ["c1", "c2"]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"sketch": "Chain", "curves": ["c1", "c2"], "distance": 20})).unwrap();
    let doc = &app.session.doc;
    let id_of = |name: &str| doc.find_feature(name).map(|f| f.id).unwrap_or_else(|| panic!("no {name}"));
    let of = |ty: &str| doc.features.iter().find(|f| f.kind.type_name() == ty).map(|f| f.id).unwrap_or_else(|| panic!("no {ty}"));
    let flanges = [of("BaseFlangeFeature"), of("ContourFlangeFeature")];
    for (flange, sketch) in flanges.into_iter().zip([id_of("Base"), id_of("Chain")]) {
        let items = crate::timeline::feature_items(&app, flange);
        let edit = find(&items, "Edit Profile Sketch");
        assert!(edit.enabled);
        assert_eq!(edit.params, Some(json!({"sketch": sketch})));
    }
}

/// What Select All does on a design with more shown bodies than `select.set` takes: the
/// whole-body scope. The tests below take it on small designs, where Select All lists the bodies.
fn select_every_shown_body(app: &mut SolveApp) {
    app.session.clear_selection();
    app.session.selection_all_bodies = true;
}

#[test]
fn a_whole_body_selection_names_every_shown_body_for_the_menus_and_hide_takes_them_all() {
    let mut app = sample_app();
    app.run("solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    app.run("solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    select_every_shown_body(&mut app);
    // The menus build their body lists here: a whole-body selection names every shown body.
    let shown: Vec<String> = app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let bodies = context_menu::sel_bodies(&app);
    assert_eq!(bodies, shown, "every shown body, in the world's order");
    // Show/Hide then takes them all in one step (this was the "items must list ..." refusal).
    app.run("browser.visibility", json!({"items": bodies, "visible": false})).unwrap();
    let hidden = &app.session.visibility.hidden_bodies;
    for name in &shown {
        assert!(hidden.iter().any(|h| h == name), "{name} hidden: {hidden:?}");
    }
    // A body hidden afterwards leaves the scope, as it left the list before.
    assert_eq!(app.session.selected_count().unwrap(), 0, "both hidden: nothing shown is selected");
}

#[test]
fn a_whole_body_selection_then_appearance_covers_every_shown_body() {
    let mut app = sample_app();
    app.run("solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    app.run("solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    select_every_shown_body(&mut app);
    let bodies = context_menu::sel_bodies(&app);
    app.run("appearance.assign", json!({"bodies": bodies, "color": "#208040"})).unwrap();
    for name in ["Block", "Spare"] {
        assert!(app.session.doc.appearances.bodies.contains_key(name), "{name} took the appearance");
    }
}

#[test]
fn a_whole_body_selection_preselects_every_shown_body_for_move() {
    use crate::selection::SelectionExt;
    let mut app = sample_app();
    app.run("solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    app.run("solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    select_every_shown_body(&mut app);
    app.start("solid.move");
    let d = app.dialog.as_ref().expect("the Move dialog opened");
    let shown: Vec<String> = app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(d.inputs[0].items.body_names(), shown, "a whole-body selection preselects every shown body");
}

#[test]
fn a_whole_body_selection_holds_every_shown_body_and_ctrl_click_takes_one_out() {
    let mut app = sample_app();
    app.run("solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    app.run("solid.box", json!({"body_name": "Spare", "corner": [30, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    select_every_shown_body(&mut app);
    // A right-click on a body the scope covers keeps the selection for the menu.
    assert!(crate::selection::holds_body(&app.session, "Spare"), "Select All holds every shown body");
    // Ctrl+click on one of them leaves the others selected.
    crate::viewport::select(&mut app, Some(solidcraft_engine::Sel::Body { name: "Spare".into() }), true, true);
    let others: Vec<solidcraft_engine::Sel> = app
        .session
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .filter(|b| b.name != "Spare")
        .map(|b| solidcraft_engine::Sel::Body { name: b.name.clone() })
        .collect();
    assert_eq!(app.session.selection, others);
    assert!(!app.session.selection_all_bodies);
}

/// Opacity's rows: Custom Opacity, a line, then 0% to 100% by tens.
fn opacity_rows() -> Vec<String> {
    let mut rows = vec!["Custom Opacity".to_string(), String::new()];
    rows.extend((0..=10).map(|n| format!("{}%", n * 10)));
    rows
}

fn opacity_of(app: &SolveApp, t: &Target) -> Item {
    let rows = context_menu::items(app, t);
    let at = rows.iter().position(|i| i.label == "Show/Hide").unwrap_or_else(|| panic!("no Show/Hide for {t:?}"));
    let item = rows[at + 1].clone();
    assert_eq!((item.id.as_str(), item.label.as_str(), item.enabled), ("ui.opacity", "Opacity", true), "directly under Show/Hide: {t:?}");
    let labels: Vec<String> = item.children.iter().map(|i| if i.is_sep() { String::new() } else { i.label.clone() }).collect();
    assert_eq!(labels, opacity_rows());
    item
}

fn current(item: &Item) -> Vec<String> {
    item.children.iter().filter(|i| i.checked == Some(true)).map(|i| i.label.clone()).collect()
}

#[test]
fn opacity_is_under_show_hide_of_bodies_faces_edges_components_and_placements() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    app.run("component.create", json!({"name": "K"})).unwrap();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "KB"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let k = app.session.doc.components.iter().find(|c| c.name == "K").unwrap().id;
    let first = app.session.doc.occurrence_of(k).unwrap().id;
    let second = app.run("occurrence.copy", json!({"occurrence": first, "translate": [0, 30, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    for t in [
        Target::Body { name: "Block".into() },
        Target::Component { id: 0 },
        Target::Component { id: k },
        Target::Occurrence { path: vec![first] },
        Target::Occurrence { path: vec![second] },
    ] {
        assert_eq!(current(&opacity_of(&app, &t)), ["100%"], "{t:?}");
    }
    for item in [
        json!({"type": "body", "name": "Block"}),
        json!({"type": "face", "body": "Block", "point": [5, 5, 10]}),
        json!({"type": "edge", "body": "Block", "point": [5, 0, 10]}),
    ] {
        app.run("select.set", json!({"items": [item]})).unwrap();
        opacity_of(&app, &Target::Viewport);
        act(&mut app, &Target::Viewport, "40%");
        assert_eq!(app.session.visibility.opacity.body("Block"), 40, "{item}");
        assert_eq!(current(&opacity_of(&app, &Target::Viewport)), ["40%"]);
        act(&mut app, &Target::Viewport, "100%");
        assert!(app.session.visibility.opacity.is_empty());
    }
    // One placement, not its copy; a percentage between the tens checks Custom Opacity.
    act(&mut app, &Target::Occurrence { path: vec![second] }, "30%");
    assert_eq!((app.session.visibility.opacity.placement(&[first]), app.session.visibility.opacity.placement(&[second])), (100, 30));
    app.run("browser.opacity", json!({"percent": 35, "paths": [[second]]})).unwrap();
    assert_eq!(current(&opacity_of(&app, &Target::Occurrence { path: vec![second] })), ["Custom Opacity"]);
    assert_eq!(current(&opacity_of(&app, &Target::Occurrence { path: vec![first] })), ["100%"]);
    // Nowhere else.
    app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.features.iter().find(|f| f.name == "S").unwrap().id;
    for t in [Target::Sketch { id: sketch }, Target::OriginPlane { name: "XY".into() }, Target::OriginAxis { name: "X".into() }] {
        assert!(context_menu::entries(&app, &t).iter().all(|i| i.id != "ui.opacity"), "{t:?}");
    }
}

#[test]
fn opacity_of_a_selected_row_sets_the_selection_and_of_another_row_only_itself() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (i, name) in ["A", "B", "C"].iter().enumerate() {
        app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20 * i, 0, 0], "body_name": name})).unwrap();
    }
    app.run("select.set", json!({"items": [{"type": "body", "name": "A"}, {"type": "body", "name": "B"}]})).unwrap();
    act(&mut app, &Target::Body { name: "A".into() }, "20%");
    let set = |app: &SolveApp| ["A", "B", "C"].map(|b| app.session.visibility.opacity.body(b));
    assert_eq!(set(&app), [20, 20, 100]);
    act(&mut app, &Target::Body { name: "C".into() }, "0%");
    assert_eq!(set(&app), [20, 20, 0]);
    // Different percentages mark none.
    app.run("select.set", json!({"items": [{"type": "body", "name": "A"}, {"type": "body", "name": "C"}]})).unwrap();
    assert_eq!(current(&opacity_of(&app, &Target::Body { name: "A".into() })), Vec::<String>::new());
    let undo = app.session.undo.len();
    act(&mut app, &Target::Body { name: "A".into() }, "100%");
    assert_eq!((set(&app), app.session.undo.len()), ([100, 20, 100], undo + 1), "one undo step");
}

/// #42624: a key given to Toggle See-Through switches the selected bodies and Browser rows.
#[test]
fn toggle_see_through_switches_what_is_selected() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("A", 0), ("B", 20)] {
        app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0], "body_name": name})).unwrap();
    }
    let set = |app: &SolveApp| ["A", "B"].map(|b| app.session.visibility.opacity.body(b));
    app.session.clear_selection();
    app.start("browser.see_through");
    assert_eq!(set(&app), [100, 100], "nothing selected");
    app.run("select.set", json!({"items": [{"type": "edge", "body": "A", "point": [2, 0, 5]}]})).unwrap();
    app.start("browser.see_through");
    assert_eq!(set(&app), [40, 100]);
    assert!(app.dialog.is_none() && !crate::opacity_menu::asking(&app), "it asks nothing");
    app.start("browser.see_through");
    assert_eq!(set(&app), [100, 100]);
}

/// The check is on the percentage's own row, or on Custom Opacity when it has none; choosing
/// another moves it, and undo moves it back.
#[test]
fn opacity_checks_the_row_of_the_percentage_set() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for (name, x) in [("A", 0), ("B", 20)] {
        app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0], "body_name": name})).unwrap();
    }
    let a = Target::Body { name: "A".into() };
    let set = |app: &mut SolveApp, percent: u8| drop(app.run("browser.opacity", json!({"percent": percent, "bodies": ["A"]})).unwrap());
    let checked = |app: &SolveApp| current(&opacity_of(app, &Target::Body { name: "A".into() }));
    for percent in 0..=100u8 {
        set(&mut app, percent);
        let row = if percent % 10 == 0 { format!("{percent}%") } else { "Custom Opacity".to_string() };
        assert_eq!(checked(&app), [row], "{percent}%");
    }
    set(&mut app, 35);
    act(&mut app, &a, "70%");
    assert_eq!(checked(&app), ["70%"], "choosing another takes the check off Custom Opacity");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(checked(&app), ["Custom Opacity"]);
    set(&mut app, 40);
    assert_eq!(checked(&app), ["40%"], "a custom percentage with a row of its own checks that row");
    // Both selected: the same custom percentage checks it, different ones check nothing.
    app.run("select.set", json!({"items": [{"type": "body", "name": "A"}, {"type": "body", "name": "B"}]})).unwrap();
    app.run("browser.opacity", json!({"percent": 35, "bodies": ["A", "B"]})).unwrap();
    assert_eq!(checked(&app), ["Custom Opacity"]);
    set(&mut app, 36);
    assert_eq!(checked(&app), Vec::<String>::new());
}

/// A root body, a part with a nested part placed twice inside it, and the part placed twice:
/// the nested bodies stand in four placements. With `moved`, the first placement of the part
/// is ungrounded and moved without capture (an uncaptured move).
fn placed_assembly(moved: bool) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    let script = json!({"commands": [
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 5, "corner": [-60, 0, 0], "body_name": "Base"}},
        {"command": "component.create", "params": {"name": "Sub"}},
        {"command": "solid.box", "params": {"length": 30, "width": 30, "height": 30, "corner": [0, 0, 0], "body_name": "SubBox"}},
        {"command": "component.create", "params": {"name": "Leaf", "parent": "Sub"}},
        {"command": "solid.cylinder", "params": {"radius": 5, "height": 20, "base": [40, 10, 0], "axis": "Z", "body_name": "LeafPin"}},
        {"command": "component.activate", "params": {"component": "Sub"}},
        {"command": "occurrence.copy", "params": {"component": "Leaf", "translate": [0, 0, 50]}},
        {"command": "component.activate", "params": {"component": "root"}},
        {"command": "occurrence.copy", "params": {"component": "Sub", "translate": [200, 0, 0]}}
    ]});
    h.app.session.run_script(&script).unwrap();
    if moved {
        let first = h.app.session.doc.occurrences.iter().find(|o| o.parent == 0).unwrap().clone();
        if first.grounded {
            h.app.run("occurrence.ground", json!({"occurrence": first.id, "grounded": false})).unwrap();
        }
        h.app.run("occurrence.move", json!({"occurrence": first.id, "translate": [7, 0, 0], "capture": false})).unwrap();
        assert!(!h.app.session.pending_moves.is_empty(), "the move must stay uncaptured");
    }
    h.frames(3);
    h
}

/// The placement table gives, for every body, what the one-body functions give: the root body,
/// nested components, several placements of one component, and with an uncaptured move; also
/// under another active component, where the pick depth changes.
#[test]
fn placement_table_answers_like_the_one_body_functions() {
    use crate::dialogs::{PlacementPaths, body_placement_path, occurrence_path_of_body};
    for moved in [false, true] {
        let mut h = placed_assembly(moved);
        let names: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert!(names.len() >= 7, "root body, two part bodies, four nested bodies: {names:?}");
        let sub = h.app.session.doc.find_component("Sub").unwrap();
        for (active, path) in [(0, None), (sub, None), (sub, Some(vec![h.app.session.doc.occurrences.iter().find(|o| o.parent == 0).unwrap().id]))] {
            h.app.session.active_component = active;
            h.app.session.active_occurrence_path = path;
            let s = &h.app.session;
            let mut table = PlacementPaths::new(s);
            let (mut roots, mut nested) = (0, 0);
            for name in names.iter().map(String::as_str).chain(["no such body"]) {
                let full = body_placement_path(s, name);
                assert_eq!(table.full_path(name), full, "full path of {name} (moved={moved})");
                assert_eq!(table.occurrence_path_of_body(name), occurrence_path_of_body(s, name), "pick of {name} (moved={moved})");
                match full {
                    None => roots += 1,
                    Some(p) if p.len() > 1 => nested += 1,
                    Some(_) => {}
                }
            }
            assert!(roots >= 2 && nested >= 4, "the fixture must cover a root body and nested placements: {roots} {nested}");
        }
    }
}

/// A menu for many selected bodies builds the placement table once, and not at all when the
/// first selected body is a root body.
#[test]
fn viewport_menu_builds_the_placement_table_once() {
    use crate::dialogs::PLACEMENT_TABLES_BUILT;
    let mut h = placed_assembly(false);
    let st = h.app.session.world_state().unwrap();
    let doc = &h.app.session.doc;
    let placed: Vec<String> = st.bodies.iter().filter(|b| doc.model_body_component(b) != 0).map(|b| b.name.clone()).collect();
    let root = st.bodies.iter().find(|b| doc.model_body_component(b) == 0).map(|b| b.name.clone()).unwrap();
    drop(st);
    assert!(placed.len() >= 6);
    let select = |h: &mut crate::scenario::Harness, names: &[String]| {
        h.app.session.selection = names.iter().map(|name| solidcraft_engine::Sel::Body { name: name.clone() }).collect();
        PLACEMENT_TABLES_BUILT.with(|n| n.set(0));
        drop(context_menu::items(&h.app, &Target::Viewport));
        PLACEMENT_TABLES_BUILT.with(|n| n.get())
    };
    assert_eq!(select(&mut h, &placed), 1);
    assert_eq!(select(&mut h, std::slice::from_ref(&root)), 0, "a root body has no table");
}

/// Two components can each hold a plane of one name. Show/Hide on the row of one that is not
/// selected acts on that row alone, not on what is selected beside its namesake.
#[test]
fn show_hide_on_a_plane_row_tells_a_selected_namesake_apart() {
    let mut app = sample_app();
    app.run("component.create", json!({"name": "L", "activate": true})).unwrap();
    app.run("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"})).unwrap();
    app.run("component.create", json!({"name": "R", "parent": 0, "activate": true})).unwrap();
    app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"})).unwrap();
    app.run("construct.plane.offset", json!({"base": "XY", "offset": 15, "name": "Upper"})).unwrap();
    let mids: Vec<u64> = app.session.doc.features.iter().filter(|f| f.name == "Mid").map(|f| f.id).collect();
    let upper = app.session.doc.find_feature("Upper").unwrap().id;
    app.run("select.set", json!({"items": [{"type": "feature", "id": mids[1]}, {"type": "feature", "id": upper}]})).unwrap();
    act(&mut app, &Target::Plane { id: mids[0] }, "Show/Hide");
    assert!(!app.session.visibility.hidden_origin.iter().any(|n| n == "Upper"), "{:?}", app.session.visibility.hidden_origin);
    // The same with the namesake picked as a plane, which carries its feature id.
    app.run("select.set", json!({"items": [{"type": "plane", "name": "Mid", "feature": mids[1]}, {"type": "feature", "id": upper}]})).unwrap();
    act(&mut app, &Target::Plane { id: mids[0] }, "Show/Hide");
    assert!(!app.session.visibility.hidden_origin.iter().any(|n| n == "Upper"), "{:?}", app.session.visibility.hidden_origin);
}

/// A face of a locked body is not moved from the right-click list: the row is left out, as the
/// body's own Move/Copy is off for it.
#[test]
fn a_locked_bodys_face_has_no_move_copy() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.session.selection = vec![solidcraft_engine::Sel::Face { body: "Body1".into(), index: 0, point: Vec3::new(3.0, 5.0, 20.0) }];
    assert!(find(&context_menu::items(&app, &Target::Viewport), "Move/Copy Face").enabled, "an unlocked body's face");
    app.session.visibility.locked_bodies.push("Body1".into());
    assert!(context_menu::items(&app, &Target::Viewport).iter().all(|i| i.label != "Move/Copy Face"), "a locked body's face");
}

/// #45699: a face right-click menu on a placed component offers both `solid.move` (for the face)
/// and `occurrence.move` (for the occurrence); they must have distinct labels saying what each
/// moves, and a mixed face+body selection keeps `Move/Copy` because `solid.move` moves the body.
#[test]
fn face_menu_distinguishes_move_copy_rows() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    s.execute("component.from_bodies", &json!({"bodies": ["Body1"]})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    let body_name = app.session.world_state().unwrap().bodies[0].name.clone();
    app.session.selection = vec![solidcraft_engine::Sel::Face { body: body_name.clone(), index: 0, point: Vec3::new(3.0, 5.0, 20.0) }];

    let flat = context_menu::items(&app, &Target::Viewport);
    assert_eq!(flat.iter().filter(|i| i.id == "solid.move").map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Move/Copy Face"]);
    assert_eq!(flat.iter().filter(|i| i.id == "occurrence.move").map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Move/Copy Occurrence"]);
    assert!(flat.iter().all(|i| i.label != "Move/Copy"), "no ambiguous Move/Copy row on a face menu: {flat:?}");

    let shown = context_menu::shown(&app, &Target::Viewport);
    let top_move = shown.iter().find(|i| i.id == "solid.move").expect("solid.move at top");
    assert_eq!(top_move.label, "Move/Copy Face");
    let modify = shown.iter().find(|i| i.id == "ui.menu.modify").expect("Modify submenu");
    let occ_move = modify.children.iter().find(|i| i.id == "occurrence.move").expect("occurrence.move in Modify");
    assert_eq!(occ_move.label, "Move/Copy Occurrence");

    // With a body also selected, `solid.move` moves the body rather than the face.
    app.session.selection.push(solidcraft_engine::Sel::Body { name: body_name.clone() });
    let mixed = context_menu::items(&app, &Target::Viewport);
    assert_eq!(mixed.iter().filter(|i| i.id == "solid.move").map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Move/Copy"]);

    // With only the body selected (or in the Browser), `ui.moveBodies` stays `Move/Copy`.
    app.session.selection = vec![solidcraft_engine::Sel::Body { name: body_name.clone() }];
    for target in [Target::Viewport, Target::Body { name: body_name.clone() }] {
        let rows = context_menu::items(&app, &target);
        assert_eq!(rows.iter().filter(|i| i.id == "ui.moveBodies").map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Move/Copy"]);
    }

    // With faces from two different bodies selected, `start_on_face` falls back to moving bodies.
    app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [50, 0, 0]})).unwrap();
    let other_body = app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| n != &body_name).expect("second body");
    app.session.selection = vec![
        solidcraft_engine::Sel::Face { body: body_name, index: 0, point: Vec3::new(3.0, 5.0, 20.0) },
        solidcraft_engine::Sel::Face { body: other_body, index: 0, point: Vec3::new(53.0, 5.0, 20.0) },
    ];
    let two_bodies = context_menu::items(&app, &Target::Viewport);
    assert_eq!(two_bodies.iter().filter(|i| i.id == "solid.move").map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Move/Copy"]);
}

/// The menu row `label` of a component's Browser menu (in flyout `flyout`, if given): the key it
/// shows, read from the open menu as `ui.menu` reports it.
fn component_row_key(h: &mut crate::scenario::Harness, component: u64, flyout: Option<&str>, label: &str) -> String {
    context_menu::open_for(&mut h.app, pos2(300.0, 200.0), Target::Component { id: component });
    h.frames(2);
    let menu = context_menu::describe(&h.app);
    context_menu::close(&mut h.app);
    let top = menu["items"].as_array().cloned().unwrap_or_default();
    let rows = match flyout {
        Some(f) => top.iter().find(|r| r["label"] == f).and_then(|r| r["children"].as_array().cloned()).unwrap_or_default(),
        None => top,
    };
    let row = rows.iter().find(|r| r["label"] == label).unwrap_or_else(|| panic!("no `{label}` in {menu}"));
    row["shortcut"].as_str().unwrap_or_default().to_string()
}

/// #35620: a menu row names the key that runs its command now, never the key the command is
/// registered with. With M given to Measure, a component's Move/Copy in the Browser has no key and
/// its row names none; with V given to Move/Copy the row names V. The Appearance row likewise.
#[test]
fn a_component_menu_names_the_keys_the_user_bound() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let b = body(&h.app);
    h.app.run("component.from_bodies", json!({"bodies": [b]})).unwrap();
    let c = h.app.session.doc.components[0].id;
    assert_eq!(component_row_key(&mut h, c, None, "Move/Copy"), "M", "out of the box Move/Copy is on M");

    let bound = h.call("ui.shortcut", json!({"command": "inspect.measure", "key": "M", "replace": true}));
    assert!(bound["error"].is_null(), "{bound}");
    assert_eq!(crate::keymap::keys(&h.app, "solid.move"), Vec::<String>::new(), "Move/Copy lost M to Measure");
    assert_eq!(component_row_key(&mut h, c, None, "Move/Copy"), "", "Move/Copy has no key left: its row names none");

    let bound = h.call("ui.shortcut", json!({"command": "solid.move", "key": "V", "replace": true}));
    assert!(bound["error"].is_null(), "{bound}");
    assert_eq!(component_row_key(&mut h, c, None, "Move/Copy"), "V", "the row names the key the user gave Move/Copy");

    assert_eq!(component_row_key(&mut h, c, Some("Component"), "Appearance"), "A");
    let bound = h.call("ui.shortcut", json!({"command": "appearance.assign", "key": "Shift+P", "replace": true}));
    assert!(bound["error"].is_null(), "{bound}");
    assert_eq!(component_row_key(&mut h, c, Some("Component"), "Appearance"), crate::ui_kit::chord_label("Shift+P"));
}

/// #35620: the key a row shows is the one that runs the command where the view is. In a sketch M
/// runs Sketch Move, so the model's Move/Copy names no M there; with Keep model keys out of
/// sketches on, that preference keeps a model command's key from running in a sketch, so it is not
/// shown there either. A key whose command is merely not available here still shows, as on a
/// greyed row (Erase Stroke's Shift+W outside the 3D Brush, `sketch_shortcut_tests`).
#[test]
fn a_rows_key_is_the_one_that_runs_it_where_the_view_is() {
    use crate::keymap::{command_for, display_for};
    let mut h = crate::scenario::Harness::new();
    assert_eq!(display_for(&h.app, "solid.move").as_deref(), Some("M"));
    assert_eq!(display_for(&h.app, "solid.extrude").as_deref(), Some("E"));
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    assert_eq!(command_for(&h.app, "M"), Some("sketch.move"));
    assert_eq!(display_for(&h.app, "sketch.move").as_deref(), Some("M"));
    assert_eq!(display_for(&h.app, "solid.move"), None, "M runs Sketch Move here");
    assert_eq!(display_for(&h.app, "solid.extrude").as_deref(), Some("E"), "E still extrudes from a sketch");
    h.app.preferences.sketch_keys_only = true;
    assert_eq!(command_for(&h.app, "E"), None);
    assert_eq!(display_for(&h.app, "solid.extrude"), None, "a key the preference keeps out of the sketch is not shown");
    assert_eq!(display_for(&h.app, "inspect.measure").as_deref(), Some("I"), "Measure's key works in a sketch too");
}

/// Show/Hide (V) with a component and a body picked hides both in one undo step.
#[test]
fn show_hide_of_a_component_and_a_body_is_one_undo_step() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Loose"})).unwrap();
    app.run("component.create", json!({"name": "Part"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let path = app.session.occurrence_children(&[]).unwrap().into_iter().next().expect("the component's placement").path;
    app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: path.clone() }, solidcraft_engine::Sel::Body { name: "Loose".into() }];
    let hidden = |app: &SolveApp| (app.session.occurrence_hidden(&path), app.session.visibility.hidden_bodies.contains(&"Loose".to_string()));
    let before = app.session.undo.len();
    context_menu::toggle_visibility(&mut app);
    assert_eq!(hidden(&app), (true, true), "both are hidden");
    assert_eq!(app.session.undo.len(), before + 1, "one undo step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(hidden(&app), (false, false), "one Undo shows both again");
}

/// Three parts made from bodies of the design, and the first placed once more inside the second.
fn parts_from_bodies() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (k, name) in ["A", "B", "C"].into_iter().enumerate() {
        h.app
            .run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20 * k, 0, 0], "operation": "new", "body_name": name}))
            .unwrap();
    }
    h.app.run("component.from_bodies", json!({"bodies": ["A", "B", "C"]})).unwrap();
    h.frames(3);
    h
}

/// An open component menu is built again in every frame. Whether the component can be extracted
/// is asked once, and starting Move on a placement asks nothing (#46639).
#[test]
fn an_open_component_menu_asks_once_whether_it_can_be_extracted() {
    let asked = || context_menu::EXTRACT_CHECKS.with(|n| n.replace(0));
    let mut h = parts_from_bodies();
    let (component, occurrence) = h.app.session.doc.occurrences.iter().find(|o| !o.grounded).map(|o| (o.component, o.id)).unwrap();
    for target in [Target::Occurrence { path: vec![occurrence] }, Target::Component { id: component }, Target::Component { id: 0 }] {
        // Changed, so nothing is known.
        h.app.run("component.rename", json!({"component": component, "name": format!("{target:?}")})).unwrap();
        h.frames(1);
        asked();
        let opened = h.call("ui.menu", json!({"x": 300, "y": 300, "target": target}));
        assert_eq!(opened["ok"], true, "{opened}");
        h.frames(8);
        assert!(h.app.viewport.context_menu.is_some(), "the menu stays open");
        assert_eq!(asked(), 1, "{target:?}");
        context_menu::close(&mut h.app);
        h.frames(1);
    }
    h.app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: vec![occurrence] }];
    asked();
    h.app.start("solid.move");
    assert_eq!(crate::dialogs_move::moving(&h.app), Some(vec![occurrence]));
    assert_eq!(asked(), 0, "Move needs no answer");
}

/// The kept answers are those the check gives now, after everything that can change them.
#[test]
fn kept_extract_answers_follow_the_design() {
    let mut h = parts_from_bodies();
    let parts: Vec<(u64, u64)> = h.app.session.doc.occurrences.iter().map(|o| (o.component, o.id)).collect();
    let (a, b) = (parts[0], parts[1]);
    let mut seen = std::collections::BTreeSet::new();
    let mut check = |app: &SolveApp, what: &str| {
        for (c, _) in &parts {
            let tip = |id: &str| {
                let item = context_menu::entries(app, &Target::Component { id: *c }).into_iter().find(|i| i.id == id);
                item.map(|i| (i.enabled, i.tip))
            };
            if !app.session.doc.components.iter().any(|x| x.id == *c) || app.session.doc.links.contains_key(c) {
                continue;
            }
            let why = app.session.extract_refusal(*c);
            assert_eq!(tip("ui.extractComponent"), Some((why.is_none(), why.clone())), "{what}");
            seen.extend(why);
        }
        let split = context_menu::entries(app, &Target::Component { id: 0 }).into_iter().find(|i| i.id == "ui.splitPartFiles").unwrap();
        let why = crate::linked_source::split_refusal(app);
        assert_eq!((split.enabled, split.tip), (why.is_none(), why), "{what}");
    };
    check(&h.app, "made");
    let feature = h.app.session.doc.features[0].id;
    let steps = [
        ("component.rename", json!({"component": a.0, "name": "Lid"})),
        // A cut of two parts at once: neither can go, for a reason that names the feature.
        (
            "solid.box",
            json!({"length": 40, "width": 2, "height": 2, "corner": [-5, 4, 4], "operation": "cut", "targets": ["A", "B"], "name": "Slot"}),
        ),
        ("timeline.group", json!({"features": [feature], "name": "First"})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
        ("body.rename", json!({"body": "A", "name": "Shell"})),
        ("timeline.rollback", json!({"position": 2})),
        ("timeline.rollback", json!({"position": 99})),
        ("occurrence.move", json!({"occurrence": b.1, "translate": [0, 30, 0], "capture": false})),
        ("component.capture_position", json!({})),
        ("solid.fillet", json!({"body": "B", "edges": [[20, 30, 5]], "radius": 500})),
        ("edit.undo", json!({})),
        ("component.delete", json!({"component": a.0})),
        ("edit.undo", json!({})),
    ];
    let mut refused = Vec::new();
    for (id, p) in steps {
        let ran = h.app.run(id, p);
        refused.extend(ran.err());
        check(&h.app, id);
    }
    // Changed in place, as some commands do.
    let was = h.app.session.extract_refusal(b.0);
    h.app.session.doc_mut().marker = Some(2);
    assert_ne!(h.app.session.extract_refusal(b.0), was);
    check(&h.app, "in place");
    h.app.session.doc_mut().marker = None;
    check(&h.app, "back in place");
    // A check beside the window that finds a feature failing.
    h.app.session.model.results[1].error = Some("no longer valid".into());
    check(&h.app, "failing later");
    h.app.session.model.results[1].error = None;
    check(&h.app, "sound again");
    // Another design in the window, with the same ids.
    h.app.session.doc_mut().marker = Some(2);
    check(&h.app, "not to be extracted");
    let mut other = parts_from_bodies();
    std::mem::swap(&mut h.app.session, &mut other.app.session);
    check(&h.app, "another design");
    // A design with a file can be split.
    h.app.session.path = Some("parts.sc".into());
    check(&h.app, "with a file");
    assert!(seen.len() >= 3, "{seen:?}, {refused:?}");
}

/// Move finds its entry without building the menu: the same entry, for every placement.
#[test]
fn move_starts_from_the_entry_the_menu_shows() {
    let mut h = parts_from_bodies();
    let at: Vec<u64> = h.app.session.doc.occurrences.iter().map(|o| o.id).collect();
    let parts: Vec<u64> = h.app.session.doc.occurrences.iter().map(|o| o.component).collect();
    h.app.run("component.activate", json!({"component": parts[1]})).unwrap();
    h.app.run("component.create", json!({"name": "Inner"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("occurrence.copy", json!({"occurrence": at[1], "translate": [0, 50, 0]})).unwrap();
    h.app.run("occurrence.ground", json!({"occurrence": at[0], "grounded": true})).unwrap();
    h.app.run("joint.rigid_group", json!({"occurrences": [at[1], at[2]]})).unwrap();
    let doc = h.app.session.doc.clone();
    let mut paths: Vec<Vec<u64>> = doc.occurrences.iter().filter(|o| o.parent == 0).map(|o| vec![o.id]).collect();
    for top in paths.clone() {
        let inside = doc.occurrences.iter().find(|o| Some(&o.id) == top.last()).unwrap().component;
        paths.extend(doc.occurrences.iter().filter(|o| o.parent == inside).map(|o| vec![top[0], o.id]));
    }
    assert!(paths.iter().any(|p| p.len() == 2), "{paths:?}");
    let mut offered = [0, 0];
    for picked in [vec![], vec![paths[0].clone()], paths.clone()] {
        h.app.session.selection = picked.iter().map(|path| solidcraft_engine::Sel::Occurrence { path: path.clone() }).collect();
        for path in paths.iter().chain([&vec![9999]]) {
            let menu = context_menu::items(&h.app, &Target::Occurrence { path: path.clone() }).into_iter().find(|i| i.id == "ui.moveOccurrence");
            let alone = context_menu::move_occurrence_item(&h.app, path);
            let of = |i: Option<&Item>| i.map(|i| (i.id.clone(), i.params.clone(), i.enabled));
            assert_eq!(of(alone.as_ref()), of(menu.as_ref()), "{path:?} of {picked:?}");
            offered[usize::from(alone.is_some_and(|i| i.enabled))] += 1;
        }
    }
    assert!(offered.iter().all(|n| *n > 1), "on and off: {offered:?}");
}
