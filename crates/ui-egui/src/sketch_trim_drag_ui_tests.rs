//! Trim by dragging: with Trim on, a press and drag draws a path, the pieces it crosses light
//! up, and letting go trims them all (`sketch.trim.path`) in one undo step. A click still trims
//! the one piece under it.

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::Shape;

use crate::scenario::Harness;

/// Two horizontal lines crossed by a vertical one, seen from the top, with Trim on. Returns the
/// vertical line's id.
fn ladder() -> (Harness, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [20, 0]], "connect": false}));
    run(&mut h, "sketch.line", json!({"points": [[0, 10], [20, 10]], "connect": false}));
    let v = run(&mut h, "sketch.line", json!({"points": [[10, -5], [10, 15]], "connect": false}))["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 60.0;
    h.frames(3);
    h.call("ui.start", json!({"command": "sketch.trim"}));
    h.frames(2);
    (h, v)
}

#[test]
fn dragging_across_pieces_trims_them_all_in_one_undo_step() {
    let (mut h, v) = ladder();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    // A zigzag across the vertical line's middle piece, three times, then down across the
    // lower line's right half.
    let a = screen(&mut h, 5.0, 8.0);
    let b = screen(&mut h, 15.0, 7.0);
    let c = screen(&mut h, 5.0, 5.0);
    let d = screen(&mut h, 15.0, -3.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    path.extend(steps(b, c, 8));
    path.extend(steps(c, d, 8));
    press_and_move(&mut h, &path);

    // While dragging: nothing has changed yet, and the two pieces to go light up (the middle
    // piece once).
    assert!(h.app.viewport.trim_drag);
    assert_eq!(h.app.session.doc.to_json(), before, "a drag changes nothing before it is let go");
    assert_eq!(h.app.session.undo.len(), undo);
    let lit = super::TRIM_REMOVED.with(|r| r.borrow().clone());
    assert_eq!(lit.len(), 2, "{lit:?}");

    release(&mut h, d);
    assert!(!h.app.viewport.trim_drag);
    assert!(super::TRIM_REMOVED.with(|r| r.borrow().is_empty()));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    // The vertical line keeps its ends; the lower line its left half.
    let sk = sketch(&h);
    let rest: Vec<Shape> = (0..sk.curves.len()).filter_map(|ci| sk.shape(ci)).collect();
    assert_eq!(rest.len(), 4, "{rest:?}");
    assert!(rest.iter().all(|s| s.dist(Vec2::new(10.0, 5.0)) > 1e-3 && s.dist(Vec2::new(15.0, 0.0)) > 1e-3), "{rest:?}");
    let lower = sk.shape(sk.curve_index(&v).unwrap()).unwrap();
    assert!(matches!(lower, Shape::Line { a, b } if a.dist(Vec2::new(10.0, -5.0)) < 1e-6 && b.dist(Vec2::new(10.0, 0.0)) < 1e-6), "{lower:?}");
    // Trim stays on for the next piece.
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.trim"));

    run(&mut h, "edit.undo", json!({}));
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn a_click_still_trims_one_piece_and_an_empty_drag_nothing() {
    let (mut h, v) = ladder();
    let undo = h.app.session.undo.len();
    // A drag that crosses nothing leaves the design alone.
    let a = screen(&mut h, 1.0, 3.0);
    let b = screen(&mut h, 8.0, 7.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 6));
    press_and_move(&mut h, &path);
    release(&mut h, b);
    assert_eq!(h.app.session.undo.len(), undo);

    // A click on the vertical line's middle piece trims just that piece.
    h.step(&json!({"click": {"sketch": [10, 5]}})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 4);
    assert!((0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(10.0, 5.0)) > 1e-3)));
    assert!(sk.curve_index(&v).is_some());
}

#[test]
fn a_click_that_moves_along_a_piece_still_trims_it() {
    // A press that moves on the way (#2448) beside the vertical line's middle piece, crossing
    // nothing: the release is the click, and trims the piece under it.
    let (mut h, _) = ladder();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 10.0, 3.0) + egui::vec2(3.0, 0.0);
    let b = screen(&mut h, 10.0, 7.0) + egui::vec2(3.0, 0.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 6));
    press_and_move(&mut h, &path);
    release(&mut h, b);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one trim");
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 4);
    assert!((0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(10.0, 5.0)) > 1e-3)));
}

fn native_pencil(h: &mut Harness, phase: egui::TouchPhase, pos: egui::Pos2) {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
    let phase_pointer = match phase {
        egui::TouchPhase::Start => Phase::Down,
        egui::TouchPhase::Move => Phase::Move,
        egui::TouchPhase::End => Phase::Up,
        egui::TouchPhase::Cancel => Phase::Cancel,
    };
    let mut pen = PointerEvent::new(Source::Pen, 99, phase_pointer, pos, 0.0);
    pen.buttons = u16::from(matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::Move));
    pen.button = Some(0);
    input.push(pen);
    input.note_touch_source(egui::TouchId(99), Source::Pen);
    h.frame_with_input(vec![egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(99), phase, pos, force: Some(0.5) }], input);
}

