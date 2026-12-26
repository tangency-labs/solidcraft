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

/// Switching back to a configuration brings back what its last display state hides, and leaves the
/// looks alone: a body painted after the state was saved keeps its colour, there and in the other
/// configuration. Colours that differ per configuration are its appearance columns' to set.
#[test]
fn a_configuration_switch_brings_back_what_is_hidden_and_keeps_the_looks() {
    let (mut s, n) = two_configurations();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    hide(&mut s, &[&n[2]]);
    s.execute("display.save", &json!({"name": "S"})).unwrap();
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#ff0000"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": [&n[1]], "color": "#00ff00"})).unwrap();
    let colours = |s: &Session| [&n[0], &n[1]].map(|b| s.doc.appearances.bodies.get(b).map(|l| l.color));

    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    assert_eq!(hidden(&s), vec![n[2].clone()], "what the state hides comes back");
    assert_eq!(colours(&s), [Some([255, 0, 0]), Some([0, 255, 0])], "the paint stays");
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    assert_eq!(colours(&s), [Some([255, 0, 0]), Some([0, 255, 0])], "and stays in the other configuration");
}

/// A configuration's appearance column still decides that body's look after a switch.
#[test]
fn a_configuration_switch_keeps_the_look_a_column_decides() {
    let (mut s, n) = two_configurations();
    s.execute("config.configure", &json!({"appearances": [&n[0]]})).unwrap();
    s.execute("config.row", &json!({"name": "A", "values": {format!("appearance:{}", n[0]): "ABS - Red"}})).unwrap();
    s.execute("config.row", &json!({"name": "B", "values": {format!("appearance:{}", n[0]): "ABS - Blue"}})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    s.execute("display.save", &json!({"name": "B view"})).unwrap();
    let blue = s.doc.appearances.bodies.get(&n[0]).cloned().unwrap();
    s.execute("config.row", &json!({"name": "B", "values": {format!("appearance:{}", n[0]): "ABS - Red"}})).unwrap();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    s.execute("config.activate", &json!({"row": "B"})).unwrap();
    assert_ne!(s.doc.appearances.bodies.get(&n[0]).cloned().unwrap(), blue, "the column's look is kept, not the state's");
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

/// A display state is a complete snapshot of the looks: applying it restores exactly what it saved.
/// A body or face painted after saving, and not kept with Update to What Is Shown Now, is gone
/// when the state comes back. That is a conscious choice of the design's author: the state is what
/// it was saved as, and Update is how new paint is kept.
#[test]
fn applying_a_state_restores_its_looks_exactly() {
    use solidcraft_doc::appearance::FaceLook;
    let (mut s, n) = session();
    let face = |point: [f64; 3], color: [u8; 3]| -> FaceLook {
        serde_json::from_value(json!({"body": &n[0], "point": point, "look": {"name": "Paint", "color": color, "opacity": 1.0}})).unwrap()
    };
    s.execute("appearance.assign", &json!({"bodies": [&n[0]], "color": "#ff0000"})).unwrap();
    std::sync::Arc::make_mut(&mut s.doc).appearances.faces.push(face([1.0, 2.0, 3.0], [255, 0, 0]));
    s.execute("display.save", &json!({"name": "First"})).unwrap();
    let first = s.doc.appearances.clone();

    // Painted after saving: a body, a new face, and a saved face repainted. Kept as another state.
    s.execute("appearance.assign", &json!({"bodies": [&n[1]], "color": "#00ff00"})).unwrap();
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    doc.appearances.faces[0] = face([1.0, 2.0, 3.0], [0, 0, 255]);
    doc.appearances.faces.push(face([4.0, 5.0, 6.0], [0, 255, 0]));
    s.execute("display.save", &json!({"name": "Second"})).unwrap();
    let second = s.doc.appearances.clone();

    // Back to the first: its looks exactly, the paint made since is gone.
    s.execute("display.apply", &json!({"state": "First"})).unwrap();
    assert_eq!(s.doc.appearances, first);
    assert_eq!(s.active_display_state(), Some("First"));
    // And the second brings its own back, whole.
    s.execute("display.apply", &json!({"state": "Second"})).unwrap();
    assert_eq!(s.doc.appearances, second);
    s.execute("display.apply", &json!({"state": "First"})).unwrap();
    assert_eq!(s.doc.appearances, first, "paint that was not saved with the state does not come back with it");

    // Update to What Is Shown Now keeps new paint with the state.
    s.execute("appearance.assign", &json!({"bodies": [&n[1]], "color": "#ff00ff"})).unwrap();
    s.execute("display.save", &json!({"name": "First"})).unwrap();
    let updated = s.doc.appearances.clone();
    s.execute("display.apply", &json!({"state": "Second"})).unwrap();
    s.execute("display.apply", &json!({"state": "First"})).unwrap();
    assert_eq!(s.doc.appearances, updated, "an updated state keeps the new paint");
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

/// A design that differs only in its display states is a different design: the whole-design
/// comparison the undo and "nothing changed" checks make must see saved states, the ones kept for
/// a configuration, and the state a configuration shows.
#[test]
fn designs_that_differ_only_in_display_states_are_not_equal() {
    let (mut s, _) = session();
    let before = (*s.doc).clone();
    s.execute("display.save", &json!({"name": "Plain"})).unwrap();
    assert_ne!(before, *s.doc, "a saved state is a difference");

    let with_state = (*s.doc).clone();
    let mut other = with_state.clone();
    other.config_display_state_choice.insert(1, "Plain".to_string());
    assert_ne!(with_state, other, "the state a configuration shows is a difference");

    let mut other = with_state.clone();
    other.config_display_states.insert(1, vec![with_state.display_states[0].clone()]);
    assert_ne!(with_state, other, "a state kept for one configuration is a difference");
}

/// A joint origin hidden by name is part of what a state shows: it comes back with the state,
/// and the state counts as shown only while the same origins are hidden.
#[test]
fn a_state_keeps_the_joint_origins_it_hid() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10})).unwrap();
    s.execute("joint.origin", &json!({"face": [0, 0, 10]})).unwrap();
    s.execute("joint.origin", &json!({"face": [10, 0, 5]})).unwrap();
    let origins: Vec<String> = s.doc.assembly.origins.iter().map(|o| o.name.clone()).collect();
    assert_eq!(origins.len(), 2, "{origins:?}");
    s.execute("browser.visibility", &json!({"items": origins, "visible": false})).unwrap();
    assert_eq!(sorted(&s.visibility.hidden_joint_origins), sorted(&origins));

    s.execute("display.save", &json!({"name": "Origins hidden"})).unwrap();
    assert_eq!(s.active_display_state(), Some("Origins hidden"));

    s.execute("browser.visibility", &json!({"items": origins, "visible": true})).unwrap();
    assert!(s.visibility.hidden_joint_origins.is_empty());
    assert_eq!(s.active_display_state(), None, "showing the origins again leaves the state");
    s.execute("display.apply", &json!({"state": "Origins hidden"})).unwrap();
    assert_eq!(sorted(&s.visibility.hidden_joint_origins), sorted(&origins));
    assert_eq!(s.active_display_state(), Some("Origins hidden"));

    // The same origins hidden in another order is the same view: apply leaves the list alone.
    s.visibility.hidden_joint_origins.reverse();
    let reversed = s.visibility.hidden_joint_origins.clone();
    s.execute("display.apply", &json!({"state": "Origins hidden"})).unwrap();
    assert_eq!(s.visibility.hidden_joint_origins, reversed);
}

