//! New Sketch from inside Extrude (#6383): the dialog waits while its sketch is drawn, comes
//! back with the sketch's profile picked when it has only one (none when it has more), and OK
//! makes the sketch and the extrude one undo step;
//! Cancel leaves the design and its undo history as they were. Scripts are not affected.
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::PlaneGeom as _;

use crate::dialogs::Kind;
use crate::scenario::Harness;
use crate::test_support::{click, key};
use crate::viewport::Hit;

fn xy() -> Hit {
    Hit::Plane { name: "XY".into(), point: Vec3::new(5.0, 5.0, 0.0), feature: None }
}

fn sketches(h: &Harness) -> usize {
    h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).count()
}

fn extrudes(h: &Harness) -> usize {
    h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Extrude { .. })).count()
}

fn in_extrude(h: &Harness) -> bool {
    h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Extrude { .. }))
}

/// A box (so the design has something to undo to), the Extrude dialog open with nothing picked.
fn extrude_open() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    assert!(in_extrude(&h));
    h
}

/// New Sketch, XY picked as its plane, two separate squares drawn: the sketch is open.
fn sketch_two_squares(h: &mut Harness) {
    click(h, "dialog:new_sketch");
    assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Sketch)), "Create Sketch asks for the plane");
    crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
    h.frames(3);
    assert!(h.app.session.active_sketch.is_some(), "the sketch opened on XY");
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]})).unwrap();
}

fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    for _ in 0..200 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| (&d.error, &d.inputs)));
}

#[test]
fn new_sketch_with_two_profiles_comes_back_with_none_picked_and_ok_is_one_undo_step() {
    let mut h = extrude_open();
    let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
    sketch_two_squares(&mut h);
    h.app.start("sketch.finish");
    h.frames(3);
    assert!(in_extrude(&h), "Finish Sketch goes back to Extrude");
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "two profiles: the user picks");
    let sketch = h.app.session.doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).unwrap().id;
    for index in [0, 1] {
        crate::viewport::dialog_pick(&mut h.app, &Hit::Profile { sketch, index }, Sel::Profile { sketch, index });
    }
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Profile { sketch, index: 0 }, Sel::Profile { sketch, index: 1 }]);
    ok(&mut h);
    assert_eq!((sketches(&h), extrudes(&h)), (1, 1), "the sketch and the extrude are their own timeline entries");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(h.app.session.undo.last().map(|s| s.label.as_str()), Some("Extrude"));
    h.app.start("edit.undo");
    h.settle();
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc), "Undo takes the sketch and the extrude away together");
    h.app.start("edit.redo");
    h.settle();
    assert_eq!((sketches(&h), extrudes(&h)), (1, 1), "Redo brings both back");
}

#[test]
fn cancel_after_the_sketch_leaves_nothing() {
    let mut h = extrude_open();
    let (doc, undo, redo) = (h.app.session.doc.clone(), h.app.session.undo.len(), h.app.session.redo.len());
    sketch_two_squares(&mut h);
    h.app.start("sketch.finish");
    h.frames(3);
    assert!(in_extrude(&h));
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none() && h.app.inline_sketch.is_none());
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc), "no sketch is left behind");
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), (undo, redo), "and no undo step");
}

#[test]
fn escape_in_the_returned_dialog_leaves_nothing() {
    let mut h = extrude_open();
    let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
    sketch_two_squares(&mut h);
    h.app.start("sketch.finish");
    h.frames(3);
    h.frame_with(key(egui::Key::Escape));
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc));
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn cancel_sketch_goes_back_to_the_dialog_without_it() {
    let mut h = extrude_open();
    let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
    sketch_two_squares(&mut h);
    h.app.start("sketch.cancel");
    h.frames(3);
    assert!(in_extrude(&h), "back in Extrude");
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc), "without the sketch");
    assert_eq!(h.app.session.undo.len(), undo, "and without a step to undo it");
}

#[test]
fn a_plane_clicked_into_empty_profiles_starts_the_sketch_on_it() {
    let mut h = extrude_open();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        d.candidate(&h.app.session, &xy()),
        Some(Sel::Plane { name: "XY".into(), feature: None }),
        "the plane is offered while Profiles is empty"
    );
    crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
    h.frames(2);
    assert!(h.app.session.active_sketch.is_some(), "the sketch opened on the plane at once");
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    // Extrude's own button (ribbon, shortcut, gesture) in the sketch goes back to the dialog.
    h.app.start("solid.extrude");
    h.frames(3);
    assert!(h.app.session.active_sketch.is_none() && in_extrude(&h));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "a sketch with one profile has it picked");
    ok(&mut h);
    assert_eq!((sketches(&h), extrudes(&h)), (1, 1));
}

