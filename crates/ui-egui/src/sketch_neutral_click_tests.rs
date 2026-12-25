use crate::scenario::Harness;
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

/// #16994: the point a click places lands where the pointer is. The horizontal or vertical
/// inference turns the line to the axis, and the end of the line moves with it: on a long line
/// at a small angle the end landed millimetres away from the pointer, so the geometry had to be
/// nudged into place afterwards. The inference turns the line only while its end stays within
/// the pointer's reach, the reach every other snap uses.
#[test]
fn a_line_end_that_turns_to_an_axis_stays_within_the_pointer_reach() {
    use cad_values::Vec2;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start": "sketch.line"})).unwrap();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    h.frames(2);
    // The end of the line: 45 mm along and two degrees off the horizontal, near enough for the
    // inference, which turns the line and moves its end about 1.6 mm from the pointer.
    let end = [44.972, 1.570];
    h.step(&json!({"move": {"sketch": end}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"sketch": end}})).unwrap();
    h.frames(2);
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    let placed = sk.points.iter().map(|p| p.pos).find(|p| p.dist(Vec2::ZERO) > 1.0).expect("the line's end is in the sketch");
    let off = placed.dist(Vec2::new(end[0], end[1]));
    assert!(off < 0.5, "the end landed {off} mm from the pointer: {placed:?}");
}

/// A line the pointer holds within the reach of the axis still turns to it, and still gets its
/// Horizontal constraint: the inference is bounded, not gone (#16994).
#[test]
fn a_line_end_within_the_pointer_reach_still_turns_to_the_axis() {
    use cad_values::Vec2;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start": "sketch.line"})).unwrap();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    h.frames(2);
    // 45 mm along and 0.2 mm up: the pointer is within the reach of the horizontal through the
    // start, so the line turns to it.
    let end = [45.0, 0.2];
    h.step(&json!({"move": {"sketch": end}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"sketch": end}})).unwrap();
    h.frames(2);
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    let placed = sk.points.iter().map(|p| p.pos).find(|p| p.dist(Vec2::ZERO) > 1.0).expect("the line's end is in the sketch");
    assert!(placed.y.abs() < 1e-9, "the line is horizontal: {placed:?}");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Horizontal { .. })),
        "the line is constrained: {:?}",
        sk.constraints
    );
}

/// A picture of the view with the line being drawn: where the pointer is (the ring) and where
/// the line's end goes (the band). The evidence for the pull request.
#[test]
fn evidence_the_line_end_lands_away_from_the_pointer() {
    let Ok(dir) = std::env::var("SOLIDCRAFT_16994_EVIDENCE") else { return };
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start": "sketch.line"})).unwrap();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    h.frames(2);
    h.step(&json!({"move": {"sketch": [44.972, 1.570]}})).unwrap();
    h.frames(2);
    let rect = h.app.viewport.rect.expect("the viewport");
    let ctx = crate::fonts::test_context();
    let mut textures = std::collections::HashMap::new();
    let mut last = None;
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            focused: true,
            ..Default::default()
        };
        let app = &mut h.app;
        let output = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        last = Some(output);
    }
    let output = last.expect("a frame");
    std::fs::create_dir_all(&dir).unwrap();
    crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, rect, &textures)
        .save(std::path::Path::new(&dir).join("line-end.png"))
        .unwrap();
}

#[test]
fn repeated_first_point_is_neutral_and_drawing_can_continue() {
    for (command, rest) in [
        ("sketch.rectangle.two_point", vec![[10, 5, 0]]),
        ("sketch.rectangle.center", vec![[10, 5, 0]]),
        ("sketch.rectangle.three_point", vec![[10, 0, 0], [10, 5, 0]]),
        ("sketch.rectangle.center_three_point", vec![[10, 0, 0], [10, 5, 0]]),
        ("sketch.circle.center", vec![[5, 0, 0]]),
        ("sketch.circle.three_point", vec![[10, 0, 0], [5, 5, 0]]),
        ("sketch.line", vec![[10, 5, 0]]),
        ("sketch.polygon.inscribed", vec![[10, 5, 0]]),
        ("sketch.slot.center_to_center", vec![[10, 0, 0], [10, 3, 0]]),
    ] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.cam.distance = 50.0;
        h.step(&json!({"start":command})).unwrap();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let p = h.call("ui.at", json!({"sketch":[0,0]}))["result"].clone();
        h.call("ui.click", json!({"x":p[0],"y":p[1],"double":true}));
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{command}: {:?}", h.app.status);
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "{command}");
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!(h.app.session.undo.len(), undo);
        for point in rest {
            h.step(&json!({"move":{"world":point}})).unwrap();
            if command == "sketch.slot.center_to_center" {
                // The live width editor is placed at the cursor; Enter accepts it.
                h.step(&json!({"key":"Enter"})).unwrap();
            } else {
                h.step(&json!({"click":{"world":point}})).unwrap();
            }
        }
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{command}: {:?}", h.app.status);
        let state = h.app.session.world_state().unwrap();
        assert!(!state.sketches[0].sketch.curves.is_empty(), "{command}: {:?}; {:?}", h.app.tool, h.app.status);
        assert_eq!(h.app.session.undo.len(), undo + 1, "{command}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before, "{command}");
    }
}

