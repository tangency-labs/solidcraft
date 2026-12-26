//! A rectangular pattern's second direction has its own drag arrow for Spacing 2 (#2462), as
//! the first direction's arrow sets Spacing. A circular pattern's total angle turns at the end of
//! its arc, and a Pattern on Path's spacing or distance slides along the path (#41262).

use crate::dialogs::Kind;
use crate::scenario::{Harness, handle_at};
use crate::sketch_modify_ui::Mod;
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

fn spacings(h: &Harness) -> (String, String) {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::PatternRect { spacing, spacing2, .. }) | Some(Kind::SketchModify(Mod::PatternRect { spacing, spacing2, .. })) => {
            (spacing.clone(), spacing2.clone())
        }
        other => panic!("no rectangular pattern window: {other:?}"),
    }
}

#[test]
fn a_sketch_pattern_drags_its_second_spacing_square_to_the_first() {
    let mut h = Harness::new();
    h.run(&json!([
        {"start": "sketch.create"},
        {"click": {"plane": "XY"}},
        {"start": "sketch.circle.center"},
        {"click": {"sketch": [0, 0]}},
        {"click": {"sketch": [5, 0]}},
        {"key": "Escape"},
        {"start": "sketch.pattern.rectangular"},
        {"click": {"sketch": [5, 0]}}
    ]))
    .unwrap();
    // Keep both arrows in the exposed canvas to the left of the floating editor.
    h.call("ui.camera", json!({"target":[15,0,0]}));
    h.settle();
    let (Some(a1), Some(a2)) = (handle_at("arrow"), handle_at("arrow2")) else {
        panic!("both arrows: {:?} {:?}", handle_at("arrow"), handle_at("arrow2"));
    };
    // Looking down on XY, the first direction (sketch x) points right and the second (square to
    // it) up the screen: the arrows share their base, so each lies along its own axis.
    assert!(a1.x > a2.x + 10.0 && (a2.y - a1.y).abs() > 10.0, "arrow {a1:?}, arrow2 {a2:?}");
    assert!(!crate::shell::covered(&h.app, a1));
    assert!(!crate::shell::covered(&h.app, a2));
    let (spacing, spacing2) = spacings(&h);
    // Dragging the second arrow further out sets Spacing 2 only.
    h.call("ui.drag", json!({"x0": a2.x, "y0": a2.y, "x1": a2.x, "y1": a2.y - 60.0, "steps": 6}));
    h.settle();
    let (after, after2) = spacings(&h);
    assert_eq!(after, spacing);
    assert_ne!(after2, spacing2);
    let grown = h.app.session.doc.eval(&after2, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    let was = h.app.session.doc.eval(&spacing2, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!(grown > was, "Spacing 2 {spacing2} -> {after2}");
}

#[test]
fn a_solid_pattern_shows_the_second_arrow_once_it_has_a_second_direction() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}},
        {"call": "ui.view", "params": {"view": "iso"}},
        {"start": "solid.pattern.rectangular"},
        {"click": {"world": [5, 5, 10]}},
        {"call": "ui.dialogInput", "params": {"index": 1}},
        {"click": {"axis": "X"}}
    ]))
    .unwrap();
    h.settle();
    assert!(handle_at("arrow").is_some());
    assert!(handle_at("arrow2").is_none(), "no second direction yet, so no second arrow");
    h.run(&json!([
        {"call": "ui.dialogInput", "params": {"index": 2}},
        {"click": {"axis": "Y"}}
    ]))
    .unwrap();
    h.settle();
    let Some(a2) = handle_at("arrow2") else { panic!("no second arrow with a second direction") };
    let (spacing, spacing2) = spacings(&h);
    let toward = h.call("ui.worldToScreen", json!({"points": [[5, 60, 5]]}))["result"][0].clone();
    let (tx, ty) = (toward[0].as_f64().unwrap() as f32, toward[1].as_f64().unwrap() as f32);
    // Drag it along +Y (towards a point far out on Y): Spacing 2 changes, Spacing doesn't.
    let (dx, dy) = (tx - a2.x, ty - a2.y);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    h.call("ui.drag", json!({"x0": a2.x, "y0": a2.y, "x1": a2.x + dx / len * 60.0, "y1": a2.y + dy / len * 60.0, "steps": 6}));
    h.settle();
    let (after, after2) = spacings(&h);
    assert_eq!(after, spacing);
    assert_ne!(after2, spacing2);
}

#[test]
fn a_pattern_of_features_puts_its_arrow_on_the_patterned_feature() {
    let mut h = Harness::new();
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"corner": [0, 0, 0], "length": 60, "width": 20, "height": 5, "name": "Plate"}}},
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"corner": [8, 6, 5], "length": 8, "width": 8, "height": 6, "operation": "join", "name": "Boss"}}},
        {"call": "engine.execute", "params": {"command": "solid.pattern.rectangular", "params": {"features": ["Boss"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Pattern"}}},
        {"call": "ui.view", "params": {"view": "iso"}},
        {"call": "ui.editFeature", "params": {"feature": "Pattern"}}
    ]))
    .unwrap();
    h.settle();
    let d = h.app.dialog.as_ref().expect("the pattern dialog");
    assert!(matches!(d.inputs.first().and_then(|i| i.items.first()), Some(solidcraft_engine::Sel::Feature { .. })), "{:?}", d.inputs);
    // The arrow starts at the middle of the boss and points along X, the pattern's direction.
    let (base, dir) = crate::canvas::anchor(&h.app, d).expect("the pattern has an anchor");
    assert!(base.dist(cad_values::Vec3::new(12.0, 10.0, 8.0)) < 1e-6, "{base:?}");
    assert!(dir.is_some_and(|v| v.dist(cad_values::Vec3::new(1.0, 0.0, 0.0)) < 1e-9), "{dir:?}");
    let Some(tip) = handle_at("arrow") else { panic!("no arrow on a pattern of features") };
    let from = h.call("ui.worldToScreen", json!({"points": [[12, 10, 8], [32, 10, 8]]}))["result"].clone();
    let at = |i: usize| egui::pos2(from[i][0].as_f64().unwrap() as f32, from[i][1].as_f64().unwrap() as f32);
    let (b, x) = (at(0), at(1));
    // The tip lies off the base, on the screen line of the boss's +X direction.
    let (ux, uy) = (x.x - b.x, x.y - b.y);
    let (vx, vy) = (tip.x - b.x, tip.y - b.y);
    assert!(vx * ux + vy * uy > 0.0, "tip {tip:?} base {b:?}");
    assert!((vx * uy - vy * ux).abs() / (ux * ux + uy * uy).sqrt() < 3.0, "tip {tip:?} off the X line through {b:?}");
}

