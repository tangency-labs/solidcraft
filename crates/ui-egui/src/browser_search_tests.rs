//! The browser's search (#1413): the field, the filtered tree, the kind list and the actions.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::browser_find::{Kind, Pattern, find};
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::doc::ids::ObjectId;

use crate::scenario::{Harness, handle_at};

/// A base plate with a sketch and a plane; two columns with two M20 bolts each (a bolt has a
/// thread sketch); two more bolts and a washer on the plate, the washer held by a joint.
fn assembly() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    // Tall enough for the whole tree below the search bar: rows out of view are not drawn.
    h.call("ui.resize", json!({"width": 1600, "height": 1300}));
    let script = json!({"commands": [
        {"command": "solid.box", "params": {"length": 420, "width": 120, "height": 10, "corner": [-60, -40, -10], "body_name": "Base plate", "name": "Shape A"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Bolt holes"}},
        {"command": "sketch.circle.center", "params": {"center": [40, 20], "diameter": 22}},
        {"command": "sketch.finish", "params": {}},
        {"command": "construct.plane.offset", "params": {"base": "XY", "offset": 150, "name": "Bolt line"}},
        {"command": "component.create", "params": {"name": "Column"}},
        {"command": "solid.box", "params": {"length": 40, "width": 40, "height": 300, "corner": [0, 0, 0], "body_name": "Column web", "name": "Shape B"}},
        {"command": "component.create", "params": {"name": "Bolt M20", "parent": "Column"}},
        {"command": "solid.cylinder", "params": {"radius": 10, "height": 80, "base": [20, -20, 80], "axis": "Y", "body_name": "Bolt shank", "name": "Shape C"}},
        {"command": "sketch.create", "params": {"plane": "XZ", "name": "Thread profile"}},
        {"command": "sketch.circle.center", "params": {"center": [20, 80], "diameter": 20}},
        {"command": "sketch.finish", "params": {}},
        {"command": "component.activate", "params": {"component": "Column"}},
        {"command": "occurrence.copy", "params": {"component": "Bolt M20", "translate": [0, 0, 120]}},
        {"command": "component.activate", "params": {"component": "root"}},
        {"command": "occurrence.copy", "params": {"component": "Column", "translate": [300, 0, 0]}},
        {"command": "occurrence.copy", "params": {"component": "Bolt M20", "parent": "root", "translate": [150, 0, -60]}},
        {"command": "occurrence.copy", "params": {"component": "Bolt M20", "parent": "root", "translate": [190, 0, -60]}},
        {"command": "component.create", "params": {"name": "Washer M20"}},
        {"command": "solid.cylinder", "params": {"radius": 18, "height": 3, "base": [20, -23, 80], "axis": "Y", "body_name": "Washer", "name": "Shape D"}},
        {"command": "component.activate", "params": {"component": "root"}}
    ]});
    h.app.session.run_script(&script).unwrap();
    let (bolt, washer) = (occurrence(&h, 0, "Bolt M20:3"), occurrence(&h, 0, "Washer M20:1"));
    h.app.run("joint.as_built", json!({"type": "rigid", "a": bolt, "b": washer, "name": "Washer seat"})).unwrap();
    h.frames(3);
    h
}

fn occurrence(h: &Harness, parent: u64, name: &str) -> u64 {
    h.app.session.doc.occurrences.iter().find(|o| o.parent == parent && o.name == name).map(|o| o.id).unwrap()
}

fn rows() -> Vec<String> {
    crate::browser::drawn_rows().into_iter().map(|r| r.0).collect()
}

fn count(name: &str) -> usize {
    rows().iter().filter(|r| *r == name).count()
}

fn placements() -> Vec<Vec<u64>> {
    crate::browser::drawn_occurrences().into_iter().map(|o| o.0).collect()
}

fn search(h: &mut Harness, text: &str) {
    h.app.tree.search.show();
    h.app.tree.search.text = text.to_string();
    h.frames(2);
}

/// Opens the field from the header's magnifier.
fn open(h: &mut Harness) {
    if handle_at("browser:search").is_none() {
        click(h, "browser:magnifier");
    }
    assert!(handle_at("browser:search").is_some(), "the field is in the panel's header");
}

fn click(h: &mut Harness, handle: &str) {
    let p = handle_at(handle).unwrap_or_else(|| panic!("no {handle}"));
    let r = h.call("ui.click", json!({"x": p.x, "y": p.y}));
    assert_eq!(r["ok"], true, "{r}");
    h.frames(2);
}

/// Every body hidden, one by one or with the placement that holds it.
fn hidden_world(h: &Harness) -> Vec<String> {
    let v = &h.app.session.visibility;
    let mut hidden = v.hidden_bodies.clone();
    for path in &v.hidden_occurrences {
        hidden.extend(h.app.session.occurrence_bodies(path, true).unwrap_or_default());
    }
    hidden.sort();
    hidden.dedup();
    hidden
}

fn total(h: &Harness) -> usize {
    h.app.tree.search.hits().map_or(0, |hits| hits.total())
}

#[test]
fn typing_keeps_the_matches_with_their_parents() {
    let mut h = assembly();
    assert!(rows().iter().any(|r| r == "Document Settings"));
    assert!(handle_at("browser:search").is_none(), "the field waits for the magnifier");
    open(&mut h);
    click(&mut h, "browser:search");
    h.call("ui.text", json!({"text": "m20"}));
    h.frames(2);
    assert_eq!(h.app.tree.search.text, "m20");
    assert_eq!(total(&h), 7);
    let (c1, c2) = (occurrence(&h, 0, "Column:1"), occurrence(&h, 0, "Column:2"));
    let column = h.app.session.doc.find_component("Column").unwrap();
    let (b1, b2) = (occurrence(&h, column, "Bolt M20:1"), occurrence(&h, column, "Bolt M20:2"));
    let (b3, b4, w) = (occurrence(&h, 0, "Bolt M20:3"), occurrence(&h, 0, "Bolt M20:4"), occurrence(&h, 0, "Washer M20:1"));
    // The seven placements, and the two columns that hold four of them.
    assert_eq!(placements(), [vec![c1], vec![c1, b1], vec![c1, b2], vec![c2], vec![c2, b1], vec![c2, b2], vec![b3], vec![b4], vec![w]]);
    for gone in ["Document Settings", "Origin", "Named Views", "Base plate", "Bolt holes", "Bolt line", "Bolt shank", "Joints", "Bodies"] {
        assert_eq!(count(gone), 0, "{gone} doesn't match `m20`");
    }
    assert!(handle_at("browser:search:select-all").is_some());
}

/// Browser filtering is not a design change, even with the search field focused.
#[test]
fn focused_search_leaves_undo_and_redo_on_the_design_history() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "First"})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10, 0, 0], "body_name": "Second"})).unwrap();
    h.frames(3);
    let steps = h.app.session.undo.len();
    open(&mut h);
    click(&mut h, "browser:search");
    h.call("ui.text", json!({"text": "Second"}));
    h.frames(2);
    assert!(crate::browser_search::field_focused(&h.ctx));
    assert_eq!(h.app.session.undo.len(), steps);
    assert_eq!(h.app.tree.search.text, "Second");
    assert_eq!(total(&h), 1);

    h.call("ui.key", json!({"key": "Z", "cmd": true}));
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), steps - 1);
    assert_eq!(h.app.tree.search.text, "Second");
    assert_eq!(total(&h), 0);

    h.call("ui.key", json!({"key": "Z", "cmd": true, "shift": true}));
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), steps);
    assert_eq!(h.app.tree.search.text, "Second");
    assert_eq!(total(&h), 1);
}

/// The count is the rows that match: the browser and `browser.find` agree.
/// A placement's Origin folder (#7313) is never searched, as the design's own Origin isn't: a
/// search that lists a placement draws no Origin under it.
#[test]
fn a_placements_origin_stays_out_of_the_search() {
    let mut h = assembly();
    search(&mut h, "washer");
    let washer = occurrence(&h, 0, "Washer M20:1");
    assert!(placements().contains(&vec![washer]), "the search lists the washer's placement");
    assert!(rows().iter().any(|r| r == "Washer"), "and the washer in it");
    assert_eq!(count("Origin"), 0, "but no Origin, the design's or the placement's");
}

