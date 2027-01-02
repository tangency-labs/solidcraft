//! Surface Fillet's Turns row (#32435): how the rounds turn where the seam turns at a sharp edge,
//! what it sends, when it shows, and a saved fillet through Edit Feature. What each turn builds is
//! tested with the command.
//!
//! The wall: an L of two faces, (0, 0) to (20, 0) to (20, 20), standing through the top of a box at
//! z = 0 and rounded with radius 2 on its outside. Above the rounds it keeps 320 mm². Mitred, the two
//! rounds add 44 pi - 8; swept, they stop at the corner (40 pi) and the corner between them adds
//! pi² - 2 pi as a face of its own.
use crate::dialogs::{apply_commands, face_sel_on};
use crate::dialogs_surface::Surf;
use crate::scenario::{Harness, rect_of};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::FilletTurn;
use std::f64::consts::PI;

const ROW: &str = "dialog:row:ui.fillet_turn";

fn wall_on_a_box() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("solid.box", json!({"length":30,"width":25,"height":10,"corner":[0,-5,-10],"body_name":"Box"})),
        ("sketch.create", json!({"plane":"XY","name":"Path"})),
        ("sketch.line", json!({"points":[[0,0],[20,0]],"ids":["l0"]})),
        ("sketch.line", json!({"points":[[20,0],[20,20]],"ids":["l1"]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch":"Path","curves":["l0","l1"],"distance":15,"start_offset":-5,"body_name":"L"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.app.session.selection.clear();
    h.frames(4);
    h
}

/// A new Surface Fillet of the wall and the box's top, outside the corner.
fn start(h: &mut Harness) {
    h.app.start("surface.fillet");
    let wall = face_sel_on(&h.app.session, Some("L"), Vec3::new(10.0, 0.0, 5.0)).expect("the wall");
    let top = face_sel_on(&h.app.session, Some("Box"), Vec3::new(25.0, -3.0, 0.0)).expect("the top");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![wall];
    d.inputs[1].items = vec![top];
    h.frames(2);
}

fn choose(h: &mut Harness, option: &str) {
    h.step(&json!({"click":{"handle":"dialog:ui.fillet_turn"}})).unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:ui.fillet_turn:{option}")}})).unwrap();
    h.frames(2);
}

fn fillet(h: &mut Harness) -> &mut Surf {
    match &mut h.app.dialog.as_mut().expect("the window is open").kind {
        crate::dialogs::Kind::Surface(surf) => surf,
        other => panic!("{other:?}"),
    }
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

fn wall_is(h: &Harness, faces: usize, area: f64, when: &str) {
    let world = h.app.session.world_state().unwrap();
    let body = &world.body("L").unwrap().body;
    let got = solidcraft_engine::kernel::measure(body).unwrap().area;
    assert_eq!(body.face_count(), faces, "{when}");
    assert!((got - area).abs() < 1e-5 * area, "{when}: {got}, not {area}");
}

/// A new fillet starts on Auto and is mitred. Opened again it is changed to Swept and back, and OK
/// without a change leaves it as it was saved.
#[test]
fn the_turn_is_chosen_saved_and_opened_again() {
    let mitred = 320.0 + 44.0 * PI - 8.0;
    let swept = 320.0 + 40.0 * PI + PI * PI - 2.0 * PI;
    let mut h = wall_on_a_box();
    start(&mut h);
    assert!(rect_of(ROW).is_some());
    assert!(sent(&h).get("turn").is_none(), "the default is not sent");
    ok(&mut h);
    wall_is(&h, 4, mitred, "auto");

    edit_last(&mut h);
    let before = sent(&h);
    choose(&mut h, "ui.fillet_turn_swept");
    let mut expected = before;
    expected["turn"] = json!("swept");
    assert_eq!(sent(&h), expected, "the row changes the turn only");
    ok(&mut h);
    wall_is(&h, 5, swept, "swept");
    let was = saved(&h);
    assert_eq!(was["turn"], json!("swept"));

    edit_last(&mut h);
    assert!(matches!(fillet(&mut h), Surf::Fillet { turn: FilletTurn::Swept, .. }));
    ok(&mut h);
    assert_eq!(saved(&h), was, "OK without a change keeps the fillet");

    edit_last(&mut h);
    choose(&mut h, "ui.fillet_turn_mitre");
    assert_eq!(sent(&h)["turn"], json!("mitre"));
    ok(&mut h);
    wall_is(&h, 4, mitred, "mitre");
    edit_last(&mut h);
    assert!(matches!(fillet(&mut h), Surf::Fillet { turn: FilletTurn::Mitre, .. }), "it stays as chosen");
}

/// The row is there for a constant round only, and not beside a hold line: those are always mitred.
/// The choice waits for the constant round to come back, and is not sent meanwhile.
#[test]
fn only_a_constant_round_shows_the_turn() {
    let mut h = wall_on_a_box();
    start(&mut h);
    choose(&mut h, "ui.fillet_turn_swept");
    for other in [1, 2] {
        let Surf::Fillet { ftype, .. } = fillet(&mut h) else { panic!("a Surface Fillet") };
        *ftype = other;
        h.frames(2);
        assert!(rect_of(ROW).is_none() && sent(&h).get("turn").is_none(), "type {other}");
    }
    let Surf::Fillet { ftype, .. } = fillet(&mut h) else { panic!("a Surface Fillet") };
    *ftype = 0;
    let path = h.app.session.doc.features.iter().find(|f| f.name == "Path").unwrap().id;
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![crate::selection::curve_pick("l0", path, None)];
    h.frames(2);
    assert!(rect_of(ROW).is_none() && sent(&h).get("turn").is_none(), "with a hold line");
    h.app.dialog.as_mut().unwrap().inputs[2].items.clear();
    h.frames(2);
    assert!(rect_of(ROW).is_some());
    assert_eq!(sent(&h)["turn"], json!("swept"));
}

/// Surface Chamfer, which shares the rows below its sizes, has no turn.
#[test]
fn a_surface_chamfer_has_no_such_row() {
    let mut h = wall_on_a_box();
    h.app.start("surface.chamfer");
    h.frames(2);
    assert!(rect_of("dialog:row:ui.trim").is_some() && rect_of(ROW).is_none());
}
