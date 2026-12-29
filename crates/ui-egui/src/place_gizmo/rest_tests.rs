//! The Rest handles: the marker drags the pad across the model and snaps to
//! a sketch point as a click would; the grip turns a rectangular pad, also from Edit Feature.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::dialogs_plastic::Pl;
use crate::scenario::Harness;
use crate::test_support::sizes::{self, edit, expect_volume, ok};

/// An 80 × 50 × 10 plate seen from the top, with the handles on.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.preferences.placement_handles = true;
    h.app.run("solid.box", json!({"length": 80, "width": 50, "height": 10})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h
}

fn position(h: &Harness) -> Vec3 {
    let d = h.app.dialog.as_ref().expect("a dialog is open");
    match d.inputs.first().and_then(|i| i.items.first()) {
        Some(Sel::Face { point, .. }) => *point,
        other => panic!("the Position input holds a face place, not {other:?}"),
    }
}

fn drag_handle(h: &mut Harness, name: &str, to: serde_json::Value) {
    h.step(&json!({"drag": [{"handle": name}, to], "steps": 12})).unwrap();
    h.settle();
}

#[test]
fn ball_drags_the_rest_across_the_face_and_snaps_to_a_sketch_point() {
    let mut h = plate();
    // A circle on the top face: its centre is a sketch point the pad can snap to.
    h.app.run("sketch.create", json!({"plane": {"face": [40, 25, 10]}})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [60, 40], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [15, 12, 10]}})).unwrap();
    h.settle();
    assert!(position(&h).dist(Vec3::new(15.0, 12.0, 10.0)) < 0.5, "placed where clicked: {:?}", position(&h));
    assert!(h.at(&json!({"handle": "rest:position"})).is_ok(), "the ball is published");

    drag_handle(&mut h, "rest:position", json!({"world": [40, 20, 10]}));
    assert!(position(&h).dist(Vec3::new(40.0, 20.0, 10.0)) < 0.5, "dragged across the face: {:?}", position(&h));

    drag_handle(&mut h, "rest:position", json!({"world": [60, 40, 10]}));
    let p = position(&h);
    assert!(p.dist(Vec3::new(60.0, 40.0, 10.0)) < 1e-6, "snapped to the circle's centre: {p:?}");
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.error.is_none()));

    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    let rest = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Rest { .. })).expect("a Rest was made");
    let FeatureKind::Rest { position, .. } = &rest.kind else { panic!("a Rest: {:?}", rest.kind) };
    assert!(position.0.dist(Vec3::new(60.0, 40.0, 10.0)) < 1e-6, "the Rest took the dragged place: {:?}", position.0);
}

#[test]
fn grip_turns_a_rectangular_rest_from_edit_feature() {
    let mut h = plate();
    let made = h.app.run("plastic.rest", json!({"position": [40, 25, 10], "width": 6, "length": 16, "height": 2})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let ball = h.at(&json!({"handle": "rest:position"})).unwrap();
    let grip = h.at(&json!({"handle": "rest:rotate"})).unwrap();
    assert!((grip[0] - ball[0]).det_hypot(grip[1] - ball[1]) > 20.0, "the grip stands off the ball: {grip:?} {ball:?}");
    // A quarter turn of the grip about the ball on screen (the top view looks straight down).
    let (dx, dy) = (grip[0] - ball[0], grip[1] - ball[1]);
    let to = [ball[0] - dy, ball[1] + dx];
    h.step(&json!({"drag": [grip, to], "steps": 16})).unwrap();
    h.settle();
    let along = h.app.dialog.as_ref().and_then(|d| d.extra.get("along")).cloned().expect("the dialog keeps `along`");
    let a: Vec<f64> = along.as_array().unwrap().iter().filter_map(|v| v.as_f64()).collect();
    // Untouched, a pad on a Z face runs along Y; a quarter turn puts it along X.
    assert!(a[0].abs() > 0.99 && a[1].abs() < 0.02, "turned a quarter: {a:?}");

    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    let rest = h.app.session.doc.find_feature(&name).expect("the Rest is still there");
    let FeatureKind::Rest { along: Some(along), length: Some(_), .. } = &rest.kind else {
        panic!("a rectangular Rest with `along`: {:?}", rest.kind)
    };
    assert!(along.0.x.abs() > 0.99, "the feature keeps the turn: {:?}", along.0);
    h.step(&json!({"expect": {"errors": 0, "bodies": 1}})).unwrap();
}

/// Seen from the home view, the Height arrow's stem starts at the pad's centre, where the ball
/// sits. A press there belongs to the ball: the pad moves, the height stays.
#[test]
fn ball_wins_the_press_over_the_height_arrow_at_the_base() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.preferences.placement_handles = true;
    h.app.run("solid.box", json!({"length": 80, "width": 50, "height": 10})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [20, 15, 10]}})).unwrap();
    h.settle();
    let height_before = match &h.app.dialog.as_ref().expect("a dialog").kind {
        crate::dialogs::Kind::Plastic(crate::dialogs_plastic::Pl::Rest { height, .. }) => height.clone(),
        other => panic!("a Rest dialog, not {other:?}"),
    };
    // Up and to the right on screen, the way the arrow points in the home view.
    drag_handle(&mut h, "rest:position", json!({"world": [45, 35, 10]}));
    assert!(position(&h).dist(Vec3::new(45.0, 35.0, 10.0)) < 0.5, "the pad moved: {:?}", position(&h));
    let height_after = match &h.app.dialog.as_ref().expect("a dialog").kind {
        crate::dialogs::Kind::Plastic(crate::dialogs_plastic::Pl::Rest { height, .. }) => height.clone(),
        other => panic!("a Rest dialog, not {other:?}"),
    };
    assert_eq!(height_after, height_before, "the Height arrow did not take the press");
}

