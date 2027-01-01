//! The hole markers (#6818): one per placed hole, each the shared marker with its press area and
//! its grab offset; a click on one takes the hole out; the depth arrow stands clear of them.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::scenario::{Harness, handle_at};

/// A 40 × 30 × 20 block and a second one beside it, seen from the top, with holes moving (and
/// not snapping, so a place is exactly where it is let go).
fn blocks() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    crate::prefs::set(&mut h.app, &json!({"hole_moves": true})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 20, "corner": [50, 0, 0], "body_name": "Other"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h
}

/// Where a world point is on screen.
fn screen(h: &mut Harness, p: Vec3) -> [f64; 2] {
    h.at(&json!({"world": [p.x, p.y, p.z]})).unwrap()
}

/// The face places the open dialog holds.
fn places(h: &Harness) -> Vec<Vec3> {
    let d = h.app.dialog.as_ref().expect("a dialog is open");
    d.inputs[0]
        .items
        .iter()
        .map(|x| match x {
            Sel::Face { point, .. } => *point,
            other => panic!("a face place, not {other:?}"),
        })
        .collect()
}

#[test]
fn a_press_off_the_centre_keeps_its_gap_and_the_hole_lands_short_of_the_pointer() {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let start = Vec3::new(10.0, 10.0, 20.0);
    let at = screen(&mut h, start);
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let c = handle_at("hole:0").expect("the placed hole has a marker");
    // Grabbed 6 pt right and 4 pt below the centre (7.2 pt off it, inside the marker's reach), and
    // let go with the pointer the same gap from `to`: the hole lands on `to`, not under the
    // pointer (about 0.9 mm off here) nor where the drag only started, a few points on.
    let to = Vec3::new(30.0, 20.0, 20.0);
    let ts = screen(&mut h, to);
    h.step(&json!({"drag": [[f64::from(c.x) + 6.0, f64::from(c.y) + 4.0], [ts[0] + 6.0, ts[1] + 4.0]], "steps": 12})).unwrap();
    h.settle();
    let p = places(&h);
    assert!(matches!(p.as_slice(), [p] if p.dist(to) < 0.3), "kept the gap: {p:?}");
}

#[test]
fn each_placed_hole_has_its_own_marker_and_a_drag_moves_only_its_hole() {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let first = Vec3::new(10.0, 10.0, 20.0);
    let second = Vec3::new(60.0, 15.0, 20.0);
    let at = screen(&mut h, first);
    h.step(&json!({"click": at})).unwrap();
    let at = screen(&mut h, second);
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert_eq!(places(&h).len(), 2, "{:?}", places(&h));
    let (Some(a), Some(b)) = (handle_at("hole:0"), handle_at("hole:1")) else { panic!("two markers") };
    assert!(a.distance(b) > 50.0, "one marker per hole: {a:?} {b:?}");
    assert!(handle_at("hole:2").is_none());
    // The second hole dragged across its block: the first stays.
    let to = Vec3::new(55.0, 25.0, 20.0);
    let ts = screen(&mut h, to);
    h.step(&json!({"drag": [{"handle": "hole:1"}, ts], "steps": 12})).unwrap();
    h.settle();
    let p = places(&h);
    assert!(matches!(p.as_slice(), [a, b] if a.dist(first) < 1e-4 && b.dist(to) < 0.3), "{p:?}");
}

#[test]
fn where_two_markers_overlap_the_nearer_one_takes_the_press() {
    // Two blocks 1 mm apart, a hole near each one's facing edge, 3 mm apart: their markers'
    // reaches overlap between them (a face holds one hole, so they are on two faces).
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    crate::prefs::set(&mut h.app, &json!({"hole_moves": true})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 20, "corner": [41, 0, 0], "body_name": "Other"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    // The second 1 mm lower: level with the first, its click lands on the first hole's depth box.
    for p in [Vec3::new(39.0, 10.0, 20.0), Vec3::new(42.0, 9.0, 20.0)] {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
    }
    let before = places(&h);
    assert_eq!(before.len(), 2, "{before:?}");
    let (Some(a), Some(b)) = (handle_at("hole:0"), handle_at("hole:1")) else { panic!("two markers") };
    // The press below lies a third of the way along: inside the second marker's 18 pt reach too.
    assert!(a.distance(b) * 2.0 / 3.0 < 18.0, "the press is inside both reaches: {a:?} {b:?}");
    // Pressed a third of the way from the first to the second (inside both reaches) and dragged
    // down: the first moves, the second stays.
    let press = [f64::from(a.x + (b.x - a.x) / 3.0), f64::from(a.y + (b.y - a.y) / 3.0)];
    h.step(&json!({"drag": [press, [press[0], press[1] + 30.0]], "steps": 12})).unwrap();
    h.settle();
    let p = places(&h);
    assert!(matches!(p.as_slice(), [x, y] if x.dist(before[0]) > 1.0 && y.dist(before[1]) < 1e-4), "the nearer marker moved: {before:?} -> {p:?}");
}

#[test]
fn a_click_within_the_markers_reach_takes_the_hole_out() {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    // A hole narrower than the click's 14 pt: a pick there that missed the marker would move the
    // hole (a pick within the hole's radius takes it out too), so only the marker takes it out.
    if let Some(crate::dialogs::Kind::Hole { diameter, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *diameter = "0.5 mm".into();
    }
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let c = handle_at("hole:0").expect("a marker");
    // 14 pt from the centre: on the marker's arm, past the old handle's 9 pt.
    h.step(&json!({"click": [f64::from(c.x) + 14.0, f64::from(c.y)]})).unwrap();
    h.frames(2);
    assert!(places(&h).is_empty(), "{:?}", places(&h));
    assert!(handle_at("hole:0").is_none(), "no hole, no marker");
}

#[test]
fn with_several_holes_on_a_face_each_has_a_marker_that_drags_or_takes_out_only_its_hole() {
    // Several holes on one face (#12480): three picks on the one top face are three holes, each
    // with its own marker. A drag moves its hole across the face the others are on; a click on the
    // marker's arm takes that hole out (a hole narrower than the click's 14 pt, so a pick there
    // that missed the marker would add a hole instead).
    let mut h = blocks();
    crate::prefs::set(&mut h.app, &json!({"hole_several": true})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    if let Some(crate::dialogs::Kind::Hole { diameter, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *diameter = "0.5 mm".into();
    }
    let spots = [Vec3::new(8.0, 8.0, 20.0), Vec3::new(20.0, 22.0, 20.0), Vec3::new(32.0, 8.0, 20.0)];
    for p in spots {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
    }
    let near = |got: &[Vec3], want: &[Vec3]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.dist(*w) < 0.2);
    assert!(near(&places(&h), &spots), "three holes on the one face: {:?}", places(&h));
    assert!(handle_at("hole:2").is_some() && handle_at("hole:3").is_none(), "a marker per hole");
    // The middle hole dragged to another spot on the same face: the other two stay.
    let moved = Vec3::new(20.0, 12.0, 20.0);
    let ts = screen(&mut h, moved);
    h.step(&json!({"drag": [{"handle": "hole:1"}, ts], "steps": 12})).unwrap();
    h.settle();
    assert!(near(&places(&h), &[spots[0], moved, spots[2]]), "only the dragged hole moved: {:?}", places(&h));
    // The first marker's arm clicked: that hole goes, the moved one and the last stay.
    h.frames(2);
    let c = handle_at("hole:0").expect("the first hole's marker");
    h.step(&json!({"click": [f64::from(c.x) + 14.0, f64::from(c.y)]})).unwrap();
    h.frames(2);
    assert!(near(&places(&h), &[moved, spots[2]]), "only the clicked hole went: {:?}", places(&h));
    assert!(handle_at("hole:1").is_some() && handle_at("hole:2").is_none(), "{:?}", places(&h));
}

#[test]
fn the_depth_arrow_stands_clear_of_the_marker_only_while_holes_move() {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let d = h.app.dialog.clone().expect("a dialog");
    assert!(crate::place_gizmo::arrow_clearance(&h.app, &d) > 0.0, "the arrow starts past the marker");
    crate::prefs::set(&mut h.app, &json!({"hole_moves": false})).unwrap();
    assert_eq!(crate::place_gizmo::arrow_clearance(&h.app, &d), 0.0, "no marker, no clearance");
}

#[test]
fn the_markers_follow_the_holes_own_setting_not_the_shared_one() {
    let mut h = blocks();
    crate::prefs::set(&mut h.app, &json!({"hole_moves": false, "placement_handles": true})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert_eq!(places(&h).len(), 1);
    assert!(handle_at("hole:0").is_none(), "Placement handles alone show no hole marker");
    crate::prefs::set(&mut h.app, &json!({"hole_moves": true, "placement_handles": false})).unwrap();
    h.frames(2);
    assert!(handle_at("hole:0").is_some(), "Move holes by clicking or dragging alone shows it");
}

#[test]
fn a_hole_whose_face_is_gone_keeps_its_marker_through_the_restored_direction() {
    // Edit Feature restores a hole whose face no longer resolves as a bare place with the
    // `direction` it had (dialogs.rs); the marker stands there all the same.
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert!(handle_at("hole:0").is_some());
    {
        let d = h.app.dialog.as_mut().expect("a dialog");
        d.inputs[0].items = vec![Sel::Face { body: String::new(), index: 0, point: Vec3::new(10.0, 10.0, 20.0) }];
        d.extra.insert("direction".into(), crate::place_gizmo::pt(Vec3::new(0.0, 0.0, 1.0)));
    }
    h.frames(2);
    assert!(handle_at("hole:0").is_some(), "the marker stays with the place");
    let d = h.app.dialog.as_mut().expect("a dialog");
    d.extra.remove("direction");
    h.frames(2);
    assert!(handle_at("hole:0").is_none(), "no face and no direction: nowhere to stand");
}

#[test]
fn a_hole_on_a_curved_face_has_a_marker_standing_out_of_the_face() {
    // A 20 mm round bar standing on XY, seen from the front: its side has no plane and a new
    // dialog no stored direction, so the marker takes the face's normal where the hole is.
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    crate::prefs::set(&mut h.app, &json!({"hole_moves": true})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(0.0, -10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert_eq!(places(&h).len(), 1, "the hole is placed on the bar's side");
    assert!(handle_at("hole:0").is_some(), "the hole on the curved face has its marker");
    let d = h.app.dialog.clone().expect("a dialog");
    let p = super::places(&h.app, &d);
    assert!(matches!(p.as_slice(), [pl] if pl.n.dot(Vec3::new(0.0, -1.0, 0.0)) > 0.9), "out of the face, radially");
    // Edit Feature stores the direction the hole had; the face, while it is there, still wins.
    h.app.dialog.as_mut().expect("a dialog").extra.insert("direction".into(), crate::place_gizmo::pt(Vec3::new(0.0, 0.0, 1.0)));
    let d = h.app.dialog.clone().expect("a dialog");
    let p = super::places(&h.app, &d);
    assert!(matches!(p.as_slice(), [pl] if pl.n.dot(Vec3::new(0.0, -1.0, 0.0)) > 0.9), "the face's normal before a stored direction");
}

/// The open Hole dialog's reference distances, as typed.
fn distances(h: &Harness) -> [String; 2] {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Hole { opts, .. }) => opts.refs.distance.clone(),
        _ => panic!("the hole dialog is open"),
    }
}

/// Reference distance `k` as a length (mm); a measured one carries floating-point noise in its text.
fn distance(h: &Harness, k: usize) -> f64 {
    h.app.session.doc.eval(&distances(h)[k], solidcraft_engine::doc::expr::Kind::Length).unwrap_or(f64::NAN)
}

/// A hole at (10, 10) on the first block's top, held by the block's left edge (x = 0) at 10 mm.
fn held_by_the_left_edge() -> Harness {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 15.0, 20.0));
    h.step(&json!({"click": left})).unwrap();
    h.settle();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(Vec3::new(10.0, 10.0, 20.0)) < 0.3), "{:?}", places(&h));
    assert!((distance(&h, 0) - 10.0).abs() < 1e-6, "measured from the pick: {:?}", distances(&h));
    h
}

