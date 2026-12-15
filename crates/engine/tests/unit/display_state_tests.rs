//! The display-state value (`crate::display_state`) and the commands that save, apply, rename and delete states.

use serde_json::json;

use crate::large_assembly_tests::generated_assembly;
use crate::{Session, Visibility};

fn session() -> (Session, Vec<String>) {
    let s = Session::new(generated_assembly(3));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 12);
    (s, names)
}

fn hidden(s: &Session) -> Vec<String> {
    let mut h = s.visibility.hidden_bodies.clone();
    h.sort();
    h
}

fn sorted(v: &[String]) -> Vec<String> {
    let mut v = v.to_vec();
    v.sort();
    v
}

fn hide(s: &mut Session, names: &[&String]) {
    s.execute("browser.visibility", &json!({"items": names, "visible": false})).unwrap();
}

#[test]
fn snapshot_captures_applies_and_compares() {
    let (mut s, n) = session();
    let empty = s.capture_visibility();
    assert_eq!(empty, s.capture_visibility());
    hide(&mut s, &[&n[0]]);
    let one = s.capture_visibility();
    assert_ne!(empty, one);
    s.apply_visibility(&empty);
    assert_eq!(s.visibility, Visibility::default());
    s.apply_visibility(&one);
    assert_eq!(hidden(&s), vec![n[0].clone()]);
    assert_eq!(s.capture_visibility(), one);
}

#[test]
fn a_saved_state_comes_back_and_is_saved_with_the_design() {
    let (mut s, n) = session();
    hide(&mut s, &[&n[1], &n[2]]);
    let r = s.execute("display.save", &json!({"name": "Without parts"})).unwrap();
    assert_eq!(r["state"], "Without parts");
    s.execute("display.save", &json!({})).unwrap();
    assert_eq!(s.doc.display_states.len(), 2);
    assert_eq!(s.doc.display_states[1].name, "Display State2");
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("display.apply", &json!({"state": "Without parts"})).unwrap();
    assert_eq!(hidden(&s), sorted(&[n[1].clone(), n[2].clone()]));
    // The camera is never touched: Named Views own it.
    s.camera = None;
    s.execute("display.apply", &json!({"state": "Display State2"})).unwrap();
    assert!(s.camera.is_none());
    // Saved with the design and read back.
    let design = s.design().into_owned();
    let back = solidcraft_io::read_design(&solidcraft_io::write_design(&design).unwrap()).unwrap();
    assert_eq!(back.display_states, s.doc.display_states);
    let mut reopened = Session::new(back);
    reopened.execute("display.apply", &json!({"state": "Without parts"})).unwrap();
    assert!(!reopened.body_visible(&n[1]) && reopened.body_visible(&n[0]));
}

