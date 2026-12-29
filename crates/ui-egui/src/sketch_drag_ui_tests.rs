//! Dragging sketch geometry in the viewport: live frames re-solve the sketch only, letting go
//! brings the model up to date in the drag's one undo step, and the grab stays on the geometry.

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;
use crate::test_support::play;

#[test]
fn text_move_drag_is_one_editable_unit_and_escape_restores_the_gesture() {
    for cancel in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "sketch.create", json!({"plane":"XY"}));
        run(&mut h, "sketch.text", json!({"text":"II","at":[0,0],"height":10}));
        run(&mut h, "sketch.line", json!({"points":[[15,0],[15,10]],"connect":false}));
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 35.0;
        h.frames(3);
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let sk = h.app.session.doc.sketch(1).unwrap();
        let line = sk.curves.last().unwrap().id.clone();
        let neighbor = point(&h, &format!("{line}.start"));
        let polyline = sk.polyline(0);
        let at = (polyline[0] + polyline[1]) * 0.5;
        let a = screen(&mut h, at.x, at.y);
        let b = screen(&mut h, at.x + 3.0, at.y + 2.0);
        let mut path = vec![a];
        path.extend(steps(a, b, 6));
        press_and_move(&mut h, &path);
        assert!(h.app.viewport.text_drag.is_some());
        assert_ne!(h.app.session.doc.to_json(), before);
        if cancel {
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        release(&mut h, b);
        assert!(h.app.viewport.text_drag.is_none());
        assert_eq!(h.app.session.active_sketch, Some(1));
        assert!(point(&h, &format!("{line}.start")).dist(neighbor) < 1e-9);
        if cancel {
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.undo.len(), undo);
        } else {
            assert_eq!(h.app.session.undo.len(), undo + 1);
            let sk = h.app.session.doc.sketch(1).unwrap();
            let solidcraft_engine::sketch::LinkSource::Text { at, .. } = &sk.links[0].source else { panic!() };
            assert!(at.dist(Vec2::new(3.0, 2.0)) < 0.02, "{at:?}");
            run(&mut h, "edit.undo", json!({}));
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }
}

/// A drag from inside the selected text's frame moves the text, also from the space between its
/// letters, where only a press on a letter did before: one undo step, no selection box (#8835).
#[test]
fn a_selected_text_moves_when_dragged_from_between_its_letters() {
    let (mut h, gap) = two_letters(true);
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, gap.x, gap.y);
    let b = screen(&mut h, gap.x + 3.0, gap.y + 2.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 6));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.text_drag.is_some() && h.app.viewport.boxsel.is_none());
    release(&mut h, b);
    assert!(text_at(&h).dist(Vec2::new(3.0, 2.0)) < 0.02, "{:?}", text_at(&h));
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

/// Empty space outside a selected text's frame, and between the letters of a text that isn't
/// selected, still starts a selection box, and the text stays where it is.
#[test]
fn elsewhere_a_drag_from_empty_space_draws_a_selection_box() {
    for selected in [true, false] {
        let (mut h, gap) = two_letters(selected);
        let from = if selected { gap + Vec2::new(12.0, 0.0) } else { gap };
        h.call("ui.camera", json!({"target":[from.x,from.y,0.0],"distance":55}));
        let a = screen(&mut h, from.x, from.y);
        let b = screen(&mut h, from.x + 3.0, from.y + 2.0);
        let mut path = vec![a];
        path.extend(steps(a, b, 6));
        press_and_move(&mut h, &path);
        assert!(h.app.viewport.boxsel.is_some() && h.app.viewport.text_drag.is_none(), "selected: {selected}");
        release(&mut h, b);
        assert_eq!(text_at(&h), Vec2::ZERO, "selected: {selected}");
    }
}

/// "II" (10 mm) seen from the top, selected or not, and the middle of its outlines: the space
/// between the two letters.
fn two_letters(selected: bool) -> (Harness, Vec2) {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane":"XY"}));
    let text = h.app.run("sketch.text", json!({"text":"II","at":[0,0],"height":10})).expect("the text");
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 35.0;
    if selected {
        h.app.session.selection = vec![Sel::SketchCurve { id: text["curves"][0].as_str().expect("a letter").into(), sketch: None }];
    }
    h.frames(3);
    let sk = h.app.session.doc.sketch(1).expect("the sketch");
    let outline: Vec<Vec2> = sk.link_curves(text["link"].as_str().expect("its link")).into_iter().flat_map(|ci| sk.polyline(ci)).collect();
    let first = outline.first().copied().expect("outlines");
    let (lo, hi) =
        outline.iter().fold((first, first), |(lo, hi), p| (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y))));
    (h, (lo + hi) * 0.5)
}

/// Where the text of sketch 1 is placed.
fn text_at(h: &Harness) -> Vec2 {
    let sk = h.app.session.doc.sketch(1).expect("the sketch");
    let solidcraft_engine::sketch::LinkSource::Text { at, .. } = &sk.links[0].source else { panic!("a text") };
    *at
}

fn run(h: &mut Harness, id: &str, p: Value) {
    if let Err(e) = h.app.run(id, p.clone()) {
        panic!("{id} {p}: {e}");
    }
}

fn screen(h: &mut Harness, x: f64, y: f64) -> egui::Pos2 {
    let [sx, sy] = h.at(&json!({"sketch": [x, y]})).expect("on screen");
    egui::pos2(sx as f32, sy as f32)
}

fn point(h: &Harness, id: &str) -> Vec2 {
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let st = h.app.session.world_state().unwrap();
    let sk = &st.sketch(sid).expect("the sketch").sketch;
    sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap_or_else(|| panic!("no point {id}"))
}

/// Press at `path[0]` and move through the rest, one frame per event.
fn press_and_move(h: &mut Harness, path: &[egui::Pos2]) {
    let Some(&a) = path.first() else { return };
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    h.app.synthetic.push(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.app.synthetic.extend(path.iter().skip(1).map(|&p| egui::Event::PointerMoved(p)));
    play(h);
}

fn release(h: &mut Harness, at: egui::Pos2) {
    h.app.synthetic.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    play(h);
}

/// Points from `a` to `b` in `n` equal moves (without `a`).
fn steps(a: egui::Pos2, b: egui::Pos2, n: usize) -> Vec<egui::Pos2> {
    (1..=n).map(|k| a + (b - a) * (k as f32 / n as f32)).collect()
}

fn four_bar() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane":"XZ"}));
    let x = -10.0 + (1600.0 - 400.0 + 52.0 * 52.0) / 104.0;
    let y = -(1600.0_f64 - (x + 10.0) * (x + 10.0)).sqrt();
    run(&mut h, "sketch.line", json!({"points":[[0,0],[-10,0],[x,y],[42,0]],"ids":["crank","coupler","rocker"],"infer":false}));
    run(&mut h, "sketch.line", json!({"points":["crank.start","rocker.end"],"ids":["ground"],"infer":false}));
    for (line, length) in [("crank", 10), ("coupler", 40), ("rocker", 20), ("ground", 42)] {
        run(&mut h, "sketch.dimension", json!({"entities":[line],"value":length}));
    }
    run(&mut h, "sketch.constraint.horizontal_vertical", json!({"line":"ground"}));
    run(&mut h, "sketch.options", json!({"snap":false,"show_dimensions":false,"show_constraints":false}));
    h.settle();
    h
}

#[test]
fn a_four_bar_edge_follows_a_stationary_pointer_and_keeps_the_grab() {
    let mut h = four_bar();
    let a = screen(&mut h, -7.0, 0.0);
    let b = screen(&mut h, -7.0, 11.2);
    let undo = h.app.session.undo.len();
    press_and_move(&mut h, &[a, b]);
    assert_eq!(h.app.viewport.point_drag.as_ref().map(|(id, _, _, _, _)| id.as_str()), Some("crank"), "grabbed the edge, not an endpoint");
    h.frames(8);
    let nearest = Vec2::new(-10.0, 16.0).normalized().unwrap() * 10.0;
    assert!(point(&h, "crank.end").dist(nearest) < 0.05, "{:?}", point(&h, "crank.end"));
    release(&mut h, b);
    assert!(point(&h, "crank.end").dist(nearest) < 0.05);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    run(&mut h, "edit.undo", json!({}));
    assert!(point(&h, "crank.end").dist(Vec2::new(-10.0, 0.0)) < 1e-7);
}

