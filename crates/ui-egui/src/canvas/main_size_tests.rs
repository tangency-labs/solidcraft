//! The size arrow of Shell, Dome and Bounding Solid (#41260): where it stands, which way it
//! points, and what a pull of it makes, for a new feature and in Edit Feature.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::geom::prelude::*;

use super::anchor;
use crate::dialogs::Kind;
use crate::scenario::Harness;

/// A design with the bodies `parts` make, seen from above and the front right, near enough for
/// the arrows to snap to whole millimetres.
fn part(parts: &[(&str, Value)]) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    for (command, params) in parts {
        h.app.run(command, params.clone()).unwrap();
    }
    look(&mut h);
    h
}

/// The 40 × 30 × 20 mm box every example starts from.
fn block() -> Harness {
    part(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))])
}

fn look(h: &mut Harness) {
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
}

/// The face of `body` at `at`, picked there.
fn face(h: &Harness, body: &str, at: [f64; 3]) -> Sel {
    let point = Vec3::from(at);
    let st = crate::open_meshing::session_world(&h.app.session);
    let (_, index) = st.body(body).unwrap().body.nearest_face(point).unwrap();
    Sel::Face { body: body.into(), index, point }
}

/// `command`'s window opened with `picks` selected.
fn open(h: &mut Harness, command: &str, picks: Vec<Sel>) {
    h.app.session.selection = picks;
    h.app.start(command);
    h.settle();
}

fn edit(h: &mut Harness, feature: &str) {
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": feature}})).unwrap();
    h.settle();
}

fn ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

/// The window's main value as its field shows it.
fn text(h: &mut Harness) -> String {
    let (_, _, text) = h.app.dialog.as_mut().and_then(|d| d.primary()).expect("a window with a size");
    text.clone()
}

fn write(h: &mut Harness, to: &str) {
    let (_, _, text) = h.app.dialog.as_mut().and_then(|d| d.primary()).expect("a window with a size");
    *text = to.into();
    h.settle();
}

fn choose(h: &mut Harness, direction: &str) {
    h.app.dialog.as_mut().unwrap().extra.insert("direction".into(), json!(direction));
    h.settle();
}

/// Where the arrow's base stands and the way it points; `None` for the way without an arrow.
fn stand(h: &Harness) -> (Vec3, Option<Vec3>) {
    anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("a place in the model")
}

fn has_arrow(h: &mut Harness) -> bool {
    h.at(&json!({"handle": "arrow"})).is_ok()
}

/// The arrow's tip, and the screen point `by` (mm in the model) from it.
fn pull_points(h: &mut Harness, by: [f64; 3]) -> ([f64; 2], [f64; 2]) {
    let tip = h.at(&json!({"handle": "arrow"})).expect("the arrow");
    let window = h.app.viewport.dialog_rect.expect("the command's window");
    assert!(!window.contains(egui::pos2(tip[0] as f32, tip[1] as f32)), "the arrow is under the window: {tip:?} {window:?}");
    let (base, _) = stand(h);
    let from = h.at(&json!({"world": [base.x, base.y, base.z]})).unwrap();
    let to = h.at(&json!({"world": [base.x + by[0], base.y + by[1], base.z + by[2]]})).unwrap();
    (tip, [tip[0] + to[0] - from[0], tip[1] + to[1] - from[1]])
}

/// Pull the arrow `by` (mm in the model).
fn pull(h: &mut Harness, by: [f64; 3]) {
    let (from, to) = pull_points(h, by);
    h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
    h.settle();
}

/// Pull the arrow `by` with Alt held: without steps.
fn pull_freely(h: &mut Harness, by: [f64; 3]) {
    let (from, to) = pull_points(h, by);
    h.step(&json!({"drag": [from, to], "steps": 12, "alt": true})).unwrap();
    h.settle();
}

fn pointer(h: &mut Harness, at: [f64; 2], press: Option<bool>) {
    let pos = egui::pos2(at[0] as f32, at[1] as f32);
    let mut events = vec![egui::Event::PointerMoved(pos)];
    if let Some(pressed) = press {
        events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.frame_with(events);
    h.frame();
}

fn escape(h: &mut Harness) {
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![key(true)]);
    h.frame_with(vec![key(false)]);
}

/// All bodies' volume, and the size of the last body's bounds.
fn measured(h: &mut Harness) -> (f64, Vec3) {
    let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.bodies.last().expect("a body").mesh().bounds();
    (volume, b.max - b.min)
}

fn near(a: Vec3, b: [f64; 3], tol: f64) -> bool {
    a.dist(Vec3::from(b)) < tol
}

fn last_kind(h: &Harness) -> FeatureKind {
    h.app.session.doc.features.last().expect("a feature").kind.clone()
}

const TOP: [f64; 3] = [20.0, 5.0, 20.0];