fn created(s: &mut Session, name: &str) -> (u64, u64) {
    let c = s.execute("component.create", &json!({"name": name, "grounded": false})).unwrap();
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
}

/// Display states stay with the design they were saved in: a component extracted to its own file
/// takes none along, neither the design's nor a configuration's own (it has no configurations to
/// offer those under), so a state can be saved there under any name.
#[test]
fn extracting_a_component_leaves_the_display_states_behind() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    let (k, k_occ) = created(&mut s, "K");
    s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "body_name": "Lid"})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("file.save", &json!({"path": dir.path().join("asm.solidcraft")})).unwrap();
    s.execute("config.row", &json!({"name": "A"})).unwrap();
    s.execute("config.row", &json!({"name": "B"})).unwrap();
    s.execute("config.activate", &json!({"row": "A"})).unwrap();
    s.visibility.hidden_occurrences.push(vec![k_occ]);
    s.execute("display.save", &json!({"name": "All"})).unwrap();
    s.execute("display.save", &json!({"name": "Own", "scope": "configuration"})).unwrap();
    s.execute("component.extract", &json!({"component": k, "path": dir.path().join("k.solidcraft")})).unwrap();
    assert_eq!((s.doc.display_states.len(), s.doc.config_display_states.len()), (1, 1), "the design keeps its own");
    let mut part = Session::default();
    part.execute("doc.open", &json!({"path": dir.path().join("k.solidcraft")})).unwrap();
    assert!(part.doc.display_states.is_empty(), "{:?}", part.doc.display_states);
    assert!(part.doc.config_display_states.is_empty(), "{:?}", part.doc.config_display_states);
    assert!(part.doc.config_display_state_choice.is_empty(), "{:?}", part.doc.config_display_state_choice);
    part.execute("display.save", &json!({"name": "Own"})).unwrap();
}