#[test]
fn a_four_bar_release_uses_the_final_pointer_position() {
    let mut h = four_bar();
    let a = screen(&mut h, -10.0, 0.0);
    let b = screen(&mut h, -10.0, 3.0);
    let end = screen(&mut h, -10.0, 16.0);
    press_and_move(&mut h, &[a, b]);
    h.frames(8);
    assert_eq!(h.app.viewport.point_drag.as_ref().map(|(id, _, _, _, _)| id.as_str()), Some("crank.end"));
    release(&mut h, end);
    let nearest = Vec2::new(-10.0, 16.0).normalized().unwrap() * 10.0;
    assert!(point(&h, "crank.end").dist(nearest) < 0.05, "release left {:?}", point(&h, "crank.end"));
    assert!(!h.app.session.model.is_stale());
}

#[test]
fn a_four_bar_edge_grab_keeps_its_pick_offset_when_rotating() {
    let mut h = four_bar();
    let a = screen(&mut h, -7.0, 0.25);
    let b = screen(&mut h, -7.0, 11.2);
    press_and_move(&mut h, &[a, b]);
    assert_eq!(h.app.viewport.point_drag.as_ref().map(|(id, _, _, _, _)| id.as_str()), Some("crank"));
    h.frames(8);
    release(&mut h, b);
    let local = Vec2::new(0.7, -0.025);
    let target = Vec2::new(-7.0, 11.2);
    let closest = target * (10.0 * local.len() / target.len());
    let end = (closest * local.x - Vec2::new(-closest.y, closest.x) * local.y) * (1.0 / local.dot(local));
    assert!(point(&h, "crank.end").dist(end) < 0.05, "{:?}, expected {end:?}", point(&h, "crank.end"));
}

#[test]
fn a_viewport_drag_solves_the_sketch_live_and_rebuilds_the_model_on_release() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 20]}));
    run(&mut h, "sketch.dimension", json!({"entities": ["l1"], "value": 20}));
    run(&mut h, "sketch.dimension", json!({"entities": ["l2"], "value": 15}));
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "solid.extrude", json!({"distance": 5}));
    let sketch = h.app.session.doc.features.first().map(|f| f.id).expect("the sketch");
    h.app.edit_sketch(sketch);
    h.settle();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 5.0, 5.0);
    let b = screen(&mut h, -3.0, -6.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.point_drag.is_some(), "the drag is under way");
    assert!(h.app.session.model.is_stale(), "the frames updated the sketch only");
    assert!(point(&h, "l1.start").dist(Vec2::new(-3.0, -6.0)) < 0.1, "{:?}", point(&h, "l1.start"));
    release(&mut h, b);
    assert!(h.app.viewport.point_drag.is_none());
    assert!(!h.app.session.model.is_stale(), "letting go evaluated the model");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    assert!(point(&h, "l1.start").dist(Vec2::new(-3.0, -6.0)) < 0.1);
    run(&mut h, "edit.undo", json!({}));
    assert!(point(&h, "l1.start").dist(Vec2::new(5.0, 5.0)) < 1e-9);
}

/// #37132: with the undo history full, dragging a sketch point is still one undo step.
#[test]
fn a_point_drag_is_one_undo_step_with_a_full_history() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.line", json!({"points": [[5, 5], [25, 15]], "infer": false}));
    let mut len = 0;
    for i in 0.. {
        run(&mut h, "parameters.add", json!({"name": format!("fill{i}"), "expression": "1 mm"}));
        if h.app.session.undo.len() == len {
            break;
        }
        len = h.app.session.undo.len();
    }
    assert!(len > 100, "the history filled up: {len}");
    h.settle();
    let last = h.app.session.undo.last().unwrap().doc.clone();
    let (a, b) = (screen(&mut h, 5.0, 5.0), screen(&mut h, -3.0, -6.0));
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    press_and_move(&mut h, &path);
    release(&mut h, b);
    assert!(point(&h, "l1.start").dist(Vec2::new(-3.0, -6.0)) < 0.1, "{:?}", point(&h, "l1.start"));
    let undo = &h.app.session.undo;
    assert!(std::sync::Arc::ptr_eq(&undo[undo.len() - 2].doc, &last), "one step on top of the last one before the drag");
    run(&mut h, "edit.undo", json!({}));
    assert!(point(&h, "l1.start").dist(Vec2::new(5.0, 5.0)) < 1e-9);
}

#[test]
fn a_biarc_node_drags_and_constrains_like_a_sketch_point() {
    use crate::viewport::{self, Hit};
    use solidcraft_engine::view::SketchPointVisibility;
    use solidcraft_theme::Tokens;

    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.options", json!({"grid": false}));
    run(
        &mut h,
        "sketch.spline.biarc",
        json!({"nodes": [
            {"point": [-36,-12], "tangent": [8,0]},
            {"point": [-10,8], "tangent": [8,0]},
            {"point": [18,-4], "tangent": [8,0]}
        ]}),
    );
    let circle = h.app.run("sketch.circle.center", json!({"center": [-36,-21], "radius": 9})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    run(&mut h, "sketch.constraint.fix", json!({"entity": circle, "fixed": true}));
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.camera", json!({"target":[-5,0,0],"distance":125}));
    h.frames(3);

    let sid = h.app.session.active_sketch.unwrap();
    let state = h.app.session.world_state().unwrap();
    let ss = state.sketch(sid).unwrap();
    let sk = &ss.sketch;
    let spline = &sk.biarc_splines[0];
    let first = spline.nodes[0].point.clone();
    let middle = spline.nodes[1].point.clone();
    let handle = spline.nodes[1].handle.as_ref().unwrap().point.clone();
    let members: Vec<_> = spline.curves().map(str::to_owned).collect();
    let guides: Vec<_> = spline.handle_curves().map(str::to_owned).collect();
    let piece = sk.curve_index(&members[1]).unwrap();
    let original = sk.segs(piece);
    let join = sk.resolve_point(&format!("{}.start", members[1])).unwrap();
    let center = sk.resolve_point(&format!("{}.center", members[1])).unwrap();
    let visible = SketchPointVisibility::new(sk);
    for id in [&first, &middle, &handle] {
        assert!(visible.takes(&sk.points[sk.point_index(id).unwrap()]));
    }
    for i in [join, center] {
        assert!(!visible.takes(&sk.points[i]));
        assert!(viewport::sel_hit(&h.app, &Sel::ExternalSketchPoint { sketch: sid, id: sk.points[i].id.clone() }).is_none());
    }
    let has_curve_colour = |h: &Harness, colour| {
        let proj = viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let scene = viewport::build_sketch_scene(&h.app, &proj);
        scene.overlay.as_chunks::<{ crate::gpu::LINE_SIZE }>().0.iter().any(|line| {
            let index = u32::from_le_bytes(line[24..28].try_into().unwrap());
            scene.palette.get(crate::gpu::PaletteIndex(index)) == Some(viewport::c4(colour))
        })
    };
    assert!(has_curve_colour(&h, Tokens::get().sketch));
    assert!(ss.report.dof > 0);

    let between = original[0].point_at(0.5);
    h.step(&json!({"move":{"sketch":[between.x, between.y]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::SketchCurve { id, .. }) if id == &members[1]), "{:?}", h.app.viewport.hover);
    assert!(h.app.viewport.woken_centre.is_none());

    let old = point(&h, &middle);
    let target = Vec2::new(-6., 15.);
    let from = screen(&mut h, old.x, old.y);
    let to = screen(&mut h, target.x, target.y);
    let mut path = vec![from];
    path.extend(steps(from, to, 6));
    let undo = h.app.session.undo.len();
    press_and_move(&mut h, &path);
    assert_eq!(h.app.viewport.point_drag.as_ref().map(|(id, ..)| id), Some(&middle));
    release(&mut h, to);
    assert!(point(&h, &middle).dist(target) < 0.1);
    assert!(point(&h, &handle).dist(target + Vec2::new(8., 0.)) < 0.1);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let edited = h.app.session.doc.sketch(sid).unwrap();
    assert_ne!(edited.segs(piece), original);
    assert!(edited.validate_biarc_splines().is_ok());
    assert_eq!(edited.biarc_splines[0].curves().collect::<Vec<_>>(), members);

    h.step(&json!({"click":{"sketch":[-36,-12]}})).unwrap();
    h.step(&json!({"click":{"sketch":[-45,-21]},"shift":true})).unwrap();
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let tangent = menu.iter().find(|item| item.id == "sketch.constraint.tangent").expect("the point and circle offer Tangent");
    assert_eq!(tangent.params.as_ref(), Some(&json!({"a": first, "b": circle})));
    h.step(&json!({"start": "sketch.constraint.tangent"})).unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { .. })));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::PointOnCurve { .. })));

    run(&mut h, "sketch.constraint.fix", json!({"entities": guides, "fixed": true}));
    h.settle();
    let state = h.app.session.world_state().unwrap();
    let ss = state.sketch(sid).unwrap();
    assert!(ss.report.ok());
    assert_eq!(ss.report.dof, 0);
    assert!(members.iter().all(|id| ss.report.curve_determined[ss.sketch.curve_index(id).unwrap()]));
    assert!(has_curve_colour(&h, Tokens::get().sketch_fixed));
    assert!(!has_curve_colour(&h, Tokens::get().sketch));
}