#[test]
fn one_reference_edge_holds_the_hole_to_a_line_the_marker_drags_along() {
    let mut h = held_by_the_left_edge();
    // The next reference input is the active one now; the marker still moves the hole.
    assert!(handle_at("hole:0").is_some(), "the held hole keeps its marker");
    let to = screen(&mut h, Vec3::new(25.0, 22.0, 20.0));
    h.step(&json!({"drag": [{"handle": "hole:0"}, to], "steps": 12})).unwrap();
    h.settle();
    let p = places(&h);
    assert!(matches!(p.as_slice(), [p] if (p.x - 10.0).abs() < 1e-6 && (p.y - 22.0).abs() < 0.3), "along the edge, 10 mm from it: {p:?}");
    assert!((distance(&h, 0) - 10.0).abs() < 1e-6, "the distance is kept, not measured again: {:?}", distances(&h));
}

#[test]
fn a_typed_distance_survives_a_drag_along_the_edge() {
    let mut h = held_by_the_left_edge();
    h.step(&json!({"click": {"handle": "dialog:Distance 1"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "12"})).unwrap();
    h.frames(3);
    assert!(matches!(places(&h).as_slice(), [p] if (p.x - 12.0).abs() < 1e-6), "typed: the hole goes to 12 mm: {:?}", places(&h));
    let to = screen(&mut h, Vec3::new(30.0, 24.0, 20.0));
    h.step(&json!({"drag": [{"handle": "hole:0"}, to], "steps": 12})).unwrap();
    h.settle();
    assert_eq!(distances(&h)[0].trim(), "12", "the typed text is left alone by the drag");
    assert!(matches!(places(&h).as_slice(), [p] if (p.x - 12.0).abs() < 1e-6 && (p.y - 24.0).abs() < 0.3), "{:?}", places(&h));
}

#[test]
fn a_measured_distance_finer_than_its_field_survives_a_drag_along_the_edge() {
    let mut h = held_by_the_left_edge();
    // A place a few micrometres off the whole millimetre: the field shows 10.00 mm, the model
    // keeps the measured value.
    if let Some(Sel::Face { point, .. }) = h.app.dialog.as_mut().and_then(|d| d.inputs.first_mut()).and_then(|i| i.items.first_mut()) {
        *point = Vec3::new(10.0034, 10.0, 20.0);
    }
    h.frames(2);
    assert_eq!(distances(&h)[0], "10.00 mm");
    let to = screen(&mut h, Vec3::new(25.0, 22.0, 20.0));
    h.step(&json!({"drag": [{"handle": "hole:0"}, to], "steps": 12})).unwrap();
    h.settle();
    assert!(
        matches!(places(&h).as_slice(), [p] if (p.x - 10.0034).abs() < 1e-6 && (p.y - 22.0).abs() < 0.3),
        "the measured distance, not the shown one: {:?}",
        places(&h)
    );
}

#[test]
fn a_design_change_frees_a_held_hole_whose_edge_is_gone_in_the_same_frame() {
    let mut h = held_by_the_left_edge();
    assert!(matches!(crate::hole_refs::freedom(&h.app.session, h.app.dialog.as_ref().expect("a dialog"), 0), crate::place_gizmo::Freedom::Line(_)));
    // Cut the block's left 5 mm away while the dialog is open: the reference edge is gone.
    h.app.run("solid.box", json!({"length": 5, "width": 40, "height": 30, "corner": [-1, -5, -5], "operation": "cut"})).unwrap();
    let d = h.app.dialog.as_ref().expect("the dialog stays open");
    assert!(matches!(crate::hole_refs::freedom(&h.app.session, d, 0), crate::place_gizmo::Freedom::Plane), "no edge to hold the hole to any more");
}

#[test]
fn a_pick_elsewhere_on_the_face_keeps_a_held_hole_on_its_line() {
    let mut h = held_by_the_left_edge();
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.settle();
    let p = places(&h);
    assert!(matches!(p.as_slice(), [p] if (p.x - 10.0).abs() < 1e-6 && (p.y - 25.0).abs() < 0.3), "moved along the edge only: {p:?}");
}

/// A hole at (10, 5) on the first block's top, held by its left edge, the top an L: a notch out of
/// the back left corner, so along the edge from (30, 25) is the notch (the line x = 10 has no face
/// at y = 25). The Face input is active again.
fn held_on_an_l() -> Harness {
    let mut h = blocks();
    h.app.run("solid.box", json!({"length": 21, "width": 16, "height": 22, "corner": [-1, 15, -1], "operation": "cut"})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 5.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 7.0, 20.0));
    h.step(&json!({"click": left})).unwrap();
    h.settle();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(Vec3::new(10.0, 5.0, 20.0)) < 0.3), "{:?}", places(&h));
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    h
}

fn error(h: &Harness) -> Option<String> {
    h.app.dialog.as_ref().and_then(|d| d.error.clone())
}

