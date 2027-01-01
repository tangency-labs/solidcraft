//! The Delete window: it opens on a delete that isn't clean (#29204), offers faces, bodies,
//! components and features wherever it was opened from, and lists what else goes and what fails.
//! The component menu has Remove beside Delete.

use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;

use crate::context_menu::{self, Target};
use crate::dialogs::Kind;
use crate::dialogs_delete::{Form, What};
use crate::scenario::Harness;

/// Components A and B with a box each, and a sketch on B's top face, which a delete of B breaks.
fn two_parts() -> Harness {
    let mut h = Harness::new();
    for (name, x) in [("A", 0), ("B", 40)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}body")})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane": {"face": [50, 10, 10]}, "name": "OnB"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 3})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h
}

/// The placement of the component named `name`.
fn placement(h: &Harness, name: &str) -> u64 {
    let doc = &h.app.session.doc;
    let component = doc.components.iter().find(|c| c.name == name).unwrap().id;
    doc.occurrences.iter().find(|o| o.component == component).unwrap().id
}

/// The number of bodies the design shows.
fn shown(h: &Harness) -> usize {
    h.app.session.world_state().unwrap().bodies.len()
}

/// The names of the features that fail.
fn failing(h: &Harness) -> Vec<String> {
    h.app.session.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect()
}

/// A component's menu has Remove under Delete. It runs at once, as nothing can fail from it.
#[test]
fn a_components_menu_removes_it() {
    let mut h = two_parts();
    let b = placement(&h, "B");
    let component = h.app.session.doc.components.iter().find(|c| c.name == "B").unwrap().id;
    let target = Target::Component { id: component };
    let item = context_menu::entries(&h.app, &target).into_iter().find(|i| i.label == "Remove").expect("Remove");
    context_menu::run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
    assert!(matches!(&h.app.session.doc.features.last().unwrap().kind, FeatureKind::Remove { occurrences, .. } if *occurrences == [b]));
    assert_eq!((shown(&h), failing(&h).len()), (1, 0));
}

/// Editing a Remove of a component in its window keeps the component on its list.
#[test]
fn editing_a_remove_keeps_its_components() {
    let mut h = two_parts();
    let b = placement(&h, "B");
    let id = h.app.run("solid.remove", json!({"occurrences": [b]})).unwrap()["feature"].as_u64().unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["params"]["occurrences"], json!([b]), "{commands:?}");
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    assert_eq!(shown(&h), 1);
}