#[test]
fn inch_pattern_arrows_follow_bare_primary_and_secondary_distances() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.run(&json!([
        {"call":"ui.view","params":{"view":"iso"}},
        {"start":"solid.pattern.rectangular"},
        {"click":{"world":[5,5,10]}},
        {"call":"ui.dialogInput","params":{"index":1}}, {"click":{"axis":"X"}},
        {"call":"ui.dialogInput","params":{"index":2}}, {"click":{"axis":"Y"}}
    ]))
    .unwrap();
    if let Kind::PatternRect { spacing, spacing2, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *spacing = "0.5".into();
        *spacing2 = "0.25".into();
    }
    h.settle();
    let bare = (handle_at("arrow").unwrap(), handle_at("arrow2").unwrap());
    if let Kind::PatternRect { spacing, spacing2, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *spacing = "12.7 mm".into();
        *spacing2 = "6.35 mm".into();
    }
    h.settle();
    let explicit = (handle_at("arrow").unwrap(), handle_at("arrow2").unwrap());
    assert!(bare.0.distance(explicit.0) < 0.01, "primary: {bare:?} vs {explicit:?}");
    assert!(bare.1.distance(explicit.1) < 0.01, "secondary: {bare:?} vs {explicit:?}");
}

/// Dragging a solid pattern's Spacing arrow back past its start gives a negative spacing, as
/// typing one does (#5497): the arrow was floored at one snap step.
#[test]
fn a_solid_pattern_spacing_arrow_dragged_past_zero_goes_negative() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}},
        {"call": "ui.view", "params": {"view": "iso"}},
        {"start": "solid.pattern.rectangular"},
        {"click": {"world": [5, 5, 10]}},
        {"call": "ui.dialogInput", "params": {"index": 1}},
        {"click": {"axis": "X"}}
    ]))
    .unwrap();
    // Keep the arrow's tip clear of its value box, which the iso view pushes onto it at the
    // viewport's edge.
    h.call("ui.camera", json!({"target": [15, 5, 5]}));
    h.settle();
    let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    let to = at - dir.expect("a direction") * 10.0;
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
    let (spacing, _) = spacings(&h);
    let v = h.app.session.doc.eval(&spacing, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((v + 10.0).abs() < 0.5, "dragging 10 mm back from the start gave Spacing {spacing}");
    // Applied, the copies sit on the negative side, as a typed negative spacing puts them.
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let st = h.app.session.world_state().unwrap();
    for (copy, k) in [("Body1 (2)", 1.0), ("Body1 (3)", 2.0)] {
        let x = st.body(copy).unwrap_or_else(|| panic!("no {copy}: {:?}", h.app.status)).mesh().bounds().center().x;
        assert!((x - (5.0 + k * v)).abs() < 1e-6, "{copy} centred at x = {x} for Spacing {spacing}");
    }
}

/// Quantity and Extent, centred and flipped (#8523): the arrow runs the way the copies go
/// furthest and shows that side's share of the extent (Quantity 4 over 30 mm: two 10 mm steps
/// ahead, one behind); Spacing and Extent adds its own Extent arrow beside Spacing's.
#[test]
fn a_centred_extent_arrow_shows_its_own_side_and_turns_with_flip() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}},
        {"call": "ui.view", "params": {"view": "iso"}},
        {"start": "solid.pattern.rectangular"},
        {"click": {"world": [5, 5, 10]}},
        {"call": "ui.dialogInput", "params": {"index": 1}},
        {"click": {"axis": "X"}}
    ]))
    .unwrap();
    h.call("ui.camera", json!({"target": [5, 5, 5]}));
    {
        let d = h.app.dialog.as_mut().unwrap();
        for (key, value) in [("distance1", json!("count_extent")), ("alignment", json!("center")), ("reversed", json!(true))] {
            d.extra.insert(key.into(), value);
        }
        if let Kind::PatternRect { count, extent, .. } = &mut d.kind {
            *count = "4".into();
            *extent = "30 mm".into();
        }
    }
    h.settle();
    let (base, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("an anchor");
    assert!(dir.is_some_and(|v| v.dist(cad_values::Vec3::new(-1.0, 0.0, 0.0)) < 1e-9), "Flip turns the arrow round: {dir:?}");
    let Some(tip) = handle_at("arrow") else { panic!("no extent arrow") };
    let end = h.call("ui.worldToScreen", json!({"points": [[base.x - 20.0, base.y, base.z]]}))["result"][0].clone();
    let end = egui::pos2(end[0].as_f64().unwrap() as f32, end[1].as_f64().unwrap() as f32);
    assert!(tip.distance(end) < 2.0, "the arrow ends 20 mm along -X: tip {tip:?}, expected {end:?}");
    assert!(handle_at("arrow_extent").is_none(), "Quantity and Extent has one arrow");
    h.app.dialog.as_mut().unwrap().extra.insert("distance1".into(), json!("spacing_extent"));
    h.settle();
    assert!(handle_at("arrow").is_some() && handle_at("arrow_extent").is_some(), "Spacing and Extent shows both arrows");
}