/// On a face, the face's outline is projected into the sketch: a circle drawn inside it and the
/// ring of the face around it are two profiles, so none is picked.
#[test]
fn on_a_face_a_circle_and_the_ring_around_it_leave_the_pick_to_the_user() {
    let mut h = extrude_open();
    click(&mut h, "dialog:new_sketch");
    let top = Vec3::new(42.5, 2.5, 5.0);
    let face = crate::dialogs::face_sel(&h.app.session, top).unwrap();
    let Sel::Face { body, index, point } = face.clone() else { panic!("{face:?}") };
    crate::viewport::dialog_pick(&mut h.app, &Hit::Face { body, index, point }, face);
    h.frames(3);
    let sketch = h.app.session.active_sketch.expect("the sketch opened on the face");
    let plane = h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane;
    let c = plane.to_local(top);
    h.app.run("sketch.circle.center", json!({"center": [c.x, c.y], "radius": 1})).unwrap();
    h.app.start("sketch.finish");
    h.frames(3);
    let state = h.app.session.world_state().unwrap();
    let profiles = &state.sketch(sketch).unwrap().profiles;
    assert!(profiles.len() >= 2, "the face's outline bounds a profile too: {}", profiles.len());
    assert!(in_extrude(&h));
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "nothing picked for the user");
}

#[test]
fn editing_an_extrude_offers_no_new_sketch() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(crate::command_sketch::profile_input(d).is_none());
    assert!(crate::scenario::handle_at("dialog:new_sketch").is_none());
}

/// Scripts see no change: `solid.extrude` takes the sketch it is given, every command its own
/// undo step, and the sketch stays a feature of its own.
#[test]
fn a_script_extrude_is_unchanged() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let undo = h.app.session.undo.len();
    h.app.run("solid.extrude", json!({"sketch": "S", "profiles": [0], "distance": 5})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!((sketches(&h), extrudes(&h)), (1, 1));
    assert!(h.app.inline_sketch.is_none());
}

/// With Extrude turning the view and turning it back (#9176), the dialog put aside for its
/// sketch is still open: the view must not go back while the sketch is drawn, whether a plane was
/// clicked or New Sketch asked for one first.
#[test]
fn the_extrude_view_waits_while_its_sketch_is_drawn() {
    for button in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.extrude_view_isometric = true;
        h.app.preferences.extrude_view_return = true;
        h.app.start("solid.extrude");
        h.frames(2);
        assert!(h.app.pre_extrude_cam.is_some());
        if button {
            click(&mut h, "dialog:new_sketch");
            h.frames(2);
            assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Sketch)), "Create Sketch asks for the plane");
            assert!(h.app.pre_extrude_cam.is_some(), "Extrude waits while the plane is picked");
        }
        crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
        h.frames(3);
        assert!(h.app.session.active_sketch.is_some());
        assert!(h.app.pre_extrude_cam.is_some(), "Extrude still waits to turn the view back (button: {button})");
    }
}

/// The view Extrude turns back to (#9176) belongs to its design: another design's view is not
/// moved when the tab changes with Extrude open, kept or closed by the switch.
#[test]
fn the_extrude_view_to_return_to_stays_with_its_design() {
    for keep in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.extrude_view_isometric = true;
        h.app.preferences.extrude_view_return = true;
        h.app.preferences.keep_work_on_tab_switch = keep;
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        crate::documents::new_design(&mut h.app);
        h.frames(30);
        let other = h.app.settled_cam();
        crate::documents::switch(&mut h.app, 0);
        h.frames(30);
        h.app.cam_anim = None;
        h.app.cam.yaw = 0.3;
        h.app.cam.pitch = 0.2;
        h.app.start("solid.extrude");
        h.frames(30);
        crate::documents::switch(&mut h.app, 1);
        h.frames(30);
        let shown = h.app.settled_cam();
        assert_eq!((shown.yaw, shown.pitch), (other.yaw, other.pitch), "the other design keeps its view (keep: {keep})");
        crate::documents::switch(&mut h.app, 0);
        h.frames(30);
        if keep {
            h.step(&json!({"widget": "Cancel"})).unwrap();
            h.frames(30);
        }
        let back = h.app.settled_cam();
        assert_eq!((back.yaw, back.pitch), (0.3, 0.2), "its own design goes back to its view (keep: {keep})");
    }
}

/// With "Keep dialogs and tools open when switching designs", the waiting Extrude stays with
/// its design: another design is untouched, and the flow goes on after the switch back.
#[test]
fn the_waiting_extrude_stays_with_its_design_across_a_tab_switch() {
    let mut h = extrude_open();
    h.app.home.open = false;
    h.app.preferences.keep_work_on_tab_switch = true;
    let doc = h.app.session.doc.clone();
    crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
    h.frames(2);
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    crate::documents::new_design(&mut h.app);
    h.frames(3);
    assert!(h.app.dialog.is_none() && h.app.inline_sketch.is_none(), "nothing of it in the new design");
    assert!(h.app.session.doc.features.is_empty());
    crate::documents::switch(&mut h.app, 0);
    h.frames(2);
    h.app.start("sketch.finish");
    h.frames(3);
    assert!(in_extrude(&h), "back in Extrude in its own design");
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(2);
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc), "Cancel still goes back to before New Sketch");
}