/// On an L-shaped face the held hole's line can leave the face before the pick: the hole stays,
/// and the dialog says why (until the inputs change) instead of taking the pick without a word.
#[test]
fn a_pick_the_held_line_cannot_reach_says_why_and_leaves_the_hole() {
    let mut h = held_on_an_l();
    let before = places(&h);
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.settle();
    assert_eq!(places(&h), before, "the hole stays on its line");
    assert_eq!(error(&h).as_deref(), Some(crate::hole_place::HELD_OFF_ITS_LINE), "the dialog says why");
    // A refusal of the pick, not a failure: no red report, no Create Issue.
    h.frames(2);
    assert!(handle_at("dialog:create_issue").is_none(), "no Create Issue for the held line");
    let _japanese = solidcraft_ui_text::scope("ja");
    assert!(!solidcraft_ui_text::tr_label(crate::hole_place::HELD_OFF_ITS_LINE).is_ascii(), "the message reads in the user's language");
    drop(_japanese);
    // A typed distance changes what the dialog makes: the message gives way.
    h.step(&json!({"click": {"handle": "dialog:Distance 1"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "12"})).unwrap();
    h.frames(3);
    assert_eq!(error(&h), None, "a changed distance clears it");
}

/// The marker dragged where the held line cannot follow says the same.
#[test]
fn a_marker_drag_the_held_line_cannot_follow_says_why() {
    let mut h = held_on_an_l();
    let before = places(&h);
    let to = screen(&mut h, Vec3::new(30.0, 25.0, 20.0));
    h.step(&json!({"drag": [{"handle": "hole:0"}, to], "steps": 1})).unwrap();
    h.settle();
    assert_eq!(places(&h), before, "the hole stays on its line");
    assert_eq!(error(&h).as_deref(), Some(crate::hole_place::HELD_OFF_ITS_LINE), "the dialog says why");
}

/// A distance that does not evaluate is its own error: a pick does not blame the face for it.
#[test]
fn a_pick_with_an_unreadable_distance_does_not_blame_the_face() {
    let mut h = held_on_an_l();
    h.step(&json!({"click": {"handle": "dialog:Distance 1"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "nonsense"})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.settle();
    assert_ne!(error(&h).as_deref(), Some(crate::hole_place::HELD_OFF_ITS_LINE), "{:?}", error(&h));
}

#[test]
fn two_reference_edges_free_the_hole_again_and_a_drag_sets_both_distances() {
    let mut h = held_by_the_left_edge();
    h.step(&json!({"click": {"handle": "dialog:Reference 2"}})).unwrap();
    let front = screen(&mut h, Vec3::new(20.0, 0.0, 20.0));
    h.step(&json!({"click": front})).unwrap();
    h.settle();
    assert!((distance(&h, 1) - 10.0).abs() < 1e-4, "{:?}", distances(&h));
    let to = screen(&mut h, Vec3::new(25.0, 22.0, 20.0));
    h.step(&json!({"drag": [{"handle": "hole:0"}, to], "steps": 12})).unwrap();
    h.settle();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(Vec3::new(25.0, 22.0, 20.0)) < 0.3), "free again: {:?}", places(&h));
    assert!((distance(&h, 0) - 25.0).abs() < 0.3 && (distance(&h, 1) - 22.0).abs() < 0.3, "both distances follow: {:?}", distances(&h));
}

#[test]
fn a_second_hole_on_another_face_moves_freely_while_the_first_is_held_by_its_edge() {
    // The reference edges place the first hole only: a hole on the other block keeps its own
    // face and goes where it is dragged, not onto the first hole's line.
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let first = Vec3::new(10.0, 10.0, 20.0);
    let at = screen(&mut h, first);
    h.step(&json!({"click": at})).unwrap();
    let at = screen(&mut h, Vec3::new(60.0, 15.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 15.0, 20.0));
    h.step(&json!({"click": left})).unwrap();
    h.settle();
    assert!((distance(&h, 0) - 10.0).abs() < 1e-6, "measured for the first hole: {:?}", distances(&h));
    let to = Vec3::new(65.0, 25.0, 20.0);
    let ts = screen(&mut h, to);
    h.step(&json!({"drag": [{"handle": "hole:1"}, ts], "steps": 12})).unwrap();
    h.settle();
    let p = places(&h);
    assert!(matches!(p.as_slice(), [a, b] if a.dist(first) < 1e-4 && b.dist(to) < 0.3), "the second hole went where it was dragged: {p:?}");
    let d = h.app.dialog.as_ref().expect("a dialog is open");
    assert!(matches!(&d.inputs[0].items[1], Sel::Face { body, .. } if body == "Other"), "on its own block: {:?}", d.inputs[0].items);
    assert!((distance(&h, 0) - 10.0).abs() < 1e-6, "the first hole's distance is unchanged: {:?}", distances(&h));
}

#[test]
fn the_hole_after_one_taken_out_does_not_take_over_its_hover() {
    // A click takes out the first hole under the pointer; the second takes its index, not its
    // marker's state: its marker is not drawn hot on the click's frame (the press and hover are
    // the first one's) and does not fade from there after it.
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    let at = screen(&mut h, Vec3::new(60.0, 15.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let c = handle_at("hole:0").expect("the first hole's marker");
    h.step(&json!({"move": [f64::from(c.x), f64::from(c.y)]})).unwrap();
    h.frames(30);
    assert!(crate::scenario::count_of("hole:0:hot").is_some_and(|t| t > 0.99), "hovered: {:?}", crate::scenario::count_of("hole:0:hot"));
    // The click frame by frame: the press, then the release that takes the hole out.
    let button = |pressed| egui::Event::PointerButton { pos: c, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![button(true)]);
    h.frame_with(vec![button(false)]);
    let p = places(&h);
    assert!(matches!(p.as_slice(), [p] if p.dist(Vec3::new(60.0, 15.0, 20.0)) < 1e-4), "the first hole is out: {p:?}");
    assert_eq!(crate::scenario::count_of("hole:0:hot"), Some(0.0), "not given the click's hover");
    h.frames(1);
    assert_eq!(crate::scenario::count_of("hole:0:hot"), Some(0.0), "not fading from the hole taken out");
}

#[test]
fn a_held_marker_seen_end_on_leaves_the_pointer_to_the_view() {
    // Seen from the front, the left edge the hole is held by runs straight into the screen: the
    // marker is the dot alone and takes no press, so navigation is not kept from it either.
    let mut h = held_by_the_left_edge();
    h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
    h.settle();
    let c = handle_at("hole:0").expect("the held hole is still drawn");
    assert!(!crate::place_gizmo::contains_pointer(&h.app, c), "no press area, so the view keeps the pointer");
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let c = handle_at("hole:0").expect("the hole's marker");
    assert!(crate::place_gizmo::contains_pointer(&h.app, c), "seen from the top it drags along the edge again");
}

#[test]
fn over_a_hole_marker_the_cursor_is_move_and_select_other_yields_to_it() {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(10.0, 10.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let c = handle_at("hole:0").expect("a marker");
    let on = [f64::from(c.x) + 6.0, f64::from(c.y)];
    h.step(&json!({"move": on})).unwrap();
    h.frames(2);
    assert_eq!(h.output.cursor_icon, egui::CursorIcon::Move, "the move cursor, as over the other markers");
    // Without markers, a hold there lists what is under the pointer.
    crate::prefs::set(&mut h.app, &json!({"hole_moves": false})).unwrap();
    h.frames(2);
    h.step(&json!({"hold": on})).unwrap();
    h.frames(2);
    assert!(crate::select_other::is_open(&h.app), "no marker: Select Other opens there");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(places(&h).len(), 1, "{:?}", places(&h));
    // With the marker, the press is the marker's: no list, and its release is the marker's click.
    crate::prefs::set(&mut h.app, &json!({"hole_moves": true})).unwrap();
    h.frames(2);
    h.step(&json!({"hold": on})).unwrap();
    h.frames(2);
    assert!(!crate::select_other::is_open(&h.app), "Select Other yields to the marker");
    assert!(places(&h).is_empty(), "the marker took the press: {:?}", places(&h));
}

#[test]
fn the_dragged_footprint_is_the_holes_mouth() {
    let mut h = blocks();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let base = Vec3::new(10.0, 10.0, 20.0);
    let n = Vec3::new(0.0, 0.0, 1.0);
    let radius = |h: &Harness| {
        let d = h.app.dialog.as_ref().expect("a dialog is open");
        let pts = super::footprint(&h.app, d, base, n);
        assert!(!pts.is_empty());
        pts.iter().map(|p| p.dist(base)).fold(0.0, f64::max)
    };
    let set = |h: &mut Harness, k: usize| {
        if let Some(crate::dialogs::Kind::Hole { diameter, kind, cb_diameter, cs_diameter, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (*kind, *diameter, *cb_diameter, *cs_diameter) = (k, "4 mm".into(), "8 mm".into(), "12 mm".into());
        }
    };
    set(&mut h, 0);
    assert!((radius(&h) - 2.0).abs() < 1e-9, "a simple hole: the bore");
    set(&mut h, 1);
    assert!((radius(&h) - 4.0).abs() < 1e-9, "a counterbore: its diameter");
    set(&mut h, 2);
    assert!((radius(&h) - 6.0).abs() < 1e-9, "a countersink: its diameter");
    // A tapped hole has no Diameter field (the thread sets it): the bore is the tap drill.
    set(&mut h, 0);
    if let Some(crate::dialogs::Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (opts.tapped, opts.thread, opts.drill) = (true, "M5".into(), None);
    }
    assert!((radius(&h) - 2.1).abs() < 1e-9, "a tapped M5: its 4.2 mm tap drill, got {}", radius(&h));
}

// The sizes pulled in the model (#41261), on a plate of 40 × 40 × 10 mm.

/// The plate from above and the front right, and the Hole window with a hole through its middle
/// that `set` gives its sizes.
fn holed(set: impl FnOnce(&mut Kind)) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, MIDDLE);
    h.step(&json!({"click": at})).unwrap();
    let d = h.app.dialog.as_mut().expect("the Hole window");
    let Kind::Hole { diameter, opts, .. } = &mut d.kind else { panic!("a hole's window: {:?}", d.kind) };
    *diameter = "6 mm".into();
    opts.all = true;
    set(&mut d.kind);
    h.settle();
    let place = places(&h);
    assert!(matches!(place.as_slice(), [p] if p.dist(MIDDLE) < 0.3), "in the middle of the plate: {place:?}");
    h
}

const MIDDLE: Vec3 = Vec3::new(20.0, 20.0, 10.0);

/// A value without the zeros a pull writes behind the point: `10.00 mm` is `10 mm`.
fn short(text: &str) -> String {
    match text.rsplit_once(' ') {
        Some((number, unit)) if number.contains('.') => format!("{} {unit}", number.trim_end_matches('0').trim_end_matches('.')),
        _ => text.to_string(),
    }
}

/// The text of the size `key` in the open Hole window, [`short`].
fn size(h: &mut Harness, key: &str) -> String {
    let d = h.app.dialog.as_ref().expect("the Hole window");
    short(super::sizes::text(&d.kind, key).unwrap_or_else(|| panic!("no field {key}")))
}

fn through_all(h: &Harness) -> bool {
    matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Hole { opts, .. }) if opts.all)
}

/// The size handles drawn in the last frame, by name.
fn handles(h: &mut Harness) -> Vec<String> {
    // The names are the last frame's of any window, and a test may have two.
    h.frames(1);
    let r = h.call("ui.handles", json!({"prefix": "size:"}));
    let mut names: Vec<String> =
        r["result"].as_array().into_iter().flatten().filter_map(|x| Some(x["name"].as_str()?.strip_prefix("size:")?.to_string())).collect();
    names.sort();
    names
}

/// The grip of `key`, and the screen point that pulls it as far as `by` goes in the model.
fn pull_points(h: &mut Harness, key: &str, by: Vec3) -> ([f64; 2], [f64; 2]) {
    let tip = h.at(&json!({"handle": format!("size:{key}")})).unwrap_or_else(|e| panic!("the {key} arrow: {e}"));
    let (from, to) = (screen(h, MIDDLE), screen(h, MIDDLE + by));
    (tip, [tip[0] + to[0] - from[0], tip[1] + to[1] - from[1]])
}

fn pull(h: &mut Harness, key: &str, by: Vec3) {
    let (from, to) = pull_points(h, key, by);
    h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
    h.settle();
}

/// The way the wall of the bore goes: to the right of the view.
fn right(h: &Harness) -> Vec3 {
    h.app.cam.basis().0
}

fn ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the window: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

/// Edit Feature on the last feature.
fn edit(h: &mut Harness) {
    let name = h.app.session.doc.features.last().expect("a feature").name.clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
}

fn volume(h: &mut Harness) -> f64 {
    h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
}

/// Move the pointer to `at`, and press or let go there.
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

/// The wall 2 mm outwards is 4 mm of the diameter, in a new hole and in Edit Feature, and the hole
/// goes through all as before.
#[test]
fn pulling_the_wall_of_a_hole_changes_its_diameter_by_twice_the_way() {
    let mut h = holed(|_| ());
    let undo = h.app.session.undo.len();
    assert_eq!(handles(&mut h), ["diameter"]);
    let out = right(&h) * 2.0;
    pull(&mut h, "diameter", out);
    assert_eq!(size(&mut h, "diameter"), "10 mm");
    assert!(through_all(&h), "still Through All");
    ok(&mut h);
    assert!((volume(&mut h) - 15_214.6).abs() < 0.05, "{}", volume(&mut h));
    // One Undo takes the hole away.
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((volume(&mut h) - 16_000.0).abs() < 1e-6, "{}", volume(&mut h));

    let mut h = holed(|_| ());
    ok(&mut h);
    assert!((volume(&mut h) - 15_717.3).abs() < 0.05, "{}", volume(&mut h));
    edit(&mut h);
    let undo = h.app.session.undo.len();
    assert_eq!(handles(&mut h), ["diameter"]);
    pull(&mut h, "diameter", out);
    assert_eq!(size(&mut h, "diameter"), "10 mm");
    assert!(through_all(&h), "still Through All");
    ok(&mut h);
    assert!((volume(&mut h) - 15_214.6).abs() < 0.05, "{}", volume(&mut h));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((volume(&mut h) - 15_717.3).abs() < 0.05, "{}", volume(&mut h));
}

/// Inwards it stops one step above zero, and beside a wider or an equal top at that.
#[test]
fn the_wall_of_a_hole_stops_above_zero_and_at_its_recess() {
    let far = 30.0;
    let mut h = holed(|k| {
        if let Kind::Hole { diameter, .. } = k {
            *diameter = "10 mm".into();
        }
    });
    let way = right(&h);
    pull(&mut h, "diameter", way * -far);
    assert_eq!(size(&mut h, "diameter"), "1 mm", "one step above zero");
    ok(&mut h);
    let cases = [
        // A counterbore is wider than its hole: one step short of it.
        (1, "", "10 mm"),
        // With bridge layers it leaves them an edge to lie on.
        (1, "0.2 mm", "10.96 mm"),
        // A countersink of the hole's own width cuts nothing, and is no error.
        (2, "", "11 mm"),
    ];
    for (recess, layers, stops) in cases {
        let mut h = holed(|k| {
            let Kind::Hole { kind, cb_diameter, cb_depth, cs_diameter, opts, .. } = k else { return };
            (*kind, *cb_diameter, *cb_depth, *cs_diameter) = (recess, "11 mm".into(), "4 mm".into(), "11 mm".into());
            opts.bridge = layers.into();
        });
        pull(&mut h, "diameter", way * far);
        assert_eq!(size(&mut h, "diameter"), stops, "recess {recess}, layers {layers:?}");
        ok(&mut h);
    }
}

/// Gives the open Hole window a print allowance.
fn allow(h: &mut Harness, allowance: &str) {
    let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the Hole window") };
    opts.allowance = allowance.into();
    h.settle();
}

/// The arrow stands at the wall as it is cut, with the print allowance, and the field keeps the
/// diameter without it: 2 mm allowed on 6 mm is 8 mm, and pulled 2 mm outwards 10 + 2 mm.
#[test]
fn the_wall_of_a_hole_with_an_allowance_is_where_it_is_cut() {
    use std::f64::consts::PI;
    let mut h = holed(|_| ());
    let way = right(&h);
    let before = handle_at("size:diameter").expect("the arrow");
    allow(&mut h, "2 mm");
    h.frames(1);
    let after = handle_at("size:diameter").expect("the arrow");
    let (from, to) = (screen(&mut h, MIDDLE), screen(&mut h, MIDDLE + way));
    assert!((f64::from(after.x - before.x) - (to[0] - from[0])).abs() < 0.5, "1 mm to the right: {before:?} to {after:?}");
    assert_eq!(size(&mut h, "diameter"), "6 mm");
    pull(&mut h, "diameter", way * 2.0);
    assert_eq!(size(&mut h, "diameter"), "10 mm");
    ok(&mut h);
    // 12 mm through 10 mm of plate.
    assert!((volume(&mut h) - (16_000.0 - 360.0 * PI)).abs() < 0.05, "{}", volume(&mut h));

    // The bore as cut stays narrower than a counterbore of 11 mm, and above zero.
    let counterbore = |k: &mut Kind| {
        let Kind::Hole { kind, cb_diameter, cb_depth, .. } = k else { return };
        (*kind, *cb_diameter, *cb_depth) = (1, "11 mm".into(), "4 mm".into());
    };
    for (allowance, by, stops) in [("2 mm", 30.0, "8 mm"), ("-2 mm", 30.0, "12 mm"), ("2 mm", -30.0, "1 mm"), ("-2 mm", -30.0, "3 mm")] {
        let mut h = holed(counterbore);
        allow(&mut h, allowance);
        pull(&mut h, "diameter", way * by);
        assert_eq!(size(&mut h, "diameter"), stops, "{allowance} allowed, pulled by {by}");
        ok(&mut h);
    }
}

/// A counterbore the screw head sized is cut wider by the allowance, and its arrow stands there: the
/// ISO 4762 head of an M3 takes 6.5 mm, with 1.5 mm allowed 8 mm. Pulled 1 mm outwards it is a
/// counterbore of 10 mm in the field, cut at 10 mm: the allowance is not added once more.
#[test]
fn a_head_sized_counterbore_is_pulled_from_where_it_is_cut() {
    use std::f64::consts::PI;
    let mut h = holed(|k| {
        let Kind::Hole { kind, cb_diameter, cb_depth, opts, .. } = k else { return };
        (opts.clearance, opts.clearance_size) = (true, "M3".into());
        opts.head = crate::dialogs_hole::SCREW_HEADS.iter().position(|head| head.1 == Some("ISO 4762")).expect("the socket head");
        *kind = 1;
        (*cb_diameter, *cb_depth) = crate::dialogs_hole::head_counterbore_texts(opts).expect("an M3 head");
    });
    zoom(&mut h, 8.0);
    assert_eq!(["cb_diameter", "cb_depth"].map(|key| size(&mut h, key)), ["6.5 mm", "3.5 mm"]);
    let out = up_the_face(&h);
    h.frames(1);
    let before = handle_at("size:cb_diameter").expect("the arrow");
    allow(&mut h, "1.5 mm");
    h.frames(1);
    let after = handle_at("size:cb_diameter").expect("the arrow");
    let (from, to) = (screen(&mut h, MIDDLE), screen(&mut h, MIDDLE + out * 0.75));
    let gone = (f64::from(after.x - before.x), f64::from(after.y - before.y));
    assert!((gone.0 - (to[0] - from[0])).abs() < 0.5 && (gone.1 - (to[1] - from[1])).abs() < 0.5, "0.75 mm out: {before:?} to {after:?}");
    assert_eq!(size(&mut h, "cb_diameter"), "6.5 mm");
    pull(&mut h, "cb_diameter", out);
    assert_eq!(size(&mut h, "cb_diameter"), "10 mm");
    ok(&mut h);
    // The bore is 3.4 + 1.5 mm through 10 mm of plate, the counterbore 3.5 mm deep.
    let bore = 4.9 * 4.9;
    let left = 16_000.0 - PI * 0.25 * (bore * 10.0 + (100.0 - bore) * 3.5);
    assert!((volume(&mut h) - left).abs() < 0.05, "{} and not {left}", volume(&mut h));
}

/// The size of a tapped or a clearance hole comes from the list, and a formula is not replaced.
#[test]
fn a_hole_sized_by_a_list_or_a_formula_has_no_diameter_arrow() {
    for (tapped, clearance, text, arrows) in
        [(false, false, "6 mm", &["diameter"][..]), (true, false, "6 mm", &[]), (false, true, "6 mm", &[]), (false, false, "2 * 3 mm", &[])]
    {
        let mut h = holed(|k| {
            let Kind::Hole { diameter, opts, .. } = k else { return };
            (opts.tapped, opts.thread, opts.clearance) = (tapped, "M6".into(), clearance);
            *diameter = text.into();
        });
        assert_eq!(handles(&mut h), arrows, "tapped {tapped}, clearance {clearance}, {text}");
    }
}

/// Esc while the wall is pulled puts it back and keeps the window; the arrow rests until the button
/// comes up.
#[test]
fn escape_while_a_holes_wall_is_pulled_brings_its_diameter_back() {
    let mut h = holed(|_| ());
    let out = right(&h) * 2.0;
    let (from, to) = pull_points(&mut h, "diameter", out);
    let middle = [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5];
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    pointer(&mut h, middle, None);
    pointer(&mut h, to, None);
    assert_eq!(size(&mut h, "diameter"), "10 mm");
    escape(&mut h);
    assert_eq!(size(&mut h, "diameter"), "6 mm");
    pointer(&mut h, middle, None);
    assert_eq!(size(&mut h, "diameter"), "6 mm", "the arrow rests");
    pointer(&mut h, middle, Some(false));
    h.settle();
    assert!(through_all(&h), "the window is still open");
    ok(&mut h);
    assert!((volume(&mut h) - 15_717.3).abs() < 0.05, "{}", volume(&mut h));
}

/// Several holes have the handles at the first one, and a pull changes them all.
#[test]
fn several_holes_are_pulled_at_the_first() {
    let mut h = blocks();
    crate::prefs::set(&mut h.app, &json!({"hole_moves": false, "hole_several": true})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let spots = [Vec3::new(10.0, 10.0, 20.0), Vec3::new(30.0, 20.0, 20.0)];
    for p in spots {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
    }
    if let Some(Kind::Hole { diameter, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *diameter = "4 mm".into();
        opts.all = true;
    }
    zoom(&mut h, 11.0);
    assert_eq!(places(&h).len(), 2);
    assert_eq!(handles(&mut h), ["diameter"]);
    let tip = handle_at("size:diameter").expect("the arrow");
    let near = |h: &mut Harness, p: Vec3| {
        let at = screen(h, p);
        (at[0] - f64::from(tip.x)).det_hypot(at[1] - f64::from(tip.y))
    };
    assert!(near(&mut h, spots[0]) < near(&mut h, spots[1]), "at the first hole");
    let before = volume(&mut h);
    // 1 mm the way the arrow points.
    let from = screen(&mut h, spots[0]);
    let out = right(&h);
    let to = screen(&mut h, spots[0] + out);
    let tip = [f64::from(tip.x), f64::from(tip.y)];
    let way = [tip[0] - from[0], tip[1] - from[1]];
    let share = (to[0] - from[0]).det_hypot(to[1] - from[1]) / way[0].det_hypot(way[1]);
    h.step(&json!({"drag": [tip, [tip[0] + way[0] * share, tip[1] + way[1] * share]], "steps": 12})).unwrap();
    h.settle();
    assert_eq!(size(&mut h, "diameter"), "6 mm");
    ok(&mut h);
    let cut = before - volume(&mut h);
    let two = 2.0 * std::f64::consts::PI * 9.0 * 20.0;
    assert!((cut - two).abs() < 0.05, "both holes are 6 mm wide: {cut} {two}");
}

/// A hole of 6 mm through all with a counterbore of 11 × 4 mm.
fn counterbored() -> Harness {
    holed(|k| {
        let Kind::Hole { kind, cb_diameter, cb_depth, .. } = k else { return };
        (*kind, *cb_diameter, *cb_depth) = (1, "11 mm".into(), "4 mm".into());
    })
}

/// The same hole with a countersink of 12 mm and 90°.
fn countersunk() -> Harness {
    holed(|k| {
        let Kind::Hole { kind, cs_diameter, cs_angle, .. } = k else { return };
        (*kind, *cs_diameter, *cs_angle) = (2, "12 mm".into(), "90 deg".into());
    })
}

/// Looks at the middle of the plate from so near that `size` mm are a quarter of the view's height.
fn zoom(h: &mut Harness, size: f64) {
    h.app.cam.target = MIDDLE;
    h.app.cam.distance *= size * 2.0 / h.app.cam.half_height();
    h.settle();
}

/// The way the edge of a recess goes: up the view, along the face.
fn up_the_face(h: &Harness) -> Vec3 {
    let (_, _, back) = h.app.cam.basis();
    Vec3::new(-back.x, -back.y, 0.0).normalized().expect("a view from the side")
}

/// The wall of a counterbore 1 mm outwards is 2 mm of its diameter, its floor 2 mm down is 2 mm of
/// its depth, and the hole stays as it is, new and in Edit Feature.
#[test]
fn pulling_a_counterbores_wall_and_floor_leaves_the_hole_alone() {
    use std::f64::consts::PI;
    let sizes = |h: &mut Harness| ["diameter", "cb_diameter", "cb_depth"].map(|key| size(h, key));
    // What the counterbore takes from the plate beside the hole.
    let left = |top: f64, deep: f64| 16_000.0 - 90.0 * PI - PI * 0.25 * (top * top - 36.0) * deep;
    let mut new = counterbored();
    let mut old = counterbored();
    zoom(&mut new, 11.0);
    zoom(&mut old, 11.0);
    ok(&mut old);
    assert!((volume(&mut old) - left(11.0, 4.0)).abs() < 0.05, "{}", volume(&mut old));
    edit(&mut old);
    for (h, what) in [(&mut new, "a new hole"), (&mut old, "Edit Feature")] {
        assert_eq!(handles(h), ["cb_depth", "cb_diameter", "diameter"], "{what}");
        let out = up_the_face(h);
        pull(h, "cb_diameter", out);
        assert_eq!(sizes(h), ["6 mm", "13 mm", "4 mm"], "{what}");
        pull(h, "cb_depth", Vec3::new(0.0, 0.0, -2.0));
        assert_eq!(sizes(h), ["6 mm", "13 mm", "6 mm"], "{what}");
        assert!(through_all(h), "{what}");
        let undo = h.app.session.undo.len();
        ok(h);
        assert!((volume(h) - left(13.0, 6.0)).abs() < 0.05, "{what}: {}", volume(h));
        assert_eq!(h.app.session.undo.len(), undo + 1, "{what}");
    }
}

/// No recess is pulled into a hole that cannot be built: OK takes every size a pull stops at.
#[test]
fn a_recess_stops_at_its_hole_and_its_floor_above_the_bottom() {
    let mut h = counterbored();
    let out = up_the_face(&h);
    pull(&mut h, "cb_diameter", out * -30.0);
    assert_eq!(size(&mut h, "cb_diameter"), "7 mm", "one step wider than the hole");
    pull(&mut h, "cb_depth", Vec3::new(0.0, 0.0, 30.0));
    assert_eq!(size(&mut h, "cb_depth"), "1 mm");
    ok(&mut h);

    // A blind hole: the floor stays above its bottom, and above the layers of a bridge.
    for (layers, stops) in [("", "7 mm"), ("0.5 mm", "6 mm")] {
        let mut h = counterbored();
        if let Some(Kind::Hole { depth, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (opts.all, opts.bridge, *depth) = (false, layers.into(), "8 mm".into());
        }
        h.settle();
        pull(&mut h, "cb_depth", Vec3::new(0.0, 0.0, -30.0));
        assert_eq!(size(&mut h, "cb_depth"), stops, "layers {layers:?}");
        ok(&mut h);
    }

    // A countersink may be as wide as its hole.
    let mut h = countersunk();
    pull(&mut h, "cs_diameter", out * -30.0);
    assert_eq!(size(&mut h, "cs_diameter"), "6 mm");
    ok(&mut h);
}

/// Where the grip of a countersink of 12 mm is for the angle `degrees` between its sides: on the
/// side that goes on past the upper edge.
fn angle_grip(h: &mut Harness, degrees: f64) -> [f64; 2] {
    let out = right(h) * -1.0;
    let rect = h.app.viewport.rect.expect("a view");
    let past = 90.0 * 2.0 * h.app.cam.half_height() / f64::from(rect.height());
    let half = (degrees * 0.5).to_radians();
    screen(h, MIDDLE + out * 6.0 + (Vec3::new(0.0, 0.0, half.det_cos()) + out * half.det_sin()) * past)
}

/// The grip of the angle to 80° turns the side about the upper edge, whose diameter stays; the edge
/// 1 mm outwards is 2 mm of it. New and in Edit Feature.
#[test]
fn pulling_a_countersinks_angle_keeps_its_diameter_and_its_edge_the_angle() {
    use std::f64::consts::PI;
    let left = |top: f64, degrees: f64| {
        let r = top * 0.5;
        let deep = (r - 3.0) / (degrees * 0.5).to_radians().det_tan();
        16_000.0 - 90.0 * PI - PI * deep / 3.0 * (r * r + r * 3.0 + 9.0 - 27.0)
    };
    let mut new = countersunk();
    let mut old = countersunk();
    zoom(&mut new, 11.0);
    zoom(&mut old, 11.0);
    ok(&mut old);
    assert!((volume(&mut old) - left(12.0, 90.0)).abs() < 0.05, "{} {}", volume(&mut old), left(12.0, 90.0));
    edit(&mut old);
    for (h, what) in [(&mut new, "a new hole"), (&mut old, "Edit Feature")] {
        assert_eq!(handles(h), ["cs_angle", "cs_diameter", "diameter"], "{what}");
        let (from, to) = (angle_grip(h, 90.0), angle_grip(h, 80.0));
        let grip = h.at(&json!({"handle": "size:cs_angle"})).unwrap();
        assert!((grip[0] - from[0]).det_hypot(grip[1] - from[1]) < 1.0, "{what}: {grip:?} {from:?}");
        h.step(&json!({"drag": [grip, to], "steps": 12})).unwrap();
        h.settle();
        assert_eq!([size(h, "cs_angle"), size(h, "cs_diameter"), size(h, "diameter")], ["80 deg", "12 mm", "6 mm"], "{what}");
        let out = up_the_face(h);
        pull(h, "cs_diameter", out);
        assert_eq!([size(h, "cs_angle"), size(h, "cs_diameter"), size(h, "diameter")], ["80 deg", "14 mm", "6 mm"], "{what}");
        ok(h);
        assert!((volume(h) - left(14.0, 80.0)).abs() < 0.05, "{what}: {} {}", volume(h), left(14.0, 80.0));
    }
}

/// Esc takes a pull of the recess back too, and a click on a handle changes nothing.
#[test]
fn escape_while_a_recess_is_pulled_brings_its_size_back() {
    let mut h = countersunk();
    let (from, to) = (angle_grip(&mut h, 90.0), angle_grip(&mut h, 60.0));
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    assert_eq!(size(&mut h, "cs_angle"), "90 deg", "a press alone");
    pointer(&mut h, to, None);
    assert_eq!(size(&mut h, "cs_angle"), "60 deg");
    escape(&mut h);
    assert_eq!(size(&mut h, "cs_angle"), "90 deg");
    pointer(&mut h, from, None);
    pointer(&mut h, to, None);
    assert_eq!(size(&mut h, "cs_angle"), "90 deg", "the grip rests");
    pointer(&mut h, to, Some(false));
    h.settle();
    assert!(through_all(&h), "the window is still open");
}

/// The value pulled last has its box beside the handle, which has the keyboard to type over it.
#[test]
fn a_recess_pulled_shows_its_value_to_type_over() {
    let mut h = counterbored();
    zoom(&mut h, 11.0);
    assert!(handle_at("canvas:Counterbore Ø").is_none());
    let out = up_the_face(&h);
    pull(&mut h, "cb_diameter", out);
    assert!(handle_at("canvas:Counterbore Ø").is_some(), "beside its arrow");
    h.step(&json!({"text": "15"})).unwrap();
    h.settle();
    assert_eq!([size(&mut h, "cb_diameter"), size(&mut h, "diameter")], ["15", "6 mm"]);
    pull(&mut h, "cb_depth", Vec3::new(0.0, 0.0, -1.0));
    assert!(handle_at("canvas:Counterbore Ø").is_none() && handle_at("canvas:Counterbore depth").is_some(), "one box at a time");
}

/// Where two grips would lie on each other only the value with the keyboard keeps its handle, or
/// else Diameter and Depth; nearer, all are back.
#[test]
fn handles_that_would_meet_give_way_to_the_value_with_the_keyboard() {
    let depth = || handle_at("arrow2").is_some();
    let mut h = counterbored();
    zoom(&mut h, 80.0);
    assert_eq!(handles(&mut h), ["diameter"]);
    assert!(depth(), "and Depth");
    h.step(&json!({"click": {"handle": "dialog:Counterbore depth"}})).unwrap();
    h.settle();
    assert_eq!(handles(&mut h), ["cb_depth"]);
    assert!(!depth(), "Depth gives way");
    h.step(&json!({"click": {"handle": "dialog:Diameter"}})).unwrap();
    h.settle();
    assert_eq!(handles(&mut h), ["diameter"]);
    assert!(depth());
    zoom(&mut h, 11.0);
    assert_eq!(handles(&mut h), ["cb_depth", "cb_diameter", "diameter"]);
    assert!(depth());
}

/// The same with the Hole window in a native window of its own (#12266), whose fields have their
/// keyboard apart from the view's: the view shows the handle of the recess's size typed in there, and
/// Diameter and Depth again once another field has the keyboard. Before, it showed those two whatever
/// was typed in that window (#34244 review).
#[test]
fn a_recess_typed_in_the_dialogs_own_window_keeps_its_handle() {
    let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let events = std::rc::Rc::clone(&sent);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let info = egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(true), ..Default::default() };
        let raw = egui::RawInput {
            viewport_id: id,
            viewports: std::iter::once((id, info)).collect(),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 1200.0))),
            events: events.take(),
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
    });
    let depth = || handle_at("arrow2").is_some();
    let mut h = counterbored();
    zoom(&mut h, 80.0);
    h.ctx.set_embed_viewports(false);
    h.os_windows.push(crate::dialog_window::viewport());
    h.app.start("ui.dialog_pop_out");
    h.frames(3);
    assert!(h.app.dialog.as_ref().is_some_and(|d| crate::dialog_window::shows(&h.app.dialog_window, d)), "in its own window");
    assert_eq!(handles(&mut h), ["diameter"]);
    let click = |h: &mut Harness, key: &str| {
        let label = super::sizes::label(&h.app.dialog.as_ref().expect("the Hole window").kind, key);
        let field = crate::scenario::rect_of(&format!("dialog:widget:{label}")).unwrap_or_else(|| panic!("no field {label}")).center();
        let button =
            |pressed| egui::Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for event in [egui::Event::PointerMoved(field), button(true), button(false)] {
            sent.replace(vec![event]);
            h.frames(1);
        }
        h.frames(2);
    };
    for (key, shown, no_depth) in
        [(super::sizes::CB_DEPTH, "cb_depth", true), (super::sizes::DIAMETER, "diameter", false), (super::sizes::CB_DIAMETER, "cb_diameter", true)]
    {
        click(&mut h, key);
        assert_eq!(handles(&mut h), [shown], "typing in {key}");
        assert_eq!(depth(), !no_depth, "typing in {key}");
    }
}