/// Remove in the menu of a further placement takes out that one, and with several components picked
/// it takes out all of them, as Delete beside it does.
#[test]
fn a_menus_remove_acts_on_what_delete_does() {
    let mut h = two_parts();
    let second = h.app.run("occurrence.copy", json!({"component": "B", "translate": [0, 60, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let find = |h: &Harness, target: &Target| context_menu::entries(&h.app, target).into_iter().find(|i| i.label == "Remove").expect("Remove");
    let item = find(&h, &Target::Occurrence { path: vec![second] });
    assert_eq!(item.params, Some(json!({"occurrences": [second]})));

    let ids: Vec<u64> = ["A", "B"].iter().map(|name| h.app.session.doc.components.iter().find(|c| c.name == *name).unwrap().id).collect();
    h.app.tree.picked_components = ids.clone();
    let item = find(&h, &Target::Component { id: ids[0] });
    assert!(item.enabled);
    let deleted = crate::delete::selection_params(&h.app)["occurrences"].clone();
    assert_eq!(item.params, Some(json!({"occurrences": deleted})), "the placements Delete takes");
    context_menu::run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
    assert_eq!((shown(&h), failing(&h).len()), (1, 0), "B's further copy was not picked");
}

/// The Delete window's state, if it is open.
fn form(h: &Harness) -> Option<&Form> {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Delete(form)) => Some(form.as_ref()),
        _ => None,
    }
}

/// The icon the Delete window is on.
fn on(h: &Harness) -> Option<What> {
    form(h).map(|f| f.what)
}

/// What is picked in the Delete window.
fn picked(h: &Harness) -> Vec<Sel> {
    h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap_or_default()
}

/// The names the window lists under `key` (`deleted` or `would_fail`).
fn listed(h: &Harness, key: &str) -> Vec<String> {
    let pending = crate::dialogs_delete::pending(&h.app).expect("the Delete window");
    pending[key].as_array().unwrap().iter().map(|name| name.as_str().unwrap().to_string()).collect()
}

/// Click `handle`, then draw until the window's check of the new choice is in.
fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames_after_preview(4);
}

/// Delete `params` as the Delete key does, and draw what opens.
fn delete(h: &mut Harness, params: serde_json::Value) {
    crate::delete::request(&mut h.app, params);
    h.frames_after_preview(4);
}

/// The id of the feature named `name`.
fn feature(h: &Harness, name: &str) -> u64 {
    h.app.session.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no feature {name}")).id
}

/// The face at `at`, as a click on it picks it.
fn face(h: &Harness, at: [f64; 3]) -> Sel {
    crate::dialogs::face_sel(&h.app.session, crate::dialogs::Vec3::new(at[0], at[1], at[2])).expect("a face there")
}

/// A plate with a hole and a round on it, and a row of three pegs beside it.
fn plate_and_pegs() -> Harness {
    let mut h = Harness::new();
    for (command, params) in [
        ("solid.box", json!({"length": 40, "width": 20, "height": 10, "name": "Plate", "body_name": "Plate"})),
        ("solid.cylinder", json!({"base": [10, 10, -1], "radius": 3, "height": 20, "operation": "cut", "name": "Bore"})),
        ("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 50, 0], "name": "Peg", "body_name": "Peg"})),
        ("solid.pattern.rectangular", json!({"bodies": ["Peg"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"})),
        ("select.clear", json!({})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h
}

/// Deleting a component that a feature needs opens the window on Components with Delete chosen and
/// the feature that would fail listed. Delete does as it says, Remove takes the component out with
/// nothing failing, and "Delete these too" takes the feature along: each in one undo step.
#[test]
fn deleting_a_component_something_needs_lists_it_and_offers_remove() {
    for (choice, components, features) in [("", 1, true), ("delete:mode:remove", 2, true), ("dialog:delete:with_failing", 1, false)] {
        let mut h = two_parts();
        let b = placement(&h, "B");
        let undo = h.app.session.undo.len();
        delete(&mut h, json!({"occurrences": [b]}));
        assert_eq!(on(&h), Some(What::Components));
        assert!(form(&h).is_some_and(|f| !f.removes()), "Delete is chosen first");
        assert_eq!(picked(&h), [Sel::Occurrence { path: vec![b] }]);
        assert_eq!((listed(&h, "deleted"), listed(&h, "would_fail")), (vec![], vec!["OnB".to_string()]));
        assert!(crate::scenario::rect_of("dialog:named:will_fail:OnB").is_some(), "the window shows it");
        if !choice.is_empty() {
            click(&mut h, choice);
            assert_eq!(listed(&h, "would_fail"), Vec::<String>::new(), "{choice}");
        }
        assert_eq!(h.app.session.undo.len(), undo, "nothing changes before the answer");
        click(&mut h, "dialog:ok");
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!((shown(&h), h.app.session.undo.len()), (1, undo + 1), "{choice}");
        assert_eq!(failing(&h).is_empty(), !choice.is_empty(), "{choice}: {:?}", failing(&h));
        assert_eq!(h.app.session.doc.components.len(), components, "{choice}: Remove keeps the component");
        assert_eq!(h.app.session.doc.find_feature("OnB").is_some(), features, "{choice}");
    }
}

/// A delete that breaks nothing and takes nothing along still works at once, without a window:
/// a component with its own features in it, a feature nothing needs, and a body.
#[test]
fn a_clean_delete_asks_nothing() {
    let mut h = two_parts();
    let a = placement(&h, "A");
    delete(&mut h, json!({"occurrences": [a]}));
    assert!(h.app.dialog.is_none() && h.app.menu.confirm.is_none());
    assert!(!h.app.session.doc.occurrences.iter().any(|o| o.id == a), "gone at once");

    let mut h = plate_and_pegs();
    let row = feature(&h, "Row");
    delete(&mut h, json!({"items": [{"type": "feature", "id": row}]}));
    assert!(h.app.dialog.is_none() && h.app.session.doc.feature(row).is_none());
    delete(&mut h, json!({"items": [{"type": "body", "name": "Peg"}]}));
    assert!(h.app.dialog.is_none() && shown(&h) == 1, "a body is removed at once, as before");
}

/// Cancel, whatever was chosen in the window, keeps the design and brings the selection back.
#[test]
fn cancel_keeps_everything() {
    let mut h = two_parts();
    let b = placement(&h, "B");
    let selection = vec![Sel::Occurrence { path: vec![b] }];
    h.app.session.selection = selection.clone();
    let saved = h.app.session.doc.to_json();
    crate::delete::delete_selection(&mut h.app);
    h.frames_after_preview(4);
    for (handle, removes) in [("delete:mode:remove", true), ("delete:mode:delete", false), ("delete:mode:remove", true)] {
        click(&mut h, handle);
        assert_eq!(form(&h).map(Form::removes), Some(removes), "{handle}");
    }
    click(&mut h, "dialog:cancel");
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.selection, selection);
}

/// The four icons are there wherever the window comes from, and going to another one picks what
/// belongs to the pick: a hole's wall stands for its body and for the feature that cut it. Going
/// back brings the user's own pick back.
#[test]
fn every_icon_picks_what_belongs_to_the_pick() {
    let mut h = plate_and_pegs();
    let wall = face(&h, [13.0, 10.0, 5.0]);
    h.app.session.selection = vec![wall.clone()];
    h.app.start("face.delete");
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h)), (Some(What::Faces), vec![wall.clone()]));
    for option in ["delete.face", "delete.body", "delete.component", "delete.feature"] {
        assert!(crate::scenario::rect_of(&format!("dialog:ui.select:{option}")).is_some(), "{option}");
    }
    click(&mut h, "dialog:ui.select:delete.body");
    assert_eq!((on(&h), picked(&h)), (Some(What::Bodies), vec![Sel::Body { name: "Plate".into() }]));
    assert!(form(&h).is_some_and(Form::removes), "a body starts on Remove, as deleting one always did");
    click(&mut h, "dialog:ui.select:delete.component");
    assert_eq!((on(&h), picked(&h)), (Some(What::Components), vec![]), "the plate is in no component");
    assert!(crate::scenario::handle_at("dialog:ok").is_some());
    let features = h.app.session.doc.features.len();
    click(&mut h, "dialog:ok");
    assert!(h.app.dialog.is_some() && h.app.session.doc.features.len() == features, "nothing picked, nothing done");
    let bore = feature(&h, "Bore");
    click(&mut h, "dialog:ui.select:delete.feature");
    assert_eq!((on(&h), picked(&h)), (Some(What::Features), vec![Sel::Feature { id: bore }]));
    click(&mut h, "dialog:ui.select:delete.face");
    assert_eq!((on(&h), picked(&h)), (Some(What::Faces), vec![wall]));
}

/// The icons stay where they are whichever is chosen, though the pick row's label grows from
/// "Faces" to "Components": they don't move away from under the pointer. Nor do Delete and Remove,
/// though Remove has its tick only while Delete is chosen and would make something fail.
#[test]
fn the_icons_stay_in_place_when_another_is_chosen() {
    let mut h = plate_and_pegs();
    h.app.session.selection = vec![face(&h, [13.0, 10.0, 5.0])];
    h.app.start("face.delete");
    h.frames_after_preview(4);
    let at = |option: &str| crate::scenario::rect_of(&format!("dialog:ui.select:{option}")).expect("its icon");
    let first = at("delete.face");
    for option in ["delete.component", "delete.feature", "delete.body", "delete.face"] {
        click(&mut h, &format!("dialog:ui.select:{option}"));
        assert_eq!(at("delete.face"), first, "{option}");
    }

    let mut h = two_parts();
    let b = placement(&h, "B");
    delete(&mut h, json!({"occurrences": [b]}));
    let remove = || crate::scenario::rect_of("delete:mode:remove").expect("Remove");
    assert!(!listed(&h, "would_fail").is_empty(), "Remove has its tick");
    let ticked = remove();
    click(&mut h, "delete:mode:remove");
    assert!(form(&h).is_some_and(|f| f.removes()));
    assert_eq!(remove(), ticked, "without the tick");
}

/// Apply is there for faces alone (#36916), and after it the window has forgotten the faces that
/// went: another icon has nothing picked, rather than what they stood for.
#[test]
fn apply_goes_on_with_the_next_faces_and_forgets_the_last() {
    let mut h = plate_and_pegs();
    let undo = h.app.session.undo.len();
    h.app.session.selection = vec![face(&h, [13.0, 10.0, 5.0])];
    h.app.start("face.delete");
    h.frames_after_preview(4);
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h), h.app.session.undo.len()), (Some(What::Faces), vec![], undo + 1), "deleted, and open for the next");
    assert_eq!((listed(&h, "deleted"), listed(&h, "would_fail")), (vec![], vec![]));
    click(&mut h, "dialog:ui.select:delete.body");
    assert_eq!(picked(&h), []);
    assert!(h.widget("Apply").is_none(), "one delete of bodies closes the window");
}

/// Remove is greyed for faces and features, which can only be deleted.
#[test]
fn faces_and_features_can_only_be_deleted() {
    let mut h = plate_and_pegs();
    h.app.session.selection = vec![face(&h, [13.0, 10.0, 5.0])];
    h.app.start("face.delete");
    h.frames_after_preview(4);
    for option in ["delete.face", "delete.feature"] {
        click(&mut h, &format!("dialog:ui.select:{option}"));
        click(&mut h, "delete:mode:remove");
        assert!(form(&h).is_some_and(|f| !f.removes()), "{option}");
    }
}

/// The part of `ui.describe`'s `tree` whose id ends with `key`.
fn described<'a>(tree: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    if tree["id"].as_str().is_some_and(|id| id.ends_with(key)) {
        return Some(tree);
    }
    match tree {
        serde_json::Value::Array(all) => all.iter().find_map(|x| described(x, key)),
        serde_json::Value::Object(all) => all.values().find_map(|x| described(x, key)),
        _ => None,
    }
}