/// The example of the issue: the top of a 40 × 30 × 20 mm box opened, 2 mm inwards. A pull of
/// 1 mm inwards makes the wall 3 mm, from 7,152 to 10,128 mm³, and the box stays as large.
#[test]
fn a_shells_wall_is_pulled_inwards_at_the_rim_of_the_opening() {
    let mut h = block();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.shell", vec![top]);
    assert_eq!(text(&mut h), "2 mm");
    let (at, way) = stand(&h);
    assert!(near(at, [20.0, 0.0, 20.0], 1e-9) && near(way.unwrap(), [0.0, 1.0, 0.0], 1e-9), "across the front wall: {at:?} {way:?}");
    pull(&mut h, [0.0, 1.0, 0.0]);
    assert_eq!(text(&mut h), "3.00 mm");
    ok(&mut h);
    let (volume, size) = measured(&mut h);
    assert!((volume - 10_128.0).abs() < 1e-3, "{volume}");
    assert!(near(size, [40.0, 30.0, 20.0], 1e-6), "{size:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.features.len(), 1, "one Undo takes the shell away");
}

/// The same wall in Edit Feature, one Undo for the edit.
#[test]
fn a_shells_wall_is_pulled_in_edit_feature() {
    let mut h = block();
    h.app.run("solid.shell", json!({"faces": [TOP], "thickness": "2 mm", "name": "Hollow"})).unwrap();
    look(&mut h);
    assert!((measured(&mut h).0 - 7_152.0).abs() < 1e-3);
    edit(&mut h, "Hollow");
    let undo = h.app.session.undo.len();
    pull(&mut h, [0.0, 1.0, 0.0]);
    ok(&mut h);
    assert!((measured(&mut h).0 - 10_128.0).abs() < 1e-3);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((measured(&mut h).0 - 7_152.0).abs() < 1e-3, "one Undo, and the wall is 2 mm again");
}

/// Outside, a wall pulled from 2 to 3 mm grows the box from 44 × 34 × 22 to 46 × 36 × 23 mm, for a
/// new shell and in Edit Feature.
#[test]
fn a_shells_wall_is_pulled_outwards() {
    let mut h = block();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.shell", vec![top]);
    choose(&mut h, "outside");
    pull(&mut h, [0.0, -1.0, 0.0]);
    ok(&mut h);
    let (_, size) = measured(&mut h);
    assert!(near(size, [46.0, 36.0, 23.0], 1e-6), "{size:?}");

    let mut h = block();
    h.app.run("solid.shell", json!({"faces": [TOP], "thickness": "2 mm", "direction": "outside", "name": "Coat"})).unwrap();
    look(&mut h);
    let (_, size) = measured(&mut h);
    assert!(near(size, [44.0, 34.0, 22.0], 1e-6), "{size:?}");
    edit(&mut h, "Coat");
    pull(&mut h, [0.0, -1.0, 0.0]);
    ok(&mut h);
    let (_, size) = measured(&mut h);
    assert!(near(size, [46.0, 36.0, 23.0], 1e-6), "{size:?}");
}

/// The arrow turns with the Direction row at once: from the old outer face inwards, outwards, and
/// for Both across the whole wall, half of it on each side.
#[test]
fn a_shells_arrow_turns_with_its_direction() {
    let mut h = block();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.shell", vec![top]);
    write(&mut h, "8 mm");
    let world = |h: &mut Harness, at: [f64; 3]| {
        let [x, y] = h.at(&json!({"world": at})).unwrap();
        egui::pos2(x as f32, y as f32)
    };
    for (direction, way, head) in [("inside", 1.0, 8.0), ("outside", -1.0, -8.0), ("both", -1.0, -4.0)] {
        choose(&mut h, direction);
        let (at, dir) = stand(&h);
        assert!(near(at, [20.0, 0.0, 20.0], 1e-9) && near(dir.unwrap(), [0.0, way, 0.0], 1e-9), "{direction}: {at:?} {dir:?}");
        let tip = crate::scenario::handle_at("arrow").expect("the arrow");
        let face = world(&mut h, [20.0, head, 20.0]);
        assert!(tip.distance(face) < 1.0, "{direction}: the head is on the wall's face: {tip:?} {face:?}");
    }
    // Both: the face pulled goes with the pointer, and the other one as far the other way.
    pull(&mut h, [0.0, -1.0, 0.0]);
    assert_eq!(text(&mut h), "10.00 mm");
    write(&mut h, "2 mm");
    ok(&mut h);
    let (_, size) = measured(&mut h);
    assert!(near(size, [42.0, 32.0, 21.0], 1e-6), "{size:?}");
}

/// Both: a free pull keeps the exact thickness, twice the way of the pointer, down to the thinnest
/// wall there is. In the two decimals of a pull in steps, that one is 0.
#[test]
fn a_free_pull_of_a_wall_on_both_sides_is_not_rounded() {
    let mut h = block();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.shell", vec![top]);
    choose(&mut h, "both");
    let thickness = |h: &mut Harness| {
        let text = text(h);
        h.app.session.doc.eval(&text, solidcraft_engine::doc::expr::Kind::Length).unwrap()
    };
    pull_freely(&mut h, [0.0, -0.777, 0.0]);
    let free = thickness(&mut h);
    assert!((free - 3.554).abs() < 0.1, "{free}");
    assert!((free * 100.0 - (free * 100.0).round()).abs() > 1e-6, "not a whole hundredth: {free}");
    pull_freely(&mut h, [0.0, 6.0, 0.0]);
    assert!((thickness(&mut h) - 0.002).abs() < 1e-12, "{}", text(&mut h));
    // In steps as before.
    pull(&mut h, [0.0, -2.0, 0.0]);
    assert_eq!(text(&mut h), "4.00 mm");
}

/// Without a rim the arrow stands on the largest flat face that stays: for a closed hollow and
/// for a curved face opened. A body with none has the value box alone.
#[test]
fn a_shell_without_a_flat_opening_is_pulled_on_its_largest_flat_face() {
    let mut h = block();
    open(&mut h, "solid.shell", vec![Sel::Body { name: "Body1".into() }]);
    let (at, way) = stand(&h);
    assert!(near(at, [20.0, 15.0, 20.0], 1e-6) && near(way.unwrap(), [0.0, 0.0, -1.0], 1e-9), "{at:?} {way:?}");
    pull(&mut h, [0.0, 0.0, -1.0]);
    ok(&mut h);
    let (volume, _) = measured(&mut h);
    assert!((volume - (24_000.0 - 34.0 * 24.0 * 14.0)).abs() < 1e-3, "{volume}");

    // The wall of a cylinder opened: its top stays. With a hole through the middle of the top the
    // arrow stands beside it.
    let mut h = part(&[("solid.cylinder", json!({"diameter": 40, "height": 20})), ("solid.hole", json!({"position": [0, 0, 20], "diameter": 10}))]);
    let wall = face(&h, "Body1", [20.0, 0.0, 10.0]);
    open(&mut h, "solid.shell", vec![wall]);
    let (at, way) = stand(&h);
    assert!((at.z - 20.0).abs() < 1e-6 && (at.x * at.x + at.y * at.y) > 25.0, "on the ring: {at:?}");
    assert!(near(way.unwrap(), [0.0, 0.0, -1.0], 1e-9), "{way:?}");

    let mut h = part(&[("solid.sphere", json!({"diameter": 20}))]);
    open(&mut h, "solid.shell", vec![Sel::Body { name: "Body1".into() }]);
    assert!(stand(&h).1.is_none() && !has_arrow(&mut h));
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).is_some(), "its value can be typed");
}

