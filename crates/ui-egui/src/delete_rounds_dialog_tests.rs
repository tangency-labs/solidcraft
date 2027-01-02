//! Delete Face by radius in its window (#38613): the Rounds choice beside Bodies and Faces, what it
//! sends, and a saved feature through Edit Feature, also changed to listed faces and back. Which
//! rounds come off is tested with the command.
//!
//! The block: 100 x 60 x 20, its upright edges rounded 8 and then its top edge 2. Without the top
//! round it holds (6000 - (4 - pi) * 64) * 20 mm³, and without any 120000 mm³.
use crate::dialogs::{Dialog, Kind, apply_commands};
use crate::scenario::Harness;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;

const NO_RIM: f64 = (6000.0 - (4.0 - std::f64::consts::PI) * 64.0) * 20.0;
const SHARP: f64 = 120_000.0;

fn block() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("solid.box", json!({"corner":[0,0,0],"length":100,"width":60,"height":20,"body_name":"P"})),
        ("solid.fillet", json!({"body":"P","edges":[[0,0,10],[100,0,10],[0,60,10],[100,60,10]],"radius":8})),
        ("solid.fillet", json!({"body":"P","edges":[[50,0,20]],"radius":2})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.app.session.selection.clear();
    h.frames(4);
    h
}

fn volume_is(h: &Harness, want: f64, when: &str) {
    let got = solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("P").unwrap().body).unwrap().volume;
    assert!((got - want).abs() < 1e-6 * want, "{when}: {got}, not {want}");
}

/// Picks `mode` in the row at the top.
fn choose(h: &mut Harness, mode: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:ui.delete_mode:{mode}")}})).unwrap();
    h.frames(2);
}

fn offers(mode: &str) -> bool {
    crate::scenario::handle_at(&format!("dialog:ui.delete_mode:{mode}")).is_some()
}

fn dialog(h: &mut Harness) -> &mut Dialog {
    h.app.dialog.as_mut().expect("the window is open")
}

fn set_radius(h: &mut Harness, value: &str) {
    let Kind::DeleteRounds { radius } = &mut dialog(h).kind else { panic!("the window is on Rounds") };
    *radius = value.into();
    h.frames(2);
}

/// What OK on the open window runs: the command's own params, for a new feature or an edited one.
fn sent(h: &Harness) -> Value {
    let (command, sent) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    if command == "timeline.redefine" {
        assert_eq!(sent["command"], "face.delete");
        sent["params"].clone()
    } else {
        assert_eq!(command, "face.delete");
        sent
    }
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

/// A point on the round of 8 at the corner (0, 0).
fn upright() -> Vec3 {
    let at = 8.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    Vec3::new(at, at, 10.0)
}

/// Rounds asks for a body and the largest radius. Up to 3 the eight rounds of the top come off and
/// the four uprights stay. The feature opens on Rounds with its body and radius, OK leaves it as it
/// was, and up to 8 takes all of them.
#[test]
fn rounds_up_to_a_radius_come_off_from_the_window() {
    let mut h = block();
    h.app.start("face.delete");
    h.frames(2);
    assert!(offers("Bodies") && offers("Faces") && offers("ui.delete_rounds"));
    choose(&mut h, "ui.delete_rounds");
    assert!(crate::scenario::rect_of("dialog:row:ui.delete_rounds_radius").is_some());
    assert!(crate::scenario::rect_of("dialog:row:ui.delete_face_heal").is_none(), "the gaps are always closed");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "no body picked yet");
    dialog(&mut h).inputs[0].items = vec![Sel::Body { name: "P".into() }];
    set_radius(&mut h, "");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "no radius");
    set_radius(&mut h, "3 mm");
    assert_eq!(sent(&h), json!({"body":"P","rounds_up_to":"3 mm"}));
    ok(&mut h);
    volume_is(&h, NO_RIM, "up to 3");
    let was = saved(&h);
    assert_eq!((&was["rounds_up_to"], &was["body"]), (&json!("3 mm"), &json!("P")), "{was}");

    edit_last(&mut h);
    assert!(matches!(&dialog(&mut h).kind, Kind::DeleteRounds { radius } if radius == "3 mm"));
    assert_eq!(dialog(&mut h).inputs[0].items, vec![Sel::Body { name: "P".into() }]);
    assert!(!offers("Bodies"), "an edit keeps its command");
    ok(&mut h);
    assert_eq!(saved(&h), was, "OK without a change keeps the feature");

    edit_last(&mut h);
    set_radius(&mut h, "8 mm");
    ok(&mut h);
    volume_is(&h, SHARP, "up to 8");
}

