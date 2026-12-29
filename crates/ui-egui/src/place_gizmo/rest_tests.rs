//! The Rest handles: the marker drags the pad across the model and snaps to
//! a sketch point as a click would; the grip turns a rectangular pad, also from Edit Feature.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;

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

    let before_apply = h.app.session.doc.features.len();
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    let rest = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Rest { .. })).expect("a Rest was made");
    let FeatureKind::Rest { position, .. } = &rest.kind else { panic!("a Rest: {:?}", rest.kind) };
    assert!(position.0.dist(Vec3::new(60.0, 40.0, 10.0)) < 1e-6, "the Rest took the dragged place: {:?}", position.0);
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert!(h.app.session.doc.features.iter().all(|feature| !matches!(feature.kind, FeatureKind::Rest { .. })));
    assert_eq!(h.app.session.doc.features.len(), before_apply);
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
    let off = 8.0;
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

/// A value box dropped against the marker leaves the overlapping point to the marker.
#[test]
fn a_pinned_value_box_clears_the_marker_and_keeps_its_drop_point() {
    let mut h = plate();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    let start = h.at(&json!({"handle": "rest:position"})).unwrap();
    // Pin the box where its left edge would cover the marker.
    let shown = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
    let marker = egui::pos2(start[0] as f32, start[1] as f32);
    assert!(!shown.intersects(super::super::hit_area(marker)), "the automatic value box clears the position marker: {shown:?} {marker:?}");
    let pinned = egui::pos2(marker.x + 8.0, marker.y - shown.height() * 0.5);
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_canvas_box_dropped"), Some(pinned)));
    h.settle();
    let box_rect = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
    assert!(!box_rect.intersects(super::super::hit_area(marker)), "the pinned box clears the marker: {box_rect:?}");
    assert_eq!(h.ctx.data(|d| d.get_temp::<Option<egui::Pos2>>(egui::Id::unique("sc_canvas_box_dropped"))), Some(Some(pinned)));
    let from = egui::pos2(pinned.x, marker.y);
    assert!(from.distance(marker) <= super::super::REACH, "the press reaches this position marker: {marker:?} {from:?}");
    let state = h.app.viewport.surface_placement.as_ref().unwrap();
    assert!(
        super::placement::hit(&h.app, state.view, from, solidcraft_ui_intent::PointerPrecision::Fine),
        "the press reaches the actual marker: {start:?} {from:?}"
    );
    let (dx, dy) = (60.0, 30.0);
    h.step(&json!({"drag": [[from.x, from.y], [from.x + dx, from.y + dy]], "steps": 10})).unwrap();
    h.settle();
    let end = h.at(&json!({"handle": "rest:position"})).unwrap();
    assert!((end[0] - start[0] - dx as f64).abs() < 6.0 && (end[1] - start[1] - dy as f64).abs() < 6.0, "the marker moved: {start:?} -> {end:?}");
}