/// Two flat faces opened: the arrow stands on the wall that stays, not on the edge they share.
#[test]
fn a_shells_arrow_stands_where_a_wall_stays() {
    let mut h = block();
    let (top, front) = (face(&h, "Body1", TOP), face(&h, "Body1", [20.0, 0.0, 10.0]));
    open(&mut h, "solid.shell", vec![top, front]);
    let (at, way) = stand(&h);
    assert!((at.z - 20.0).abs() < 1e-9 && at.y > 1.0, "{at:?}");
    assert!(way.unwrap().z.abs() < 1e-9, "{way:?}");
}

/// The example of the issue: a dome on a cylinder of ⌀20 mm, pulled from 5 to 10 mm, adds 2,094.4
/// instead of 1,047.2 mm³; for a new dome and in Edit Feature.
#[test]
fn a_domes_height_is_pulled_from_the_middle_of_its_face() {
    let cylinder = std::f64::consts::PI * 100.0 * 20.0;
    let mut h = part(&[("solid.cylinder", json!({"diameter": 20, "height": 20}))]);
    let top = face(&h, "Body1", [4.0, 3.0, 20.0]);
    open(&mut h, "solid.dome", vec![top]);
    let (at, way) = stand(&h);
    assert!(near(at, [0.0, 0.0, 20.0], 1e-6) && near(way.unwrap(), [0.0, 0.0, 1.0], 1e-9), "{at:?} {way:?}");
    pull(&mut h, [0.0, 0.0, 5.0]);
    assert_eq!(text(&mut h), "10.00 mm");
    ok(&mut h);
    let added = measured(&mut h).0 - cylinder;
    assert!((added - 2_094.395).abs() < 0.05, "{added}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.features.len(), 1);

    h.app.run("solid.dome", json!({"body": "Body1", "face": [0, 0, 20], "height": "5 mm", "name": "Cap"})).unwrap();
    look(&mut h);
    let added = measured(&mut h).0 - cylinder;
    assert!((added - 1_047.198).abs() < 0.05, "{added}");
    edit(&mut h, "Cap");
    pull(&mut h, [0.0, 0.0, 5.0]);
    ok(&mut h);
    let added = measured(&mut h).0 - cylinder;
    assert!((added - 2_094.395).abs() < 0.05, "{added}");
    // Into the part, the arrow points in.
    edit(&mut h, "Cap");
    let Some(Kind::Dome { reverse, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a dome's window") };
    *reverse = true;
    h.settle();
    assert!(near(stand(&h).1.unwrap(), [0.0, 0.0, -1.0], 1e-9));
}

/// The example of the issue: a margin of 2 mm round a 40 × 30 × 20 mm box, pulled 3 mm out, makes
/// it 50 × 40 × 30 mm; for a new solid and in Edit Feature, with the body picked or none.
#[test]
fn a_bounding_solids_margin_is_pulled_on_the_top_of_the_box() {
    for picks in [Vec::new(), vec![Sel::Body { name: "Body1".into() }]] {
        let mut h = block();
        open(&mut h, "solid.bounding_solid", picks);
        let (at, way) = stand(&h);
        assert!(near(at, [20.0, 15.0, 20.0], 1e-9) && near(way.unwrap(), [0.0, 0.0, 1.0], 1e-9), "{at:?} {way:?}");
        pull(&mut h, [0.0, 0.0, 3.0]);
        assert_eq!(text(&mut h), "5.00 mm");
        ok(&mut h);
        let (_, size) = measured(&mut h);
        assert!(near(size, [50.0, 40.0, 30.0], 1e-6), "{size:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), 1);
    }
    let mut h = block();
    h.app.run("solid.bounding_solid", json!({"margin": "2 mm", "name": "Room"})).unwrap();
    look(&mut h);
    assert!(near(measured(&mut h).1, [44.0, 34.0, 24.0], 1e-6));
    edit(&mut h, "Room");
    pull(&mut h, [0.0, 0.0, 3.0]);
    ok(&mut h);
    assert!(near(measured(&mut h).1, [50.0, 40.0, 30.0], 1e-6));
    // Down to a tight box, and no further: 0 is a margin, less is none.
    edit(&mut h, "Room");
    pull(&mut h, [0.0, 0.0, -9.0]);
    let Some(Kind::Stock { margin }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("its window") };
    assert_eq!(h.app.session.doc.eval(margin, solidcraft_engine::doc::expr::Kind::Length).unwrap(), 0.0);
    ok(&mut h);
    assert!(near(measured(&mut h).1, [40.0, 30.0, 20.0], 1e-6));
}

/// In a component that is placed turned, the box is made along the component's axes: the arrow
/// stands on its top there.
#[test]
fn a_bounding_solids_arrow_stands_on_the_box_of_a_turned_component() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
    // (x, y, z) to (x, -z, y + 10).
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 10]})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    look(&mut h);
    open(&mut h, "solid.bounding_solid", Vec::new());
    let (at, way) = stand(&h);
    let st = crate::open_meshing::session_world(&h.app.session);
    let bounds = st.bodies.last().unwrap().mesh().bounds();
    let way = way.expect("the arrow");
    let across = if way.y.abs() > 0.5 { 20.0 } else { panic!("along the component's z axis: {way:?}") };
    assert!(at.dist(bounds.center() + way * (across / 2.0)) < 1e-6, "{at:?} {way:?} {bounds:?}");
}