/// Another front end reads what the window lists, and the greyed Remove with its reason, and can't
/// choose it; where Remove can be chosen, it can.
#[test]
fn a_front_end_reads_the_lists_and_cant_choose_the_greyed_remove() {
    for (faces, status, removes) in [(true, "invalid", false), (false, "handled", true)] {
        let mut h = if faces { plate_and_pegs() } else { two_parts() };
        if faces {
            h.app.session.selection = vec![face(&h, [13.0, 10.0, 5.0])];
            h.app.start("face.delete");
            h.frames_after_preview(4);
        } else {
            let b = placement(&h, "B");
            delete(&mut h, json!({"occurrences": [b]}));
        }
        let reply = h.call("ui.describe", json!({}));
        let modules = reply["result"]["modules"].as_array().unwrap();
        let (module, action) = modules.iter().find_map(|m| Some((m, described(m, "/delete_action")?))).unwrap_or_else(|| panic!("{reply}"));
        assert_eq!(action.to_string().contains(tr!("delete.only_deleted")), faces, "{action}");
        assert_eq!(described(module, "/will_fail").is_some_and(|x| x.to_string().contains("OnB")), !faces, "{module}");
        let set = json!({"node": action["id"], "instance": module["instance"], "act": {"set": {"choice": ["1"]}}, "phase": "commit"});
        let (answer, _) = h.call_queued("ui.intent", set);
        assert!(answer.to_string().to_lowercase().contains(status), "{answer}");
        h.frames_after_preview(4);
        assert_eq!(form(&h).map(Form::removes), Some(removes));
    }
}