#[test]
fn the_count_is_the_matching_rows() {
    let mut h = assembly();
    search(&mut h, "shank");
    assert_eq!((total(&h), count("Bolt shank")), (6, 6));
    search(&mut h, "bolt");
    let bolts = placements().len() - 2; // less the two columns
    assert_eq!(total(&h), count("Bolt shank") + bolts + count("Bolt holes") + count("Bolt line"));
    assert_eq!(total(&h), 6 + 6 + 2);
    search(&mut h, "*:1");
    assert_eq!(total(&h), 4);
    search(&mut h, "thread");
    assert_eq!((total(&h), count("Thread profile")), (6, 6));
    search(&mut h, "seat");
    assert_eq!((total(&h), count("Washer seat"), count("Joints")), (1, 1, 1));
    for text in ["bolt", "m20", "*", "?olumn*", "washer", "e"] {
        search(&mut h, text);
        assert_eq!(total(&h), find(&h.app.session, Pattern::new(text).as_ref(), &[]).total, "{text}");
    }
}

#[test]
fn no_match_says_so_and_lists_nothing() {
    let mut h = assembly();
    search(&mut h, "zzz");
    assert_eq!(total(&h), 0);
    assert!(h.app.tree.search.on());
    assert!(placements().is_empty());
    assert_eq!(count(&h.app.session.doc.name.clone()), 0);
    assert!(handle_at("browser:search:select-all").is_none());
}

/// Ticks or clears one kind in the field's filter list, then closes the list.
fn pick_kind(h: &mut Harness, kind: &str) {
    click(h, "browser:search:kinds");
    click(h, &format!("browser:search:kind:{kind}"));
    click(h, "browser:search:kinds");
}

fn kinds(h: &Harness) -> Vec<Kind> {
    h.app.tree.search.kinds.iter().copied().collect()
}

/// The filter list in the field ticks any number of kinds (#1634, @Nathan-Dane's design): it stays
/// open while they are ticked, each kind says how many match, the field's filter shows how many are
/// ticked, and All kinds clears them.
#[test]
fn the_kind_list_narrows_a_search_to_the_kinds_ticked() {
    let mut h = assembly();
    open(&mut h);
    click(&mut h, "browser:search:kinds");
    for kind in ["all", "component", "body", "sketch", "construction", "joint", "feature"] {
        assert!(handle_at(&format!("browser:search:kind:{kind}")).is_some(), "{kind}");
    }
    assert!(handle_at("browser:search:kinds:badge").is_none(), "no kind ticked yet");
    click(&mut h, "browser:search:kind:body");
    assert!(handle_at("browser:search:kind:sketch").is_some(), "the list stays open");
    assert_eq!(kinds(&h), [Kind::Body]);
    assert_eq!(total(&h), 10);
    assert_eq!((count("Base plate"), count("Column web"), count("Bolt shank"), count("Washer")), (1, 2, 6, 1));
    assert_eq!(count("Thread profile") + count("Bolt holes"), 0);
    // A second kind adds to the first: the sketch in each bolt placement, and the plate's.
    click(&mut h, "browser:search:kind:sketch");
    assert_eq!(kinds(&h), [Kind::Body, Kind::Sketch]);
    assert_eq!((total(&h), count("Bolt holes"), count("Thread profile")), (10 + 1 + 6, 1, 6));
    assert!(handle_at("browser:search:kinds:badge").is_some(), "the filter shows kinds are ticked");
    // Every kind is counted, ticked or not: the list's numbers.
    let counts = h.app.tree.search.hits().map(|hits| Kind::ALL.map(|k| hits.search.count(k)));
    assert_eq!(counts, Some([9, 10, 7, 1, 1, 0, 10, 0, 0, 0]));
    click(&mut h, "browser:search:kind:body");
    assert_eq!(kinds(&h), [Kind::Sketch]);
    search(&mut h, "bolt");
    assert_eq!((total(&h), count("Bolt holes"), count("Bolt shank")), (1, 1, 0));
    // All kinds, with nothing typed, is no search: the tree is back.
    search(&mut h, "");
    click(&mut h, "browser:search:kind:all");
    assert!(kinds(&h).is_empty());
    assert!(!h.app.tree.search.on());
    assert!(handle_at("browser:search:kinds:badge").is_none());
    assert!(rows().iter().any(|r| r == "Document Settings"));
}

#[test]
fn select_all_selects_what_was_found() {
    let mut h = assembly();
    search(&mut h, "m20:1");
    click(&mut h, "browser:search:select-all");
    assert_eq!(h.app.session.selection.len(), 3);
    assert!(h.app.session.selection.iter().all(|s| matches!(s, Sel::Occurrence { .. })));
    // A component's sketch is listed in each of its six placements, and is one item.
    search(&mut h, "thread");
    click(&mut h, "browser:search:select-all");
    let thread = h.app.session.doc.find_feature("Thread profile").unwrap().id;
    assert_eq!(h.app.session.selection, [Sel::Feature { id: thread }]);
    // Joints are picked in the tree.
    search(&mut h, "seat");
    click(&mut h, "browser:search:select-all");
    assert!(h.app.session.selection.is_empty());
    assert_eq!(h.app.tree.picked_joints, [h.app.session.doc.assembly.joints[0].id]);
}

#[test]
fn joint_origin_browser_search_selects_the_matching_origin() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
    h.app.run("joint.origin", json!({"face":[10,10,10],"name":"Top pivot"})).unwrap();
    h.app.run("joint.origin", json!({"face":[10,10,0],"name":"Bottom pivot"})).unwrap();
    search(&mut h, "top pivot");
    assert!(handle_at("row:Top pivot").is_some());
    assert!(handle_at("row:Bottom pivot").is_none());
    click(&mut h, "browser:search:select-all");
    assert_eq!(h.app.session.selection, [Sel::JointOrigin { name: "Top pivot".into() }]);
    assert!(h.app.tree.picked_joints.is_empty());
}

/// Construction geometry is planes, axes and points: the kind list offers Construction for an axis
/// and a point alone, and the search lists and selects each as its row does.
#[test]
fn construction_axes_and_points_are_found_and_selected() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let spine = h.app.run("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"})).unwrap()["feature"].as_u64();
    let pin = h.app.run("construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"})).unwrap()["feature"].as_u64();
    h.frames(3);
    open(&mut h);
    pick_kind(&mut h, "construction");
    assert_eq!((total(&h), count("Spine"), count("Pin")), (2, 1, 1));
    click(&mut h, "browser:search:select-all");
    assert_eq!(
        h.app.session.selection,
        [Sel::Axis { name: "Spine".into(), feature: spine }, Sel::ConstructionPoint { name: "Pin".into(), feature: pin }]
    );
}

#[test]
fn hide_others_leaves_only_what_was_found_shown() {
    let mut h = assembly();
    let world: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(world.len(), 10);
    search(&mut h, "washer m20");
    click(&mut h, "browser:search:hide-others");
    let washer = h.app.session.occurrence_bodies(&[occurrence(&h, 0, "Washer M20:1")], true).unwrap();
    assert_eq!(washer.len(), 1);
    let hidden = hidden_world(&h);
    let mut others: Vec<String> = world.iter().filter(|b| !washer.contains(b)).cloned().collect();
    others.sort();
    assert_eq!(hidden, others);
    // A search that found no body or placement has nothing to keep: the button is off.
    h.app.session.visibility.hidden_bodies.clear();
    h.app.session.visibility.hidden_occurrences.clear();
    search(&mut h, "holes");
    click(&mut h, "browser:search:hide-others");
    assert!(hidden_world(&h).is_empty());
}

#[test]
fn a_search_opens_closed_rows_and_ending_it_restores_the_tree() {
    let mut h = assembly();
    let c1 = occurrence(&h, 0, "Column:1");
    h.app.tree.collapsed.insert(format!("o:{c1}"));
    h.frames(2);
    assert!(!placements().iter().any(|p| p.len() == 2 && p[0] == c1), "Column:1 starts closed");
    let folds = h.app.tree.collapsed.clone();
    search(&mut h, "m20");
    assert_eq!(placements().iter().filter(|p| p.len() == 2 && p[0] == c1).count(), 2, "the search opens it");
    // Closing it in the search hides its bolts, and leaves the tree's own folds alone.
    click(&mut h, &format!("fold:occurrence:{c1}"));
    assert!(!placements().iter().any(|p| p.len() == 2 && p[0] == c1));
    assert_eq!(h.app.tree.collapsed, folds);
    // Another search opens it again.
    search(&mut h, "m20:");
    assert_eq!(placements().iter().filter(|p| p.len() == 2 && p[0] == c1).count(), 2);
    // Esc in the field ends it: the tree as it was, Column:1 still closed.
    open(&mut h);
    click(&mut h, "browser:search");
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(2);
    assert!(!h.app.tree.search.on());
    assert!(h.app.tree.search.text.is_empty());
    assert_eq!(h.app.tree.collapsed, folds);
    assert!(rows().iter().any(|r| r == "Document Settings"));
    assert!(!placements().iter().any(|p| p.len() == 2 && p[0] == c1));
    assert!(handle_at("browser:search").is_none(), "the field closes");
}