/// A margin for each side (set by a command) stays while the window is only looked at: no one
/// arrow stands for six sizes. A margin typed is one for all again.
#[test]
fn a_bounding_solid_with_a_margin_for_each_side_has_no_arrow() {
    let mut h = block();
    h.app
        .run("solid.bounding_solid", json!({"margin": "2 mm", "margins": ["1 mm", "2 mm", "3 mm", "4 mm", "5 mm", "6 mm"], "name": "Room"}))
        .unwrap();
    look(&mut h);
    edit(&mut h, "Room");
    assert!(!has_arrow(&mut h));
    write(&mut h, "4 mm");
    assert!(has_arrow(&mut h));
}

/// A field that names a parameter: the pull changes the parameter and leaves the name, in one step
/// for Undo, and the next window starts from the name again.
#[test]
fn a_pull_on_a_parameters_name_changes_the_parameter() {
    let expression = |h: &Harness, name: &str| {
        let found = h.app.session.doc.all_param_exprs().into_iter().find(|(known, ..)| known == name);
        found.map(|(_, e, _)| h.app.session.doc.eval(&e, solidcraft_engine::doc::expr::Kind::Length).unwrap())
    };
    let thickness = |h: &Harness| match last_kind(h) {
        FeatureKind::Shell { thickness, .. } => thickness.to_string(),
        other => panic!("a Shell: {other:?}"),
    };
    // `side` is only another name for `wall`, which holds the number.
    for (field, shown) in [("wall", "wall = 3.00 mm"), ("side", "wall = 3.00 mm")] {
        let mut h = block();
        h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "side", "expression": "wall"})).unwrap();
        let top = face(&h, "Body1", TOP);
        open(&mut h, "solid.shell", vec![top.clone()]);
        write(&mut h, field);
        let undo = h.app.session.undo.len();
        pull(&mut h, [0.0, 1.0, 0.0]);
        assert_eq!(text(&mut h), shown);
        assert_eq!(expression(&h, "wall"), Some(2.0), "nothing changes before OK");
        ok(&mut h);
        assert_eq!((expression(&h, "wall"), thickness(&h).as_str()), (Some(3.0), field));
        assert!((measured(&mut h).0 - 10_128.0).abs() < 1e-3);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((expression(&h, "wall"), h.app.session.doc.features.len()), (Some(2.0), 1), "one Undo takes both back");
        // In Edit Feature likewise, and the design stays where its timeline was.
        h.app.run("solid.shell", json!({"faces": [TOP], "thickness": field, "name": "Hollow"})).unwrap();
        look(&mut h);
        edit(&mut h, "Hollow");
        assert_eq!(text(&mut h), field);
        let undo = h.app.session.undo.len();
        pull(&mut h, [0.0, 1.0, 0.0]);
        ok(&mut h);
        assert_eq!((expression(&h, "wall"), thickness(&h).as_str()), (Some(3.0), field));
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let marker = h.app.session.doc.marker;
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((expression(&h, "wall"), thickness(&h).as_str(), h.app.session.doc.marker), (Some(2.0), field, marker));
        assert!((measured(&mut h).0 - 7_152.0).abs() < 1e-3);
    }
}