/// A reopened pattern whose first direction is no origin axis keeps its arrow (#8523): the
/// window keeps that direction in `dir1` alone, as it keeps a slanted second one in `dir2`.
#[test]
fn a_reopened_pattern_along_a_slanted_first_direction_keeps_its_arrow() {
    let mut h = Harness::new();
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"corner": [0, 0, 0], "length": 60, "width": 40, "height": 5, "name": "Plate"}}},
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"corner": [8, 6, 5], "length": 8, "width": 8, "height": 6, "operation": "join", "name": "Boss"}}},
        {"call": "engine.execute", "params": {"command": "solid.pattern.rectangular", "params": {"features": ["Boss"], "dir1": [0.6, 0.8, 0], "count1": 2, "spacing1": 20, "name": "Pattern"}}},
        {"call": "ui.view", "params": {"view": "iso"}},
        {"call": "ui.editFeature", "params": {"feature": "Pattern"}}
    ]))
    .unwrap();
    h.settle();
    let d = h.app.dialog.as_ref().expect("the pattern dialog");
    assert!(d.inputs.get(1).is_none_or(|i| i.items.is_empty()), "a slanted direction is no pick: {:?}", d.inputs);
    let (_, dir) = crate::canvas::anchor(&h.app, d).expect("an anchor");
    assert!(dir.is_some_and(|v| (v.x - 0.6).abs() < 1e-9 && (v.y - 0.8).abs() < 1e-9 && v.z.abs() < 1e-9), "{dir:?}");
    assert!(handle_at("arrow").is_some(), "the Spacing arrow along the kept direction");
}

/// Spacing 2's and Extent 2's boxes in the view stay while their text does not evaluate, so a
/// cleared box can be typed on in (#8523), as Distance 2's does for an extrude.
#[test]
fn a_solid_pattern_second_direction_boxes_stay_while_their_text_is_incomplete() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}},
        {"call": "ui.view", "params": {"view": "iso"}},
        {"start": "solid.pattern.rectangular"},
        {"click": {"world": [5, 5, 10]}},
        {"call": "ui.dialogInput", "params": {"index": 1}},
        {"click": {"axis": "X"}},
        {"call": "ui.dialogInput", "params": {"index": 2}},
        {"click": {"axis": "Y"}}
    ]))
    .unwrap();
    h.app.dialog.as_mut().unwrap().extra.insert("distance2".into(), json!("spacing_extent"));
    h.settle();
    let shown = |h: &Harness, what: &str| h.ctx.read_response(egui::Id::unique(what)).is_some();
    assert!(shown(&h, "sc_canvas_value_spacing2") && shown(&h, "sc_canvas_value_extent2"), "both boxes with valid text");
    for text in ["", "-"] {
        if let Some(Kind::PatternRect { spacing2, extent2, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *spacing2 = text.into();
            *extent2 = text.into();
        }
        h.settle();
        assert!(shown(&h, "sc_canvas_value_spacing2"), "Spacing 2's box went away at {text:?}");
        assert!(shown(&h, "sc_canvas_value_extent2"), "Extent 2's box went away at {text:?}");
    }
}

/// Each floating dimension clears all four actual arrows, even those drawn later in the frame.
#[test]
fn floating_pattern_fields_clear_the_primary_and_secondary_spacing_and_extent_grips() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    h.call("ui.prefs", json!({"language":"en","look_at_anim":false}));
    h.run(&json!([
        {"call":"engine.execute","params":{"command":"solid.box","params":{"length":10,"width":10,"height":10}}},
        {"call":"ui.view","params":{"view":"iso"}},
        {"start":"solid.pattern.rectangular"},
        {"click":{"world":[5,5,10]}},
        {"call":"ui.dialogInput","params":{"index":1}},{"click":{"axis":"X"}},
        {"call":"ui.dialogInput","params":{"index":2}},{"click":{"axis":"Y"}}
    ]))
    .unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("distance1".into(), json!("spacing_extent"));
    d.extra.insert("distance2".into(), json!("spacing_extent"));
    if let Kind::PatternRect { count, spacing, extent, count2, spacing2, extent2, .. } = &mut d.kind {
        (*count, *spacing, *extent, *count2, *spacing2, *extent2) =
            ("4".into(), "10 mm".into(), "30 mm".into(), "4".into(), "8 mm".into(), "24 mm".into());
    }
    h.call("ui.camera", json!({"target":[15,15,5],"distance":100}));
    h.settle();
    let tip = handle_at("arrow2").expect("second spacing grip");
    let window = h.app.viewport.dialog_rect.unwrap();
    let title = handle_at("dialog:title").unwrap();
    let delta = egui::vec2(tip.x + 30.0 - window.left(), tip.y - 80.0 - window.top());
    h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
    h.frames(24);
    let tip = handle_at("arrow2").unwrap();
    let window = h.app.viewport.dialog_rect.unwrap();
    assert!(
        (window.left() - tip.x - 30.0).abs() < 3.0 && window.y_range().contains(tip.y),
        "window beside the actual secondary grip: {window:?}, {tip:?}"
    );
    let grips: Vec<_> = ["arrow", "arrow_extent", "arrow2", "arrow2_extent"]
        .into_iter()
        .map(|name| (name, egui::Rect::from_center_size(handle_at(name).unwrap_or_else(|| panic!("no {name}")), egui::vec2(20.0, 20.0))))
        .collect();
    for id in ["sc_canvas_area", "sc_canvas_area_extent", "sc_canvas_area_spacing2", "sc_canvas_area_extent2"] {
        let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique(id))).unwrap_or_else(|| panic!("no {id}"));
        for (name, grip) in &grips {
            assert!(!field.intersects(*grip), "{id} at {field:?} covers {name} at {grip:?}");
        }
    }
    // Enter text through the actual secondary response and check the other dimension is intact.
    let input = h.ctx.read_response(egui::Id::unique("sc_canvas_value_spacing2")).unwrap().rect;
    h.step(&json!({"click":[input.center().x,input.center().y]})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"9 mm"})).unwrap();
    h.frames(3);
    assert_eq!(spacings(&h), ("10 mm".into(), "9 mm".into()));
}