/// The field opened from the magnifier goes when Esc ends the search, and comes back empty.
#[test]
fn esc_closes_a_bar_that_was_asked_for() {
    let mut h = assembly();
    click(&mut h, "browser:magnifier");
    h.call("ui.text", json!({"text": "web"}));
    h.frames(2);
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(2);
    assert!(handle_at("browser:search").is_none() && !h.app.tree.search.on());
    click(&mut h, "browser:magnifier");
    assert!(h.app.tree.search.text.is_empty());
}

#[test]
fn the_clear_button_ends_a_search() {
    let mut h = assembly();
    search(&mut h, "bolt");
    h.app.tree.search.kinds = [Kind::Body].into();
    h.frames(2);
    click(&mut h, "browser:search:clear");
    assert!(!h.app.tree.search.on());
    assert_eq!((h.app.tree.search.text.as_str(), kinds(&h)), ("", vec![]));
    assert!(handle_at("browser:search").is_none(), "the field closes");
    // A kind alone is a search to clear too.
    h.app.tree.search.show();
    h.app.tree.search.kinds = [Kind::Body].into();
    h.frames(2);
    assert!(h.app.tree.search.on());
    click(&mut h, "browser:search:clear");
    assert!(kinds(&h).is_empty());
}

/// The × of a bar that was asked for is there from the start, and closes it.
#[test]
fn the_clear_button_closes_a_bar_that_was_asked_for() {
    let mut h = assembly();
    click(&mut h, "browser:magnifier");
    click(&mut h, "browser:search:clear");
    assert!(handle_at("browser:search").is_none());
    assert!(!crate::browser_search::bar_shown(&h.app));
}

/// A restart brings back the closed header, not the last search.
#[test]
fn a_restart_drops_the_search() {
    let mut h = assembly();
    search(&mut h, "web");
    let mut restored = crate::SolveApp::new(Default::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert!(restored.tree.search.text.is_empty() && !restored.tree.search.on());
}

#[test]
fn the_header_action_shows_the_bar_and_ends_the_search() {
    let mut h = assembly();
    h.ctx.enable_accesskit();
    h.frames(2);
    assert_eq!(header_action_on(&h), Some(false), "the magnifier is in the panel's header");
    assert!(handle_at("browser:search").is_none(), "the bar waits for the header's action");
    fold_browser(&mut h, true);
    h.frames(2);
    assert!(!rows().iter().any(|r| r == "Document Settings"), "the panel is folded");
    click(&mut h, "browser:magnifier");
    assert!(!browser_folded(&h), "the bar's panel unfolds");
    assert!(handle_at("browser:search").is_some());
    assert_eq!(header_action_on(&h), None, "the magnifier moves into the search box");
    h.call("ui.text", json!({"text": "washer"}));
    h.frames(2);
    assert_eq!(count("Washer"), 1);
    assert_eq!(count("Origin"), 0);
    click(&mut h, "browser:search:clear");
    assert!(handle_at("browser:search").is_none());
    assert!(!h.app.tree.search.on());
    assert!(h.app.tree.search.text.is_empty());
    assert_eq!(count("Origin"), 1);
    assert_eq!(header_action_on(&h), Some(false), "the magnifier is back in the header");
    // The magnifier in the box ends the search too.
    click(&mut h, "browser:magnifier");
    h.call("ui.text", json!({"text": "washer"}));
    h.frames(2);
    assert!(h.app.tree.search.on());
    click(&mut h, "browser:magnifier");
    assert!(handle_at("browser:search").is_none() && !h.app.tree.search.on());
    assert_eq!(header_action_on(&h), Some(false));
}

/// The panel host names each header action `<panel>:<action>`: History's controls keep the names
/// they had, the magnifier is `browser:magnifier`, and `browser:search` stays the field's alone.
#[test]
fn header_actions_keep_their_names() {
    let mut h = assembly();
    click(&mut h, "browser:magnifier");
    for name in ["history:first", "history:back", "history:play", "history:forward", "history:last"] {
        assert!(handle_at(name).is_some(), "{name}");
    }
    assert!(handle_at("browser:magnifier").is_some());
    let fields = crate::scenario::handles("browser:search").into_iter().filter(|(name, _)| name == "browser:search").count();
    assert_eq!(fields, 1, "one browser:search, the field");
}

/// Hide others is one undo step (the plan on #1413), also when what it keeps was hidden.
#[test]
fn hide_others_is_one_undo_step() {
    let mut h = assembly();
    let washer = h.app.session.occurrence_bodies(&[occurrence(&h, 0, "Washer M20:1")], true).unwrap();
    h.app.run("browser.visibility", json!({"items": washer, "visible": false})).unwrap();
    let (steps, hidden, bodies) =
        (h.app.session.undo.len(), h.app.session.visibility.hidden_bodies.clone(), h.app.session.world_state().unwrap().bodies.len());
    search(&mut h, "washer m20");
    click(&mut h, "browser:search:hide-others");
    assert_eq!(h.app.session.undo.len(), steps + 1);
    assert_eq!(hidden_world(&h).len(), bodies - washer.len());
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.visibility.hidden_bodies, hidden, "one undo brings back what was hidden before");
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), bodies, "and no modelling step goes with it");
}

/// F2 on a group renames it during a search (#10013), and the search stays.
#[test]
fn f2_renames_a_group_during_a_search() {
    let mut h = assembly();
    let group =
        ObjectId::from_json(&h.app.run("browser.group", json!({"component": 0, "folder": "sketches", "items": []})).unwrap()["group"]).unwrap();
    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Bolt holes").map(|f| f.id).unwrap();
    h.app.run("browser.move", json!({"component": 0, "folder": "sketches", "group": group, "items": [sketch.to_string()]})).unwrap();
    h.app.run("browser.rename_group", json!({"group": group, "name": "Holes"})).unwrap();
    search(&mut h, "bolt holes");
    click(&mut h, "row:Holes");
    h.step(&json!({"key": "F2"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.menu.rename.as_ref().map(|r| &r.what), Some(crate::context_menu::RenameWhat::Group(id)) if *id == group));
    h.step(&json!({"text": "Slots"})).unwrap();
    h.frames(1);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.search.text, "bolt holes");
    assert_eq!((count("Slots"), total(&h)), (1, 1));
}

/// Editing a sketch rolls the model back to it, and a body a later feature removes stays out of
/// the search (the engine's `a_body_removed_later_is_not_found_while_a_sketch_is_edited`): the
/// bar looks again when the sketch being edited changes, with no change of design.
#[test]
fn starting_to_edit_a_sketch_updates_the_search() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Kept block", 0), ("Gone block", 20)] {
        let sketch = format!("{name} sketch");
        h.app.run("sketch.create", json!({"plane": "XY", "name": sketch})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 10, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch": sketch, "distance": 5, "body_name": name})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.remove", json!({"bodies": ["Gone block"]})).unwrap();
    h.app.run("timeline.roll_to", json!({"feature": "Edited"})).unwrap();
    search(&mut h, "block");
    h.app.tree.search.kinds = [Kind::Body].into();
    h.frames(2);
    assert_eq!(total(&h), 2);
    h.app.run("sketch.edit", json!({"sketch": "Edited"})).unwrap();
    h.frames(2);
    assert_eq!(total(&h), 1);
}

/// Whether the Browser's panel is folded to its header.
fn browser_folded(h: &Harness) -> bool {
    let id = solidcraft_engine::panels::InstanceId::new("browser").unwrap();
    h.app.panel_runtime().unwrap().layout().layout().containing(&id).unwrap().collapsed
}

/// Folds or unfolds the Browser's panel, as its header's chevron does.
fn fold_browser(h: &mut Harness, collapsed: bool) {
    use solidcraft_engine::panels::{LayoutAction, Mutation};
    let id = solidcraft_engine::panels::InstanceId::new("browser").unwrap();
    let section = h.app.panel_runtime().unwrap().layout().layout().containing(&id).unwrap().id.clone();
    let mutations = vec![Mutation::Collapse { section, collapsed }];
    h.app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations }).unwrap();
}

/// The header's action as assistive technology reports it: on or off.
fn header_action_on(h: &Harness) -> Option<bool> {
    let label = solidcraft_ui_text::tr_by_id("ui.browser_search_hint");
    let nodes = &h.output.accesskit_update.as_ref()?.nodes;
    let (_, node) = nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))?;
    node.toggled().map(|on| on == egui::accesskit::Toggled::True)
}