/// The parameter pulled can size the part too: here the body is 10 × `wall` high, so 2 to 3 mm
/// takes the picked top from 20 to 30 mm. The feature stays on its face, in the preview and on OK,
/// for a new feature and in Edit Feature, also in a component that is placed turned.
#[test]
fn a_feature_stays_on_the_face_the_pulled_parameter_moves() {
    let pi = std::f64::consts::PI;
    let hollow = |wall: f64| 40.0 * 30.0 * 10.0 * wall - (40.0 - 2.0 * wall) * (30.0 - 2.0 * wall) * 9.0 * wall;
    // Half an ellipsoid on a cylinder of ⌀20 mm.
    let capped = |wall: f64| pi * 100.0 * 10.0 * wall + 2.0 / 3.0 * pi * 100.0 * wall;
    let block = ("solid.box", json!({"length": 40, "width": 30, "height": "10 * wall"}));
    let post = ("solid.cylinder", json!({"diameter": 20, "height": "10 * wall"}));
    let examples = [("solid.shell", block, TOP, [hollow(2.0), hollow(3.0)]), ("solid.dome", post, [4.0, 3.0, 20.0], [capped(2.0), capped(3.0)])];
    for (placed, (command, body, at, [was, becomes])) in [false, true].into_iter().flat_map(|placed| examples.clone().map(|e| (placed, e))) {
        let what = format!("{command}, placed: {placed}");
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
        if placed {
            h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
            // (x, y, z) to (x, -z, y + 10).
            h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 10]})).unwrap();
        }
        h.app.run(body.0, body.1).unwrap();
        look(&mut h);
        let at = if placed { [at[0], -at[2], at[1] + 10.0] } else { at };
        let wall = |h: &Harness| h.app.session.doc.eval("wall", solidcraft_engine::doc::expr::Kind::Length).unwrap();
        let pulled = |h: &mut Harness| {
            let way = stand(h).1.expect("the arrow");
            pull(h, [way.x, way.y, way.z]);
            assert_eq!(text(h), "wall = 3.00 mm", "{what}");
            assert_eq!(h.app.preview.error, None, "{what}");
            ok(h);
            assert!((measured(h).0 - becomes).abs() < 0.05, "{what}: {} for {becomes}", measured(h).0);
            assert_eq!(wall(h), 3.0, "{what}");
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(wall(h), 2.0, "{what}");
        };
        let features = h.app.session.doc.features.len();
        let top = face(&h, "Body1", at);
        open(&mut h, command, vec![top]);
        write(&mut h, "wall");
        pulled(&mut h);
        assert_eq!(h.app.session.doc.features.len(), features, "{what}");

        let params = match command {
            "solid.shell" => json!({"faces": [at], "thickness": "wall", "name": "Pulled"}),
            _ => json!({"face": at, "height": "wall", "name": "Pulled"}),
        };
        h.app.run(command, params).unwrap();
        look(&mut h);
        assert!((measured(&mut h).0 - was).abs() < 0.05, "{what}: {} for {was}", measured(&mut h).0);
        edit(&mut h, "Pulled");
        pulled(&mut h);
        assert!((measured(&mut h).0 - was).abs() < 0.05, "{what}: {} for {was}", measured(&mut h).0);
    }
}

