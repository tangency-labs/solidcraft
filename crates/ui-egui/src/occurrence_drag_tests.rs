//! In Assemble mode (#28099) a left-button drag on a free part repositions it (#2804); outside the
//! mode parts don't move loosely.
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;

fn run(h: &mut Harness, id: &str, p: Value) -> Value {
    crate::test_support::run_around_assemble(&mut h.app, id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn screen(h: &mut Harness, p: Vec3) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"world": [p.x, p.y, p.z]})).expect("on screen");
    egui::pos2(x as f32, y as f32)
}

/// Where the placement `path` puts its origin.
fn origin(h: &Harness, path: &[u64]) -> Vec3 {
    let w = h.app.session.occurrence_placement(path).expect("placement").world;
    Vec3::new(w[3][0], w[3][1], w[3][2])
}

/// A grounded base (the design's first part) and a free 10 mm cube beside it, seen from the top, in
/// Assemble mode: (harness, base occurrence, free occurrence).
fn two_parts() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut occurrences = Vec::new();
    for (name, corner) in [("Base", [-5, -5, 0]), ("Free", [20, 0, 0])] {
        run(&mut h, "component.activate", json!({"component": "root"}));
        occurrences.push(run(&mut h, "component.create", json!({"name": name}))["occurrence"].as_u64().expect("occurrence"));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    }
    run(&mut h, "component.activate", json!({"component": "root"}));
    run(&mut h, "assemble.begin", json!({}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    (h, occurrences[0], occurrences[1])
}

fn play(h: &mut Harness) {
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(2);
}

/// Press at `a` (holding `modifiers`) and move to `b` in 12 frames, holding the button there.
fn press_and_move(h: &mut Harness, a: egui::Pos2, b: egui::Pos2, modifiers: egui::Modifiers) {
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    h.app.synthetic.push(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers });
    h.app.synthetic.extend((1..=12).map(|k| egui::Event::PointerMoved(a + (b - a) * (k as f32 / 12.0))));
    play(h);
}

fn release(h: &mut Harness, b: egui::Pos2) {
    h.app.synthetic.push(egui::Event::PointerButton { pos: b, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    play(h);
}

/// W588c: a part is dragged 30 mm in Y while a weld's bead is still being built (held here): it follows the pointer and
/// stays shown there, marked, the design as it was. Dragged on by 10 it waits as a second move. Undo shows it where the
/// first one left it, Escape and Cancel put it back, and the bead ready, the move is done by itself, in one undo step.
#[test]
fn a_part_is_dragged_while_a_bead_is_built_w588c() {
    let (mut h, _, free) = two_parts();
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let mut at = |y: f64| screen(&mut h, Vec3::new(25.0, y, 10.0));
    let (a, b, c) = (at(5.0), at(35.0), at(45.0));
    let steps = h.app.session.undo.len();
    let shown = |h: &Harness| h.app.session.shown_occurrence_placement(&[free]).unwrap().world[3][1];
    let waits = |h: &Harness, moves: usize, y: f64, what: &str| {
        assert!(origin(h, &[free]).len() < 1e-9 && h.app.session.undo.len() == steps, "{what}: the design is as it was");
        assert!((shown(h) - y).abs() < 0.5 && h.app.deferred_queue.len() == moves, "{what}: {} shown, {moves} moves", shown(h));
        assert_eq!(crate::weld_drag::marked(&h.app).is_some(), moves > 0, "{what}");
    };
    let held = crate::weld_wait::hold();
    press_and_move(&mut h, a, b, Default::default());
    assert!(super::active(&h.app) && (shown(&h) - 30.0).abs() < 0.5 && h.app.deferred_queue.is_empty(), "{}", shown(&h));
    assert!(super::cancel(&mut h.app));
    release(&mut h, b);
    waits(&h, 0, 0.0, "Escape");
    for (from, to, moves, y) in [(a, b, 1, 30.0), (b, c, 2, 40.0)] {
        press_and_move(&mut h, from, to, Default::default());
        release(&mut h, to);
        waits(&h, moves, y, "dropped");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(1);
    waits(&h, 1, 30.0, "Undo");
    h.app.cancel_computing();
    h.frames(1);
    waits(&h, 0, 0.0, "Cancel");
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    drop(held);
    h.frames(4);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
    assert!(h.app.session.undo.len() == steps + 1 && h.app.session.drag_moves().is_empty() && crate::weld_drag::marked(&h.app).is_none());
}

/// W887: a part dropped 30 mm on waits for a bead. Undo shows it back at 0, Redo at 30 again at once, marked, the design as
/// it was. The bead ready, it lands there in one step.
#[test]
fn redo_shows_a_dropped_part_where_it_was_dropped_w887() {
    let (mut h, _, free) = two_parts();
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    let steps = h.app.session.undo.len();
    let shown = |h: &Harness| h.app.session.shown_occurrence_placement(&[free]).unwrap().world[3][1];
    let held = crate::weld_wait::hold();
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    for (id, y, moves) in [("edit.undo", 0.0, 0), ("edit.redo", 30.0, 1)] {
        h.app.run(id, json!({})).unwrap();
        h.frames(1);
        assert!((shown(&h) - y).abs() < 0.5 && h.app.deferred_queue.len() == moves, "{id}: {} shown", shown(&h));
        assert_eq!(crate::weld_drag::marked(&h.app).is_some(), moves > 0, "{id}");
    }
    assert!(origin(&h, &[free]).len() < 1e-9 && h.app.session.undo.len() == steps, "the design is as it was");
    drop(held);
    h.frames(4);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
    assert!(h.app.session.undo.len() == steps + 1 && crate::weld_drag::marked(&h.app).is_none());
}

/// W588c: dropped by 30, then by 10, the first move is cancelled in its row: the part is shown at 10, where the second one
/// alone puts it. Dragged on from there, Undo gives up that drag only. The bead ready, it lands where it was shown.
#[test]
fn a_dropped_part_is_shown_where_it_will_land_w588c() {
    let (mut h, _, free) = two_parts();
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let mut at = |y: f64| screen(&mut h, Vec3::new(25.0, y, 10.0));
    let (a, b, c, d) = (at(5.0), at(35.0), at(45.0), at(15.0));
    let shown = |h: &Harness| h.app.session.shown_occurrence_placement(&[free]).unwrap().world[3][1];
    let held = crate::weld_wait::hold();
    for (from, to) in [(a, b), (b, c)] {
        press_and_move(&mut h, from, to, Default::default());
        release(&mut h, to);
    }
    assert!((shown(&h) - 40.0).abs() < 0.5, "{}", shown(&h));
    let first = format!("history:{}", h.app.deferred_queue[0].2);
    crate::operations::cancel(&mut h.app, &first).unwrap();
    h.frames(1);
    assert!((shown(&h) - 10.0).abs() < 0.5 && h.app.deferred_queue.len() == 1, "{}", shown(&h));

    press_and_move(&mut h, d, b, Default::default());
    assert!(super::active(&h.app) && (shown(&h) - 30.0).abs() < 0.5, "{}", shown(&h));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!super::active(&h.app) && h.app.deferred_queue.len() == 1);
    release(&mut h, b);
    assert!((shown(&h) - 10.0).abs() < 0.5, "{}", shown(&h));
    drop(held);
    h.frames(4);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 10.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
}

/// W588c: while a part dropped 30 further on waits, a program's request is answered on the design, where the part has not
/// moved yet: what it measures is what it was, and the part stays shown.
#[test]
fn a_program_reads_the_design_not_the_part_shown_w588c() {
    let (mut h, _, free) = two_parts();
    let ask = |h: &mut Harness| {
        let (answer, _) = h.call_queued("engine.execute", json!({"command": "inspect.measure", "params": {}}));
        assert_eq!(answer["ok"], true, "{answer}");
        answer["result"].clone()
    };
    let before = ask(&mut h);
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    let held = crate::weld_wait::hold();
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    let there = h.app.session.world_state().unwrap();
    assert_eq!(ask(&mut h), before);
    assert!((h.app.session.shown_occurrence_placement(&[free]).unwrap().world[3][1] - 30.0).abs() < 0.5, "still shown");
    let mut design = None;
    crate::weld_drag::for_a_program(&mut h.app, |app| design = app.session.world_state().ok());
    let top = |world: &solidcraft_engine::doc::ModelState| world.bodies.iter().map(|b| b.body.exact_bounds().unwrap().max.y).fold(0.0, f64::max);
    assert!((top(&there) - 40.0).abs() < 0.5 && (top(&design.unwrap()) - 10.0).abs() < 1e-6, "{}", top(&there));
    drop(held);
}

/// W588c: a part dropped while a bead is built is unsaved work, and a drag not let go yet is too: Save waits for it. A
/// typed move waiting shows nothing ahead, so a part is not dragged after it: the status line says so.
#[test]
fn a_dropped_part_is_unsaved_and_a_typed_move_goes_first_w588c() {
    let (mut h, _, free) = two_parts();
    let file = h.dir.join("dropped.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    let held = crate::weld_wait::hold();
    press_and_move(&mut h, a, b, Default::default());
    assert!(crate::weld_wait::pending(&h.app), "while it is dragged");
    crate::toolbar::save(&mut h.app);
    release(&mut h, b);
    assert!(h.app.saving.is_none() && crate::documents::check_close_without_prompt(&h.app, None, false).is_err());
    drop(held);
    while crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
        h.frames(1);
    }
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    let y = saved.occurrences.iter().find(|o| o.id == free).unwrap().transform[3][1];
    assert!((y - 30.0).abs() < 0.5, "{y}");

    let held = crate::weld_wait::hold();
    h.app.run("occurrence.move", json!({"occurrence": free, "translate": [0, -30, 0], "capture": true})).unwrap();
    press_and_move(&mut h, b, a, Default::default());
    assert!(!super::active(&h.app) && h.app.status.is_some());
    release(&mut h, a);
    drop(held);
}

/// W588c, the part no longer refused: once the bead is ready the drag runs on the design as ever, 30 mm in Y.
#[test]
fn a_drag_runs_on_the_design_once_the_beads_are_ready_w588() {
    let (mut h, _, free) = two_parts();
    h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
}

/// W661: a free part is dragged 30 mm in Y past a plug weld it has nothing to do with: the weld's hole is not read again
/// for a frame of that, but once when the part is let go, as every part counts (W628).
#[test]
fn a_drag_reads_no_plug_s_hole_per_frame_w661() {
    let (mut h, _, _) = two_parts();
    let plate = |name: &str, z: f64| json!({"length": 40, "width": 40, "height": 8, "corner": [200, 200, z], "operation": "new", "body_name": name});
    run(&mut h, "solid.box", plate("Plate", 0.0));
    run(&mut h, "solid.hole", json!({"position": [220, 220, 8], "direction": [0, 0, -1], "diameter": 12, "targets": ["Plate"]}));
    run(&mut h, "solid.box", plate("Under", -8.0));
    let state = h.app.session.world_state().unwrap();
    let top = state.body("Plate").unwrap().body.face_hits_by_ray([234.0, 220.0, 50.0], [0.0, 0.0, -1.0]).unwrap();
    let top = top.into_iter().find(|hit| (hit.point[2] - 8.0).abs() < 1e-6).unwrap();
    let picks = json!({"hole": [{"face": top.point, "body": "Plate", "index": top.face}]});
    run(&mut h, "weld.create", json!({"weld_type": "plug", "picks": picks}));
    let reads = |h: &Harness| {
        assert_eq!(crate::model_weld_symbols::worked(&h.app).len(), 1);
        crate::model_weld_symbols::hole_reads()
    };
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    let before = reads(&h);
    press_and_move(&mut h, a, b, Default::default());
    assert!(super::active(&h.app));
    assert_eq!(reads(&h), before, "while it is dragged");
    release(&mut h, b);
    assert_eq!(reads(&h), before + 1, "let go");
}

/// Right after a drag, one click on the ribbon's Finish leaves Assemble mode, with the part where
/// it was dragged.
#[test]
fn one_finish_click_after_a_drag_leaves_assemble_mode() {
    let (mut h, _, free) = two_parts();
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(h.app.session.assembling());
    crate::test_support::click(&mut h, "button:assemble.finish");
    assert!(!h.app.session.assembling(), "one click finishes the mode");
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
}

/// Assemble mode opens its own tab, as a sketch opens SKETCH: the assembly tools, with Finish and
/// Cancel pinned at the ribbon's right end in the Exit group, as Finish Sketch is. Finish and
/// Cancel each go back to the tab the mode was started from; the ASSEMBLE tab keeps only Start.
#[test]
fn assemble_mode_opens_its_own_tab_with_finish_at_the_right_like_a_sketch() {
    let tab = crate::workspace::ASSEMBLE_MODE_TAB;
    let (mut h, _, _) = two_parts();
    for exit in ["assemble.finish", "assemble.cancel"] {
        h.app.run("assemble.finish", json!({})).ok();
        h.settle();
        assert!(!crate::workspace::visible_tabs(&h.app).contains(&tab), "no mode tab outside the mode");
        crate::test_support::click(&mut h, "tab:ASSEMBLE");
        h.settle();
        assert!(crate::scenario::rect_of("button:assemble.finish").is_none(), "the ASSEMBLE tab keeps only Start");
        crate::test_support::click(&mut h, "button:assemble.begin");
        h.settle();
        assert!(h.app.session.assembling());
        assert_eq!(h.app.ui.tab, tab, "the mode opens its own tab");
        assert!(crate::toolbar::contextual_tab(&h.app, tab), "styled as SKETCH is");
        assert!(crate::toolbar::exit_panel(tab, "FINISH ASSEMBLE"), "the Exit group, as FINISH SKETCH");
        for id in ["joint.create", "joint.rigid_group", "occurrence.ground", "explode.create"] {
            assert!(crate::scenario::rect_of(&format!("button:{id}")).is_some(), "{id} on the mode tab");
        }
        let finish = crate::scenario::rect_of("button:assemble.finish").expect("Finish shown");
        let cancel = crate::scenario::rect_of("button:assemble.cancel").expect("Cancel shown");
        let joint = crate::scenario::rect_of("button:joint.create").expect("Joint shown");
        assert!(finish.left() > joint.right() && cancel.left() > joint.right(), "Finish and Cancel at the right end");
        crate::test_support::click(&mut h, &format!("button:{exit}"));
        h.settle();
        assert!(!h.app.session.assembling(), "{exit} leaves the mode");
        assert_eq!(h.app.ui.tab, "ASSEMBLE", "{exit} goes back to the tab the mode was started from");
    }
}

/// Dragged by its top face, a free part follows the pointer in the plane facing the view, in one
/// undo step that undo takes back; frames are not echoed one by one.
#[test]
fn dragging_a_free_part_moves_it_in_one_undo_step() {
    let (mut h, base, free) = two_parts();
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == base && o.grounded), "the first part is grounded");
    let undo = h.app.session.undo.len();
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_some() && h.app.viewport.boxsel.is_none(), "the drag moves the part, not a selection box");
    release(&mut h, b);
    assert!(h.app.viewport.occurrence_drag.is_none());
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
    assert!(origin(&h, &[base]).dist(Vec3::ZERO) < 1e-9, "the grounded part stays");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    assert_eq!(h.app.session.undo.last().map(|s| s.label.as_str()), Some("Drag Occurrence"));
    assert!(h.app.session.pending_moves.is_empty(), "the position is captured");
    assert!(!h.app.session.log.iter().any(|l| l.contains("Drag Occurrence")), "frames are not echoed: {:?}", h.app.session.log);
    run(&mut h, "edit.undo", json!({}));
    assert!(origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9, "{:?}", origin(&h, &[free]));
}