/// Render filters its tree with a search of its own: this one ends there and never shows.
#[test]
fn render_has_its_own_search() {
    let mut h = assembly();
    search(&mut h, "washer");
    assert!(h.app.tree.search.on());
    h.call("ui.workspace", json!({"workspace": "render"}));
    h.frames(3);
    assert!(crate::render_workspace::active(&h.app));
    assert!(!h.app.tree.search.on() && !crate::browser_search::bar_shown(&h.app));
    assert!(handle_at("browser:search").is_none() && handle_at("browser:magnifier").is_none());
}

/// A search that lists nothing any more draws no rows, so the Browser gives the arrows back to the
/// view instead of holding them for rows that are gone.
#[test]
fn a_search_with_no_rows_left_gives_the_arrows_to_the_view() {
    let mut h = assembly();
    h.app.preferences.navigation.look_at_anim = false;
    search(&mut h, "washer");
    let (_, rect, ..) = crate::browser::drawn_rows().into_iter().last().expect("the search lists rows");
    h.step(&json!({"click": [rect.center().x, rect.center().y]})).unwrap();
    h.frames(2);
    assert!(crate::browser::has_keyboard(&h.app, &h.ctx), "the click gives the Browser the keyboard");
    // The list empties under it, with no click and no typing that would take the focus.
    h.app.tree.search.text = "no such row".into();
    h.frames(2);
    assert!(h.ctx.memory(|m| m.focused().is_none()));
    assert!(!crate::browser::has_keyboard(&h.app, &h.ctx));
    let before = h.app.cam;
    h.step(&json!({"key": "ArrowLeft"})).unwrap();
    h.frames(2);
    assert_ne!(h.app.cam, before, "Left turns the view");
}

/// The vertical history's Bodies folder and Origin are the browser's rows, unfiltered.
#[test]
fn the_history_rows_stay_out_of_the_search() {
    let mut h = assembly();
    h.app.run("view.history_layout", json!({"dock": "left"})).unwrap();
    h.call("ui.prefs", json!({"timeline_origin_bodies": true}));
    search(&mut h, "washer");
    assert_eq!(h.app.tree.search.text, "washer", "the history gives the search back");
    assert!(h.app.tree.search.on());
    assert_eq!(count("Origin"), 0, "the browser's own rows stay filtered");
    assert!(handle_at("row:Origin").is_some(), "the history's Origin is drawn");
    assert_eq!(count("Base plate"), 0, "the browser's own rows don't list it");
    assert!(handle_at("row:Base plate").is_some(), "the history's Bodies are all there");
}

/// The vertical history's folds are its own: a search neither opens an extrusion's sketch there
/// nor keeps a fold clicked there to itself, so the fold is still open when the search ends.
#[test]
fn the_history_folds_stay_out_of_the_search() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Profile"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 15]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 10, "name": "Pad", "body_name": "Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Ring"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [60, 0], "diameter": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5, "name": "Boss", "body_name": "Lug"})).unwrap();
    h.app.run("view.history_layout", json!({"dock": "left"})).unwrap();
    h.app.preferences.history_sketches = crate::prefs::HistorySketches::UnderFeature;
    h.frames(3);
    let listed = || crate::scenario::rect_of("history:feature:Profile").is_some();
    assert!(!listed(), "the extrusion's sketch starts folded under it");
    search(&mut h, "plate");
    assert!(!listed(), "a search leaves the history's folds as they are");
    // A range picked in the history takes the rows it shows: the folded sketch isn't one of them.
    click(&mut h, "timeline:Pad");
    h.step(&json!({"click": {"handle": "timeline:Boss"}, "shift": true})).unwrap();
    h.frames(1);
    let picked: Vec<String> = crate::timeline::selected_feature_ids(&h.app)
        .into_iter()
        .filter_map(|id| h.app.session.doc.feature(id).map(|feature| feature.name.clone()))
        .collect();
    assert_eq!(picked, ["Pad", "Boss"], "a shift-click range skips the sketch folded under Pad");
    click(&mut h, "timeline-sketches-fold:Pad");
    assert!(listed(), "a fold clicked in the history opens there");
    h.app.tree.search.clear();
    h.frames(2);
    assert!(listed(), "and stays open when the search ends");
}

/// A group is listed when something inside it matches, at any depth, and only then.
#[test]
fn groups_list_only_what_holds_a_match() {
    let mut h = assembly();
    let outer = h.app.run("browser.group", json!({"component": 0, "folder": "sketches", "items": []})).unwrap()["group"].as_u64().unwrap();
    let inner =
        h.app.run("browser.group", json!({"component": 0, "folder": "sketches", "items": [], "parent": outer})).unwrap()["group"].as_u64().unwrap();
    let empty = h.app.run("browser.group", json!({"component": 0, "folder": "sketches", "items": []})).unwrap()["group"].as_u64().unwrap();
    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Bolt holes").map(|f| f.id).unwrap();
    h.app.run("browser.move", json!({"component": 0, "folder": "sketches", "group": inner, "items": [sketch.to_string()]})).unwrap();
    for (id, name) in [(outer, "Outer"), (inner, "Inner"), (empty, "Empty")] {
        h.app.run("browser.rename_group", json!({"group": id, "name": name})).unwrap();
    }
    h.frames(2);
    search(&mut h, "bolt holes");
    assert_eq!((count("Outer"), count("Inner"), count("Bolt holes"), count("Empty")), (1, 1, 1, 0));
    // A row closed in the search hides what it holds; the tree's own folds stay as they were.
    let folds = h.app.tree.collapsed.clone();
    crate::browser::toggle(&mut h.app, &format!("c0/g{inner}"), true);
    h.frames(2);
    assert_eq!((count("Inner"), count("Bolt holes")), (1, 0));
    h.app.tree.search.clear();
    h.frames(2);
    assert_eq!(h.app.tree.collapsed, folds);
    assert_eq!((count("Outer"), count("Empty")), (1, 1));
}

/// A placement's own Joints folder (#9130) stays out: the root folder lists the joints found.
#[test]
fn a_placement_lists_no_joints_during_a_search() {
    let mut h = assembly();
    let bolt = occurrence(&h, 0, "Bolt M20:3");
    assert!(handle_at("row:Joints").is_some());
    // The bolt holds a match, so its row is open.
    search(&mut h, "bolt");
    assert!(placements().contains(&vec![bolt]));
    assert_eq!(count("Joints"), 0);
    search(&mut h, "washer seat");
    assert_eq!((count("Joints"), count("Washer seat")), (1, 1));
}

#[test]
fn the_search_is_in_both_browser_layouts() {
    let mut h = assembly();
    h.app.run("view.history_layout", json!({"dock": "left"})).unwrap();
    h.frames(2);
    search(&mut h, "washer");
    assert_eq!((total(&h), count("Washer seat"), count("Washer")), (3, 1, 1));
    assert!(handle_at("browser:search:select-all").is_some());
}

#[test]
fn ctrl_f_over_the_browser_takes_the_keyboard() {
    let mut h = assembly();
    let row = handle_at("row:Document Settings").unwrap();
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    h.frames(1);
    h.call("ui.key", json!({"key": "F", "cmd": true}));
    h.frames(2);
    h.call("ui.text", json!({"text": "web"}));
    h.frames(2);
    assert_eq!(h.app.tree.search.text, "web");
    assert_eq!(count("Column web"), 2);
}

/// In the magnifier's mode Ctrl+F opens the bar first, unfolding its card.
#[test]
fn ctrl_f_opens_a_bar_that_waits() {
    let mut h = assembly();
    let row = handle_at("row:Document Settings").unwrap();
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    h.frames(1);
    h.call("ui.key", json!({"key": "F", "cmd": true}));
    h.frames(2);
    assert!(handle_at("browser:search").is_some());
    h.call("ui.text", json!({"text": "web"}));
    h.frames(2);
    assert_eq!(h.app.tree.search.text, "web");
}

/// On a Mac the field's hover text names Cmd+F, the key that opens the search there.
#[test]
fn the_search_tip_names_cmd_f_on_a_mac() {
    let mut h = assembly();
    h.ctx.set_os(egui::os::OperatingSystem::Mac);
    let row = handle_at("row:Document Settings").unwrap();
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    h.frames(1);
    h.call("ui.key", json!({"key": "F", "cmd": true}));
    h.frames(2);
    let field = handle_at("browser:search").unwrap();
    h.call("ui.move", json!({"x": field.x, "y": field.y}));
    h.frames(60);
    let mut texts = Vec::new();
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                texts.push(text.galley.text().to_string());
            }
        });
    }
    let tip = texts.iter().find(|t| t.contains("by name")).unwrap_or_else(|| panic!("the search's hover text: {texts:?}"));
    assert!(tip.ends_with("Cmd+F"), "{tip}");
}

