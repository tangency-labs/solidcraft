//! Smart Extrude in the real window (#1257): the direction follows the side a profile is picked
//! from, a drag into a body cuts and stays a Cut past the far side, and explicit choices win.
use crate::dialogs::{Dialog, Kind};
use crate::scenario::Harness;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

const JOIN: usize = 1;
const CUT: usize = 2;

/// The extrude window's direction, operation and whether the operation is still automatic.
fn state(h: &Harness) -> (usize, usize, bool) {
    let Some(Dialog { kind: Kind::Extrude { direction, operation, auto_op, .. }, .. }) = &h.app.dialog else {
        panic!("extrude dialog: {:?}", h.app.dialog)
    };
    (*direction, *operation, *auto_op)
}

fn bounds_z(h: &Harness) -> (f64, f64) {
    let st = h.app.session.world_state().unwrap();
    let b = st.bodies.last().expect("a body").mesh().bounds();
    (b.min.z, b.max.z)
}

fn volume(h: &Harness) -> f64 {
    let st = h.app.session.world_state().unwrap();
    st.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum()
}

/// A sketch on XY extruded from the top view goes up, and from the bottom view goes down.
#[test]
fn a_profile_picked_from_below_extrudes_down() {
    for (view, dir, z) in [("top", 0, (0.0, 10.0)), ("bottom", 1, (-10.0, 0.0))] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":view}})).unwrap();
        h.settle();
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        // Pick the profile in the viewport, as a hand does.
        h.step(&json!({"click":{"world":[10,10,0]}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "{view}: the profile is picked");
        assert_eq!(state(&h).0, dir, "{view}: direction");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{view}: OK");
        let (lo, hi) = bounds_z(&h);
        assert!((lo - z.0).abs() < 1e-6 && (hi - z.1).abs() < 1e-6, "{view}: the body spans z {lo}..{hi}");
    }
}

/// A 20 x 20 x 10 box and an extrude from its top: the top face itself, or a
/// 10 x 10 square sketched on it.
fn box_with_top_extrude(face: bool) -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    if !face {
        h.app.run("sketch.create", json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[15,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
    }
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    if face {
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.step(&json!({"click":{"world":[10,10,10]}})).unwrap();
    } else {
        // The new sketch's profile is taken at once.
        h.step(&json!({"start":"solid.extrude"})).unwrap();
    }
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "the top is picked");
    h
}

fn drag_to(h: &mut Harness, z: f64) {
    h.step(&json!({"drag":[{"handle":"arrow"},{"world":[10,10,z]}]})).unwrap();
    h.frames(2);
}

/// Pushed into the box the top cuts; dragged on far past the bottom it stays a Cut (a cut
/// through), for a face and a profile on it alike.
#[test]
fn a_drag_past_the_far_side_stays_a_cut() {
    for face in [true, false] {
        let mut h = box_with_top_extrude(face);
        assert_eq!(state(&h), (0, JOIN, true), "face {face}: outward from the top: Join");
        drag_to(&mut h, 5.0);
        assert_eq!(state(&h), (0, CUT, true), "face {face}: into the box: Cut");
        drag_to(&mut h, -40.0);
        assert_eq!(state(&h), (0, CUT, true), "face {face}: far past the bottom: still Cut");
        if face {
            continue;
        }
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert!((volume(&h) - (4000.0 - 1000.0)).abs() < 1e-6, "a square hole right through: {}", volume(&h));
    }
}

/// The reverse of a drag: out the other side of zero the choice is made afresh.
#[test]
fn reversing_past_the_start_joins_again() {
    let mut h = box_with_top_extrude(true);
    drag_to(&mut h, 4.0);
    assert_eq!(state(&h).1, CUT);
    drag_to(&mut h, 16.0);
    assert_eq!(state(&h), (0, JOIN, true), "pulled out: Join");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!((volume(&h) - 20.0 * 20.0 * 16.0).abs() < 1e-6, "{}", volume(&h));
}

/// Reverse is the user's direction, not their operation (#27060): into the box the operation
/// still follows the geometry, and it stays automatic through a drag.
#[test]
fn an_explicit_reverse_keeps_the_operation_automatic() {
    let mut h = box_with_top_extrude(true);
    h.step(&json!({"widget":"Reverse direction"})).unwrap();
    h.frames(2);
    assert_eq!(state(&h), (1, CUT, true), "reversed into the box: Cut");
    drag_to(&mut h, 2.0);
    assert_eq!(state(&h), (1, CUT, true), "the direction stays as set; the operation stays automatic");
}

/// Choose Operation › Cut in the open window, as a person does.
fn choose_cut(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:Operation"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Operation:Cut"}})).unwrap();
    h.frames(3);
}

