//! The Boss handle: the marker drags a new boss onto a sketch point,
//! and moves an existing one from Edit Feature. And the arrows of its sizes.

use std::f64::consts::PI;

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;
use crate::test_support::sizes::{self, edit, expect_volume, ok};

/// An 80 × 50 × 10 plate seen from the top,.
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

fn boss_position(h: &Harness) -> Vec3 {
    let f = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Boss { .. })).expect("a Boss was made");
    let FeatureKind::Boss { position, .. } = &f.kind else { panic!("a Boss: {:?}", f.kind) };
    position.0
}

#[test]
fn marker_drags_a_new_boss_onto_a_sketch_point() {
    let mut h = plate();
    h.app.run("sketch.create", json!({"plane": {"face": [40, 25, 10]}})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [60, 35], "radius": 1.5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.boss"})).unwrap();
    h.step(&json!({"click": {"world": [15, 12, 10]}})).unwrap();
    h.settle();
    assert!(position(&h).dist(Vec3::new(15.0, 12.0, 10.0)) < 0.5, "placed where clicked: {:?}", position(&h));
    assert!(h.at(&json!({"handle": "boss:position"})).is_ok(), "the marker is published");
    assert!(h.at(&json!({"handle": "boss:rotate"})).is_err(), "a round boss has no grip");

    h.step(&json!({"drag": [{"handle": "boss:position"}, {"world": [60, 35, 10]}], "steps": 12})).unwrap();
    h.settle();
    assert!(position(&h).dist(Vec3::new(60.0, 35.0, 10.0)) < 1e-6, "snapped to the circle's centre: {:?}", position(&h));

    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    assert!(boss_position(&h).dist(Vec3::new(60.0, 35.0, 10.0)) < 1e-6, "the Boss took the dragged place: {:?}", boss_position(&h));
}

#[test]
fn marker_moves_a_boss_from_edit_feature() {
    let mut h = plate();
    let made = h.app.run("plastic.boss", json!({"position": [20, 20, 10], "diameter": 6, "height": 8})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    h.step(&json!({"drag": [{"handle": "boss:position"}, {"world": [55, 30, 10]}], "steps": 12})).unwrap();
    h.settle();
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    assert!(boss_position(&h).dist(Vec3::new(55.0, 30.0, 10.0)) < 0.5, "the Boss moved: {:?}", boss_position(&h));
    h.step(&json!({"expect": {"errors": 0, "bodies": 1}})).unwrap();
}

/// The middle of [`plate`]'s top.
const MIDDLE: Vec3 = Vec3::new(40.0, 25.0, 10.0);

/// The Boss window on the middle of the plate seen from the home view, 40 mm of it about as high
/// as the window: Ø 8 × 10 mm with a hole of `hole`.
fn standing(hole: &str) -> Harness {
    let mut h = plate();
    h.app.preferences.placement_handles = false;
    open(&mut h, "8 mm", hole);
    h
}

/// A new Boss window on the middle of the plate.
fn open(h: &mut Harness, wide: &str, hole: &str) {
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.call("ui.camera", json!({"target": [40, 25, 14], "distance": 70}));
    h.settle();
    h.step(&json!({"start": "plastic.boss"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    assert!(position(h).dist(MIDDLE) < 0.3, "in the middle of the plate: {:?}", position(h));
    sizes::set(h, "diameter", wide);
    sizes::set(h, "hole_diameter", hole);
}

/// The way the side of a round boss goes: to the right of the view.
fn right(h: &Harness) -> Vec3 {
    h.app.cam.basis().0
}

/// What a post of the diameter `wide` and 10 mm adds, and a hole in it of `hole` by `deep` takes.
fn post(wide: f64, hole: f64, deep: f64) -> f64 {
    PLATE + 0.25 * PI * (wide * wide * 10.0 - hole * hole * deep)
}

const PLATE: f64 = 80.0 * 50.0 * 10.0;

/// The side 1 mm outwards is 2 mm of the diameter (#41267), in a new boss and in Edit Feature. Esc
/// while it is pulled brings the diameter back, and one Undo takes the boss away.
#[test]
fn pulling_the_side_of_a_boss_changes_its_diameter_by_twice_the_way() {
    let mut h = standing("");
    assert_eq!(sizes::shown(&mut h), ["diameter"], "no hole, no arrows of one");
    let out = right(&h);
    sizes::pull_and_escape(&mut h, "diameter", MIDDLE, out);
    ok(&mut h);
    expect_volume(&mut h, PLATE + 502.65);
    edit(&mut h);
    assert_eq!(sizes::shown(&mut h), ["diameter"]);
    sizes::pull_and_escape(&mut h, "diameter", MIDDLE, out);
    sizes::pull(&mut h, "diameter", MIDDLE, out);
    assert_eq!(sizes::text(&h, "diameter"), "10 mm");
    ok(&mut h);
    expect_volume(&mut h, PLATE + 785.40);
    h.app.run("edit.undo", json!({})).unwrap();
    expect_volume(&mut h, PLATE + 502.65);

    let mut h = standing("");
    sizes::pull(&mut h, "diameter", MIDDLE, out);
    assert_eq!(sizes::text(&h, "diameter"), "10 mm");
    // Undo in the window takes back the pull.
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.settle();
    assert_eq!(sizes::text(&h, "diameter"), "8 mm");
    sizes::pull(&mut h, "diameter", MIDDLE, out);
    ok(&mut h);
    expect_volume(&mut h, PLATE + 785.40);
    h.app.run("edit.undo", json!({})).unwrap();
    expect_volume(&mut h, PLATE);
}

/// The hole's wall and its bottom are pulled as those of the Hole tool. A depth left empty goes down
/// to the face and stays empty until its own arrow is pulled. Neither goes through the post's wall.
#[test]
fn pulling_the_hole_of_a_boss_leaves_an_empty_depth_empty_until_its_own_pull() {
    let mut h = standing("3 mm");
    let (out, up) = (right(&h), Vec3::new(0.0, 0.0, 1.0));
    assert_eq!(sizes::shown(&mut h), ["diameter", "hole_depth", "hole_diameter"]);
    // The hole's wall is on the other side of the axis.
    sizes::pull_and_escape(&mut h, "hole_diameter", MIDDLE, out * -0.5);
    sizes::pull(&mut h, "hole_diameter", MIDDLE, out * -0.5);
    sizes::pull(&mut h, "diameter", MIDDLE, out);
    let texts = |h: &Harness| ["diameter", "hole_diameter", "hole_depth"].map(|key| sizes::text(h, key));
    assert_eq!(texts(&h), ["10 mm", "4 mm", ""]);
    ok(&mut h);
    expect_volume(&mut h, post(10.0, 4.0, 10.0));
    edit(&mut h);
    assert_eq!(texts(&h), ["10 mm", "4 mm", ""]);
    sizes::pull_and_escape(&mut h, "hole_depth", MIDDLE, up * 4.0);
    sizes::pull(&mut h, "hole_depth", MIDDLE, up * 4.0);
    assert_eq!(texts(&h), ["10 mm", "4 mm", "6 mm"]);
    ok(&mut h);
    expect_volume(&mut h, post(10.0, 4.0, 6.0));
    edit(&mut h);
    // The hole stops inside the wall, the wall outside the hole.
    sizes::pull(&mut h, "hole_diameter", MIDDLE, out * -9.0);
    let d = h.app.dialog.as_ref().expect("the Boss window");
    let mm = |text: String| text.trim_end_matches(" mm").parse::<f64>().unwrap();
    let hole = mm(sizes::text(&h, "hole_diameter"));
    assert!((9.0..10.0).contains(&hole), "{hole}: {:?}", d.error);
    sizes::pull(&mut h, "diameter", MIDDLE, out * -4.0);
    let wide = mm(sizes::text(&h, "diameter"));
    assert!(wide > hole && wide <= 10.0, "{wide} over {hole}");
    ok(&mut h);
    expect_volume(&mut h, post(wide, hole, 6.0));
}

/// Seen near, every arrow of a boss with a hole is in reach in a large and in a small window. From
/// far away the ones that would meet give way to the value with the keyboard, or else to Height.
#[test]
fn every_arrow_of_a_boss_is_in_reach_in_a_small_window() {
    let mut h = standing("3 mm");
    h.call("ui.camera", json!({"target": [40, 25, 14], "distance": 45}));
    let out = right(&h);
    sizes::expect_in_reach(&mut h, &["diameter", "hole_diameter", "hole_depth"], |h| {
        sizes::pull_and_escape(h, "diameter", MIDDLE, out);
        sizes::pull_and_escape(h, "hole_diameter", MIDDLE, out * -0.5);
        sizes::pull_and_escape(h, "hole_depth", MIDDLE, Vec3::new(0.0, 0.0, 2.0));
    });
    h.call("ui.camera", json!({"target": [40, 25, 14], "distance": 900}));
    h.settle();
    let far = sizes::shown(&mut h);
    assert!(far.len() < 3, "{far:?}");
    h.step(&json!({"click": {"handle": "dialog:Hole Diameter"}})).unwrap();
    h.settle();
    assert!(sizes::shown(&mut h).contains(&"hole_diameter".to_string()), "{:?}", sizes::shown(&mut h));
    h.call("ui.camera", json!({"target": [40, 25, 14], "distance": 45}));
    h.settle();
    assert_eq!(sizes::shown(&mut h).len(), 3, "back once near");
}

/// A diameter that is a parameter's name: the pull changes the parameter with OK and the boss keeps
/// the name, standing on the face the parameter moves. A formula has no arrow.
#[test]
fn pulling_a_boss_sized_by_a_parameter_changes_the_parameter() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "post", "expression": "8 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 80, "width": 50, "height": "post + 2 mm"})).unwrap();
    open(&mut h, "post", "");
    let out = right(&h);
    let post = |h: &Harness| h.app.session.doc.param("post").map(|p| sizes::short(&p.expr)).unwrap_or_default();
    sizes::set(&mut h, "diameter", "post + 1 mm");
    assert!(sizes::shown(&mut h).is_empty(), "a formula");
    sizes::set(&mut h, "diameter", "post");
    sizes::pull_and_escape(&mut h, "diameter", MIDDLE, out);
    let volume = |wide: f64| 4000.0 * (wide + 2.0) + 2.5 * PI * wide * wide;
    let named = |h: &Harness| match h.app.session.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::Boss { diameter, position, .. }) => (diameter.to_string(), position.0.z),
        other => panic!("a boss: {other:?}"),
    };
    // Out in a new boss, and back in Edit Feature.
    for (by, wide) in [(1.0, 10.0), (-1.0, 8.0)] {
        sizes::pull(&mut h, "diameter", MIDDLE, out * by);
        assert_eq!(sizes::text(&h, "diameter"), format!("post = {wide} mm"));
        assert_ne!(post(&h), format!("{wide} mm"), "not before OK");
        assert_eq!(h.app.preview.error, None);
        ok(&mut h);
        assert_eq!(post(&h), format!("{wide} mm"));
        assert_eq!(named(&h).0, "post");
        assert!((named(&h).1 - wide - 2.0).abs() < 1e-9, "on the face: {:?}", named(&h));
        expect_volume(&mut h, volume(wide));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_ne!(post(&h), format!("{wide} mm"), "one Undo takes back both");
        h.app.run("edit.redo", json!({})).unwrap();
        h.settle();
        edit(&mut h);
    }
}