/// With the counterbore of a hole of 6 mm a quarter as high as the view, every grip is in the open
/// and takes its pull, in a large and in a small window.
#[test]
fn every_handle_of_a_counterbore_is_in_reach_in_a_small_window() {
    for window in [[1280, 720], [960, 600]] {
        let mut h = counterbored();
        h.call("ui.resize", json!({"width": window[0], "height": window[1]}));
        h.settle();
        zoom(&mut h, 11.0);
        assert_eq!(handles(&mut h), ["cb_depth", "cb_diameter", "diameter"], "{window:?}");
        let names = ["size:diameter", "size:cb_diameter", "size:cb_depth", "arrow2"];
        let grips = names.map(|name| handle_at(name).unwrap_or_else(|| panic!("{name} in {window:?}")));
        let (view, panel) = (h.app.viewport.rect.expect("a view"), h.app.viewport.dialog_rect.expect("the window"));
        for (i, grip) in grips.iter().enumerate() {
            assert!(
                view.shrink(10.0).contains(*grip) && !panel.expand(10.0).contains(*grip),
                "{} in {window:?}: {grip:?} {view:?} {panel:?}",
                names[i]
            );
            assert!(grips[..i].iter().all(|other| other.distance(*grip) >= 24.0), "{} in {window:?}: {grips:?}", names[i]);
        }
        let (out, up, down) = (right(&h), up_the_face(&h), Vec3::new(0.0, 0.0, -1.0));
        for (key, by, was) in [("diameter", out, "6 mm"), ("cb_diameter", up, "11 mm"), ("cb_depth", down, "4 mm")] {
            assert_eq!(size(&mut h, key), was, "{key} in {window:?}");
            pull(&mut h, key, by);
            assert_ne!(size(&mut h, key), was, "{key} in {window:?}");
        }
        assert!(through_all(&h));
        let at = handle_at("arrow2").expect("the Depth arrow");
        let at = [f64::from(at.x), f64::from(at.y)];
        h.step(&json!({"drag": [at, [at[0], at[1] + 40.0]], "steps": 12})).unwrap();
        h.settle();
        assert!(!through_all(&h), "the Depth arrow ends Through All, as before, in {window:?}");
    }
}