/// Faces and Rounds each keep their picks and values while the other shows, and Rounds starts on
/// the body of the faces picked. Bodies starts again.
#[test]
fn faces_and_rounds_keep_their_own_values() {
    let mut h = block();
    let face = crate::dialogs::face_sel(&h.app.session, upright()).expect("the upright round");
    h.app.session.selection = vec![face.clone()];
    h.app.start("face.delete");
    h.frames(2);
    choose(&mut h, "ui.delete_rounds");
    assert_eq!(dialog(&mut h).inputs[0].items, vec![Sel::Body { name: "P".into() }]);
    set_radius(&mut h, "5 mm");
    choose(&mut h, "Faces");
    assert!(matches!(dialog(&mut h).kind, Kind::DeleteFaces { heal: true }));
    assert_eq!(dialog(&mut h).inputs[0].items, vec![face]);
    choose(&mut h, "ui.delete_rounds");
    assert_eq!(sent(&h), json!({"body":"P","rounds_up_to":"5 mm"}));
    choose(&mut h, "Bodies");
    assert!(matches!(dialog(&mut h).kind, Kind::Remove));
    choose(&mut h, "ui.delete_rounds");
    assert!(dialog(&mut h).inputs[0].items.is_empty(), "its picks start again");
    assert_eq!(h.app.last_command.as_ref().map(|(id, _)| id.as_str()), Some("face.delete"));
}

/// An edited feature changes from a radius to listed faces and back; only the one shown is saved.
/// The box has one upright edge rounded 3 and the opposite one 2, so it holds
/// 120000 - (1 - pi / 4) * r² * 20 mm³ with a round of r left on.
#[test]
fn an_edit_changes_between_a_radius_and_faces() {
    let without = |r: f64| SHARP - (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 20.0;
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("solid.box", json!({"corner":[0,0,0],"length":100,"width":60,"height":20,"body_name":"P"})),
        ("solid.fillet", json!({"body":"P","edges":[[0,0,10]],"radius":3})),
        ("solid.fillet", json!({"body":"P","edges":[[100,60,10]],"radius":2})),
        ("face.delete", json!({"body":"P","rounds_up_to":2.5})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.app.session.selection.clear();
    h.frames(4);
    volume_is(&h, without(3.0), "the round of 2 is off");

    edit_last(&mut h);
    choose(&mut h, "Faces");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "no faces picked yet");
    let at = 3.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(at, at, 10.0)).expect("the round of 3");
    dialog(&mut h).inputs[0].items = vec![face];
    h.frames(2);
    assert!(sent(&h).get("rounds_up_to").is_none());
    ok(&mut h);
    volume_is(&h, without(2.0), "the round of 3 is off instead");
    assert!(saved(&h).get("rounds_up_to").is_none(), "{}", saved(&h));

    edit_last(&mut h);
    choose(&mut h, "ui.delete_rounds");
    assert_eq!(dialog(&mut h).inputs[0].items, vec![Sel::Body { name: "P".into() }], "the body of its faces");
    set_radius(&mut h, "2.5 mm");
    ok(&mut h);
    volume_is(&h, without(3.0), "by radius again");
    let now = saved(&h);
    assert!(now["rounds_up_to"] == "2.5 mm" && now["faces"].as_array().is_none_or(Vec::is_empty), "{now}");
}