#[test]
fn a_biarc_ratio_drag_previews_one_span_and_applies_once_or_cancels() {
    use crate::control::{ControlRequest, Outcome};
    use crate::{scenario, sketch_biarc_edit};

    let unfocused_frame = |h: &mut Harness| {
        let mut raw = egui::RawInput {
            screen_rect: Some(h.ctx.viewport_rect()),
            time: Some(h.ctx.input(|i| i.time + 1.0 / 60.0)),
            focused: false,
            ..Default::default()
        };
        h.app.raw_input_hook(&mut raw);
        let _ = h.ctx.run_ui(raw, |ui| {
            h.app.logic(ui.ctx());
            h.app.ui(ui);
        });
    };

    for cancel in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "sketch.create", json!({"plane": "XY"}));
        run(
            &mut h,
            "sketch.spline.biarc",
            json!({"nodes": [
                {"point": [-36,-12], "tangent": [8,0]},
                {"point": [-10,8], "tangent": [8,0]},
                {"point": [18,-4], "tangent": [8,0]}
            ]}),
        );
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.camera", json!({"target": [-5,0,0], "distance": 125}));
        h.frames(3);
        assert!(scenario::handle_at("biarc-ratio").is_none());

        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let spline = sk.biarc_splines[0].clone();
        let (index, a, b) =
            if cancel { (1, Vec2::new(-10.0, 8.0), Vec2::new(18.0, -4.0)) } else { (0, Vec2::new(-36.0, -12.0), Vec2::new(-10.0, 8.0)) };
        let curve = if cancel {
            let guide = &spline.nodes[index].handle.as_ref().unwrap().curve;
            // Select the guide itself rather than its independent midpoint pick.
            h.app.session.selection = vec![Sel::SketchCurve { id: guide.clone(), sketch: Some(sid) }];
            h.frames(1);
            guide
        } else {
            let curve = &spline.spans[index].curves[0];
            let pick = sk.segs(sk.curve_index(curve).unwrap())[0].point_at(0.5);
            h.step(&json!({"click": {"sketch": [pick.x, pick.y]}})).unwrap();
            curve
        };
        assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchCurve { id, .. }] if id == curve), "{:?}", h.app.session.selection);
        let selection = h.app.session.selection.clone();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();

        let from = scenario::handle_at("biarc-ratio").expect("one selected Biarc span has a ratio handle");
        let midpoint = (a + b) * 0.5;
        assert!(from.distance(screen(&mut h, midpoint.x, midpoint.y)) < 1.0);
        let desired = a + (b - a) * 0.72;
        let to = screen(&mut h, desired.x, desired.y);
        let edge = (to - from).normalized();
        let cursor = to + edge.rot90() * 12.0;
        if cancel {
            let mut path = vec![from];
            path.extend(steps(from, cursor, 6));
            press_and_move(&mut h, &path);
        } else {
            // The desktop control channel can send this drag to a window without keyboard
            // focus. The diamond on the curve must own it before the whole spline can move.
            unfocused_frame(&mut h);
            let (request, _) = ControlRequest::new("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": cursor.x, "y1": cursor.y, "steps": 6}));
            let outcome = crate::control::handle(&mut h.app, &h.ctx, &request);
            assert!(matches!(outcome, Outcome::Done(reply) if reply["ok"] == true));
            while h.app.synthetic.len() > 1 {
                unfocused_frame(&mut h);
            }
        }

        assert!(sketch_biarc_edit::dragging(&h.app));
        assert_eq!(sketch_biarc_edit::replaced_members(&h.app, sid), Some(&spline.spans[index].curves));
        assert!(scenario::handle_at("biarc-ratio").unwrap().distance(to) < 1.0);
        assert!(h.app.viewport.point_drag.is_none() && h.app.viewport.boxsel.is_none());
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!(h.app.session.undo.len(), undo);

        if cancel {
            h.step(&json!({"key": "Escape"})).unwrap();
            assert!(!sketch_biarc_edit::dragging(&h.app));
            assert!(sketch_biarc_edit::replaced_members(&h.app, sid).is_none());
            assert!(scenario::handle_at("biarc-ratio").unwrap().distance(from) < 1.0);
            release(&mut h, cursor);
        } else {
            unfocused_frame(&mut h);
        }
        assert!(!sketch_biarc_edit::dragging(&h.app));
        assert_eq!(h.app.session.active_sketch, Some(sid));
        assert_eq!(h.app.session.selection, selection);
        if cancel {
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.undo.len(), undo);
        } else {
            let sk = h.app.session.doc.sketch(sid).unwrap();
            let edited = sk.biarc_spline(&spline.id).unwrap();
            assert!((edited.spans[index].ratio - 0.72).abs() < 0.015, "{}", edited.spans[index].ratio);
            assert_eq!(edited.spans[1 - index], spline.spans[1 - index]);
            assert_eq!(edited.nodes, spline.nodes);
            for node in &spline.nodes {
                let handle = node.handle.as_ref().unwrap();
                assert_eq!(point(&h, &handle.point) - point(&h, &node.point), Vec2::new(8.0, 0.0));
            }
            assert_eq!(point(&h, &spline.nodes[index].point), a);
            assert_eq!(point(&h, &spline.nodes[index + 1].point), b);
            assert!(sk.validate_biarc_splines().is_ok());
            assert_eq!(h.app.session.undo.len(), undo + 1);
            run(&mut h, "edit.undo", json!({}));
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn deferred_history_cancels_a_biarc_ratio_preview_before_the_pointer_releases() {
    use crate::{scenario, sketch_biarc_edit};

    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(
        &mut h,
        "sketch.spline.biarc",
        json!({"nodes": [
            {"point": [2,4], "tangent": [6,0]},
            {"point": [14,8], "tangent": [0,6]}
        ]}),
    );
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [8,5,0], "distance": 48}));
    let sketch = h.app.session.active_sketch.unwrap();
    let spline = h.app.session.doc.sketch(sketch).unwrap().biarc_splines[0].clone();
    h.app.session.selection = vec![Sel::SketchCurve { id: spline.spans[0].curves[0].clone(), sketch: Some(sketch) }];
    h.frames(3);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let from = scenario::handle_at("biarc-ratio").unwrap();
    let to = screen(&mut h, 10.4, 6.8);
    let mut path = vec![from];
    path.extend(steps(from, to, 4));
    press_and_move(&mut h, &path);
    assert!(sketch_biarc_edit::dragging(&h.app));
    assert!(sketch_biarc_edit::replaced_members(&h.app, sketch).is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);

    // A rebound key takes the interactive history path. Hold its worker so the release
    // reaches the viewport before Undo can change the document's revision or selection.
    crate::keymap::bind(&mut h.app, "edit.undo", "Ctrl+U", false).unwrap();
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    let (release_work, wait_for_release) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(wait_for_release)));
    // The owned sender also releases the worker if an assertion unwinds this scope.
    h.step(&json!({"key": "U", "cmd": true})).unwrap();
    assert!(h.app.computing_since().is_some(), "Undo waits for its worker");
    assert_eq!(h.app.session.doc.to_json(), before);
    release(&mut h, to);
    assert_eq!(h.app.session.doc.to_json(), before, "release discards the ratio preview while Undo waits");
    assert_eq!(h.app.session.undo.len(), undo, "release adds no step ahead of the requested Undo");
    assert!(!sketch_biarc_edit::dragging(&h.app));
    assert!(sketch_biarc_edit::replaced_members(&h.app, sketch).is_none());
    drop(release_work);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_biarc_ratio_drag_cannot_start_while_history_is_computing() {
    use crate::{scenario, sketch_biarc_edit, viewport};

    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(
        &mut h,
        "sketch.spline.biarc",
        json!({"nodes": [
            {"point": [2,4], "tangent": [6,0]},
            {"point": [14,8], "tangent": [0,6]}
        ]}),
    );
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [8,5,0], "distance": 48}));
    let sketch = h.app.session.active_sketch.unwrap();
    let spline = h.app.session.doc.sketch(sketch).unwrap().biarc_splines[0].clone();
    let selected = Sel::SketchCurve { id: spline.spans[0].curves[0].clone(), sketch: Some(sketch) };
    h.app.session.selection = vec![selected.clone()];
    h.frames(3);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let from = scenario::handle_at("biarc-ratio").unwrap();
    let to = screen(&mut h, 10.4, 6.8);
    let projection = viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    // With the handle unavailable, this press is on empty canvas rather than another grip.
    assert!(viewport::pick(&h.app, &projection, from).is_empty());

    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    let (release_work, wait_for_release) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(wait_for_release)));
    // The sender releases the worker on an assertion unwind too. Undo starts before the
    // new press, so cancelling only a drag that already existed cannot protect this gesture.
    h.step(&json!({"start": "edit.undo"})).unwrap();
    assert!(h.app.computing_since().is_some(), "Undo waits for its worker");
    let mut path = vec![from];
    path.extend(steps(from, to, 4));
    press_and_move(&mut h, &path);
    release(&mut h, to);
    assert!(h.app.computing_since().is_some(), "the fresh gesture happened before Undo could run");
    assert_eq!(h.app.session.doc.to_json(), before, "a new ratio gesture cannot commit ahead of the pending Undo");
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(!sketch_biarc_edit::dragging(&h.app));

    // Cancelling the pending history action makes the same handle available again.
    h.app.cancel_computing();
    drop(release_work);
    h.app.apply_gate = None;
    h.app.apply_off_thread = None;
    h.app.session.selection = vec![selected];
    h.frames(2);
    assert!(scenario::handle_at("biarc-ratio").is_some());
    press_and_move(&mut h, &path);
    assert!(sketch_biarc_edit::dragging(&h.app));
    release(&mut h, to);
    let edited = h.app.session.doc.sketch(sketch).unwrap().biarc_spline(&spline.id).unwrap();
    assert!((edited.spans[0].ratio - 0.7).abs() < 0.015);
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn a_biarc_ratio_handle_stays_with_its_active_automatic_span() {
    use crate::{scenario, sketch_biarc_edit};

    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(
        &mut h,
        "sketch.spline.biarc",
        json!({"nodes": [
            {"point": [2,4], "tangent": [6,0]},
            {"point": [14,8], "tangent": [0,6]}
        ]}),
    );
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [8,5,0], "distance": 48}));
    let sid = h.app.session.active_sketch.unwrap();
    let spline = h.app.session.doc.sketch(sid).unwrap().biarc_splines[0].clone();
    let selected = Sel::SketchCurve { id: spline.spans[0].curves[0].clone(), sketch: Some(sid) };
    h.app.session.selection = vec![selected.clone()];
    run(&mut h, "sketch.spline.biarc.edit", json!({"curve": spline.id, "span": 0, "mode": "straight_start"}));
    h.frames(3);
    assert!(scenario::handle_at("biarc-ratio").is_none());

    run(&mut h, "sketch.spline.biarc.edit", json!({"curve": spline.id, "span": 0, "mode": "auto"}));
    h.app.session.selection = vec![selected.clone()];
    h.frames(3);
    let from = scenario::handle_at("biarc-ratio").expect("automatic mode has a ratio handle");
    h.app.session.selection.push(Sel::SketchCurve { id: spline.spans[0].curves[1].clone(), sketch: Some(sid) });
    h.frame();
    assert!(scenario::handle_at("biarc-ratio").is_none());

    h.app.session.selection = vec![selected];
    h.frames(2);
    let to = screen(&mut h, 10.4, 6.8);
    let mut path = vec![from];
    path.extend(steps(from, to, 3));
    press_and_move(&mut h, &path);
    assert!(sketch_biarc_edit::dragging(&h.app));
    run(&mut h, "sketch.finish", json!({}));
    release(&mut h, to);
    assert!(!sketch_biarc_edit::dragging(&h.app));
    assert!(scenario::handle_at("biarc-ratio").is_none());
    assert_eq!(h.app.session.doc.sketch(sid).unwrap().biarc_splines[0], spline);
}