#[test]
fn display_states_are_renamed_deleted_listed_and_undone() {
    let (mut s, n) = session();
    hide(&mut s, &[&n[3]]);
    s.execute("display.save", &json!({"name": "A"})).unwrap();
    s.execute("display.save", &json!({"name": "B"})).unwrap();
    assert!(s.execute("display.rename", &json!({"state": "A", "name": "B"})).is_err(), "names are unique");
    assert!(s.execute("display.rename", &json!({"state": "Nope", "name": "C"})).is_err());
    assert!(s.execute("display.apply", &json!({"state": "Nope"})).is_err());
    s.execute("display.rename", &json!({"state": "A", "name": "Assembly"})).unwrap();
    let names = |s: &mut Session| -> Vec<String> {
        s.execute("display.list", &json!({})).unwrap()["states"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names(&mut s), vec!["Assembly", "B"]);
    // Saving again under a name replaces it, in place of a second one.
    s.execute("display.save", &json!({"name": "B"})).unwrap();
    assert_eq!(names(&mut s), vec!["Assembly", "B"]);
    s.execute("display.delete", &json!({"state": "Assembly"})).unwrap();
    assert_eq!(names(&mut s), vec!["B"]);
    // Saving, renaming and deleting are design edits and undo; the visibility is not touched.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(names(&mut s), vec!["Assembly", "B"]);
    assert_eq!(hidden(&s), vec![n[3].clone()]);
}

#[test]
fn states_follow_renames_and_ignore_missing_bodies() {
    let (mut s, n) = session();
    hide(&mut s, &[&n[4]]);
    s.execute("display.save", &json!({"name": "S"})).unwrap();
    s.execute("body.rename", &json!({"body": &n[4], "name": "Renamed"})).unwrap();
    assert_eq!(s.doc.display_states[0].snapshot.visibility.hidden_bodies, vec!["Renamed".to_string()]);
    // A body that no longer exists in the state is a no-op; bodies not in it are shown.
    s.doc_mut().display_states[0].snapshot.visibility.hidden_bodies.push("Ghost".into());
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("display.apply", &json!({"state": "S"})).unwrap();
    assert!(!s.body_visible("Renamed") && s.body_visible(&n[0]));
}

#[test]
fn a_state_keeps_the_looks_and_the_active_one_is_found() {
    let (mut s, n) = session();
    assert_eq!(s.active_display_state(), None);
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#ff0000"})).unwrap();
    s.execute("display.save", &json!({"name": "Red"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Red"));
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#0000ff"})).unwrap();
    s.execute("display.save", &json!({"name": "Blue"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Blue"));
    // Applying a state brings back its looks, and hand changes make no state active.
    s.execute("display.apply", &json!({"state": "Red"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Red"));
    assert_eq!(s.doc.appearances.bodies[&n[0]].color, s.doc.display_states[0].appearances.as_ref().unwrap().bodies[&n[0]].color);
    hide(&mut s, &[&n[1]]);
    assert_eq!(s.active_display_state(), None);
}

#[test]
fn updating_a_state_keeps_its_place() {
    let (mut s, n) = session();
    for name in ["A", "B", "C"] {
        s.execute("display.save", &json!({ "name": name })).unwrap();
    }
    hide(&mut s, &[&n[0]]);
    s.execute("display.save", &json!({ "name": "A" })).unwrap();
    let order: Vec<&str> = s.doc.display_states.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(order, ["A", "B", "C"]);
    assert_eq!(s.doc.display_states[0].snapshot.visibility.hidden_bodies, vec![n[0].clone()]);
}

/// Applying a state is one undo step, as hiding and showing are (`browser.visibility`): undo puts
/// back what was hidden and the looks together, redo applies the state again.
#[test]
fn applying_a_state_is_one_undo_step_that_restores_visibility_and_looks() {
    let (mut s, n) = session();
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#ff0000"})).unwrap();
    hide(&mut s, &[&n[1], &n[2]]);
    s.execute("display.save", &json!({"name": "Red, two hidden"})).unwrap();
    // Another look: a different colour, one other body hidden.
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#0000ff"})).unwrap();
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    hide(&mut s, &[&n[3]]);
    let (before_hidden, before_looks, before_visibility) = (hidden(&s), s.doc.appearances.clone(), s.visibility.clone());
    let steps = s.undo.len();

    s.execute("display.apply", &json!({"state": "Red, two hidden"})).unwrap();
    assert_eq!(s.undo.len(), steps + 1, "one undo step, not one per changed list");
    assert_eq!(hidden(&s), sorted(&[n[1].clone(), n[2].clone()]));
    assert_ne!(s.doc.appearances, before_looks);
    let applied = (s.visibility.clone(), s.doc.appearances.clone());

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(hidden(&s), before_hidden, "undo shows what was shown before");
    assert_eq!(s.visibility, before_visibility);
    assert_eq!(s.doc.appearances, before_looks, "and gives the bodies their old looks");
    assert_eq!(s.undo.len(), steps);

    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!((s.visibility.clone(), s.doc.appearances.clone()), applied);
}

#[test]
fn applying_a_state_that_changes_only_visibility_undoes_like_browser_visibility() {
    let (mut s, n) = session();
    hide(&mut s, &[&n[5]]);
    s.execute("display.save", &json!({"name": "Hidden 5"})).unwrap();
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    assert!(s.visibility.hidden_bodies.is_empty());
    let steps = s.undo.len();
    s.execute("display.apply", &json!({"state": "Hidden 5"})).unwrap();
    assert_eq!(s.undo.len(), steps + 1);
    assert!(!s.body_visible(&n[5]));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.body_visible(&n[5]));
    // Applying what is already shown changes nothing and adds no step.
    s.execute("display.apply", &json!({"state": "Hidden 5"})).unwrap();
    let steps = s.undo.len();
    s.execute("display.apply", &json!({"state": "Hidden 5"})).unwrap();
    assert_eq!(s.undo.len(), steps);
}

/// Locking a body is not part of how the design looks: a state neither stores nor changes it.
#[test]
fn a_state_leaves_locked_bodies_alone() {
    let (mut s, n) = session();
    s.visibility.locked_bodies = vec![n[0].clone()];
    hide(&mut s, &[&n[1]]);
    s.execute("display.save", &json!({"name": "S"})).unwrap();
    assert!(s.doc.display_states[0].snapshot.visibility.locked_bodies.is_empty());
    assert_eq!(s.active_display_state(), Some("S"));
    s.visibility.locked_bodies = vec![n[2].clone()];
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("display.apply", &json!({"state": "S"})).unwrap();
    assert_eq!(s.visibility.locked_bodies, vec![n[2].clone()]);
    assert_eq!(s.active_display_state(), Some("S"));
}

/// A state's looks follow a body rename, as its hidden list does.
#[test]
fn a_state_keeps_the_looks_of_a_renamed_body() {
    let (mut s, n) = session();
    s.execute("appearance.assign", &json!({"bodies": [&n[4]], "color": "#00ff00"})).unwrap();
    s.execute("display.save", &json!({"name": "Green"})).unwrap();
    s.execute("body.rename", &json!({"body": &n[4], "name": "Renamed"})).unwrap();
    let looks = s.doc.display_states[0].appearances.as_ref().unwrap();
    assert!(looks.bodies.contains_key("Renamed") && !looks.bodies.contains_key(&n[4]));
}

// ---- Display states of one configuration (#5309) ----

fn two_configurations() -> (Session, Vec<String>) {
    let (mut s, n) = session();
    s.execute("config.row", &json!({"name": "A"})).unwrap();
    s.execute("config.row", &json!({"name": "B"})).unwrap();
    (s, n)
}

fn listed(s: &mut Session) -> (Vec<String>, Vec<String>) {
    let r = s.execute("display.list", &json!({})).unwrap();
    let names = |k: &str| r[k].as_array().map(|a| a.iter().map(|x| x["name"].as_str().unwrap().to_string()).collect()).unwrap_or_default();
    (names("states"), names("configuration_states"))
}

/// A configuration's own state is offered and applied only while that configuration is active;
/// switching configuration does not drop it.
#[test]
fn a_configuration_has_display_states_of_its_own() {
    let (mut s, n) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    hide(&mut s, &[&n[1]]);
    let saved = s.execute("display.save", &json!({"name": "Lid off", "scope": "configuration"})).unwrap();
    assert_eq!(saved["scope"], "configuration");
    s.execute("display.save", &json!({"name": "Everywhere"})).unwrap();
    assert_eq!(listed(&mut s), (vec!["Everywhere".to_string()], vec!["Lid off".to_string()]));
    assert_eq!(s.active_display_state(), Some("Everywhere"), "the first of the states that match");

    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    assert_eq!(listed(&mut s), (vec!["Everywhere".to_string()], vec![]));
    assert!(s.execute("display.apply", &json!({"state": "Lid off"})).is_err(), "another configuration's state is not on offer");
    assert_eq!(s.doc.config_display_states.len(), 1, "but it is kept");

    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("display.apply", &json!({"state": "Lid off"})).unwrap();
    assert_eq!(hidden(&s), vec![n[1].clone()]);
}

/// `scope: configuration` needs an active configuration; a state keeps its scope when replaced.
#[test]
fn a_configuration_state_needs_a_configuration_and_keeps_its_scope() {
    let (mut s, _) = two_configurations();
    assert!(s.execute("display.save", &json!({"name": "X", "scope": "configuration"})).is_err());
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    s.execute("display.save", &json!({"name": "X", "scope": "configuration"})).unwrap();
    let again = s.execute("display.save", &json!({"name": "X"})).unwrap();
    assert_eq!(again["scope"], "configuration", "an update keeps its scope");
    assert!(s.execute("display.save", &json!({"name": "X", "scope": "all"})).is_err(), "naming another scope is refused");
    assert_eq!(s.doc.config_display_states.values().map(Vec::len).sum::<usize>(), 1);
}

/// A name is used once among all of them, also across configurations that are not active.
#[test]
fn a_display_state_name_is_used_once_across_configurations() {
    let (mut s, _) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    s.execute("display.save", &json!({"name": "Lid off", "scope": "configuration"})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    assert!(s.execute("display.save", &json!({"name": "Lid off"})).is_err());
    s.execute("display.save", &json!({"name": "Other"})).unwrap();
    assert!(s.execute("display.rename", &json!({"state": "Other", "name": "Lid off"})).is_err());
}

/// Deleting a configuration drops its states; undo brings both back. A body rename reaches them.
#[test]
fn a_deleted_configuration_takes_its_display_states_and_undo_returns_them() {
    let (mut s, n) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    hide(&mut s, &[&n[0]]);
    s.execute("display.save", &json!({"name": "Mine", "scope": "configuration"})).unwrap();
    s.execute("body.rename", &json!({"body": &n[0], "name": "Renamed"})).unwrap();
    let state = &s.doc.config_display_states.values().next().unwrap()[0];
    assert!(state.snapshot.visibility.hidden_bodies.contains(&"Renamed".to_string()), "the state follows the rename");
    s.execute("config.row", &json!({"name": "A", "delete": true})).unwrap();
    assert!(s.doc.config_display_states.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.config_display_states.values().map(Vec::len).sum::<usize>(), 1);
}

// ---- Isolate (#3504, #21276) ----

/// Isolate is a mode with its own way back (`before_isolate`), not a look: a state saved while
/// isolating keeps the isolated view and no Isolate record, and applying a state ends the Isolate
/// so that Exit Isolation never un-hides what the state hides.
#[test]
fn a_state_is_not_an_isolate_and_applying_one_ends_the_isolate() {
    let (mut s, n) = session();
    s.execute("browser.visibility", &json!({"visible": true, "items": [&n[0]], "isolate": true})).unwrap();
    assert!(s.visibility.before_isolate.is_some());
    s.execute("display.save", &json!({"name": "Only first"})).unwrap();
    assert!(s.doc.display_states[0].snapshot.visibility.before_isolate.is_none());
    assert_eq!(s.active_display_state(), Some("Only first"), "the isolated view matches the state");

    s.execute("browser.unisolate", &json!({})).unwrap();
    assert!(hidden(&s).is_empty());
    s.execute("display.apply", &json!({"state": "Only first"})).unwrap();
    assert!(s.visibility.before_isolate.is_none(), "the state shows the isolated view as a plain view");
    assert_eq!(hidden(&s).len(), n.len() - 1);

    // Applying a state while isolating ends the Isolate: Exit Isolation then has nothing to put back.
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("display.save", &json!({"name": "All"})).unwrap();
    s.execute("browser.visibility", &json!({"visible": true, "items": [&n[1]], "isolate": true})).unwrap();
    s.execute("display.apply", &json!({"state": "All"})).unwrap();
    assert!(s.visibility.before_isolate.is_none());
    assert!(hidden(&s).is_empty());
    assert!(s.execute("browser.unisolate", &json!({})).is_err(), "nothing is isolated any more");
}

/// Two states that show the same thing (one saved from the other): the one saved or applied last
/// is the active one, not the first in the list.
#[test]
fn of_two_states_that_show_the_same_the_last_used_is_active() {
    let (mut s, n) = session();
    hide(&mut s, &[&n[1]]);
    s.execute("display.save", &json!({"name": "First"})).unwrap();
    s.execute("display.save", &json!({"name": "Copy"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Copy"), "a state just saved is the active one");
    s.execute("display.apply", &json!({"state": "First"})).unwrap();
    assert_eq!(s.active_display_state(), Some("First"));
    s.execute("display.apply", &json!({"state": "Copy"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Copy"), "applying the later one moves the marker to it");
    // Updating it from what is shown (as the menu's Update does) keeps it the active one.
    hide(&mut s, &[&n[2]]);
    s.execute("display.save", &json!({"name": "Copy"})).unwrap();
    s.execute("display.apply", &json!({"state": "First"})).unwrap();
    s.execute("display.apply", &json!({"state": "Copy"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Copy"));
    s.execute("display.rename", &json!({"state": "Copy", "name": "Renamed"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Renamed"));
}

/// Each configuration shows the state it showed last: switching to it brings that state back,
/// a configuration that showed none leaves the view alone, and one undo reverses the switch and
/// the view together.
#[test]
fn a_configuration_brings_back_the_state_it_showed() {
    let (mut s, n) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    hide(&mut s, &[&n[1]]);
    s.execute("display.save", &json!({"name": "Lid off", "scope": "configuration"})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    assert_eq!(hidden(&s), vec![n[1].clone()], "B showed no state: the view stays as it is");

    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("display.save", &json!({"name": "Everything"})).unwrap();
    assert!(hidden(&s).is_empty());

    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    assert_eq!(hidden(&s), vec![n[1].clone()], "A brings back `Lid off`");
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    assert!(hidden(&s).is_empty(), "B brings back `Everything`");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.configs.active.as_deref(), Some("A"), "one undo returns to A ...");
    assert_eq!(hidden(&s), vec![n[1].clone()], "... and to A's view");

    // The choice is saved with the design and follows renames and deletes.
    assert_eq!(s.doc.config_display_state_choice.len(), 2);
    s.execute("display.rename", &json!({"state": "Everything", "name": "All shown"})).unwrap();
    assert!(s.doc.config_display_state_choice.values().any(|c| c == "All shown"));
    s.execute("display.delete", &json!({"state": "All shown"})).unwrap();
    assert_eq!(s.doc.config_display_state_choice.len(), 1);
    let back: solidcraft_doc::Document = serde_json::from_value(serde_json::to_value(&s.doc).unwrap()).unwrap();
    assert_eq!(back.config_display_state_choice, s.doc.config_display_state_choice);
}

/// A state moves between every configuration's and the active configuration's own.
#[test]
fn a_state_moves_between_every_configuration_and_one() {
    let (mut s, n) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    hide(&mut s, &[&n[1]]);
    s.execute("display.save", &json!({"name": "Lid off"})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    s.execute("display.save", &json!({"name": "B view"})).unwrap();

    s.execute("display.scope", &json!({"state": "Lid off", "scope": "configuration"})).unwrap();
    assert_eq!(listed(&mut s), (vec!["B view".to_string()], vec!["Lid off".to_string()]));
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    assert_eq!(listed(&mut s), (vec!["B view".to_string()], vec![]), "A no longer offers it");
    assert!(
        !s.doc
            .config_display_state_choice
            .values()
            .any(|c| c == "Lid off" && s.doc.active_configuration_id().is_some_and(|id| s.doc.config_display_state_choice.get(&id) == Some(c)))
    );

    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    s.execute("display.scope", &json!({"state": "Lid off", "scope": "all"})).unwrap();
    assert_eq!(listed(&mut s), (vec!["B view".to_string(), "Lid off".to_string()], vec![]));
    assert!(s.doc.config_display_states.is_empty(), "an empty list is no list");
}

/// A configuration's appearance column decides that body's look: the state it brings back does
/// not paint over it, but still brings back what else it stored.
#[test]
fn a_restored_state_leaves_the_looks_a_column_decides() {
    let (mut s, n) = two_configurations();
    s.execute("config.configure", &json!({"appearances": [&n[0]]})).unwrap();
    s.execute("config.row", &json!({"name": "A", "values": {format!("appearance:{}", n[0]): "ABS - Red"}})).unwrap();
    s.execute("config.row", &json!({"name": "B", "values": {format!("appearance:{}", n[0]): "ABS - Blue"}})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": [&n[1]], "color": "#00ff00"})).unwrap();
    s.execute("display.save", &json!({"name": "B view"})).unwrap();
    let blue = s.doc.appearances.bodies.get(&n[0]).cloned().unwrap();

    // The column changes to red-for-B; the state still holds blue for the first body.
    s.execute("config.row", &json!({"name": "B", "values": {format!("appearance:{}", n[0]): "ABS - Red"}})).unwrap();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": [&n[1]], "color": "#ff00ff"})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    let first = s.doc.appearances.bodies.get(&n[0]).cloned().unwrap();
    assert_ne!(first, blue, "the column's look is kept, not the state's");
    assert_eq!(s.doc.appearances.bodies.get(&n[1]).unwrap().color, [0, 255, 0], "the rest of the state's looks come back");
}

/// A view that already shows what a state shows is left alone, whatever order things were hidden
/// in: no undo step, and the state is the marked one.
#[test]
fn a_view_that_shows_what_a_state_shows_is_left_alone_in_any_order() {
    let (mut s, n) = session();
    hide(&mut s, &[&n[1], &n[2]]);
    s.execute("display.save", &json!({"name": "Two hidden"})).unwrap();
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    hide(&mut s, &[&n[2]]);
    hide(&mut s, &[&n[1]]);
    assert_eq!(s.active_display_state(), Some("Two hidden"), "the order things were hidden in does not matter");
    let steps = s.undo.len();
    s.execute("display.apply", &json!({"state": "Two hidden"})).unwrap();
    assert_eq!(s.undo.len(), steps, "applying what is shown adds no step");
}

/// A state keeps the opacity of a body, and follows it when the body is renamed.
#[test]
fn a_state_keeps_the_opacity_of_a_renamed_body() {
    let (mut s, n) = session();
    s.execute("browser.opacity", &json!({"percent": 25, "bodies": [&n[0]]})).unwrap();
    s.execute("display.save", &json!({"name": "Faded"})).unwrap();
    s.execute("body.rename", &json!({"body": &n[0], "name": "Faded body"})).unwrap();
    s.execute("browser.opacity", &json!({"percent": 100, "bodies": ["Faded body"]})).unwrap();
    s.execute("display.apply", &json!({"state": "Faded"})).unwrap();
    assert_eq!(s.visibility.opacity.bodies().get("Faded body"), Some(&25));
}

/// Applying a state puts its looks over the design's: what was painted after the state was saved
/// keeps its paint, as a body made since is shown. What the state knows is restored.
#[test]
fn applying_a_state_keeps_what_was_painted_after_it_was_saved() {
    let (mut s, n) = session();
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#ff0000"})).unwrap();
    s.execute("display.save", &json!({"name": "Red first"})).unwrap();
    let red = s.doc.appearances.bodies[&n[0]].clone();

    // A body painted after the state was saved, and one the state knows painted another colour.
    s.execute("appearance.assign", &json!({"bodies": [&n[1]], "color": "#00ff00"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#0000ff"})).unwrap();
    let green = s.doc.appearances.bodies[&n[1]].clone();

    s.execute("display.apply", &json!({"state": "Red first"})).unwrap();
    assert_eq!(s.doc.appearances.bodies[&n[0]], red, "the state's look is restored");
    assert_eq!(s.doc.appearances.bodies[&n[1]], green, "the body painted since keeps its paint");
    assert_eq!(s.active_display_state(), Some("Red first"), "the state is the active one with more looks around");

    // One undo puts back what the apply changed, and only that.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.appearances.bodies[&n[1]], green);
    assert_ne!(s.doc.appearances.bodies[&n[0]], red);
}

/// The same for a face painted after the state was saved: the state's face looks are restored,
/// another face keeps its paint.
#[test]
fn applying_a_state_keeps_a_face_painted_after_it_was_saved() {
    use solidcraft_doc::appearance::FaceLook;
    let (mut s, n) = session();
    let face = |point: [f64; 3], color: [u8; 3]| -> FaceLook {
        serde_json::from_value(json!({"body": &n[0], "point": point, "look": {"name": "Paint", "color": color, "opacity": 1.0}})).unwrap()
    };
    std::sync::Arc::make_mut(&mut s.doc).appearances.faces.push(face([1.0, 2.0, 3.0], [255, 0, 0]));
    s.execute("display.save", &json!({"name": "One face"})).unwrap();

    let doc = std::sync::Arc::make_mut(&mut s.doc);
    doc.appearances.faces[0] = face([1.0, 2.0, 3.0], [0, 0, 255]);
    doc.appearances.faces.push(face([4.0, 5.0, 6.0], [0, 255, 0]));
    s.execute("display.apply", &json!({"state": "One face"})).unwrap();

    let faces = &s.doc.appearances.faces;
    assert_eq!(faces.len(), 2, "no face paint was lost or doubled");
    assert_eq!(faces[0].look.color, [255, 0, 0], "the state's face look is restored");
    assert_eq!(faces[1].look.color, [0, 255, 0], "the face painted since keeps its paint");
}

/// A face can hold several strokes of paint, one over another, at different points of the same
/// named face. Applying a state brings them all back, in their order: none is taken for another.
#[test]
fn a_state_keeps_every_stroke_of_paint_on_one_named_face() {
    use solidcraft_doc::appearance::FaceLook;
    let (mut s, n) = session();
    let stroke = |point: [f64; 3], color: [u8; 3]| -> FaceLook {
        serde_json::from_value(json!({"body": &n[0], "name": "F1:face:7", "point": point, "look": {"name": "Paint", "color": color, "opacity": 1.0}}))
            .unwrap()
    };
    let strokes = vec![stroke([1.0, 2.0, 3.0], [184, 115, 72]), stroke([4.0, 5.0, 6.0], [34, 34, 36])];
    std::sync::Arc::make_mut(&mut s.doc).appearances.faces = strokes.clone();
    s.execute("display.save", &json!({"name": "Two strokes"})).unwrap();
    // The first stroke is repainted after saving, so applying has something to put back.
    std::sync::Arc::make_mut(&mut s.doc).appearances.faces[0].look.color = [0, 0, 255];
    s.execute("display.apply", &json!({"state": "Two strokes"})).unwrap();
    assert_eq!(s.doc.appearances.faces, strokes, "both strokes, in order");
    assert_eq!(s.active_display_state(), Some("Two strokes"), "the state is the active one");

    // A stroke made since follows them, over them.
    let later = stroke([7.0, 8.0, 9.0], [255, 0, 0]);
    std::sync::Arc::make_mut(&mut s.doc).appearances.faces.push(later.clone());
    s.execute("display.apply", &json!({"state": "Two strokes"})).unwrap();
    assert_eq!(s.doc.appearances.faces, [strokes[0].clone(), strokes[1].clone(), later]);
}

/// A saved state that held a stale entry under the name a body is renamed to does not hold the
/// name twice, so the view it shows still matches it.
#[test]
fn a_rename_leaves_a_state_no_name_twice() {
    use solidcraft_doc::display_state::{NamedDisplayState, VisibilitySnapshot};
    let mut state = NamedDisplayState { name: "S".into(), snapshot: VisibilitySnapshot::default(), appearances: None };
    state.snapshot.visibility.hidden_bodies = vec!["A".into(), "B".into()];
    state.rename_body("A", "B");
    assert_eq!(state.snapshot.visibility.hidden_bodies, vec!["B".to_string()]);

    // A leftover entry under the new name alone does not hide the renamed body.
    state.snapshot.visibility.hidden_bodies = vec!["B".into()];
    state.rename_body("A", "B");
    assert!(state.snapshot.visibility.hidden_bodies.is_empty());
}

/// An unnamed state gets a name no other configuration's state has.
#[test]
fn an_unnamed_state_gets_a_name_no_other_configuration_has() {
    let (mut s, _) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    let a = s.execute("display.save", &json!({"scope": "configuration"})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    let b = s.execute("display.save", &json!({"scope": "configuration"})).unwrap();
    assert_ne!(a["state"], b["state"]);
    let c = s.execute("display.save", &json!({})).unwrap();
    assert_ne!(c["state"], a["state"]);
    assert_ne!(c["state"], b["state"]);
}