// The total angle's grip and the mark on a path (#41262).

/// Where the peg that the circular patterns copy has its middle: 20 mm out on X from the axis, Z.
const PEG: [f64; 3] = [20.0, 0.0, 2.0];

fn view_from_top(h: &mut Harness, target: [f64; 3], distance: f64) {
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": target, "distance": distance}));
    h.settle();
}

/// A 4 mm peg and a circular pattern of it about Z: its window as a new pattern, or in Edit
/// Feature.
fn ring(edit: bool, params: serde_json::Value) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"corner": [18, -2, 0], "length": 4, "width": 4, "height": 4, "name": "Peg", "body_name": "Peg"})).unwrap();
    let mut all = json!({"bodies": ["Peg"], "axis": "Z", "count": 6, "angle": "360 deg", "name": "Ring"});
    all.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    for name in ["sweep", "worked_out"] {
        if all["angle"].as_str().is_some_and(|angle| angle.contains(name)) {
            h.app.run("parameters.add", json!({"name": "sweep", "expression": "90 deg"})).unwrap();
            h.app.run("parameters.add", json!({"name": "worked_out", "expression": "sweep * 2"})).unwrap();
        }
    }
    if edit {
        h.app.run("solid.pattern.circular", all).unwrap();
        h.call("ui.editFeature", json!({"feature": "Ring"}));
    } else {
        h.app.set_origin_shown(true);
        h.run(&json!([
            {"call": "ui.view", "params": {"view": "iso"}},
            {"start": "solid.pattern.circular"},
            {"click": {"world": [20, 0, 4]}},
            {"call": "ui.dialogInput", "params": {"index": 1}},
            {"click": {"axis": "Z"}}
        ]))
        .unwrap();
        let d = h.app.dialog.as_mut().expect("the window");
        assert!(matches!(d.inputs[0].items[..], [solidcraft_engine::Sel::Body { .. }]), "{:?}", d.inputs);
        assert_eq!(d.inputs[1].items, [solidcraft_engine::Sel::Axis { name: "Z".into(), feature: None }]);
        let Kind::PatternCirc { count, angle } = &mut d.kind else { panic!("{:?}", d.kind) };
        *count = all["count"].to_string();
        *angle = all["angle"].as_str().expect("an angle").to_owned();
    }
    view_from_top(&mut h, [0.0; 3], 110.0);
    h
}

fn field(h: &Harness) -> String {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::PatternCirc { angle, .. }) => angle.clone(),
        Some(Kind::PathPattern { spacing, .. }) => spacing.clone(),
        other => panic!("no pattern window: {other:?}"),
    }
}

fn pointer(h: &mut Harness, at: egui::Pos2, press: Option<bool>) {
    let mut events = vec![egui::Event::PointerMoved(at)];
    if let Some(pressed) = press {
        events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.frame_with(events);
    h.frame();
}

fn escape(h: &mut Harness) {
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![key(true)]);
    h.frame_with(vec![key(false)]);
}

fn on_screen(h: &mut Harness, at: [f64; 3]) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"world": at})).unwrap();
    egui::pos2(x as f32, y as f32)
}

/// The screen point `degrees` round the peg's circle from the peg.
fn round_the_ring(h: &mut Harness, degrees: f64) -> egui::Pos2 {
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    on_screen(h, [PEG[0] * cos, PEG[0] * sin, PEG[2]])
}

/// Take the grip `name`, which must be free to be taken.
fn take(h: &mut Harness, name: &str) {
    let grip = handle_at(name).unwrap_or_else(|| panic!("no {name}"));
    assert!(!crate::shell::covered(&h.app, grip), "{name} at {grip:?} is under a panel");
    pointer(h, grip, None);
    pointer(h, grip, Some(true));
}

/// Take the angle's grip and turn it through each of `degrees` on the screen, in small steps, and
/// give what the field reads at each. The button stays down.
fn turn(h: &mut Harness, from: f64, degrees: &[f64]) -> Vec<String> {
    take(h, "pattern_angle");
    let (mut at, mut read) = (from, Vec::new());
    for to in degrees {
        let steps = ((to - at).abs() / 10.0).ceil().max(1.0);
        for k in 1..=steps as usize {
            let p = round_the_ring(h, at + (to - at) * k as f64 / steps);
            pointer(h, p, None);
        }
        at = *to;
        read.push(field(h));
    }
    read
}

fn release(h: &mut Harness) {
    let at = h.ctx.input(|i| i.pointer.latest_pos()).expect("the pointer");
    pointer(h, at, Some(false));
    h.settle();
}

fn ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

/// The middles of the design's bodies.
fn middles(h: &Harness) -> Vec<cad_values::Vec3> {
    let state = crate::open_meshing::session_world(&h.app.session);
    let bounds = state.bodies.iter().map(|b| b.mesh().bounds());
    bounds.map(|b| (b.min + b.max) * 0.5).collect()
}

/// How far round Z each body stands from X, in whole degrees, rising.
fn round_z(h: &Harness) -> Vec<i64> {
    let mut degrees: Vec<i64> = middles(h).iter().map(|p| p.y.det_atan2(p.x).to_degrees().round() as i64).collect();
    degrees.sort_unstable();
    degrees
}

#[test]
fn turning_the_total_angle_to_half_a_turn_puts_a_copy_at_both_ends() {
    for edit in [false, true] {
        let mut h = ring(edit, json!({}));
        assert_eq!(field(&h), "360 deg", "edit {edit}");
        // At a full turn the grip stands where the arc closes: on the original.
        let (grip, peg) = (handle_at("pattern_angle").expect("the grip"), on_screen(&mut h, PEG));
        assert!(grip.distance(peg) < 1.0, "edit {edit}: {grip:?} {peg:?}");
        assert_eq!(turn(&mut h, 360.0, &[270.0, 180.0]), ["270 deg", "180 deg"], "edit {edit}");
        release(&mut h);
        let (grip, half) = (handle_at("pattern_angle").expect("the grip"), round_the_ring(&mut h, 180.0));
        assert!(grip.distance(half) < 1.0, "edit {edit}: the grip stays at the arc's end: {grip:?} {half:?}");
        ok(&mut h);
        assert_eq!(round_z(&h), [0, 36, 72, 108, 144, 180], "edit {edit}");
        let steps = h.app.session.doc.features.len();
        h.app.run("edit.undo", json!({})).unwrap();
        if edit {
            assert_eq!(round_z(&h), [-120, -60, 0, 60, 120, 180], "one Undo brings the full turn back");
        } else {
            assert_eq!(h.app.session.doc.features.len(), steps - 1, "one Undo removes the pattern");
        }
    }
}