#[test]
fn a_biarc_ratio_handle_belongs_to_its_sketch_view_and_survives_sibling_painting() {
    use crate::{scenario, sketch_biarc_edit};
    use cad_values::Vec3;

    let mut h = Harness::new();
    h.app.home.open = false;
    crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide);
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(
        &mut h,
        "sketch.spline.biarc",
        json!({"nodes": [
            {"point": [2,4], "tangent": [6,0]},
            {"point": [14,8], "tangent": [0,6]}
        ]}),
    );
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [8,5,0], "distance": 48}));
    let owner = h.app.session.sketching_view.unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    let sibling = h.app.docs.views.views().iter().find(|view| view.id != owner).unwrap().id;
    let spline = h.app.session.doc.sketch(sketch).unwrap().biarc_splines[0].clone();
    h.app.session.selection = vec![Sel::SketchCurve { id: spline.spans[0].curves[0].clone(), sketch: Some(sketch) }];
    h.frames(3);
    assert_eq!(crate::sketch_view::active_sketch(&h.app), Some(sketch));
    assert!(scenario::handle_at("biarc-ratio").is_some());

    // Paint the sibling through the same view scope as a tiled viewport. Keep its registry
    // separate so its own handle, if any, cannot hide the owner's published handle.
    let paint_sibling = |h: &mut Harness| {
        solidcraft_ui_registry::isolated(|| {
            let ctx = h.ctx.clone();
            let raw = egui::RawInput {
                screen_rect: Some(ctx.viewport_rect()),
                time: Some(ctx.input(|input| input.time + 1.0 / 60.0)),
                ..Default::default()
            };
            let mut observed = None;
            let _ = ctx.run_ui(raw, |ui| {
                crate::documents::with_view_look(&mut h.app, sibling, |app| {
                    assert!(crate::sketch_view::active_sketch(app).is_none());
                    let rect = ui.max_rect();
                    let projection = crate::viewport::projection(app, rect);
                    let response = ui.interact(rect, ui.scope_id().with("biarc-sibling"), egui::Sense::click_and_drag());
                    let at = projection.to_screen(Vec3::new(8.0, 6.0, 0.0)).unwrap();
                    let owns_pointer = sketch_biarc_edit::owns_pointer(app, &projection, at);
                    let interacted = sketch_biarc_edit::interact(app, ui, &projection, &response, None, false);
                    sketch_biarc_edit::show(app, ui, ui.painter(), &projection, None);
                    observed = Some((
                        scenario::handle_at("biarc-ratio"),
                        owns_pointer,
                        interacted,
                        sketch_biarc_edit::replaced_members(app, sketch).is_some(),
                    ));
                });
            });
            assert_eq!(observed, Some((None, false, false, false)), "the sibling keeps ordinary sketch geometry and no ratio gesture");
        });
    };

    paint_sibling(&mut h);
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let from = screen(&mut h, 8.0, 6.0);
    let to = screen(&mut h, 10.4, 6.8);
    let mut path = vec![from];
    path.extend(steps(from, to, 4));
    press_and_move(&mut h, &path);
    assert!(sketch_biarc_edit::dragging(&h.app));
    assert_eq!(sketch_biarc_edit::replaced_members(&h.app, sketch), Some(&spline.spans[0].curves));

    paint_sibling(&mut h);
    assert!(sketch_biarc_edit::dragging(&h.app), "passive sibling painting preserves the owner's gesture");
    assert_eq!(sketch_biarc_edit::replaced_members(&h.app, sketch), Some(&spline.spans[0].curves));
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.sketching_view, Some(owner));

    release(&mut h, to);
    assert!(!sketch_biarc_edit::dragging(&h.app));
    let edited = &h.app.session.doc.sketch(sketch).unwrap().biarc_splines[0];
    assert!((edited.spans[0].ratio - 0.7).abs() < 0.015, "{}", edited.spans[0].ratio);
    assert_eq!(edited.nodes, spline.nodes);
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn a_dragged_line_that_stops_short_stays_under_the_cursor_when_it_can_follow_again() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    // Two 10 mm links from the origin hold the start of a horizontal 10 mm line: the line can
    // slide right until its start is 20 mm from the origin (3 mm).
    let (x, y) = (15.0, 75f64.sqrt());
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [10, 0], [x, y], [x + 10.0, y]]}));
    for l in ["l1", "l2", "l3"] {
        run(&mut h, "sketch.dimension", json!({"entities": [l], "value": 10}));
    }
    run(&mut h, "sketch.constraint.horizontal_vertical", json!({"line": "l3"}));
    // Dimension text uses the bundled font's actual bounds. Grab an exposed interior point
    // of the curve so this tests a curve drag rather than dragging an overlapping value label.
    let grab_offset = [5.0, 6.0, 4.0, 7.0, 3.0]
        .into_iter()
        .find(|offset| crate::dim_view::hit_text(screen(&mut h, x + offset, y)).is_none())
        .expect("an exposed interior point of the line");
    let grab = screen(&mut h, x + grab_offset, y);
    let far = screen(&mut h, x + grab_offset + 6.0, y);
    let back = screen(&mut h, x + grab_offset + 2.0, y);
    let mut path = vec![grab];
    path.extend(steps(grab, far, 8));
    path.extend(steps(far, back, 4));
    press_and_move(&mut h, &path);
    release(&mut h, back);
    // The cursor went 6 mm right, the line only 3; back at 2 mm right it is under it again.
    let start = point(&h, "l3.start");
    assert!(start.dist(Vec2::new(x + 2.0, y)) < 0.1, "{start:?}");
    assert!(!h.app.session.model.is_stale());
}