/// Deleting a feature others are built on lists them, and "Delete these too" takes them, and what
/// fails without those, in the same step.
#[test]
fn delete_these_too_follows_what_fails_next() {
    let mut h = Harness::new();
    for (command, params) in [
        ("solid.box", json!({"length": 40, "width": 20, "height": 10, "name": "Plate", "body_name": "Plate"})),
        ("sketch.create", json!({"plane": {"face": [20, 10, 10]}, "name": "OnPlate"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 3})),
        ("sketch.finish", json!({})),
        (
            "solid.extrude",
            json!({"profile": {"sketch": "OnPlate", "index": 0}, "distance": 5, "operation": "new", "name": "Pin", "body_name": "Pin"}),
        ),
        ("select.clear", json!({})),
    ] {
        h.app.run(command, params).unwrap();
    }
    let saved = h.app.session.doc.to_json();
    let plate = feature(&h, "Plate");
    delete(&mut h, json!({"items": [{"type": "feature", "id": plate}]}));
    assert_eq!(on(&h), Some(What::Features));
    assert!(listed(&h, "would_fail").contains(&"OnPlate".to_string()), "{:?}", listed(&h, "would_fail"));
    click(&mut h, "dialog:delete:with_failing");
    assert_eq!(listed(&h, "would_fail"), Vec::<String>::new());
    assert!(listed(&h, "deleted").contains(&"OnPlate".to_string()), "{:?}", listed(&h, "deleted"));
    click(&mut h, "dialog:ok");
    assert!(failing(&h).is_empty(), "{:?}", failing(&h));
    assert!(h.app.session.doc.find_feature("OnPlate").is_none());
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), saved, "one undo step");
}

/// A face its neighbours can't close opens the window on it instead of ending in a message. It
/// names what is in the way and Delete waits; its other icons still work on that pick.
#[test]
fn a_face_that_cant_go_offers_what_can() {
    let mut h = plate_and_pegs();
    let side = face(&h, [0.0, 10.0, 5.0]);
    h.app.session.selection = vec![side.clone()];
    let features = h.app.session.doc.features.len();
    crate::delete::delete_selection(&mut h.app);
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h)), (Some(What::Faces), vec![side]), "{:?}", h.app.status);
    assert!(h.app.status.as_ref().is_none_or(|s| !s.2), "no error in the messages: {:?}", h.app.status);
    let says = |target: &str| crate::scenario::rect_of(target).is_some();
    assert!(
        says("dialog:named:blocked_by") || says("dialog:report:refused"),
        "the window says it can't: {:?}, refused {:?}, own error {:?}, rows {:?}",
        h.app.preview.error,
        h.app.preview.refused,
        h.app.dialog.as_ref().map(|d| d.error.clone()),
        solidcraft_ui_registry::rects("dialog:")
    );
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames_after_preview(2);
    assert!(h.app.dialog.is_some() && h.app.session.doc.features.len() == features, "Delete waits");
    click(&mut h, "dialog:ui.select:delete.feature");
    assert_eq!(picked(&h), [Sel::Feature { id: feature(&h, "Plate") }]);
}

/// The Delete key on an edge, and on a sketch line picked outside its sketch, opens the window on
/// the feature it belongs to instead of an error.
#[test]
fn an_edge_and_a_sketch_line_stand_for_their_feature() {
    let mut h = plate_and_pegs();
    let rim = crate::dialogs::edge_sel(&h.app.session, crate::dialogs::Vec3::new(13.0, 10.0, 10.0)).expect("the hole's rim");
    h.app.session.selection = vec![rim];
    crate::delete::delete_selection(&mut h.app);
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h)), (Some(What::Features), vec![Sel::Feature { id: feature(&h, "Bore") }]), "{:?}", h.app.status);
    click(&mut h, "dialog:cancel");

    h.app.run("sketch.create", json!({"plane": "XY", "name": "Loose"})).unwrap();
    let line = h.app.run("sketch.line", json!({"points": [[0, -20], [30, -20]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    let loose = feature(&h, "Loose");
    h.app.session.selection = vec![Sel::SketchCurve { id: line, sketch: Some(loose) }];
    crate::delete::delete_selection(&mut h.app);
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h)), (Some(What::Features), vec![Sel::Feature { id: loose }]), "{:?}", h.app.status);
}