/// A size that is a parameter's name: the pull changes the parameter with OK, and the hole keeps
/// the name. A formula, and a parameter that is one, has no arrow.
#[test]
fn pulling_a_size_that_is_a_parameters_name_changes_the_parameter() {
    let expression = |h: &Harness, name: &str| h.app.session.doc.param(name).map(|p| short(&p.expr)).unwrap_or_default();
    let mut h = holed(|_| ());
    h.app.dialog = None;
    for (name, value) in [("bore", "6 mm"), ("twice", "bore * 2")] {
        h.app.run("parameters.add", json!({"name": name, "expression": value})).unwrap();
    }
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, MIDDLE);
    h.step(&json!({"click": at})).unwrap();
    let set = |h: &mut Harness, text: &str| {
        let Some(Kind::Hole { diameter, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a hole's window") };
        *diameter = text.into();
        opts.all = true;
        h.settle();
    };
    for formula in ["twice", "bore + 1 mm", "nothing"] {
        set(&mut h, formula);
        assert!(handles(&mut h).is_empty(), "{formula}");
    }
    set(&mut h, "bore");
    let out = right(&h) * 2.0;
    // Esc leaves the name.
    let (from, to) = pull_points(&mut h, "diameter", out);
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    pointer(&mut h, to, None);
    assert_eq!(size(&mut h, "diameter"), "bore = 10 mm");
    escape(&mut h);
    pointer(&mut h, to, Some(false));
    h.settle();
    assert_eq!(size(&mut h, "diameter"), "bore");

    let undo = h.app.session.undo.len();
    pull(&mut h, "diameter", out);
    assert_eq!(size(&mut h, "diameter"), "bore = 10 mm");
    assert_eq!(expression(&h, "bore"), "6 mm", "not before OK");
    ok(&mut h);
    assert_eq!(expression(&h, "bore"), "10 mm");
    assert!((volume(&mut h) - 15_214.6).abs() < 0.05, "{}", volume(&mut h));
    let named = |h: &Harness| match h.app.session.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::Hole { diameter, .. }) => diameter.to_string(),
        other => panic!("a hole: {other:?}"),
    };
    assert_eq!(named(&h), "bore");
    // One Undo takes back both.
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(expression(&h, "bore"), "6 mm");
    assert!((volume(&mut h) - 16_000.0).abs() < 1e-6, "{}", volume(&mut h));
    h.app.run("edit.redo", json!({})).unwrap();
    h.settle();

    // Edit Feature: back to 6 mm, and Undo to 10 mm.
    edit(&mut h);
    let undo = h.app.session.undo.len();
    assert_eq!(size(&mut h, "diameter"), "bore");
    pull(&mut h, "diameter", out * -1.0);
    ok(&mut h);
    assert_eq!((expression(&h, "bore").as_str(), named(&h).as_str()), ("6 mm", "bore"));
    assert!((volume(&mut h) - 15_717.3).abs() < 0.05, "{}", volume(&mut h));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(expression(&h, "bore"), "10 mm");
    assert!((volume(&mut h) - 15_214.6).abs() < 0.05, "{}", volume(&mut h));
}