/// Ctrl+F isn't the app's own key: a command given it before the search keeps it, saved or
/// bound now, and the magnifier opens the search instead.
#[test]
fn a_command_given_ctrl_f_keeps_it() {
    let key = crate::keymap::key_name(egui::Key::F, egui::Modifiers::COMMAND);
    assert_eq!(crate::keymap::saved_keys("view.fit", &json!(key)), Some(vec![key.clone()]), "a saved binding loads");
    let mut h = assembly();
    crate::keymap::bind(&mut h.app, "view.fit", &key, false).unwrap();
    let row = handle_at("row:Document Settings").unwrap();
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    h.frames(1);
    h.call("ui.key", json!({"key": "F", "cmd": true}));
    h.frames(2);
    assert!(handle_at("browser:search").is_none(), "the command has the key");
    open(&mut h);
}

/// A found sketch shows no pattern rows: patterns aren't searched, so they would be rows the
/// search didn't find. They come back when it ends.
#[test]
fn a_found_sketch_keeps_its_patterns_folded() {
    let mut h = assembly();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Patterned Sketch"})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points": [[10, 5], [15, 5]], "ids": ["source"]})).unwrap();
    let pattern = h.app.run("sketch.pattern.circular", json!({"entities": ["source"], "center": "origin", "count": 3})).unwrap();
    h.app.finish_sketch();
    h.frames(6);
    let row = format!("browser:sketch-pattern:{sketch}:{}", pattern["pattern"].as_str().unwrap());
    assert!(handle_at(&row).is_some(), "the pattern's row, before the search");
    search(&mut h, "Patterned");
    assert_eq!((total(&h), count("Patterned Sketch")), (1, 1));
    assert!(handle_at(&row).is_none() && handle_at("fold:Patterned Sketch").is_none());
    h.app.tree.search.clear();
    h.frames(2);
    assert!(handle_at(&row).is_some());
}

/// A found body does not show unmatched features that built it (#11945's Features under bodies).
/// Matching features have their own search folder. The fold opened by hand comes back
/// when the search ends.
#[test]
fn a_found_body_keeps_its_features_folded() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Base", "body_name": "Plate"})).unwrap();
    h.app.run("solid.fillet", json!({"body": "Plate", "edges": [[10, 0, 10]], "radius": 1, "name": "Round"})).unwrap();
    assert_eq!(h.call("ui.prefs", json!({"browser_body_features": true}))["ok"], true);
    h.frames(3);
    click(&mut h, "fold:Plate");
    assert_eq!(count("Round"), 1, "under Plate, before the search");
    search(&mut h, "Plate");
    assert_eq!((total(&h), count("Plate")), (1, 1));
    assert!(count("Round") == 0 && handle_at("fold:Plate").is_none(), "{:?}", rows());
    h.app.tree.search.clear();
    h.frames(2);
    assert_eq!(count("Round"), 1, "the fold opened by hand is kept");
}

/// Names in other scripts match, ignoring case where the script has one, and the field's limit
/// counts letters, not bytes.
#[test]
fn names_in_any_script_are_found() {
    let mut h = assembly();
    for (index, (name, text)) in
        [("בורג", "בורג"), ("ボルト", "ボルト"), ("螺栓上", "螺栓"), ("볼트", "볼트"), ("Болт", "болт"), ("Écrou", "écrou")].into_iter().enumerate()
    {
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 200, 0], "body_name": name, "name": format!("Unicode test shape {index}") })).unwrap();
        search(&mut h, text);
        assert_eq!((total(&h), count(name)), (1, 1), "{name}");
    }
    open(&mut h);
    click(&mut h, "browser:search");
    h.app.tree.search.text.clear();
    h.call("ui.text", json!({"text": "ב".repeat(300)}));
    h.frames(2);
    assert_eq!(h.app.tree.search.text.chars().count(), solidcraft_engine::browser_find::MAX_PATTERN_CHARS);
}

#[test]
fn ctrl_f_leaves_a_field_being_typed_in() {
    let mut h = assembly();
    h.call("ui.palette", json!({}));
    h.frames(10);
    assert!(h.ctx.text_edit_focused(), "the toolbar's search is being typed in");
    let row = handle_at("row:Document Settings").unwrap();
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    h.frames(2);
    h.call("ui.key", json!({"key": "F", "cmd": true}));
    h.frames(2);
    assert!(!crate::browser_search::bar_shown(&h.app));
    assert!(h.ctx.text_edit_focused());
}

/// Find in Browser, the menu action, as a user runs it.
fn find_in_browser(h: &mut Harness, params: Value) {
    let item = crate::context_menu::act("ui.findBrowser", "Find in Browser", "list").with(params);
    crate::context_menu::run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
    h.frames(3);
}

/// A pick in the view, as the viewport does it: the picked body selected, then revealed.
fn pick(h: &mut Harness, world: &str) {
    h.app.session.selection = vec![Sel::Body { name: world.into() }];
    crate::browser::reveal_pick(&mut h.app);
    h.frames(3);
}

/// The bodies the search found in the placements under `first` (their names in the world).
fn found_under(h: &Harness, first: u64) -> Vec<String> {
    let found = &h.app.tree.search.hits().unwrap().search.found;
    found
        .iter()
        .filter(|f| f.path.first() == Some(&first))
        .filter_map(|f| match &f.item {
            Some(Sel::Body { name }) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn find_in_browser_ends_the_search() {
    let mut h = assembly();
    search(&mut h, "m20");
    find_in_browser(&mut h, json!({"body": "Base plate"}));
    assert!(!h.app.tree.search.on());
    assert_eq!(count("Base plate"), 1);
}

/// A pick in the view keeps the search (#1413 with #3081): the text and the results stay, and the
/// picked body's row opens under a placement closed in the search, scrolled to.
#[test]
fn a_pick_during_a_search_keeps_it_and_opens_the_picked_row() {
    let mut h = assembly();
    let c1 = occurrence(&h, 0, "Column:1");
    search(&mut h, "shank");
    let (text, found) = (h.app.tree.search.text.clone(), total(&h));
    let shank = found_under(&h, c1).first().cloned().expect("a shank under Column:1");
    click(&mut h, &format!("fold:occurrence:{c1}"));
    assert!(!placements().iter().any(|p| p.len() == 2 && p[0] == c1), "Column:1 closed in the search");
    pick(&mut h, &shank);
    assert!(h.app.tree.search.on(), "the search stays");
    assert_eq!((h.app.tree.search.text.clone(), total(&h)), (text, found), "with its text and results");
    assert!(placements().iter().any(|p| p.len() == 2 && p[0] == c1), "Column:1 opened for the pick");
    assert!(!h.app.tree.search.closed(&format!("o:{c1}")));
    assert!(h.app.tree.reveal.is_none(), "the row was drawn and scrolled to");
    assert!(!rows().iter().any(|r| r == "Document Settings"), "still the search's rows, not the whole tree");
}

/// A pick of a body the search didn't find changes no row, and the search stays: not even the
/// placement holding it, closed in the search though it lists other matches.
#[test]
fn a_pick_the_search_did_not_find_moves_no_row() {
    let mut h = assembly();
    let c1 = occurrence(&h, 0, "Column:1");
    // Column:1's web, by its name in the world: in the placement the search lists, not found by it.
    let webs = find(&h.app.session, Pattern::new("web").as_ref(), &[Kind::Body]);
    let web = webs.found.iter().find(|f| f.path.first() == Some(&c1)).and_then(|f| f.item.clone()).unwrap();
    let Sel::Body { name: web } = web else { panic!("{web:?}") };
    search(&mut h, "shank");
    click(&mut h, &format!("fold:occurrence:{c1}"));
    let (before, folds) = (rows(), h.app.tree.collapsed.clone());
    for body in [web.as_str(), "Base plate"] {
        pick(&mut h, body);
        assert!(h.app.tree.search.on(), "{body}");
        assert_eq!(rows(), before, "{body}");
        assert!(h.app.tree.search.closed(&format!("o:{c1}")), "{body}: a row closed in the search stays closed");
        assert_eq!(h.app.tree.collapsed, folds, "{body}");
    }
}

/// Find in Browser on a face opens the Features folder at the face's feature, so it ends the search too. During a
/// search that folder isn't listed unless a feature name matches.
#[test]
fn find_in_browser_on_a_face_ends_the_search_and_a_search_leaves_out_the_features_folder() {
    let mut h = assembly();
    assert!(count("Features") > 0);
    search(&mut h, "m20");
    assert_eq!(count("Features"), 0);
    let made_by =
        |f: &&solidcraft_engine::doc::Feature| f.component == 0 && !matches!(f.kind, FeatureKind::Sketch { .. }) && !f.kind.is_construction();
    let feature = h.app.session.doc.features.iter().find(made_by).map(|f| f.id).unwrap();
    crate::browser::reveal_feature(&mut h.app, feature, "Base plate");
    h.frames(3);
    assert!(!h.app.tree.search.on());
    assert!(count("Features") > 0);
}

#[test]
fn the_design_changing_updates_the_search() {
    let mut h = assembly();
    search(&mut h, "washer");
    h.app.tree.search.kinds = [Kind::Body].into();
    h.frames(2);
    assert_eq!((total(&h), count("Washer")), (1, 1));
    h.app.run("body.rename", json!({"body": "Washer", "name": "Spacer"})).unwrap();
    h.frames(2);
    assert_eq!((total(&h), count("Spacer")), (0, 0));
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!((total(&h), count("Washer")), (1, 1));
    // A new body that matches, and undoing it.
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 400], "body_name": "Washer blank"})).unwrap();
    h.frames(2);
    assert_eq!(total(&h), 2);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(total(&h), 1);
    // The evaluated bodies changing under the same document.
    let doc = h.app.session.doc.clone();
    assert!(h.app.session.model.rename_body(&doc, "Washer", "Spacer"));
    h.frames(2);
    assert_eq!(total(&h), 0);
    // A sketch's name, which the document holds.
    h.app.tree.search.kinds.clear();
    search(&mut h, "bolt holes");
    assert_eq!(total(&h), 1);
    h.app.run("timeline.rename", json!({"feature": "Bolt holes", "name": "Slots"})).unwrap();
    h.frames(2);
    assert_eq!(total(&h), 0);
    // A placement's name, and a joint's, which only the document holds.
    search(&mut h, "washer m20");
    assert_eq!(total(&h), 1);
    let state = h.app.session.model.state();
    h.app.run("component.rename", json!({"component": "Washer M20", "name": "Spacer M20"})).unwrap();
    h.frames(2);
    assert_eq!(total(&h), 0, "same bodies: {}", std::sync::Arc::ptr_eq(&state, &h.app.session.model.state()));
}