/// Grabbing the marker off its centre must not jump the pad: the drag keeps the offset from the
/// press, so the pad moves by the drag vector, not by the vector plus the off-centre grab.
#[test]
fn a_press_off_centre_does_not_jump_the_pad() {
    let mut h = plate();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    let start = h.at(&json!({"handle": "rest:position"})).unwrap();
    // Press 14 px off centre (inside the marker's reach), then drag by a known screen vector.
    let off = 14.0;
    let (dx, dy) = (60.0, 30.0);
    let from = json!([start[0] + off, start[1]]);
    let to = json!([start[0] + off + dx, start[1] + dy]);
    h.step(&json!({"drag": [from, to], "steps": 10})).unwrap();
    h.settle();
    let end = h.at(&json!({"handle": "rest:position"})).unwrap();
    // The pad followed the drag vector. Without the grab offset it would land `off` further along.
    assert!((end[0] - (start[0] + dx)).abs() < 6.0, "x jumped: start {start:?} end {end:?}");
    assert!((end[1] - (start[1] + dy)).abs() < 6.0, "y jumped: start {start:?} end {end:?}");
}

/// A value box deliberately dropped against the marker still leaves its edge to the marker.
/// The box's grip must not take a press that belongs to the marker.
#[test]
fn a_press_on_the_value_box_edge_by_the_marker_takes_the_marker() {
    let mut h = plate();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    let start = h.at(&json!({"handle": "rest:position"})).unwrap();
    // Automatic placement now keeps the box off every marker. Recreate the intentional
    // contact by pinning a user-dropped box, which keeps its place beside the marker.
    let shown = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
    let marker = egui::pos2(start[0] as f32, start[1] as f32);
    assert!(!shown.intersects(super::super::hit_area(marker)), "the automatic value box clears the position marker: {shown:?} {marker:?}");
    let pinned = egui::pos2(marker.x + super::super::REACH - 1.0, marker.y - shown.height() * 0.5);
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_canvas_box_dropped"), Some(pinned)));
    h.settle();
    let edge = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
    let from = egui::pos2(edge.left(), (start[1] as f32).clamp(edge.top(), edge.bottom()));
    assert!(edge.contains(from), "the press is on the box: {edge:?} {from:?}");
    assert!(from.distance(marker) <= super::super::REACH, "the press reaches this position marker: {marker:?} {from:?}");
    assert!(super::super::contains_pointer(&h.app, from), "the press reaches the actual marker: {start:?} {from:?}");
    let (dx, dy) = (60.0, 30.0);
    h.step(&json!({"drag": [[from.x, from.y], [from.x + dx, from.y + dy]], "steps": 10})).unwrap();
    h.settle();
    let end = h.at(&json!({"handle": "rest:position"})).unwrap();
    assert!((end[0] - start[0] - dx as f64).abs() < 6.0 && (end[1] - start[1] - dy as f64).abs() < 6.0, "the marker moved: {start:?} -> {end:?}");
}

/// A still press on the marker is someone thinking about where to drag: it never opens Select
/// Other's list, even where the list has things to offer (a sketch point on a face).
#[test]
fn holding_the_marker_still_never_opens_select_other() {
    let mut h = plate();
    h.app.run("sketch.create", json!({"plane": {"face": [40, 25, 10]}})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [40, 25], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    h.step(&json!({"hold": {"handle": "rest:position"}})).unwrap();
    assert!(!crate::select_other::is_open(&h.app), "a held press on the marker opened Select Other");
    // Away from the marker the same hold still opens it.
    h.step(&json!({"hold": {"world": [40, 29, 10]}})).unwrap();
    assert!(crate::select_other::is_open(&h.app), "a held press on the circle opens Select Other");
}

/// With the preference off (the default) nothing changes: the Position input takes faces only, no
/// handle is drawn, and the pad stays where it was clicked.
#[test]
fn with_the_preference_off_a_rest_is_placed_by_its_click_alone() {
    let mut h = plate();
    h.app.preferences.placement_handles = false;
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [15, 12, 10]}})).unwrap();
    h.settle();
    let accept = h.app.dialog.as_ref().expect("a dialog").inputs.first().expect("a Position input").accept;
    assert_eq!(accept & crate::selection::POINTS, 0, "the Position input takes faces only");
    assert!(h.at(&json!({"handle": "rest:position"})).is_err(), "no marker is published");
    assert!(h.at(&json!({"handle": "rest:rotate"})).is_err(), "no grip is published");
    assert!(position(&h).dist(Vec3::new(15.0, 12.0, 10.0)) < 0.5, "placed where clicked: {:?}", position(&h));
}