/// OK that the feature refuses changes nothing: the parameter pulled keeps its value too.
#[test]
fn a_refused_ok_leaves_the_pulled_parameter_alone() {
    // A wall as thick as the box, a dome and a margin without a size.
    for (command, refused) in [("solid.shell", "wall = 40 mm"), ("solid.dome", "wall = 0 mm"), ("solid.bounding_solid", "wall = -30 mm")] {
        for editing in [false, true] {
            let mut h = block();
            h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
            if editing {
                let params = match command {
                    "solid.shell" => json!({"faces": [TOP], "thickness": "wall", "name": "Pulled"}),
                    "solid.dome" => json!({"face": TOP, "height": "wall", "name": "Pulled"}),
                    _ => json!({"margin": "wall", "name": "Pulled"}),
                };
                h.app.run(command, params).unwrap();
                look(&mut h);
                edit(&mut h, "Pulled");
            } else {
                let top = face(&h, "Body1", TOP);
                open(&mut h, command, if command == "solid.bounding_solid" { Vec::new() } else { vec![top] });
                write(&mut h, "wall");
            }
            let way = stand(&h).1.expect("the arrow");
            pull(&mut h, [way.x, way.y, way.z]);
            assert_eq!(text(&mut h), "wall = 3.00 mm", "{command}");
            write(&mut h, refused);
            let before = (serde_json::to_value(&*h.app.session.doc).unwrap(), h.app.session.undo.len());
            let d = h.app.dialog.clone().unwrap();
            let commands: Vec<String> = crate::dialogs::apply_commands(&h.app, &d).unwrap().into_iter().map(|(command, _)| command).collect();
            assert_eq!(commands.first().map(String::as_str), Some("parameters.change"), "{command}");
            assert!(crate::dialogs::run_dialog(&mut h.app, &d).is_err(), "{command}, editing: {editing}");
            let after = (serde_json::to_value(&*h.app.session.doc).unwrap(), h.app.session.undo.len());
            assert_eq!(after, before, "{command}, editing: {editing}");
        }
    }
}

/// The next window of the tool starts from the parameter's name, not from what the pull wrote; a
/// number typed over that is the feature's own again.
#[test]
fn what_a_pull_wrote_for_a_parameter_does_not_outlive_its_window() {
    let mut h = block();
    h.app.preferences.remember_dialog_values = true;
    h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.shell", vec![top.clone()]);
    write(&mut h, "wall");
    pull(&mut h, [0.0, 1.0, 0.0]);
    ok(&mut h);
    h.app.run("edit.undo", json!({})).unwrap();
    open(&mut h, "solid.shell", vec![top]);
    assert_eq!(text(&mut h), "wall");
    pull(&mut h, [0.0, 1.0, 0.0]);
    write(&mut h, "4 mm");
    ok(&mut h);
    let FeatureKind::Shell { thickness, .. } = last_kind(&h) else { panic!("a Shell") };
    assert_eq!(thickness.to_string(), "4 mm");
    assert_eq!(h.app.session.doc.eval("wall", solidcraft_engine::doc::expr::Kind::Length).unwrap(), 2.0);
}

/// A formula, in the field or in the parameter it names, has no arrow: a pull would replace it.
#[test]
fn a_formula_has_no_arrow() {
    let mut h = block();
    h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "twice", "expression": "wall * 2"})).unwrap();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.shell", vec![top]);
    assert!(has_arrow(&mut h));
    for (formula, arrow) in [("wall * 2", false), ("1 mm + 1 mm", false), ("twice", false), ("abc", false), ("", false), ("wall", true), ("2", true)]
    {
        write(&mut h, formula);
        assert_eq!(has_arrow(&mut h), arrow, "{formula}");
        assert_eq!(text(&mut h), formula);
    }
    // A name given here (#4071) keeps it.
    write(&mut h, "skin = 2 mm");
    pull(&mut h, [0.0, 1.0, 0.0]);
    assert_eq!(text(&mut h), "skin = 3.00 mm");
    ok(&mut h);
    let FeatureKind::Shell { thickness, .. } = last_kind(&h) else { panic!("a Shell") };
    assert_eq!(thickness.to_string(), "skin");
}