/// #18243: choosing Cut by hand on a profile that sits on a body points the extrude into the body;
/// a direction set by hand stays, and Extrude opens with its usual operation (no remembered one).
#[test]
fn choosing_cut_points_the_extrude_into_the_body() {
    let mut h = box_with_top_extrude(false);
    assert_eq!(state(&h), (0, JOIN, true), "it opens pointing away, with its usual operation");
    choose_cut(&mut h);
    assert_eq!(state(&h), (1, CUT, false), "Cut turns the direction into the box");
    h.step(&json!({"key":"Enter"})).unwrap();
    let (lo, hi) = bounds_z(&h);
    assert!((lo - 0.0).abs() < 1e-6 && (hi - 10.0).abs() < 1e-6, "the cut stays inside the box: z {lo}..{hi}");

    // A direction chosen first is kept.
    let mut h = box_with_top_extrude(false);
    h.step(&json!({"widget":"Reverse direction"})).unwrap();
    h.step(&json!({"widget":"Reverse direction"})).unwrap();
    h.frames(2);
    assert_eq!(state(&h).0, 0);
    choose_cut(&mut h);
    assert_eq!(state(&h), (0, CUT, false), "a direction set by hand stays");

    // The next Extrude does not remember Cut.
    let mut h = box_with_top_extrude(false);
    choose_cut(&mut h);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.frames(2);
    assert_ne!(state(&h).1, CUT, "Extrude keeps its normal default operation");
}

/// A Cut latched for a drag into the box gives way once the extrude starts from the bottom
/// face: from there the same distance goes out of the box, so it joins (#467).
#[test]
fn a_new_start_object_decides_the_operation_again() {
    let mut h = box_with_top_extrude(false);
    drag_to(&mut h, 5.0);
    assert_eq!(state(&h), (0, CUT, true), "into the box: Cut");
    // Start: From Object, the box's bottom face (as the Start choice and a pick there make it).
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.bodies.first().expect("the box");
    let bottom =
        (0..64).find(|i| b.body.planar_face(*i).is_some_and(|p| p.normal().z < -0.99 && p.origin.z.abs() < 1e-9)).expect("the box's bottom face");
    let face = solidcraft_engine::Sel::Face { body: b.name.clone(), index: bottom, point: cad_values::Vec3::new(10.0, 10.0, 0.0) };
    if let Some(d) = &mut h.app.dialog {
        let mut from = crate::selection::SelInput::new("From Object", crate::selection::FACES | crate::selection::VERTICES, false);
        from.items.push(face);
        d.inputs.push(from);
    }
    h.frames(2);
    let from = h.app.dialog.as_ref().unwrap().inputs.iter().find(|i| i.label == "From Object").unwrap();
    assert_eq!(from.items.len(), 1, "the bottom face is the start");
    assert_eq!(state(&h), (0, JOIN, true), "from the bottom face, 5 mm down: Join");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!((volume(&h) - (4000.0 + 500.0)).abs() < 1e-6, "a 10 x 10 x 5 block under the box: {}", volume(&h));
}