fn interrupted_native_trim(lost: bool) {
    let (mut h, _) = ladder();
    h.app.preferences.tablet_layout = true;
    h.app.preferences.pencil_mode = true;
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.frames(5);
    let before = h.app.session.doc.to_json();
    let depth = h.app.session.undo.len();
    let a = screen(&mut h, 5.0, 5.0);
    let b = screen(&mut h, 15.0, 5.0);
    let begin = |h: &mut Harness| {
        native_pencil(h, egui::TouchPhase::Start, a);
        for p in steps(a, b, 8) {
            native_pencil(h, egui::TouchPhase::Move, p);
        }
        assert!(h.app.viewport.trim_drag, "the native contact started a Trim path");
        assert!(!super::TRIM_REMOVED.with(|pieces| pieces.borrow().is_empty()), "the pending path crosses a real segment");
    };
    begin(&mut h);
    assert_eq!(h.app.session.doc.to_json(), before, "the drag is only a preview before release");
    if lost {
        h.frame_with_input(Vec::new(), crate::input_sources::PointerFrame { lost: true, native_touch_pointer: true, ..Default::default() });
    } else {
        native_pencil(&mut h, egui::TouchPhase::Cancel, b);
    }
    h.frames(3);
    assert_eq!(h.app.session.doc.to_json(), before, "an interrupted native Trim must not change geometry");
    assert_eq!(h.app.session.undo.len(), depth, "an interruption must not add an undo step");
    assert!(!h.app.viewport.trim_drag);
    assert!(super::TRIM_REMOVED.with(|pieces| pieces.borrow().is_empty()), "the cancelled preview is gone");
    assert_eq!(h.app.tool.as_ref().map(|tool| (tool.cmd, tool.pts.len())), Some(("sketch.trim", 0)));
    // Positive control: the same path still trims after cancellation, in one undo step.
    begin(&mut h);
    native_pencil(&mut h, egui::TouchPhase::End, b);
    assert_ne!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), depth + 1);
}

#[test]
fn cancelled_native_trim_discards_the_pending_path() {
    interrupted_native_trim(false);
}

#[test]
fn focus_loss_during_native_trim_discards_the_pending_path() {
    interrupted_native_trim(true);
}

/// A quick flick: the last move crosses the vertical line's middle piece and arrives in the same
/// frame as the release. It trims that piece, as it does when the move comes a frame earlier.
#[test]
fn a_move_that_arrives_with_the_release_still_trims() {
    let flick = |one_frame: bool| {
        let (mut h, _) = ladder();
        let undo = h.app.session.undo.len();
        let a = screen(&mut h, 5.0, 3.0);
        let b = screen(&mut h, 8.0, 3.0);
        let c = screen(&mut h, 15.0, 3.0);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        h.frame_with(vec![egui::Event::PointerMoved(a)]);
        h.frame_with(vec![button(a, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        h.frame_with(vec![egui::Event::PointerMoved(b)]);
        assert!(h.app.viewport.trim_drag, "the drag is under way before the flick");
        if one_frame {
            h.frame_with(vec![egui::Event::PointerMoved(c), button(c, false)]);
        } else {
            h.frame_with(vec![egui::Event::PointerMoved(c)]);
            h.frame_with(vec![button(c, false)]);
        }
        h.frames(3);
        assert!(!h.app.viewport.trim_drag);
        let sk = sketch(&h);
        let middle_gone = (0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(10.0, 5.0)) > 1e-3));
        (h.app.session.undo.len() - undo, sk.curves.len(), middle_gone)
    };
    assert_eq!(flick(false), (1, 4, true), "move and release apart");
    assert_eq!(flick(true), (1, 4, true), "move and release in one frame");
}

/// A drag across the vertical line's middle piece that ends with a short last step: the last
/// point kept is 2 px above the lower line, the release 1 px below it. The release trims both
/// pieces it crossed, the lower line's right half too.
#[test]
fn a_short_last_step_before_the_release_still_trims() {
    let last_step = |one_frame: bool| {
        let (mut h, _) = ladder();
        let undo = h.app.session.undo.len();
        let a = screen(&mut h, 5.0, 3.0);
        let b = screen(&mut h, 15.0, 3.0);
        let on_lower = screen(&mut h, 15.0, 0.0);
        let near = on_lower - egui::vec2(0.0, 2.0);
        let beyond = on_lower + egui::vec2(0.0, 1.0);
        let n = |p: egui::Pos2, q: egui::Pos2| ((p.distance(q) / 6.0).ceil() as usize).max(1);
        let mut path = vec![a];
        path.extend(steps(a, b, n(a, b)));
        path.extend(steps(b, near, n(b, near)));
        press_and_move(&mut h, &path);
        assert!(h.app.viewport.trim_drag, "the drag is under way before the last step");
        let button = egui::Event::PointerButton { pos: beyond, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
        if one_frame {
            h.frame_with(vec![egui::Event::PointerMoved(beyond), button]);
        } else {
            h.frame_with(vec![egui::Event::PointerMoved(beyond)]);
            h.frame_with(vec![button]);
        }
        h.frames(3);
        assert!(!h.app.viewport.trim_drag);
        let sk = sketch(&h);
        let gone = |x: f64, y: f64| (0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(x, y)) > 1e-3));
        (h.app.session.undo.len() - undo, gone(10.0, 5.0), gone(15.0, 0.0))
    };
    assert_eq!(last_step(false), (1, true, true), "move and release apart");
    assert_eq!(last_step(true), (1, true, true), "move and release in one frame");
}