/// A pattern picked by one of its copies: Remove takes that copy, Delete on the body the whole
/// pattern, and Features names how many copies go with it.
#[test]
fn a_patterns_copy_goes_alone_or_with_its_pattern() {
    for whole in [false, true] {
        let mut h = plate_and_pegs();
        let row = feature(&h, "Row");
        let copy = h.app.session.model.state().bodies.iter().find(|b| b.feature == row).unwrap().name.clone();
        h.app.start("timeline.delete");
        h.frames_after_preview(3);
        assert_eq!((on(&h), picked(&h)), (Some(What::Bodies), vec![]), "nothing selected: bodies first");
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: copy }];
        h.frames_after_preview(4);
        if whole {
            click(&mut h, "dialog:ui.select:delete.feature");
            assert_eq!(picked(&h), [Sel::Feature { id: row }]);
            assert_eq!(listed(&h, "deleted"), ["2 copies"]);
        }
        click(&mut h, "dialog:ok");
        assert_eq!(shown(&h), if whole { 2 } else { 3 });
        assert_eq!(h.app.session.doc.feature(row).is_some(), !whole);
    }
}

/// Deleting a body takes the feature that made it, with every other body that one made: the window
/// names them before it does. Removing the body takes it alone and lists nothing.
#[test]
fn deleting_a_body_names_the_others_its_feature_made() {
    let mut h = plate_and_pegs();
    let row = feature(&h, "Row");
    let copies: Vec<String> = h.app.session.model.state().bodies.iter().filter(|b| b.feature == row).map(|b| b.name.clone()).collect();
    h.app.session.selection = vec![Sel::Body { name: copies[0].clone() }];
    h.app.start("solid.remove");
    h.frames_after_preview(4);
    assert_eq!((on(&h), listed(&h, "deleted")), (Some(What::Bodies), vec![]));
    click(&mut h, "delete:mode:delete");
    assert_eq!(listed(&h, "deleted"), [copies[1].clone()], "the other copy goes too");
    crate::dialogs::cancel(&mut h.app);

    // An extrude of two profiles, and of three, which no pattern made.
    for (count, says) in [(2, None), (3, Some("2 × Body"))] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Dots"})).unwrap();
        for i in 0..count {
            h.app.run("sketch.circle.center", json!({"center": [i * 20, 0], "radius": 3})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        let profiles: Vec<_> = (0..count).collect();
        h.app.run("solid.extrude", json!({"sketch": "Dots", "profiles": profiles, "distance": 5, "operation": "new", "name": "Pins"})).unwrap();
        let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names.len(), count);
        h.app.session.selection = vec![Sel::Body { name: names[0].clone() }];
        h.app.start("solid.remove");
        h.frames_after_preview(4);
        click(&mut h, "delete:mode:delete");
        assert_eq!(listed(&h, "deleted"), [says.map_or_else(|| names[1].clone(), str::to_string)]);
    }
}

/// Remove, started on a feature, a face or a component, removes: the feature and its component stay.
/// Started on nothing it can take (a sketch), it opens empty rather than deleting that.
#[test]
fn remove_starts_on_removing_whatever_is_selected() {
    let mut h = plate_and_pegs();
    let peg = feature(&h, "Peg");
    for pick in [Sel::Feature { id: peg }, face(&h, [2.5, 52.5, 5.0])] {
        h.app.session.selection = vec![pick.clone()];
        h.app.start("solid.remove");
        h.frames_after_preview(4);
        assert_eq!((on(&h), form(&h).map(Form::removes)), (Some(What::Bodies), Some(true)), "{pick:?}");
        let (bodies, features) = (shown(&h), h.app.session.doc.features.len());
        click(&mut h, "dialog:ok");
        assert_eq!((shown(&h), h.app.session.doc.features.len()), (bodies - 1, features + 1), "{pick:?}: a step takes the peg out");
        assert!(h.app.session.doc.feature(peg).is_some(), "{pick:?}");
        h.app.run("edit.undo", json!({})).unwrap();
    }

    let mut h = two_parts();
    let b = placement(&h, "B");
    h.app.session.selection = vec![Sel::Occurrence { path: vec![b] }];
    h.app.start("solid.remove");
    h.frames_after_preview(4);
    assert_eq!((on(&h), form(&h).map(Form::removes)), (Some(What::Components), Some(true)));
    crate::dialogs::cancel(&mut h.app);

    h.app.session.selection = vec![Sel::Feature { id: feature(&h, "OnB") }];
    h.app.start("solid.remove");
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h)), (Some(What::Bodies), vec![]), "a sketch has no body to remove");
}

