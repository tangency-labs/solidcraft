//! Transform Face with several faces picked (#29371).
use super::*;
use crate::scenario::Harness;

/// A plate with a hole of 20 mm about (30, 20) and its counterbore of 26 mm, and a block beside it.
fn plate() -> Harness {
    let mut h = Harness::new();
    for (command, params) in [
        ("solid.box", json!({"length": 80, "width": 40, "height": 10, "body_name": "Plate"})),
        ("solid.cylinder", json!({"base": [30, 20, 0], "diameter": 20, "height": 10, "operation": "cut", "targets": ["Plate"]})),
        ("solid.cylinder", json!({"base": [30, 20, 6], "diameter": 26, "height": 4, "operation": "cut", "targets": ["Plate"]})),
        ("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new", "body_name": "Block"})),
    ] {
        h.app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    h
}

/// A click on the face of `body` at `at`.
fn pick(h: &mut Harness, body: &str, at: [f64; 3]) {
    let point = Vec3::from(at);
    let world = crate::open_meshing::session_world(&h.app.session);
    let index = world.body(body).unwrap().body.face_at_point(point).unwrap().unwrap();
    let before = crate::dialogs_move::before_model_pick(&h.app);
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, Sel::Face { body: body.into(), index, point });
    crate::dialogs_move::after_model_pick(&mut h.app, Some(point), before);
}

fn hole_at(h: &Harness, x: f64, y: f64) -> bool {
    let world = crate::open_meshing::session_world(&h.app.session);
    let on = |p: [f64; 3]| world.body("Plate").unwrap().body.face_at_point(p.into()).unwrap().is_some();
    on([x - 10.0, y, 3.0]) && on([x - 13.0, y, 8.0]) && on([x, y + 11.5, 6.0])
}

fn shown(h: &mut Harness, label: &str) -> bool {
    h.frames(3);
    crate::scenario::handle_at(&format!("dialog:{label}")).is_some()
}

fn ok(h: &mut Harness) {
    h.frames(3);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
}

fn move_x(h: &mut Harness, by: &str) {
    let Some(Kind::TransformFace { translate, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Transform Face") };
    translate[0] = by.into();
}

const WALLS: [[f64; 3]; 3] = [[20.0, 20.0, 3.0], [17.0, 20.0, 8.0], [30.0, 31.5, 6.0]];

#[test]
fn several_faces_move_as_one_piece_and_come_back_for_editing() {
    let mut h = plate();
    h.app.start("solid.transform_face");
    pick(&mut h, "Plate", WALLS[0]);
    assert!(shown(&mut h, "Angle") && triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().rotate);
    for at in &WALLS[1..] {
        pick(&mut h, "Plate", *at);
    }
    // several faces have no turn, so nothing of one is shown
    assert!(!shown(&mut h, "Angle") && !shown(&mut h, "Axis") && !shown(&mut h, "Pivot"));
    let handles = triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(handles.translate && !handles.rotate && handles.center.dist(WALLS[0].into()) < 1e-9, "{:?}", handles.center);
    move_x(&mut h, "8 mm");
    ok(&mut h);
    assert!(hole_at(&h, 38.0, 20.0));
    let feature = h.app.session.doc.features.last().unwrap().clone();
    let picks = feature.face_names.len();
    assert!(picks >= 3 && feature.face_names.iter().all(|name| !name.is_empty()), "{:?}", feature.face_names);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": feature.id}})).unwrap();
    assert_eq!(super::super::sels(h.app.dialog.as_ref().unwrap(), 0).len(), picks);
    move_x(&mut h, "15 mm");
    ok(&mut h);
    assert!(hole_at(&h, 45.0, 20.0));
    assert_eq!(h.app.session.doc.feature(feature.id).unwrap().face_names, feature.face_names);
}

#[test]
fn a_face_picked_again_goes_and_faces_of_two_bodies_are_refused() {
    let mut h = plate();
    h.app.start("solid.transform_face");
    pick(&mut h, "Plate", [80.0, 20.0, 5.0]);
    pick(&mut h, "Block", [102.0, 2.0, 5.0]);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(several(d));
    let error = params(&h.app.session, d).unwrap_err();
    assert!(error.contains("Block") && error.contains("Plate"), "{error}");
    pick(&mut h, "Block", [102.0, 2.0, 5.0]);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!several(d) && shown(&mut h, "Angle"));
    let p = params(&h.app.session, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(p.get("faces").is_none() && p["body"] == "Plate" && p.get("angle").is_some(), "{p}");
}

#[test]
fn pick_on_face_asks_for_a_face_and_then_for_its_point() {
    let mut h = plate();
    h.app.start("solid.transform_face");
    set_pivot_mode(h.app.dialog.as_mut().unwrap(), 2);
    pick(&mut h, "Plate", [80.0, 20.0, 5.0]);
    assert!(pivot_face(h.app.dialog.as_ref().unwrap()).is_some(), "the next click is the point");
    // another face instead of a point: several faces have no pivot
    h.app.dialog.as_mut().unwrap().active = 0;
    pick(&mut h, "Plate", [40.0, 0.0, 5.0]);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(several(d) && pivot_input(d).is_none());
    assert_eq!(params(&h.app.session, d).unwrap()["faces"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_custom_pivot_goes_once_several_faces_are_picked() {
    let mut h = plate();
    h.app.start("solid.transform_face");
    pick(&mut h, "Plate", [80.0, 20.0, 5.0]);
    set_pivot_mode(h.app.dialog.as_mut().unwrap(), 1);
    let Some(Kind::TransformFace { origin, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Transform Face") };
    origin[0] = "no length".into();
    assert!(triad(&h.app, h.app.dialog.as_ref().unwrap()).is_none());
    pick(&mut h, "Plate", [40.0, 0.0, 5.0]);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(triad(&h.app, d).is_some(), "the arrows are at the first face");
    // with that face taken out, the other one turns about its own point
    pick(&mut h, "Plate", [80.0, 20.0, 5.0]);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!several(d) && matches!(d.kind, Kind::TransformFace { explicit_pivot: false, .. }));
}

/// The step of the counterbore is gone: OK must not save the move for the other two faces alone.
#[test]
fn a_step_with_a_lost_face_opens_without_faces() {
    let mut h = plate();
    h.app.run("solid.transform_face", json!({"faces": WALLS, "translate": [8, 0, 0], "body": "Plate"})).unwrap();
    let feature = h.app.session.doc.features.last().unwrap().id;
    let counterbore = h.app.session.doc.features[2].name.clone();
    h.app.run("timeline.suppress", json!({"features": [counterbore], "suppressed": true})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": feature}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert!(super::super::sels(d, 0).is_empty() && params(&h.app.session, d).is_err());
}
