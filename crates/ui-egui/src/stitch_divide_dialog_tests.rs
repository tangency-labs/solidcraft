//! Stitch's "Divide faces where surfaces end on them" in its window (#24356): what it sends, and a
//! saved Stitch through Edit Feature, turned off too. Which faces divide is tested with the command.
//!
//! A floor of 100 x 60 and a wall of 60 x 30 that stands on it, 20 short of both sides: 7800 mm²,
//! in two pieces, or with the floor in two along the wall's foot one piece of three faces.
use crate::dialogs::{Kind, apply_commands};
use crate::dialogs_surface::Surf;
use crate::scenario::{Harness, rect_of};
use serde_json::{Value, json};
use solidcraft_engine::Sel;

fn floor_and_wall() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Floor"})),
        ("sketch.create", json!({"plane":{"origin":[20,30,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"W"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[60,30]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"W","body_name":"Wall"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.app.session.selection = ["Floor", "Wall"].map(|name| Sel::Body { name: name.into() }).to_vec();
    h.frames(4);
    h
}

fn divides(h: &Harness) -> bool {
    match &h.app.dialog.as_ref().expect("the window is open").kind {
        Kind::Surface(Surf::Stitch { divide_faces, .. }) => *divide_faces,
        other => panic!("{other:?}"),
    }
}

fn click_row(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:checkbox:ui.stitch_divide_faces"}})).unwrap();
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

/// The stitched body's faces and separate pieces.
fn stitched(h: &Harness) -> (usize, usize) {
    let state = h.app.session.world_state().unwrap();
    let body = &state.body("Floor").unwrap().body;
    (body.face_count(), body.shell_count())
}

#[test]
fn faces_are_divided_from_the_window_and_the_choice_is_kept() {
    let mut h = floor_and_wall();
    h.app.start("surface.stitch");
    h.frames(2);
    let under = rect_of("dialog:row:ui.stitch_allow_open").expect("the row above");
    assert!(rect_of("dialog:row:ui.stitch_divide_faces").expect("the new row").top() >= under.bottom(), "last, so no row moves");
    assert!(!divides(&h), "off in a new Stitch");
    let before = sent(&h);
    assert_eq!(before["divide_faces"], json!(false));
    click_row(&mut h);
    let mut expected = before;
    expected["divide_faces"] = json!(true);
    assert_eq!(sent(&h), expected, "the row changes this alone");
    ok(&mut h);
    assert_eq!(stitched(&h), (3, 1));
    let was = saved(&h);
    assert_eq!(was["divide_faces"], json!(true));

    edit_last(&mut h);
    assert!(divides(&h));
    ok(&mut h);
    assert_eq!(saved(&h), was, "OK without a change keeps the Stitch");

    edit_last(&mut h);
    click_row(&mut h);
    ok(&mut h);
    assert_eq!(stitched(&h), (2, 2), "left apart");
    edit_last(&mut h);
    assert!(!divides(&h), "turned off, it stays off");
}