#[test]
fn associated_spline_offset_hides_fit_nodes_and_follows_a_source_drag_live() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane":"XY"}));
    run(
        &mut h,
        "sketch.spline.fit_point",
        json!({
            "points":[[-17,15],[0,8],[17,13],[15,0],[5,-7],[-1,-14],[-9,-1],[-21,-1]],
            "periodic":true
        }),
    );
    let output = h.app.run("sketch.offset", json!({"curves":["s1"],"distance":2,"chain":true})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 65.0;
    h.frames(3);
    let sid = h.app.session.active_sketch.unwrap();
    let original = h.app.session.world_state().unwrap().sketch(sid).unwrap().sketch.clone();
    let source = original.curve_index("s1").unwrap();
    let derived = original.curve_index(&output).unwrap();
    // The source's fit points; its tangent handles (#6502) show only while it is selected.
    let source_points = match &original.curves[source].kind {
        solidcraft_engine::sketch::CurveKind::Spline { pts, .. } => pts.clone(),
        kind => kind.point_ids(),
    };
    let derived_points = original.curves[derived].kind.point_ids();
    assert!(derived_points.len() > 100, "exercise the crowded generated fit nodes");
    for &i in &source_points {
        assert!(solidcraft_engine::view::sketch_point_visible(&original, i));
    }
    let snaps = crate::dialogs::SnapPoints::of(&original);
    for &i in &derived_points {
        assert!(!solidcraft_engine::view::sketch_point_visible(&original, i));
        assert!(!snaps.takes(&original.points[i]));
    }
    let p = original.points[derived_points[32]].pos;
    let pos = screen(&mut h, p.x, p.y);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let hits = crate::viewport::pick_all(&h.app, &proj, pos);
    assert!(hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::SketchCurve {id,..} if id == &output)));
    assert!(
        !hits
            .iter()
            .any(|hit| matches!(hit, crate::viewport::Hit::SketchPoint {id,..} if derived_points.iter().any(|i| original.points[*i].id == *id)))
    );
    let snap = crate::drag_snap::find(&original, &[(source_points[1], p)], &source_points, 0.01);
    assert!(
        !matches!(snap.map(|s| s.target), Some(crate::drag_snap::Target::Point(id)) if derived_points.iter().any(|i| original.points[*i].id == id))
    );
    crate::drag_snap::clear();

    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 0.0, 8.0);
    let b = screen(&mut h, 1.0, 9.0);
    let c = screen(&mut h, 2.0, 10.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 4));
    press_and_move(&mut h, &path);
    for (pos, target) in [(b, Vec2::new(1.0, 9.0)), (c, Vec2::new(2.0, 10.0))] {
        h.app.synthetic.push(egui::Event::PointerMoved(pos));
        play(&mut h);
        assert!(h.app.viewport.point_drag.is_some());
        assert!(h.app.session.model.is_stale(), "the drag has not been released");
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(sid).unwrap().sketch;
        assert!(sk.points[source_points[1]].pos.dist(target) < 0.1, "source follows the held pointer: {:?}", sk.points[source_points[1]].pos);
        assert_ne!(sk.exact_segs(derived), original.exact_segs(derived), "the offset follows before release");
        assert_eq!(sk.freeform_offsets[0].distance, 2.0);
        sk.validate_freeform_offsets().unwrap();
        let points = sk.curves[derived].kind.point_ids();
        assert!(points.iter().all(|i| !solidcraft_engine::view::sketch_point_visible(sk, *i)));
        for piece in sk.exact_segs(derived).unwrap() {
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let p = piece.point_at(t);
                let distance = sk.exact_segs(source).unwrap().iter().map(|s| s.point_at(s.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min);
                assert!((distance - 2.0).abs() < 0.002, "live offset normal distance {distance}");
            }
        }
    }
    release(&mut h, c);
    assert!(!h.app.session.model.is_stale());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(h.app.session.doc.to_json(), before);
    run(&mut h, "edit.redo", json!({}));
    run(&mut h, "sketch.offset.break", json!({"curve":output}));
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(sid).unwrap().sketch;
    assert!(sk.curves[derived].kind.point_ids().iter().all(|i| solidcraft_engine::view::sketch_point_visible(sk, *i)));
    run(&mut h, "edit.undo", json!({}));
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(sid).unwrap().sketch;
    assert!(sk.curves[derived].kind.point_ids().iter().all(|i| !solidcraft_engine::view::sketch_point_visible(sk, *i)));
}

#[test]
fn dragging_a_selected_line_moves_the_whole_selection() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    // An L with a chamfered corner and a short tail (#2621): the tail keeps only its length, so
    // dragged on its own the L would leave the tail's free end behind like a string.
    run(&mut h, "sketch.line", json!({"points": [[10, 10], [10, 50], [15, 55], [50, 55], [54, 52]]}));
    run(&mut h, "sketch.constraint.horizontal_vertical", json!({"line": "l1"}));
    run(&mut h, "sketch.constraint.horizontal_vertical", json!({"line": "l3"}));
    run(&mut h, "sketch.dimension", json!({"entities": ["l4"], "value": 5}));
    run(&mut h, "sketch.line", json!({"points": [[80, 10], [80, 30]], "connect": false}));
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let before = h.app.session.world_state().unwrap().sketch(sid).expect("the sketch").sketch.clone();
    let lines = ["l1", "l2", "l3", "l4"];
    let mut selected: Vec<usize> = lines.iter().flat_map(|l| before.curves[before.curve_index(l).unwrap()].kind.point_ids()).collect();
    selected.sort_unstable();
    selected.dedup();
    h.app.session.selection = lines.iter().map(|l| Sel::SketchCurve { id: (*l).into(), sketch: None }).collect();
    h.app.session.selection.extend(selected.iter().map(|&p| Sel::SketchPoint { id: before.points[p].id.clone() }));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 150.0;
    h.frames(3);
    let a = screen(&mut h, 10.0, 30.0);
    let b = screen(&mut h, 20.0, 20.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    press_and_move(&mut h, &path);
    release(&mut h, b);
    let after = &h.app.session.world_state().unwrap().sketch(sid).expect("the sketch").sketch.clone();
    for &p in &selected {
        let moved = after.points[p].pos - before.points[p].pos;
        assert!(moved.dist(Vec2::new(10.0, -10.0)) < 0.05, "{} moved by {moved:?}", before.points[p].id);
    }
    let other = before.curves[before.curve_index("l5").unwrap()].kind.point_ids();
    for p in other {
        assert!(after.points[p].pos.dist(before.points[p].pos) < 1e-9, "the unselected line stays");
    }
}