/// Whatever is typed, the browser draws and its count is the engine's.
#[test]
fn hostile_text_in_the_field_never_panics() {
    let mut h = assembly();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let alphabet: Vec<char> = "ab*?:M2 0\u{0}\u{FFFF}é\u{10FFFF}".chars().collect();
    for _ in 0..150 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let len = (seed % 12) as usize;
        let text: String = (0..len).map(|i| alphabet[((seed >> (i * 5)) as usize) % alphabet.len()]).collect();
        search(&mut h, &text);
        let want = Pattern::new(&text).map(|p| find(&h.app.session, Some(&p), &[]).total);
        assert_eq!(h.app.tree.search.hits().map(|hits| hits.total()), want, "{text:?}");
    }
    // Longer than the field takes: the field keeps the first 256 characters.
    open(&mut h);
    click(&mut h, "browser:search");
    h.app.tree.search.text.clear();
    h.call("ui.text", json!({"text": "b".repeat(300)}));
    h.frames(2);
    assert!(h.app.tree.search.text.chars().count() <= solidcraft_engine::browser_find::MAX_PATTERN_CHARS);
    let _: Value = h.call("ui.key", json!({"key": "Escape"}));
}

/// A search shows only some of a folder: dragging there would reorder the folder from those
/// alone, so rows don't drag until it ends.
#[test]
fn rows_do_not_drag_during_a_search() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
    h.frames(3);
    search(&mut h, "bo");
    // The sample has a sketch and an extrusion named Boss, and another pair named Bore.
    // Both kinds are legitimate results; filter to sketches before addressing their named rows.
    assert_eq!((count("Boss"), count("Bore"), count("Base")), (2, 2, 0));
    pick_kind(&mut h, "sketch");
    assert_eq!(kinds(&h), [Kind::Sketch]);
    assert_eq!((count("Boss"), count("Bore"), count("Base")), (1, 1, 0));
    let order = h.app.session.doc.browser_order.clone();
    let (bore, boss) = (handle_at("row:Bore").unwrap(), handle_at("row:Boss").unwrap());
    h.call("ui.drag", json!({"x0": bore.x + 40.0, "y0": bore.y, "x1": boss.x + 40.0, "y1": boss.y - 8.0, "steps": 12}));
    h.frames(4);
    assert_eq!(h.app.session.doc.browser_order, order);
}

#[test]
fn groups_do_not_drag_during_a_search() {
    let mut h = assembly();
    let script = json!({"commands": [
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Bolt outline"}},
        {"command": "sketch.circle.center", "params": {"center": [60, 20], "diameter": 30}},
        {"command": "sketch.finish", "params": {}}
    ]});
    h.app.session.run_script(&script).unwrap();
    let mut group = |sketch: &str, name: &str| {
        let id =
            ObjectId::from_json(&h.app.run("browser.group", json!({"component": 0, "folder": "sketches", "items": []})).unwrap()["group"]).unwrap();
        let sketch = h.app.session.doc.features.iter().find(|f| f.name == sketch).map(|f| f.id).unwrap();
        h.app.run("browser.move", json!({"component": 0, "folder": "sketches", "group": id, "items": [sketch.to_string()]})).unwrap();
        h.app.run("browser.rename_group", json!({"group": id, "name": name})).unwrap();
        id
    };
    let holes = group("Bolt holes", "Holes");
    group("Bolt outline", "Outlines");
    h.frames(2);
    let drag = |h: &mut Harness| {
        let (from, to) = (handle_at("row:Holes").unwrap(), handle_at("row:Outlines").unwrap());
        h.call("ui.drag", json!({"x0": from.x + 40.0, "y0": from.y, "x1": to.x + 40.0, "y1": to.y + 4.0, "steps": 12}));
        h.frames(4);
    };
    let level = h.app.session.doc.group_level(holes);
    search(&mut h, "bolt");
    drag(&mut h);
    assert_eq!(h.app.session.doc.group_level(holes), level, "the search shows only part of the folder");
    h.app.tree.search.clear();
    h.frames(2);
    drag(&mut h);
    assert_eq!(h.app.session.doc.group_level(holes), level + 1, "without a search the same drag moves it");
}

/// During a search only the rows with something listed beneath them fold: a matching
/// placement with nothing under it is a leaf, not an open row with nothing in it.
#[test]
fn only_rows_with_something_beneath_fold_during_a_search() {
    let mut h = assembly();
    let folds = |name: &str| crate::browser::drawn_rows().into_iter().find(|r| r.0 == name).map(|r| r.3.is_some());
    search(&mut h, "m20");
    assert_eq!((folds("Column:1"), folds("Bolt M20:3"), folds("Washer M20:1")), (Some(true), Some(false), Some(false)));
    // The washer's body matches too: its placement folds to show it.
    search(&mut h, "washer");
    assert_eq!((folds("Washer M20:1"), folds("Washer")), (Some(true), Some(false)));
    // Without a search, every placement folds as before (the columns closed, so it is in view).
    for column in ["Column:1", "Column:2"] {
        h.app.tree.collapsed.insert(format!("o:{}", occurrence(&h, 0, column)));
    }
    search(&mut h, "");
    assert_eq!(folds("Bolt M20:3"), Some(true));
}

/// The kind list and the buttons fit the browser in every language: a long translation moves a
/// button to the next line rather than running past the panel's edge, where it would be cut off,
/// and a button's label never wraps inside it (the two buttons stay one line high).
#[test]
fn the_search_bar_fits_the_browser_in_every_language() {
    let mut h = assembly();
    search(&mut h, "m20");
    for catalog in crate::i18n::LOCALES {
        h.app.preferences.language = catalog.id.to_string();
        h.frames(2);
        // The filter is in the header's field; Select all and Hide others are on the line under it.
        for (inside, name) in [
            ("browser:search:bar", "browser:search:kinds"),
            ("browser:search:results", "browser:search:select-all"),
            ("browser:search:results", "browser:search:hide-others"),
        ] {
            let within = crate::scenario::rect_of(inside).unwrap_or_else(|| panic!("{}: no {inside}", catalog.id));
            let r = crate::scenario::rect_of(name).unwrap_or_else(|| panic!("{}: no {name}", catalog.id));
            assert!(r.max.x <= within.max.x + 0.5, "{}: {name} ends at {} past the browser's {}", catalog.id, r.max.x, within.max.x);
        }
        let height = |name| crate::scenario::rect_of(name).map(|r| r.height());
        assert_eq!(height("browser:search:select-all"), height("browser:search:hide-others"), "{}", catalog.id);
    }
}