/// With a seat on the far side, or the layers of a bridge under the counterbore, a pull leaves the
/// bore between them that the plate has room for.
#[test]
fn a_recess_leaves_room_for_what_is_below_it_in_the_plate() {
    let opts = |h: &mut Harness, set: fn(&mut crate::dialogs::HoleOpts)| {
        let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a hole's window") };
        set(opts);
        h.settle();
    };
    let down = Vec3::new(0.0, 0.0, -30.0);
    let mut h = counterbored();
    opts(&mut h, |o| (o.far, o.far_diameter, o.far_depth) = (1, "9 mm".into(), "3 mm".into()));
    pull(&mut h, "cb_depth", down);
    assert_eq!(size(&mut h, "cb_depth"), "6 mm");
    let out = right(&h) * 30.0;
    pull(&mut h, "diameter", out);
    assert_eq!(size(&mut h, "diameter"), "8 mm", "narrower than the seat");
    ok(&mut h);

    let mut h = counterbored();
    opts(&mut h, |o| o.bridge = "0.5 mm".into());
    pull(&mut h, "cb_depth", down);
    assert_eq!(size(&mut h, "cb_depth"), "8 mm");
    ok(&mut h);

    // A cone 3 mm deep on the far side and one of 90° at the top have 7 mm of the plate.
    let mut h = countersunk();
    opts(&mut h, |o| (o.far, o.far_diameter, o.far_angle) = (2, "12 mm".into(), "90 deg".into()));
    let out = up_the_face(&h) * 30.0;
    pull(&mut h, "cs_diameter", out);
    assert_eq!(size(&mut h, "cs_diameter"), "19 mm");
    ok(&mut h);
    edit(&mut h);
    // Narrower, both cones go deeper.
    let into = right(&h) * -30.0;
    pull(&mut h, "diameter", into);
    assert_eq!(size(&mut h, "diameter"), "6.5 mm", "a step above the 5.5 mm where they meet");
    ok(&mut h);
}