#[test]
fn a_window_selected_circle_still_takes_its_radius_from_a_drag_on_its_edge() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.circle.center", json!({"center": [20, 20], "radius": 10, "id": "c1"}));
    // A window around the circle picks it and its centre: not a group to move.
    h.app.session.selection = vec![Sel::SketchCurve { id: "c1".into(), sketch: None }, Sel::SketchPoint { id: "c1.center".into() }];
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 150.0;
    h.frames(3);
    let a = screen(&mut h, 30.0, 20.0);
    let b = screen(&mut h, 35.0, 20.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 6));
    press_and_move(&mut h, &path);
    release(&mut h, b);
    assert!(point(&h, "c1.center").dist(Vec2::new(20.0, 20.0)) < 1e-9);
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let st = h.app.session.world_state().unwrap();
    let sk = &st.sketch(sid).expect("the sketch").sketch;
    let r = sk.radius(sk.curve_index("c1").expect("the circle")).expect("a radius");
    assert!((r - 15.0).abs() < 0.05, "{r}");
}

/// A circle drawn on the origin and freed from it (its Coincident deleted) moves by its centre:
/// the centre and the fixed origin are equally near the pointer, and the free one wins (#4841).
#[test]
fn a_freed_circle_centre_on_the_origin_drags_instead_of_the_origin() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c1"}));
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let ids: Vec<String> = h.app.session.doc.sketch(sid).expect("the sketch").constraints.iter().map(|c| c.id.clone()).collect();
    assert!(!ids.is_empty(), "the centre starts coincident with the origin");
    run(&mut h, "sketch.delete", json!({"entities": ids}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 150.0;
    h.frames(3);
    let a = screen(&mut h, 0.0, 0.0);
    let b = screen(&mut h, 15.0, 10.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 6));
    press_and_move(&mut h, &path);
    release(&mut h, b);
    assert!(point(&h, "c1.center").dist(Vec2::new(15.0, 10.0)) < 0.05, "{:?}", point(&h, "c1.center"));
    assert!(point(&h, "origin").dist(Vec2::new(0.0, 0.0)) < 1e-9);
}

/// A centre rectangle's centre held on the origin stays there when dragged, and the rectangle
/// keeps its size. The press lands on the middle of the rectangle's diagonal as well as on the
/// centre; the drag took the diagonal by its middle and turned and stretched it about the held
/// centre, resizing the rectangle (#10510).
#[test]
fn a_centre_rectangles_centre_held_on_the_origin_keeps_the_rectangle_when_dragged() {
    let mut h = Harness::new();
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [13, 9]}));
    run(&mut h, "sketch.constraint.coincident", json!({"a": "p5", "b": "origin"}));
    run(&mut h, "sketch.options", json!({"snap": false, "show_dimensions": false, "show_constraints": false}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 150.0;
    h.frames(3);
    let corners = ["p1", "p2", "p3", "p4"].map(|p| point(&h, p));
    assert!(point(&h, "p5").len() < 1e-9, "{:?}", point(&h, "p5"));
    // A press a little off the centre, as a hand presses.
    let a = screen(&mut h, 0.3, 0.2);
    let b = screen(&mut h, 12.0, 8.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 6));
    press_and_move(&mut h, &path);
    assert_eq!(h.app.viewport.point_drag.as_ref().map(|(id, _, _, _, _)| id.as_str()), Some("p5"), "grabbed the centre, not the diagonal");
    h.frames(4);
    release(&mut h, b);
    assert!(point(&h, "p5").len() < 1e-6, "the centre left the origin: {:?}", point(&h, "p5"));
    for (p, was) in ["p1", "p2", "p3", "p4"].into_iter().zip(corners) {
        assert!(point(&h, p).dist(was) < 1e-6, "{p} moved from {was:?} to {:?}", point(&h, p));
    }
}

/// A selected rectangle with a corner on the origin, dragged by its right side or its top,
/// stretches as far as the pointer goes. The grab followed the average of the moving corners,
/// one of which the origin held back, and each frame's catch-up took the side nearly twice as
/// far as the pointer.
#[test]
fn a_selected_rectangle_held_at_a_corner_stretches_with_the_pointer() {
    for (grab, to) in [(Vec2::new(30.0, 10.0), Vec2::new(40.0, 10.0)), (Vec2::new(15.0, 20.0), Vec2::new(15.0, 30.0))] {
        let mut h = Harness::new();
        run(&mut h, "sketch.create", json!({"plane": "XY"}));
        run(&mut h, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
        let sid = h.app.session.active_sketch.expect("sketch mode");
        let corner =
            h.app.session.doc.sketch(sid).expect("the sketch").points.iter().find(|p| p.id != "origin" && p.pos.len() < 1e-9).map(|p| p.id.clone());
        run(&mut h, "sketch.constraint.coincident", json!({"a": corner.expect("a corner on the origin"), "b": "origin"}));
        run(&mut h, "sketch.options", json!({"show_dimensions": false, "show_constraints": false}));
        h.app.session.selection = ["l1", "l2", "l3", "l4"].iter().map(|l| Sel::SketchCurve { id: (*l).into(), sketch: None }).collect();
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 150.0;
        h.frames(3);
        let a = screen(&mut h, grab.x, grab.y);
        let b = screen(&mut h, to.x, to.y);
        let mut path = vec![a];
        path.extend(steps(a, b, 6));
        press_and_move(&mut h, &path);
        release(&mut h, b);
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(sid).expect("the sketch").sketch;
        let far = sk.points.iter().map(|p| p.pos).fold(Vec2::ZERO, |m, p| Vec2::new(m.x.max(p.x), m.y.max(p.y)));
        let want = Vec2::new(30.0, 20.0) + (to - grab);
        assert!(far.dist(want) < 0.05, "dragged {:?}: the far corner went to {far:?}, not {want:?}", to - grab);
    }
}

/// #6502: a selected fit spline shows a tangent handle at each fit point without storing any; a
/// drag from one stores them and turns it, in the drag's one undo step.
#[test]
fn a_shown_tangent_handle_is_stored_and_turned_by_a_drag() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.spline.fit_point", json!({"points": [[-40, 0], [-15, 20], [15, -10], [40, 10]]}));
    run(&mut h, "sketch.options", json!({"snap": false, "show_dimensions": false, "show_constraints": false}));
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.app.session.selection = vec![Sel::SketchCurve { id: "s1".into(), sketch: None }];
    h.settle();
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let shown = {
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(sid).unwrap().sketch;
        solidcraft_engine::view::spline_tangent_guides(sk, sk.curve_index("s1").unwrap())
    };
    assert_eq!(shown.len(), 4, "a guide at each fit point");
    assert!(shown.iter().all(|g| g.point.is_none()), "shown, not stored");
    let stored = |h: &Harness| {
        let sk = h.app.session.doc.sketch(sid).expect("the sketch");
        match &sk.curves[sk.curve_index("s1").unwrap()].kind {
            solidcraft_engine::sketch::CurveKind::Spline { handles, .. } => handles.iter().map(|i| sk.points[*i].id.clone()).collect::<Vec<_>>(),
            _ => panic!("a fit spline"),
        }
    };
    assert!(stored(&h).is_empty());
    let undo = h.app.session.undo.len();
    let target = shown[1].handle + Vec2::new(-3.0, 8.0);
    let a = screen(&mut h, shown[1].handle.x, shown[1].handle.y);
    let b = screen(&mut h, target.x, target.y);
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.point_drag.is_some(), "the drag is under way");
    release(&mut h, b);
    let handles = stored(&h);
    assert_eq!(handles.len(), 4, "the drag stored the handles");
    assert!(point(&h, &handles[1]).dist(target) < 0.1, "{:?}", point(&h, &handles[1]));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for storing and turning");
    run(&mut h, "edit.undo", json!({}));
    assert!(stored(&h).is_empty(), "undo gives back the spline without handles");
}