/// Both ends of a full turn are one place: a pointer that goes on round stays at 360°, and one that
/// goes back past the original does not come out at 360°.
#[test]
fn the_total_angle_stops_at_a_full_turn_and_above_nothing_without_a_jump() {
    let mut h = ring(false, json!({"angle": "340 deg"}));
    let read = turn(&mut h, 340.0, &[350.0, 358.0, 362.0, 380.0, 420.0, 540.0, 730.0, 420.0, 362.0, 350.0]);
    assert_eq!(read, ["350 deg", "360 deg", "360 deg", "360 deg", "360 deg", "360 deg", "360 deg", "360 deg", "360 deg", "350 deg"]);
    release(&mut h);
    let read = turn(&mut h, 350.0, &[40.0, 12.0, 1.0, -30.0, -170.0, 1.0, 31.0]);
    assert_eq!(read, ["40 deg", "10 deg", "5 deg", "5 deg", "5 deg", "5 deg", "30 deg"]);
    release(&mut h);
    // Off the steps with Ctrl or Alt held, as every turn handle.
    let (from, to) = (handle_at("pattern_angle").unwrap(), round_the_ring(&mut h, 47.3));
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]], "steps": 8, "alt": true})).unwrap();
    let free = h.app.session.doc.eval(&field(&h), solidcraft_engine::doc::expr::Kind::Angle).unwrap().to_degrees();
    assert!((free - 47.3).abs() < 0.6 && (free % 5.0).abs() > 0.1, "{free}");
}

/// The arc begins where the copies begin: against the axis's turn, or with half of them each side.
#[test]
fn the_total_angles_grip_follows_the_alignment() {
    for (alignment, count, end, to, reads, stand) in
        [("left", 4, -90.0, -120.0, "120 deg", vec![-120, -80, -40, 0]), ("center", 5, 45.0, 60.0, "120 deg", vec![-60, -30, 0, 30, 60])]
    {
        let mut h = ring(true, json!({"alignment": alignment, "count": count, "angle": "90 deg"}));
        let (grip, at) = (handle_at("pattern_angle").expect("the grip"), round_the_ring(&mut h, end));
        assert!(grip.distance(at) < 1.0, "{alignment}: {grip:?} {at:?}");
        assert_eq!(turn(&mut h, end, &[to]), [reads], "{alignment}");
        release(&mut h);
        ok(&mut h);
        assert_eq!(round_z(&h), stand, "{alignment}");
    }
}

/// Of a whole turn with copies on both sides the grip stands on the first copy, further on than the
/// last one: a pull inward opens the turn at once, the way the grip was taken to, and back out it
/// closes again.
#[test]
fn a_full_turn_about_the_original_opens_as_its_grip_is_pulled_inward() {
    for (count, reversed) in [(6, false), (6, true), (3, false), (3, true), (12, false)] {
        let way = if reversed { -1.0 } else { 1.0 };
        let mut h = ring(true, json!({"alignment": "center", "count": count, "reversed": reversed}));
        let end = 360.0 - 360.0 * f64::from((count - 1) / 2) / f64::from(count);
        let (grip, at) = (handle_at("pattern_angle").expect("the grip"), round_the_ring(&mut h, way * end));
        assert!(grip.distance(at) < 1.0, "{count}, reversed {reversed}: {grip:?} {at:?}");
        let inward = [end - 10.0, end - 40.0, end * 0.5, end - 10.0, end, end + 30.0, end * 0.5].map(|to| way * to);
        let read = turn(&mut h, way * end, &inward);
        let total = |text: &String| h.app.session.doc.eval(text, solidcraft_engine::doc::expr::Kind::Angle).unwrap().to_degrees();
        let totals: Vec<i64> = read.iter().map(|text| total(text).round() as i64).collect();
        let [first, further, half, again, closed, past, last] = totals[..] else { panic!("{totals:?}") };
        assert!((335..360).contains(&first) && further < first - 30, "{count}, reversed {reversed}: {totals:?}");
        assert_eq!((half, again, closed, past, last), (180, first, 360, 360, 180), "{count}, reversed {reversed}: {totals:?}");
        // A pointer that rests leaves the angle alone.
        h.frames(3);
        assert_eq!(field(&h), "180 deg", "{count}, reversed {reversed}");
        release(&mut h);
        ok(&mut h);
        let stand = round_z(&h);
        assert_eq!(stand.len(), count as usize, "{stand:?}");
        assert_eq!(stand[stand.len() - 1] - stand[0], 180, "{count}, reversed {reversed}: a copy at both ends: {stand:?}");
    }
}

