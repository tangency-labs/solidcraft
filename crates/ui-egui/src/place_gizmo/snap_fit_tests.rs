//! The Snap Fit handles: the marker drags the arm onto a sketch
//! point (#3423), the grip points the catch and the Catch Direction combo follows.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::dialogs_plastic::{Pl, hook_dirs};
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

fn hook(h: &Harness) -> usize {
    match &h.app.dialog.as_ref().expect("a dialog is open").kind {
        Kind::Plastic(Pl::SnapFit { hook, .. }) => *hook,
        other => panic!("a Snap Fit dialog, not {other:?}"),
    }
}

#[test]
fn marker_drags_the_snap_fit_onto_a_sketch_point_and_the_grip_points_the_catch() {
    let mut h = plate();
    h.call("ui.camera", json!({"target":[40,25,5],"distance":175}));
    h.app.run("sketch.create", json!({"plane": {"face": [40, 25, 10]}})).unwrap();
    h.app.run("sketch.point", json!({"point": [50, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.snap_fit"})).unwrap();
    h.step(&json!({"click": {"world": [15, 12, 10]}})).unwrap();
    h.settle();
    h.step(&json!({"drag": [{"handle": "snap_fit:position"}, {"world": [50, 30, 10]}], "steps": 12})).unwrap();
    h.settle();
    assert!(position(&h).dist(Vec3::new(50.0, 30.0, 10.0)) < 1e-6, "snapped to the sketch point: {:?}", position(&h));

    // Turn the grip a quarter about the marker on screen: the catch takes the next direction.
    let before = hook(&h);
    let ball = h.at(&json!({"handle": "snap_fit:position"})).unwrap();
    let grip = h.at(&json!({"handle": "snap_fit:rotate"})).unwrap();
    let (dx, dy) = (grip[0] - ball[0], grip[1] - ball[1]);
    assert!(dx.det_hypot(dy) > 20.0, "the grip stands off the marker: {grip:?} {ball:?}");
    h.step(&json!({"drag": [grip, [ball[0] - dy, ball[1] + dx]], "steps": 16})).unwrap();
    h.settle();
    let after = hook(&h);
    assert_ne!(after, before, "the catch turned");
    let n = Vec3::new(0.0, 0.0, 1.0);
    let (b, a) = (hook_dirs(n)[before].1, hook_dirs(n)[after].1);
    assert!(a.dot(b).abs() < 1e-9, "a quarter turn: {b:?} -> {a:?}");

    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    let f = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::SnapFit { .. })).expect("a Snap Fit was made");
    let FeatureKind::SnapFit { position, hook, .. } = &f.kind else { panic!("a Snap Fit: {:?}", f.kind) };
    assert!(position.0.dist(Vec3::new(50.0, 30.0, 10.0)) < 1e-6, "the place: {:?}", position.0);
    assert!(hook.0.dist(a) < 1e-9, "the catch direction: {:?}", hook.0);
    h.step(&json!({"expect": {"errors": 0, "bodies": 1}})).unwrap();
}

/// Edit Feature on a snap fit whose catch points none of the four ways the combo lists: the grip
/// shows the feature's own catch, which OK keeps, not the first listed direction.
#[test]
fn grip_shows_a_catch_the_combo_does_not_list_on_edit_feature() {
    let mut h = plate();
    h.call("ui.camera", json!({"target":[40,25,5],"distance":175}));
    let made = h
        .app
        .run(
            "plastic.snap_fit",
            json!({"position": [40, 25, 10], "hook": [1, 1, 0], "length": 8, "thickness": 1.5, "width": 4, "catch_depth": 1, "catch_length": 2}),
        )
        .unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let ball = h.at(&json!({"handle": "snap_fit:position"})).unwrap();
    let grip = h.at(&json!({"handle": "snap_fit:rotate"})).unwrap();
    let (dx, dy) = (grip[0] - ball[0], grip[1] - ball[1]);
    assert!(dx.det_hypot(dy) > 20.0, "the grip stands off the marker: {grip:?} {ball:?}");
    assert!((dx.abs() - dy.abs()).abs() < 0.05 * dx.det_hypot(dy), "the grip points the diagonal catch: {dx} {dy}");
}

/// The middle of [`plate`]'s top.
const MIDDLE: Vec3 = Vec3::new(40.0, 25.0, 10.0);

const PLATE: f64 = 80.0 * 50.0 * 10.0;

/// The sizes beside the Length, in the order the tests write them.
const SIZES: [&str; 4] = ["thickness", "width", "catch_depth", "catch_length"];

/// The Snap Fit window on the middle of the plate, near enough for all its arrows: an arm 12 long,
/// 2 thick and 6 wide with a catch 1 deep and 3 long.
fn standing() -> Harness {
    let mut h = plate();
    h.app.preferences.placement_handles = false;
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.snap_fit"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    assert!(position(&h).dist(MIDDLE) < 0.3, "in the middle of the plate: {:?}", position(&h));
    let Some(Kind::Plastic(Pl::SnapFit { length, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a Snap Fit window") };
    *length = "12 mm".into();
    for (key, text) in SIZES.into_iter().zip(["2 mm", "6 mm", "1 mm", "3 mm"]) {
        sizes::set(&mut h, key, text);
    }
    near(&mut h);
    h
}

fn near(h: &mut Harness) {
    h.call("ui.camera", json!({"target": [40, 25, 17], "distance": 45}));
    h.settle();
}

fn texts(h: &Harness) -> [String; 4] {
    SIZES.map(|key| sizes::text(h, key))
}

/// The way the open window's catch points.
fn catch(h: &Harness) -> Vec3 {
    super::catch(h.app.dialog.as_ref().expect("a Snap Fit window"), Vec3::Z).expect("a catch")
}

/// The arm and its catch, a wedge.
fn arm(thickness: f64, width: f64, depth: f64, long: f64) -> f64 {
    PLATE + width * (12.0 * thickness + 0.5 * depth * long)
}

/// The back and the side of the arm, and the point and the underside of its catch, are pulled each
/// alone (#41267), in a new snap fit and in Edit Feature, whichever way the catch points.
#[test]
fn pulling_an_arrow_of_a_snap_fit_changes_its_size_alone() {
    let was = ["2 mm", "6 mm", "1 mm", "3 mm"];
    let mut new = standing();
    let mut old = standing();
    ok(&mut old);
    expect_volume(&mut old, arm(2.0, 6.0, 1.0, 3.0));
    edit(&mut old);
    near(&mut old);
    for h in [&mut new, &mut old] {
        assert_eq!(sizes::shown(h), ["catch_depth", "catch_length", "thickness", "width"]);
        for turn in 0..4 {
            let Some(Kind::Plastic(Pl::SnapFit { hook, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a Snap Fit window") };
            *hook = turn;
            h.settle();
            let to = catch(h);
            assert!(to.dist(hook_dirs(Vec3::Z)[turn].1) < 1e-9);
            // Towards the catch it is the depth that grows, away from it the thickness.
            for (key, by, now) in [("catch_depth", to, "2 mm"), ("thickness", to * -1.0, "3 mm")] {
                if !sizes::shown(h).contains(&key.to_string()) {
                    continue; // It points at the viewer.
                }
                let at = SIZES.iter().position(|x| *x == key).unwrap();
                sizes::pull_and_escape(h, key, MIDDLE, by);
                sizes::pull(h, key, MIDDLE, by);
                let mut want = was;
                want[at] = now;
                assert_eq!(texts(h), want, "{key} with the catch {to:?}");
                sizes::set(h, key, was[at]);
            }
        }
    }

    let mut h = standing();
    let (to, across) = (catch(&h), Vec3::Z.cross(catch(&h)));
    // Half a millimetre is a step of the view near the catch.
    h.call("ui.camera", json!({"target": [40, 25, 20.5], "distance": 14}));
    h.settle();
    sizes::pull(&mut h, "catch_depth", MIDDLE + Vec3::Z * 10.5, to * 0.5);
    assert_eq!(texts(&h), ["2 mm", "6 mm", "1.5 mm", "3 mm"], "the arm as it was");
    ok(&mut h);
    expect_volume(&mut h, arm(2.0, 6.0, 1.5, 3.0));
    edit(&mut h);
    near(&mut h);
    // The width is centred, and the catch grows down the arm.
    sizes::pull_and_escape(&mut h, "width", MIDDLE, across);
    sizes::pull(&mut h, "width", MIDDLE, across);
    sizes::pull_and_escape(&mut h, "catch_length", MIDDLE, Vec3::Z * -1.0);
    sizes::pull(&mut h, "catch_length", MIDDLE, Vec3::Z * -1.0);
    sizes::pull(&mut h, "thickness", MIDDLE, to * -1.0);
    assert_eq!(texts(&h), ["3 mm", "8 mm", "1.5 mm", "4 mm"]);
    ok(&mut h);
    expect_volume(&mut h, arm(3.0, 8.0, 1.5, 4.0));
    h.app.run("edit.undo", json!({})).unwrap();
    expect_volume(&mut h, arm(2.0, 6.0, 1.5, 3.0));
    h.app.run("edit.undo", json!({})).unwrap();
    expect_volume(&mut h, PLATE);
}

/// Seen near, every arrow of a snap fit is in reach in a large and in a small window. From so far
/// that two meet, along the diagonal of the arm, Width and Catch Length are gone unless one of them
/// has the keyboard, and both are back once the view is near again.
#[test]
fn the_width_and_the_catch_length_of_a_snap_fit_give_way_from_afar() {
    let mut h = standing();
    let (to, across) = (catch(&h), Vec3::Z.cross(catch(&h)));
    sizes::expect_in_reach(&mut h, &SIZES, |h| {
        for (key, by) in SIZES.into_iter().zip([to * -1.0, across, to, Vec3::Z * -1.0]) {
            sizes::pull_and_escape(h, key, MIDDLE, by);
        }
    });
    let diagonal = |h: &mut Harness, distance: f64| {
        h.call("ui.camera", json!({"target": [40, 25, 17], "distance": distance, "yaw": std::f64::consts::FRAC_PI_4, "pitch": 0.1}));
        h.settle();
    };
    diagonal(&mut h, 600.0);
    // The size pulled last has the keyboard in its box, until another field takes it.
    assert_eq!(sizes::shown(&mut h), ["catch_depth", "catch_length", "thickness"]);
    h.step(&json!({"click": {"handle": "dialog:Length"}})).unwrap();
    h.settle();
    assert_eq!(sizes::shown(&mut h), ["catch_depth", "thickness"]);
    h.step(&json!({"click": {"handle": "dialog:Width"}})).unwrap();
    h.settle();
    let wanted = sizes::shown(&mut h);
    assert!(wanted.contains(&"width".into()) && wanted.len() == 2, "the one it would lie on gives way: {wanted:?}");
    diagonal(&mut h, 45.0);
    assert_eq!(sizes::shown(&mut h).len(), 4);
}