/// Esc during a pull puts the old value back, to the letter, and the window stays open.
#[test]
fn escape_during_a_pull_brings_the_old_value_back() {
    let examples =
        [("solid.shell", "2 mm", [0.0, 1.0, 0.0]), ("solid.dome", "wall", [0.0, 0.0, 2.0]), ("solid.bounding_solid", "2", [0.0, 0.0, 3.0])];
    for (command, was, by) in examples {
        let mut h = block();
        h.app.run("parameters.add", json!({"name": "wall", "expression": "2 mm"})).unwrap();
        let top = face(&h, "Body1", TOP);
        open(&mut h, command, if command == "solid.bounding_solid" { Vec::new() } else { vec![top] });
        write(&mut h, was);
        let (from, to) = pull_points(&mut h, by);
        let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        pointer(&mut h, from, None);
        pointer(&mut h, from, Some(true));
        pointer(&mut h, middle, None);
        pointer(&mut h, to, None);
        assert_ne!(text(&mut h), was, "{command}: pulled");
        escape(&mut h);
        assert_eq!(text(&mut h), was, "{command}: put back");
        // The arrow rests until the button comes up.
        pointer(&mut h, middle, None);
        pointer(&mut h, middle, Some(false));
        h.settle();
        assert_eq!(text(&mut h), was, "{command}");
        assert_eq!(h.app.session.doc.features.len(), 1, "{command}");
        pull(&mut h, by);
        ok(&mut h);
        assert_eq!(h.app.session.doc.features.len(), 2, "{command}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), 1, "{command}: one Undo after OK");
    }
}

/// A pull stays above zero, and an arrow that points at the viewer is not drawn.
#[test]
fn a_pull_stays_above_zero_and_an_arrow_seen_end_on_is_not_drawn() {
    let mut h = block();
    let top = face(&h, "Body1", TOP);
    open(&mut h, "solid.dome", vec![top]);
    pull(&mut h, [0.0, 0.0, -20.0]);
    let height = text(&mut h);
    assert!(h.app.session.doc.eval(&height, solidcraft_engine::doc::expr::Kind::Length).unwrap() > 0.0, "{height}");
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    assert!(!has_arrow(&mut h));
}

/// On a window of 1280 × 720 and of 960 × 600 the arrow, its value and the command's window keep
/// clear of each other.
#[test]
fn the_arrow_its_value_and_the_window_do_not_cover_each_other() {
    for (width, height) in [(1280, 720), (960, 600)] {
        for (command, direction) in
            [("solid.shell", "inside"), ("solid.shell", "outside"), ("solid.shell", "both"), ("solid.dome", ""), ("solid.bounding_solid", "")]
        {
            let mut h = block();
            h.step(&json!({"call": "ui.resize", "params": {"width": width, "height": height}})).unwrap();
            look(&mut h);
            let top = face(&h, "Body1", TOP);
            open(&mut h, command, if command == "solid.bounding_solid" { Vec::new() } else { vec![top] });
            if !direction.is_empty() {
                choose(&mut h, direction);
            }
            let what = format!("{command} {direction} at {width}");
            let window = h.app.viewport.dialog_rect.expect("the command's window");
            let value = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value");
            let tip = crate::scenario::handle_at("arrow").unwrap_or_else(|| panic!("{what}: the arrow"));
            let head = egui::Rect::from_center_size(tip, egui::vec2(20.0, 20.0));
            assert!(!value.intersects(window) && !value.intersects(head) && !head.intersects(window), "{what}: {value:?} {head:?} {window:?}");
        }
    }
}

/// The dot on the old face leaves a short arrow's head alone.
#[test]
fn the_dot_does_not_cover_the_head_of_a_short_arrow() {
    let base = egui::pos2(100.0, 100.0);
    assert!(!super::main_size::shows_dot(base, base + egui::vec2(6.0, -4.0), 1.0));
    assert!(super::main_size::shows_dot(base, base + egui::vec2(12.0, -9.0), 1.0));
    assert!(!super::main_size::shows_dot(base, base + egui::vec2(12.0, -9.0), 2.0), "a head drawn twice as large");
}

/// A block and a mesh body in a part placed twice, once turned. Nothing has asked for a body's mesh
/// or box yet.
fn placed_twice() -> crate::SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("parameters.add", &json!({"name": "width", "expression": "20 mm"})).unwrap();
    let part = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap()["occurrence"].clone();
    let path = std::env::temp_dir().join(format!("solidcraft-value-box-{}-{:?}.stl", std::process::id(), std::thread::current().id()));
    s.execute("solid.box", &json!({"length": "width", "width": 10, "height": 8, "corner": [3, 0, 0], "body_name": "Flat"})).unwrap();
    s.execute("file.save_mesh", &json!({"path": path})).unwrap();
    s.execute("file.insert_mesh", &json!({"path": path, "name": "Scan"})).unwrap();
    let _ = std::fs::remove_file(&path);
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("occurrence.copy", &json!({"occurrence": part, "translate": [0, 40, 5], "axis": [1, 2, 3], "angle": "35 deg"})).unwrap();
    // The commands above measured bodies on the way: the design as it is read from a file.
    let doc = s.doc.clone();
    let mut s = solidcraft_engine_app::session();
    s.doc = doc;
    s.refresh();
    crate::SolveApp::new(s, crate::Services::default())
}

/// The windows whose value box or arrow stands at a body's box, each with what is picked in it:
/// the turned copy of the mesh body, or nothing for a box round everything.
fn windows(app: &crate::SolveApp) -> Vec<(&'static str, Vec<Sel>)> {
    let world = crate::open_meshing::session_world(&app.session);
    let scan = world.bodies.iter().rev().find(|b| b.body.is_mesh()).expect("the mesh body");
    let body = Sel::Body { name: scan.name.clone() };
    vec![
        ("solid.pattern.rectangular", vec![body.clone()]),
        ("solid.shell", vec![body.clone()]),
        ("solid.bounding_solid", vec![body]),
        ("solid.bounding_solid", Vec::new()),
    ]
}