#[test]
fn clearing_a_joint_pick_lets_the_part_move_and_be_picked_again() {
    let (mut h, base, free) = two_parts();
    h.call("ui.camera", json!({"target": [38, 0, 0]}));
    h.app.start("joint.create");
    h.settle();
    h.step(&json!({"click": {"world": [3, -3, 10]}})).unwrap();
    let first = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert_eq!(first.len(), 1);
    h.step(&json!({"click": {"world": [25, 5, 10]}})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.preview.active, "{:?}", h.app.preview.error);
    h.step(&json!({"click": {"handle": "dialog:clear:Component 2"}})).unwrap();
    h.settle();
    assert!(!h.app.preview.active);

    let undo = h.app.session.undo.len();
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_some() && h.app.viewport.boxsel.is_none());
    h.step(&json!({"key": "Escape"})).unwrap();
    release(&mut h, b);
    assert_eq!(origin(&h, &[free]), Vec3::ZERO);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, first);

    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5);
    assert_eq!(origin(&h, &[base]), Vec3::ZERO);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, first);
    assert!(d.inputs[1].items.is_empty() && d.active == 1);

    h.step(&json!({"click": {"world": [25, 35, 10]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, first);
    let snap = crate::dialogs_assembly::picked_snap(&h.app, &d.inputs[1].items[0]).unwrap();
    assert!(snap.at.dist(Vec3::new(25.0, 35.0, 10.0)) < 0.5, "{snap:?}");
}

#[test]
fn a_joint_origin_plane_or_axis_holds_its_part_until_cleared() {
    for item in ["XY", "Z"] {
        let (mut h, _, free) = two_parts();
        h.call("ui.camera", json!({"target": [38, 0, 0]}));
        h.app.start("joint.create");
        h.settle();
        let name = solidcraft_engine::origins::key(&[free], item);
        let pick = if item == "XY" { Sel::Plane { name, feature: None } } else { Sel::Axis { name, feature: None } };
        h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
        h.settle();
        let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
        press_and_move(&mut h, a, b, Default::default());
        release(&mut h, b);
        assert_eq!(origin(&h, &[free]), Vec3::ZERO);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [pick]);

        h.step(&json!({"click": {"handle": "dialog:clear:Component 1"}})).unwrap();
        h.settle();
        press_and_move(&mut h, a, b, Default::default());
        release(&mut h, b);
        assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5);
    }
}