/// The square chord on a rectangle's second corner: a corner the square moves loses its snap, a
/// corner that is already square to the first point keeps the place and the snap it was clicked
/// with.
#[test]
fn a_squared_corner_keeps_its_snap_only_where_it_was_clicked() {
    use cad_values::Vec2;
    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center"] {
        let mut tool = super::Tool::for_command(command).unwrap();
        tool.pts.push((Vec2::new(20.0, 0.0), None));
        let snap = Some("on:side:50,30".to_string());
        crate::tool_modifiers::set_square_rectangle(true);
        let kept = super::squared(&tool, (Vec2::new(50.0, 30.0), snap.clone()));
        let moved = super::squared(&tool, (Vec2::new(50.0, 25.0), Some("on:side:50,25".to_string())));
        crate::tool_modifiers::set_square_rectangle(false);
        let free = super::squared(&tool, (Vec2::new(50.0, 25.0), snap.clone()));
        assert_eq!(kept, (Vec2::new(50.0, 30.0), snap.clone()), "{command}: already square");
        assert_eq!(moved, (Vec2::new(50.0, 30.0), None), "{command}: moved to the square");
        assert_eq!(free, (Vec2::new(50.0, 25.0), snap), "{command}: without the chord");
    }
}

/// Circle r 10 at (20, 10), a tool's first click at (-20, -10), then the pointer onto the
/// circle 0.53 mm along the rim from the point a line from the first click would touch it at
/// (#26395). Returns the hovered point, the tangent point and the sketch points after the click.
fn click_near_a_tangent_point(command: &str, align_points: bool) -> (cad_values::Vec2, cad_values::Vec2, Vec<cad_values::Vec2>) {
    use cad_values::Vec2;
    let (o, r, first) = (Vec2::new(20.0, 10.0), 10.0, Vec2::new(-20.0, -10.0));
    let to_first = first - o;
    let turn = (r / to_first.length()).det_acos();
    let along = to_first.y.det_atan2(to_first.x) + turn;
    let tangent = o + Vec2::new(along.det_cos(), along.det_sin()) * r;
    let pointer = o + Vec2::new((along + 0.053).det_cos(), (along + 0.053).det_sin()) * r;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.sketch_align_points = align_points;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [o.x, o.y], "radius": r})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start": command})).unwrap();
    h.step(&json!({"move": {"sketch": [first.x, first.y]}})).unwrap();
    h.step(&json!({"click": {"sketch": [first.x, first.y]}})).unwrap();
    h.frames(2);
    h.step(&json!({"move": {"sketch": [pointer.x, pointer.y]}})).unwrap();
    h.frames(2);
    let at = h.call("ui.at", json!({"sketch": [pointer.x, pointer.y]}))["result"].clone();
    let at = egui::pos2(at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let (hovered, _) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    h.step(&json!({"click": {"sketch": [pointer.x, pointer.y]}})).unwrap();
    h.frames(2);
    if h.app.tool.as_ref().is_some_and(|t| !t.pts.is_empty()) {
        // 3-Point Arc and Slot take one more point, away from the circle.
        h.step(&json!({"move": {"sketch": [-20, 20]}})).unwrap();
        h.step(&json!({"click": {"sketch": [-20, 20]}})).unwrap();
        h.frames(2);
    }
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    (hovered, tangent, sk.points.iter().map(|p| p.pos).collect())
}