/// An angle that is a parameter's name changes the parameter, and the field keeps the name; a
/// formula has no grip, and its value box stays.
#[test]
fn turning_an_angle_that_names_a_parameter_changes_the_parameter() {
    for edit in [false, true] {
        let mut h = ring(edit, json!({"angle": "sweep"}));
        turn(&mut h, 90.0, &[150.0]);
        release(&mut h);
        assert_eq!(h.app.session.doc.param("sweep").unwrap().expr, "90 deg", "nothing changes before OK");
        // The next pull goes on from there.
        turn(&mut h, 150.0, &[180.0]);
        release(&mut h);
        ok(&mut h);
        assert_eq!(h.app.session.doc.param("sweep").unwrap().expr, "180 deg", "edit {edit}");
        let saved = &h.app.session.doc.features.last().unwrap().kind;
        let solidcraft_engine::doc::FeatureKind::Pattern { pattern: solidcraft_engine::doc::PatternKind::Circular { angle, .. }, .. } = saved else {
            panic!("{saved:?}")
        };
        assert_eq!(angle.to_string(), "sweep", "edit {edit}");
        assert_eq!(round_z(&h), [0, 36, 72, 108, 144, 180], "edit {edit}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.param("sweep").unwrap().expr, "90 deg", "edit {edit}: one Undo for both");
    }
    for formula in ["sweep * 2", "worked_out", "90 deg + 10 deg"] {
        let h = ring(true, json!({"angle": formula}));
        assert!(handle_at("pattern_angle").is_none(), "{formula}");
        assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value")).is_some(), "{formula}: the box stays");
        assert_eq!(field(&h), formula);
    }
}

/// The parameter an angle names may set the quantity too: the arc and its grip then stand where the
/// preview's copies do, and a pull goes on evenly while their number changes.
#[test]
fn a_pulled_parameter_that_sets_the_quantity_too_moves_the_grip_with_the_copies() {
    let mut h = ring(true, json!({"alignment": "center", "count": "round(sweep / (30 deg))", "angle": "sweep"}));
    let grip = handle_at("pattern_angle").expect("the grip of 3 copies");
    assert!(grip.distance(round_the_ring(&mut h, 45.0)) < 1.0, "{grip:?}");
    // The first pull's end is at half the angle all the way, and the pointer rests in between.
    let mut read = turn(&mut h, 45.0, &[60.0]);
    h.frames(4);
    read.push(field(&h));
    assert_eq!(read, ["sweep = 120 deg", "sweep = 120 deg"]);
    // Four copies 40° apart, one of them behind the original.
    let grip = handle_at("pattern_angle").expect("the grip of 4 copies");
    assert!(grip.distance(round_the_ring(&mut h, 80.0)) < 1.0, "{grip:?}");
    let to = round_the_ring(&mut h, 75.0);
    pointer(&mut h, to, None);
    h.frames(4);
    assert_eq!(field(&h), "sweep = 150 deg");
    // One copy would have no arc: the pull stops short of it and goes on from there.
    for (degrees, reads) in [(40.0, 80..=80), (10.0, 45..=50), (60.0, 120..=120)] {
        let (from, to) = (h.ctx.input(|i| i.pointer.latest_pos()).unwrap(), round_the_ring(&mut h, degrees));
        for k in 1..=8 {
            pointer(&mut h, from.lerp(to, k as f32 / 8.0), None);
        }
        h.frames(2);
        let read = field(&h);
        let value: i32 =
            read.strip_prefix("sweep = ").and_then(|text| text.strip_suffix(" deg")).and_then(|n| n.parse().ok()).expect("whole degrees");
        assert!(reads.contains(&value), "{read}, not {reads:?}");
        assert!(handle_at("pattern_angle").is_some(), "{read}");
    }
    release(&mut h);
    ok(&mut h);
    assert_eq!(round_z(&h), [-40, 0, 40, 80]);
}

#[test]
fn escape_puts_a_turned_angle_back_and_skipped_copies_stay_out() {
    let mut h = ring(true, json!({"skip": [3]}));
    // While copies are picked to leave out, their markers take the handles' place.
    assert!(handle_at("pattern_angle").is_none() && handle_at("pattern:instance:2").is_some());
    h.step(&json!({"widget": "Instances to skip"})).unwrap();
    h.settle();
    let skipped = |h: &Harness| crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap());
    assert_eq!(skipped(&h), [3]);
    assert_eq!(turn(&mut h, 360.0, &[200.0]), ["200 deg"]);
    escape(&mut h);
    assert_eq!(field(&h), "360 deg");
    let on = round_the_ring(&mut h, 150.0);
    pointer(&mut h, on, None);
    assert_eq!(field(&h), "360 deg", "the grip rests until the button comes up");
    release(&mut h);
    assert!(h.app.dialog.is_some(), "Esc takes the pull back, not the window");
    turn(&mut h, 360.0, &[180.0]);
    release(&mut h);
    assert_eq!(skipped(&h), [3]);
    ok(&mut h);
    assert_eq!(round_z(&h), [0, 36, 108, 144, 180], "the third copy stays out");
}

/// With 200 copies the grip and the number follow in the frame the pointer moves in; the copies
/// come when they are ready.
#[test]
fn the_grip_of_two_hundred_copies_follows_the_pointer_at_once() {
    let mut h = ring(true, json!({"count": 200}));
    take(&mut h, "pattern_angle");
    let read = crate::canvas::pattern_handles::guides_read();
    for degrees in (180..360).rev().step_by(10) {
        let at = round_the_ring(&mut h, f64::from(degrees));
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        assert_eq!(field(&h), format!("{} deg", (f64::from(degrees) / 5.0).round() * 5.0));
        h.frame_with(Vec::new());
        assert!(handle_at("pattern_angle").unwrap().distance(at) < 12.0, "{degrees}");
    }
    assert_eq!(crate::canvas::pattern_handles::guides_read(), read, "a pull reads nothing of the pattern anew");
    release(&mut h);
    ok(&mut h);
    assert_eq!(middles(&h).len(), 200);
}

/// A click on the grip without a pull changes nothing: at a full turn the original lies under it,
/// and stays picked.
#[test]
fn a_click_on_the_grip_leaves_the_objects_picked() {
    let mut h = ring(true, json!({}));
    let picks = |h: &Harness| h.app.dialog.as_ref().map(|d| d.inputs.iter().map(|input| input.items.clone()).collect::<Vec<_>>());
    let before = picks(&h);
    let grip = handle_at("pattern_angle").expect("the grip");
    h.step(&json!({"click": [grip.x, grip.y]})).unwrap();
    h.settle();
    assert_eq!((field(&h), picks(&h)), ("360 deg".into(), before));
}