/// (#36952 review) The operation is chosen again when the Profile Offset moves the profile over another
/// body. A pad with a thin tail has its middle over the tail, beside the block: Join. Moved in by
/// 0.6 mm the tail is gone and the middle is over the block, so the same 3 mm go into it: Cut. Join
/// was latched for the drawn profile and stayed.
#[test]
fn a_changed_profile_offset_decides_the_operation_again() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":8,"width":10,"height":5,"corner":[0,0,-5]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let pad = json!([[0, 0], [10, 0], [10, 4.5], [40, 4.5], [40, 5.5], [10, 5.5], [10, 10], [0, 10]]);
    h.app.run("sketch.line", json!({"points":pad,"closed":true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "the pad is picked");
    let set = |h: &mut Harness, by: &str, off: &str| {
        let Some(Dialog { kind: Kind::Extrude { distance, direction, profile_offset, .. }, .. }) = &mut h.app.dialog else { panic!("no dialog") };
        (*distance, *direction, *profile_offset) = (by.into(), 0, off.into());
        h.frames(2);
        state(h)
    };
    assert_eq!(set(&mut h, "-3", ""), (0, JOIN, true), "the drawn pad's middle is beside the block");
    assert_eq!(set(&mut h, "-3", "-0.6 mm"), (0, CUT, true), "the moved one's is over it");
    assert_eq!(set(&mut h, "-3", ""), (0, JOIN, true), "as drawn again");
    // A bare number is in the design's unit, as OK sends it: -0.025 in is -0.635 mm, and the tail
    // is gone. Asked with -0.025 mm the answer was Join (#36952 review).
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    assert_eq!(set(&mut h, "-3 mm", "-0.025"), (0, CUT, true), "in inches");
}

/// Press Pull on a hole's wall shows an arrow along the wall's normal: dragged 2 mm towards the
/// axis, the 5 mm hole closes to 3 mm (#2873).
#[test]
fn press_pull_drags_a_hole_wall() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":5,"height":20,"base":[20,15,0],"operation":"cut"})).unwrap();
    let st = h.app.session.model.state();
    let wall = st.body("Body1").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_none()).unwrap().index;
    drop(st);
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    let p = cad_values::Vec3::new(25.0, 15.0, 10.0);
    h.app.session.selection = vec![solidcraft_engine::Sel::Face { body: "Body1".into(), index: wall, point: p }];
    h.step(&json!({"start":"solid.press_pull"})).unwrap();
    h.frames(2);
    h.step(&json!({"drag":[{"handle":"arrow"},{"world":[23,15,10]}]})).unwrap();
    h.frames(2);
    let Some(Dialog { kind: Kind::OffsetFaces { distance }, .. }) = &h.app.dialog else { panic!("offset dialog: {:?}", h.app.dialog) };
    let d = h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((d - 2.0).abs() < 0.05, "{distance}");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
    let v = volume(&h);
    assert!((v - (24000.0 - std::f64::consts::PI * 9.0 * 20.0)).abs() / v < 5e-4, "{v}");
}

/// A 20 x 20 x 10 box with direct interaction on, `sketched` with a 10 x 10 square on its top.
fn box_to_pull(sketched: bool) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.direct_interaction = true;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    if sketched {
        h.app.run("sketch.create", json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[15,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
    }
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    h
}

/// Pressing on a top face and pulling it moves it, as Press Pull does, by the distance dragged, up
/// or down into the body, without any tool being started; letting go leaves the window open until OK.
#[test]
fn pulling_a_face_moves_it() {
    for to in [20.0, 5.0] {
        let mut h = box_to_pull(false);
        h.step(&json!({"drag":[{"world":[10,10,10]},{"world":[10,10,to]}]})).unwrap();
        h.frames(4);
        assert!(h.app.dialog.is_some(), "the window stays open after the release");
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::OffsetFaces { .. }), "the face moves");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "OK applied the move");
        let (lo, hi) = bounds_z(&h);
        assert!(lo.abs() < 1e-6 && (hi - to).abs() < 0.5, "the top follows the pull to {to}: z {lo}..{hi}");
        assert!((volume(&h) - 400.0 * hi).abs() < 1e-6, "still a whole box: {}", volume(&h));
    }
}