/// Faces of several bodies, and faces with the history rolled back, say which faces go beyond the
/// pick as faces of one body do: a blind hole's floor goes with its wall.
#[test]
fn faces_that_go_along_are_listed_on_several_bodies_and_rolled_back() {
    for several in [true, false] {
        let mut h = Harness::new();
        for (name, x) in [("One", 0), ("Two", 50)] {
            h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
            let drill = json!({"base": [x + 20, 20, 5], "radius": 3, "height": 10, "operation": "cut", "targets": [name]});
            h.app.run("solid.cylinder", drill).unwrap();
        }
        if !several {
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 80, 0], "body_name": "Later"})).unwrap();
            let last = h.app.session.doc.features.len() - 1;
            h.app.run("timeline.rollback", json!({"position": last})).unwrap();
        }
        let walls: Vec<Sel> = [23.0, 73.0].into_iter().take(if several { 2 } else { 1 }).map(|x| face(&h, [x, 20.0, 7.5])).collect();
        h.app.session.selection = walls.clone();
        h.app.start("face.delete");
        h.frames_after_preview(4);
        assert_eq!((on(&h), picked(&h)), (Some(What::Faces), walls));
        assert_eq!(h.app.preview.grown.len(), if several { 2 } else { 1 }, "several {several}: {:?}", h.app.preview.error);
        assert_eq!(listed(&h, "deleted"), [if several { "2 × Face" } else { "Face" }], "several {several}");
        click(&mut h, "dialog:ok");
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(said.contains("also removed 1 face"), "several {several}: {said:?}");
    }
}

/// With another tool open, and for picks of several kinds, the small confirmation asks instead: the
/// window would take the open tool's place.
#[test]
fn an_open_tool_keeps_its_place() {
    let mut h = two_parts();
    let b = placement(&h, "B");
    h.app.start("solid.shell");
    h.frames(2);
    delete(&mut h, json!({"occurrences": [b]}));
    assert!(form(&h).is_none() && h.app.dialog.is_some(), "Shell stays open");
    assert!(h.app.menu.confirm.is_some(), "the card asks");
    assert_eq!(crate::delete::confirm(&mut h.app, false), Ok(true));
    crate::dialogs::cancel(&mut h.app);

    let made = feature(&h, "OnB");
    delete(&mut h, json!({"occurrences": [b], "items": [{"type": "feature", "id": made}, {"type": "body", "name": "Abody"}]}));
    assert!(h.app.dialog.is_none(), "no icon stands for both");
}

/// Going to Faces from a round hole's rim picks its wall, however shallow and wide the hole is: the
/// pick is on the wall, not on its axis, where the floor is nearer.
#[test]
fn a_rim_goes_to_the_wall_of_a_shallow_hole() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [20, 20, 8], "radius": 15, "height": 5, "operation": "cut", "name": "Pocket"})).unwrap();
    let rim = crate::dialogs::edge_sel(&h.app.session, crate::dialogs::Vec3::new(35.0, 20.0, 10.0)).expect("the rim");
    h.app.session.selection = vec![rim];
    crate::delete::delete_selection(&mut h.app);
    h.frames_after_preview(4);
    assert_eq!(on(&h), Some(What::Features));
    click(&mut h, "dialog:ui.select:delete.face");
    let [Sel::Face { point, .. }] = &picked(&h)[..] else { panic!("one face: {:?}", picked(&h)) };
    let (x, y) = (point.x - 20.0, point.y - 20.0);
    let from_axis = (x * x + y * y).sqrt();
    assert!((from_axis - 15.0).abs() < 1e-6 && point.z > 8.0 && point.z < 10.0, "on the wall: {point:?}");
    click(&mut h, "dialog:ok");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let world = h.app.session.world_state().unwrap();
    let volume = world.bodies[0].measure().unwrap().volume;
    assert!((volume - 16_000.0).abs() < 1.0, "the pocket is gone: {volume}");
}

/// A pick stands for a face only where the delete finds that face again: the middle of a shallow
/// hole's wall is on its axis, off the wall, and a point on the plate's top finds the top.
#[test]
fn a_pick_that_finds_another_face_is_not_used() {
    use crate::dialogs::Vec3;
    use crate::dialogs_delete::picks_face;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [20, 20, 8], "radius": 15, "height": 5, "operation": "cut", "name": "Pocket"})).unwrap();
    let Sel::Face { index: wall, .. } = face(&h, [35.0, 20.0, 9.0]) else { panic!("the wall") };
    let world = h.app.session.world_state().unwrap();
    let body = &world.body("Plate").unwrap().body;
    let middle = crate::canvas::face_middle(&world, "Plate", wall);
    assert!(middle.is_some(), "the wall has a middle");
    assert_eq!(picks_face(body, wall, middle), None, "{middle:?} is on the axis");
    assert_eq!(picks_face(body, wall, Some(Vec3::new(1.0, 1.0, 10.0))), None, "the top");
    assert_eq!(picks_face(body, wall, None), None);
    let inside = body.point_inside_face(wall).ok();
    assert!(inside.is_some() && picks_face(body, wall, inside) == inside, "a point inside the wall picks it: {inside:?}");
}