/// `command`'s window with `picks` in its first row, before any frame is drawn.
fn window(app: &mut crate::SolveApp, command: &str, picks: Vec<Sel>) -> crate::dialogs::Dialog {
    app.dialog = None;
    app.session.selection.clear();
    app.start(command);
    let mut d = app.dialog.take().unwrap_or_else(|| panic!("{command}: no window, {:?}", app.status));
    d.inputs[0].items = picks;
    d
}

/// #46709: the place of a value box is asked for at every frame. The points of a body are gone
/// through once, its box is kept, and a placed copy gets no mesh of its own.
#[test]
fn the_points_of_a_body_are_gone_through_once_for_a_value_box() {
    for i in 0..4 {
        let mut app = placed_twice();
        let (command, picks) = windows(&app).swap_remove(i);
        let all = picks.is_empty();
        let whole = command == "solid.bounding_solid";
        let d = window(&mut app, command, picks);
        // A Bounding Solid reads the bodies where the part has them, the others where they are placed.
        let (model, world) = (app.session.model.state(), crate::open_meshing::session_world(&app.session));
        let read = if whole { &model } else { &world };
        let kept = || read.bodies.iter().filter(|b| b.mesh_bounds_made()).count();
        let copies = || world.bodies.iter().filter(|b| b.placed_definition().is_some() && b.cached_mesh().is_some()).count();
        assert_eq!((kept(), copies()), (0, 0), "{command}: nothing is measured yet");
        let at = anchor(&app, &d).expect("a place in the model");
        assert!(kept() >= if all { 2 } else { 1 } && copies() == 0, "{command}: {} boxes kept, {} placed meshes made", kept(), copies());
        assert_eq!(anchor(&app, &d), Some(at), "{command}");
    }
}

/// #46709: the value box stands at the box of the meshes as they are now, after a part is dragged,
/// a parameter is changed, and that is undone.
#[test]
fn a_value_box_follows_its_body_after_every_change() {
    let mut app = placed_twice();
    // Opened first: a command asks about a dragged part before its window opens.
    let open: Vec<_> = windows(&app).into_iter().map(|(command, picks)| window(&mut app, command, picks)).collect();
    let mut seen = Vec::new();
    let mut check = |app: &crate::SolveApp, step: &str| {
        let places: Vec<Vec3> = open.iter().map(|d| anchor(app, d).expect("a place in the model").0).collect();
        // The places first, from the kept boxes, then the meshes.
        let (model, world) = (app.session.model.state(), crate::open_meshing::session_world(&app.session));
        let scan = world.bodies.iter().rev().find(|b| b.body.is_mesh()).unwrap();
        let top = |b: Aabb3| Vec3 { z: b.max.z, ..b.center() };
        let own = model.body(scan.definition_name()).unwrap().mesh().bounds();
        let round = model.bodies.iter().fold(Aabb3::EMPTY, |all, b| all.union(&b.mesh().bounds()));
        let middle = scan.mesh().bounds().center();
        assert_eq!(places, [middle, middle, top(own), top(round)], "{step}");
        seen.push((step.to_owned(), places));
    };
    check(&app, "placed");
    let second = app.session.doc.occurrences[1].id;
    app.run("occurrence.move", json!({"occurrence": second, "translate": [0, 0, 90], "capture": false})).unwrap();
    check(&app, "a part dragged, its place not captured");
    app.run("parameters.change", json!({"name": "width", "expression": "150 mm"})).unwrap();
    check(&app, "a parameter changed");
    app.run("edit.undo", json!({})).unwrap();
    check(&app, "the parameter as it was");
    for pair in seen.windows(2) {
        assert_ne!(pair[0].1, pair[1].1, "{} and {}: the change moves a place", pair[0].0, pair[1].0);
    }
}

/// #46709: a body whose mesh cannot be made has no part in the box the feature makes, so none in
/// the box the arrow stands on. Picked alone it has no arrow, and its value box stands in the
/// middle of its edges.
#[test]
fn a_body_without_a_mesh_is_left_out_of_a_bounding_solids_box() {
    let mut app = crate::SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Good"})).unwrap();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 90, "corner": [100, 0, 0], "operation": "new", "body_name": "Bad"})).unwrap();
    let st = app.session.model.state();
    let bad = crate::test_support::untessellatable_body("Bad", st.body("Bad").unwrap());
    let shown = st.with_bodies(vec![st.body("Good").unwrap().clone(), bad]);
    app.session.model.results.last_mut().unwrap().state = std::sync::Arc::new(shown);
    let d = window(&mut app, "solid.bounding_solid", Vec::new());
    assert_eq!(anchor(&app, &d), Some((Vec3::new(20.0, 15.0, 20.0), Some(Vec3::Z))), "round the body with a mesh");
    for command in ["solid.bounding_solid", "solid.pattern.rectangular"] {
        let d = window(&mut app, command, vec![Sel::Body { name: "Bad".into() }]);
        let (at, way) = anchor(&app, &d).expect("the value box");
        assert!(near(at, [105.0, 5.0, 45.0], 1e-6) && way.is_none(), "{command}: {at:?} {way:?}");
    }
}