/// A pull that goes on over a floating panel (the Bill of Materials) keeps following the pointer
/// and ends where the same pull ends with no panel (#25872).
#[test]
fn a_pull_keeps_following_the_pointer_over_a_floating_panel() {
    let setup = |panel: bool| {
        let mut h = Harness::new();
        h.app.preferences.direct_interaction = true;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
        h.settle();
        if panel {
            h.call("ui.start", json!({"command":"assembly.bom"}));
            h.frames(3);
        }
        let [x, y] = h.at(&json!({"world":[10,10,10]})).expect("on screen");
        (h, egui::pos2(x as f32, y as f32))
    };
    let (h, a) = setup(true);
    let panel = crate::shell::covered_rects(&h.app)
        .into_iter()
        .filter(|r| r.min.x > a.x && r.min.y < a.y - 120.0)
        .min_by(|p, q| p.min.x.total_cmp(&q.min.x))
        .expect("the Bill of Materials floats up and right of the face");
    // Test change: aimed 200 px above the face, kept 20 to 60 px into the panel, not always 60 px
    // into it. The panels below the view navigator put the panel's top at y 289 instead of 165, so
    // the old aim gave only a 90 px pull that ended at 12 mm with and without the panel. A panel
    // as high as before keeps the old aim.
    let b = egui::pos2(panel.center().x, (a.y - 200.0).clamp(panel.min.y + 20.0, panel.min.y + 60.0));
    let mut tops = Vec::new();
    for open in [true, false] {
        let (mut h, a) = setup(open);
        assert_eq!(crate::shell::covered(&h.app, b), open, "panel open {open}");
        h.step(&json!({"drag":[[a.x,a.y],[a.x,a.y-20.0],[b.x,b.y]],"steps":12})).unwrap();
        h.frames(4);
        assert!(h.app.dialog.is_some(), "panel open {open}: the pull opened the window");
        h.step(&json!({"key":"Enter"})).unwrap();
        tops.push(bounds_z(&h).1);
    }
    assert!(tops[1] > 12.0, "the pull went up: {tops:?}");
    assert!((tops[0] - tops[1]).abs() < 0.05, "over the panel and without it: {tops:?}");
}

/// The last move and the release in one frame (a quick flick, or input queued while the app is
/// busy) end the pull where the button went up, as when the release comes alone (#26394).
#[test]
fn a_move_that_arrives_with_the_release_still_moves_the_pull() {
    let pull = |one_frame: bool| {
        let mut h = Harness::new();
        h.app.preferences.direct_interaction = true;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
        h.settle();
        let [a, b, c] = [10, 12, 17].map(|z| h.at(&json!({"world":[10,10,z]})).expect("on screen")).map(|[x, y]| egui::pos2(x as f32, y as f32));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        if one_frame {
            h.frame_with(vec![egui::Event::PointerMoved(c), button(c, false)]);
        } else {
            h.frame_with(vec![egui::Event::PointerMoved(c)]);
            h.frame_with(vec![button(c, false)]);
        }
        h.frames(3);
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::OffsetFaces { distance }) => distance.clone(),
            other => panic!("one frame {one_frame}: no Press Pull window ({})", other.is_some()),
        }
    };
    assert_eq!(pull(false), "7.00 mm", "the release alone");
    assert_eq!(pull(true), "7.00 mm", "the move with the release");
}

/// Direct interaction is a setting, off until someone turns it on: a pull then does nothing.
#[test]
fn direct_interaction_is_off_until_the_setting_is_on() {
    let mut h = Harness::new();
    assert!(!h.app.preferences.direct_interaction);
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    let before = volume(&h);
    h.step(&json!({"drag":[{"world":[10,10,10]},{"world":[10,10,20]}]})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "no extrude window");
    assert!((volume(&h) - before).abs() < 1e-6);
}

