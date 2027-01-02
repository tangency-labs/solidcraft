//! Offset Surface's Distance per Face in its window (#34044): a card per picked face, what the window
//! sends, and a saved feature through Edit Feature. Where the offsets meet is tested with the command.
//!
//! The walls: 10 high, one along y = 0 and one along x = 20, meeting square at (20, 0). Moved by a and
//! b they meet at (20 + b, -a) and hold 10 * (20 + b) + 10 * (20 + a) mm².
use crate::dialogs::{Dialog, Kind, apply_commands, face_sel};
use crate::dialogs_surface::Surf;
use crate::pick_values::PickValue;
use crate::scenario::{Harness, rect_of};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;

const WALLS: [Vec3; 2] = [Vec3::new(10.0, 0.0, 5.0), Vec3::new(20.0, 10.0, 5.0)];

fn walls() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY","name":"S"})),
        ("sketch.line", json!({"points":[[0,0],[20,0],[20,20]]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch":"S","curves":["l1","l2"],"distance":10,"body_name":"L"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    h
}

/// Opens the window on the faces at `points`, with the Distance at 2 mm.
fn open_at(h: &mut Harness, points: &[Vec3]) {
    h.app.session.selection = points.iter().map(|p| face_sel(&h.app.session, *p).expect("a face")).collect();
    h.app.start("surface.offset");
    h.frames(2);
    set_distance(h, "2 mm");
}

fn dialog(h: &mut Harness) -> &mut Dialog {
    h.app.dialog.as_mut().expect("the window is open")
}

/// The open window's Distance and its faces with a distance of their own.
fn values(h: &mut Harness) -> (&mut String, &mut Vec<PickValue>) {
    match &mut dialog(h).kind {
        Kind::Surface(Surf::Offset { distance, own, .. }) => (distance, own),
        other => panic!("{other:?}"),
    }
}

fn set_distance(h: &mut Harness, value: &str) {
    *values(h).0 = value.into();
    h.frames(2);
}

/// Types `value` in the card of the picked face `n` (from 0), as its box does; "" empties it.
fn type_in_card(h: &mut Harness, n: usize, value: &str) {
    let Some(Sel::Face { body, point, .. }) = dialog(h).inputs[0].items.get(n).cloned() else { panic!("face {n}") };
    let own = values(h).1;
    own.retain(|card| card.point != point);
    own.push(PickValue { body, point, value: value.into() });
    h.frames(2);
}

/// What OK on the open window runs: the command's own params, for a new feature or an edited one.
fn sent(h: &Harness) -> Value {
    let (command, sent) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    if command == "timeline.redefine" { sent["params"].clone() } else { sent }
}

fn ok(h: &mut Harness) {
    h.step(&json!({"widget":"OK"})).unwrap();
    for _ in 0..200 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
}

fn saved(h: &Harness) -> Value {
    serde_json::to_value(&h.app.session.doc.features.last().unwrap().kind).unwrap()
}

fn edit_last(h: &mut Harness) {
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
}

/// The area of the body made last.
fn area_is(h: &Harness, want: f64, when: &str) {
    let state = h.app.session.world_state().unwrap();
    let got = solidcraft_engine::kernel::measure(&state.bodies.last().unwrap().body).unwrap().area;
    assert!((got - want).abs() < 1e-6 * want, "{when}: {got}, not {want}");
}

fn section() -> bool {
    rect_of("dialog:section:ui.distance_per_face").is_some()
}

/// A face follows the Distance until its card has a distance of its own. 2 and 4 make 460 mm²; the
/// Distance made 3 moves the first wall alone, 470; the card emptied, both follow it, 460, and the
/// window has one distance again when it is opened anew.
#[test]
fn a_face_is_given_a_distance_of_its_own() {
    let mut h = walls();
    open_at(&mut h, &WALLS[..1]);
    assert!(!section(), "one face has the Distance");
    h.app.dialog = None;
    open_at(&mut h, &WALLS);
    assert!(section());
    assert_eq!(crate::scenario::count_of("dialog:unplaced_picks"), Some(0.0), "a pick box no control drew");
    let plain = sent(&h);
    assert_eq!(plain["distance"], "2 mm", "one distance while both follow it");
    type_in_card(&mut h, 1, "4 mm");
    let mut expected = plain;
    expected["distance"] = json!(["2 mm", "4 mm"]);
    assert_eq!(sent(&h), expected, "the card changes the distance only");
    ok(&mut h);
    area_is(&h, 460.0, "2 and 4");
    let was = saved(&h);

    edit_last(&mut h);
    assert!(rect_of("dialog:offset_faces:2").is_some(), "the section opens for a saved distance");
    assert_eq!(values(&mut h).0, "2 mm");
    assert_eq!(values(&mut h).1.iter().map(|card| card.value.clone()).collect::<Vec<_>>(), ["4 mm"]);
    ok(&mut h);
    assert_eq!(saved(&h), was, "OK without a change keeps the feature");

    edit_last(&mut h);
    set_distance(&mut h, "3 mm");
    assert_eq!(sent(&h)["distance"], json!(["3 mm", "4 mm"]), "only the face that follows moves");
    ok(&mut h);
    area_is(&h, 470.0, "3 and 4");

    edit_last(&mut h);
    type_in_card(&mut h, 1, "");
    assert_eq!(sent(&h)["distance"], json!(["3 mm", "3 mm"]), "said for each, or the saved 4 would come back");
    ok(&mut h);
    area_is(&h, 460.0, "3 for both");
    // (an edit that gives the list keeps it, each distance its own face's)
    let now = saved(&h);
    assert_eq!(now["face_distances"], json!([now["distance"], now["distance"]]));
    edit_last(&mut h);
    assert!(values(&mut h).1.is_empty(), "emptied, it stays so");
    assert_eq!(sent(&h)["distance"], "3 mm");
}

/// The distances stay with their faces in any order, and the Distance greys, its arrow gone, while
/// no face has it.
#[test]
fn each_distance_stays_with_its_face() {
    let mut h = walls();
    open_at(&mut h, &WALLS);
    type_in_card(&mut h, 0, "4 mm");
    dialog(&mut h).inputs[0].items.reverse();
    h.frames(2);
    assert_eq!(sent(&h)["distance"], json!(["2 mm", "4 mm"]));
    assert!(dialog(&mut h).primary().is_some());
    type_in_card(&mut h, 0, "1 mm");
    assert!(dialog(&mut h).primary().is_none(), "both have their own");
    assert!(rect_of("dialog:row:Distance").is_some(), "greyed, not gone: nothing below it moves");
    dialog(&mut h).inputs[0].items.remove(0);
    h.frames(2);
    assert_eq!(sent(&h)["distance"], json!(["4 mm"]), "the face left keeps its own");
    assert!(section(), "and its card");
}

/// The window shows the distance most faces have, here not the first one's, which is sent alone to
/// keep them all while nothing is changed.
#[test]
fn the_distance_is_the_one_most_faces_have() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner":[0,0,0],"length":40,"width":30,"height":20,"body_name":"Block"})).unwrap();
    let faces = json!([[20, 15, 20], [40, 15, 10], [20, 0, 10]]);
    h.app.run("surface.offset", json!({"body":"Block","faces":faces,"distance":["4 mm","2 mm","2 mm"]})).unwrap();
    h.frames(4);
    let was = saved(&h);
    edit_last(&mut h);
    assert_eq!(values(&mut h).0, "2 mm");
    assert_eq!(values(&mut h).1.iter().map(|card| card.value.clone()).collect::<Vec<_>>(), ["4 mm"]);
    assert_eq!(sent(&h)["distance"], "4 mm");
    set_distance(&mut h, "3 mm");
    assert_eq!(sent(&h)["distance"], json!(["4 mm", "3 mm", "3 mm"]));
    set_distance(&mut h, "2 mm");
    ok(&mut h);
    assert_eq!(saved(&h), was);
}

/// A new window with remembered values has the last Distance and no distances of faces. Every one the
/// window holds, its saved copy too, is a length in the design's unit.
#[test]
fn faces_own_distances_are_not_remembered_and_are_lengths() {
    let mut h = walls();
    h.app.preferences.remember_dialog_values = true;
    open_at(&mut h, &WALLS);
    type_in_card(&mut h, 1, "4 mm");
    let count = |h: &Harness| {
        let mut kind = h.app.dialog.as_ref().unwrap().kind.clone();
        crate::length_input::fields(&h.app.session.doc, &mut kind).len()
    };
    assert_eq!(count(&h), 2);
    ok(&mut h);
    edit_last(&mut h);
    assert_eq!(count(&h), 5, "the Distance and a card, as shown and as saved, and the first face's");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.frames(2);
    h.app.session.selection = WALLS.iter().map(|p| face_sel(&h.app.session, *p).expect("a face")).collect();
    h.app.start("surface.offset");
    h.frames(2);
    let (distance, own) = values(&mut h);
    assert!(distance == "2 mm" && own.is_empty());
}