/// A hidden, faded placement moved into another component stays hidden and faded in the display
/// states that hold it: applying one after the move does not show it again. Undo and redo move the
/// state with the placement, and the moved state is saved with the design.
#[test]
fn a_placement_moved_into_another_component_stays_hidden_in_a_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    let (holder, holder_occ) = created(&mut s, "M");
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    let (_, k) = created(&mut s, "K");
    s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.visibility.hidden_occurrences.push(vec![k]);
    s.execute("browser.opacity", &json!({"percent": 40, "paths": [[k]]})).unwrap();
    s.execute("display.save", &json!({"name": "K hidden"})).unwrap();
    s.visibility.hidden_occurrences.clear();

    s.execute("occurrence.reparent", &json!({"occurrence": k, "parent": holder})).unwrap();
    let saved = |s: &Session| s.doc.display_states[0].snapshot.visibility.clone();
    let moved = vec![vec![holder_occ, k]];
    assert_eq!(saved(&s).hidden_occurrences, moved);
    assert_eq!(saved(&s).opacity.placement(&[holder_occ, k]), 40);
    s.execute("display.apply", &json!({"state": "K hidden"})).unwrap();
    assert_eq!(s.visibility.hidden_occurrences, moved, "applying the state keeps it hidden");
    s.execute("edit.undo", &json!({})).unwrap();

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == k).unwrap().parent, 0);
    assert_eq!(saved(&s).hidden_occurrences, vec![vec![k]], "undo moves the state back with the placement");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(saved(&s).hidden_occurrences, moved, "and redo moves it again");

    let file = dir.path().join("moved.solidcraft");
    s.execute("file.save", &json!({"path": &file})).unwrap();
    let mut back = Session::default();
    back.execute("doc.open", &json!({"path": &file})).unwrap();
    assert_eq!(back.doc.display_states[0].snapshot.visibility.hidden_occurrences, moved, "saved with the design");
}

/// A state keeps one copy's sketch and a cable route hidden (`hidden_sketch_copies`,
/// `hidden_routes`): applying it hides them again, a view that shows them is another view, the
/// copy follows its placement into another component, and one of a deleted placement is left out.
#[test]
fn a_state_keeps_the_sketch_copies_and_routes_it_hid() {
    let mut s = Session::default();
    let (holder, holder_occ) = created(&mut s, "M");
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    let (k, first) = created(&mut s, "K");
    let sketch = s.execute("sketch.create", &json!({"plane": "XY", "name": "Aux"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [3, 3]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("occurrence.copy", &json!({"component": k, "translate": [0, 100, 0]})).unwrap();
    let second = s.doc.occurrences.iter().find(|o| o.component == k && o.id != first).unwrap().id;
    s.visibility.hidden_sketch_copies.entry(sketch).or_default().extend([vec![first], vec![second]]);
    s.visibility.hidden_routes.push(9);
    s.execute("display.save", &json!({"name": "S"})).unwrap();
    assert_eq!(s.active_display_state(), Some("S"));

    s.visibility.hidden_routes.clear();
    assert_eq!(s.active_display_state(), None, "the route is shown");
    s.execute("display.apply", &json!({"state": "S"})).unwrap();
    assert_eq!(s.visibility.hidden_routes, [9]);
    s.visibility.hidden_sketch_copies.clear();
    assert_eq!(s.active_display_state(), None, "the sketch copies are shown");
    s.execute("display.apply", &json!({"state": "S"})).unwrap();
    assert!(s.sketch_hidden(sketch, Some(&[first])) && s.sketch_hidden(sketch, Some(&[second])));

    s.execute("occurrence.reparent", &json!({"occurrence": first, "parent": holder})).unwrap();
    s.visibility.hidden_sketch_copies.clear();
    s.execute("display.apply", &json!({"state": "S"})).unwrap();
    assert!(s.sketch_hidden(sketch, Some(&[holder_occ, first])), "the state follows the moved placement");

    s.execute("selection.delete", &json!({"occurrences": [second.to_string()]})).unwrap();
    assert_eq!(s.active_display_state(), Some("S"), "a deleted placement is not compared");
    s.visibility.hidden_sketch_copies.clear();
    s.execute("display.apply", &json!({"state": "S"})).unwrap();
    assert_eq!(s.visibility.hidden_sketch_copies[&sketch], [vec![holder_occ, first]].into(), "nor hidden again");
    assert_eq!(s.active_display_state(), Some("S"));

    let back = solidcraft_io::read_design(&solidcraft_io::write_design(&s.design()).unwrap()).unwrap();
    assert_eq!(back.display_states, s.doc.display_states, "saved with the design");
}

/// A deleted body's name given to a new body: a state saved before hides nothing of the new body,
/// as the view's own hides do. Undoing the delete brings back what the state hid.
#[test]
fn a_state_does_not_hide_a_new_body_that_takes_a_deleted_name() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "body_name": "Keep"})).unwrap();
    s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "corner": [10, 0, 0], "body_name": "A"})).unwrap();
    s.execute("browser.opacity", &json!({"percent": 30, "bodies": ["A"]})).unwrap();
    hide(&mut s, &[&"A".to_string()]);
    s.execute("display.save", &json!({"name": "No A"})).unwrap();
    let saved = |s: &Session| {
        (s.doc.display_states[0].snapshot.visibility.hidden_bodies.clone(), s.doc.display_states[0].snapshot.visibility.opacity.body("A"))
    };

    s.execute("selection.delete", &json!({"items": [{"type": "body", "name": "A"}]})).unwrap();
    assert_eq!(saved(&s), (vec![], 100), "the state forgets the deleted body");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(saved(&s), (vec!["A".to_string()], 30), "undo brings it back");
    s.execute("edit.redo", &json!({})).unwrap();

    s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "corner": [20, 0, 0], "body_name": "A"})).unwrap();
    s.execute("display.apply", &json!({"state": "No A"})).unwrap();
    assert!(s.body_visible("A"), "the new A was not there when the state was saved");
}