/// The Hole window opened again, with a hole through the middle of the plate that `set` gives its
/// sizes.
fn again(h: &mut Harness, set: impl FnOnce(&mut Kind)) {
    h.app.dialog = None;
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(h, MIDDLE);
    h.step(&json!({"click": at})).unwrap();
    set(&mut h.app.dialog.as_mut().expect("the Hole window").kind);
    h.settle();
}

/// A depth that is worked out from the parameter the pull changes goes with it: the Depth arrow
/// stands where a typed depth of the new value puts it.
#[test]
fn the_depth_arrow_follows_a_pulled_parameter() {
    let mut h = holed(|_| ());
    h.app.dialog = None;
    for (name, value) in [("bore", "6 mm"), ("deep", "bore * 2")] {
        h.app.run("parameters.add", json!({"name": name, "expression": value})).unwrap();
    }
    let deep = |h: &mut Harness, text: &str| {
        let Some(Kind::Hole { depth, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a hole's window") };
        (*depth, opts.all) = (text.into(), false);
        h.settle();
        handle_at("arrow2").expect("the Depth arrow")
    };
    again(&mut h, |k| {
        let Kind::Hole { diameter, .. } = k else { return };
        *diameter = "bore".into();
    });
    let was = deep(&mut h, "deep");
    let out = right(&h);
    pull(&mut h, "diameter", out);
    assert_eq!(size(&mut h, "diameter"), "bore = 8 mm");
    let now = handle_at("arrow2").expect("the Depth arrow");
    let (typed, before) = (deep(&mut h, "16 mm"), deep(&mut h, "12 mm"));
    assert!(was.distance(before) < 0.5, "12 mm at first: {was:?} {before:?}");
    assert!(now.distance(typed) < 0.5 && now.distance(before) > 10.0, "16 mm now: {now:?} {typed:?} {before:?}");
}

/// A body the hole leaves alone further along its axis is not where it comes out: neither one that
/// Target Bodies leave out nor a hidden one.
#[test]
fn a_recess_leaves_room_in_the_bodies_the_hole_cuts() {
    let mut h = holed(|_| ());
    h.app.dialog = None;
    let plate = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, -40], "body_name": "Below"})).unwrap();
    let seats = |k: &mut Kind| {
        let Kind::Hole { kind, diameter, cb_diameter, cb_depth, opts, .. } = k else { return };
        (*kind, *diameter, *cb_diameter, *cb_depth) = (1, "6 mm".into(), "11 mm".into(), "4 mm".into());
        (opts.all, opts.far, opts.far_diameter, opts.far_depth) = (true, 1, "9 mm".into(), "3 mm".into());
    };
    let down = Vec3::new(0.0, 0.0, -20.0);
    // Through both, the far seat is under the lower one.
    again(&mut h, seats);
    pull(&mut h, "cb_depth", down);
    assert_eq!(size(&mut h, "cb_depth"), "24 mm");

    again(&mut h, seats);
    let input = h.app.dialog.as_mut().and_then(|d| d.inputs.iter_mut().find(|i| i.label == crate::dialogs::targets::TARGETS));
    input.expect("Target Bodies").items = vec![Sel::Body { name: plate }];
    h.settle();
    pull(&mut h, "cb_depth", down);
    assert_eq!(size(&mut h, "cb_depth"), "6 mm");
    ok(&mut h);

    h.app.run("edit.undo", json!({})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Below"], "visible": false})).unwrap();
    again(&mut h, seats);
    pull(&mut h, "cb_depth", down);
    assert_eq!(size(&mut h, "cb_depth"), "6 mm");
    ok(&mut h);
}