/// A press on a face that moves sideways is still a box selection: nothing is extruded.
#[test]
fn dragging_sideways_over_a_face_does_not_extrude() {
    let mut h = Harness::new();
    h.app.preferences.direct_interaction = true;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    let before = volume(&h);
    h.step(&json!({"drag":[{"world":[10,10,10]},{"world":[18,10,10]}]})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    assert!((volume(&h) - before).abs() < 1e-6);
}

/// A sideways drag from a face draws a box; a release frame that brings an upward move with it
/// ends that box and does not start a pull (#26394).
#[test]
fn a_sideways_box_drag_released_with_an_upward_move_does_not_extrude() {
    let mut h = Harness::new();
    h.app.preferences.direct_interaction = true;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    let [x, y] = h.at(&json!({"world":[10,10,10]})).expect("on screen");
    let a = egui::pos2(x as f32, y as f32);
    let (b, c) = (a + egui::vec2(30.0, 0.0), a + egui::vec2(30.0, -200.0));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame_with(vec![egui::Event::PointerMoved(a)]);
    h.frame_with(vec![button(a, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(b)]);
    h.frame_with(vec![egui::Event::PointerMoved(b)]);
    assert!(h.app.viewport.boxsel.is_some() && h.app.dialog.is_none(), "sideways: a box");
    h.frame_with(vec![egui::Event::PointerMoved(c), button(c, false)]);
    h.frames(3);
    assert!(h.app.dialog.is_none(), "no extrude window");
}

/// Extrude on a face pulled down into the body cuts, and the window waits for OK as well.
#[test]
fn pulling_a_face_down_into_the_body_cuts() {
    let mut h = box_to_pull(false);
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.step(&json!({"click":{"world":[10,10,10]}})).unwrap();
    h.frames(2);
    drag_to(&mut h, 5.0);
    assert_eq!(state(&h).1, CUT, "pushed into the box: Cut");
}

/// Pressing on a sketch profile and pulling it, with no tool started, extrudes it: up out of the
/// body joins, down into it cuts.
#[test]
fn pulling_a_profile_extrudes_it() {
    for (to, operation) in [(20.0, JOIN), (5.0, CUT)] {
        let mut h = box_to_pull(true);
        h.step(&json!({"drag":[{"world":[10,10,10]},{"world":[10,10,to]}]})).unwrap();
        h.frames(4);
        assert_eq!(state(&h).1, operation, "pulled to {to}");
    }
}

/// The automatic operation probes the bodies' triangles: an open window asks for it once per
/// change of its inputs or the design, not every frame.
#[test]
fn an_open_extrude_asks_for_its_operation_only_when_something_changes() {
    let mut h = box_with_top_extrude(false);
    let asked = crate::dialogs::auto_operation_asked();
    h.frames(20);
    assert_eq!(crate::dialogs::auto_operation_asked(), asked, "nothing changed: not asked again");
    drag_to(&mut h, 5.0);
    assert_eq!(state(&h), (0, CUT, true), "into the box: Cut");
    let after_drag = crate::dialogs::auto_operation_asked();
    assert!(after_drag > asked, "a new distance is asked about");
    h.frames(20);
    assert_eq!(crate::dialogs::auto_operation_asked(), after_drag, "held still: not asked again");
    // A change to the design (another body, out of the extrude's way) is asked about again.
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[50,0,0]})).unwrap();
    h.frames(2);
    assert!(crate::dialogs::auto_operation_asked() > after_drag, "a changed design is asked about");
    assert_eq!(state(&h), (0, CUT, true), "still into the box: Cut");
}

/// #9083: the Extrude window's Options show "Reverse Direction" and "Thin Extrude" whole at
/// 1280 x 720: one line each, no ellipsis, inside the window's clip.
#[test]
fn the_extrude_options_show_their_labels_whole() {
    let mut h = box_with_top_extrude(false);
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.frames(3);
    for label in ["Thin extrude", "Reverse direction"] {
        let mut painted = Vec::new();
        for shape in &h.shapes {
            let clip = shape.clip_rect;
            crate::test_support::each_shape(&shape.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape
                    && text.galley.job.text == label
                {
                    painted.push((
                        text.galley.rows.iter().map(|row| row.text()).collect::<Vec<_>>(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                        clip,
                    ));
                }
            });
        }
        assert!(!painted.is_empty(), "{label} is painted");
        for (rows, rect, clip) in painted {
            assert_eq!(rows, [label], "{label}: one line, no ellipsis");
            assert!(rect.right() <= clip.right() + 0.5, "{label}: {rect:?} is not clipped by {clip:?}");
        }
    }
}

// #27060: an extrude whose result overlaps a body defaults to Cut however it got there, until
// the Operation is chosen by hand.

