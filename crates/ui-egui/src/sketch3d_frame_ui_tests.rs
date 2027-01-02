//! Real 3D drawing and triad input in a rotated second component occurrence.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec3};
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

#[test]
fn bridge_line_snaps_to_points_on_two_visible_sketch_planes() {
    let mut h = crate::scenario::Harness::new();
    for (name, offset, point) in [("Lower", 10, [10, 20]), ("Upper", 40, [30, 35])] {
        h.app.run("sketch.create", json!({"plane":{"origin":[0,0,offset],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":name})).unwrap();
        h.app.run("sketch.point", json!({"point":point})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let bridge = h.app.run("sketch.create", json!({"plane":"XY","name":"Bridge"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.app.start("sketch.line");
    h.frames(3);
    // Idle selection offers other sketches' points for Project preselection; a sketch tool's
    // ordinary pick stays local, and only the 3D bridge snap (`pick_3d`) reaches across.
    let [x, y] = h.at(&json!({"world":[10,20,10]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(
        crate::viewport::pick(&h.app, &proj, egui::pos2(x as f32, y as f32))
            .iter()
            .all(|hit| { !matches!(hit, crate::viewport::Hit::SketchPoint { sketch, .. } if *sketch != bridge) }),
        "a sketch tool's ordinary pick must keep its local sketch-point scope"
    );
    for p in [[10, 20, 10], [30, 35, 40]] {
        let [x, y] = h.at(&json!({"world":p})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let picked = crate::sketch3d::point_at(&h.app, &proj, egui::pos2(x as f32, y as f32)).unwrap().0;
        assert!(picked.dist(Vec3::new(p[0] as f64, p[1] as f64, p[2] as f64)) < 1e-6, "{picked:?}");
        h.step(&json!({"click":{"world":p}})).unwrap();
    }
    h.step(&json!({"key":"Escape"})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let wire = state.sketch(bridge).unwrap().sketch.wires.first().unwrap();
    assert!(wire.fit[0].dist(Vec3::new(10.0, 20.0, 10.0)) < 1e-6);
    assert!(wire.fit[1].dist(Vec3::new(30.0, 35.0, 40.0)) < 1e-6);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.world_state().unwrap().sketch(bridge).unwrap().sketch.wires.is_empty());
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(h.app.session.world_state().unwrap().sketch(bridge).unwrap().sketch.wires[0].fit, wire.fit);
}

/// Another sketch's point and an active sketch on the same XY plane, so both lie under one cursor.
fn coplanar_foreign_point() -> (crate::scenario::Harness, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    let other = h.app.run("sketch.create", json!({"plane":"XY","name":"Other"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point":[10,20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let active = h.app.run("sketch.create", json!({"plane":"XY","name":"Active"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    (h, other, active)
}

#[test]
fn sketch_tools_never_pick_another_sketchs_point() {
    // Both in plain 2D sketching and while 3D drawing is on (the bridge snap's mode), the
    // sketch-tool pick path must not return a foreign point as a local point plus id.
    for sketch_3d in [false, true] {
        let (mut h, other, active) = coplanar_foreign_point();
        h.app.run("sketch.options", json!({"sketch_3d":sketch_3d})).unwrap();
        h.app.start("sketch.line");
        h.frames(3);
        assert_eq!(crate::sketch3d::drawing(&h.app), sketch_3d);
        let [x, y] = h.at(&json!({"world":[10,20,0]})).unwrap();
        let pos = egui::pos2(x as f32, y as f32);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let hits = crate::viewport::pick(&h.app, &proj, pos);
        assert!(
            !hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::SketchPoint { sketch, .. } if *sketch == other)),
            "sketch_3d={sketch_3d}: pick leaked a point of sketch {other}: {hits:?}"
        );
        let (at, id) = crate::viewport::sketch_point_at(&h.app, &proj, pos).unwrap();
        assert!(id.is_none(), "sketch_3d={sketch_3d}: snapped to foreign point id {id:?}");
        assert!(at.dist(cad_values::Vec2::new(10.0, 20.0)) < 0.5, "{at:?}");
        if !sketch_3d {
            let before = h.app.session.world_state().unwrap().sketch(other).unwrap().sketch.clone();
            // A real 2D line click there creates nothing tied to the other sketch's point.
            h.step(&json!({"click":{"world":[10,20,0]}})).unwrap();
            h.step(&json!({"click":{"world":[40,5,0]}})).unwrap();
            h.step(&json!({"key":"Escape"})).unwrap();
            let state = h.app.session.world_state().unwrap();
            let own = &state.sketch(active).unwrap().sketch;
            assert!(!own.curves.is_empty(), "line was drawn");
            assert_eq!(state.sketch(other).unwrap().sketch, before, "other sketch untouched");
        }
    }
}

#[test]
fn bridge_snap_still_sees_other_sketch_points() {
    let (mut h, other, _) = coplanar_foreign_point();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.start("sketch.line");
    h.frames(3);
    let [x, y] = h.at(&json!({"world":[10,20,0]})).unwrap();
    let pos = egui::pos2(x as f32, y as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(
        crate::viewport::pick_3d(&h.app, &proj, pos)
            .iter()
            .any(|hit| matches!(hit, crate::viewport::Hit::SketchPoint { sketch, .. } if *sketch == other)),
        "the 3D bridge pick offers the other sketch's point"
    );
    let (snapped, kind) = crate::sketch3d::point_at(&h.app, &proj, pos).unwrap();
    assert_eq!(kind, "Pt");
    assert!(snapped.dist(Vec3::new(10.0, 20.0, 0.0)) < 1e-6, "{snapped:?}");
    // Hover highlights the snap target the click will use.
    h.step(&json!({"move":{"world":[10,20,0]}})).unwrap();
    h.frames(2);
    assert!(
        matches!(&h.app.viewport.hover, Some(crate::viewport::Hit::SketchPoint { sketch, .. }) if *sketch == other),
        "{:?}",
        h.app.viewport.hover
    );
}

#[test]
fn second_occurrence_drawn_wire_fit_picks_and_world_drag_stay_aligned() {
    let mut h = crate::scenario::Harness::new();
    let component = h.app.run("component.create", json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    let first = h.app.session.doc.occurrence_of(component).unwrap().id;
    let second = h.app.run("occurrence.copy", json!({"component":component})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"translate":[20,30,40],"axis":[0,0,1],"angle":"90 deg","capture":true})).unwrap();
    h.app.run("component.activate", json!({"component":component,"occurrence":second})).unwrap();
    // The box's corner and sizes are along the world axes (#22426): it fills x 15..17, y 32..34,
    // z 45..55, with a vertex at each end of the wire drawn below.
    h.app.run("solid.box", json!({"corner":[15,32,45],"length":2,"width":2,"height":10,"body_name":"SnapVertices"})).unwrap();
    h.app.run("browser.visibility", json!({"paths":[[first]],"visible":false})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Wire"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.set_origin_shown(false);
    h.settle();
    h.step(&json!({"click":{"handle":"sketch_palette:options_fold"}})).unwrap();
    h.step(&json!({"widget":"3D Sketch"})).unwrap();
    assert!(
        crate::sketch3d::active(&h.app),
        "palette click must enable 3D: raw={:?}, world={:?}, status={:?}, active={:?}",
        h.app.session.model.state().sketch(sketch).unwrap().sketch.view,
        h.app.session.world_state().unwrap().sketch(sketch).unwrap().sketch.view,
        h.app.status,
        h.app.session.active_sketch
    );
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.start("sketch.line");
    h.frames(2);
    // The clickable Line instruction toast covers the fitted lower endpoint. This scenario
    // tests model picks, so dismiss the transient instruction before clicking through that area.
    h.app.status = None;
    h.frames(2);
    for world in [Vec3::new(17.0, 32.0, 45.0), Vec3::new(17.0, 32.0, 55.0)] {
        let [x, y] = h.at(&json!({"world":[world.x,world.y,world.z]})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let screen = egui::pos2(x as f32, y as f32);
        assert!(!crate::scenario::rect_of("toast").is_some_and(|r| r.contains(screen)), "the drawing click must clear the message action");
        let picked = crate::sketch3d::point_at(&h.app, &proj, screen);
        assert!(picked.is_some_and(|(p, _)| p.dist(world) < 1e-5), "world={world:?}, picked={picked:?}, status={:?}", h.app.status);
    }
    h.step(&json!({"click":{"world":[17,32,45]}})).unwrap();
    h.step(&json!({"click":{"world":[17,32,55]}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none());
    let raw = h.app.session.model.state();
    let wire = raw.sketch(sketch).unwrap().sketch.wires.first().expect("actual off-plane clicks create a wire");
    assert!(wire.fit[0].dist(Vec3::new(2.0, 3.0, 5.0)) < 1e-6, "{:?}", wire.fit);
    assert!(wire.fit[1].dist(Vec3::new(2.0, 3.0, 15.0)) < 1e-6, "{:?}", wire.fit);
    let world = h.app.session.world_state().unwrap();
    let shown = &world.sketch(sketch).unwrap().sketch.wires[0];
    assert!(shown.fit[0].dist(Vec3::new(17.0, 32.0, 45.0)) < 1e-6, "{:?}", shown.fit);
    assert!(shown.fit[1].dist(Vec3::new(17.0, 32.0, 55.0)) < 1e-6, "{:?}", shown.fit);
    // A drawn point drags freely in the plane of the view: seen from the front, along X and Z.
    h.call("ui.view", json!({"view":"front"}));
    h.frames(3);
    let before = h.at(&json!({"world":[17,32,45]})).unwrap();
    let after = h.at(&json!({"world":[21,32,45]})).unwrap();
    let history = h.app.session.undo.len();
    h.call("ui.drag", json!({"x0":before[0],"y0":before[1],"x1":after[0],"y1":after[1],"steps":8}));
    let moved = h.app.session.model.state();
    let fit = &moved.sketch(sketch).unwrap().sketch.wires[0].fit;
    assert!(fit[0].dist(Vec3::new(2.0, -1.0, 5.0)) < 1e-5, "{fit:?}");
    assert!(fit[1].dist(Vec3::new(2.0, 3.0, 15.0)) < 1e-6);
    let placed = h.app.session.world_state().unwrap();
    assert!(placed.sketch(sketch).unwrap().sketch.wires[0].fit[0].dist(Vec3::new(21.0, 32.0, 45.0)) < 1e-5);
    assert_eq!(h.app.session.undo.len(), history + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    let restored = h.app.session.model.state();
    assert!(restored.sketch(sketch).unwrap().sketch.wires[0].fit[0].dist(Vec3::new(2.0, 3.0, 5.0)) < 1e-6);
}

#[test]
fn arc_tool_draws_an_exact_3d_arc_off_the_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"corner":[10,0,5],"length":10,"width":10,"height":5,"body_name":"ArcPicks"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Arcs"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.app.start("sketch.arc.three_point");
    h.frames(2);
    h.app.status = None;
    // Three top-face vertices: off the XY sketch plane, so the arc tool draws a 3D arc.
    for p in [[10.0, 0.0, 10.0], [20.0, 10.0, 10.0], [10.0, 10.0, 10.0]] {
        let [x, y] = h.at(&json!({"world": p})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let picked = crate::sketch3d::point_at(&h.app, &proj, egui::pos2(x as f32, y as f32));
        assert!(picked.is_some_and(|(q, _)| (q - Vec3::new(p[0], p[1], p[2])).dist(Vec3::ZERO) < 1e-5), "p={p:?}, picked={picked:?}");
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "three off-plane clicks draw one 3D arc");
    let w = &wires[0];
    let arc = w.arc.expect("the drawn arc is stored exactly");
    assert!(arc.center.dist(Vec3::new(15.0, 5.0, 10.0)) < 1e-6, "{:?}", arc.center);
    assert!((arc.radius - 50.0_f64.sqrt()).abs() < 1e-6, "{}", arc.radius);
    assert_eq!(w.fit.len(), 3);
}

#[test]
fn arc3d_button_starts_its_own_tool() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"corner":[10,0,5],"length":10,"width":10,"height":5,"body_name":"Arc3dBtn"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Arcs"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.app.start("sketch.arc3d");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.arc3d"), "the 3D Arc button starts a tool: {:?}", h.app.status);
    h.frames(2);
    h.app.status = None;
    // Same click order as the 2D arc tool: start, end, then a point on the arc.
    for p in [[10.0, 0.0, 10.0], [10.0, 10.0, 10.0], [20.0, 10.0, 10.0]] {
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    let state = h.app.session.world_state().unwrap();
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "three clicks draw one exact 3D arc");
    let arc = wires[0].arc.expect("the drawn arc is stored exactly");
    assert!(arc.center.dist(Vec3::new(15.0, 5.0, 10.0)) < 1e-6, "{:?}", arc.center);
    assert!((arc.radius - 50.0_f64.sqrt()).abs() < 1e-6, "{}", arc.radius);
    assert!(arc.start.dist(Vec3::new(10.0, 0.0, 10.0)) < 1e-6, "{:?}", arc.start);
    assert!(arc.end.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-6, "{:?}", arc.end);
    // With 3D Sketch off the button is not offered: its tool could only fail.
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Escape ends the tool");
    h.app.run("sketch.options", json!({"sketch_3d": false})).unwrap();
    h.app.start("sketch.arc3d");
    assert!(h.app.tool.is_none(), "3D Arc is disabled while 3D Sketch is off");
}

fn move_kind(h: &crate::scenario::Harness) -> (String, String, String) {
    match h.app.dialog.as_ref().map(|d| d.kind.clone()) {
        Some(crate::dialogs::Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, z, .. })) => (x, y, z),
        _ => panic!("Move/Copy stays open"),
    }
}

fn mm(h: &crate::scenario::Harness, v: &str) -> f64 {
    h.app.session.doc.eval(v, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

fn has(h: &mut crate::scenario::Harness, handle: &str) -> bool {
    h.at(&json!({"handle":format!("move_{handle}")})).is_ok()
}

/// The preference brings back the X Distance arrow alone, and a clicked point's own arrows.
#[test]
fn the_older_handles_preference_keeps_the_arrows_it_had() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.run("sketch.point3d", json!({"point":[10,5,20]})).unwrap();
    let point = h.app.run("sketch.point", json!({"point":[-30,-20]})).unwrap()["point"].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    let [x, y] = h.at(&json!({"world":[10,5,20]})).unwrap();
    let at = egui::pos2(x as f32, y as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    // By default a click selects the point and it has no arrows.
    assert!(crate::sketch3d::click(&mut h.app, &proj, at));
    assert!(crate::sketch3d::handle_points(&h.app, &proj).is_empty());

    h.app.preferences.sketch_move_classic = true;
    let tips = crate::sketch3d::handle_points(&h.app, &proj);
    assert_eq!(tips.iter().map(|(n, _)| *n).collect::<Vec<_>>(), ["x", "y", "z", "plane"]);
    assert!(!crate::sketch3d::drag_start(&h.app, &proj, at));
    let tip = tips[0].1;
    assert!(crate::sketch3d::drag_start(&h.app, &proj, tip));
    crate::sketch3d::drag_to(&mut h.app, &proj, tip + (tip - at));
    crate::sketch3d::drag_end();
    let (_, _, moved) = crate::sketch3d::selected(&h.app).unwrap();
    assert!(moved.x > 10.01, "{moved:?}");
    assert!((moved.y - 5.0).abs() < 1e-6 && (moved.z - 20.0).abs() < 1e-6, "{moved:?}");

    h.step(&json!({"start":"sketch.move"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(3);
    assert!(!has(&mut h, "x") && !has(&mut h, "ball"), "no triad");
    assert!(h.at(&json!({"handle":"arrow"})).is_ok(), "the X Distance arrow");
}

/// A clicked drawn 3D point wears the ring a planar sketch point's selection wears (#26634), so a
/// click reads as selected from any distance.
#[test]
fn a_selected_drawn_3d_point_wears_its_selection_ring() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.run("sketch.point3d", json!({"point":[10,5,20]})).unwrap();
    h.app.run("sketch.point3d", json!({"point":[40,5,20]})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let drawn = |app: &crate::SolveApp| {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(proj.rect), ..Default::default() }, |ui| {
            crate::sketch3d::show(app, &ui.ctx().layer_painter(egui::LayerId::background()), &proj);
        });
        output.textures_delta.clear();
        output.shapes.into_iter().map(|shape| shape.shape).collect::<Vec<egui::Shape>>()
    };
    let rings = |shapes: &[egui::Shape]| {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) if circle.radius == 6.0 && circle.stroke.width == 2.0 && circle.fill == egui::Color32::TRANSPARENT => {
                    Some(circle.center)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(rings(&drawn(&h.app)).is_empty(), "an unselected point wears no ring");
    let at = proj.to_screen(Vec3::new(10.0, 5.0, 20.0)).unwrap();
    assert!(crate::sketch3d::click(&mut h.app, &proj, at));
    let marked = rings(&drawn(&h.app));
    assert_eq!(marked.len(), 1, "the clicked point wears exactly one ring");
    assert!(marked[0].distance(at) < 0.01, "{:?}", marked[0]);
    // Clicking the other point moves the ring to it.
    let other = proj.to_screen(Vec3::new(40.0, 5.0, 20.0)).unwrap();
    assert!(crate::sketch3d::click(&mut h.app, &proj, other));
    let moved = rings(&drawn(&h.app));
    assert_eq!(moved.len(), 1);
    assert!(moved[0].distance(other) < 0.01, "{:?}", moved[0]);
}

/// Seen straight down the Z arrow is drawn up and to the left, and its drag lifts by the drag's length.
#[test]
fn move_copy_triad_in_a_3d_sketch_lifts_and_moves_drawn_points() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let point = h.app.run("sketch.point", json!({"point":[10,5]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.point", json!({"point":[-30,-20]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(3);
    for handle in ["x", "y", "z", "xy", "yz", "xz", "rz", "ball"] {
        assert!(has(&mut h, handle), "the 3D sketch triad shows {handle}");
    }
    assert!(!has(&mut h, "rx") && !has(&mut h, "ry"), "Angle turns about the normal only");
    let [x0, y0] = h.at(&json!({"handle":"move_z"})).unwrap();
    let base = h.at(&json!({"world":[10,5,0]})).unwrap();
    assert!(x0 < base[0] - 20.0 && y0 < base[1] - 20.0, "the head-on Z arrow is drawn up and to the left");
    let along = 40.0 / std::f64::consts::SQRT_2;
    h.call("ui.drag", json!({"x0":x0,"y0":y0,"x1":x0-along,"y1":y0-along,"steps":8}));
    let lift = mm(&h, &move_kind(&h).2);
    assert!(lift > 0.5, "dragging the Z arrow up sets Z Distance: {lift}");
    let history = h.app.session.undo.len();
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let sk = h.app.session.model.state().sketch(sketch).unwrap().sketch.clone();
    let wire =
        sk.wires.iter().find(|w| w.fit.iter().any(|p| (p.x - 10.0).abs() < 1e-6 && (p.y - 5.0).abs() < 1e-6)).expect("the point left the plane");
    assert!((wire.fit[0].z - lift).abs() < 1e-6, "lifted {} mm, Z Distance {lift}", wire.fit[0].z);
    assert_eq!(h.app.session.undo.len(), history + 1, "one undo step");
    // The lifted point is picked by a click in Move/Copy, and moves 5 mm along X.
    h.step(&json!({"start":"sketch.move"})).unwrap();
    h.step(&json!({"click":{"world":[10,5,lift]}})).unwrap();
    let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert_eq!(picked, vec![Sel::SketchPoint { id: format!("{}@0", wire.id) }]);
    if let Some(crate::dialogs::Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *x = "5 mm".into();
    }
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let moved = h.app.session.model.state().sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == wire.id).unwrap().fit[0];
    assert!(moved.dist(cad_values::Vec3::new(15.0, 5.0, lift)) < 1e-6, "{moved:?}");
}

/// In a flat sketch the triad moves things in the sketch plane: X and Y arrows, the XY square,
/// the ring and the ball, and no Z. It travels with the move (it stays its own size): dragging
/// the square sets X and Y Distance, and the triad's centre follows.
#[test]
fn move_copy_triad_in_a_flat_sketch_moves_in_the_plane_and_follows() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    let point = h.app.run("sketch.point", json!({"point":[10,5]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.point", json!({"point":[-30,-20]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(3);
    for handle in ["x", "y", "xy", "rz", "ball"] {
        assert!(has(&mut h, handle), "the flat sketch triad shows {handle}");
    }
    for handle in ["z", "yz", "xz", "rx", "ry"] {
        assert!(!has(&mut h, handle), "no {handle} in a flat sketch");
    }
    let [bx, by] = h.at(&json!({"handle":"move_ball"})).unwrap();
    let [sx, sy] = h.at(&json!({"handle":"move_xy"})).unwrap();
    h.call("ui.drag", json!({"x0":sx,"y0":sy,"x1":sx+60.0,"y1":sy-30.0,"steps":8}));
    let (x, y, z) = move_kind(&h);
    let (dx, dy) = (mm(&h, &x), mm(&h, &y));
    assert!(dx > 0.1 && dy > 0.1 && mm(&h, &z).abs() < 1e-9, "the square moves along X and Y only: {x}, {y}, {z}");
    h.frames(2);
    let [ax, ay] = h.at(&json!({"handle":"move_ball"})).unwrap();
    assert!(ax > bx + 30.0 && ay < by - 10.0, "the triad follows the move: from {bx},{by} to {ax},{ay}");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let st = h.app.session.model.state();
    let p = st.sketch(sketch).unwrap().sketch.points.iter().find(|q| q.id == point).unwrap().pos;
    assert!((p.x - (10.0 + dx)).abs() < 1e-6 && (p.y - (5.0 + dy)).abs() < 1e-6, "{p:?}");
}

/// A picked 3D line has the triad too, at its middle, not only its end points (#26629).
#[test]
fn move_copy_shows_the_triad_for_a_picked_3d_line() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.run("sketch.line3d", json!({"points":[[0,0,0],[20,10,15]]})).unwrap();
    let wire = h.app.session.model.state().sketch(sketch).unwrap().sketch.wires[0].id.clone();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    for named in [None, Some(sketch)] {
        h.step(&json!({"start":"sketch.move"})).unwrap();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id: wire.clone(), sketch: named }];
        h.frames(3);
        for handle in ["x", "y", "z", "ball"] {
            assert!(has(&mut h, handle), "the triad shows {handle} for a 3D line");
        }
        let ball = h.at(&json!({"handle":"move_ball"})).unwrap();
        let middle = h.at(&json!({"world":[10,5,7.5]})).unwrap();
        assert!((ball[0] - middle[0]).det_hypot(ball[1] - middle[1]) < 1.0, "{ball:?} {middle:?}");
        h.step(&json!({"key":"Escape"})).unwrap();
    }
}

/// A 3D line's end selected before Move/Copy opens is its Entities, with the triad on it
/// (#29821): clicked with no tool, and selected as a sketch point with Select 3D Curve Points.
#[test]
fn move_copy_takes_a_3d_point_selected_before_it_opens() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.run("sketch.line3d", json!({"points":[[0,0,0],[20,10,15]]})).unwrap();
    let wire = h.app.session.model.state().sketch(sketch).unwrap().sketch.wires[0].id.clone();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    let end = h.at(&json!({"world":[20,10,15]})).unwrap();
    h.step(&json!({"click":{"world":[20,10,15]}})).unwrap();
    assert_eq!(crate::sketch3d::selected(&h.app).map(|(w, i, _)| (w, i)), Some((wire.clone(), 1)), "the click selects the line's end");
    h.step(&json!({"start":"sketch.move"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::SketchPoint { id: format!("{wire}@1") }]);
    h.frames(3);
    for handle in ["x", "y", "z", "ball"] {
        assert!(has(&mut h, handle), "the triad shows {handle} for the selected end");
    }
    let ball = h.at(&json!({"handle":"move_ball"})).unwrap();
    assert!((ball[0] - end[0]).det_hypot(ball[1] - end[1]) < 1.0, "the triad sits on the end: {ball:?} {end:?}");
    h.step(&json!({"key":"Escape"})).unwrap();

    // The same end as the app's selection, as Select 3D Curve Points picks it.
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(!crate::sketch3d::click(&mut h.app, &proj, proj.rect.left_top()), "a click on nothing clears the drawn point");
    h.app.session.selection = vec![Sel::SketchPoint { id: format!("{sketch}:{wire}:0") }];
    h.step(&json!({"start":"sketch.move"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::SketchPoint { id: format!("{wire}@0") }]);
    h.frames(3);
    assert!(has(&mut h, "ball"), "the triad shows for the selected start");
}

/// A drawn 3D point selected in one sketch is not another sketch's point of the same wire id:
/// editing that other sketch, Move/Copy opens with nothing picked and nothing wears the ring.
#[test]
fn a_3d_point_selected_in_one_sketch_is_not_picked_in_another() {
    let mut h = crate::scenario::Harness::new();
    h.app.session.visibility.origin_hidden = Some(true);
    let mut wires = Vec::new();
    for name in ["A", "B"] {
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
        h.app.run("sketch.line3d", json!({"points":[[0,0,0],[20,10,15]]})).unwrap();
        wires.push(h.app.session.model.state().sketch(sketch).unwrap().sketch.wires[0].id.clone());
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    assert_eq!(wires[0], wires[1], "both sketches have a wire of the same id");
    h.app.run("sketch.edit", json!({"sketch":"A"})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"click":{"world":[20,10,15]}})).unwrap();
    assert!(crate::sketch3d::selected(&h.app).is_some(), "the click selects A's end");
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.edit", json!({"sketch":"B"})).unwrap();
    h.settle();
    assert!(crate::sketch3d::selected(&h.app).is_none(), "A's end is not B's");
    h.step(&json!({"start":"sketch.move"})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "Move/Copy in B picks nothing");
}

/// Shared setup: a box whose top-face vertices sit off the active 3D sketch's XY plane.
fn box_and_3d_sketch(name: &str) -> (crate::scenario::Harness, u64) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"corner":[10,0,5],"length":10,"width":10,"height":5,"body_name":name})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    (h, sketch)
}

/// Three top-face box vertices: off the XY sketch plane, so the 3D tools keep them as world points.
const OFF_PLANE: [[f64; 3]; 3] = [[10.0, 0.0, 10.0], [20.0, 10.0, 10.0], [10.0, 10.0, 10.0]];

#[test]
fn line3d_tool_draws_polyline_off_plane() {
    let (mut h, sketch) = box_and_3d_sketch("Line3dPicks");
    h.app.start("sketch.line3d");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line3d"), "the 3D Line button starts a tool: {:?}", h.app.status);
    h.frames(2);
    h.app.status = None;
    for p in OFF_PLANE {
        let [x, y] = h.at(&json!({"world": p})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let picked = crate::sketch3d::point_at(&h.app, &proj, egui::pos2(x as f32, y as f32));
        assert!(picked.is_some_and(|(q, _)| (q - Vec3::new(p[0], p[1], p[2])).dist(Vec3::ZERO) < 1e-5), "p={p:?}, picked={picked:?}");
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 2, "three off-plane clicks finish as two joined 3D segments");
    let expected = [[Vec3::new(10.0, 0.0, 10.0), Vec3::new(20.0, 10.0, 10.0)], [Vec3::new(20.0, 10.0, 10.0), Vec3::new(10.0, 10.0, 10.0)]];
    for (w, pair) in wires.iter().zip(expected) {
        assert!(w.fit[0].dist(pair[0]) < 1e-6 && w.fit[1].dist(pair[1]) < 1e-6, "{:?}", w.fit);
    }
}

#[test]
fn spline3d_tool_fit_points_off_plane() {
    let (mut h, sketch) = box_and_3d_sketch("Spline3dPicks");
    h.app.start("sketch.spline3d");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.spline3d"), "the 3D Spline button starts a tool: {:?}", h.app.status);
    h.frames(2);
    h.app.status = None;
    for p in OFF_PLANE {
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "three off-plane clicks finish as one 3D spline");
    let w = &wires[0];
    assert_eq!(w.fit.len(), 3, "{:?}", w.fit);
    for (fit, p) in w.fit.iter().zip(OFF_PLANE) {
        assert!(fit.dist(Vec3::new(p[0], p[1], p[2])) < 1e-6, "{:?}", w.fit);
    }
}

#[test]
fn undo_takes_back_the_last_point_of_a_3d_spline_before_a_curve() {
    let (mut h, sketch) = box_and_3d_sketch("Spline3dUndoPoint");
    h.app.start("sketch.spline3d");
    h.frames(2);
    // A missed click: the third point is wrong. Ctrl+Z takes back that point, not a curve, so
    // the spline that finishes passes through the first two only.
    for p in OFF_PLANE {
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "one spline, not undone as a whole");
    assert_eq!(wires[0].fit.len(), 2, "the third point was taken back: {:?}", wires[0].fit);
    for (fit, p) in wires[0].fit.iter().zip(OFF_PLANE) {
        assert!(fit.dist(Vec3::new(p[0], p[1], p[2])) < 1e-6, "{:?}", wires[0].fit);
    }
    // With no point waiting, Ctrl+Z undoes the design as before: the spline goes.
    h.app.start("sketch.spline3d");
    h.frames(2);
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    assert!(state.sketch(sketch).unwrap().sketch.wires.is_empty(), "undo with no pending point removes the finished spline");
}

#[test]
fn points_of_a_half_drawn_3d_spline_do_not_follow_a_switch_of_design() {
    let (mut h, _sketch) = box_and_3d_sketch("Spline3dUndoOtherDesign");
    h.app.start("sketch.spline3d");
    h.frames(2);
    h.step(&json!({"click": {"world": OFF_PLANE[0]}})).unwrap();
    h.step(&json!({"click": {"world": OFF_PLANE[1]}})).unwrap();
    crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
    crate::documents::switch(&mut h.app, 0);
    h.frames(2);
    h.app.start("sketch.spline3d");
    h.frames(2);
    assert!(!crate::sketch3d::undo_spline_point(&h.app), "the other design's points are gone");
}

#[test]
fn the_undo_button_takes_back_the_last_point_of_a_3d_spline_too() {
    let (mut h, sketch) = box_and_3d_sketch("Spline3dUndoButton");
    h.app.start("sketch.spline3d");
    h.frames(2);
    for p in OFF_PLANE {
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    crate::toolbar::FileAction::Undo.run(&mut h.app);
    h.frames(2);
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "one spline, not undone as a whole");
    assert_eq!(wires[0].fit.len(), 2, "the third point was taken back: {:?}", wires[0].fit);
}

#[test]
fn point3d_tool_places_points_and_stays() {
    let (mut h, sketch) = box_and_3d_sketch("Point3dPicks");
    h.app.start("sketch.point3d");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.point3d"), "the 3D Point button starts a tool: {:?}", h.app.status);
    h.frames(2);
    h.app.status = None;
    for p in [OFF_PLANE[0], OFF_PLANE[1]] {
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 2, "two clicks place two drawn 3D points");
    assert!(wires.iter().all(|w| w.fit.len() == 1), "{:?}", wires.iter().map(|w| &w.fit).collect::<Vec<_>>());
    assert!(wires[0].fit[0].dist(Vec3::new(10.0, 0.0, 10.0)) < 1e-6, "{:?}", wires[0].fit);
    assert!(wires[1].fit[0].dist(Vec3::new(20.0, 10.0, 10.0)) < 1e-6, "{:?}", wires[1].fit);
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.point3d"), "the tool stays for the next point");
}

/// 3D Sketch (#19426), in the menu of the Model tab's Sketch panel, asks for no plane. A 3D sketch
/// opens with 3D Line running in it, as one undo step, and the view stays where it was.
#[test]
fn create3d_in_the_sketch_panel_menu_opens_a_3d_sketch_with_3d_line_and_no_plane_to_pick() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"corner":[10,0,5],"length":10,"width":10,"height":5,"body_name":"Create3d"})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    let before = h.app.settled_cam();
    let undo = h.app.session.undo.len();
    // New Sketch stays the panel's only button: 3D Sketch is in the panel's menu.
    assert!(crate::scenario::handle_at("button:sketch.create").is_some());
    assert!(crate::scenario::handle_at("button:sketch.create3d").is_none(), "the default buttons are unchanged");
    h.step(&json!({"click": {"handle": "panel:MODEL:SKETCH"}})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dropdown:sketch.create3d"}})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "3D Sketch asks for no plane");
    let sketch = h.app.session.active_sketch.expect("3D Sketch opens a sketch");
    assert!(crate::sketch3d::active(&h.app), "with 3D Sketch already on");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line3d"), "and 3D Line running: {:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), undo + 1, "as one undo step");
    assert_eq!(h.app.settled_cam(), before, "the view does not turn: there is no plane to face");
    let hint = tr!(h.app, "sketch.hint.line3d_plane", plane = "XY").to_string();
    assert_eq!(h.app.status.as_ref().map(|status| status.0.as_str()), Some(hint.as_str()), "the hint names the plane and the key that changes it");
    // The box's top-face vertices are off the plane the sketch rests on: the line keeps them.
    for p in OFF_PLANE {
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let wires = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().sketch.wires.clone();
    assert_eq!(wires.len(), 2, "three clicks draw two joined 3D segments");
    let expected = [[Vec3::new(10.0, 0.0, 10.0), Vec3::new(20.0, 10.0, 10.0)], [Vec3::new(20.0, 10.0, 10.0), Vec3::new(10.0, 10.0, 10.0)]];
    for (w, pair) in wires.iter().zip(expected) {
        assert!(w.fit[0].dist(pair[0]) < 1e-6 && w.fit[1].dist(pair[1]) < 1e-6, "{:?}", w.fit);
    }
    // Escape ends the tool as in any sketch, and Finish Sketch keeps what was drawn.
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.tool.is_none(), "Escape ends 3D Line");
    h.app.start("sketch.finish");
    h.frames(3);
    assert!(h.app.session.active_sketch.is_none());
    assert_eq!(h.app.session.doc.sketch(sketch).unwrap().wires.len(), 2);
}

/// 3D Sketch started and finished with nothing drawn leaves no empty sketch behind, as Create
/// Sketch does; and Undo takes back a 3D sketch that was started by mistake.
#[test]
fn create3d_left_empty_goes_when_it_finishes_and_undo_takes_it_back() {
    let mut h = crate::scenario::Harness::new();
    h.frames(2);
    h.app.start("sketch.create3d");
    h.frames(2);
    let sketch = h.app.session.active_sketch.expect("3D Sketch opens a sketch");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.start("sketch.finish");
    h.frames(3);
    assert!(h.app.session.active_sketch.is_none());
    assert!(h.app.session.doc.feature(sketch).is_none(), "an empty 3D sketch is not kept");

    let empty = h.app.session.doc.to_json();
    h.app.start("sketch.create3d");
    h.frames(2);
    assert!(h.app.session.active_sketch.is_some());
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert!(h.app.session.active_sketch.is_none(), "Undo leaves the sketch");
    assert_eq!(h.app.session.doc.to_json(), empty);
}

/// With a sketch already open, 3D Sketch finishes it first, as New Sketch does.
#[test]
fn create3d_from_inside_a_sketch_finishes_that_sketch_first() {
    let mut h = crate::scenario::Harness::new();
    let first = h.app.run("sketch.create", json!({"plane":"XY","name":"Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    h.frames(2);
    h.app.start("sketch.create3d");
    h.frames(3);
    let second = h.app.session.active_sketch.expect("the 3D sketch is open");
    assert_ne!(second, first);
    assert!(crate::sketch3d::active(&h.app));
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line3d"), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.sketch(first).unwrap().curves.len(), 4, "the rectangle is kept");
}

/// Snap points in 3D sketches (#11229): hovering a box's top edge wakes its middle, and the 3D
/// Point tool takes the middle itself from just beside it on the edge (a woken point beats the
/// edge it lies on within `snap_wake::ON`).
#[test]
fn point3d_takes_a_model_edges_woken_middle() {
    let (mut h, _) = box_and_3d_sketch("Point3dSnap");
    h.app.start("sketch.point3d");
    h.frames(2);
    h.step(&json!({"move": {"world": [12.5, 0, 10]}})).unwrap();
    assert!(!h.app.viewport.woken.points.is_empty(), "hover {:?}", h.app.viewport.hover);
    let [x, y] = h.at(&json!({"world": [15.02, 0, 10]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let picked = crate::sketch3d::point_at(&h.app, &proj, egui::pos2(x as f32, y as f32));
    assert!(picked.is_some_and(|(q, _)| q.dist(Vec3::new(15.0, 0.0, 10.0)) < 1e-6), "{picked:?}");
}

fn drawn_point_move(copy: bool) -> (crate::scenario::Harness, [f64; 2]) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.run("sketch.point3d", json!({"point":[10,5,20]})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    if let Some(crate::dialogs::Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { copy: c, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *c = copy;
    }
    h.frames(2);
    let at = h.at(&json!({"world":[10,5,20]})).unwrap();
    (h, at)
}

/// The engine refuses copying drawn 3D points, so Create Copy does not take them as picks.
#[test]
fn create_copy_does_not_pick_a_drawn_3d_point() {
    let (mut h, _) = drawn_point_move(false);
    h.step(&json!({"click":{"world":[10,5,20]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "a move picks the drawn point");
    let (mut h, _) = drawn_point_move(true);
    h.step(&json!({"click":{"world":[10,5,20]}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "a copy does not");
}

/// While OK computes, the dialog's inputs hold: a click on a drawn point picks nothing.
#[test]
fn a_drawn_point_click_while_ok_computes_changes_nothing() {
    let (mut h, _) = drawn_point_move(false);
    let (_finish, done) = std::sync::mpsc::channel();
    h.app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: crate::now_ms(),
        cmds: Vec::new(),
        progress: Default::default(),
        quality: Default::default(),
    });
    h.step(&json!({"click":{"world":[10,5,20]}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "the inputs hold");
}

fn flat_move(units: &str) -> crate::scenario::Harness {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    h.app.run("document.units", json!({"units":units})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    let point = h.app.run("sketch.point", json!({"point":[10,5]})).unwrap()["point"].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.move"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(3);
    h
}

fn move_triad_centre(h: &crate::scenario::Harness) -> cad_values::Vec3 {
    let d = h.app.dialog.as_ref().unwrap();
    let pivot = crate::canvas::anchor(&h.app, d).unwrap().0;
    crate::canvas::sketch_move_triad(&h.app, d, pivot).unwrap().center
}

/// A bare number is in the design's units for the command, so for the triad too.
#[test]
fn move_copy_triad_reads_x_in_the_designs_units() {
    let mut h = flat_move("in");
    if let Some(crate::dialogs::Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *x = "1".into();
    }
    let c = move_triad_centre(&h);
    assert!((c.x - (10.0 + 25.4)).abs() < 1e-6 && (c.y - 5.0).abs() < 1e-6, "{c:?}");
}

/// The command turns the picked point about the sketch origin by Angle, then moves it.
#[test]
fn move_copy_triad_sits_where_the_turned_point_lands() {
    let mut h = flat_move("mm");
    if let Some(crate::dialogs::Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { angle, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *angle = "90 deg".into();
    }
    let c = move_triad_centre(&h);
    assert!((c.x + 5.0).abs() < 1e-6 && (c.y - 10.0).abs() < 1e-6, "{c:?}");
}

/// A click or a drag on the triad's Y arrow gives the canvas box the keyboard for Y: a number
/// typed straight after moves along Y, not along X, the field that had it before (#31989).
#[test]
fn move_copy_triad_arrow_gives_the_box_the_keyboard_for_its_distance() {
    // A click, a drag, and a press and release in a frame of their own with no frame of the
    // pointer over the arrow first (input queued while the window is busy).
    for how in ["click", "drag", "queued click"] {
        let mut h = flat_move("mm");
        match how {
            "drag" => h.step(&json!({"drag":[{"gizmo":"y"},{"gizmo":"y","by":[0,8,0]}]})).unwrap(),
            "click" => h.step(&json!({"click":{"gizmo":"y"}})).unwrap(),
            _ => {
                let [x, y] = h.at(&json!({"gizmo":"y"})).unwrap();
                let pos = egui::pos2(x as f32, y as f32);
                let button =
                    |pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                h.frame_with(vec![egui::Event::PointerMoved(pos), button(true), button(false)]);
            }
        }
        h.frames(4);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")), "the box has the keyboard after a {how}");
        h.step(&json!({"text":"15 mm"})).unwrap();
        h.frames(4);
        let Some(crate::dialogs::Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("the sketch move")
        };
        let length = |text: &str| crate::length_input::eval(&h.app.session.doc, text, solidcraft_engine::doc::expr::Kind::Length).ok();
        assert_eq!(y, "15 mm", "typed after a {how} on the Y arrow");
        assert!(length(x).is_some_and(|v| v.abs() < 1e-9), "X stays 0 after a {how} on the Y arrow: {x}");
    }
}

/// Click `points` in turn, each a world point the 3D tools must take as given, within `tol` (a
/// snapped vertex is exact; a point on the sketch plane is as exact as the pixel under it).
fn click_world(h: &mut crate::scenario::Harness, points: &[[f64; 3]], tol: f64) {
    for p in points {
        let [x, y] = h.at(&json!({"world": p})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let screen = egui::pos2(x as f32, y as f32);
        assert!(h.app.viewport.rect.unwrap().shrink(4.0).contains(screen), "p={p:?} is outside the view at {screen:?}");
        let picked = crate::sketch3d::point_at(&h.app, &proj, screen);
        assert!(picked.is_some_and(|(q, _)| q.dist(Vec3::new(p[0], p[1], p[2])) < tol), "p={p:?}, picked={picked:?}");
        h.step(&json!({"click": {"world": p}})).unwrap();
    }
}

#[test]
fn control_spline3d_tool_draws_a_curve_over_its_control_points() {
    let (mut h, sketch) = box_and_3d_sketch("ControlSpline3dPicks");
    h.app.start("sketch.spline3d.control_point");
    assert!(
        h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.spline3d.control_point"),
        "the 3D Control Point Spline entry starts a tool: {:?}",
        h.app.status
    );
    h.frames(2);
    h.app.status = None;
    // Two control points are a line, not this curve: finishing there draws nothing and says so.
    click_world(&mut h, &OFF_PLANE[..2], 1e-5);
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().sketch.wires.is_empty());
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("needs 3 to 500 points")), "{:?}", h.app.status.as_ref().map(|s| &s.0));
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.spline3d.control_point"), "the tool stays for the next curve");
    h.app.status = None;
    click_world(&mut h, &OFF_PLANE, 1e-5);
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "three off-plane clicks finish as one 3D control point spline: {:?}", h.app.status.as_ref().map(|s| &s.0));
    let w = &wires[0];
    assert_eq!(w.control.map(|c| c.degree), Some(3));
    let c: Vec<Vec3> = OFF_PLANE.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    for (fit, p) in w.fit.iter().zip(&c) {
        assert!(fit.dist(*p) < 1e-6, "{:?}", w.fit);
    }
    // Over three control points the curve is their quadratic Bézier: its middle is
    // (P0 + 2 P1 + P2) / 4, a quarter of the way from the chord's middle to the control point.
    let mid = w.pts[(w.pts.len() - 1) / 2];
    assert!(mid.dist((c[0] + c[1] * 2.0 + c[2]) * 0.25) < 1e-6, "{mid:?}");
    // Its control polygon is shown: the control point in the middle is off the curve.
    assert_eq!(crate::sketch3d::control_polygons(&h.app), vec![w.fit.clone()]);
}

#[test]
fn control_point_spline_tool_leaves_the_plane_in_a_3d_sketch() {
    let (mut h, sketch) = box_and_3d_sketch("ControlSplinePlaneOrSpace");
    // Further out than the fitted box, so the plane beside it is in the view.
    h.call("ui.camera", json!({"target":[0,0,5],"distance":200}));
    h.frames(3);
    h.app.start("sketch.spline.control_point");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.spline.control_point"), "{:?}", h.app.status);
    h.frames(2);
    h.app.status = None;
    // Clicks that stay on the plane are the planar tool's: the planar control point spline, as
    // in any sketch.
    let on_plane = [[-30.0, -10.0, 0.0], [-20.0, -25.0, 0.0], [-10.0, -10.0, 0.0]];
    click_world(&mut h, &on_plane, 1e-3);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(3), "the planar tool took the clicks");
    h.step(&json!({"key": "Escape"})).unwrap();
    let planar_curves = {
        use solidcraft_engine::sketch::CurveKind;

        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sketch).unwrap().sketch;
        assert!(sk.wires.is_empty(), "no 3D curve from clicks on the plane");
        let (polygon, curves): (Vec<_>, Vec<_>) = sk.curves.iter().partition(|curve| curve.spline_control_polygon_of.is_some());
        let [spline] = curves.as_slice() else {
            panic!("expected one planar spline, got {curves:?}");
        };
        let CurveKind::Spline { control: true, degree: 3, pts, .. } = &spline.kind else {
            panic!("expected a cubic control point spline, got {:?}", spline.kind);
        };
        assert_eq!(pts.len(), on_plane.len());
        assert_eq!(polygon.len(), pts.len() - 1);
        assert!(polygon.iter().all(|side| side.construction && side.spline_control_polygon_of.as_deref() == Some(spline.id.as_str())));
        for pair in pts.windows(2) {
            assert!(
                polygon.iter().any(|side| matches!(side.kind, CurveKind::Line { a, b } if [a, b] == pair || [b, a] == pair)),
                "missing control polygon side joining {pair:?}"
            );
        }
        sk.curves.clone()
    };
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.spline.control_point"), "the tool stays for the next curve");
    h.app.status = None;
    // Two clicks on the plane, then one on a box vertex above it: the curve leaves the plane, and
    // the points already clicked are its first control points.
    let lifted = [[-30.0, 10.0, 0.0], [-20.0, 25.0, 0.0], OFF_PLANE[2], OFF_PLANE[0]];
    click_world(&mut h, &lifted, 1e-3);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0), "the planar tool handed its points over");
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert_eq!(sk.curves, planar_curves, "the off-plane spline leaves the planar curves unchanged");
    assert_eq!(sk.wires.len(), 1, "{:?}", h.app.status.as_ref().map(|s| &s.0));
    let w = &sk.wires[0];
    assert_eq!(w.control.map(|c| c.degree), Some(3));
    assert_eq!(w.fit.len(), 4);
    // The two points from the plane are where their pixels were; the two vertices are exact.
    for (k, (fit, p)) in w.fit.iter().zip(lifted).enumerate() {
        assert!(fit.dist(Vec3::new(p[0], p[1], p[2])) < if k < 2 { 1e-3 } else { 1e-6 }, "{:?}", w.fit);
    }
    assert!(w.fit[0].z.abs() < 1e-9 && w.fit[1].z.abs() < 1e-9, "{:?}", w.fit);
}

/// #27651: a drawn 3D point drags in the plane of the view, as the centre ball of Move/Copy's triad
/// does. Seen from the front, the XY sketch plane is edge-on: the point moves along X and Z and
/// keeps its Y. (It used to drag parallel to the sketch plane, so here it did not move at all.)
#[test]
fn a_3d_control_point_drags_in_the_view_plane_in_one_undo_step() {
    let (mut h, sketch) = box_and_3d_sketch("ControlSplineDrag");
    let id =
        h.app.run("sketch.spline3d.control_point", json!({"points": [[10, 0, 10], [20, 10, 10], [10, 10, 10], [10, 10, 20]]})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
    h.call("ui.view", json!({"view":"front"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.app.status = None;
    // The control point off the curve drags as any drawn 3D point does.
    let before = h.at(&json!({"world":[20,10,10]})).unwrap();
    let after = h.at(&json!({"world":[24,10,13]})).unwrap();
    let history = h.app.session.undo.len();
    h.call("ui.drag", json!({"x0":before[0],"y0":before[1],"x1":after[0],"y1":after[1],"steps":8}));
    let wire = |h: &crate::scenario::Harness| {
        let state = h.app.session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        sk.wires[sk.wire_index(&id).unwrap()].clone()
    };
    let moved = wire(&h);
    assert!(moved.fit[1].dist(Vec3::new(24.0, 10.0, 13.0)) < 1e-5, "{:?}", moved.fit);
    assert!(moved.fit[0].dist(Vec3::new(10.0, 0.0, 10.0)) < 1e-9 && moved.fit[3].dist(Vec3::new(10.0, 10.0, 20.0)) < 1e-9, "{:?}", moved.fit);
    assert_eq!(moved.control.map(|c| c.degree), Some(3));
    assert_eq!(moved.pts, solidcraft_engine::sketch::control_polyline(&moved.fit, 3));
    assert_eq!(h.app.session.undo.len(), history + 1, "the drag is one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(wire(&h).fit[1].dist(Vec3::new(20.0, 10.0, 10.0)) < 1e-9);
}

/// #27651: the end of a 3D line follows the pointer from every view direction. From the front and
/// from the right the XY sketch plane is edge-on and the end moves up and down; from the top it
/// moves in X and Y and keeps its height. Every target is inside the framed model, so the pointer
/// stays on the view.
#[test]
fn a_3d_line_end_follows_the_pointer_from_the_front_the_right_and_the_top() {
    let (mut h, sketch) = box_and_3d_sketch("LineEndDrag");
    h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [30, 0, 20]]})).unwrap();
    let end = |h: &crate::scenario::Harness| h.app.session.model.state().sketch(sketch).unwrap().sketch.wires[0].fit[1];
    let mut at = [30.0, 0.0, 20.0];
    for (view, to) in [("front", [24.0, 0.0, 14.0]), ("right", [24.0, 6.0, 10.0]), ("top", [27.0, 8.0, 10.0])] {
        h.call("ui.view", json!({"view": view}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(3);
        h.app.status = None;
        let before = h.at(&json!({"world": at})).unwrap();
        let after = h.at(&json!({"world": to})).unwrap();
        let history = h.app.session.undo.len();
        h.call("ui.drag", json!({"x0":before[0],"y0":before[1],"x1":after[0],"y1":after[1],"steps":8}));
        assert!(end(&h).dist(Vec3::new(to[0], to[1], to[2])) < 1e-5, "{view}: {:?}", end(&h));
        assert_eq!(h.app.session.undo.len(), history + 1, "{view}: the drag is one undo step");
        at = to;
    }
    let start = h.app.session.model.state().sketch(sketch).unwrap().sketch.wires[0].fit[0];
    assert!(start.dist(Vec3::ZERO) < 1e-9, "{start:?}");
}

/// #22910: a click repeated on the point just taken adds nothing, so the curve is still drawn.
#[test]
fn a_repeated_click_adds_no_point_to_a_3d_curve() {
    let [a, b, c] = [OFF_PLANE[0], OFF_PLANE[1], OFF_PLANE[2]];
    for cmd in ["sketch.line3d", "sketch.spline3d", "sketch.spline3d.control_point"] {
        let (mut h, sketch) = box_and_3d_sketch("RepeatedClick3d");
        h.app.start(cmd);
        h.frames(2);
        h.app.status = None;
        click_world(&mut h, &[a, b, c, c], 1e-5);
        h.step(&json!({"key": "Escape"})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let wires = &state.sketch(sketch).unwrap().sketch.wires;
        let status = h.app.status.as_ref().map(|s| &s.0);
        assert!(!wires.is_empty(), "{cmd}: {status:?}");
        // A line chain is a wire for each segment, so neighbours are compared within a wire.
        assert!(wires.iter().all(|w| w.fit.windows(2).all(|w| w[0] != w[1])), "{cmd}: {wires:?}");
        let end = wires.last().and_then(|w| w.fit.last());
        assert!(end.is_some_and(|p| p.dist(Vec3::new(c[0], c[1], c[2])) < 1e-5), "{cmd}: {end:?}");
    }
}

/// An empty 3D sketch on `plane` with 3D Line running: nothing to snap to, so every click lands
/// on the tool's drawing plane.
fn line3d_in_an_empty_sketch(plane: serde_json::Value) -> (crate::scenario::Harness, u64) {
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": plane, "name": "DrawPlane"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.frames(3);
    h.app.start("sketch.line3d");
    h.frames(2);
    (h, sketch)
}

fn plane_name(h: &crate::scenario::Harness) -> Option<&'static str> {
    crate::sketch3d::draw_plane(&h.app).map(crate::sketch3d::DrawPlane::name)
}

fn status(h: &crate::scenario::Harness) -> Option<String> {
    h.app.status.as_ref().map(|s| s.0.clone())
}

/// A screen point `dx`, `dy` from the middle of the view.
fn off_centre(h: &crate::scenario::Harness, dx: f32, dy: f32) -> egui::Pos2 {
    h.app.viewport.rect.unwrap().center() + egui::vec2(dx, dy)
}

/// Clicks at `pos` and gives the view the click was made in, to check afterwards that the point
/// it placed is drawn under the pointer.
fn click_at(h: &mut crate::scenario::Harness, pos: egui::Pos2) -> (crate::viewport::Proj, egui::Pos2) {
    let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    h.step(&json!({"click": [pos.x, pos.y]})).unwrap();
    (view, pos)
}

/// [`click_at`] with the suppress-snap keys (Alt) held: the click lands on the drawing plane even
/// where it passes near the X, Y or Z line through the last point.
fn click_on_plane(h: &mut crate::scenario::Harness, pos: egui::Pos2) -> (crate::viewport::Proj, egui::Pos2) {
    let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    h.step(&json!({"click": [pos.x, pos.y], "alt": true})).unwrap();
    (view, pos)
}

/// #24156: Tab steps the 3D Line tool's drawing plane through XY, YZ and ZX. The plane passes
/// through the last point taken, a click that snaps to nothing lands on it at any angle, and
/// neither a click nor turning the view changes it.
#[test]
fn tab_steps_the_3d_line_tools_drawing_plane_and_clicks_land_on_it() {
    let (mut h, sketch) = line3d_in_an_empty_sketch(json!("XY"));
    // The sketch rests on XY, so that is where the tool starts, and it says so.
    assert_eq!(plane_name(&h), Some("XY"));
    assert_eq!(status(&h), Some(tr!(h.app, "sketch.hint.line3d_plane", plane = "XY").to_string()));
    // Before the first point the plane passes through the sketch origin: z = 0.
    let pos = off_centre(&h, -80.0, 40.0);
    let mut clicks = vec![click_on_plane(&mut h, pos)];
    assert_eq!(plane_name(&h), Some("XY"), "a click keeps the plane");

    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(plane_name(&h), Some("YZ"));
    assert_eq!(status(&h), Some(tr!(h.app, "sketch.hint.line3d_plane", plane = "YZ").to_string()));
    // Turning the view leaves the plane as it is: the click lands on YZ through the first point.
    h.step(&json!({"camera": {"yaw": 0.6, "pitch": 0.5}})).unwrap();
    h.frames(2);
    assert_eq!(plane_name(&h), Some("YZ"), "orbit keeps the plane");
    let pos = off_centre(&h, 60.0, -30.0);
    clicks.push(click_on_plane(&mut h, pos));

    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(plane_name(&h), Some("ZX"));
    let pos = off_centre(&h, 20.0, -110.0);
    clicks.push(click_on_plane(&mut h, pos));

    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(plane_name(&h), Some("XY"), "after ZX comes XY again");
    // XY through the third point, which is off the sketch plane: the point stays at its height.
    let pos = off_centre(&h, 120.0, 60.0);
    clicks.push(click_on_plane(&mut h, pos));

    h.step(&json!({"key": "Escape"})).unwrap();
    assert_eq!(plane_name(&h), Some("XY"), "finishing the chain keeps the tool and its plane");
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 3, "four clicks are three joined 3D segments: {:?}", status(&h));
    let ends: Vec<[Vec3; 2]> = wires.iter().map(|w| [w.fit[0], w.fit[1]]).collect();
    // The segments join, and each point is drawn where it was clicked, in the view of that click.
    assert!(ends[0][1] == ends[1][0] && ends[1][1] == ends[2][0], "{ends:?}");
    for (point, (view, pos)) in [ends[0][0], ends[0][1], ends[1][1], ends[2][1]].into_iter().zip(&clicks) {
        assert!(view.to_screen(point).is_some_and(|s| s.distance(*pos) < 0.05), "{point:?} is not under {pos:?}");
    }
    // Each segment lies in its plane, and none of them along an axis: a slanted line in the plane.
    assert!(ends[0][0].z.abs() < 1e-9 && ends[0][1].x == ends[0][0].x, "{:?}", ends[0]);
    assert!(ends[1][1].y == ends[1][0].y, "{:?}", ends[1]);
    assert!(ends[2][1].z == ends[2][0].z && ends[2][1].z.abs() > 1.0, "{:?}", ends[2]);
    let slanted = |p: Vec3, q: Vec3| [(q.x - p.x).abs(), (q.y - p.y).abs(), (q.z - p.z).abs()].iter().filter(|v| **v > 1e-3).count() == 2;
    assert!(ends.iter().all(|[p, q]| slanted(*p, *q)), "{ends:?}");

    // Starting the tool again starts from the sketch's plane again.
    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(plane_name(&h), Some("YZ"));
    h.app.start("sketch.line3d");
    h.frames(2);
    assert_eq!(plane_name(&h), Some("XY"));
}

/// The drawing plane's name beside the cursor is not under the tool at the cursor, and stays 10
/// right of and 14 above the point while that preference is off (#37389).
#[test]
fn the_tool_at_the_cursor_does_not_cover_the_drawing_plane_hint() {
    let (mut h, _) = line3d_in_an_empty_sketch(json!("XY"));
    assert!(!h.app.ui.tool_cursor, "off by default");
    let pos = off_centre(&h, -80.0, 40.0);
    let hint_at = |h: &mut crate::scenario::Harness| {
        h.step(&json!({"move": [pos.x, pos.y]})).unwrap();
        h.frames(2);
        crate::scenario::rect_of("viewport:snap_hint").expect("the plane hint is drawn")
    };
    // Nothing to snap to: the point is on the drawing plane, under the pointer.
    let plain = hint_at(&mut h);
    assert!(plain.left_bottom().distance(pos + egui::vec2(10.0, -14.0)) < 0.5, "{plain:?} by {pos:?}");

    h.app.ui.tool_cursor = true;
    let moved = hint_at(&mut h);
    let badge = crate::scenario::rect_of("viewport:tool_cursor").expect("the badge is drawn");
    assert!(plain.intersects(badge), "the badge {badge:?} is where the hint {plain:?} was");
    assert!(!moved.intersects(badge), "the badge {badge:?} covers the hint {moved:?}");

    h.app.ui.tool_cursor = false;
    assert_eq!(hint_at(&mut h), plain);
}

/// A 3D sketch on XY beside a box 60 mm high, in the home view: the harness, the sketch and the
/// box's upper front corner.
fn beside_a_tall_box() -> (crate::scenario::Harness, u64, Vec3) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":30,"width":24,"height":60,"corner":[0,0,0],"body_name":"Post"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.set_origin_shown(false);
    (h, sketch, Vec3::new(30.0, 0.0, 60.0))
}

/// #45704: Coincident between the end of a 3D line and a corner of a body puts the end on the
/// corner itself. It went to the corner's place on the sketch plane, 60 mm below.
#[test]
fn a_3d_line_end_clicked_onto_a_body_corner_goes_to_the_corner() {
    let (mut h, sketch, corner) = beside_a_tall_box();
    let line = h.app.run("sketch.line3d", json!({"points":[[70,-10,20],[95,-30,45]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.app.start("sketch.constraint.coincident");
    h.frames(2);
    h.step(&json!({"click":{"world":[70,-10,20]}})).unwrap();
    h.step(&json!({"click":{"world":[corner.x, corner.y, corner.z]}})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    let start = sk.wires.iter().find(|w| w.id == line).unwrap().fit[0];
    assert!(start.dist(corner) < 1e-6, "{start:?}: {:?}", h.app.status);
}

/// #45704: over a corner of a body, the marker of Include 3D Geometry stands at the corner, which
/// comes into the sketch where it is, and not at its place on the sketch plane.
#[test]
fn include_3d_marks_a_body_corner_where_it_is() {
    let (mut h, _, corner) = beside_a_tall_box();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    h.app.start("sketch.include_3d");
    h.frames(2);
    h.step(&json!({"move":{"world":[corner.x, corner.y, corner.z]}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.viewport.hover, Some(crate::viewport::Hit::Vertex { .. })), "over the corner: {:?}", h.app.viewport.hover);
    let hint = crate::scenario::rect_of("viewport:snap_hint").expect("the corner's badge is drawn");
    let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let from = |p: Vec3| hint.distance_to_pos(view.to_screen(p).unwrap());
    let below = Vec3::new(corner.x, corner.y, 0.0);
    assert!(from(corner) < 40.0 && from(below) > 80.0, "{hint:?}: {} from the corner, {} from its place on the plane", from(corner), from(below));
}

/// #24156: Tab is the 3D Line tool's key only. In a flat sketch, and for the Line tool of a 3D
/// sketch, there is no drawing plane to step and the tool's hint stays.
#[test]
fn tab_keeps_its_meaning_outside_the_3d_line_tool() {
    for sketch_3d in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"TabElsewhere"})).unwrap();
        h.app.run("sketch.options", json!({"sketch_3d":sketch_3d})).unwrap();
        h.call("ui.view", json!({"view":"home"}));
        h.frames(3);
        h.app.start("sketch.line");
        h.frames(2);
        let before = status(&h);
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(plane_name(&h), None, "sketch_3d={sketch_3d}");
        assert_eq!(status(&h), before, "sketch_3d={sketch_3d}");
        assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line"), "sketch_3d={sketch_3d}");
    }
}

/// #24156: on a sketch plane that is parallel to none of XY, YZ and ZX, the tool draws parallel
/// to the sketch plane until Tab is pressed, and Tab starts at XY.
#[test]
fn the_3d_line_tool_on_a_tilted_sketch_plane_draws_on_it_until_tab() {
    // The plane through the origin spanned by X and (0, 1, 1): on it, y = z.
    let (mut h, sketch) = line3d_in_an_empty_sketch(json!({"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,1]}));
    assert_eq!(plane_name(&h), None);
    assert_eq!(status(&h), Some(tr!(h.app, "sketch.hint.line3d_sketch_plane").to_string()));
    for (dx, dy) in [(-60.0, 30.0), (70.0, -40.0)] {
        let pos = off_centre(&h, dx, dy);
        let _ = click_on_plane(&mut h, pos);
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    {
        let state = crate::open_meshing::session_world(&h.app.session);
        let wires = &state.sketch(sketch).unwrap().sketch.wires;
        assert_eq!(wires.len(), 1, "{:?}", status(&h));
        assert!(wires[0].fit.iter().all(|p| (p.y - p.z).abs() < 1e-9), "both ends are on the sketch plane: {:?}", wires[0].fit);
    }
    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(plane_name(&h), Some("XY"));
    assert_eq!(status(&h), Some(tr!(h.app, "sketch.hint.line3d_plane", plane = "XY").to_string()));
}

/// In a turned component the drawing planes are the component's own, as the axis snap's X, Y and Z
/// are: a sketch on its XY plane starts on XY, and Tab's planes hold its axes, not the model's.
#[test]
fn the_3d_line_tools_planes_follow_a_turned_component() {
    let mut h = crate::scenario::Harness::new();
    let component = h.app.run("component.create", json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    let occurrence = h.app.session.doc.occurrence_of(component).unwrap().id;
    h.app.run("occurrence.ground", json!({"occurrence":occurrence,"grounded":false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"axis":[1,0,0],"angle":"30 deg","capture":true})).unwrap();
    h.app.run("component.activate", json!({"component":component,"occurrence":occurrence})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.frames(3);
    h.app.start("sketch.create3d");
    h.frames(2);
    let sketch = h.app.session.active_sketch.unwrap();
    assert_eq!(plane_name(&h), Some("XY"), "{:?}", status(&h));
    // The component's Y and Z after 30 degrees about X, by hand: (0, cos, sin) and (0, -sin, cos).
    let (cos, sin) = (3.0_f64.sqrt() / 2.0, 0.5);
    let normals = [("XY", Vec3::new(0.0, -sin, cos)), ("YZ", Vec3::X), ("ZX", Vec3::new(0.0, cos, sin))];
    let pos = off_centre(&h, -80.0, 40.0);
    let _ = click_on_plane(&mut h, pos);
    for ((name, _), (dx, dy)) in normals.iter().zip([(60.0, 50.0), (90.0, -60.0), (-40.0, -90.0)]) {
        assert_eq!(plane_name(&h), Some(*name));
        let pos = off_centre(&h, dx, dy);
        let _ = click_on_plane(&mut h, pos);
        h.step(&json!({"key": "Tab"})).unwrap();
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 3, "{:?}", status(&h));
    for (wire, (name, normal)) in wires.iter().zip(normals) {
        let run = wire.fit[1] - wire.fit[0];
        assert!(run.len() > 1.0 && run.dot(normal).abs() < 1e-9 * run.len(), "{name}: {run:?}");
    }
}

/// A point `along` an axis from `from` that shows at least 100 px from it on screen, and a screen
/// point `px` pixels to the side of it, square to the axis as it shows.
fn beside_axis(h: &crate::scenario::Harness, from: Vec3, along: Vec3, px: f32) -> (Vec3, egui::Pos2) {
    let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let start = view.to_screen(from).unwrap();
    let mut reach = 5.0;
    let (to, at) = loop {
        let to = from + along * reach;
        let at = view.to_screen(to).unwrap();
        if at.distance(start) > 100.0 || reach > 1.0e5 {
            break (to, at);
        }
        reach *= 2.0;
    };
    let run = (at - start).normalized();
    (to, at + egui::vec2(-run.y, run.x) * px)
}

/// The axes the sketch's 3D constraints hold its drawn lines along, by line id.
fn held_along(h: &crate::scenario::Harness, sketch: u64) -> Vec<(String, solidcraft_engine::sketch::Axis)> {
    let state = crate::open_meshing::session_world(&h.app.session);
    state
        .sketch(sketch)
        .unwrap()
        .sketch
        .wire_constraints
        .iter()
        .filter_map(|c| match &c.kind {
            solidcraft_engine::sketch::WireConstraintKind::AlongAxis { line, axis } => Some((line.clone(), *axis)),
            _ => None,
        })
        .collect()
}

/// A click of the 3D Line tool a few pixels off the X, Y or Z line through its last point lands on
/// that line, and the segment is made held along that axis; with the suppress-snap keys held it
/// lands on the drawing plane instead. The line and its constraints are one undo step.
#[test]
fn the_3d_line_tool_snaps_to_an_axis_through_its_last_point_and_holds_the_segment_along_it() {
    use solidcraft_engine::sketch::Axis;
    let (mut h, sketch) = line3d_in_an_empty_sketch(json!("XY"));
    let pos = off_centre(&h, -80.0, 40.0);
    let (view, _) = click_at(&mut h, pos);
    // The first click snaps to nothing: it is on XY, z = 0.
    let (o, d) = view.ray(pos);
    let first = o + d * (-o.z / d.z);
    // Along X, then up Z out of the sketch plane: each click a few pixels to the side of the axis.
    let (second, click) = beside_axis(&h, first, Vec3::X, 4.0);
    let _ = click_at(&mut h, click);
    let (third, click) = beside_axis(&h, second, Vec3::Z, 4.0);
    let _ = click_at(&mut h, click);
    // Beside the X line again, with the suppress-snap keys (Alt) held: no axis.
    let (_, click) = beside_axis(&h, third, Vec3::X, 4.0);
    h.step(&json!({"click": [click.x, click.y], "alt": true})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();

    let wires: Vec<(String, [Vec3; 2])> = {
        let state = crate::open_meshing::session_world(&h.app.session);
        state.sketch(sketch).unwrap().sketch.wires.iter().map(|w| (w.id.clone(), [w.fit[0], w.fit[1]])).collect()
    };
    assert_eq!(wires.len(), 3, "{:?}", status(&h));
    let [a, b] = wires[0].1;
    assert!(b.y == a.y && b.z == a.z && (b.x - a.x).abs() > 1.0, "the first segment runs along X: {a:?} {b:?}");
    let [a, b] = wires[1].1;
    assert!(b.x == a.x && b.y == a.y && (b.z - a.z).abs() > 1.0, "the second runs up Z: {a:?} {b:?}");
    let [a, b] = wires[2].1;
    assert!(b.y != a.y || b.z != a.z, "with Alt held the third is off the X line: {a:?} {b:?}");
    assert_eq!(held_along(&h, sketch), vec![(wires[0].0.clone(), Axis::X), (wires[1].0.clone(), Axis::Z)]);

    // One undo takes back the line and the constraints that hold it.
    h.app.run("edit.undo", json!({})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    assert!(state.sketch(sketch).unwrap().sketch.wires.is_empty());
    assert!(state.sketch(sketch).unwrap().sketch.wire_constraints.is_empty());
}

/// Starting 3D Line again in the middle of a chain keeps the chain, and with it the axis its
/// last segment snapped to: finishing the chain still holds that segment along the axis. Two
/// segments along one axis are held by the one constraint call.
#[test]
fn a_restarted_3d_line_tool_keeps_the_axis_snaps_of_its_chain() {
    use solidcraft_engine::sketch::Axis;
    let (mut h, sketch) = line3d_in_an_empty_sketch(json!("XY"));
    let pos = off_centre(&h, -80.0, 40.0);
    let (view, _) = click_at(&mut h, pos);
    let (o, d) = view.ray(pos);
    let first = o + d * (-o.z / d.z);
    let (second, click) = beside_axis(&h, first, Vec3::X, 4.0);
    let _ = click_at(&mut h, click);
    h.app.start("sketch.line3d");
    h.frames(2);
    // On along X past the second point, then finish.
    let (_, click) = beside_axis(&h, second, Vec3::X, 4.0);
    let _ = click_at(&mut h, click);
    h.step(&json!({"key": "Escape"})).unwrap();

    let ids: Vec<String> = {
        let state = crate::open_meshing::session_world(&h.app.session);
        state.sketch(sketch).unwrap().sketch.wires.iter().map(|w| w.id.clone()).collect()
    };
    assert_eq!(ids.len(), 2, "{:?}", status(&h));
    assert_eq!(held_along(&h, sketch), ids.into_iter().map(|id| (id, Axis::X)).collect::<Vec<_>>());
}

/// Draws with 3D Line through `path`, each leg along an axis, then clicks `past` px beyond `meets`
/// as the leg to it runs on screen (short of it when negative), and finishes. Gives the ends of the
/// segments drawn.
fn draw_axis_legs(h: &mut crate::scenario::Harness, sketch: u64, path: &[[f64; 3]], meets: [f64; 3], past: f32) -> Vec<[Vec3; 2]> {
    h.app.start("sketch.line3d");
    // The tool's hint could cover a point clicked below.
    h.app.status = None;
    h.frames(2);
    let at = |h: &crate::scenario::Harness, p: [f64; 3]| {
        let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        view.to_screen(Vec3::new(p[0], p[1], p[2])).unwrap()
    };
    for p in path {
        let pos = at(h, *p);
        let _ = click_at(h, pos);
    }
    let (from, to) = (at(h, *path.last().unwrap()), at(h, meets));
    let _ = click_at(h, to + (to - from).normalized() * past);
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    state.sketch(sketch).unwrap().sketch.wires.iter().map(|w| [w.fit[0], w.fit[1]]).collect()
}

/// #44778: a 3D Line held to an axis lands on the face it comes back to while the cursor is near
/// where they meet, short of it or past it, and stays held along the axis. Farther past, it goes on
/// through the face. The box's front face is y = 0.
#[test]
fn a_3d_line_along_an_axis_lands_on_the_face_it_meets() {
    use solidcraft_engine::sketch::Axis;
    let path = [[12.5, 0.0, 6.5], [12.5, -4.0, 6.5], [16.5, -4.0, 6.5]];
    for (past, lands) in [(-6.0, true), (6.0, true), (25.0, false)] {
        let (mut h, sketch) = box_and_3d_sketch("AxisOntoFace");
        let legs = draw_axis_legs(&mut h, sketch, &path, [16.5, 0.0, 6.5], past);
        assert_eq!(legs.len(), 3, "{past} px: {:?}", status(&h));
        // The first leg leaves the face it starts on.
        assert!(legs[0][0].y.abs() < 1e-9 && (legs[0][1].y + 4.0).abs() < 1e-3, "{past} px: {:?}", legs[0]);
        let [from, to] = legs[2];
        assert!(from.dist(Vec3::new(16.5, -4.0, 6.5)) < 1e-3, "{past} px: {from:?}");
        assert!((to.x - from.x).abs() < 1e-9 && (to.z - from.z).abs() < 1e-9, "{past} px: {from:?} {to:?}");
        if lands {
            assert!(to.y.abs() < 1e-9, "{past} px: {to:?} is not on the face");
        } else {
            assert!(to.y > 0.1, "{past} px: {to:?} did not go on through the face");
        }
        let held: Vec<Axis> = held_along(&h, sketch).into_iter().map(|(_, axis)| axis).collect();
        assert_eq!(held, vec![Axis::X, Axis::Y, Axis::Y], "{past} px");
    }
}

/// #44778: on a round face the line lands on the exact cylinder, not on a facet of its display
/// mesh. With radius 10 about Z and the line at x, the front of the cylinder is at
/// y = -sqrt(100 - x^2). A short first leg off the round face is not pulled back onto it.
#[test]
fn a_3d_line_along_an_axis_lands_on_a_round_face_exactly() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":10,"height":20,"base":[0,0,0],"operation":"new"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"AxisOntoRound"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    let front = |x: f64| -(100.0 - x * x).sqrt();
    let path = [[2.0, front(2.0), 13.0], [2.0, -16.0, 13.0], [6.0, -16.0, 13.0]];
    let legs = draw_axis_legs(&mut h, sketch, &path, [6.0, front(6.0), 13.0], 6.0);
    assert_eq!(legs.len(), 3, "{:?}", status(&h));
    let [from, to] = legs[2];
    assert!((to.x - from.x).abs() < 1e-9 && (to.z - from.z).abs() < 1e-9, "{from:?} {to:?}");
    assert!((to.y - front(to.x)).abs() < 1e-6, "{to:?} is not on the cylinder, whose front is at y = {}", front(to.x));

    // From the same start, a click 8 px out along Y: the leg is as long as it was drawn.
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.start("sketch.line3d");
    h.app.status = None;
    h.frames(2);
    let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let [start, out] = [path[0], path[1]].map(|p| view.to_screen(Vec3::new(p[0], p[1], p[2])).unwrap());
    let _ = click_at(&mut h, start);
    let _ = click_at(&mut h, start + (out - start).normalized() * 8.0);
    h.step(&json!({"key": "Escape"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let wires = &state.sketch(sketch).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1, "{:?}", status(&h));
    let [a, b] = [0, 1].map(|k| view.to_screen(wires[0].fit[k]).unwrap());
    assert!((a.distance(b) - 8.0).abs() < 0.5, "the leg shows {} px long", a.distance(b));
}

/// #44778: a last leg only 6 px long on screen, from a point off the face, still lands on the face,
/// though the leg that starts on the face is free to be as short. So does one from a point nearer the
/// flat face than the display mesh is true to a round one.
#[test]
fn a_short_3d_line_along_an_axis_lands_on_the_face_ahead_of_it() {
    for within_display_tol in [false, true] {
        let (mut h, sketch) = box_and_3d_sketch("AxisShortLeg");
        let view = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let at = |y: f64| view.to_screen(Vec3::new(16.5, y, 6.5)).unwrap();
        let gap = if within_display_tol {
            0.5 * crate::open_meshing::session_world(&h.app.session).body("AxisShortLeg").unwrap().display_tol()
        } else {
            6.0 / f64::from(at(0.0).distance(at(-1.0)))
        };
        let path = [[12.5, 0.0, 6.5], [12.5, -gap, 6.5], [16.5, -gap, 6.5]];
        let legs = draw_axis_legs(&mut h, sketch, &path, [16.5, 0.0, 6.5], 4.0);
        assert_eq!(legs.len(), 3, "{gap} mm: {:?}", status(&h));
        assert!((legs[0][1].y + gap).abs() < 0.1 * gap, "{gap} mm: the first leg leaves the face: {:?}", legs[0]);
        assert!(legs[2][1].y.abs() < 1e-9, "{gap} mm: {:?} is not on the face", legs[2][1]);
    }
}

/// #44778: of the two places a line meets a round face, the one by the point under the cursor is
/// taken, and none on the far side, which is not seen. Radius 10 about Z and the line along Y at
/// x = 6: it meets the cylinder at y = -8 and y = 8.
#[test]
fn an_axis_line_meets_a_round_face_on_the_side_that_is_seen() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":10,"height":20,"base":[0,0,0],"body_name":"Round","operation":"new"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let round = state.body("Round").unwrap();
    let front = Vec3::new(6.0, -8.0, 13.0);
    let side = (0..round.body.face_count()).find(|&i| round.body.point_lies_on_face(i, front, 1e-6).unwrap().is_some()).unwrap();
    // Seen from the front, with the axis snap's point nearer the far side.
    let met = crate::sketch3d::seen_meeting(round, side, front, |_| Some(Vec3::Y), Vec3::new(6.0, 5.0, 13.0), Vec3::Y).unwrap();
    assert!(met.dist(front) < 1e-9, "{met:?}");
    // The point under the cursor is on the seen side, at y = 2, nearer y = 8 than y = -8. At (6, 8)
    // the cylinder faces away: its normal (0.6, 0.8) runs along the look (-0.3, 1), the seen one's not.
    let seen = Vec3::new(96.0_f64.sqrt(), 2.0, 13.0);
    let far = crate::sketch3d::seen_meeting(round, side, seen, |_| Some(Vec3::new(-0.3, 1.0, 0.0)), Vec3::new(6.0, 5.0, 13.0), Vec3::Y);
    assert!(far.is_none(), "{far:?} is on the far side");

    // In a perspective view each point is looked at along its own ray. From an eye at x = 30 the
    // cylinder is seen as far round as x = 100 / 30 = 3.33. The line along X at y = 9.5 meets it at
    // x = sqrt(9.75) = 3.12, just out of sight, though it faces the ray to the seen point (8, 6).
    let (eye, seen, on) = (Vec3::new(30.0, 0.0, 13.0), Vec3::new(8.0, 6.0, 13.0), Vec3::new(4.0, 9.5, 13.0));
    let past = crate::sketch3d::seen_meeting(round, side, seen, |p| Some(p - eye), on, Vec3::X);
    assert!(past.is_none(), "{past:?} is out of sight");
    // Looked at from the same side without perspective, it is in sight.
    let met = crate::sketch3d::seen_meeting(round, side, seen, |_| Some(seen - eye), on, Vec3::X);
    assert!(met.is_some_and(|p| p.dist(Vec3::new(9.75_f64.sqrt(), 9.5, 13.0)) < 1e-6), "{met:?}");
}

/// #44778: in a component turned 20 degrees about Z and moved, the line along the component's own Y
/// lands on the turned face, where the component's y is 0.
#[test]
fn a_3d_line_in_a_turned_component_lands_on_the_face_it_meets() {
    let mut h = crate::scenario::Harness::new();
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"corner":[10,0,5],"length":10,"width":10,"height":5,"body_name":"Turned"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":part,"translate":[5,3,0],"axis":[0,0,1],"angle":"20 deg","capture":true})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"AxisInPart"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    // A point of the component in the world, by hand: turned about Z, then moved. And back.
    let (sin, cos) = cad_geom::det::sin_cos(20.0_f64.to_radians());
    let world = |[x, y, z]: [f64; 3]| [x * cos - y * sin + 5.0, x * sin + y * cos + 3.0, z];
    let own = |p: Vec3| Vec3::new((p.x - 5.0) * cos + (p.y - 3.0) * sin, (p.y - 3.0) * cos - (p.x - 5.0) * sin, p.z);
    let path = [[12.5, 0.0, 6.5], [12.5, -4.0, 6.5], [16.5, -4.0, 6.5]].map(world);
    let legs = draw_axis_legs(&mut h, sketch, &path, world([16.5, 0.0, 6.5]), 6.0);
    assert_eq!(legs.len(), 3, "{:?}", status(&h));
    let to = own(legs[2][1]);
    assert!(to.dist(Vec3::new(16.5, 0.0, 6.5)) < 1e-3 && to.y.abs() < 1e-6, "{to:?} is not where the line meets the face");
}

/// Two lines along the box's top, both ending at x = 20 and running on along +X. The ends are
/// 10 mm apart, so the blend's inner control points are 10/3 mm beyond each end along +X.
#[test]
fn blend_curve3d_tool_joins_two_clicked_curve_ends() {
    let (mut h, sketch) = box_and_3d_sketch("Blend3dPicks");
    for points in [json!([[10, 0, 10], [20, 0, 10]]), json!([[10, 10, 10], [20, 10, 10]])] {
        h.app.run("sketch.line3d", json!({ "points": points })).unwrap();
    }
    let wires = |h: &crate::scenario::Harness| crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().sketch.wires.clone();
    let on = |h: &crate::scenario::Harness| h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.blend_curve3d");
    h.app.start("sketch.blend_curve3d");
    assert!(on(&h), "the 3D Blend Curve entry starts a tool: {:?}", h.app.status);
    h.frames(2);
    h.app.status = None;
    // A click away from every curve end takes nothing and says what to click.
    h.step(&json!({"click": {"world": [15, 0, 10]}})).unwrap();
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("near an end")), "{:?}", h.app.status.as_ref().map(|s| &s.0));
    // Esc lets go of an end already taken, and the tool stays.
    h.step(&json!({"click": {"world": [20, 0, 10]}})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(on(&h), "the tool stays after Esc lets go of the first end");
    assert_eq!(wires(&h).len(), 2);
    h.app.status = None;
    h.step(&json!({"click": {"world": [20, 10, 10]}})).unwrap();
    assert_eq!(wires(&h).len(), 2, "one end is not a curve yet");
    h.step(&json!({"click": {"world": [20, 0, 10]}})).unwrap();
    let all = wires(&h);
    assert_eq!(all.len(), 3, "{:?}", h.app.status.as_ref().map(|s| &s.0));
    let blend = all.iter().find(|w| w.control.is_some()).unwrap();
    let reach = 10.0 / 3.0;
    let want = [[20.0, 10.0, 10.0], [20.0 + reach, 10.0, 10.0], [20.0 + reach, 0.0, 10.0], [20.0, 0.0, 10.0]];
    assert_eq!(blend.fit.len(), 4, "{:?}", blend.fit);
    for (got, want) in blend.fit.iter().zip(want) {
        assert!(got.dist(Vec3::new(want[0], want[1], want[2])) < 1e-6, "{:?}", blend.fit);
    }
    assert!(on(&h), "the tool stays for the next curve");
}

/// An end the tool took is let go when its curve is gone: after an undo removes the second line,
/// a click on the first line's end takes that end first, instead of asking for a blend to a
/// curve that is not there. Esc then lets go of it and the tool stays, as it does for a first end.
#[test]
fn blend_curve3d_tool_lets_go_of_an_end_whose_curve_is_gone() {
    let (mut h, sketch) = box_and_3d_sketch("Blend3dGone");
    for points in [json!([[10, 0, 10], [20, 0, 10]]), json!([[10, 10, 10], [20, 10, 10]])] {
        h.app.run("sketch.line3d", json!({ "points": points })).unwrap();
    }
    let wires = |h: &crate::scenario::Harness| crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().sketch.wires.len();
    let on = |h: &crate::scenario::Harness| h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.blend_curve3d");
    h.app.start("sketch.blend_curve3d");
    h.frames(2);
    h.step(&json!({"click": {"world": [20, 10, 10]}})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(wires(&h), 1, "the undo takes the second line away");
    h.app.status = None;
    h.step(&json!({"click": {"world": [20, 0, 10]}})).unwrap();
    assert_eq!(wires(&h), 1);
    assert!(h.app.status.is_none(), "{:?}", h.app.status.as_ref().map(|s| &s.0));
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(on(&h), "the click took a first end, which Esc lets go of");
}

/// Two 3D lines in one 3D sketch, off every plane and not parallel: returns (harness, sketch, ids).
fn two_skew_3d_lines(name: &str) -> (crate::scenario::Harness, u64, [String; 2]) {
    let (mut h, sketch) = box_and_3d_sketch(name);
    let mut line =
        |a: [i32; 3], b: [i32; 3]| h.app.run("sketch.line3d", json!({"points":[a, b]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    let l1 = line([0, 0, 0], [10, 0, 0]);
    let l2 = line([0, 5, 3], [8, 6, 7]);
    (h, sketch, [l1, l2])
}

/// The unit direction of a drawn 3D line.
fn wire_direction(h: &crate::scenario::Harness, sketch: u64, id: &str) -> Vec3 {
    let state = crate::open_meshing::session_world(&h.app.session);
    let w = state.sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == id).unwrap().clone();
    let d = w.fit[1] - w.fit[0];
    d * (1.0 / d.dist(Vec3::ZERO))
}

/// Select both lines first, then start the constraint: it takes both and adds one 3D constraint.
fn preselected_3d_constraint(name: &str, cmd: &str) -> (crate::scenario::Harness, u64, [String; 2], usize) {
    let (mut h, sketch, ids) = two_skew_3d_lines(name);
    let planar_before = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().sketch.constraints.len();
    h.app.session.selection = ids.iter().map(|id| solidcraft_engine::Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.app.start(cmd);
    h.frames(2);
    (h, sketch, ids, planar_before)
}

#[test]
fn parallel_takes_two_preselected_3d_lines() {
    let (h, sketch, ids, planar_before) = preselected_3d_constraint("Par3dPre", "sketch.constraint.parallel");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    let parallel = sk.wire_constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::WireConstraintKind::Parallel { .. })).count();
    assert_eq!(parallel, 1, "one wire Parallel constraint: {:?} / {:?}", sk.wire_constraints, h.app.status);
    assert_eq!(sk.constraints.len(), planar_before, "planar constraints unchanged");
    let (d1, d2) = (wire_direction(&h, sketch, &ids[0]), wire_direction(&h, sketch, &ids[1]));
    let cross = Vec3::new(d1.y * d2.z - d1.z * d2.y, d1.z * d2.x - d1.x * d2.z, d1.x * d2.y - d1.y * d2.x);
    assert!(cross.dist(Vec3::ZERO) <= 1e-6, "directions are parallel after the solve: {cross:?}");
}

#[test]
fn perpendicular_takes_two_preselected_3d_lines() {
    let (h, sketch, ids, planar_before) = preselected_3d_constraint("Perp3dPre", "sketch.constraint.perpendicular");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    let perpendicular =
        sk.wire_constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::WireConstraintKind::Perpendicular { .. })).count();
    assert_eq!(perpendicular, 1, "one wire Perpendicular constraint: {:?} / {:?}", sk.wire_constraints, h.app.status);
    assert_eq!(sk.constraints.len(), planar_before, "planar constraints unchanged");
    let (d1, d2) = (wire_direction(&h, sketch, &ids[0]), wire_direction(&h, sketch, &ids[1]));
    let dot = d1.x * d2.x + d1.y * d2.y + d1.z * d2.z;
    assert!(dot.abs() <= 1e-6, "directions are perpendicular after the solve: {dot}");
}

/// Select the first 3D line only, start the constraint, then click the middle of the second line
/// (a 3D line or a planar one): the constraint is made from the seeded pick and the click.
fn preselected_one_then_click(name: &str, cmd: &str, planar_second: bool) -> (crate::scenario::Harness, u64, [String; 2], usize) {
    let (mut h, sketch, mut ids) = two_skew_3d_lines(name);
    let mut click = [4.0, 5.5, 5.0];
    if planar_second {
        let made = h.app.run("sketch.line", json!({"points":[[0, 20],[15, 25]]})).unwrap();
        ids[1] = made["curves"][0].as_str().or_else(|| made["curve"].as_str()).unwrap_or_default().to_string();
        click = [7.5, 22.5, 0.0];
    }
    h.frames(2);
    let planar_before = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().sketch.constraints.len();
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: ids[0].clone(), sketch: None }];
    h.app.start(cmd);
    h.frames(2);
    let seeded = h.app.tool.as_ref().map(|t| t.picks.clone());
    assert_eq!(seeded, Some(vec![ids[0].clone()]), "the preselected 3D line seeds the tool's first pick: {:?}", h.app.status);
    h.step(&json!({"click": {"world": click}})).unwrap();
    h.frames(2);
    (h, sketch, ids, planar_before)
}

#[test]
fn parallel_takes_one_preselected_3d_line_then_a_click() {
    let (h, sketch, ids, planar_before) = preselected_one_then_click("Par3dOne", "sketch.constraint.parallel", false);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    let n = sk.wire_constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::WireConstraintKind::Parallel { .. })).count();
    assert_eq!(n, 1, "one wire Parallel: {:?} / {:?}", sk.wire_constraints, h.app.status);
    assert_eq!(sk.constraints.len(), planar_before, "planar constraints unchanged");
    let (d1, d2) = (wire_direction(&h, sketch, &ids[0]), wire_direction(&h, sketch, &ids[1]));
    let cross = Vec3::new(d1.y * d2.z - d1.z * d2.y, d1.z * d2.x - d1.x * d2.z, d1.x * d2.y - d1.y * d2.x);
    assert!(cross.dist(Vec3::ZERO) <= 1e-6, "{cross:?}");
}

#[test]
fn perpendicular_takes_one_preselected_3d_line_then_a_click() {
    let (h, sketch, ids, planar_before) = preselected_one_then_click("Perp3dOne", "sketch.constraint.perpendicular", false);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    let n = sk.wire_constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::WireConstraintKind::Perpendicular { .. })).count();
    assert_eq!(n, 1, "one wire Perpendicular: {:?} / {:?}", sk.wire_constraints, h.app.status);
    assert_eq!(sk.constraints.len(), planar_before, "planar constraints unchanged");
    let (d1, d2) = (wire_direction(&h, sketch, &ids[0]), wire_direction(&h, sketch, &ids[1]));
    assert!((d1.x * d2.x + d1.y * d2.y + d1.z * d2.z).abs() <= 1e-6);
}

#[test]
fn parallel_takes_one_preselected_3d_line_then_a_planar_line() {
    let (h, sketch, ids, planar_before) = preselected_one_then_click("Par3dMixed", "sketch.constraint.parallel", true);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    let n = sk.wire_constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::WireConstraintKind::Parallel { .. })).count();
    assert_eq!(n, 1, "one wire Parallel ({ids:?}): {:?} / {:?}", sk.wire_constraints, h.app.status);
    assert_eq!(sk.constraints.len(), planar_before, "planar constraints unchanged");
    // The planar line lies in the XY plane from (0,20) to (15,25): the 3D line turns to its direction.
    let d1 = wire_direction(&h, sketch, &ids[0]);
    let len = (15.0f64 * 15.0 + 5.0 * 5.0).sqrt();
    let d2 = Vec3::new(15.0 / len, 5.0 / len, 0.0);
    let cross = Vec3::new(d1.y * d2.z - d1.z * d2.y, d1.z * d2.x - d1.x * d2.z, d1.x * d2.y - d1.y * d2.x);
    assert!(cross.dist(Vec3::ZERO) <= 1e-6, "{cross:?}");
}

/// #45724: the MidPoint tool takes a 3D line's end, clicked or selected before, and then a line of
/// the sketch or a body's edge by a click, and the constraint shows its mark. Coincident keeps an end
/// selected before as well.
#[test]
fn the_midpoint_tool_puts_a_3d_line_end_on_a_line_and_on_a_body_edge() {
    let on_line = ([6.0, -30.0, 0.0], Vec3::new(10.0, -30.0, 0.0));
    let on_edge = ([8.0, 0.0, 10.0], Vec3::new(13.0, 0.0, 10.0));
    for ((click, middle), selected) in [(on_line, false), (on_edge, false), (on_line, true), (on_edge, true)] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":26,"width":18,"height":10,"corner":[0,0,0],"body_name":"Slab"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
        h.app.set_origin_shown(false);
        h.app.run("sketch.line", json!({"points":[[0,-30],[20,-30]]})).unwrap();
        let line = h.app.run("sketch.line3d", json!({"points":[[40,-30,12],[60,-40,25]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
        h.call("ui.view", json!({"view":"home"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(3);
        if selected {
            let end = vec![solidcraft_engine::Sel::SketchPoint { id: format!("{sketch}:{line}:0") }];
            for cmd in ["sketch.constraint.coincident", "sketch.constraint.midpoint"] {
                h.app.session.selection = end.clone();
                h.app.start(cmd);
                h.frames(3);
                assert_eq!(h.app.tool.as_ref().map(|t| t.picks.len()), Some(1), "{cmd} keeps the selected end: {:?}", h.app.status);
            }
        } else {
            h.app.start("sketch.constraint.midpoint");
            h.frames(2);
            h.step(&json!({"click":{"world":[40,-30,12]}})).unwrap();
        }
        h.step(&json!({"click":{"world":click}})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(3);
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sketch).unwrap().sketch;
        let [mark] = sk.wire_constraints.as_slice() else { panic!("one 3D constraint: {:?} / {:?}", sk.wire_constraints, h.app.status) };
        assert!(matches!(mark.kind, solidcraft_engine::sketch::WireConstraintKind::Midpoint { .. }), "{mark:?}");
        let drawn = sk.wires.iter().find(|w| w.link.is_none()).unwrap();
        assert!(drawn.fit[0].dist(middle) < 1e-6, "{:?}, not {middle:?}", drawn.fit);
        assert!(crate::sketch_tools::glyph_positions().iter().any(|(g, _)| g == &mark.id), "the constraint shows its mark");
    }
}

/// A tool that cannot take a 3D line does not keep it as a preselected pick (it is dropped, with
/// the selection, as for any curve the tool refuses).
#[test]
fn a_tool_that_refuses_a_3d_line_does_not_keep_it_preselected() {
    // The pick is put straight into the running tool, so the per-frame stale-pick filter
    // (`drop_gone_picks`) is what decides, not the seed: tools that refuse a 3D line drop it,
    // Parallel and Perpendicular keep it, and Coincident, which holds a 3D point on one (#30208).
    for (cmd, kept) in [
        ("sketch.constraint.concentric", false),
        ("sketch.constraint.tangent", true),
        ("sketch.constraint.coincident", true),
        ("sketch.constraint.midpoint", true),
        ("sketch.constraint.parallel", true),
        ("sketch.constraint.perpendicular", true),
    ] {
        let (mut h, _sketch, ids) = two_skew_3d_lines("Refuse3d");
        h.app.start(cmd);
        h.frames(2);
        let Some(tool) = h.app.tool.as_mut() else { panic!("{cmd} did not start: {:?}", h.app.status) };
        tool.picks.push(ids[0].clone());
        h.frames(3);
        let Some(tool) = h.app.tool.as_ref() else { panic!("{cmd} ended: {:?}", h.app.status) };
        assert_eq!(tool.picks.contains(&ids[0]), kept, "{cmd}: picks {:?}", tool.picks);
    }
}

/// A 3D line and an origin axis selected for Tangent: the command refuses that pair, so it is not
/// run behind the user's back with nothing shown; the tool starts as with any other selection.
#[test]
fn a_3d_line_and_an_axis_selected_for_tangent_start_the_tool() {
    let (mut h, sketch, ids) = two_skew_3d_lines("Axis3d");
    h.app.session.selection = vec![
        solidcraft_engine::Sel::SketchCurve { id: ids[0].clone(), sketch: None },
        solidcraft_engine::Sel::Axis { name: "X".into(), feature: None },
    ];
    h.app.start("sketch.constraint.tangent");
    h.frames(2);
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.constraint.tangent"), "the Tangent tool runs: {:?}", h.app.status);
    let state = crate::open_meshing::session_world(&h.app.session);
    assert!(state.sketch(sketch).unwrap().sketch.wire_constraints.is_empty());
}

#[test]
fn mixed_3d_constraint_glyph_is_pickable_and_deletable() {
    let (mut h, sketch, _, _) = preselected_one_then_click("Glyph3d", "sketch.constraint.perpendicular", true);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    let state = crate::open_meshing::session_world(&h.app.session);
    let id = state
        .sketch(sketch)
        .unwrap()
        .sketch
        .wire_constraints
        .iter()
        .find(|c| matches!(c.kind, solidcraft_engine::sketch::WireConstraintKind::Perpendicular { .. }))
        .unwrap()
        .id
        .clone();
    let point = state.sketch(sketch).unwrap().sketch.wire_constraints.iter().find(|c| c.id == id).unwrap().kind.points()[0].clone();
    h.app.ui.constraint_glyphs_selected_only = true;
    let at = state.sketch(sketch).unwrap().sketch.wire_point_at(&point).unwrap();
    h.app.session.selection.clear();
    h.step(&json!({"click": {"world": [at.x, at.y, at.z]}})).unwrap();
    assert!(
        h.app.session.selection.iter().any(|s| matches!(s,
            solidcraft_engine::Sel::SketchPoint { id } if id == &format!("{sketch}:{}:{}", point.wire, point.index)
        )),
        "the endpoint click stores a scoped point selection: {:?}, point {}:{}:{}, tool {:?}",
        h.app.session.selection,
        sketch,
        point.wire,
        point.index,
        h.app.tool.as_ref().map(|t| t.cmd)
    );
    h.frames(3);
    let glyphs = crate::sketch_tools::glyph_positions();
    let positions: Vec<_> = glyphs.iter().filter(|(c, _)| c == &id).collect();
    assert_eq!(positions.len(), 1, "the drawn 3D line carries the mixed constraint badge");
    let at = positions[0].1;
    assert_eq!(crate::sketch_tools::glyph_at(at), Some(id.clone()));
    h.step(&json!({"click":[at.x, at.y]})).unwrap();
    h.step(&json!({"key":"Delete"})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    assert!(!state.sketch(sketch).unwrap().sketch.wire_constraints.iter().any(|c| c.id == id));
}

#[test]
fn tangent_takes_a_3d_line_and_a_2d_circle() {
    let (mut h, sketch) = box_and_3d_sketch("Tan3d2d");
    let circle = h.app.run("sketch.circle.center", json!({"center":[0, 0], "radius": 10})).unwrap()["curves"][0].as_str().unwrap().to_string();
    let line = h.app.run("sketch.line3d", json!({"points":[[-5, 14, 4], [10, 14, 4]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.frames(2);
    h.app.start("sketch.constraint.tangent");
    h.frames(2);
    h.step(&json!({"click": {"world": [2.5, 14.0, 4.0]}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![line.clone()]), "{:?}", h.app.status);
    h.step(&json!({"click": {"world": [0.0, 10.0, 0.0]}})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(
        sk.wire_constraints.iter().any(|c| matches!(
            &c.kind,
            solidcraft_engine::sketch::WireConstraintKind::TangentCurve { curve, target, .. } if curve == &line && target == &circle
        )),
        "expected TangentCurve({line}, {circle}): {:?}",
        sk.wire_constraints
    );
}

#[test]
fn perpendicular_takes_a_preselected_3d_line_and_a_planar_face() {
    let (mut h, sketch) = box_and_3d_sketch("Perp3dFace");
    let line = h.app.run("sketch.line3d", json!({"points":[[5, 5, 12], [12, 8, 20]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.frames(2);
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: line.clone(), sketch: None }];
    h.app.start("sketch.constraint.perpendicular");
    h.frames(2);
    // Click on the top face of the box (corner [10,0,5], length 10, width 10, height 5).
    h.step(&json!({"click": {"world": [15.0, 5.0, 10.0]}})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(
        sk.wire_constraints
            .iter()
            .any(|c| matches!(&c.kind, solidcraft_engine::sketch::WireConstraintKind::PerpendicularToPlane { line: l, .. } if l == &line)),
        "expected PerpendicularToPlane: {:?} / {:?}",
        sk.wire_constraints,
        h.app.status
    );
    let d = wire_direction(&h, sketch, &line);
    assert!(d.x.abs() < 1e-6 && d.y.abs() < 1e-6 && d.z.abs() > 0.999, "line perpendicular to top face: {d:?}");
    let id = sk.wire_constraints.iter().find(|c| c.kind.wires().contains(&line.as_str())).unwrap().id.clone();
    h.frames(2);
    assert!(crate::sketch_tools::glyph_positions().iter().any(|(g, _)| g == &id), "the line shows the constraint's mark");
}

/// A click on an origin axis holds the line to the axis, not to the origin plane behind it, which
/// gave the opposite of what was asked, and the line shows the constraint's mark (#39709).
#[test]
fn a_click_on_an_origin_axis_holds_a_3d_line_to_the_axis() {
    for cmd in ["sketch.constraint.parallel", "sketch.constraint.perpendicular"] {
        let (mut h, sketch) = box_and_3d_sketch("AxisClick");
        let line = h.app.run("sketch.line3d", json!({"points":[[-20, 5, 4], [-12, 9, 9]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
        h.app.set_origin_shown(true);
        h.app.preferences.origin_axes_across_view = true;
        h.call("ui.view", json!({"view":"home"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(3);
        h.app.start(cmd);
        h.frames(2);
        h.step(&json!({"click": {"world": [-16.0, 7.0, 6.5]}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![line.clone()]), "{cmd}: {:?}", h.app.status);
        h.step(&json!({"click": {"world": [0.0, 0.0, 12.0]}})).unwrap();
        h.frames(3);
        let d = wire_direction(&h, sketch, &line);
        let expected = if cmd == "sketch.constraint.parallel" { 1.0 } else { 0.0 };
        assert!((d.z.abs() - expected).abs() < 1e-6, "{cmd}: {d:?}, {:?}", h.app.status);
        let marked = |h: &crate::scenario::Harness| {
            let state = crate::open_meshing::session_world(&h.app.session);
            let on_line: Vec<String> = state
                .sketch(sketch)
                .unwrap()
                .sketch
                .wire_constraints
                .iter()
                .filter(|c| c.kind.wires().contains(&line.as_str()))
                .map(|c| c.id.clone())
                .collect();
            let glyphs = crate::sketch_tools::glyph_positions();
            (on_line.len(), on_line.iter().all(|id| glyphs.iter().any(|(g, _)| g == id)))
        };
        assert_eq!(marked(&h), (1, true), "{cmd}");
    }
}

#[test]
fn included_3d_wire_from_another_sketch_works_in_constraint_tools() {
    let mut h = crate::scenario::Harness::new();
    let s1 = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let l1 = h.app.run("sketch.line", json!({"points":[[0, 10], [20, 10]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();

    let s2 = h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.set_origin_shown(false);

    let inc_link =
        h.app.run("sketch.include_3d", json!({"refs":[{"sketch": s1, "curve": l1}]})).unwrap()["links"][0]["link"].as_str().unwrap().to_string();
    let inc = h.app.session.doc.sketch(s2).unwrap().wires.iter().find(|w| w.link.as_deref() == Some(inc_link.as_str())).unwrap().id.clone();
    let w = h.app.run("sketch.line3d", json!({"points":[[0, 5, 5], [10, 5, 12]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);

    for (cmd, kept) in [
        ("sketch.constraint.concentric", false),
        ("sketch.constraint.tangent", true),
        ("sketch.constraint.coincident", true),
        ("sketch.constraint.midpoint", true),
        ("sketch.constraint.parallel", true),
        ("sketch.constraint.perpendicular", true),
        ("sketch.constraint.collinear", true),
    ] {
        h.app.start(cmd);
        h.frames(2);
        let Some(tool) = h.app.tool.as_mut() else { panic!("{cmd} did not start: {:?}", h.app.status) };
        tool.picks.push(inc.clone());
        h.frames(3);
        let Some(tool) = h.app.tool.as_ref() else { panic!("{cmd} ended: {:?}", h.app.status) };
        assert_eq!(tool.picks.contains(&inc), kept, "{cmd}: picks {:?}", tool.picks);
        h.step(&json!({"key":"Escape"})).unwrap();
    }

    let ext = json!({"sketch": s1, "curve": l1});
    assert_eq!(crate::tools::held_include(&h.app, s2, &ext, "sketch.constraint.perpendicular"), Some((inc.clone(), true)));
    assert_eq!(crate::tools::held_include(&h.app, s2, &ext, "sketch.constraint.equal"), None);

    // Included foreign points must not reuse their Include wire in Coincident (#30282 Project path).
    let ext_pt = json!({"sketch": s1, "point": format!("{l1}.end")});
    h.app.run("sketch.include_3d", json!({"refs": [ext_pt.clone()]})).unwrap();
    assert_eq!(crate::tools::held_include(&h.app, s2, &ext_pt, "sketch.constraint.coincident"), None);

    // Preselection of an external sketch curve seeds the Parallel tool.
    h.app.session.selection = vec![solidcraft_engine::Sel::ExternalSketchCurve { sketch: s1, id: l1.clone() }];
    h.app.start("sketch.constraint.parallel");
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![json!({"sketch": s1, "curve": l1}).to_string()]), "{:?}", h.app.status);
    h.step(&json!({"key":"Escape"})).unwrap();

    // Preselecting the included wire first and clicking the 3D line constrains them Perpendicular.
    h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: inc.clone(), sketch: None }];
    h.app.start("sketch.constraint.perpendicular");
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec![inc]), "{:?}", h.app.status);
    h.step(&json!({"click":{"world":[5.0, 5.0, 8.5]}})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(s2).unwrap().sketch;
    assert!(
        sk.wire_constraints.iter().any(|c| matches!(&c.kind, solidcraft_engine::sketch::WireConstraintKind::Perpendicular { .. })),
        "expected WireConstraintKind::Perpendicular: {:?} / {:?}",
        sk.wire_constraints,
        h.app.status
    );
    let d = wire_direction(&h, s2, &w);
    assert!(d.x.abs() < 1e-6, "3D line perpendicular to included Sketch 1 X-line: {d:?}");
}

#[test]
fn true_3d_constraint_does_not_replace_a_foreign_curve_with_its_projection() {
    let mut h = crate::scenario::Harness::new();
    let source = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let foreign = h.app.run("sketch.line", json!({"points":[[0, 10], [20, 30]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();

    let active = h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let drawn = h.app.run("sketch.line3d", json!({"points":[[2, 2, 4], [18, 8, 14]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.project", json!({"refs":[{"sketch": source, "curve": foreign}]})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);

    h.app.start("sketch.constraint.parallel");
    h.frames(2);
    h.step(&json!({"click":{"world":[10.0, 5.0, 9.0]}})).unwrap();
    h.step(&json!({"click":{"world":[10.0, 20.0, 0.0]}})).unwrap();
    h.frames(2);

    let sk = h.app.session.doc.sketch(active).unwrap();
    assert_eq!(sk.links.iter().filter(|link| link.kind == solidcraft_engine::sketch::LinkKind::Project).count(), 1);
    assert_eq!(sk.links.iter().filter(|link| link.kind == solidcraft_engine::sketch::LinkKind::Include).count(), 1);
    let d = wire_direction(&h, active, &drawn);
    assert!((d.x - d.y).abs() < 1e-6 && d.z.abs() < 1e-6, "drawn line should follow the foreign direction, not its projection: {d:?}");
}

/// A new 3D sketch (the 3D Sketch command) with nothing to snap to, the origin hidden, seen from
/// `view`, with `tool` running.
fn empty_3d_sketch(view: &str, tool: &'static str) -> (crate::scenario::Harness, u64) {
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create3d", json!({})).unwrap()["sketch"].as_u64().unwrap();
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({ "view": view }));
    h.frames(3);
    h.app.start(tool);
    h.frames(2);
    (h, sketch)
}

fn fit_points(h: &crate::scenario::Harness, sketch: u64) -> Vec<Vec<Vec3>> {
    h.app.session.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().map(|w| w.fit.clone()).collect()
}

/// The iso view faces the XY, YZ and ZX planes alike (each normal at cos 1/sqrt 3 to the view), so
/// the sketch plane keeps the clicks; a view turned clearly toward a side draws on that side.
#[test]
fn the_3d_drawing_plane_is_the_sketch_frame_plane_facing_the_view() {
    let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let facing = |plane: &Plane, back: Vec3| cad_geom::sketch::plane_frame_facing(plane, back, Vec3::ZERO, crate::sketch3d::SIDE_MARGIN).unwrap().0;
    let back = |yaw: f64, pitch: f64| solidcraft_viewport::Camera { yaw, pitch, ..Default::default() }.back();
    let iso = (1.0f64 / 2.0f64.sqrt()).det_atan();
    for yaw in [0.25, 0.75, -0.25, -0.75].map(|q| q * std::f64::consts::PI) {
        assert_eq!(facing(&xy, back(yaw, iso)), 0, "iso at yaw {yaw}");
        // The iso view as the app turns to it (pitch 0.615, a hair under the true iso angle).
        assert_eq!(facing(&xy, back(yaw, 0.615)), 0, "app iso at yaw {yaw}");
    }
    // Front (looking along +Y): the ZX plane; Right (along -X): YZ; Top: XY.
    assert_eq!(facing(&xy, Vec3::new(0.0, -1.0, 0.0)), 2);
    assert_eq!(facing(&xy, Vec3::X), 1);
    assert_eq!(facing(&xy, Vec3::Z), 0);
    // 20 degrees above the horizon, looking along +Y: ZX faces at cos 20 = 0.94, XY at sin 20 = 0.34.
    assert_eq!(facing(&xy, back(0.0, 20f64.to_radians())), 2);
    // A sketch frame turned off the world axes uses its own axes, not the world's.
    let tilted = Plane::new(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0).normalized().unwrap(), Vec3::Z).unwrap();
    assert_eq!(facing(&tilted, tilted.normal()), 0);
    assert_eq!(facing(&tilted, tilted.x), 1);
    assert_eq!(facing(&tilted, tilted.y), 2);
}

/// #19426: in a new 3D sketch seen from the front, a 3D Line click that snaps to nothing lands on
/// the ZX plane (y = 0), not on the sketch's XY plane, which the front view sees edge-on. Turning
/// to the top view then draws on the XY plane through the last point taken (z = 20).
#[test]
fn a_3d_line_in_empty_space_draws_on_the_plane_facing_the_view_through_the_last_point() {
    let (mut h, sketch) = empty_3d_sketch("front", "sketch.line3d");
    let first = Vec3::new(10.0, 0.0, 20.0);
    let [x, y] = h.at(&json!({"world":[10, 0, 20]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let (_, name) = crate::sketch3d::drawing_plane(&h.app, "sketch.line3d", &proj).unwrap();
    assert_eq!(name, "ZX");
    // Exactly what main's sketch-plane landing cannot give: the front view's rays run along the
    // XY plane, so before this a click there took no point at all.
    let main_plane = h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane;
    let (o, d) = proj.ray(egui::pos2(x as f32, y as f32));
    assert!(main_plane.intersect_ray(o, d).is_none_or(|p| p.dist(first) > 1.0));
    h.step(&json!({"click":{"world":[10, 0, 20]}})).unwrap();
    h.step(&json!({"click":{"world":[30, 0, 5]}})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let (plane, name) = crate::sketch3d::drawing_plane(&h.app, "sketch.line3d", &proj).unwrap();
    assert_eq!(name, "XY");
    assert!((plane.origin.z - 5.0).abs() < 1e-9, "through the last point: {plane:?}");
    h.step(&json!({"click":{"world":[40, 30, 5]}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    let wires = fit_points(&h, sketch);
    let pts: Vec<Vec3> = wires.iter().flatten().copied().collect();
    // Clicks land on whole pixels, so a point is where it was aimed to a few micrometres; the
    // plane it lands on is exact: y = 0 from the front, z = 5 (the last point's) from the top.
    let want = [first, Vec3::new(30.0, 0.0, 5.0), Vec3::new(40.0, 30.0, 5.0)];
    assert!(want.iter().all(|w| pts.iter().any(|p| p.dist(*w) < 1e-3)), "{wires:?}");
    assert!(pts.iter().all(|p| want.iter().any(|w| p.dist(*w) < 1e-3)), "{wires:?}");
    assert!(pts.iter().filter(|p| p.dist(Vec3::new(40.0, 30.0, 5.0)) < 1e-3).all(|p| (p.z - 5.0).abs() < 1e-9), "{wires:?}");
    assert!(pts.iter().filter(|p| p.dist(Vec3::new(40.0, 30.0, 5.0)) >= 1e-3).all(|p| p.y.abs() < 1e-9), "{wires:?}");
}

/// From the iso view the 3D Point tool lands on the sketch plane, as it did before the drawing
/// plane followed the view: the iso view faces the three planes alike and the sketch plane wins.
#[test]
fn the_iso_view_keeps_3d_clicks_on_the_sketch_plane() {
    let (mut h, sketch) = empty_3d_sketch("iso", "sketch.point3d");
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert_eq!(crate::sketch3d::drawing_plane(&h.app, "sketch.point3d", &proj).unwrap().1, "XY");
    h.step(&json!({"click":{"world":[12, 7, 0]}})).unwrap();
    let st = h.app.session.world_state().unwrap();
    let pts: Vec<Vec3> = st.sketch(sketch).unwrap().sketch.wires.iter().flat_map(|w| w.pts.iter().chain(w.fit.iter()).copied()).collect();
    assert!(pts.iter().any(|p| p.dist(Vec3::new(12.0, 7.0, 0.0)) < 1e-3 && p.z.abs() < 1e-9), "{pts:?}");
}

/// The drawing plane is for the 3D tools of 3D sketches only. A 2D sketch's clicks land on its
/// plane exactly as before from any view, with every tool, and the planar tools in a 3D sketch
/// keep the sketch plane too.
#[test]
fn a_2d_sketch_session_is_unchanged_by_the_3d_drawing_plane() {
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view":"home"}));
    h.frames(2);
    // Turned so the ZX plane faces the view most squarely (20 degrees above the horizon): a 3D
    // sketch's 3D tools would draw on ZX from here.
    h.app.cam.yaw = 0.2;
    h.app.cam.pitch = 20f64.to_radians();
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let flat = h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane;
    assert_eq!(cad_geom::sketch::plane_frame_facing(&flat, proj.cam.back(), flat.origin, crate::sketch3d::SIDE_MARGIN).unwrap().0, 2);
    for tool in [
        "sketch.line",
        "sketch.arc.three_point",
        "sketch.spline.fit_point",
        "sketch.point",
        "sketch.line3d",
        "sketch.arc3d",
        "sketch.spline3d",
        "sketch.spline3d.control_point",
        "sketch.point3d",
    ] {
        let (plane, name) = crate::sketch3d::drawing_plane(&h.app, tool, &proj).unwrap();
        assert_eq!((plane, name), (flat, "Plane"), "{tool} in a 2D sketch");
    }
    assert!(!crate::sketch3d::active(&h.app));
    // A line drawn by clicks lands where the pointer's ray meets the sketch plane (to the pixel).
    h.app.start("sketch.line");
    h.frames(2);
    for p in [[10, 20, 0], [35, 5, 0]] {
        h.step(&json!({"click":{"world":p}})).unwrap();
    }
    h.step(&json!({"key":"Escape"})).unwrap();
    let st = h.app.session.world_state().unwrap();
    let ss = st.sketch(sketch).unwrap();
    let ends: Vec<Vec3> = ss.sketch.points.iter().filter(|q| q.id != "origin").map(|q| ss.plane.to_world(q.pos)).collect();
    for want in [Vec3::new(10.0, 20.0, 0.0), Vec3::new(35.0, 5.0, 0.0)] {
        assert!(ends.iter().any(|p| p.dist(want) < 1e-3), "{want:?} in {ends:?}");
    }
    // The same sketch with 3D Sketch on: its plane was picked, so every tool still takes it.
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.frames(2);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    for tool in PLANAR_TOOLS.into_iter().chain(FREE_TOOLS) {
        // 3D Line names the plane Tab starts from, which is the sketch's own.
        let name = if tool == "sketch.line3d" { "XY" } else { "Plane" };
        assert_eq!(crate::sketch3d::drawing_plane(&h.app, tool, &proj).unwrap(), (flat, name), "{tool} on a picked plane");
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    // A sketch started by 3D Sketch, seen from the same side: only the 3D tools leave its plane.
    h.app.run("sketch.create3d", json!({})).unwrap();
    h.app.cam.yaw = 0.2;
    h.app.cam.pitch = 20f64.to_radians();
    h.frames(2);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    for tool in PLANAR_TOOLS {
        assert_eq!(crate::sketch3d::drawing_plane(&h.app, tool, &proj).unwrap(), (flat, "Plane"), "{tool} in a 3D sketch");
    }
    for tool in FREE_TOOLS {
        assert_eq!(crate::sketch3d::drawing_plane(&h.app, tool, &proj).unwrap().1, "ZX", "{tool} in a 3D sketch");
    }
}

const PLANAR_TOOLS: [&str; 5] = ["sketch.line", "sketch.arc.three_point", "sketch.spline.fit_point", "sketch.point", "sketch.spline.control_point"];
const FREE_TOOLS: [&str; 5] = ["sketch.line3d", "sketch.arc3d", "sketch.spline3d", "sketch.spline3d.control_point", "sketch.point3d"];

/// The height of the plane `tool` draws on from the top view, where it must be XY.
fn height_from_the_top(h: &mut crate::scenario::Harness, tool: &str) -> f64 {
    h.call("ui.view", json!({"view":"top"}));
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let (plane, name) = crate::sketch3d::drawing_plane(&h.app, tool, &proj).unwrap();
    assert_eq!(name, "XY");
    plane.origin.z
}

/// #19426: the 3D Point tool draws through its last point too. A point placed from the front at
/// z = 20 puts the next one, clicked in empty space from the top, at z = 20 and not back at 0.
#[test]
fn a_3d_point_lands_at_the_last_points_height() {
    let (mut h, sketch) = empty_3d_sketch("front", "sketch.point3d");
    h.step(&json!({"click":{"world":[10, 0, 20]}})).unwrap();
    let first = fit_points(&h, sketch)[0][0];
    assert!(first.dist(Vec3::new(10.0, 0.0, 20.0)) < 1e-3, "{first:?}");
    assert!((height_from_the_top(&mut h, "sketch.point3d") - first.z).abs() < 1e-9);
    h.step(&json!({"click":{"world":[40, 30, 20]}})).unwrap();
    let points = fit_points(&h, sketch);
    assert_eq!(points.len(), 2, "{points:?}");
    let second = points[1][0];
    assert!(second.dist(Vec3::new(40.0, 30.0, 20.0)) < 1e-3 && (second.z - first.z).abs() < 1e-9, "{second:?}");
    // Undone, a point is no longer the last one placed: with none left, the origin is.
    for _ in 0..2 {
        h.app.run("edit.undo", json!({})).unwrap();
    }
    h.frames(2);
    assert_eq!(height_from_the_top(&mut h, "sketch.point3d"), 0.0);
}

/// #19426: the last point stays the last one when its curve is finished, and for the next tool,
/// but not in another sketch.
#[test]
fn a_new_3d_curve_starts_at_the_finished_ones_last_point() {
    let (mut h, sketch) = empty_3d_sketch("front", "sketch.line3d");
    h.step(&json!({"click":{"world":[10, 0, 20]}})).unwrap();
    h.step(&json!({"click":{"world":[30, 0, 5]}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line3d"), "the tool stays for the next line");
    let end = fit_points(&h, sketch)[0][1];
    assert!(end.dist(Vec3::new(30.0, 0.0, 5.0)) < 1e-3, "{end:?}");
    assert!((height_from_the_top(&mut h, "sketch.line3d") - end.z).abs() < 1e-9);
    h.step(&json!({"click":{"world":[40, 30, 5]}})).unwrap();
    h.step(&json!({"click":{"world":[50, 10, 5]}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    let wires = fit_points(&h, sketch);
    assert_eq!(wires.len(), 2, "{wires:?}");
    assert!(wires[1].iter().all(|p| (p.z - end.z).abs() < 1e-9), "{wires:?}");
    // A 3D Arc goes on from there, and its third click is then the last point.
    h.app.start("sketch.arc3d");
    h.call("ui.view", json!({"view":"front"}));
    h.frames(3);
    for p in [[-20, 10, 5], [0, 10, 5], [-10, 10, 15]] {
        h.step(&json!({"click":{"world":p}})).unwrap();
    }
    let wires = fit_points(&h, sketch);
    assert_eq!(wires.len(), 3, "{wires:?}");
    assert!(wires[2].iter().all(|p| (p.y - 10.0).abs() < 1e-3), "on the ZX plane through the last point: {wires:?}");
    assert!((height_from_the_top(&mut h, "sketch.spline3d") - 15.0).abs() < 1e-3);
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create3d", json!({})).unwrap();
    assert_eq!(height_from_the_top(&mut h, "sketch.line3d"), 0.0, "a new sketch starts at its origin");
}

/// #19426 with #24156: in a sketch started by 3D Sketch, 3D Line draws on the plane facing the view
/// and the status bar names it, also after the view turns. Tab goes on from that plane, and its
/// choice then stays from any view, through the last point placed, until the tool starts again.
#[test]
fn tab_overrides_the_plane_facing_the_view_until_the_tool_starts_again() {
    let (mut h, _) = empty_3d_sketch("top", "sketch.line3d");
    let named = |h: &crate::scenario::Harness, plane: &str| Some(tr!(h.app, "sketch.hint.line3d_plane", plane = plane).to_string());
    assert_eq!((plane_name(&h), status(&h)), (Some("XY"), named(&h, "XY")));
    h.call("ui.view", json!({"view":"front"}));
    h.frames(3);
    assert_eq!((plane_name(&h), status(&h)), (Some("ZX"), named(&h, "ZX")), "the plane follows the view");
    h.call("ui.view", json!({"view":"right"}));
    h.frames(3);
    assert_eq!(plane_name(&h), Some("YZ"));

    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!((plane_name(&h), status(&h)), (Some("ZX"), named(&h, "ZX")), "Tab goes on from the plane facing the view");
    for view in ["home", "top", "front"] {
        h.call("ui.view", json!({ "view": view }));
        h.frames(3);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let (plane, name) = crate::sketch3d::drawing_plane(&h.app, "sketch.line3d", &proj).unwrap();
        assert_eq!((name, plane_name(&h)), ("ZX", Some("ZX")), "{view}");
        assert!(plane.normal().dot(Vec3::Y).abs() > 1.0 - 1e-12, "{view}: {plane:?}");
        // Tab is 3D Line's own: the other 3D tools still draw on the plane facing the view.
        let other = crate::sketch3d::drawing_plane(&h.app, "sketch.point3d", &proj).unwrap().1;
        assert_eq!(other, if view == "front" { "ZX" } else { "XY" }, "{view}");
    }
    h.call("ui.view", json!({"view":"top"}));
    h.frames(3);
    h.app.start("sketch.line3d");
    h.frames(2);
    assert_eq!(plane_name(&h), Some("XY"));
}

/// #37399: Line, started again from the Sketch tab or with its key in a sketch started by 3D
/// Sketch, is the 3D Line tool the sketch opened with: it names its plane, and Tab steps it.
#[test]
fn line_restarted_in_a_3d_sketch_is_3d_line_with_its_plane_and_tab() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.view", json!({"view":"top"}));
    h.frames(3);
    h.app.start("sketch.create3d");
    h.settle();
    let running = |h: &crate::scenario::Harness| h.app.tool.as_ref().map(|t| t.cmd);
    let named = |h: &crate::scenario::Harness, plane: &str| Some(tr!(h.app, "sketch.hint.line3d_plane", plane = plane).to_string());
    for restart in [json!({"click": {"handle": "button:sketch.line"}}), json!({"key": "L"})] {
        h.step(&json!({"key": "Escape"})).unwrap();
        assert_eq!(running(&h), None, "Escape leaves the tool");
        h.app.ui.tab = "SKETCH".into();
        h.frames(4);
        let shown = crate::scenario::handle_at("button:sketch.line").is_some();
        assert!(shown, "tab {}, context {:?}, tabs {:?}", h.app.ui.tab, h.app.ui.ribbon_context, crate::workspace::visible_tabs(&h.app));
        h.step(&restart).unwrap();
        h.frames(2);
        assert_eq!(running(&h), Some("sketch.line3d"), "{restart}");
        // Seen from the top, the plane facing the view is XY, and Tab goes on to YZ.
        assert_eq!((plane_name(&h), status(&h)), (Some("XY"), named(&h, "XY")), "{restart}");
        h.step(&json!({"key": "Tab"})).unwrap();
        assert_eq!((plane_name(&h), status(&h)), (Some("YZ"), named(&h, "YZ")), "{restart}");
    }
    // Line's button and key still end the tool they started.
    assert!(crate::toolbar::end_running_command(&mut h.app, "sketch.line"));
    assert_eq!(running(&h), None);
}

/// `sketch3d-0.69.0.sc` was saved by SolidCraft 0.69.0: `Sketch1`, started by 3D Sketch, with two 3D
/// lines, and `Picked`, on a plane 25 mm up that faces the front, with 3D turned on and one 3D line.
/// 0.69.0 drew in both on the sketch's plane, whichever way the view faced. The file can't say which
/// of the two was started without a plane, so both keep that: the lines are where they were, every
/// 3D tool draws on the sketch's plane from any side, and saving again marks neither.
#[test]
fn a_3d_sketch_saved_by_0_69_0_opens_unchanged_and_keeps_drawing_on_its_plane() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sketch3d-0.69.0.sc");
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let first = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let picked = Plane::new(v(0.0, 0.0, 25.0), Vec3::X, Vec3::Z).unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.run("doc.open", json!({"path": path})).unwrap();
    h.app.set_origin_shown(false);
    for (sketch, plane, lines) in [
        (1, first, vec![vec![v(0.0, 0.0, 0.0), v(30.0, 0.0, 0.0)], vec![v(30.0, 0.0, 0.0), v(30.0, 20.0, 15.0)]]),
        (2, picked, vec![vec![v(-10.0, 0.0, 30.0), v(-40.0, 0.0, 45.0)]]),
    ] {
        h.app.run("sketch.edit", json!({"sketch": sketch})).unwrap();
        assert_eq!(h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane, plane, "sketch {sketch}");
        assert_eq!(fit_points(&h, sketch), lines, "sketch {sketch}");
        for view in ["top", "front", "right", "home"] {
            h.call("ui.view", json!({"view": view}));
            h.frames(3);
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            for tool in FREE_TOOLS {
                let (drawn, _) = crate::sketch3d::drawing_plane(&h.app, tool, &proj).unwrap();
                let same = drawn.origin.dist(plane.origin) < 1e-9 && drawn.normal().dot(plane.normal()).abs() > 1.0 - 1e-12;
                assert!(same, "{tool} in sketch {sketch} from the {view}: {drawn:?}");
            }
        }
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let saved = h.app.session.doc.to_json();
    assert_eq!((saved.matches("\"three_d\": true").count(), saved.matches("no_plane_chosen").count()), (2, 0), "{saved}");
}