/// Two seats leave a bore between them in a hole with a depth too, as much as the command asks
/// for: a free pull ends in a hole OK makes.
#[test]
fn the_seats_of_a_hole_with_a_depth_leave_the_bore_the_command_asks_for() {
    let mut h = holed(|_| ());
    h.app.dialog = None;
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [-10, -10, 0]})).unwrap();
    again(&mut h, |k| {
        let Kind::Hole { kind, diameter, depth, cs_diameter, cs_angle, opts, .. } = k else { return };
        (*kind, *diameter, *depth, *cs_diameter, *cs_angle) = (2, "10 mm".into(), "10 mm".into(), "50 mm".into(), "150 deg".into());
        (opts.all, opts.far, opts.far_diameter, opts.far_angle) = (false, 2, "40 mm".into(), "150 deg".into());
    });
    let into = right(&h) * -20.0;
    let (from, to) = pull_points(&mut h, "diameter", into);
    h.step(&json!({"drag": [from, to], "steps": 12, "ctrl": true})).unwrap();
    h.settle();
    let pulled: f64 = size(&mut h, "diameter").trim_end_matches(" mm").parse().unwrap();
    // The cones are 10 mm deep together at 7.6795 mm.
    let deep = (50.0 + 40.0 - 2.0 * pulled) / 2.0 / 75f64.to_radians().det_tan();
    assert!(deep > 9.99 && deep < 9.999, "{pulled} mm: {deep}");
    ok(&mut h);

    // A depth past the plate: the seat is where the hole comes out.
    let mut h = counterbored();
    let Some(Kind::Hole { depth, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a hole's window") };
    *depth = "15 mm".into();
    (opts.all, opts.far, opts.far_diameter, opts.far_depth) = (false, 1, "9 mm".into(), "3 mm".into());
    h.settle();
    pull(&mut h, "cb_depth", Vec3::new(0.0, 0.0, -20.0));
    assert_eq!(size(&mut h, "cb_depth"), "6 mm");
    ok(&mut h);
}

/// The parameter a pull changes can also size the part: the hole stays on the face it was picked
/// on, which the parameter moves, in a new hole and in Edit Feature, on a turned part too.
#[test]
fn a_hole_stays_on_the_face_the_pulled_parameter_moves() {
    let expected = |bore: f64, depth: Option<f64>| {
        let height = bore + 4.0;
        1600.0 * height - std::f64::consts::PI * bore * bore / 4.0 * depth.unwrap_or(height)
    };
    for (placed, depth) in [(false, None), (false, Some(5.0)), (true, None), (true, Some(5.0))] {
        let what = format!("placed: {placed}, depth: {depth:?}");
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.run("parameters.add", json!({"name": "bore", "expression": "6 mm"})).unwrap();
        if placed {
            h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
            // (x, y, z) to (x, -z, y + 10).
            h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 10]})).unwrap();
        }
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": "bore + 4 mm"})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.settle();
        h.step(&json!({"start": "solid.hole"})).unwrap();
        let middle = if placed { Vec3::new(MIDDLE.x, -MIDDLE.z, MIDDLE.y + 10.0) } else { MIDDLE };
        let at = screen(&mut h, middle);
        h.step(&json!({"click": at})).unwrap();
        let Some(Kind::Hole { diameter, depth: deep, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a hole's window") };
        (*diameter, opts.all, opts.angled) = ("bore".into(), depth.is_none(), false);
        if let Some(depth) = depth {
            *deep = format!("{depth} mm");
        }
        h.settle();
        let bore = |h: &Harness| h.app.session.doc.param("bore").map(|p| short(&p.expr)).unwrap_or_default();
        // The arrow stands where the hole is widest in the view: up to the left on the upright face.
        let out = if placed { Vec3::new(-1.0, 0.0, 1.0) * std::f64::consts::SQRT_2 } else { right(&h) * 2.0 };
        for (by, to) in [(out, 10.0), (out * -1.0, 6.0)] {
            let undo = h.app.session.undo.len();
            pull(&mut h, "diameter", by);
            assert_eq!(size(&mut h, "diameter"), format!("bore = {to} mm"), "{what}");
            assert_eq!(h.app.preview.error, None, "{what}");
            ok(&mut h);
            assert_eq!(bore(&h), format!("{to} mm"), "{what}");
            assert!((volume(&mut h) - expected(to, depth)).abs() < 0.05, "{what}: {} for {}", volume(&mut h), expected(to, depth));
            // One Undo takes back both.
            assert_eq!(h.app.session.undo.len(), undo + 1, "{what}");
            h.app.run("edit.undo", json!({})).unwrap();
            assert_ne!(bore(&h), format!("{to} mm"), "{what}");
            h.app.run("edit.redo", json!({})).unwrap();
            h.settle();
            edit(&mut h);
        }
    }
}

/// So do the face the hole is drilled to and the edges its place is measured from.
#[test]
fn a_holes_object_and_reference_edges_follow_the_pulled_parameter() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "bore", "expression": "6 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "bore + 34 mm", "width": 40, "height": "bore + 4 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": "bore - 2 mm", "corner": [60, 0, 0], "body_name": "Shelf"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
    let world = h.app.session.world_state().unwrap();
    let plate = world.bodies[0].name.clone();
    // The shelf's top, 6 mm under the plate's, and the plate's right edge, 20 mm from the hole.
    let shelf = Vec3::new(70.0, 10.0, 4.0);
    let top = world.body("Shelf").unwrap().body.face_at_point(shelf).unwrap().expect("the shelf's top");
    let edge = Vec3::new(40.0, 20.0, 10.0);
    let (right_edge, _) = world.body(&plate).unwrap().body.nearest_edge(edge, 1e-6).unwrap().expect("the plate's right edge");
    again(&mut h, |k| {
        let Kind::Hole { diameter, opts, .. } = k else { return };
        (*diameter, opts.all, opts.angled) = ("bore".into(), false, false);
    });
    let d = h.app.dialog.as_mut().expect("the Hole window");
    crate::dialogs::set_to_object(&mut d.inputs, &mut d.active, true);
    for (label, pick) in [
        (crate::dialogs::TO_OBJECT, Sel::Face { body: "Shelf".into(), index: top, point: shelf }),
        (crate::hole_refs::REFERENCES[0], Sel::Edge { body: plate, index: right_edge, point: edge }),
    ] {
        d.inputs.iter_mut().find(|i| i.label == label).unwrap_or_else(|| panic!("{label}")).items = vec![pick];
    }
    h.settle();
    let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a hole's window") };
    opts.refs.distance[0] = "20 mm".into();
    h.settle();
    assert_eq!(h.app.preview.error, None, "before the pull");
    let out = right(&h);
    pull(&mut h, "diameter", out);
    assert_eq!(size(&mut h, "diameter"), "bore = 8 mm");
    assert_eq!(h.app.preview.error, None);
    ok(&mut h);
    let Some(solidcraft_engine::doc::FeatureKind::Hole { position, .. }) = h.app.session.doc.features.last().map(|f| &f.kind) else {
        panic!("a hole")
    };
    assert!(position.0.dist(Vec3::new(22.0, 20.0, 12.0)) < 0.3, "20 mm from the edge at 42 mm: {position:?}");
    // The plate of 42 × 40 × 12 mm with a bore of ⌀8 × 6 mm, and the shelf of 6 mm.
    let expected = 42.0 * 40.0 * 12.0 - std::f64::consts::PI * 16.0 * 6.0 + 2400.0;
    assert!((volume(&mut h) - expected).abs() < 0.05, "{} for {expected}", volume(&mut h));
}