/// Wait for the window's operation check, then give the window's state.
fn settled(h: &mut Harness) -> (usize, usize, bool) {
    for _ in 0..500 {
        h.frames(1);
        if !h.app.dialog.as_ref().is_some_and(|d| d.op_auto.pending) {
            break;
        }
    }
    h.frames(2);
    state(h)
}

/// Choose `item` in the combo `label`, as a hand does.
fn choose(h: &mut Harness, label: &str, item: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:{label}")}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("dialog:{label}:{item}")}})).unwrap();
    h.frames(3);
}

/// A 20 x 20 x 10 box (z 0..10) with a 10 x 10 profile sketched on its side wall (x = 0), the
/// Extrude window open on it; it points away from the box.
fn box_with_wall_extrude() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": {"face": [0, 10, 5]}})).unwrap()["sketch"].as_u64().unwrap();
    let plane = h.app.session.model.state().sketch(sketch).unwrap().plane;
    let at = |y: f64, z: f64| {
        let p = plane.to_local(Vec3::new(0.0, y, z));
        json!([p.x, p.y])
    };
    h.app.run("sketch.rectangle.two_point", json!({"p0": at(5.0, 2.0), "p1": at(15.0, 8.0)})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.frames(2);
    (h, sketch)
}

/// Flip Direction (Reverse Direction) on a profile on the top face turns the extrude into the box.
#[test]
fn flipping_a_top_extrude_into_the_box_cuts() {
    let mut h = box_with_top_extrude(false);
    assert_eq!(settled(&mut h), (0, JOIN, true), "it opens pointing away from the box");
    h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    assert_eq!(settled(&mut h).1, CUT, "flipped into the box");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!((volume(&h) - (4000.0 - 1000.0)).abs() < 1e-6, "a square hole right through: {}", volume(&h));
}

/// Double-clicking the arrow in the view flips the direction as Reverse Direction does, and the
/// operation follows the result just the same.
#[test]
fn flipping_a_top_extrude_with_the_arrow_into_the_box_cuts() {
    let mut h = box_with_top_extrude(false);
    assert_eq!(settled(&mut h), (0, JOIN, true), "it opens pointing away from the box");
    h.step(&json!({"click":{"handle":"arrow"},"double":true})).unwrap();
    assert_eq!(settled(&mut h), (1, CUT, true), "flipped into the box by the arrow");
}

/// The same on a profile on a wall: out of the wall it joins, flipped into the box it cuts,
/// whichever way the view made it open.
#[test]
fn flipping_a_wall_extrude_into_the_box_cuts() {
    let (mut h, sketch) = box_with_wall_extrude();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    let (_, opened, _) = settled(&mut h);
    if opened == CUT {
        // It opened pointing into the wall: flip it out first.
        h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    }
    assert_eq!(settled(&mut h).1, JOIN, "pointing out of the wall: Join");
    h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    assert_eq!(settled(&mut h).1, CUT, "flipped into the wall");
    h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    assert_eq!(settled(&mut h).1, JOIN, "flipped back out");
}

/// Extent All into the box (flipped) cuts through it.
#[test]
fn extent_all_into_the_box_cuts() {
    let mut h = box_with_top_extrude(false);
    h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    choose(&mut h, "Extent Type", "All");
    assert_eq!(settled(&mut h).1, CUT, "all the way through the box");
    // Away from the box, All has nothing to cut: it stays a Join.
    h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    assert_eq!(settled(&mut h).1, JOIN, "all the way away from the box");
}

/// Extent All from a profile inside the box (on a plane through it) cuts, whichever way.
#[test]
fn extent_all_from_a_profile_inside_the_box_cuts() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"origin":[0,0,5],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[15,15]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.frames(2);
    choose(&mut h, "Extent Type", "All");
    assert_eq!(settled(&mut h).1, CUT, "up through the box");
}

/// Symmetric on a profile on the top face goes into the box too: Cut.
#[test]
fn symmetric_into_the_box_cuts() {
    let mut h = box_with_top_extrude(false);
    choose(&mut h, "Direction", "Symmetric");
    assert_eq!(settled(&mut h).1, CUT, "half of it goes into the box");
}