#[test]
fn a_joint_pick_keeps_the_same_part_in_another_copy_in_place() {
    let (mut h, _, holder) = two_parts();
    run(&mut h, "component.activate", json!({"component": "Free"}));
    let inner = run(&mut h, "component.create", json!({"name": "Inner"}))["occurrence"].as_u64().unwrap();
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    run(&mut h, "occurrence.copy", json!({"component": "Free", "translate": [0, -40, 0]}));
    run(&mut h, "assembly.drag_scope", json!({"scope": "subassembly"}));
    h.call("ui.camera", json!({"target": [60, 0, 0]}));
    h.app.start("joint.create");
    h.settle();
    h.step(&json!({"click": {"world": [45, 5, 10]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1);
    let before = origin(&h, &[holder, inner]);
    let (a, b) = (screen(&mut h, Vec3::new(45.0, -35.0, 10.0)), screen(&mut h, Vec3::new(45.0, -15.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert_eq!(origin(&h, &[holder, inner]), before);
}

#[test]
fn picking_a_joint_does_not_drag_a_floating_chain() {
    let (mut h, base, free) = two_parts();
    run(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": false}));
    let at = |o| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut h, "joint.create", json!({"type": "revolute", "a": at(base), "b": at(free), "flip": true}));
    assert_eq!(h.app.session.drag_group(&[free]).unwrap().len(), 2);
    h.call("ui.camera", json!({"target": [38, 0, 0]}));
    h.app.start("joint.create");
    h.settle();
    let before = h.app.session.doc.clone();
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.joint_drag.is_none());
    release(&mut h, b);
    assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
}

#[test]
fn freecad_gesture_dragging_a_free_part_moves_it_without_orbiting() {
    let (mut h, _, free) = two_parts();
    h.app.preferences.navigation.nav = crate::prefs::FREECAD_GESTURE_NAV.to_owned();
    let cam = h.app.cam;
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[free]));
    assert_eq!(h.app.cam, cam, "the part drag leaves the camera in place");
}

/// Only the primary button drags a part (owner, 12-04): outside Assemble mode (where the right
/// button spins a free part instead) a right drag and a middle drag on the free part leave it where
/// it was, start no part drag and add no undo step; the middle one pans the view instead. A left
/// drag in the mode after them still moves it.
#[test]
fn only_the_primary_button_drags_a_part() {
    let (mut h, _, free) = two_parts();
    run(&mut h, "assemble.finish", json!({}));
    let undo = h.app.session.undo.len();
    let view = h.app.cam;
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let cam = h.app.cam;
        let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        h.app.synthetic.push(egui::Event::PointerButton { pos: a, button, pressed: true, modifiers: Default::default() });
        h.app.synthetic.extend((1..=12).map(|k| egui::Event::PointerMoved(a + (b - a) * (k as f32 / 12.0))));
        play(&mut h);
        assert!(h.app.viewport.occurrence_drag.is_none(), "{button:?}: no part drag");
        h.app.synthetic.push(egui::Event::PointerButton { pos: b, button, pressed: false, modifiers: Default::default() });
        play(&mut h);
        h.app.viewport.context_menu = None;
        assert!(origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9, "{button:?} moved the part: {:?}", origin(&h, &[free]));
        assert_eq!(h.app.session.undo.len(), undo, "{button:?}: no undo step");
        if button == egui::PointerButton::Middle {
            assert_ne!(h.app.cam, cam, "the middle drag pans the view");
        }
    }
    // Back to the top view the right and middle drags turned and panned.
    h.app.cam = view;
    h.frames(2);
    run(&mut h, "assemble.begin", json!({}));
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "a left drag still moves it: {:?}", origin(&h, &[free]));
}

/// Outside Assemble mode nothing moves loosely (owner, 12-07, #28099): a left drag on a free part
/// leaves it where it is, draws a selection box and adds no undo step. Move, Align and Joints still
/// place it.
#[test]
fn outside_assemble_mode_a_drag_on_a_free_part_moves_nothing() {
    let (mut h, _, free) = two_parts();
    run(&mut h, "assemble.finish", json!({}));
    let undo = h.app.session.undo.len();
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_some(), "a selection box, no part drag");
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9, "{:?}", origin(&h, &[free]));
    assert_eq!(h.app.session.undo.len(), undo);
}

/// A drag from empty space, with Alt held there, or with Shift or Ctrl held on a free part, draws
/// a selection box and moves nothing. (Alt held on a free part turns it: `occurrence_rotate`.)
#[test]
fn empty_space_and_modifier_drags_draw_a_selection_box() {
    let (mut h, base, free) = two_parts();
    let cases = [
        (Vec3::new(-40.0, 40.0, 0.0), egui::Modifiers::NONE),
        (Vec3::new(25.0, 5.0, 10.0), egui::Modifiers::SHIFT),
        (Vec3::new(25.0, 5.0, 10.0), egui::Modifiers::CTRL),
        (Vec3::new(25.0, 5.0, 10.0), egui::Modifiers { command: true, mac_cmd: true, ..Default::default() }),
        (Vec3::new(-40.0, 40.0, 0.0), egui::Modifiers::ALT),
    ];
    for (at, modifiers) in cases {
        let undo = h.app.session.undo.len();
        let a = screen(&mut h, at);
        let b = a + egui::vec2(60.0, 40.0);
        press_and_move(&mut h, a, b, modifiers);
        assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_some(), "{at:?} {modifiers:?}: a selection box");
        release(&mut h, b);
        assert!(origin(&h, &[base]).dist(Vec3::ZERO) < 1e-9 && origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9, "{at:?} {modifiers:?}");
        assert_eq!(h.app.session.undo.len(), undo, "{at:?} {modifiers:?}");
    }
}

/// Escape during a drag puts the part back and leaves no undo step.
#[test]
fn escape_cancels_a_drag() {
    let (mut h, _, free) = two_parts();
    let undo = h.app.session.undo.len();
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(origin(&h, &[free]).dist(Vec3::ZERO) > 1.0, "it moved while dragged");
    for pressed in [true, false] {
        h.app.synthetic.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
    }
    play(&mut h);
    assert!(h.app.viewport.occurrence_drag.is_none());
    assert!(origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9, "{:?}", origin(&h, &[free]));
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9, "the release after Escape moves nothing");
    assert_eq!(h.app.session.undo.len(), undo);
}

/// The status line's text, empty when there is none.
fn status(h: &Harness) -> String {
    h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default()
}

/// A drag on the grounded part moves nothing, draws no selection box, and the status line says the
/// part is grounded.
#[test]
fn a_drag_on_a_grounded_part_says_why_it_stays() {
    let (mut h, base, free) = two_parts();
    let undo = h.app.session.undo.len();
    // Off the origin, whose axes a press on the base's centre picks first.
    let a = screen(&mut h, Vec3::new(3.0, -3.0, 10.0));
    let b = a + egui::vec2(60.0, 40.0);
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_none(), "no drag and no selection box");
    assert!(status(&h).contains("grounded"), "{:?}", status(&h));
    release(&mut h, b);
    assert!(!h.app.viewport.refused_press, "the release ends the refused press");
    assert!(origin(&h, &[base]).dist(Vec3::ZERO) < 1e-9 && origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9);
    assert_eq!(h.app.session.undo.len(), undo);
    // The next drag from empty space draws a box again.
    let a = screen(&mut h, Vec3::new(-40.0, 40.0, 0.0));
    press_and_move(&mut h, a, a + egui::vec2(60.0, 40.0), Default::default());
    assert!(h.app.viewport.boxsel.is_some(), "a selection box from empty space");
    release(&mut h, a + egui::vec2(60.0, 40.0));
}

/// A body that is in no component has no placement to move: the drag says so and draws no box.
#[test]
fn a_drag_on_a_plain_body_says_it_needs_a_component() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 0]}));
    run(&mut h, "assemble.begin", json!({}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    let doc = h.app.session.doc.clone();
    let a = screen(&mut h, Vec3::new(3.0, -3.0, 10.0));
    let b = a + egui::vec2(60.0, 40.0);
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_none(), "no drag and no selection box");
    assert!(status(&h).contains("component"), "{:?}", status(&h));
    release(&mut h, b);
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the design is unchanged");
}

/// New Component nests each new component under the active one, so the second part of a design
/// made the default way sits inside the first, grounded one, and is active. In Assemble mode a
/// drag on it moves it inside the grounded part, with it or the design active, and a drag on the
/// grounded part moves nothing.
#[test]
fn in_assemble_mode_a_part_inside_a_grounded_part_moves_whatever_is_active() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let base = run(&mut h, "component.create", json!({"name": "Base"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 0]}));
    let block = run(&mut h, "component.create", json!({"name": "Block"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    assert!(h.app.session.occurrence_placement(&[base, block]).is_ok(), "Block is placed inside Base");
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == base && o.grounded), "the first part is grounded");
    run(&mut h, "assemble.begin", json!({}));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 25.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[base, block]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "Block active: {:?}", origin(&h, &[base, block]));
    run(&mut h, "component.activate", json!({"component": "root"}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 25.0, 10.0)), screen(&mut h, Vec3::new(35.0, 25.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[base, block]).dist(Vec3::new(10.0, 20.0, 0.0)) < 0.5, "design active: {:?}", origin(&h, &[base, block]));
    assert!(origin(&h, &[base]).dist(Vec3::ZERO) < 1e-9, "the grounded part stays");
}