/// @Nathan-Dane's compact design (#1634), state 1: the closed header says how many bodies the design
/// has, one or many.
#[test]
fn the_header_says_how_many_bodies_there_are() {
    let h = assembly();
    let status = |h: &Harness| {
        let id = solidcraft_engine::panels::InstanceId::new("browser").unwrap();
        h.app.panel_runtime().unwrap().instance_presentation(&id).unwrap().status
    };
    assert_eq!(status(&h).as_deref(), Some("10 bodies"));
    let mut one = Harness::new();
    one.app.home.open = false;
    one.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"})).unwrap();
    one.frames(3);
    assert_eq!(status(&one).as_deref(), Some("1 body"));
}

/// State 2: the field takes the title's place in the panel's header, level with the header's
/// actions, so a search costs no row of the tree; the first row under the header is the tree's own.
#[test]
fn the_field_takes_the_titles_place_in_the_header() {
    let mut h = assembly();
    let magnifier = handle_at("browser:magnifier").unwrap();
    let first_row = handle_at("row:Document Settings").unwrap();
    open(&mut h);
    let frame = crate::scenario::rect_of("browser:search:frame").unwrap();
    assert!((frame.center().y - magnifier.y).abs() <= 1.0, "the box {frame:?} is on the header's line at {}", magnifier.y);
    assert!((handle_at("row:Document Settings").unwrap().y - first_row.y).abs() <= 0.5, "the tree doesn't move down");
}

/// @Nathan-Dane's box (#1634): the magnifier, the field, the filter and the × all inside one frame,
/// as tall as a close button, inset from the panel's edge; the magnifier in it ends the search.
#[test]
fn the_icons_sit_inside_the_search_box() {
    let t = solidcraft_theme::Tokens::get();
    let mut h = assembly();
    open(&mut h);
    let frame = crate::scenario::rect_of("browser:search:frame").unwrap();
    let bar = crate::scenario::rect_of("browser:search:bar").unwrap();
    assert!((frame.height() - t.form_close_size).abs() <= 0.5, "{frame:?}");
    assert!((frame.left() - bar.left() - t.space_6).abs() <= 0.5, "inset from the edge: {frame:?} in {bar:?}");
    let field = crate::scenario::rect_of("browser:search").unwrap();
    let kinds = crate::scenario::rect_of("browser:search:kinds").unwrap();
    assert!(frame.contains_rect(field) && frame.contains_rect(kinds), "{field:?} {kinds:?} in {frame:?}");
    let (magnifier, clear) = (handle_at("browser:magnifier").unwrap(), handle_at("browser:search:clear").unwrap());
    assert!(frame.contains(magnifier) && frame.contains(clear), "{magnifier:?} {clear:?} in {frame:?}");
    // In the design's order: the magnifier, the field, the filter, the ×.
    assert!(magnifier.x < field.left() && field.right() <= kinds.left() && kinds.right() <= clear.x);
    search(&mut h, "washer");
    click(&mut h, "browser:magnifier");
    assert!(!h.app.tree.search.on() && handle_at("browser:search").is_none(), "the magnifier ends the search");
}

/// State 5: a search that finds nothing says so, names the text, and offers to end the search.
#[test]
fn no_match_offers_to_end_the_search() {
    let mut h = assembly();
    open(&mut h);
    search(&mut h, "zzz");
    assert!(h.widget("Nothing named “zzz”").is_some(), "it names the text");
    assert!(handle_at("browser:search:end").is_some(), "End search is offered");
    click(&mut h, "browser:search:end");
    assert!(!h.app.tree.search.on() && h.app.tree.search.text.is_empty());
    assert!(handle_at("browser:search").is_none(), "the field closes");
    assert!(rows().iter().any(|r| r == "Document Settings"));
    // With kinds ticked, nothing found means none of those kinds: the washer still has the name,
    // so the note doesn't say nothing does.
    open(&mut h);
    search(&mut h, "washer");
    pick_kind(&mut h, "sketch");
    assert_eq!(total(&h), 0);
    assert!(h.widget(solidcraft_ui_text::tr_by_id("ui.browser_search_none")).is_some(), "it says no matches");
    assert!(h.widget("Nothing named “washer”").is_none());
}

/// State 6: after Hide others the line under the field says how many it hid, and its Undo brings them
/// back in one step; the search stays.
#[test]
fn hide_others_says_how_many_it_hid_and_undoes() {
    let mut h = assembly();
    search(&mut h, "washer m20");
    assert!(handle_at("browser:search:undo").is_none());
    click(&mut h, "browser:search:hide-others");
    assert_eq!(h.app.tree.search.hid(&h.app.session), Some(9));
    assert!(handle_at("browser:search:undo").is_some());
    click(&mut h, "browser:search:undo");
    assert!(hidden_world(&h).is_empty(), "Undo shows them again");
    assert_eq!(h.app.tree.search.hid(&h.app.session), None);
    assert!(handle_at("browser:search:undo").is_none());
    assert!(h.app.tree.search.on() && h.app.tree.search.text == "washer m20");
    // Any other step ends the line too: it said what Hide others did, and that is no longer the last.
    click(&mut h, "browser:search:hide-others");
    h.app.run("browser.visibility", json!({"items": ["Base plate"], "visible": true})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.search.hid(&h.app.session), None);
}

/// State 7: a folded Browser keeps its search, field and all, in its header.
#[test]
fn a_folded_browser_keeps_its_search_in_the_header() {
    let mut h = assembly();
    open(&mut h);
    search(&mut h, "washer");
    fold_browser(&mut h, true);
    h.frames(2);
    assert!(browser_folded(&h));
    assert!(handle_at("browser:search").is_some(), "the field stays in the folded header");
    assert!(h.app.tree.search.on() && h.app.tree.search.text == "washer");
}

/// Canvases appear in the Browser's kind filter when the design has any, filter the Browser tree
/// down to matching canvases, and Select all picks them in the tree.
#[test]
fn canvases_appear_in_the_kind_list_filter_the_tree_and_select_all() {
    let mut h = assembly();
    // Without canvases, the kind list omits Canvas.
    open(&mut h);
    click(&mut h, "browser:search:kinds");
    assert!(handle_at("browser:search:kind:canvas").is_none(), "no canvases yet");
    click(&mut h, "browser:search:kinds");

    // Insert two canvases and verify the filter option appears and works.
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data = crate::scenario::image_file(&png);
    let insert = |h: &mut crate::scenario::Harness, p: serde_json::Value| {
        solidcraft_engine::doc::ids::ObjectId::from_json(&h.app.run("canvas.insert", p).unwrap()["canvas"]).unwrap()
    };
    let front = insert(&mut h, json!({"path": data, "plane": "XY", "width": 80, "name": "Front blueprint"}));
    let logo = insert(&mut h, json!({"path": data, "plane": "XZ", "width": 40, "name": "Logo decal"}));
    h.frames(3);

    open(&mut h);
    click(&mut h, "browser:search:kinds");
    assert!(handle_at("browser:search:kind:canvas").is_some(), "Canvases appears in the filter menu");
    click(&mut h, "browser:search:kind:canvas");
    assert_eq!(kinds(&h), [Kind::Canvas]);
    assert_eq!(total(&h), 2);
    assert_eq!((count("Canvases"), count("Front blueprint"), count("Logo decal")), (1, 1, 1));
    for gone in ["Document Settings", "Origin", "Bodies", "Sketches", "Joints", "Base plate", "Washer seat"] {
        assert_eq!(count(gone), 0, "{gone} should be hidden when filtering by Canvases");
    }
    let counts = h.app.tree.search.hits().map(|hits| Kind::ALL.map(|k| hits.search.count(k)));
    assert_eq!(counts, Some([9, 10, 7, 1, 1, 2, 10, 0, 0, 0]));
    click(&mut h, "browser:search:kinds");

    // Combining text with the Canvases filter narrows further.
    search(&mut h, "logo");
    assert_eq!((total(&h), count("Canvases"), count("Front blueprint"), count("Logo decal")), (1, 1, 0, 1));

    // Clearing text while keeping Canvases ticked and pressing Select all picks both canvases.
    search(&mut h, "");
    assert_eq!(total(&h), 2);
    click(&mut h, "browser:search:select-all");
    assert!(h.app.session.selection.is_empty());
    assert!(h.app.tree.picked_joints.is_empty());
    assert_eq!(h.app.tree.picked_canvases, [front, logo]);
}