/// #23697: while dragging sketch geometry, viewport hover picking and hover highlights stay off
/// even as the pointer crosses other curves, points, constraints, or dimensions, then resume
/// after release.
#[test]
fn dragging_sketch_geometry_suppresses_hover_highlights() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [20, 0]], "infer": false}));
    run(&mut h, "sketch.line", json!({"points": [[0, 15], [20, 15]], "infer": false}));
    run(&mut h, "sketch.constraint.horizontal_vertical", json!({"line": "l2"}));
    run(&mut h, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 80.0;
    h.settle();

    let start = screen(&mut h, 20.0, 0.0);
    let over_l2 = screen(&mut h, 10.0, 15.0);
    // Hovering l2 before dragging populates viewport.hover.
    h.app.synthetic.push(egui::Event::PointerMoved(over_l2));
    play(&mut h);
    assert!(h.app.viewport.hover.is_some(), "hover should work before dragging");

    // Drag l1.end across l2: hover must stay cleared while sketch_dragging is active.
    let mut path = vec![start];
    path.extend(steps(start, over_l2, 6));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.point_drag.is_some(), "drag should be active");
    assert!(crate::viewport::sketch_dragging(&h.app));
    assert!(h.app.viewport.hover.is_none(), "hover must be suppressed during drag, got {:?}", h.app.viewport.hover);

    // After release, hovering l2 works again.
    release(&mut h, over_l2);
    assert!(!crate::viewport::sketch_dragging(&h.app));
    h.app.synthetic.push(egui::Event::PointerMoved(over_l2));
    play(&mut h);
    assert!(h.app.viewport.hover.is_some(), "hover should resume after drag release");
}

/// A sketch point dragged over a floating panel (the Bill of Materials) follows the pointer but
/// does not snap to geometry hidden under the panel: the release merges nothing (#25872).
#[test]
fn a_point_released_over_a_panel_does_not_snap_to_hidden_geometry() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    h.call("ui.start", json!({"command": "assembly.bom"}));
    h.frames(3);
    let (o, ux, uy) = (screen(&mut h, 0.0, 0.0), screen(&mut h, 1.0, 0.0), screen(&mut h, 0.0, 1.0));
    let panel = crate::shell::covered_rects(&h.app)
        .into_iter()
        .filter(|r| r.min.x > o.x && r.max.y > o.y - 100.0 && r.min.y < o.y)
        .min_by(|p, q| p.min.x.total_cmp(&q.min.x))
        .expect("the Bill of Materials floats right of the origin");
    let t = egui::pos2(panel.min.x + 60.0, panel.min.y.max(o.y - 100.0) + 20.0);
    assert!(crate::shell::over_panel(&h.app, t), "the target is under the panel");
    // Sketch coordinates under `t`, from the screen steps of one unit along x and y.
    let (ex, ey, d) = (ux - o, uy - o, t - o);
    let det = (ex.x * ey.y - ex.y * ey.x) as f64;
    let hidden = Vec2::new((d.x * ey.y - d.y * ey.x) as f64 / det, (ex.x * d.y - ex.y * d.x) as f64 / det);
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [-10, 0]], "ids": ["moved"], "infer": false}));
    run(&mut h, "sketch.line", json!({"points": [[hidden.x, hidden.y - 10.0], [hidden.x, hidden.y]], "ids": ["hidden"], "infer": false}));
    h.settle();
    let sid = h.app.session.active_sketch.expect("sketch mode");
    // A snap to a point merges the two points; to a curve it adds a constraint.
    let constraints = |h: &Harness| h.app.session.doc.sketch(sid).map(|s| (s.points.len(), s.constraints.len()));
    let before = constraints(&h);
    let a = screen(&mut h, -10.0, 0.0);
    let mut path = vec![a];
    path.extend(steps(a, t, 12));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.point_drag.is_some(), "the drag is under way");
    release(&mut h, t);
    assert!(point(&h, "moved.end").dist(hidden) < 0.5, "it followed the pointer: {:?}, {hidden:?}", point(&h, "moved.end"));
    assert_eq!(constraints(&h), before, "no snap to the hidden line: (points, constraints)");
}

/// A point and a spline's end that are both fixed can't be aligned by the spline's preview handle:
/// the refused click leaves no handle line and no undo step, also once the undo history is full and
/// no longer grows (#37132).
#[test]
fn a_refused_alignment_with_a_preview_handle_leaves_nothing_with_any_history() {
    for full in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "sketch.create", json!({"plane": "XY"}));
        run(&mut h, "sketch.spline.fit_point", json!({"points": [[-40, 0], [-15, 8], [15, -4], [40, 6]]}));
        run(&mut h, "sketch.line", json!({"points": [[-20, 25], [0, 32]], "infer": false}));
        run(&mut h, "sketch.constraint.fix", json!({"entities": ["s1", "l1"]}));
        run(&mut h, "sketch.options", json!({"snap": false, "show_dimensions": false, "show_constraints": false}));
        let mut len = 0;
        for i in 0..if full { 1000 } else { 0 } {
            run(&mut h, "parameters.add", json!({"name": format!("fill{i}"), "expression": "1 mm"}));
            if h.app.session.undo.len() == len {
                break;
            }
            len = h.app.session.undo.len();
        }
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.view", json!({"view": "fit"}));
        let sid = h.app.session.active_sketch.unwrap();
        let guide = {
            let st = h.app.session.world_state().unwrap();
            let sk = &st.sketch(sid).unwrap().sketch;
            solidcraft_engine::view::spline_tangent_guides(sk, sk.curve_index("s1").unwrap()).remove(0)
        };
        h.app.session.selection = vec![Sel::SketchCurve { id: "s1".into(), sketch: None }];
        h.settle();
        let steps = |h: &Harness| -> Vec<_> { h.app.session.undo.iter().map(|s| std::sync::Arc::as_ptr(&s.doc)).collect() };
        // Kept alive, so a step's address stays its own.
        let _held = h.app.session.undo.clone();
        let (before, redo) = (steps(&h), h.app.session.redo.len());
        h.app.start("sketch.constraint.horizontal_vertical");
        h.settle();
        let on_handle = guide.fit + (guide.mirror - guide.fit) * 0.6;
        for at in [Vec2::new(-20.0, 25.0), on_handle] {
            let at = screen(&mut h, at.x, at.y);
            press_and_move(&mut h, &[at]);
            release(&mut h, at);
        }
        assert_eq!(h.app.tool.as_ref().unwrap().point_picks.len(), 1, "full {full}: the point is picked, the alignment refused");
        assert!(h.app.status.as_ref().is_some_and(|s| s.2), "full {full}");
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert!(sk.curves.iter().all(|c| c.spline_handle_of.is_none()), "full {full}: no handle line stays");
        assert!(steps(&h) == before, "full {full}: every undo step is still there, the oldest too");
        assert_eq!(h.app.session.redo.len(), redo, "full {full}: nothing to redo");
    }
}