/// A press beside the vertical line's middle piece that moves less than a path step before the
/// release is still a click: it trims the piece under it, and only that one.
#[test]
fn a_press_and_release_with_no_real_step_is_still_a_click() {
    let (mut h, _) = ladder();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 10.0, 5.0) + egui::vec2(1.0, 0.0);
    let b = a + egui::vec2(0.0, 3.0);
    press_and_move(&mut h, &[a, b]);
    let button = egui::Event::PointerButton { pos: b, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
    h.frame_with(vec![button]);
    h.frames(3);
    assert!(!h.app.viewport.trim_drag);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one trim");
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 4);
    assert!((0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(10.0, 5.0)) > 1e-3)));
}

/// The pointer goes on moving after the release in the same frame: what it crosses after the
/// button went up (the vertical line's lower piece) stays.
#[test]
fn a_move_after_the_release_in_the_same_frame_trims_nothing_more() {
    let (mut h, _) = ladder();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 5.0, 3.0);
    let b = screen(&mut h, 5.0, -3.0);
    let after = screen(&mut h, 15.0, -3.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.trim_drag);
    let button = egui::Event::PointerButton { pos: b, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
    h.frame_with(vec![button, egui::Event::PointerMoved(after)]);
    h.frames(3);
    assert!(!h.app.viewport.trim_drag);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one trim");
    let sk = sketch(&h);
    let gone = |x: f64, y: f64| (0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(x, y)) > 1e-3));
    assert!(gone(5.0, 0.0), "the lower line's left half, crossed before the release, goes");
    assert!(!gone(10.0, -2.5), "the vertical line's lower piece, crossed after the release, stays");
}

/// The button goes up outside the view, and in the same frame the pointer comes back in across
/// the vertical line's lower piece: the path ends where it was last in the view, so only the
/// piece crossed before the release goes.
#[test]
fn a_release_outside_the_view_adds_nothing_after_it() {
    let (mut h, _) = ladder();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 5.0, 3.0);
    let b = screen(&mut h, 5.0, -3.0);
    let back_in = screen(&mut h, 15.0, -3.0);
    let mut path = vec![a];
    path.extend(steps(a, b, 8));
    press_and_move(&mut h, &path);
    assert!(h.app.viewport.trim_drag);
    let rect = h.app.viewport.rect.unwrap();
    let outside = egui::pos2(rect.center().x, rect.top() - 30.0);
    assert!(!rect.contains(outside));
    let button = egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
    h.frame_with(vec![egui::Event::PointerMoved(outside), button, egui::Event::PointerMoved(back_in)]);
    h.frames(3);
    assert!(!h.app.viewport.trim_drag);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one trim");
    let sk = sketch(&h);
    let gone = |x: f64, y: f64| (0..sk.curves.len()).all(|ci| sk.shape(ci).is_some_and(|s| s.dist(Vec2::new(x, y)) > 1e-3));
    assert!(gone(5.0, 0.0), "the lower line's left half, crossed before the release, goes");
    assert!(!gone(10.0, -2.5), "the vertical line's lower piece, crossed after the release, stays");
}