/// Welds are found by number and by type, their rows in the Welds folder and their symbols' in Weld
/// Symbols, with only the groups that hold one; Select all selects the welds, and the filter lists
/// the two kinds apart.
#[test]
fn welds_and_their_symbols_are_found_by_number_and_type() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1300}));
    let ids = [0, 1].map(|n| crate::dialogs_weld::tests::tee_weld(&mut h.app, n));
    h.app.run("browser.group", json!({"folder": "welds", "name": "Frame", "items": [ids[0].to_string()]})).unwrap();
    h.frames(3);
    // A symbol's row goes by its weld's name alone, whatever its sizes and sign say.
    let symbol = |weld: &str| handle_at(&format!("row:{weld}")).is_some();
    search(&mut h, "w2");
    assert_eq!((total(&h), handle_at("row:W2 Fillet").is_some(), symbol("W2"), symbol("W1")), (2, true, true, false));
    assert_eq!((count("Welds"), count("Annotations"), count("Weld Symbols")), (1, 1, 1), "the rows they are in");
    for gone in ["W1 Fillet", "Frame", "Bodies", "Base1", "Origin"] {
        assert_eq!(count(gone), 0, "{gone} doesn't match `w2`");
    }
    let selectable = |h: &Harness| h.app.tree.search.hits().map(|hits| hits.selectable());
    assert_eq!(selectable(&h), Some(1), "the weld and its symbol are one weld to select");
    click(&mut h, "browser:search:select-all");
    assert_eq!(crate::browser::selected_welds(&h.app), [ids[1]]);
    search(&mut h, "w1");
    assert_eq!((count("Frame"), handle_at("row:W1 Fillet").is_some(), count("W2 Fillet")), (1, true, 0), "in its group");
    search(&mut h, "fillet");
    assert_eq!((total(&h), handle_at("row:W1 Fillet").is_some(), handle_at("row:W2 Fillet").is_some()), (4, true, true));
    assert_eq!(selectable(&h), Some(2));
    pick_kind(&mut h, "weld_symbol");
    assert_eq!((total(&h), count("Welds"), symbol("W1"), symbol("W2")), (2, 0, true, true));
}

#[test]
fn a_feature_name_finds_and_selects_the_feature_in_both_browser_layouts() {
    let mut h = assembly();
    let id = h.app.session.doc.find_feature("Shape A").unwrap().id;
    for compact in [false, true] {
        h.app.preferences.history_in_browser = compact;
        search(&mut h, "shape a");
        assert_eq!((total(&h), count("Shape A")), (1, 1));
        assert!(handle_at(&format!("row:browser-feature:c0:{id}")).is_some());
        pick_kind(&mut h, "feature");
        click(&mut h, "browser:search:select-all");
        assert_eq!(h.app.session.selection, [Sel::Feature { id }]);
        h.app.tree.search.clear();
        h.frames(2);
    }
}

/// The indexed path must retain a result for every occurrence and respect
/// the independent search fold of each placement.
#[test]
fn feature_search_keeps_repeated_placement_rows_and_search_folds() {
    let mut h = assembly();
    search(&mut h, "shape c");
    assert_eq!((total(&h), count("Shape C")), (6, 6));
    let bolt = occurrence(&h, 0, "Bolt M20:3");
    let key = format!("o:{bolt}/features");
    assert!(crate::browser::is_open(&h.app, &key, false));
    crate::browser::toggle(&mut h.app, &key, false);
    h.frames(2);
    assert_eq!((total(&h), count("Shape C")), (6, 5));
    crate::browser::toggle(&mut h.app, &key, false);
    h.frames(2);
    assert_eq!((total(&h), count("Shape C")), (6, 6));
}

/// #26338: ticking another kind keeps the rows closed in a text search; new text opens them.
#[test]
fn another_kind_keeps_the_rows_closed_in_a_text_search() {
    let mut h = assembly();
    search(&mut h, "m2");
    h.app.tree.search.kinds = [Kind::Body].into();
    h.frames(2);
    h.app.tree.search.toggle_closed("row");
    h.app.tree.search.kinds = [Kind::Body, Kind::Sketch].into();
    h.frames(2);
    assert!(h.app.tree.search.closed("row"), "still closed with another kind ticked");
    h.app.tree.search.text = "bolt".into();
    h.frames(2);
    assert!(!h.app.tree.search.closed("row"), "another text opens it again");
}

/// #26338: with kinds ticked and nothing typed, folded rows stay folded while the filter goes on,
/// changes and goes off, and a fold made under the filter stays too. Text still opens its hits.
#[test]
fn the_kind_filter_keeps_the_trees_folds() {
    let mut h = assembly();
    h.app.preferences.browser_components_open = true;
    h.frames(2);
    let (c1, c2) = (occurrence(&h, 0, "Column:1"), occurrence(&h, 0, "Column:2"));
    // What is in a column's placement: the two bolts.
    let inside = |c: u64| placements().iter().filter(|p| p.len() == 2 && p[0] == c).count();
    assert_eq!((inside(c1), inside(c2), count("Base plate")), (2, 2, 1));
    open(&mut h);
    click(&mut h, &format!("fold:occurrence:{c1}"));
    crate::browser::toggle(&mut h.app, "c0/bodies", true);
    h.frames(2);
    assert_eq!((inside(c1), inside(c2), count("Base plate")), (0, 2, 0));
    pick_kind(&mut h, "body");
    assert_eq!((inside(c1), inside(c2), count("Base plate")), (0, 2, 0), "the filter on");
    click(&mut h, &format!("fold:occurrence:{c2}"));
    assert_eq!((inside(c1), inside(c2)), (0, 0));
    pick_kind(&mut h, "sketch");
    assert_eq!((inside(c1), inside(c2), count("Base plate"), count("Bolt holes")), (0, 0, 0, 1), "the filter changed");
    pick_kind(&mut h, "all");
    assert!(!h.app.tree.search.on());
    assert_eq!((inside(c1), inside(c2), count("Base plate")), (0, 0, 0), "the filter off");
    // Text opens the folded Bodies folder to show its hit, and the fold comes back without it.
    search(&mut h, "base plate");
    assert_eq!(count("Base plate"), 1);
    search(&mut h, "");
    assert_eq!(count("Base plate"), 0);
}

/// #26235: Search the Browser matches group names, exposes Groups in the kind filter, and lets
/// Select all / Hide others act on the matched group's bodies.
#[test]
fn searching_finds_groups_filters_by_group_kind_and_acts_on_group_bodies() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1300}));
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt1"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Nut1"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Frame"})).unwrap();
    let fasteners =
        h.app.run("browser.group", json!({"folder": "bodies", "name": "Fasteners", "items": ["Bolt1"]})).unwrap()["group"].as_u64().unwrap();
    let _hardware = h.app.run("browser.group", json!({"folder": "bodies", "name": "Nuts", "parent": fasteners, "items": ["Nut1"]})).unwrap()["group"]
        .as_u64()
        .unwrap();
    h.frames(3);

    // Searching "Fasteners" shows the group under Bodies while hiding unrelated bodies.
    search(&mut h, "fasteners");
    assert_eq!(total(&h), 1);
    assert_eq!((count("Bodies"), count("Fasteners"), count("Frame")), (1, 1, 0));

    // Select all selects the bodies inside the matched group (including nested subgroups).
    click(&mut h, "browser:search:select-all");
    let mut selected: Vec<String> = h
        .app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Body { name } => Some(name.clone()),
            _ => None,
        })
        .collect();
    selected.sort();
    assert_eq!(selected, ["Bolt1", "Nut1"]);

    // Hide others isolates the matched group's bodies, hiding Frame.
    click(&mut h, "browser:search:hide-others");
    assert_eq!(hidden_world(&h), ["Frame"]);

    // Searching a nested subgroup keeps its parent group visible as ancestor.
    search(&mut h, "nuts");
    assert_eq!(total(&h), 1);
    assert_eq!((count("Bodies"), count("Fasteners"), count("Nuts")), (1, 1, 1));

    // Kind filter includes Groups and lists both groups when ticked with no text.
    search(&mut h, "");
    open(&mut h);
    click(&mut h, "browser:search:kinds");
    assert!(handle_at("browser:search:kind:group").is_some(), "Groups appears in the kind filter");
    click(&mut h, "browser:search:kind:group");
    assert_eq!(kinds(&h), [Kind::Group]);
    assert_eq!((total(&h), count("Fasteners"), count("Nuts"), count("Frame")), (2, 1, 1, 0));
}