/// Deleting the feature that made a body drops the look a saved state keeps for it, as it drops
/// the design's own: a later body given the name is not painted by the state. Undo brings it back.
#[test]
fn a_state_does_not_paint_a_new_body_that_takes_a_deleted_name() {
    let mut s = Session::default();
    let boxed = |s: &mut Session, x: i32, name: &str| {
        s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "corner": [x, 0, 0], "body_name": name})).unwrap();
        s.doc.features.last().unwrap().id
    };
    boxed(&mut s, 0, "Keep");
    let a = boxed(&mut s, 10, "A");
    s.execute("config.row", &json!({"name": "Row"})).unwrap();
    s.execute("config.activate", &json!({"row": "Row"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": ["Keep", "A"], "color": "#ff0000"})).unwrap();
    s.execute("appearance.assign", &json!({"body": "A", "faces": [[11, 1, 2]], "color": "#00ff00"})).unwrap();
    s.execute("display.save", &json!({"name": "Red"})).unwrap();
    s.execute("display.save", &json!({"name": "Own", "scope": "configuration"})).unwrap();
    let painted = |s: &Session| {
        let states = s.doc.display_states.iter().chain(s.doc.config_display_states.values().flatten());
        states
            .map(|d| d.appearances.as_ref().unwrap())
            .map(|l| (l.bodies.keys().cloned().collect::<Vec<_>>(), l.faces.iter().map(|f| f.body.clone()).collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    };
    let both = (vec!["A".to_string(), "Keep".to_string()], vec!["A".to_string()]);
    let kept = (vec!["Keep".to_string()], vec![]);
    assert_eq!(painted(&s), vec![both.clone(); 2]);

    s.execute("timeline.delete", &json!({"features": [a]})).unwrap();
    assert_eq!(painted(&s), vec![kept.clone(); 2], "the states forget the deleted body's looks, and no other");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(painted(&s), vec![both; 2], "undo brings them back");
    s.execute("edit.redo", &json!({})).unwrap();

    boxed(&mut s, 20, "A");
    s.execute("display.apply", &json!({"state": "Red"})).unwrap();
    assert!(!s.doc.appearances.bodies.contains_key("A"), "the new A was not there when the state was saved");
    assert!(s.doc.appearances.bodies.contains_key("Keep"));
}

/// A component placed twice: a state that hides a body in both placements follows a rename of
/// the body in each placement, once, and does not hide another body that takes the old name.
#[test]
fn a_state_follows_a_rename_in_every_placement_of_a_component() {
    let mut s = Session::default();
    let (k, _) = created(&mut s, "K");
    s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "body_name": "Lid"})).unwrap();
    s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "corner": [10, 0, 0], "body_name": "Base"})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("occurrence.copy", &json!({"component": k, "translate": [0, 100, 0]})).unwrap();
    let names = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let before = names(&s);
    let lids: Vec<String> = before.iter().filter(|n| n.starts_with("Lid")).cloned().collect();
    assert_eq!(lids.len(), 2, "{before:?}");
    s.execute("browser.visibility", &json!({"items": &lids, "visible": false})).unwrap();
    s.execute("display.save", &json!({"name": "No lids"})).unwrap();
    s.execute("browser.visibility", &json!({"folder": "bodies", "visible": true})).unwrap();

    s.execute("body.rename", &json!({"body": "Lid", "name": "Cap"})).unwrap();
    s.execute("body.rename", &json!({"body": "Base", "name": "Lid"})).unwrap();
    let after = names(&s);
    let caps: Vec<String> = after.iter().filter(|n| n.starts_with("Cap")).cloned().collect();
    assert_eq!(caps.len(), 2, "{after:?}");
    s.execute("display.apply", &json!({"state": "No lids"})).unwrap();
    assert_eq!(hidden(&s), sorted(&caps), "both copies of the renamed body, and not the body now called Lid: {after:?}");
}