fn run(h: &mut Harness, id: &str, p: Value) -> Value {
    match h.app.run(id, p.clone()) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn sketch(h: &Harness) -> solidcraft_engine::sketch::Sketch {
    let sid = h.app.session.active_sketch.expect("sketch mode");
    h.app.session.world_state().unwrap().sketch(sid).expect("the sketch").sketch.clone()
}

fn screen(h: &mut Harness, x: f64, y: f64) -> egui::Pos2 {
    let [sx, sy] = h.at(&json!({"sketch": [x, y]})).expect("on screen");
    egui::pos2(sx as f32, sy as f32)
}

fn steps(a: egui::Pos2, b: egui::Pos2, n: usize) -> Vec<egui::Pos2> {
    (1..=n).map(|i| a + (b - a) * (i as f32 / n as f32)).collect()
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

fn play(h: &mut Harness) {
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(2);
}

/// Clicks and a drag that start on an offset trim independent ends and preserve the expected undo history.
#[test]
fn trimming_construction_source_and_offsets_by_click_or_drag_is_independent() {
    for drag in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "sketch.create", json!({"plane":"XY"}));
        run(&mut h, "sketch.line", json!({"points":[[0,0],[40,40]],"construction":true,"infer":false,"connect":false,"ids":["source"]}));
        let out = run(&mut h, "sketch.offset", json!({"curves":["source"],"distance":2,"symmetric":true,"chain":false}));
        let parameter = out["param"].as_str().unwrap().to_string();
        let mut curves = vec!["source".to_string()];
        curves.extend(out["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()));
        run(&mut h, "sketch.line", json!({"points":[[-20,20],[60,20]],"infer":false,"connect":false}));
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 100.0;
        h.frames(3);
        h.call("ui.start", json!({"command":"sketch.trim"}));
        h.frames(2);
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        if drag {
            let a = screen(&mut h, 15.0, 5.0);
            let b = screen(&mut h, -10.0, 5.0);
            let mut path = vec![a];
            path.extend(steps(a, b, 16));
            let c = screen(&mut h, 15.0, 5.0);
            path.extend(steps(b, c, 16));
            path.extend(steps(c, b, 16));
            press_and_move(&mut h, &path);
            assert_eq!(h.app.session.doc.to_json(), before);
            release(&mut h, b);
        } else {
            let points = [[10.0 + 2f64.sqrt(), 10.0 - 2f64.sqrt()], [10.0 - 2f64.sqrt(), 10.0 + 2f64.sqrt()], [10.0, 10.0]];
            for point in points {
                h.step(&json!({"click":{"sketch":point}})).unwrap();
                h.frames(2);
            }
        }
        assert_eq!(h.app.session.undo.len(), undo + if drag { 1 } else { 3 }, "drag {drag}: {:?}", h.app.status);
        let sk = sketch(&h);
        assert_eq!(
            sk.constraints.iter().filter(|c| c.param.as_deref() == Some(&parameter)).count(),
            2,
            "distance dimensions survive actual Trim gestures"
        );
        let Shape::Line { a: origin, b: end } = sk.shape(sk.curve_index("source").unwrap()).unwrap() else { panic!("source line") };
        let direction = (end - origin).normalized().unwrap();
        for id in curves {
            let Shape::Line { a, .. } = sk.shape(sk.curve_index(&id).unwrap()).unwrap() else { panic!("line") };
            assert!((a.y - 20.0).abs() < 1e-5, "drag {drag}: {id} {a:?}");
            if id != "source" {
                assert!((direction.cross(a - origin).abs() - 2.0).abs() < 1e-6, "drag {drag}: {id} keeps 2 mm");
            }
        }
        for _ in 0..if drag { 1 } else { 3 } {
            run(&mut h, "edit.undo", json!({}));
        }
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

/// A click that trims a projected edge cuts a live copy and says the piece follows the edge (#8979).
#[test]
fn clicking_a_projected_edge_with_trim_says_the_piece_follows_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut h, "sketch.create", json!({"plane":"XY"}));
    run(&mut h, "sketch.project", json!({"refs":[{"body":"Body1"}],"projection_link":true}));
    run(&mut h, "sketch.line", json!({"points":[[3,-30],[3,30]],"connect":false,"infer":false}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 80.0;
    h.frames(3);
    h.call("ui.start", json!({"command": "sketch.trim"}));
    h.frames(2);
    let edges_before = sketch(&h).curves.iter().filter(|c| c.link.is_some() && c.cut_from.is_none()).count();
    for y in [-10.0, 10.0, 0.0, 20.0] {
        for x in [7.0, -7.0, 13.0, 17.0] {
            h.step(&json!({"click":{"sketch":[x, y]}})).unwrap();
            h.frames(2);
            if sketch(&h).curves.iter().any(|c| c.cut_from.is_some()) {
                break;
            }
        }
        if sketch(&h).curves.iter().any(|c| c.cut_from.is_some()) {
            break;
        }
    }
    let sk = sketch(&h);
    assert!(sk.curves.iter().any(|c| c.cut_from.is_some()), "a projected edge was cut live: {:?}", h.app.status);
    assert_eq!(sk.curves.iter().filter(|c| c.link.is_some() && c.cut_from.is_none()).count(), edges_before, "the edges stay in the link");
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("follows the projected edge")), "{:?}", h.app.status);
}