/// #25717: Horizontal/Vertical accepts a fit-point spline's tangent handle whether picked after
/// activating the tool (on stored or preview-only handles) or pre-selected alone or with Shift.
#[test]
fn horizontal_vertical_accepts_spline_tangent_handles_from_viewport_and_preselection() {
    use solidcraft_engine::sketch::{ConstraintKind, CurveKind};

    let click = |h: &mut Harness, at: egui::Pos2| {
        h.app.synthetic.push(egui::Event::PointerMoved(at));
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        play(h);
    };

    // 1. Stored handles: activating Horizontal/Vertical clears the spline selection, yet the
    //    tangent handle stays pickable and clicking its line constrains it horizontal.
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.spline.fit_point", json!({"points": [[-40, 0], [-15, 12], [15, -6], [40, 8]]}));
    run(&mut h, "sketch.spline.handles", json!({"curve": "s1"}));
    run(&mut h, "sketch.options", json!({"snap": false, "show_dimensions": false, "show_constraints": false}));
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let (handle_id, fit_pos, handle_pos) = {
        let sk = h.app.session.doc.sketch(sid).expect("sketch");
        let spline = sk.curve_index("s1").expect("spline");
        let CurveKind::Spline { pts, handles, .. } = &sk.curves[spline].kind else { panic!("fit spline") };
        let (fit, handle) = (pts[0], handles[0]);
        let line = sk
            .curves
            .iter()
            .find(|c| {
                c.spline_handle_of.as_deref() == Some("s1")
                    && matches!(c.kind, CurveKind::Line { a, b } if (a == fit && b == handle) || (a == handle && b == fit))
            })
            .expect("endpoint tangent handle line");
        (line.id.clone(), sk.point(fit).unwrap(), sk.point(handle).unwrap())
    };
    // Make the endpoint handle tilted slightly off horizontal (roughly horizontal, as in #25717).
    let tilted = fit_pos + Vec2::new(12.0, 2.5);
    let handle_pt_id = {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let CurveKind::Spline { handles, .. } = &sk.curves[sk.curve_index("s1").unwrap()].kind else { panic!() };
        sk.points[handles[0]].id.clone()
    };
    run(&mut h, "sketch.move_points", json!({"moves": [{"point": handle_pt_id, "to": [tilted.x, tilted.y]}]}));
    h.app.session.selection = vec![Sel::SketchCurve { id: "s1".into(), sketch: None }];
    h.settle();
    h.app.start("sketch.constraint.horizontal_vertical");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.constraint.horizontal_vertical"));
    h.settle();
    // Click on the mirrored arm of the tangent handle line (well away from endpoints).
    let click_world = fit_pos - (tilted - fit_pos) * 0.6;
    let at = screen(&mut h, click_world.x, click_world.y);
    click(&mut h, at);
    {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let ci = sk.curve_index(&handle_id).unwrap();
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { l } if l == ci)),
            "clicking the handle line must add a Horizontal constraint, got {:?}",
            sk.constraints
        );
        let CurveKind::Line { a, b } = sk.curves[ci].kind else { panic!() };
        let (pa, pb) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!((pa.y - pb.y).abs() < 1e-6, "handle must solve horizontal: {pa:?} -> {pb:?} (was {handle_pos:?})");
    }

    // 2. Pre-selecting [spline, handle] (Shift-click) or [handle] alone and running Horizontal/Vertical.
    for preselect_spline in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "sketch.create", json!({"plane": "XY"}));
        run(&mut h, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 4], [40, 2]]}));
        run(&mut h, "sketch.spline.handles", json!({"curve": "s1"}));
        let sid = h.app.session.active_sketch.unwrap();
        let line_id = h.app.session.doc.sketch(sid).unwrap().curves.iter().find(|c| c.spline_handle_of.as_deref() == Some("s1")).unwrap().id.clone();
        h.app.session.selection = if preselect_spline {
            vec![Sel::SketchCurve { id: "s1".into(), sketch: None }, Sel::SketchCurve { id: line_id.clone(), sketch: None }]
        } else {
            vec![Sel::SketchCurve { id: line_id.clone(), sketch: None }]
        };
        h.app.start("sketch.constraint.horizontal_vertical");
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let ci = sk.curve_index(&line_id).unwrap();
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } if l == ci)),
            "preselection (with spline={preselect_spline}) must constrain handle {line_id}: {:?}",
            sk.constraints
        );
    }

    // 3. Preview-only handles (not yet dragged/stored): select spline, start Horizontal/Vertical,
    //    and click the preview handle line — stores handles and constrains in one undo step.
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.spline.fit_point", json!({"points": [[-40, 0], [-15, 8], [15, -4], [40, 6]]}));
    run(&mut h, "sketch.options", json!({"snap": false, "show_dimensions": false, "show_constraints": false}));
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    let sid = h.app.session.active_sketch.unwrap();
    let preview = {
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(sid).unwrap().sketch;
        solidcraft_engine::view::spline_tangent_guides(sk, sk.curve_index("s1").unwrap())
    };
    assert!(preview[0].point.is_none(), "preview-only handle before click");
    h.app.session.selection = vec![Sel::SketchCurve { id: "s1".into(), sketch: None }];
    h.settle();
    let undo_before = h.app.session.undo.len();
    h.app.start("sketch.constraint.horizontal_vertical");
    h.settle();
    let mid_mirror = preview[0].fit + (preview[0].mirror - preview[0].fit) * 0.6;
    let at = screen(&mut h, mid_mirror.x, mid_mirror.y);
    click(&mut h, at);
    {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let handles: Vec<usize> =
            sk.curves.iter().enumerate().filter_map(|(i, c)| (c.spline_handle_of.as_deref() == Some("s1")).then_some(i)).collect();
        assert!(!handles.is_empty(), "clicking a preview handle line must store handles");
        assert!(
            sk.constraints
                .iter()
                .any(|c| matches!(c.kind, ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } if handles.contains(&l))),
            "clicking a preview handle line must constrain it: {:?}",
            sk.constraints
        );
    }
    assert_eq!(h.app.session.undo.len(), undo_before + 1, "storing handles + constraint is one undo step");
    run(&mut h, "edit.undo", json!({}));
    {
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert!(sk.curves.iter().all(|c| c.spline_handle_of.is_none()), "undo restores preview-only spline");
    }
}

/// Ctrl+Tab with a sketch point held: the drag ends in its own design. It used to go on in the
/// design that came in, moving its points and dropping its undo steps.
#[test]
fn a_point_drag_ends_with_its_design_when_another_tab_comes_in() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let design = |h: &mut Harness, x: f64| {
        run(h, "sketch.create", json!({"plane":"XY"}));
        run(h, "sketch.line", json!({"points":[[x,0],[x + 10.0,0]],"ids":["edge"],"infer":false}));
        run(h, "sketch.options", json!({"snap":false}));
    };
    let top = |h: &mut Harness| {
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 60.0;
        h.frames(3);
    };
    design(&mut h, 0.0);
    crate::documents::new_tab(&mut h.app);
    design(&mut h, -5.0);
    // More undo steps than the first design has.
    for y in [3.0, 6.0, 9.0] {
        run(&mut h, "sketch.line", json!({"points":[[0.0,y],[8.0,y]],"infer":false}));
    }
    let other = (h.app.session.doc.to_json(), h.app.session.undo.len());
    crate::documents::switch(&mut h.app, 0);
    top(&mut h);
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 10.0, 0.0);
    let b = screen(&mut h, 10.0, 4.0);
    press_and_move(&mut h, &[a, a + (b - a) * 0.5, b]);
    assert!(h.app.viewport.point_drag.is_some());
    // What Ctrl+Tab runs, with the button still down.
    run(&mut h, "view.next_tab", json!({}));
    assert_eq!(h.app.docs.active, 1);
    assert!(h.app.viewport.point_drag.is_none(), "the drag went on into the other design");
    let c = b + egui::vec2(20.0, -20.0);
    h.app.synthetic.push(egui::Event::PointerMoved(c));
    play(&mut h);
    release(&mut h, c);
    assert_eq!(h.app.session.doc.to_json(), other.0, "the other design is as it was");
    assert_eq!(h.app.session.undo.len(), other.1, "with its undo history");
    crate::documents::switch(&mut h.app, 0);
    top(&mut h);
    assert!(point(&h, "edge.end").dist(Vec2::new(10.0, 4.0)) < 1e-6, "{:?}", point(&h, "edge.end"));
    assert!(!h.app.session.model.is_stale(), "the model followed the drag");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    run(&mut h, "edit.undo", json!({}));
    assert!(point(&h, "edge.end").dist(Vec2::new(10.0, 0.0)) < 1e-6);
}