/// #26395: a drawing tool's second click lands where its hover showed, with "Line up with other
/// sketch points" off or on. A click takes the tool out of the app while it runs, and with the
/// preference off "no tool" read as the Line tool, so the click took the Line's tangent point.
#[test]
fn a_tools_click_near_a_tangent_point_lands_where_it_hovered_26395() {
    let mut off = Vec::new();
    for command in ["sketch.rectangle.two_point", "sketch.circle.center", "sketch.arc.three_point", "sketch.slot.center_to_center"] {
        for align_points in [false, true] {
            let (hovered, tangent, points) = click_near_a_tangent_point(command, align_points);
            assert!(hovered.dist(tangent) > 0.4, "{command}: the hover is off the tangent point: {hovered:?}");
            let placed = points.iter().copied().min_by(|a, b| a.dist(hovered).total_cmp(&b.dist(hovered))).unwrap();
            if placed.dist(hovered) > 1e-6 {
                off.push(format!("{command}, align {align_points}: placed {placed:?}, hovered {hovered:?}, tangent {tangent:?}"));
            }
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

/// The Line tool keeps its tangent inference on the click, preference off or on.
#[test]
fn a_line_click_near_a_tangent_point_takes_the_tangent_point() {
    for align_points in [false, true] {
        let (hovered, tangent, points) = click_near_a_tangent_point("sketch.line", align_points);
        assert!(hovered.dist(tangent) < 1e-6, "align {align_points}: the hover shows the tangent point: {hovered:?}, {tangent:?}");
        assert!(points.iter().any(|p| p.dist(tangent) < 1e-6), "align {align_points}: no point at {tangent:?}: {points:?}");
    }
}

/// Circle r 10 at (20, 10) and a small circle r 2 at (-40, 25), copied with Cmd+C. Returns the
/// harness, the tangent point on the big circle seen from (-20, -10), and a point on its rim 0.53
/// mm along from it (#29526).
fn copied_circle_near_a_tangent_point(align_points: bool) -> (Harness, solidcraft_kernel::api::record::Vec2, solidcraft_kernel::api::record::Vec2) {
    use solidcraft_kernel::api::record::Vec2;
    let (o, r, end) = (Vec2::new(20.0, 10.0), 10.0, Vec2::new(-20.0, -10.0));
    let to_end = end - o;
    let along = to_end.y.det_atan2(to_end.x) + (r / to_end.length()).det_acos();
    let tangent = o + Vec2::new(along.det_cos(), along.det_sin()) * r;
    let pointer = o + Vec2::new((along + 0.053).det_cos(), (along + 0.053).det_sin()) * r;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.sketch_align_points = align_points;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [o.x, o.y], "radius": r})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [-40, 25], "radius": 2})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"move": {"sketch": [-38, 25]}})).unwrap();
    h.step(&json!({"click": {"sketch": [-38, 25]}})).unwrap();
    h.step(&json!({"key": "C", "cmd": true})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.session.sketch_clipboard.is_some(), "the small circle is copied: {:?}", h.app.status);
    (h, tangent, pointer)
}

/// Draw a line from (-30, -10) to (-20, -10) and leave the chain waiting there.
fn line_chain_waiting_at_minus_20_minus_10(h: &mut Harness) {
    h.step(&json!({"start": "sketch.line"})).unwrap();
    for at in [[-30.0, -10.0], [-20.0, -10.0]] {
        h.step(&json!({"move": {"sketch": at}})).unwrap();
        h.step(&json!({"click": {"sketch": at}})).unwrap();
        h.frames(2);
    }
}

/// End the running tool with the pointer off the view (on the ribbon), so no hover reaches the snap
/// after the one on its way there, which the chain's last point still took.
fn end_the_tool_off_the_view(h: &mut Harness) {
    h.step(&json!({"move": {"sketch": [0, 20]}})).unwrap();
    h.frames(2);
    let rect = h.app.viewport.rect.unwrap();
    h.call("ui.move", json!({"x": rect.center().x, "y": rect.top() - 30.0}));
    h.frames(2);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.tool.is_none(), "the tool has ended");
}

/// The centre of the circle Cmd+V pastes with the pointer at `at`.
fn paste_at(h: &mut Harness, at: solidcraft_kernel::api::record::Vec2) -> solidcraft_kernel::api::record::Vec2 {
    let curves = |h: &mut Harness| h.app.run("sketch.inspect", json!({})).unwrap()["curves"].as_array().cloned().unwrap_or_default();
    let before: Vec<serde_json::Value> = curves(h).iter().map(|c| c["id"].clone()).collect();
    h.step(&json!({"move": {"sketch": [at.x, at.y]}})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "V", "cmd": true})).unwrap();
    h.frames(2);
    let new: Vec<serde_json::Value> = curves(h).into_iter().filter(|c| !before.contains(&c["id"])).collect();
    assert_eq!(new.len(), 1, "one circle pasted: {:?}", h.app.status);
    let c = &new[0]["center_at"];
    solidcraft_kernel::api::record::Vec2::new(c[0].as_f64().unwrap(), c[1].as_f64().unwrap())
}

/// #29526: a Line that ends with its chain waiting and no hover in between (the pointer on the
/// ribbon) leaves nothing for the snap: a later Cmd+V near a circle pastes under the pointer, not
/// on the tangent point seen from the line's old end, with "Line up with other sketch points" off
/// or on.
#[test]
fn a_paste_after_the_line_ended_off_the_view_lands_under_the_pointer_29526() {
    for align_points in [false, true] {
        let (mut h, tangent, pointer) = copied_circle_near_a_tangent_point(align_points);
        line_chain_waiting_at_minus_20_minus_10(&mut h);
        end_the_tool_off_the_view(&mut h);
        let centre = paste_at(&mut h, pointer);
        assert!(centre.dist(tangent) > 0.4, "align {align_points}: pasted on the ended Line's tangent point {tangent:?}: {centre:?}");
        assert!(centre.dist(pointer) < 0.05, "align {align_points}: pasted under the pointer {pointer:?}: {centre:?}");
    }
}