/// Copies of picked faces turn about the axis as any others do.
#[test]
fn a_circular_pattern_of_faces_has_the_grip_too() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.cylinder", json!({"diameter": 60, "height": 6, "body_name": "Plate"})).unwrap();
    h.app.run("solid.hole", json!({"position": [20, 0, 6], "diameter": 6, "depth": 6})).unwrap();
    h.app.run("solid.pattern.circular", json!({"faces": [[23, 0, 3]], "axis": "Z", "count": 3, "angle": "90 deg", "name": "Holes"})).unwrap();
    h.call("ui.editFeature", json!({"feature": "Holes"}));
    view_from_top(&mut h, [0.0; 3], 110.0);
    assert_eq!(field(&h), "90 deg");
    take(&mut h, "pattern_angle");
    let to = on_screen(&mut h, [-20.0, 0.0, 3.0]);
    let from = h.ctx.input(|i| i.pointer.latest_pos()).unwrap();
    for k in 1..=8 {
        pointer(&mut h, from.lerp(to, k as f32 / 8.0), None);
    }
    release(&mut h);
    assert_eq!(field(&h), "180 deg");
}

/// A peg on a straight path of 100 mm along X, or on a square loop of 25 mm sides, with the window
/// of a Pattern on Path open on it.
fn track(edit: bool, closed: bool, params: serde_json::Value) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"corner": [-2, -2, -2], "length": 4, "width": 4, "height": 4, "name": "Peg", "body_name": "Peg"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Track"})).unwrap();
    let points = if closed { json!([[0, 0], [25, 0], [25, 25], [0, 25], [0, 0]]) } else { json!([[0, 0], [60, 0], [100, 0]]) };
    let ids = if closed { json!(["a", "b", "c", "d"]) } else { json!(["a", "b"]) };
    h.app.run("sketch.line", json!({"points": points, "ids": ids})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    if params.to_string().contains("pitch") {
        h.app.run("parameters.add", json!({"name": "pitch", "expression": "10 mm"})).unwrap();
    }
    let mut all = json!({"bodies": ["Peg"], "path_sketch": "Track", "path": ids, "count": 5, "name": "Row"});
    all.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    let (target, distance) = if closed { ([12.0, 12.0, 0.0], 110.0) } else { ([40.0, 0.0, 0.0], 190.0) };
    if edit {
        h.app.run("solid.pattern.path", all).unwrap();
        h.call("ui.editFeature", json!({"feature": "Row"}));
    } else {
        view_from_top(&mut h, target, distance);
        h.run(&json!([
            {"start": "solid.pattern.path"},
            {"click": {"world": [0, 0, 2]}},
            {"call": "ui.dialogInput", "params": {"index": 1}},
            {"click": {"world": [40, 0, 0]}},
            {"click": {"world": [80, 0, 0]}}
        ]))
        .unwrap();
        let d = h.app.dialog.as_mut().expect("the window");
        assert_eq!(d.inputs[1].items.len(), 2, "{:?}", d.inputs);
        let Kind::PathPattern { count, spacing, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
        *count = all["count"].to_string();
        *spacing = all["spacing"].as_str().expect("a spacing").to_owned();
    }
    view_from_top(&mut h, target, distance);
    h
}

/// Take the mark on the path and move it through the world points `through`, giving what the field
/// reads at each. The button stays down.
fn slide(h: &mut Harness, through: &[[f64; 3]]) -> Vec<String> {
    take(h, "pattern_path");
    let mut read = Vec::new();
    for to in through {
        let (from, to) = (h.ctx.input(|i| i.pointer.latest_pos()).unwrap(), on_screen(h, *to));
        for k in 1..=6 {
            pointer(h, from.lerp(to, k as f32 / 6.0), None);
        }
        read.push(field(h));
    }
    read
}

fn length(h: &Harness) -> f64 {
    h.app.session.doc.eval(&field(h), solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

/// How far along X each body stands, rising.
fn along_x(h: &Harness) -> Vec<i64> {
    let mut x: Vec<i64> = middles(h).iter().map(|p| p.x.round() as i64).collect();
    x.sort_unstable();
    x
}

#[test]
fn sliding_the_second_copy_along_the_path_sets_the_spacing() {
    for edit in [false, true] {
        let mut h = track(edit, false, json!({"spacing": "10 mm"}));
        let (mark, second) = (handle_at("pattern_path").expect("the mark"), on_screen(&mut h, [10.0, 0.0, 0.0]));
        assert!(mark.distance(second) < 1.0, "edit {edit}: at the second copy: {mark:?} {second:?}");
        slide(&mut h, &[[20.0, 0.0, 0.0]]);
        assert!((length(&h) - 20.0).abs() < 1e-9, "edit {edit}: {}", field(&h));
        release(&mut h);
        ok(&mut h);
        assert_eq!(along_x(&h), [0, 20, 40, 60, 80], "edit {edit}: the last copy is 80 mm along");
        let features = h.app.session.doc.features.len();
        h.app.run("edit.undo", json!({})).unwrap();
        if edit {
            assert_eq!(along_x(&h), [0, 10, 20, 30, 40]);
        } else {
            assert_eq!(h.app.session.doc.features.len(), features - 1, "one Undo removes the pattern");
        }
    }
}

#[test]
fn sliding_the_last_copy_along_the_path_sets_the_distance() {
    let mut h = track(true, false, json!({"distance": "40 mm"}));
    let (mark, last) = (handle_at("pattern_path").expect("the mark"), on_screen(&mut h, [40.0, 0.0, 0.0]));
    assert!(mark.distance(last) < 1.0, "at the last copy: {mark:?} {last:?}");
    slide(&mut h, &[[80.0, 0.0, 0.0]]);
    assert!((length(&h) - 80.0).abs() < 1e-9, "{}", field(&h));
    escape(&mut h);
    assert_eq!(field(&h), "40 mm", "Esc puts the distance back, to the letter");
    release(&mut h);
    slide(&mut h, &[[80.0, 0.0, 0.0]]);
    release(&mut h);
    ok(&mut h);
    assert_eq!(along_x(&h), [0, 20, 40, 60, 80]);
}

/// Measured from a start point the copies must stay on the path: the mark stops where the last one
/// reaches the path's end, and what it writes builds.
#[test]
fn the_mark_on_a_path_stops_where_the_last_copy_reaches_its_end() {
    let mut h = track(true, false, json!({"spacing": "10 mm", "start": "0 mm", "count": 4}));
    slide(&mut h, &[[30.0, 0.0, 0.0], [70.0, 0.0, 0.0]]);
    assert!((length(&h) - 100.0 / 3.0).abs() < 1e-3, "{}", field(&h));
    release(&mut h);
    ok(&mut h);
    assert_eq!(along_x(&h), [0, 33, 67, 100]);
}

/// Round a loop the mark follows the pointer past the corner where the path closes, and stops short
/// of a whole loop, which would put the copy back on the original.
#[test]
fn the_mark_goes_round_a_closed_path_and_stops_before_it_closes() {
    let mut h = track(true, true, json!({"spacing": "10 mm", "count": 2}));
    slide(&mut h, &[[25.0, 0.0, 0.0], [25.0, 25.0, 0.0], [0.0, 25.0, 0.0]]);
    assert!((length(&h) - 75.0).abs() < 1e-9, "{}", field(&h));
    slide_on(&mut h, &[[0.0, 1.0, 0.0], [10.0, 0.0, 0.0]]);
    let most = length(&h);
    assert!(most > 95.0 && most < 100.0, "short of the whole loop: {most}");
    slide_on(&mut h, &[[0.0, 1.0, 0.0], [0.0, 20.0, 0.0]]);
    assert!((length(&h) - 80.0).abs() < 1e-9, "and back: {}", field(&h));
    release(&mut h);
    ok(&mut h);
    let far = middles(&h).into_iter().find(|p| p.y > 1.0).expect("the copy");
    assert!(far.dist(cad_values::Vec3::new(0.0, 20.0, 0.0)) < 1e-6, "{far:?}");
}

/// [`slide`] on, with the button still down.
fn slide_on(h: &mut Harness, through: &[[f64; 3]]) {
    for to in through {
        let (from, to) = (h.ctx.input(|i| i.pointer.latest_pos()).unwrap(), on_screen(h, *to));
        for k in 1..=6 {
            pointer(h, from.lerp(to, k as f32 / 6.0), None);
        }
    }
}

#[test]
fn sliding_a_spacing_that_names_a_parameter_changes_the_parameter() {
    let mut h = track(true, false, json!({"spacing": "pitch"}));
    slide(&mut h, &[[20.0, 0.0, 0.0]]);
    release(&mut h);
    ok(&mut h);
    let pitch = h.app.session.doc.eval("pitch", solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((pitch - 20.0).abs() < 1e-9, "{pitch}");
    assert_eq!(along_x(&h), [0, 20, 40, 60, 80]);
}

/// The markers of the copies to leave out are those of the pulled value as well.
#[test]
fn a_pulled_parameter_that_sets_the_quantity_too_gives_every_copy_its_marker() {
    let mut h = ring(true, json!({"alignment": "center", "count": "round(sweep / (30 deg))", "angle": "sweep"}));
    turn(&mut h, 45.0, &[60.0]);
    release(&mut h);
    assert_eq!(field(&h), "sweep = 120 deg");
    h.step(&json!({"widget": "Instances to skip"})).unwrap();
    h.settle();
    let marked: Vec<usize> = (2..=6).filter(|slot| handle_at(&format!("pattern:instance:{slot}")).is_some()).collect();
    assert_eq!(marked, [2, 3, 4]);
}

/// The parameter a spacing names may set the start point too: the mark then moves on with the copies,
/// and the pull reads the pointer where it began, so the spacing doesn't jump to and fro.
#[test]
fn a_pulled_parameter_that_sets_the_start_too_moves_the_mark_with_the_copies() {
    let mut h = track(true, false, json!({"spacing": "pitch", "start": "pitch", "count": 2}));
    let (mark, second) = (handle_at("pattern_path").expect("the mark"), on_screen(&mut h, [20.0, 0.0, 0.0]));
    assert!(mark.distance(second) < 1.0, "{mark:?} {second:?}");
    slide(&mut h, &[[30.0, 0.0, 0.0]]);
    h.frames(4);
    assert!((length(&h) - 20.0).abs() < 1e-9, "{}", field(&h));
    let (mark, second) = (handle_at("pattern_path").expect("the mark"), on_screen(&mut h, [40.0, 0.0, 0.0]));
    assert!(mark.distance(second) < 1.0, "20 mm on from a start 20 mm along: {mark:?} {second:?}");
    // Past half the path the second copy would leave it.
    slide_on(&mut h, &[[45.0, 0.0, 0.0], [60.0, 0.0, 0.0], [95.0, 0.0, 0.0]]);
    h.frames(4);
    let most = length(&h);
    assert!(most > 35.0 && most < 50.0 + 1e-6, "{most}");
    assert!(handle_at("pattern_path").is_some());
    release(&mut h);
    ok(&mut h);
    let pitch = h.app.session.doc.eval("pitch", solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((pitch - most).abs() < 1e-9, "{pitch}");
}

/// No mark where no single copy shows the value: spread evenly, a formula, or a distance measured
/// in a straight line.
#[test]
fn a_path_pattern_has_no_mark_where_its_value_places_no_copy() {
    for params in [
        json!({"even_spacing": true}),
        json!({"spacing": "pitch * 2"}),
        json!({"distance": "40 mm", "spacing_measured": "straight"}),
        json!({"spacing": "10 mm", "count": 1}),
    ] {
        let h = track(true, false, params.clone());
        assert!(h.app.dialog.is_some(), "{params}");
        assert!(handle_at("pattern_path").is_none(), "{params}");
    }
}