/// A choice changed in the very frame Enter comes in isn't checked yet: Enter deletes nothing then,
/// and the next one, with the check in, does as chosen.
#[test]
fn enter_waits_for_the_check_of_a_choice_made_in_the_same_frame() {
    let mut h = two_parts();
    let b = placement(&h, "B");
    delete(&mut h, json!({"occurrences": [b]}));
    assert_eq!(listed(&h, "would_fail"), ["OnB"]);
    let [x, y] = h.at(&json!({"handle": "dialog:delete:with_failing"})).unwrap();
    let pos = egui::pos2(x as f32, y as f32);
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(pos)]);
    h.frame_with(vec![button(true)]);
    h.frame_with(vec![button(false), enter(true)]);
    h.frame_with(vec![enter(false)]);
    assert!(form(&h).is_some() && h.app.session.doc.occurrences.iter().any(|o| o.id == b), "nothing went unchecked");
    h.frames_after_preview(4);
    assert!(listed(&h, "deleted").contains(&"OnB".to_string()), "the box was ticked: {:?}", listed(&h, "deleted"));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames_after_preview(4);
    assert!(form(&h).is_none() && !h.app.session.doc.occurrences.iter().any(|o| o.id == b));
    assert!(h.app.session.doc.find_feature("OnB").is_none(), "OnB went along, as chosen");
}

/// The arrow keys go along the icons, one after another: the keyboard stays on the row.
#[test]
fn the_arrow_keys_go_along_the_icons() {
    let mut h = plate_and_pegs();
    h.app.session.selection = vec![face(&h, [13.0, 10.0, 5.0])];
    h.app.start("face.delete");
    h.frames_after_preview(4);
    // Whether the keyboard is on the icon chosen now.
    let on_the_icons = |h: &Harness| {
        let focused = h.ctx.memory(|m| m.focused()).and_then(|id| h.ctx.read_response(id));
        focused.zip(crate::scenario::handle_at("dialog:ui.select")).is_some_and(|(focused, at)| focused.interact_rect.contains(at))
    };
    // Tab goes to what is below the picks first, and Shift+Tab from there back to the icons.
    h.step(&json!({"key": "Tab"})).unwrap();
    for _ in 0..12 {
        if on_the_icons(&h) {
            break;
        }
        h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    }
    assert!(on_the_icons(&h), "the keyboard reaches the icons: {:?}", h.ctx.memory(|m| m.focused()));
    for next in [What::Bodies, What::Components, What::Features] {
        h.step(&json!({"key": "ArrowRight"})).unwrap();
        h.frames_after_preview(2);
        assert_eq!(on(&h), Some(next));
        assert!(on_the_icons(&h), "the keyboard stays on them: {next:?}");
    }
}

/// Remove with everything selected by Select All, which names no body itself, takes them all.
#[test]
fn remove_takes_every_body_of_select_all() {
    let mut h = plate_and_pegs();
    h.app.session.selection.clear();
    h.app.session.selection_all_bodies = true;
    assert!(h.app.session.all_bodies_selected());
    h.app.start("solid.remove");
    h.frames_after_preview(4);
    assert_eq!((on(&h), picked(&h).len()), (Some(What::Bodies), 4));
    click(&mut h, "dialog:ok");
    assert_eq!((shown(&h), failing(&h).len()), (0, 0));
}

/// `ui.confirm` deletes nothing that wasn't checked: after a change in the window it waits for the
/// check of the new picks, and with nothing picked it says so. The window stays open meanwhile.
#[test]
fn ui_confirm_waits_for_the_check_of_what_is_picked_now() {
    let mut h = two_parts();
    let (a, b) = (placement(&h, "A"), placement(&h, "B"));
    delete(&mut h, json!({"occurrences": [b]}));
    let features = h.app.session.doc.features.len();
    let pick = |h: &mut Harness, items: Vec<Sel>| h.app.dialog.as_mut().unwrap().inputs[0].items = items;
    pick(&mut h, vec![Sel::Occurrence { path: vec![a] }]);
    let early = h.call("ui.confirm", json!({"accept": true}));
    assert!(early["ok"] == false && early.to_string().contains("still checking"), "{early}");
    pick(&mut h, Vec::new());
    let empty = h.call("ui.confirm", json!({"accept": true}));
    assert!(empty["ok"] == false && empty.to_string().contains("select components first"), "{empty}");
    assert!(form(&h).is_some() && h.app.session.doc.features.len() == features, "nothing went, and the window is open");
    pick(&mut h, vec![Sel::Occurrence { path: vec![a] }]);
    h.frames_after_preview(4);
    assert_eq!(h.call("ui.confirm", json!({"accept": true}))["ok"], true);
    assert!(h.app.dialog.is_none() && !h.app.session.doc.occurrences.iter().any(|o| o.id == a));
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == b), "what was picked first stays");
}