#[test]
fn rest_angle_reading_takes_the_keyboard_from_height_and_leaves_width_alone() {
    let mut h = plate();
    let made = h.app.run("plastic.rest", json!({"position":[40,25,10],"width":6,"length":16,"height":2})).unwrap();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":made["name"]}})).unwrap();
    // In the top view Height is end-on and deliberately uses the fallback field.
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.step(&json!({"call": "ui.camera", "params": {"target": [48,25,10], "distance": 95}})).unwrap();
    h.settle();
    let sizes = |h: &Harness| {
        let crate::dialogs::Kind::Plastic(crate::dialogs_plastic::Pl::Rest { width, height, .. }) = &h.app.dialog.as_ref().unwrap().kind else {
            panic!()
        };
        (width.clone(), height.clone())
    };
    let original = sizes(&h);
    h.step(&json!({"click":{"handle":"rest:along"}})).unwrap();
    h.settle();
    h.step(&json!({"text":"37"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert_eq!(sizes(&h), original);
    let dialog = h.app.dialog.as_ref().unwrap();
    assert!((super::angle(dialog, Vec3::new(0., 0., 1.)).to_degrees() - 37.).abs() < 1e-6);
    h.step(&json!({"click":{"handle":"rest:height_mm"}})).unwrap();
    h.settle();
    assert!(h.ctx.memory(|m| m.has_focus(egui::Id::unique("sc_canvas_value"))));
    h.step(&json!({"text":"4"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let (width, height) = sizes(&h);
    assert_eq!(width, original.0);
    assert_eq!(crate::length_input::eval(&h.app.session.doc, &height, solidcraft_engine::doc::expr::Kind::Length).unwrap(), 4.);
    assert!((super::angle(h.app.dialog.as_ref().unwrap(), Vec3::Z).to_degrees() - 37.).abs() < 1e-6);
}

#[test]
fn pinned_rest_height_clears_the_turn_arc_and_keeps_keyboard_focus() {
    use solidcraft_ui_kit::manipulations::Mark;

    let mut h = plate();
    let made = h.app.run("plastic.rest", json!({"position": [40, 25, 10], "width": 6, "length": 16, "height": 2})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": made["name"]}})).unwrap();
    h.settle();

    let state = h.app.viewport.surface_placement.as_ref().unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let index = super::placement::State::index(state.controls(), &proj, state.view, super::placement::handle_style()).unwrap();
    let arc = index
        .marks()
        .find_map(|(_, mark)| match mark {
            Mark::Turn { arc, .. } => Some(arc),
            _ => None,
        })
        .expect("rectangular Rest has a turn");
    let point = arc[0];
    assert!(point.distance(*arc.last().unwrap()) > super::super::REACH);

    let area = egui::Id::unique("sc_canvas_area");
    let value = egui::Id::unique("sc_canvas_value");
    let dropped = egui::Id::unique("sc_canvas_box_dropped");
    let shown = h.ctx.memory(|m| m.area_rect(area)).expect("the Height box");
    let pinned = point - shown.size() * 0.5;
    h.ctx.data_mut(|d| d.insert_temp(dropped, Some(pinned)));
    h.ctx.memory_mut(|m| m.request_focus(value));
    h.settle();

    let shown = h.ctx.memory(|m| m.area_rect(area)).expect("the Height box");
    let obstacles = super::placement::obstacles(&h.app, h.app.dialog.as_ref().unwrap());
    assert!(obstacles.iter().any(|bounds| bounds.contains(point)));
    assert!(obstacles.iter().all(|bounds| !shown.intersects(*bounds)), "{shown:?}");
    let angle = h.at(&json!({"handle":"rest:along"})).expect("angle beside the pinned Height editor");
    assert!(!shown.contains(egui::pos2(angle[0] as f32, angle[1] as f32)));
    assert_eq!(h.ctx.data(|d| d.get_temp::<Option<egui::Pos2>>(dropped)), Some(Some(pinned)));
    assert!(h.ctx.memory(|m| m.has_focus(value)));
}

#[test]
fn rest_index_reserves_scaled_surface_bounds_without_losing_touch_reach() {
    use solidcraft_ui_intent::PointerPrecision;
    use solidcraft_ui_kit::manipulations::Mark;

    let mut h = plate();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    let state = h.app.viewport.surface_placement.as_ref().unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let style = super::placement::handle_style();
    let bounds = |scale| {
        let index =
            super::placement::State::index(state.controls(), &proj, state.view, solidcraft_ui_kit::manipulations::HandleStyle { scale, ..style })
                .unwrap();
        let (_, mark) = index.marks().find(|(_, mark)| matches!(mark, Mark::Surface { .. })).unwrap();
        let grip = mark.grip().unwrap();
        index.obstacles(None, PointerPrecision::Coarse).into_iter().find(|bounds| bounds.center().distance(grip) < 0.001).unwrap()
    };
    assert_eq!(bounds(0.5), bounds(1.0));
    assert!(bounds(2.0).width() > bounds(1.0).width());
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

#[test]
fn round_rest_presents_surface_and_height_without_turn() {
    let mut h = plate();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    let state = h.app.viewport.surface_placement.as_ref().unwrap();
    let motion = |operation| state.controls().key(operation).and_then(|key| state.index.motion(&key));
    assert!(matches!(motion(super::POSITION), Some(super::Motion::Surface(_))));
    assert!(matches!(motion(super::HEIGHT), Some(super::Motion::Span { .. })));
    assert!(super::placement::position_available(&h.app, h.app.dialog.as_ref().unwrap()));
    assert!(
        !super::placement::replaces_primary(&h.app, h.app.dialog.as_ref().unwrap()),
        "a top view cannot project the shared height span, so it leaves the exact and legacy height route available"
    );
    assert!(motion(super::ROTATE).is_none());
    assert!(h.at(&json!({"handle": "rest:rotate"})).is_err());
}

#[test]
fn rest_height_moves_its_display_while_keeping_its_model_drag_axis() {
    use crate::viewport_manipulation::{Owner, Press};
    use solidcraft_manipulation::Snap;
    use solidcraft_ui_intent::{HostInstance, IntentQueue, PointerPrecision, manipulation::Candidate};

    // Reopening an authored point on the edge may pick either incident face.
    // The snapped-edge transfer is covered separately with explicit support IDs.
    for (base, normal) in [(Vec3::new(40.0, 25.0, 10.0), Vec3::Z), (Vec3::new(80.0, 25.0, 8.0), Vec3::X)] {
        let mut h = plate();
        let made = h
            .app
            .run("plastic.rest", json!({"position": base, "direction": normal, "along": [0, 1, 0], "width": 6, "length": 16, "height": 2}))
            .unwrap();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": made["name"]}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.call("ui.camera", json!({"target": [60, 25, 10], "distance": 124}));
        h.settle();
        let state = h.app.viewport.surface_placement.as_ref().unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let index = super::placement::State::index(state.controls(), &proj, state.view, super::placement::handle_style()).unwrap();
        let (_, support) = index.marks().find(|(key, _)| key.operation.as_str() == super::POSITION).unwrap();
        let (key, height) = index.marks().find(|(key, _)| key.operation.as_str() == super::HEIGHT).unwrap();
        let offset = height.pivot() - support.pivot();
        let support_hit = support.grip_bounds(PointerPrecision::Fine).unwrap();
        assert!(offset.length() > support.grip_radius(PointerPrecision::Fine));
        assert!(height.obstacle_bounds(PointerPrecision::Fine, None).iter().all(|rect| !rect.intersects(support_hit)));

        let queue = IntentQueue::new();
        let sink = queue.sink(HostInstance::default());
        let press = Press { view: state.view, point: height.grip().unwrap(), precision: PointerPrecision::Fine, owner: Owner::Primary };
        let mut drag = index.begin(press, key, 1, &sink, |_| true).unwrap();
        let gesture = proj.to_screen(base + normal * 7.0).unwrap() + offset;
        let Candidate::Span(value) = drag.update(&index, gesture, Snap::Step(1.0)).unwrap() else { panic!("expected Height") };
        assert_eq!(value, 7.0, "Height must follow the support normal {normal:?}");
        assert_eq!(drag.mark().pivot(), height.pivot());
        drag.cancel().unwrap();
        assert_eq!(position(&h), base);
    }
}
#[test]
fn rest_turn_arc_grab_preserves_the_angle_and_keeps_surface_grip_priority() {
    use crate::viewport_manipulation::{Owner, Press};
    use solidcraft_manipulation::Snap;
    use solidcraft_ui_intent::{HostInstance, IntentQueue, PointerPrecision, manipulation::Candidate};
    use solidcraft_ui_kit::manipulations::Mark;

    let mut h = plate();
    let made = h.app.run("plastic.rest", json!({"position": [40, 25, 10], "width": 6, "length": 16, "height": 2})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": made["name"]}})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
    let state = h.app.viewport.surface_placement.as_ref().unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let index = super::placement::State::index(state.controls(), &proj, state.view, super::placement::handle_style()).unwrap();
    let (surface, centre) = index.marks().find(|(key, _)| key.operation.as_str() == super::POSITION).unwrap();
    let (turn, mark) = index.marks().find(|(key, _)| key.operation.as_str() == super::ROTATE).unwrap();
    let Mark::Turn { arc, guide, .. } = mark else { panic!("expected Turn") };
    assert!(!guide.is_empty());
    let press = |point| Press { view: state.view, point, precision: PointerPrecision::Fine, owner: Owner::Primary };
    assert_eq!(index.hits(press(centre.grip().unwrap()), |_| true), vec![surface]);
    assert!(!mark.hit_grip(arc[0], PointerPrecision::Fine));
    assert_eq!(index.hits(press(arc[0]), |_| true), vec![turn]);

    let queue = IntentQueue::new();
    let sink = queue.sink(HostInstance::default());
    let mut drag = index.begin(press(arc[0]), turn, 1, &sink, |_| true).unwrap();
    let Candidate::Turn(start) = drag.update(&index, arc[0], Snap::Free).unwrap() else { panic!("expected Turn value") };
    let Candidate::Turn(end) = drag.update(&index, arc[12], Snap::Free).unwrap() else { panic!("expected Turn value") };
    assert!(start.abs() < 1e-6);
    assert!((end - start).abs() > 0.2);
    drag.cancel().unwrap();
}
#[test]
fn rest_grazing_turn_clears_the_surface_grip_without_an_angle_jump() {
    use crate::viewport_manipulation::{Owner, Press};
    use solidcraft_manipulation::Snap;
    use solidcraft_ui_intent::{HostInstance, IntentQueue, PointerPrecision, manipulation::Candidate};

    let mut h = plate();
    let made = h.app.run("plastic.rest", json!({"position": [40, 25, 10], "width": 6, "length": 16, "height": 2})).unwrap();
    h.call("ui.editFeature", json!({"feature": made["name"]}));
    h.call("ui.camera", json!({"pitch": 0.045, "yaw": -0.07, "target": [48, 25, 10], "distance": 116}));
    h.settle();
    let state = h.app.viewport.surface_placement.as_ref().unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let index = super::placement::State::index(state.controls(), &proj, state.view, super::placement::handle_style()).unwrap();
    let (surface, centre) = index.marks().find(|(key, _)| key.operation.as_str() == super::POSITION).unwrap();
    let (turn, mark) = index.marks().find(|(key, _)| key.operation.as_str() == super::ROTATE).unwrap();
    assert_eq!(centre.pivot(), mark.pivot());
    let tip = mark.grip().unwrap();
    for precision in [PointerPrecision::Fine, PointerPrecision::Coarse] {
        let press = |point| Press { view: state.view, point, precision, owner: Owner::Primary };
        assert_eq!(index.hits(press(centre.pivot()), |_| true), vec![surface]);
        assert_eq!(index.hits(press(tip), |_| true), vec![turn]);
        let queue = IntentQueue::new();
        let sink = queue.sink(HostInstance::default());
        let mut drag = index.begin(press(tip), turn, 1, &sink, |_| true).unwrap();
        let Candidate::Turn(start) = drag.update(&index, tip, Snap::Free).unwrap() else { panic!("expected Turn value") };
        assert!(start.abs() < 1e-6);
        assert_eq!(drag.mark().grip(), Some(tip));
        drag.cancel().unwrap();
    }
}
#[test]
fn rest_height_exact_and_drag_agree_and_cancel_rejects_late_input() {
    use solidcraft_ui_intent::{
        Act, HostInstance, Intent, NodeId, Phase, ValueData,
        manipulation::{Candidate, Capture, Edit},
    };

    let mut h = plate();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();
    let mut state = h.app.viewport.surface_placement.take().unwrap();
    let initial = super::Draft::read(state.edit.draft()).unwrap();
    let instance = state.controls().instance.clone();
    let canvas = state.controls().canvas.id.clone();
    let host = HostInstance::default();
    let send = |edit: Edit| edit.intent(instance.clone(), canvas.clone()).unwrap();
    let operation = state.controls().key(super::HEIGHT).unwrap().operation;
    let capture = Capture { id: 1, revision: state.edit.revision() };
    state.dispatch(&h.app, host, send(Edit::Begin { operation: operation.clone(), capture }), false, 1.0).unwrap();
    let value = Candidate::Span(7.0);
    let late = send(Edit::Update { capture, sequence: 1, value: value.clone() });
    state.dispatch(&h.app, host, late.clone(), false, 1.0).unwrap();
    assert_ne!(super::Draft::read(state.edit.draft()).unwrap().height, initial.height);
    state.dispatch(&h.app, host, send(Edit::Cancel { capture }), false, 1.0).unwrap();
    assert_eq!(super::Draft::read(state.edit.draft()).unwrap().height, initial.height);
    assert!(state.dispatch(&h.app, host, late, false, 1.0).is_err());
    let capture = Capture { id: 2, revision: state.edit.revision() };
    state.dispatch(&h.app, host, send(Edit::Begin { operation, capture }), false, 1.0).unwrap();
    state.dispatch(&h.app, host, send(Edit::Commit { capture, sequence: 1, value }), false, 1.0).unwrap();
    let drag = super::Draft::read(state.edit.draft()).unwrap().height.clone();

    let rev = state.edit.revision();
    state
        .dispatch(
            &h.app,
            host,
            Intent {
                node: NodeId::new("rest/height_mm").unwrap(),
                instance,
                act: Act::SetAt { revision: rev, value: ValueData::Length(7.0) },
                phase: Phase::Commit,
            },
            false,
            1.0,
        )
        .unwrap();
    let evaluate = |text| crate::length_input::eval(&h.app.session.doc, text, super::ValueKind::Length).unwrap();
    assert_eq!(evaluate(&drag), evaluate(super::Draft::read(state.edit.draft()).unwrap().height.as_str()));
}

#[test]
fn rest_support_transfer_keeps_a_sketch_attachment_at_the_shared_edge() {
    use solidcraft_manipulation::Sample;
    use solidcraft_ui_intent::{
        Act, HostInstance, Intent, Phase, ValueData,
        manipulation::{Candidate, Capture, Edit, surface},
    };

    let mut h = plate();
    h.app.run("sketch.create", json!({"plane": {"face": [40, 25, 10]}})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [80, 25], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    h.step(&json!({"start": "plastic.rest"})).unwrap();
    h.step(&json!({"click": {"world": [40, 25, 10]}})).unwrap();
    h.settle();

    let point = Vec3::new(80., 25., 10.);
    let world = crate::open_meshing::session_world(&h.app.session);
    let attachment = world
        .sketches
        .iter()
        .find_map(|sketch| {
            sketch
                .sketch
                .points
                .iter()
                .find(|p| sketch.plane.to_world(p.pos).dist(point) < 1e-6)
                .map(|p| surface::sketch_point_attachment(sketch.feature, &p.id).unwrap())
        })
        .expect("the sketch owns the point on the edge");
    let drawn = h.app.viewport.surface_placement.take().unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());

    for round in [true, false] {
        let d = h.app.dialog.as_mut().unwrap();
        let crate::dialogs::Kind::Plastic(super::Pl::Rest { round: shape, .. }) = &mut d.kind else { panic!("expected Rest") };
        *shape = round;
        let mut state = super::placement::State::new(&h.app, &proj, drawn.view, drawn.design, 0).unwrap();
        let initial = super::Draft::read(h.app.dialog.as_ref().unwrap()).unwrap();
        let description = super::Description::new(&h.app, h.app.dialog.as_ref().unwrap(), &initial, 0).unwrap();
        let motion = &description.controls.surface;
        let scene = &description.controls.scene;
        let snap = Some((&attachment, point.into()));
        let before = scene.drag_location(motion, Sample::Ray { origin: [76., 25., 20.], direction: [0., 0., -1.] }, snap).unwrap();
        let after = scene.drag_location(motion, Sample::Ray { origin: [90., 25., 8.], direction: [-1., 0., 0.] }, snap).unwrap();
        let expected = scene.faces[usize::from(after.support)].as_ref().unwrap();
        assert_eq!(before.support, 0);
        assert_ne!(after.support, 0);
        assert_eq!(before.attachment.as_ref(), Some(&attachment));
        assert_eq!(after.attachment.as_ref(), Some(&attachment));
        assert_eq!(motion.support(after.support), Some(&expected.support));

        let target_face = expected.index;
        let target_body = description.bodies[usize::from(after.support)].clone();
        let mut stale_snap = after.clone();
        stale_snap.attachment = Some(surface::sketch_point_attachment(u64::MAX, "point").unwrap());
        let mut draft = initial.clone();
        assert!(description.place(&h.app, &mut draft, &stale_snap).is_err());
        assert_eq!(draft.position, initial.position);
        let host = HostInstance::default();
        let capture = Capture { id: 1, revision: state.edit.revision() };
        let instance = state.controls().instance.clone();
        let canvas = state.controls().canvas.id.clone();
        let operation = state.controls().key(super::POSITION).unwrap().operation;
        let send = |edit: Edit| edit.intent(instance.clone(), canvas.clone()).unwrap();
        state.dispatch(&h.app, host, send(Edit::Begin { operation, capture }), false, 1.0).unwrap();
        state.dispatch(&h.app, host, send(Edit::Update { capture, sequence: 1, value: Candidate::Surface(before) }), false, 1.0).unwrap();
        let before_pick = state.edit.draft().clone();
        let mut picked = before_pick.clone();
        let across = Sel::Face { body: target_body.clone(), index: target_face, point: Vec3::new(80., 25., 8.) };
        assert!(super::placement::pick(&h.app, &mut picked, &across, 0));
        let picked_draft = super::Draft::read(&picked).unwrap();
        assert_eq!(picked_draft.attachment.as_ref(), Some(&attachment));
        let Sel::Face { body, index, point: placed } = &picked_draft.position else { panic!("missing face pick") };
        assert_eq!((body, *index), (&target_body, target_face));
        assert!(placed.dist(point) < 1e-6);

        let other = description
            .controls
            .scene
            .faces
            .iter()
            .enumerate()
            .find_map(|(slot, face)| {
                let face = face.as_ref()?;
                let body = &description.bodies[slot];
                let (on, normal) = crate::dialogs::planar_face(&h.app.session, body, face.index)?;
                ((point - on).dot(normal).abs() > 1e-3).then(|| Sel::Face { body: body.clone(), index: face.index, point: on })
            })
            .expect("a support away from the attachment");
        assert!(super::placement::pick(&h.app, &mut picked, &other, 0));
        let rejected = super::Draft::read(&picked).unwrap();
        assert_eq!(rejected.position, picked_draft.position);
        assert_eq!(rejected.attachment, picked_draft.attachment);
        assert!(picked.error.is_some());

        state.dispatch(&h.app, host, send(Edit::Commit { capture, sequence: 2, value: Candidate::Surface(after.clone()) }), false, 1.0).unwrap();

        let draft = super::Draft::read(state.edit.draft()).unwrap();
        let Sel::Face { point: placed, body, index } = &draft.position else { panic!("missing Rest face") };
        assert!(placed.dist(point) < 1e-6);
        assert_eq!(body, &target_body);
        assert_eq!(*index, target_face);
        assert_eq!(draft.attachment.as_ref(), Some(&attachment));
        assert_eq!(draft.along.is_none(), round);
        let mut applied = h.app.dialog.as_ref().unwrap().clone();
        draft.write(&mut applied);
        let crate::dialogs::Kind::Plastic(plastic) = &applied.kind else { panic!("expected Rest") };
        let commands = crate::dialogs_plastic::commands(&h.app, plastic, &applied.inputs, &applied.extra).unwrap();
        let (_, params) = &commands[0];
        let normal = super::vec3_of(params.get("direction").unwrap()).unwrap();
        assert!(normal.dist(Vec3::X) < 1e-6);
        assert!(params.get(super::ATTACHMENT).is_none());
        assert_eq!(params.get("along").is_none(), round);

        let mut exact = super::placement::State::new(&h.app, &proj, drawn.view, drawn.design, 0).unwrap();
        let binding = exact.controls().surface.binding.clone();
        let instance = exact.controls().instance.clone();
        let revision = exact.edit.revision();
        let fields = std::iter::once((binding.support.clone(), ValueData::Choice(vec![after.support.to_string()])))
            .chain(binding.coordinates.into_iter().zip(after.point_mm.map(ValueData::Length)));
        for (node, value) in fields {
            let input = Intent { node, instance: instance.clone(), phase: Phase::Commit, act: Act::SetAt { revision, value } };
            exact.dispatch(&h.app, host, input, true, 1.0).unwrap();
        }
        let submit = Intent { node: binding.accept.child(&revision.to_string()).unwrap(), instance, phase: Phase::Commit, act: Act::Activate };
        exact.dispatch(&h.app, host, submit, true, 1.0).unwrap();
        let exact = super::Draft::read(exact.edit.draft()).unwrap();
        assert_eq!(exact.position, draft.position);
        assert_eq!(exact.direction, draft.direction);
        assert_eq!(exact.along, draft.along);
    }
}