/// In Assemble mode a drag on a part inside a free assembly moves the whole assembly, whichever
/// component is active: the outermost placement that is not grounded.
#[test]
fn in_assemble_mode_the_outermost_free_placement_moves() {
    let (mut h, _, free) = two_parts();
    let asm = h.app.session.doc.occurrences.iter().find(|o| o.id == free).map_or(0, |o| o.component);
    run(&mut h, "component.activate", json!({"component": asm}));
    let leaf = run(&mut h, "component.create", json!({"name": "Leaf"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(42.0, 2.0, 4.0)), screen(&mut h, Vec3::new(42.0, 22.0, 4.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "the assembly moves: {:?}", origin(&h, &[free]));
    assert!(origin(&h, &[free, leaf]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "with its part");
    run(&mut h, "component.activate", json!({"component": asm, "occurrence": free, "path": [free]}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(42.0, 22.0, 4.0)), screen(&mut h, Vec3::new(52.0, 22.0, 4.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(10.0, 20.0, 0.0)) < 0.5, "the active assembly moves too: {:?}", origin(&h, &[free]));
    assert!(origin(&h, &[free, leaf]).dist(Vec3::new(10.0, 20.0, 0.0)) < 0.5, "with its part: {:?}", origin(&h, &[free, leaf]));
}

/// The world placement of `path`, exactly.
fn world(h: &Harness, path: &[u64]) -> solidcraft_engine::doc::Mat {
    h.app.session.occurrence_placement(path).expect("placement").world
}

/// With Drag set to Subassembly or Local joint, a drag and an Alt-turn on a free part inside a
/// free subassembly move the part inside it and leave the subassembly's own placement exactly
/// where it is; on Whole assembly the same drag moves the subassembly, as before.
#[test]
fn on_subassembly_a_part_in_a_free_subassembly_moves_inside_it() {
    let (mut h, _, free) = two_parts();
    let asm = h.app.session.doc.occurrences.iter().find(|o| o.id == free).map_or(0, |o| o.component);
    run(&mut h, "component.activate", json!({"component": asm}));
    let leaf = run(&mut h, "component.create", json!({"name": "Leaf"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(42.0, 2.0, 4.0)), screen(&mut h, Vec3::new(42.0, 22.0, 4.0)));
    let (stays, leaf_at) = (world(&h, &[free]), world(&h, &[free, leaf]));
    for scope in ["subassembly", "joint"] {
        run(&mut h, "assembly.drag_scope", json!({ "scope": scope }));
        press_and_move(&mut h, a, b, Default::default());
        release(&mut h, b);
        assert_eq!(world(&h, &[free]), stays, "{scope}: the subassembly stays");
        assert!(
            origin(&h, &[free, leaf]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5,
            "{scope}: the part moves inside it: {:?}",
            origin(&h, &[free, leaf])
        );
        run(&mut h, "edit.undo", json!({}));
        press_and_move(&mut h, a, b, egui::Modifiers::ALT);
        release(&mut h, b);
        assert_eq!(world(&h, &[free]), stays, "{scope}: an Alt-turn leaves the subassembly too");
        assert_ne!(world(&h, &[free, leaf]), leaf_at, "{scope}: the part turns");
        run(&mut h, "edit.undo", json!({}));
        assert_eq!(world(&h, &[free, leaf]), leaf_at);
    }
    run(&mut h, "assembly.drag_scope", json!({"scope": "assembly"}));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "Whole assembly moves the subassembly: {:?}", origin(&h, &[free]));
}

/// With Drag set to Active component's parts, the active component says what a drag moves: a tool
/// head with no body of its own, holding a hot end of two parts, inside a free printer. With the
/// printer active the tool head moves as one group, with the tool head active the hot end does,
/// with the design active the printer does, and a part outside the active component stays.
#[test]
fn on_active_component_a_nested_subassembly_moves_as_a_group() {
    let (mut h, base, printer) = two_parts();
    let component = |h: &Harness, occurrence: u64| h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).map_or(0, |o| o.component);
    let inside = |h: &mut Harness, parent: u64, name: &str| {
        run(h, "component.activate", json!({ "component": component(h, parent) }));
        run(h, "component.create", json!({ "name": name }))["occurrence"].as_u64().expect("occurrence")
    };
    let head = inside(&mut h, printer, "Tool head");
    let hot_end = inside(&mut h, head, "Hot end");
    let nozzle = inside(&mut h, hot_end, "Nozzle");
    run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0]}));
    let heater = inside(&mut h, hot_end, "Heater");
    run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [50, 0, 0]}));
    let paths = [
        vec![printer],
        vec![printer, head],
        vec![printer, head, hot_end],
        vec![printer, head, hot_end, nozzle],
        vec![printer, head, hot_end, heater],
    ];
    run(&mut h, "assembly.drag_scope", json!({"scope": "active"}));
    // The occurrence whose component is active, and how many of `paths` stay: those above what moves.
    for (active, stay) in [(0, 0), (printer, 1), (head, 2), (hot_end, 3)] {
        let target = component(&h, active);
        run(&mut h, "component.activate", json!({ "component": target }));
        h.frames(2);
        let before: Vec<Vec3> = paths.iter().map(|p| origin(&h, p)).collect();
        let (a, b) = (screen(&mut h, Vec3::new(42.0, 2.0, 4.0)), screen(&mut h, Vec3::new(42.0, 22.0, 4.0)));
        press_and_move(&mut h, a, b, Default::default());
        release(&mut h, b);
        for (k, (path, was)) in paths.iter().zip(&before).enumerate() {
            // Inside the hot end the nozzle moves on its own, and the heater beside it stays.
            let moves = k >= stay && !(active == hot_end && path.last() == Some(&heater));
            let by = origin(&h, path) - *was;
            let wanted = Vec3::new(0.0, if moves { 20.0 } else { 0.0 }, 0.0);
            assert!(by.dist(wanted) < 0.5, "active {active}, {path:?}: {by:?}, not {wanted:?}");
        }
        run(&mut h, "edit.undo", json!({}));
        assert!(paths.iter().zip(&before).all(|(p, was)| origin(&h, p).dist(*was) < 1e-9), "one undo step");
    }
    // The base is not inside the active tool head: it stays, and the status line says why.
    run(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": false}));
    let target = component(&h, head);
    run(&mut h, "component.activate", json!({ "component": target }));
    h.frames(2);
    let (stays, steps) = (world(&h, &[base]), h.app.session.undo.len());
    let (a, b) = (screen(&mut h, Vec3::new(0.0, 0.0, 10.0)), screen(&mut h, Vec3::new(0.0, 20.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert_eq!((world(&h, &[base]), h.app.session.undo.len()), (stays, steps));
    assert!(status(&h).contains("Active component's parts"), "{}", status(&h));
}

/// With Drag set to Active component's parts, a free part inside the active component that a joint
/// ties to a part outside it would carry that part along: nothing moves, and the status line names
/// the part outside (#30824).
#[test]
fn on_active_component_a_part_joined_to_one_outside_stays() {
    let (mut h, base, holder) = two_parts();
    run(&mut h, "component.activate", json!({"component": "Free"}));
    let inner = run(&mut h, "component.create", json!({"name": "Inner"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
    run(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": false}));
    let at = |o: u64| json!({"occurrence": o, "point": [30, 5, 10], "z": [0, 0, 1]});
    run(&mut h, "joint.create", json!({"type": "revolute", "a": at(base), "b": at(inner), "flip": true, "name": "Hinge"}));
    run(&mut h, "component.activate", json!({"component": "Free"}));
    run(&mut h, "assembly.drag_scope", json!({"scope": "active"}));
    h.frames(3);
    let paths = [vec![base], vec![holder], vec![holder, inner]];
    let places = |h: &Harness| paths.iter().map(|p| world(h, p)).collect::<Vec<_>>();
    let (before, undo) = (places(&h), h.app.session.undo.len());
    let (a, b) = (screen(&mut h, Vec3::new(45.0, 5.0, 10.0)), screen(&mut h, Vec3::new(45.0, 25.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert_eq!((places(&h), h.app.session.undo.len()), (before, undo));
    assert!(status(&h).contains("joints would carry Base:1 along"), "{}", status(&h));
}

/// With Drag set to Active component's parts and the second placement of a component active, two
/// free parts a joint ties together inside it move as one, whichever placement names the other
/// part (#30824).
#[test]
fn on_active_component_joined_parts_move_together_in_a_second_copy() {
    let (mut h, _, holder) = two_parts();
    let mut parts = Vec::new();
    for (name, corner) in [("Left", [40, 0, 0]), ("Right", [55, 0, 0])] {
        run(&mut h, "component.activate", json!({"component": "Free"}));
        parts.push(run(&mut h, "component.create", json!({ "name": name }))["occurrence"].as_u64().expect("occurrence"));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    }
    let at = |o: u64| json!({"occurrence": o, "point": [52, 5, 10], "z": [0, 0, 1]});
    run(&mut h, "joint.create", json!({"type": "revolute", "a": at(parts[0]), "b": at(parts[1]), "flip": true, "name": "Hinge"}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    let copy = run(&mut h, "occurrence.copy", json!({"component": "Free", "translate": [0, -40, 0]}))["occurrence"].as_u64().expect("occurrence");
    let component = h.app.session.doc.occurrences.iter().find(|o| o.id == copy).map_or(0, |o| o.component);
    run(&mut h, "component.activate", json!({"component": component, "occurrence": copy, "path": [copy]}));
    run(&mut h, "assembly.drag_scope", json!({"scope": "active"}));
    h.frames(3);
    let stays = [world(&h, &[holder]), world(&h, &[copy])];
    let before = parts.iter().map(|p| origin(&h, &[copy, *p])).collect::<Vec<_>>();
    // On Left in the second placement: x 40 to 50, y -40 to -30.
    let (a, b) = (screen(&mut h, Vec3::new(43.0, -37.0, 10.0)), screen(&mut h, Vec3::new(43.0, -17.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(!status(&h).contains("not inside the active component"), "{}", status(&h));
    for (part, was) in parts.iter().zip(before) {
        let by = origin(&h, &[copy, *part]) - was;
        assert!(by.dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "{part}: {by:?}");
    }
    assert_eq!([world(&h, &[holder]), world(&h, &[copy])], stays, "both placements stay");
}

/// Align follows the Drag choice as a drag does: on Subassembly, aligning a face of a free part
/// inside a free subassembly to the base's top moves the part, flush, and leaves the
/// subassembly's placement exactly where it is.
#[test]
fn on_subassembly_align_moves_a_part_in_a_free_subassembly_not_the_subassembly() {
    let (mut h, _, free) = two_parts();
    let asm = h.app.session.doc.occurrences.iter().find(|o| o.id == free).map_or(0, |o| o.component);
    run(&mut h, "component.activate", json!({"component": asm}));
    let leaf = run(&mut h, "component.create", json!({"name": "Leaf"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    run(&mut h, "assembly.drag_scope", json!({"scope": "subassembly"}));
    h.frames(2);
    let stays = world(&h, &[free]);
    // Off the faces' centres and edges, so the clicks take the faces, not a snap point.
    let (from, to) = (Vec3::new(41.0, 3.0, 4.0), Vec3::new(1.0, -2.0, 10.0));
    crate::test_support::click(&mut h, "button:occurrence.align");
    for p in [from, to] {
        let at = screen(&mut h, p);
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).expect("OK");
    h.frames(2);
    assert!(h.app.dialog.is_none(), "OK closes it: {:?}", h.app.status);
    assert_eq!(world(&h, &[free]), stays, "the subassembly stays");
    let moved = solidcraft_engine::doc::apply_point(&world(&h, &[free, leaf]), from);
    assert!((moved.z - 10.0).abs() < 1e-6, "the part's top face lies in the base's top plane: {moved:?}");
}

/// A free subassembly with a hinge inside it: on Subassembly, a drag and an Alt-turn on the arm
/// leave the subassembly's placement exactly where it is.
#[test]
fn on_subassembly_a_hinge_in_a_free_subassembly_leaves_its_placement() {
    let (mut h, _, free) = two_parts();
    let asm = h.app.session.doc.occurrences.iter().find(|o| o.id == free).map_or(0, |o| o.component);
    let mut parts = Vec::new();
    for (name, corner, length) in [("Hub", [40, 0, 0], 4), ("Arm", [44, 0, 0], 20)] {
        run(&mut h, "component.activate", json!({"component": asm}));
        parts.push(run(&mut h, "component.create", json!({"name": name}))["occurrence"].as_u64().expect("occurrence"));
        run(&mut h, "solid.box", json!({"length": length, "width": 4, "height": 4, "corner": corner}));
    }
    run(&mut h, "component.activate", json!({"component": "root"}));
    let at = |o: u64| json!({"occurrence": o, "point": [44, 2, 0], "z": [0, 0, 1]});
    run(&mut h, "joint.create", json!({"type": "revolute", "a": at(parts[0]), "b": at(parts[1]), "flip": true, "name": "Hinge"}));
    run(&mut h, "assembly.drag_scope", json!({"scope": "subassembly"}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(60.0, 2.0, 4.0)), screen(&mut h, Vec3::new(60.0, 22.0, 4.0)));
    let stays = world(&h, &[free]);
    for modifiers in [egui::Modifiers::NONE, egui::Modifiers::ALT] {
        let steps = h.app.session.undo.len();
        press_and_move(&mut h, a, b, modifiers);
        release(&mut h, b);
        assert_eq!(world(&h, &[free]), stays, "{modifiers:?}: the subassembly stays");
        if h.app.session.undo.len() > steps {
            run(&mut h, "edit.undo", json!({}));
        }
    }
}

#[test]
fn either_member_of_a_floating_hinge_drags_the_whole_chain() {
    let (mut h, base, free) = two_parts();
    run(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": false}));
    let at = |o| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut h, "joint.create", json!({"type": "revolute", "a": at(base), "b": at(free), "flip": true}));
    // The base's centre is under the joint glyph; grab its face away from that glyph.
    for grab in [Vec3::new(25.0, 5.0, 10.0), Vec3::new(4.0, 4.0, 10.0)] {
        h.frames(2);
        h.step(&json!({"shot": "floating-chain-before"})).unwrap();
        let before = h.app.session.doc.to_json();
        let values = h.app.session.doc.assembly.joints[0].values.clone();
        let undo = h.app.session.undo.len();
        let (a, b) = (screen(&mut h, grab), screen(&mut h, grab + Vec3::new(0.0, 30.0, 0.0)));
        press_and_move(&mut h, a, b, Default::default());
        assert!(
            h.app.viewport.occurrence_drag.is_some(),
            "grab={grab:?}, base={:?}, free={:?}, group={:?}, joint={:?}, box={:?}",
            origin(&h, &[base]),
            origin(&h, &[free]),
            h.app.session.drag_group(&[free]),
            h.app.viewport.joint_drag,
            h.app.viewport.boxsel
        );
        assert!(h.app.viewport.joint_drag.is_none());
        release(&mut h, b);
        h.step(&json!({"shot": "floating-chain-after"})).unwrap();
        for o in [base, free] {
            assert!(origin(&h, &[o]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5);
        }
        assert_eq!(h.app.session.doc.assembly.joints[0].values, values);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        run(&mut h, "edit.undo", json!({}));
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

/// Where the drags on the two copies grab their top face: off the origin, whose axes a press on
/// the centre picks first.
const GRAB: Vec3 = Vec3::new(3.0, -3.0, 10.0);

/// One part placed twice on the same spot, as inserting it twice does, and a free 10 mm cube
/// beside them, seen from the top, with nothing selected. The copy whose face a press at
/// [`GRAB`] finds first is grounded and the copy behind it is free: (harness, front copy, copy
/// behind, cube).
fn two_copies() -> (Harness, u64, u64, u64) {
    let (mut h, block, cube) = two_parts();
    let copy = run(&mut h, "occurrence.copy", json!({"occurrence": block, "translate": [0, 0, 0]}))["occurrence"].as_u64().expect("occurrence");
    h.frames(2);
    let at = screen(&mut h, GRAB);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("a viewport"));
    let hits = crate::viewport::pick(&h.app, &proj, at);
    let Some(crate::viewport::Hit::Face { body, .. }) = hits.first() else { panic!("the first pick is not a face: {hits:?}") };
    let holds = |o: u64| h.app.session.occurrence_bodies(&[o], true).is_ok_and(|b| b.contains(body));
    let (front, behind) = if holds(copy) { (copy, block) } else { (block, copy) };
    assert!(holds(front) && !holds(behind), "the face in front is one copy's");
    run(&mut h, "occurrence.ground", json!({"occurrence": front, "grounded": true}));
    run(&mut h, "occurrence.ground", json!({"occurrence": behind, "grounded": false}));
    run(&mut h, "select.set", json!({"items": []}));
    h.frames(2);
    (h, front, behind, cube)
}

/// #15648: with the copy behind selected in the Browser (its row, or its body), a drag over the
/// two copies moves that copy, though the grounded copy's face is in front, in one undo step.
#[test]
fn a_drag_moves_the_selected_copy_where_a_grounded_copy_is_in_front() {
    let (mut h, front, behind, _) = two_copies();
    let body = h.app.session.occurrence_bodies(&[behind], true).expect("bodies").first().cloned().expect("a body");
    for selected in [Sel::Occurrence { path: vec![behind] }, Sel::Body { name: body }] {
        run(&mut h, "select.set", json!({"items": [selected.clone()]}));
        let undo = h.app.session.undo.len();
        let (a, b) = (screen(&mut h, GRAB), screen(&mut h, GRAB + Vec3::new(0.0, 30.0, 0.0)));
        press_and_move(&mut h, a, b, Default::default());
        assert!(h.app.viewport.occurrence_drag.is_some() && h.app.viewport.boxsel.is_none(), "{selected:?}: the drag moves the selected copy");
        release(&mut h, b);
        assert!(origin(&h, &[behind]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{selected:?}: {:?}", origin(&h, &[behind]));
        assert!(origin(&h, &[front]).dist(Vec3::ZERO) < 1e-9, "{selected:?}: the grounded copy stays");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{selected:?}: one undo step for the drag");
        run(&mut h, "edit.undo", json!({}));
        assert!(origin(&h, &[behind]).dist(Vec3::ZERO) < 1e-9, "{selected:?}: {:?}", origin(&h, &[behind]));
    }
}

/// With nothing selected, or with the grounded copy in front selected, a drag over the two copies
/// grabs the grounded copy: it moves nothing and draws no selection box.
#[test]
fn with_nothing_or_the_grounded_copy_selected_a_drag_on_the_copies_moves_nothing() {
    let (mut h, front, behind, _) = two_copies();
    for selection in [vec![], vec![Sel::Occurrence { path: vec![front] }]] {
        run(&mut h, "select.set", json!({"items": selection.clone()}));
        let undo = h.app.session.undo.len();
        let a = screen(&mut h, GRAB);
        let b = a + egui::vec2(60.0, 40.0);
        press_and_move(&mut h, a, b, Default::default());
        assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_none(), "{selection:?}: no drag and no box");
        assert!(status(&h).contains("grounded"), "{selection:?}: {:?}", status(&h));
        release(&mut h, b);
        assert!(origin(&h, &[front]).dist(Vec3::ZERO) < 1e-9 && origin(&h, &[behind]).dist(Vec3::ZERO) < 1e-9, "{selection:?}");
        assert_eq!(h.app.session.undo.len(), undo, "{selection:?}");
    }
}

/// With the copy behind selected, a drag that starts on another free part moves that part: the
/// selection decides only where the pointer is over a selected part.
#[test]
fn with_a_copy_selected_a_drag_on_another_free_part_moves_that_part() {
    let (mut h, _, behind, cube) = two_copies();
    run(&mut h, "select.set", json!({"items": [Sel::Occurrence { path: vec![behind] }]}));
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[cube]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[cube]));
    assert!(origin(&h, &[behind]).dist(Vec3::ZERO) < 1e-9, "the selected copy stays: {:?}", origin(&h, &[behind]));
}

/// With the free cube selected under a grounded lid, a drag over the lid moves the cube; with a
/// construction plane between the lid's top and the cube, the plane stops the drag reaching the
/// cube, as a plane in front of a part stops a drag on it, and the press takes the grounded lid.
#[test]
fn a_selected_part_is_not_grabbed_through_a_plane_in_front_of_it() {
    let (mut h, _, cube) = two_parts();
    let lid = run(&mut h, "component.create", json!({"name": "Lid"}))["occurrence"].as_u64().expect("occurrence");
    // From z = 12 to 30: the plane at z = 15 crosses it, so it is drawn over the lid.
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 18, "corner": [20, 0, 12]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    run(&mut h, "occurrence.ground", json!({"occurrence": lid, "grounded": true}));
    run(&mut h, "select.set", json!({"items": [Sel::Occurrence { path: vec![cube] }]}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_some(), "the selected cube under the lid is dragged");
    release(&mut h, b);
    assert!(origin(&h, &[cube]).dist(Vec3::new(0.0, 30.0, 0.0)) < 0.5, "{:?}", origin(&h, &[cube]));
    run(&mut h, "edit.undo", json!({}));
    run(&mut h, "construct.plane.offset", json!({"base": "XY", "offset": 15}));
    run(&mut h, "select.set", json!({"items": [Sel::Occurrence { path: vec![cube] }]}));
    h.frames(2);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("a viewport"));
    let hits = crate::viewport::pick_all(&h.app, &proj, a);
    let cube_bodies = h.app.session.occurrence_bodies(&[cube], true).expect("bodies");
    let plane = hits.iter().position(|hit| matches!(hit, crate::viewport::Hit::Plane { .. }));
    let face = hits.iter().position(|hit| matches!(hit, crate::viewport::Hit::Face { body, .. } if cube_bodies.contains(body)));
    assert!(plane.is_some_and(|p| face.is_some_and(|f| p < f)), "the plane lies in front of the cube: {hits:?}");
    press_and_move(&mut h, a, b, Default::default());
    // The press grabs the grounded lid in front of the plane instead: it stays, and says why.
    assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_none(), "the plane in front stops the drag");
    assert!(status(&h).contains("Lid") && status(&h).contains("grounded"), "{:?}", status(&h));
    release(&mut h, b);
    assert!(origin(&h, &[cube]).dist(Vec3::ZERO) < 1e-9, "{:?}", origin(&h, &[cube]));
}

/// A selected subassembly holds the parts inside it: with the Free assembly selected, a drag over
/// a grounded lid on its part Leaf moves the whole assembly, as a drag on Leaf in the open does.
#[test]
fn a_selected_assembly_is_dragged_by_its_part_behind_another_part() {
    let (mut h, _, free) = two_parts();
    let asm = h.app.session.doc.occurrences.iter().find(|o| o.id == free).map_or(0, |o| o.component);
    run(&mut h, "component.activate", json!({"component": asm}));
    let leaf = run(&mut h, "component.create", json!({"name": "Leaf"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    let lid = run(&mut h, "component.create", json!({"name": "Lid"}))["occurrence"].as_u64().expect("occurrence");
    run(&mut h, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [38, -2, 0]}));
    run(&mut h, "component.activate", json!({"component": "root"}));
    run(&mut h, "occurrence.ground", json!({"occurrence": lid, "grounded": true}));
    run(&mut h, "select.set", json!({"items": [Sel::Occurrence { path: vec![free] }]}));
    h.frames(2);
    let (a, b) = (screen(&mut h, Vec3::new(42.0, 2.0, 4.0)), screen(&mut h, Vec3::new(42.0, 22.0, 4.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_some() && h.app.viewport.boxsel.is_none(), "the drag moves the selected assembly");
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "the assembly moves: {:?}", origin(&h, &[free]));
    assert!(origin(&h, &[free, leaf]).dist(Vec3::new(0.0, 20.0, 0.0)) < 0.5, "with its part: {:?}", origin(&h, &[free, leaf]));
    assert!(origin(&h, &[lid]).dist(Vec3::ZERO) < 1e-9, "the grounded lid stays");
}

fn key(h: &mut Harness, key: egui::Key, pressed: bool) {
    h.app.synthetic.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
    play(h);
}

#[test]
fn r_still_starts_rectangle_with_a_free_part_in_the_design() {
    let (mut h, _, _) = two_parts();
    key(&mut h, egui::Key::R, true);
    key(&mut h, egui::Key::R, false);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Sketch)), "R starts Rectangle through Create Sketch");
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.then_start), Some("sketch.rectangle.two_point"));
}

/// A drag that began on the canvas keeps following the pointer over a floating panel (the Bill
/// of Materials) and the release there puts the part under the pointer (#25872).
#[test]
fn a_drag_keeps_following_the_pointer_over_a_floating_panel() {
    let (mut h, _, free) = two_parts();
    h.call("ui.start", json!({"command": "assembly.bom"}));
    h.frames(3);
    let grab = Vec3::new(25.0, 5.0, 10.0);
    let a = screen(&mut h, grab);
    let px_per_mm = screen(&mut h, grab + Vec3::new(1.0, 0.0, 0.0)).x - a.x;
    let panel = crate::shell::covered_rects(&h.app)
        .into_iter()
        .filter(|r| r.contains(egui::pos2(r.center().x, a.y)) && r.min.x > a.x)
        .min_by(|p, q| p.min.x.total_cmp(&q.min.x))
        .expect("the Bill of Materials floats beside the part on its row");
    let b = egui::pos2(panel.min.x + 40.0, a.y);
    assert!(crate::shell::covered(&h.app, b), "the drag ends over the panel");
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.occurrence_drag.is_some());
    release(&mut h, b);
    let want = Vec3::new((b.x - a.x) as f64 / px_per_mm as f64, 0.0, 0.0);
    assert!(origin(&h, &[free]).dist(want) < 0.5, "moved {:?}, want {want:?}", origin(&h, &[free]));
}

/// A selection box drawn from the canvas into a floating panel (the Bill of Materials) reaches
/// the pointer there, and the release over the panel selects what the box holds (#25872).
#[test]
fn a_selection_box_reaches_into_a_floating_panel_and_applies_there() {
    let (mut h, _, _) = two_parts();
    h.call("ui.start", json!({"command": "assembly.bom"}));
    h.frames(3);
    run(&mut h, "select.clear", json!({}));
    // From below left of both parts up into the panel: the box holds them both.
    let a = screen(&mut h, Vec3::new(-40.0, -20.0, 0.0));
    let panel = crate::shell::covered_rects(&h.app)
        .into_iter()
        .filter(|r| r.min.x > a.x && r.min.y < a.y)
        .min_by(|p, q| p.min.x.total_cmp(&q.min.x))
        .expect("the Bill of Materials floats up and right of the parts");
    let b = egui::pos2(panel.min.x + 40.0, panel.min.y + 10.0);
    assert!(crate::shell::covered(&h.app, b), "the drag ends over the panel");
    press_and_move(&mut h, a, b, Default::default());
    let rect = h.app.viewport.boxsel.as_ref().map(|bx| bx.rect).expect("a selection box");
    assert!(rect.right_top().distance(b) < 1.0, "the box reaches the pointer: {rect:?}, pointer {b:?}");
    release(&mut h, b);
    assert!(h.app.viewport.boxsel.is_none());
    assert!(!h.app.session.selection.is_empty(), "the release over the panel applies the box");
}

/// A selection box let go over the axis view (not a panel) is dropped and selects nothing.
#[test]
fn a_selection_box_released_over_the_axis_view_selects_nothing() {
    let (mut h, _, _) = two_parts();
    run(&mut h, "select.clear", json!({}));
    let a = screen(&mut h, Vec3::new(-40.0, -20.0, 0.0));
    let b = h.app.viewport.layout.as_ref().map(|l| l.axis_view.center()).expect("the axis view");
    assert!(!crate::shell::over_panel(&h.app, b), "the axis view is not a panel");
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.boxsel.is_some(), "the box reached the axis view");
    release(&mut h, b);
    assert!(h.app.viewport.boxsel.is_none());
    assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
}

/// Drag the free cube of [`two_parts`] in Assemble mode by its top face's centre to a point
/// `off` (in x and y) from the base's top face centre, and let go. Its origin after the drop.
fn drag_near_base_centre(h: &mut Harness, free: u64, off: f64) -> Vec3 {
    let (a, b) = (screen(h, Vec3::new(25.0, 5.0, 10.0)), screen(h, Vec3::new(off, off, 10.0)));
    press_and_move(h, a, b, Default::default());
    release(h, b);
    origin(h, &[free])
}

/// In Assemble mode a dragged part snaps (#28099): dropped a fraction of a millimetre from the
/// base's top face centre, the free cube's top face centre lands on it exactly, so its corners and
/// edge middles meet the base's too, in the drag's one undo step. A point behind (the base's
/// bottom face centre, on the same spot of the screen from the top) does not pull it down.
#[test]
fn in_assemble_mode_a_dragged_part_snaps_centre_to_centre() {
    let (mut h, _, free) = two_parts();
    run(&mut h, "assemble.begin", json!({}));
    h.frames(2);
    let undo = h.app.session.undo.len();
    let landed = drag_near_base_centre(&mut h, free, 0.3);
    assert!(landed.dist(Vec3::new(-25.0, -5.0, 0.0)) < 1e-6, "snapped onto the base's centre: {landed:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the snapped drag");
    assert!(h.app.viewport.occurrence_drag.is_none());
    run(&mut h, "edit.undo", json!({}));
    assert!(origin(&h, &[free]).dist(Vec3::ZERO) < 1e-9);
}

/// A part dragged where no other part is shown, as a whole assembly is, has nothing to snap to: no
/// face is read when the drag begins, and it moves as before (#35177).
#[test]
fn a_part_dragged_alone_reads_no_faces_for_snaps() {
    let (mut h, base, free) = two_parts();
    let body = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).next_back().expect("the free cube");
    let read = |h: &Harness| crate::assemble_snap::gather(&h.app, &[free], &[], &body, 0, Vec3::new(25.0, 5.0, 10.0));
    let both = read(&h);
    assert!(!both.own.is_empty() && !both.targets.is_empty(), "beside the base both parts' faces are read");
    run(&mut h, "browser.visibility", json!({"paths": [[base]], "visible": false}));
    h.frames(2);
    let alone = read(&h);
    assert!(alone.own.is_empty() && alone.own_faces.is_empty() && alone.targets.is_empty(), "{alone:?}");
    let grab = Vec3::new(25.0, 5.0, 10.0);
    let (a, b) = (screen(&mut h, grab), screen(&mut h, grab + Vec3::new(12.0, 7.0, 0.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    assert!(origin(&h, &[free]).dist(Vec3::new(12.0, 7.0, 0.0)) < 0.5, "moved {:?}", origin(&h, &[free]));
}

/// The faces read for snaps, body by body: six of each cube and none of the mesh body between them,
/// which has no exact faces and takes nothing from the budget. A budget of eight ends two faces into
/// the second cube.
#[test]
fn a_mesh_body_offers_no_faces_for_snaps_and_uses_none_of_the_budget() {
    use solidcraft_engine::doc::ModelBody;
    use solidcraft_engine::kernel::{MeshTolerance, box_solid, mesh_body};
    let cube = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let shown = cube.mesh(&MeshTolerance::chord(0.01)).unwrap();
    let mesh = mesh_body(&shown.positions, &shown.triangles).unwrap();
    assert!(mesh.is_mesh());
    let bodies = [ModelBody::new("Base".into(), cube.clone(), 1), ModelBody::new("Mesh".into(), mesh, 2), ModelBody::new("Free".into(), cube, 3)];
    for (budget, free) in [(20, 6), (8, 2)] {
        let (mut left, mut read) = ([budget], Vec::new());
        crate::assemble_snap::for_each_face(&bodies, &mut left, |_| Some(0), |b, _, f| read.push((b.name.clone(), f)));
        let want: Vec<(String, usize)> = (0..6).map(|f| ("Base".to_string(), f)).chain((0..free).map(|f| ("Free".to_string(), f))).collect();
        assert_eq!(read, want, "a budget of {budget}");
        assert_eq!(left, [budget - 6 - free]);
    }
}

/// A body another kernel holds (the probe kernel's box, which never gives a record) offers its six
/// faces for snaps like any other, and is not asked for its record.
#[test]
fn a_body_another_kernel_holds_offers_its_faces_for_snaps() {
    let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeBox::new([0.0; 3], [10.0; 3]).unwrap());
    let body = solidcraft_engine::doc::ModelBody::new("Held".into(), solidcraft_engine::kernel::Body::held(probe.clone()), 1);
    let (mut left, mut read) = ([20], Vec::new());
    crate::assemble_snap::for_each_face(&[body], &mut left, |_| Some(0), |b, _, f| read.push((b.name.clone(), f)));
    let want: Vec<(String, usize)> = (0..6).map(|f| ("Held".to_string(), f)).collect();
    assert_eq!((read, left), (want, [14]));
    assert_eq!(probe.exports(), 0, "its record was asked for");
}

/// The snap bar shows in Assemble mode's options panel; with every kind turned off there, the same
/// drop lands where the pointer let go. The bar leaves with the mode.
#[test]
fn the_snap_bar_turns_snapping_off() {
    let (mut h, _, free) = two_parts();
    run(&mut h, "assemble.begin", json!({}));
    h.frames(3);
    let kinds = ["centres", "middles", "corners", "axes", "faces"];
    for kind in kinds {
        let at = crate::scenario::handle_at(&format!("sketch_palette:toggle:assemble_snap_{kind}")).expect("the snap bar shows in Assemble mode");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
    }
    assert!(!h.app.viewport.assemble_snap.any(), "each row turns its snap off");
    let landed = drag_near_base_centre(&mut h, free, 0.3);
    assert!(landed.dist(Vec3::new(-24.7, -4.7, 0.0)) < 0.5 && landed.dist(Vec3::new(-25.0, -5.0, 0.0)) > 1e-3, "{landed:?}");
    run(&mut h, "assemble.finish", json!({}));
    h.frames(3);
    assert!(crate::scenario::handle_at("sketch_palette:toggle:assemble_snap_centres").is_none(), "the bar leaves with the mode");
}

/// A grounded base (-5..5, -5..5, 0..10) and a free 10 mm cube over a corner of it, its bottom
/// 2 mm above the base's top (0..10, 0..10, 12..22), seen from the front, in Assemble mode with
/// only the face snap on: (harness, free occurrence).
fn cube_over_base() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut occurrences = Vec::new();
    for (name, corner) in [("Base", [-5, -5, 0]), ("Free", [0, 0, 12])] {
        run(&mut h, "component.activate", json!({"component": "root"}));
        occurrences.push(run(&mut h, "component.create", json!({"name": name}))["occurrence"].as_u64().expect("occurrence"));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    }
    run(&mut h, "component.activate", json!({"component": "root"}));
    run(&mut h, "assemble.begin", json!({}));
    h.app.viewport.assemble_snap = crate::assemble_snap::Kinds { centres: false, middles: false, corners: false, axes: false, faces: true };
    h.call("ui.view", json!({"view": "front"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    (h, occurrences[1])
}

/// While a part is dragged it is drawn see-through, so the faces behind it show, and the rest stay
/// solid. Brought down to half a millimetre over the base's top face, which it faces and overlaps,
/// its bottom face lands flush on it, exactly, and both faces are lit; the sideways part of the drag
/// is kept. With Faces off in the snap bar the same drop stops where the pointer let go.
#[test]
fn a_dragged_part_is_see_through_and_lands_flush_on_a_face_it_faces() {
    for faces in [true, false] {
        let (mut h, free) = cube_over_base();
        h.app.viewport.assemble_snap.faces = faces;
        let (a, b) = (screen(&mut h, Vec3::new(7.0, 0.0, 17.0)), screen(&mut h, Vec3::new(8.0, 0.0, 15.5)));
        press_and_move(&mut h, a, b, Default::default());
        let st = h.app.session.model.state();
        let ghosted: Vec<bool> = st.bodies.iter().map(|body| crate::viewport::assemble_ghosted(&h.app, body)).collect();
        assert_eq!(ghosted.iter().filter(|g| **g).count(), 1, "only the dragged part is see-through: {ghosted:?}");
        let flush = h.app.viewport.occurrence_drag.as_ref().and_then(|d| d.flush.clone());
        assert_eq!(flush.is_some(), faces, "both faces are lit while flush: {flush:?}");
        release(&mut h, b);
        let st = h.app.session.model.state();
        assert!(st.bodies.iter().all(|body| !crate::viewport::assemble_ghosted(&h.app, body)), "solid again once let go");
        let moved = origin(&h, &[free]);
        assert!((moved.x - 1.0).abs() < 0.3, "the sideways move is kept: {moved:?}");
        if faces {
            assert!((moved.z + 2.0).abs() < 1e-9, "flush on the base's top: {moved:?}");
        } else {
            assert!((moved.z + 1.5).abs() < 0.3 && (moved.z + 2.0).abs() > 1e-3, "where it was let go: {moved:?}");
        }
    }
}

/// Align on the Assemble Mode tab opens the Align dialog for components, starting at From: a face
/// of the part to move, then a face of another part, and the part is the one holding the first
/// face. It turns and moves so the first face lies flush on the second, facing it (the free cube's
/// top face down on the base's top, so it stands on the base), in one undo step; Flip puts them
/// back to back, in one plane (the cube slides beside the base without turning). A second face on
/// the part that moves is refused.
#[test]
fn align_on_the_mode_tab_puts_a_face_flush_on_another_parts_face() {
    // Off the faces' centres and edges, so the clicks take the faces, not a snap point.
    let (from, to) = (Vec3::new(23.0, 4.0, 10.0), Vec3::new(1.0, -2.0, 10.0));
    for flip in [false, true] {
        let (mut h, _, free) = two_parts();
        // Align sends a part across the To face's plane only along its normal, and Flip puts it
        // back to back, which is where the cube already stands: lift it, so Align has a move to
        // record (a move that changes nothing is no undo step).
        if flip {
            run(&mut h, "occurrence.move", json!({"occurrence": free, "translate": [0, 0, 5]}));
            h.frames(2);
        }
        let undo = h.app.session.undo.len();
        crate::test_support::click(&mut h, "button:occurrence.align");
        let d = h.app.dialog.as_mut().expect("Align opens");
        assert!(matches!(d.kind, crate::dialogs::Kind::Align { components: true, .. }), "the components Align");
        assert_eq!(d.active, 1, "it starts at From");
        if let crate::dialogs::Kind::Align { flip: on, .. } = &mut d.kind {
            *on = flip;
        }
        for p in [from, to] {
            let at = screen(&mut h, p);
            h.call("ui.click", json!({"x": at.x, "y": at.y}));
            h.frames(2);
        }
        h.step(&json!({"click": {"handle": "dialog:ok"}})).expect("OK");
        h.frames(2);
        assert!(h.app.dialog.is_none(), "OK closes it: {:?}", h.app.status);
        let w = h.app.session.occurrence_placement(&[free]).expect("placement").world;
        let corner = solidcraft_engine::doc::apply_point(&w, Vec3::new(20.0, 0.0, 0.0));
        // Where on the faces the clicks land is the view's (a snap point near the pointer may take
        // them); the faces' planes meet exactly.
        let moved = solidcraft_engine::doc::apply_point(&w, from);
        assert!((moved.z - 10.0).abs() < 1e-6, "the top face lies in the base's top plane: {moved:?}");
        let want = if flip { 0.0 } else { 20.0 };
        assert!((corner.z - want).abs() < 1e-6, "flip {flip}: a bottom corner at z {want}: {corner:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        assert!(h.app.session.assembling(), "still in Assemble mode");
    }
    let (mut h, _, free) = two_parts();
    crate::test_support::click(&mut h, "button:occurrence.align");
    for p in [from, Vec3::new(27.0, 6.0, 10.0)] {
        let at = screen(&mut h, p);
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).ok();
    h.frames(2);
    assert!(
        h.app.session.occurrence_placement(&[free]).expect("placement").world == solidcraft_engine::doc::IDENTITY,
        "both faces on the part that moves: refused"
    );
}

/// Draw as on a GPU, with the display refinement held: refinement follows the wall clock and can
/// change the key with nothing built, so it is held, as joint_drag's test holds it, and a test
/// sees only what the drag builds.
fn on_a_gpu(h: &mut Harness) {
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: false,
        oit: false,
        edges: false,
    });
    h.app.viewport.suspend_refinement = true;
    h.frames(3);
}

/// On a GPU, a part dragged in Assemble mode is drawn as the drag layer (#35177): the drag places
/// the component in the design at every step, yet the layer's scene is built once, when the drag
/// begins, and every later step only moves the part on the GPU. Before, such a drag was not drawn
/// as a layer and the whole model scene was built at every step, which held a 426-part assembly
/// to about 7 frames a second. Once the part is let go, the layer ends.
#[test]
fn a_part_dragged_in_assemble_mode_on_a_gpu_builds_no_model_scene_per_step() {
    let (mut h, _, free) = two_parts();
    on_a_gpu(&mut h);
    let (a, b, c) =
        (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 20.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(crate::occurrence_drag::owns_design(&h.app), "the drag has moved the part and its undo step is on top");
    let layer = h.app.viewport.drag_layer_for_test();
    assert!(layer.is_some(), "the drag is drawn as the layer");
    let moved = origin(&h, &[free]);
    for k in 1..=6 {
        h.app.synthetic.push(egui::Event::PointerMoved(b + (c - b) * (k as f32 / 6.0)));
        play(&mut h);
        assert_eq!(h.app.viewport.drag_layer_for_test(), layer, "step {k} of the drag built the layer's scene again");
    }
    assert!(origin(&h, &[free]).dist(moved) > 5.0, "the part kept moving: {:?} -> {:?}", moved, origin(&h, &[free]));
    release(&mut h, c);
    assert!(!crate::occurrence_drag::owns_design(&h.app), "the drag is over");
    assert_eq!(h.app.viewport.drag_layer_for_test(), None, "the layer ends with the drag");
}

/// A step of a drag in Assemble mode works out no body's box from its mesh (#35177): the boxes of
/// the dragged part move with it, for the picking and the camera as for the choice of the parts
/// too thin on the screen for their edges. Before, every step walked every body of the design
/// for both. The boxes moved with the drag lie where boxes worked out anew do.
#[test]
fn a_step_of_a_drag_in_assemble_mode_works_out_no_body_box() {
    let (mut h, _, free) = two_parts();
    on_a_gpu(&mut h);
    let (a, b, c) =
        (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 20.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    assert!(h.app.viewport.drag_layer_for_test().is_some(), "the drag is drawn as the layer");
    let (moved, walks) = (origin(&h, &[free]), crate::viewport::body_box_walks());
    for k in 1..=6 {
        h.app.synthetic.push(egui::Event::PointerMoved(b + (c - b) * (k as f32 / 6.0)));
        play(&mut h);
    }
    assert!(origin(&h, &[free]).dist(moved) > 5.0, "the part kept moving");
    assert_eq!(crate::viewport::body_box_walks() - walks, 0, "bodies' boxes worked out from meshes in 6 steps");
    let (kept, anew) = (crate::viewport::thin_box_corners(&h.app, false), crate::viewport::thin_box_corners(&h.app, true));
    assert_eq!(kept.len(), 2);
    for ((name, kept), (again, anew)) in kept.iter().zip(&anew) {
        assert!(name == again && kept.iter().zip(anew).all(|(p, q)| p.dist(*q) < 1e-9), "{name}: {kept:?} against {anew:?}");
    }
    release(&mut h, c);
}

/// A part let go is drawn from the triangles it was drawn from before (#35177), on a GPU that makes
/// a body's faces from its plan too: a part placed once is an instance of its shared mesh, as one
/// placed many times is. Before, it was planned and sent to the GPU again at every new place, as
/// were its edges, which held the window when a large assembly was picked up and let go.
#[test]
fn a_part_placed_once_keeps_its_triangles_where_it_is_let_go() {
    let (mut h, _, free) = two_parts();
    on_a_gpu(&mut h);
    h.app.viewport.gpu = h.app.viewport.gpu.map(|gpu| crate::gpu::GpuTarget { tess: true, ..gpu });
    run(&mut h, "occurrence.move", json!({"occurrence": free, "translate": [2, 0, 0]}));
    h.frames(3);
    let (plans, before) = crate::viewport::drawn_from(&h.app);
    assert_eq!((plans, before.len()), (1, 1), "the base where it was made from its plan, the placed part from its shared mesh");
    let at = origin(&h, &[free]);
    let (a, b) = (screen(&mut h, Vec3::new(27.0, 5.0, 10.0)), screen(&mut h, Vec3::new(27.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    release(&mut h, b);
    h.frames(3);
    assert!(origin(&h, &[free]).dist(at) > 5.0, "the part was moved");
    let (plans, after) = crate::viewport::drawn_from(&h.app);
    assert_eq!((plans, after.len()), (1, 1));
    assert!(std::sync::Arc::ptr_eq(&after[0], &before[0]), "other triangles at its new place");
}

/// A part with a painted face is drawn as one piece per look, and see-through, in one colour,
/// while it is dragged (#35177). Both are drawn from the pieces made before: the whole mesh was
/// packed again at each press, and the pieces at each release, which held the window for most of
/// a second in an assembly of hundreds of parts.
#[test]
fn a_part_with_a_painted_face_packs_no_triangles_when_it_is_picked_up_and_let_go() {
    let (mut h, _, free) = two_parts();
    on_a_gpu(&mut h);
    h.app.viewport.gpu = h.app.viewport.gpu.map(|gpu| crate::gpu::GpuTarget { oit: true, edges: true, ..gpu });
    run(&mut h, "occurrence.move", json!({"occurrence": free, "translate": [2, 0, 0]}));
    let world = h.app.session.world_state().expect("world");
    let body = world.bodies.get(1).expect("the free part's body");
    let (name, corners) = (body.name.clone(), body.mesh().triangles.len() * 3);
    run(&mut h, "appearance.assign", json!({"body": name, "faces": [[27, 5, 10]], "appearance": "ABS - Red"}));
    h.frames(3);
    let drawn = |h: &Harness| crate::viewport::drawn_from(&h.app).1;
    let made_before = |tris: &[std::sync::Arc<crate::gpu::SharedTris>], before: &[std::sync::Arc<crate::gpu::SharedTris>]| {
        tris.iter().all(|t| before.iter().any(|b| std::sync::Arc::ptr_eq(t, b)))
    };
    let before = drawn(&h);
    assert!(before.len() >= 2, "the painted face and the others are pieces of their own: {}", before.len());
    let at = origin(&h, &[free]);
    let (a, b) = (screen(&mut h, Vec3::new(27.0, 5.0, 10.0)), screen(&mut h, Vec3::new(27.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    let (held, with_edges) = crate::viewport::dragged_from(&h.app).expect("the dragged part has a layer of its own");
    assert!(!held.is_empty() && made_before(&held, &before), "triangles packed when the part was picked up");
    assert_eq!(held.iter().map(|t| t.indices.len()).sum::<usize>(), corners, "every piece of it is held, each once");
    assert!(held.iter().enumerate().all(|(i, t)| held.iter().skip(i + 1).all(|u| !std::sync::Arc::ptr_eq(t, u))), "a piece is held twice");
    assert_eq!(with_edges, 1, "its edges are the mesh's shared ones, once");
    release(&mut h, b);
    h.frames(3);
    assert!(origin(&h, &[free]).dist(at) > 5.0, "the part was moved");
    let after = drawn(&h);
    assert_eq!(after.len(), before.len());
    assert!(made_before(&after, &before), "triangles packed when the part was let go");
}

/// Surface Types switched on while a part is dragged ends the layer built with the old colours
/// (#35185 review): Assemble mode lets the command run mid-drag, and the whole scene's key holds
/// the colouring, while the layer's key did not, so the layer went on drawing the part and the
/// model with the colours they had before the switch until the part was let go. Now the next
/// step of the drag draws from a scene with the new colours.
#[test]
fn surface_types_switched_on_mid_drag_ends_the_layer_drawn_in_the_old_colours() {
    let (mut h, _, _) = two_parts();
    on_a_gpu(&mut h);
    let (a, b, c) =
        (screen(&mut h, Vec3::new(25.0, 5.0, 10.0)), screen(&mut h, Vec3::new(25.0, 20.0, 10.0)), screen(&mut h, Vec3::new(25.0, 35.0, 10.0)));
    press_and_move(&mut h, a, b, Default::default());
    let layer = h.app.viewport.drag_layer_for_test();
    assert!(layer.is_some(), "the drag is drawn as the layer");
    h.app.run("inspect.surface_types", json!({"enabled": true})).expect("Surface Types runs in Assemble mode");
    assert!(h.app.session.surface_types && crate::occurrence_drag::owns_design(&h.app), "Surface Types is on and the drag goes on");
    h.app.synthetic.push(egui::Event::PointerMoved(c));
    play(&mut h);
    assert!(crate::occurrence_drag::owns_design(&h.app), "the drag still goes on");
    assert_ne!(h.app.viewport.drag_layer_for_test(), layer, "the layer built before Surface Types was switched on is not drawn on");
    release(&mut h, c);
}