#[test]
fn cancel_keeps_what_else_was_changed_from_the_dialog() {
    // A parameter added with the returned dialog open, and one added between two New Sketch
    // rounds, the second of which is cancelled.
    for again in [false, true] {
        let mut h = extrude_open();
        sketch_two_squares(&mut h);
        h.app.start("sketch.finish");
        h.frames(3);
        h.app.run("parameters.add", json!({"name":"w","expression":"5 mm"})).unwrap();
        h.frames(2);
        if again {
            click(&mut h, "dialog:new_sketch");
            crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
            h.frames(3);
            assert!(h.app.session.active_sketch.is_some());
            h.app.start("sketch.cancel");
            h.frames(3);
        }
        assert!(in_extrude(&h));
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.params.len(), 1, "again={again}");
    }
}

#[test]
fn cancel_keeps_a_parameter_added_while_the_sketch_was_open() {
    // While Create Sketch asks for the plane, while drawing, and before Cancel Sketch, which
    // takes it back as a step Undo returns to.
    for when in ["plane pick", "finish", "sketch cancel"] {
        let mut h = extrude_open();
        click(&mut h, "dialog:new_sketch");
        let add = |h: &mut Harness| {
            h.app.run("parameters.add", json!({"name":"w","expression":"5 mm"})).unwrap();
            h.frames(2);
        };
        if when == "plane pick" {
            add(&mut h);
        }
        crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
        h.frames(3);
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        if when != "plane pick" {
            add(&mut h);
        }
        h.app.start(if when == "sketch cancel" { "sketch.cancel" } else { "sketch.finish" });
        h.frames(3);
        assert!(in_extrude(&h), "{when}");
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);
        for _ in 0..2 {
            if h.app.session.doc.params.is_empty() {
                let _ = h.app.run("edit.undo", json!({}));
            }
        }
        assert_eq!(h.app.session.doc.params.len(), 1, "{when}: the parameter is there, at once or by Undo");
    }
}

#[test]
fn cancel_keeps_a_design_setting_changed_while_the_sketch_was_open() {
    for command in ["material.assign", "appearance.assign", "document.units"] {
        let mut h = extrude_open();
        let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
        let params = match command {
            "material.assign" => json!({"bodies": [body], "material": "Steel"}),
            "appearance.assign" => json!({"bodies": [body], "color": "#3366cc"}),
            _ => json!({"units": "in"}),
        };
        click(&mut h, "dialog:new_sketch");
        crate::viewport::dialog_pick(&mut h.app, &xy(), Sel::Plane { name: "XY".into(), feature: None });
        h.frames(3);
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        let before = h.app.session.doc.clone();
        h.app.run(command, params).unwrap();
        h.frames(2);
        h.app.start("sketch.finish");
        h.frames(3);
        let set = h.app.session.doc.clone();
        assert!(set.units != before.units || set.materials != before.materials || set.appearances != before.appearances, "{command}");
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);
        let now = &h.app.session.doc;
        assert!(now.units == set.units && now.materials == set.materials && now.appearances == set.appearances, "{command}: the change stays");
    }
}

#[test]
fn cancel_keeps_a_body_renamed_and_grouped_while_the_sketch_was_open() {
    let mut h = extrude_open();
    sketch_two_squares(&mut h);
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.run("body.rename", json!({"body": body, "name": "Lid"})).unwrap();
    h.app.run("browser.group", json!({"folder": "bodies", "name": "Kept group", "items": ["Lid"]})).unwrap();
    h.app.start("sketch.finish");
    h.frames(3);
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.world_state().unwrap().bodies[0].name, "Lid", "the body keeps its new name");
    let doc = serde_json::to_string(&*h.app.session.doc).unwrap();
    assert!(doc.contains("Kept group"), "the Browser group stays");
}

#[test]
fn cancel_after_a_dimensioned_sketch_in_a_rolled_back_timeline_leaves_nothing() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]})).unwrap();
    h.app.run("timeline.roll_to", json!({"position": 1})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
    sketch_two_squares(&mut h);
    h.app.run("sketch.dimension", json!({"entities": ["l1"], "value": "10"})).unwrap();
    h.app.start("sketch.finish");
    h.frames(3);
    assert!(h.app.session.doc.params.len() > doc.params.len(), "the dimension made a parameter");
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(3);
    assert!(Arc::ptr_eq(&h.app.session.doc, &doc), "the sketch is gone");
    assert_eq!(h.app.session.undo.len(), undo);
}