/// #29526: the Dimension tool's hover runs no snap, so its click must not take an earlier tool's
/// points either. After a Line ended off the view, a radius dimension on the big circle whose
/// text is placed by a click on the rim near the old tangent point keeps its text there, not on
/// the tangent point.
#[test]
fn a_dimension_text_after_the_line_ended_lands_under_the_pointer_29526() {
    let (mut h, tangent, pointer) = copied_circle_near_a_tangent_point(false);
    line_chain_waiting_at_minus_20_minus_10(&mut h);
    end_the_tool_off_the_view(&mut h);
    h.step(&json!({"start": "sketch.dimension"})).unwrap();
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.dimension"), "the Dimension tool runs");
    h.step(&json!({"move": {"sketch": [30, 10]}})).unwrap();
    h.step(&json!({"click": {"sketch": [30, 10]}})).unwrap();
    h.frames(2);
    assert!(crate::dim_view::live().is_some(), "the circle's dimension takes the keyboard: {:?}", h.app.status);
    h.step(&json!({"move": {"sketch": [pointer.x, pointer.y]}})).unwrap();
    h.step(&json!({"click": {"sketch": [pointer.x, pointer.y]}})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    // A radius dimension keeps its text relative to the circle's centre.
    let centre = solidcraft_kernel::api::record::Vec2::new(20.0, 10.0);
    let text = centre + sk.constraints.iter().find_map(|c| c.text).unwrap_or_else(|| panic!("a dimension with its text: {:?}", h.app.status));
    assert!(text.dist(tangent) > 0.4, "the text went to the ended Line's tangent point {tangent:?}: {text:?}");
    assert!(text.dist(pointer) < 0.05, "the text is under the pointer {pointer:?}: {text:?}");
}

/// #29215: in a 3D sketch, a corner added with Include 3D Geometry is offered as a 3D point
/// (`{wire}:0`). The Coincident tool takes it as that included point, which holds a 3D line's
/// end where the corner is, not as the model vertex under it, which it would project onto the
/// sketch plane. A tool that takes no 3D point still sees no point there.
#[test]
fn coincident_takes_an_included_3d_corner_as_itself() {
    use crate::viewport::Hit;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    let link = h.app.run("sketch.include_3d", json!({"refs": [{"vertex": [40, 20, 10], "body": "Body1"}]})).unwrap()["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_owned();
    let wire = {
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        let wires = sk.link_wires(&link);
        assert_eq!(wires.len(), 1, "the corner is one included 3D point");
        sk.wires[wires[0]].id.clone()
    };
    let node = Hit::SketchPoint3d { sketch, id: format!("{wire}:0"), at: cad_values::Vec3::new(40.0, 20.0, 10.0) };
    assert_eq!(super::active_entity(&h.app, std::slice::from_ref(&node), "sketch.constraint.coincident"), Some((wire, false)));
    assert_eq!(super::active_entity(&h.app, &[node], "sketch.constraint.horizontal"), None);
}

/// #30208: the Coincident tool takes a drawn 3D line itself, not only its ends: picked with a
/// corner added with Include 3D Geometry, in either order, both picks stand and the line passes
/// through the corner.
#[test]
fn coincident_takes_a_3d_line_and_an_included_corner() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    let line = h.app.run("sketch.line3d", json!({"points": [[1, 1, 12], [60, 30, 15]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    let link = h.app.run("sketch.include_3d", json!({"refs": [{"vertex": [40, 20, 10], "body": "Body1"}]})).unwrap()["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_owned();
    let corner = {
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        sk.wires[sk.link_wires(&link)[0]].id.clone()
    };
    let mut tool = super::Tool::for_command("sketch.constraint.coincident").unwrap();
    for first in [&line, &corner] {
        tool.picks = vec![first.clone()];
        crate::sketch_tools::drop_gone_picks(&h.app, &mut tool);
        assert_eq!(tool.picks, std::slice::from_ref(first), "the first pick stands until the second");
    }
    tool.picks = vec![line.clone(), corner];
    assert!(super::run_pick(&mut h.app, &tool), "the constraint is made");
    let sk = h.app.session.doc.sketch(sketch).unwrap();
    let w = sk.wires.iter().find(|w| w.id == line).unwrap();
    let (a, b) = (w.pts[0], w.pts[w.pts.len() - 1]);
    let c = cad_values::Vec3::new(40.0, 20.0, 10.0);
    let off = (c - a).cross(b - a).len() / (b - a).len();
    assert!(off < 1e-6, "the corner is {off} mm off the line: {a:?} {b:?}");
}