/// Two Sides, the second side into the box, cuts.
#[test]
fn two_sides_into_the_box_cut() {
    let mut h = box_with_top_extrude(false);
    choose(&mut h, "Direction", "Two Sides");
    assert_eq!(settled(&mut h).1, CUT, "the second side goes into the box");
}

/// Set the typed fields of an open Two Sides extrude: Distance, Distance 2 and the offset of To
/// Object 2.
fn type_sides(h: &mut Harness, sides: [&str; 3]) {
    let Some(Dialog { kind: Kind::Extrude { distance, distance2, to_offset2, .. }, .. }) = &mut h.app.dialog else { panic!("extrude dialog") };
    for (field, text) in [distance, distance2, to_offset2].into_iter().zip(sides) {
        *field = text.into();
    }
    h.frames(2);
}

/// Two Sides: a sign that turns a side over, or an offset that carries To Object 2's end over the
/// sketch, decides the operation again. The Cut chosen for the second side into the box does not
/// stay on an extrude that is wholly above it: that one touches nothing, so it is a New Body.
#[test]
fn two_sides_turned_away_from_the_box_stop_cutting() {
    const NEW: usize = 0;
    let mut h = box_with_top_extrude(false);
    choose(&mut h, "Direction", "Two Sides");
    let mut wrong = Vec::new();
    for (distance, distance2, expected) in
        [("10 mm", "5 mm", CUT), ("10 mm", "-15 mm", NEW), ("-5 mm", "-15 mm", CUT), ("10 mm", "-15 mm", NEW), ("10 mm", "5 mm", CUT)]
    {
        type_sides(&mut h, [distance, distance2, ""]);
        let op = settled(&mut h).1;
        if op != expected {
            wrong.push(format!("{distance} and {distance2}: {op}, expected {expected}"));
        }
    }

    let d = h.app.dialog.as_mut().unwrap();
    crate::dialogs::set_object(&mut d.inputs, &mut d.active, crate::dialogs::TO_OBJECT2, true);
    let underside = Sel::Plane { name: "XY".into(), feature: None };
    d.inputs.iter_mut().find(|i| i.label == crate::dialogs::TO_OBJECT2).unwrap().items = vec![underside];
    // The box's underside is 10 mm below the sketch: an offset of -2 mm ends 8 mm below it and one
    // of -25 mm 15 mm above it.
    for (offset, expected) in [("", CUT), ("-2 mm", CUT), ("-25 mm", NEW), ("-2 mm", CUT)] {
        type_sides(&mut h, ["10 mm", "5 mm", offset]);
        let op = settled(&mut h).1;
        if op != expected {
            wrong.push(format!("To Object 2 with offset {offset:?}: {op}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An Operation chosen by hand stays through every later change.
#[test]
fn a_hand_chosen_operation_survives_flip_all_and_symmetric() {
    for (op, label) in [("Join", JOIN), ("New Body", 0)] {
        let mut h = box_with_top_extrude(false);
        choose(&mut h, "Operation", op);
        assert_eq!(settled(&mut h).1, label, "{op} chosen");
        h.step(&json!({"widget":"Reverse Direction"})).unwrap();
        assert_eq!(settled(&mut h).1, label, "{op} after Flip");
        choose(&mut h, "Extent Type", "All");
        assert_eq!(settled(&mut h).1, label, "{op} after Extent All");
        choose(&mut h, "Direction", "Symmetric");
        assert_eq!(settled(&mut h).1, label, "{op} after Symmetric");
        drag_to(&mut h, 5.0);
        assert_eq!(settled(&mut h).1, label, "{op} after a drag");
    }
}

/// Cut chosen by hand stays Cut when the extrude then points away from the box.
#[test]
fn a_hand_chosen_cut_survives_a_flip_away() {
    let mut h = box_with_top_extrude(false);
    choose_cut(&mut h);
    h.step(&json!({"widget":"Reverse Direction"})).unwrap();
    assert_eq!(settled(&mut h).1, CUT);
}