/// The middle of [`plate`]'s top.
const MIDDLE: Vec3 = Vec3::new(40.0, 25.0, 10.0);

const PLATE: f64 = 80.0 * 50.0 * 10.0;

/// The Rest window on the middle of the plate seen from the home view: 5 mm high, round, or
/// rectangular with the sizes of the issue's example.
fn standing(rectangle: bool) -> Harness {
    let mut h = plate();
    h.app.preferences.placement_handles = false;
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.call("ui.camera", json!({"target": [40, 25, 12], "distance": 90}));
    h.settle();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    assert!(position(&h).dist(MIDDLE) < 0.3, "in the middle of the plate: {:?}", position(&h));
    let Some(Kind::Plastic(Pl::Rest { round, height, width, length, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
        panic!("a Rest window")
    };
    (*round, *height, *width, *length) = (!rectangle, "5 mm".into(), "10 mm".into(), "20 mm".into());
    h.settle();
    h
}

/// The ways the width's and the length's side of the open rectangular rest go.
fn sides(h: &Harness) -> [Vec3; 2] {
    let along = super::along(&h.app, h.app.dialog.as_ref().expect("a Rest window"), Vec3::Z);
    [Vec3::Z.cross(along), along]
}

/// The side of the width 2 mm outwards is 4 mm of it (#41267): the rest stays centred and its
/// length as it is, and the other way round; in a new rest and in Edit Feature.
#[test]
fn pulling_a_side_of_a_rest_changes_its_width_or_its_length_about_its_centre() {
    let texts = |h: &Harness| ["width", "length"].map(|key| sizes::text(h, key));
    let mut new = standing(true);
    let mut old = standing(true);
    ok(&mut old);
    expect_volume(&mut old, PLATE + 1000.0);
    edit(&mut old);
    for (h, before) in [(&mut new, 0.0), (&mut old, 1000.0)] {
        assert_eq!(sizes::shown(h), ["length", "width"]);
        let [across, along] = sides(h);
        sizes::pull_and_escape(h, "width", MIDDLE, across * 2.0);
        sizes::pull_and_escape(h, "length", MIDDLE, along * 2.0);
        sizes::pull(h, "width", MIDDLE, across * 2.0);
        assert_eq!(texts(h), ["14 mm", "20 mm"]);
        ok(h);
        expect_volume(h, PLATE + 1400.0);
        h.app.run("edit.undo", json!({})).unwrap();
        expect_volume(h, PLATE + before);
        h.app.run("edit.redo", json!({})).unwrap();
        h.settle();
        let FeatureKind::Rest { position, .. } = &h.app.session.doc.features.last().expect("a rest").kind else { panic!("a rest") };
        assert!(position.0.dist(MIDDLE) < 0.3, "still in the middle: {position:?}");
        edit(h);
        let [_, along] = sides(h);
        sizes::pull(h, "length", MIDDLE, along * -2.5);
        assert_eq!(texts(h), ["14 mm", "15 mm"]);
        ok(h);
        expect_volume(h, PLATE + 1050.0);
    }
}

/// A round rest has its diameter pulled, and a hollow one no further than its walls have room.
#[test]
fn pulling_the_side_of_a_round_rest_stops_at_its_walls() {
    let mut h = standing(false);
    assert_eq!(sizes::shown(&mut h), ["diameter"]);
    let right = h.app.cam.basis().0;
    sizes::pull_and_escape(&mut h, "diameter", MIDDLE, right * 2.0);
    sizes::pull(&mut h, "diameter", MIDDLE, right * 2.0);
    assert_eq!(sizes::text(&h, "diameter"), "14 mm");
    let Some(Kind::Plastic(Pl::Rest { thickness, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a Rest window") };
    *thickness = "2 mm".into();
    h.settle();
    sizes::pull(&mut h, "diameter", MIDDLE, right * -7.0);
    let wide: f64 = sizes::text(&h, "diameter").trim_end_matches(" mm").parse().unwrap();
    assert!(wide > 4.0 && wide <= 5.0, "just wider than two walls: {wide}");
    ok(&mut h);
    let hollow = wide - 4.0;
    expect_volume(&mut h, PLATE + 1.25 * std::f64::consts::PI * (wide * wide - hollow * hollow));
}

/// Both sides and the Height are in reach in a large and in a small window.
#[test]
fn every_arrow_of_a_rest_is_in_reach_in_a_small_window() {
    let mut h = standing(true);
    let [across, along] = sides(&h);
    sizes::expect_in_reach(&mut h, &["width", "length"], |h| {
        sizes::pull_and_escape(h, "width", MIDDLE, across);
        sizes::pull_and_escape(h, "length", MIDDLE, along);
    });
}