/// Picking something else and then the first again waits for the check too: the lists are still
/// those of the other pick, and `ui.confirm` accepts only what it reports.
#[test]
fn ui_confirm_accepts_only_what_the_lists_say() {
    let mut h = two_parts();
    let (a, b) = (placement(&h, "A"), placement(&h, "B"));
    delete(&mut h, json!({"occurrences": [b]}));
    assert_eq!(listed(&h, "would_fail"), ["OnB"]);
    let pick = |h: &mut Harness, items: Vec<Sel>| h.app.dialog.as_mut().unwrap().inputs[0].items = items;
    for between in [vec![Sel::Occurrence { path: vec![a] }], Vec::new()] {
        pick(&mut h, between);
        h.frames_after_preview(4);
        assert_eq!(listed(&h, "would_fail"), Vec::<String>::new());
        pick(&mut h, vec![Sel::Occurrence { path: vec![b] }]);
        let early = h.call("ui.confirm", json!({"accept": true}));
        assert!(early["ok"] == false && early.to_string().contains("still checking"), "{early}");
        assert!(form(&h).is_some() && h.app.session.doc.occurrences.iter().any(|o| o.id == b), "nothing went");
        h.frames_after_preview(4);
        assert_eq!(listed(&h, "would_fail"), ["OnB"], "the lists are B's again");
    }
    assert_eq!(h.call("ui.confirm", json!({"accept": true}))["ok"], true);
    assert!(form(&h).is_none() && !h.app.session.doc.occurrences.iter().any(|o| o.id == b));
}

/// While the window's delete is being worked out, `ui.confirm` is still about the window: a yes is
/// refused and a no ends it, and a card waiting behind it is left alone either way.
#[test]
fn a_card_is_not_answered_while_the_window_deletes() {
    let mut h = two_parts();
    let (a, b) = (placement(&h, "A"), placement(&h, "B"));
    delete(&mut h, json!({"occurrences": [b]}));
    delete(&mut h, json!({"occurrences": [a, b]}));
    assert!(form(&h).is_some() && h.app.menu.confirm.is_some(), "the window, and a card behind it");
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    // A delete that is never done: nothing is sent.
    let (_running, done) = std::sync::mpsc::channel();
    h.app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: crate::now_ms(),
        cmds,
        progress: Default::default(),
        quality: Default::default(),
    });
    let yes = h.call("ui.confirm", json!({"accept": true}));
    assert!(yes["ok"] == false && yes.to_string().contains("still deleting"), "{yes}");
    assert!(form(&h).is_some() && h.app.applying.is_some() && h.app.menu.confirm.is_some(), "all as before");
    assert_eq!(h.call("ui.confirm", json!({"accept": false}))["ok"], true);
    assert!(form(&h).is_none() && h.app.applying.is_none(), "the delete was ended");
    assert!(h.app.menu.confirm.is_some(), "the card still waits");
    assert_eq!(h.app.session.doc.occurrences.iter().filter(|o| [a, b].contains(&o.id)).count(), 2, "nothing went");
}

/// With a confirmation card up as well, `ui.confirm` reads and answers the window, and then the
/// card; the card's own buttons answer the card. A window opened later replaces a card.
#[test]
fn the_window_is_answered_before_a_card() {
    let mut h = two_parts();
    let (a, b) = (placement(&h, "A"), placement(&h, "B"));
    delete(&mut h, json!({"occurrences": [b]}));
    let card = |h: &Harness| h.app.menu.confirm.as_ref().map(|c| c.params["occurrences"].clone());
    // Asked for while the window is open: OnB fails without B, and the window's place is taken.
    let both = json!({"occurrences": [a, b]});
    delete(&mut h, both.clone());
    assert!(form(&h).is_some() && card(&h) == Some(both["occurrences"].clone()));
    assert!(h.call("ui.confirm", json!({}))["result"]["pending"].get("remove").is_some(), "the window is read");
    assert_eq!(h.call("ui.confirm", json!({"accept": false}))["ok"], true);
    assert!(form(&h).is_none() && card(&h).is_some(), "the window was answered");
    delete(&mut h, json!({"occurrences": [b]}));
    assert!(form(&h).is_some() && card(&h).is_none(), "the new window replaces the card");
}

/// `ui.confirm` reads and answers the window as it does the confirmation, and says so when there is
/// nothing to answer.
#[test]
fn ui_confirm_answers_the_window() {
    let mut h = two_parts();
    let b = placement(&h, "B");
    assert_eq!(h.call("ui.confirm", json!({"accept": true}))["ok"], false);
    delete(&mut h, json!({"occurrences": [b]}));
    assert_eq!(h.call("ui.confirm", json!({}))["result"]["pending"]["would_fail"], json!(["OnB"]));
    assert_eq!(h.call("ui.confirm", json!({"accept": true}))["ok"], true);
    assert!(h.app.dialog.is_none());
    assert_eq!(shown(&h), 1);
}
