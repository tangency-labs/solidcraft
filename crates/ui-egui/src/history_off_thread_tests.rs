//! Commands that recompute the history off the window thread (`deferred`): the marker moved,
//! undo, each computed beside the window and run once in; a marker moved again while one move
//! computes replaces the move still waiting. And an agent's control requests (`control_job`,
//! #1989): its design changes computed beside the window, in order, while the window answers.

use std::time::Duration;

use serde_json::json;
use solidcraft_engine::Sel;

use crate::scenario::Harness;

/// A 60 × 20 × 10 block, a 10 × 10 × 5 boss on it, and a 4 mm hole through the boss, the
/// marker at the end. Every command computes off the window thread (no wait at all).
fn block_boss_hole() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, p) in [
        ("solid.box", json!({"length": 60, "width": 20, "height": 10})),
        ("solid.box", json!({"corner": [5, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join"})),
        ("solid.cylinder", json!({"base": [10, 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut"})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    h
}

/// Frames until nothing computes or waits (a few seconds at most).
fn until_settled(h: &mut Harness) {
    for _ in 0..500 {
        // Finishing a sketch for the next edit computes off the window thread too: the edit waits
        // for that sketch refresh (`start_after_roll`), as the control channel's `pending` does.
        if h.app.deferred.is_none()
            && h.app.deferred_queue.is_empty()
            && h.app.delete_check.is_none()
            && h.app.pending_feature_edit.is_none()
            && h.app.start_after_roll.is_none()
            && !h.app.sketch_refreshes.contains_key(&h.app.session.uid)
        {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.frames(1);
}

fn marker(h: &Harness) -> Option<usize> {
    h.app.session.doc.marker
}

#[test]
fn the_marker_moved_computes_off_the_window_thread_then_moves() {
    let mut h = block_boss_hole();
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    assert!(h.app.computing_since().is_some(), "computing");
    assert_eq!(marker(&h), None, "the design is as it was while it computes");
    until_settled(&mut h);
    assert_eq!(marker(&h), Some(1));
    h.step(&json!({"expect": {"volume": 12000}})).unwrap();
    // And back to the end, the boss and the hole recomputed (or found in the cache).
    h.app.run_heavy("timeline.roll_to", json!({})).unwrap();
    until_settled(&mut h);
    assert_eq!(marker(&h), None);
    let hole = std::f64::consts::PI * 4.0 * 15.0;
    let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - (12500.0 - hole)).abs() < 1.0, "{v}");
}

/// A free part at 0 whose welds' beads are held as still being built while the guard lives; what is computed off the
/// thread once they are ready is waited for, however long it takes.
fn part_with_beads_held() -> (Harness, u64, impl Drop) {
    let (mut h, _, part) = crate::test_support::component_box();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    (h, part, crate::weld_wait::hold())
}

fn moved(h: &mut Harness, part: u64, by: i32) -> Result<serde_json::Value, String> {
    h.app.run("occurrence.move", json!({"occurrence": part, "translate": [by, 0, 0], "capture": true}))
}

fn x(h: &Harness, part: u64) -> f64 {
    h.app.session.occurrence_placement(&[part]).unwrap().world[3][0]
}

/// W588: three moves while a bead is being built, 5, 7 and 30: none is done, the window goes on. An edit that
/// would come out of turn is refused, a question is answered, and Undo takes back the last move asked for (30).
/// The bead ready, 5 and 7 are done by themselves, each once: 12, in two undo steps.
#[test]
fn moves_wait_for_the_weld_beads_in_order_w588() {
    let (mut h, part, held) = part_with_beads_held();
    let steps = h.app.session.undo.len();
    for by in [5, 7, 30] {
        assert_eq!(moved(&mut h, part, by), Ok(serde_json::Value::Null));
    }
    h.frames(3);
    assert!(x(&h, part).abs() < 1e-9 && h.app.computing_since().is_some() && h.app.can_cancel_computing());

    assert!(h.app.run("parameters.add", json!({"name": "gap", "expression": "1 mm"})).is_err());
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "said in the status line");
    h.app.run("doc.info", json!({})).unwrap();
    assert!(crate::weld_wait::first(&h.app).is_some_and(|(_, weld)| weld == tr!("ui.weld.a_weld")) && crate::weld_wait::reason(&h.app).is_some());
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!((h.app.deferred_queue.len(), h.app.session.undo.len()), (2, steps));

    drop(held);
    h.frames(4);
    assert!((x(&h, part) - 12.0).abs() < 1e-9 && !crate::weld_wait::waiting(&h.app), "{}", x(&h, part));
    assert_eq!(h.app.session.undo.len(), steps + 2);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((x(&h, part) - 5.0).abs() < 1e-9, "nothing waits: Undo is the design's again");
}

/// W588: a saved design with a move still waiting, closed with Save: it is written and closed once the move is done, 5
/// in the file. Cancelled meanwhile, or the move refused (its part is gone), it stays open and nothing is written.
#[test]
fn closing_with_save_waits_for_the_move_w588() {
    use crate::documents::{Answer, answer_prompt, close};
    for case in ["cancelled", "cancelled in its row", "refused", "done"] {
        let (mut h, part, held) = part_with_beads_held();
        let file = h.dir.join("waits.solidcraft");
        h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
        let written = std::fs::read(&file).unwrap();
        let design = h.app.session.document_id.clone();
        moved(&mut h, if case == "refused" { part + 1000 } else { part }, 5).unwrap();
        assert!(!h.app.session.is_dirty(), "the design itself has no change yet");
        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing, Some(0), "asked, as for unsaved changes");
        answer_prompt(&mut h.app, Answer::Save);
        h.frames(2);
        assert!(h.app.docs.closing == Some(0) && h.app.session.document_id == design && h.app.saving.is_none(), "waits for the move");
        if case != "done" {
            if case == "cancelled" {
                h.app.cancel_computing();
            } else if case == "cancelled in its row" {
                let row = format!("history:{}", h.app.deferred_queue[0].2);
                crate::operations::cancel(&mut h.app, &row).unwrap();
            }
            drop(held);
            h.frames(3);
            assert!(h.app.docs.closing.is_none() && h.app.session.document_id == design && x(&h, part).abs() < 1e-9);
            assert!(std::fs::read(&file).unwrap() == written && !crate::weld_wait::waiting(&h.app), "{case}");
            continue;
        }
        drop(held);
        while crate::weld_wait::waiting(&h.app) || crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
            h.frames(1);
        }
        assert!(h.app.docs.closing.is_none() && h.app.session.document_id != design, "saved and closed");
        let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
        let at = saved.occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
        assert!((at - 5.0).abs() < 1e-9, "{at}");
    }
}

/// A value changed (4 mm to 9) while a move of 5 waits for a bead goes behind it, and Save behind both: nothing is
/// written until they are in, nor landed out of turn by the save. Then the file has the move and the value.
#[test]
fn a_save_waits_for_a_value_changed_behind_a_waiting_move() {
    let (mut h, part, held) = part_with_beads_held();
    drop(held);
    h.app.run("parameters.add", json!({"name": "W", "expression": "4 mm"})).unwrap();
    let file = h.dir.join("both.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    let written = std::fs::read(&file).unwrap();
    let steps = h.app.session.undo.len();
    let held = crate::weld_wait::hold();
    moved(&mut h, part, 5).unwrap();
    h.app.run_heavy("parameters.change", json!({"name": "W", "expression": "9 mm"})).unwrap();
    crate::toolbar::save(&mut h.app);
    crate::joint_drag::land(&mut h.app);
    h.frames(3);
    let queued: Vec<&str> = h.app.deferred_queue.iter().map(|(id, ..)| id.as_str()).collect();
    assert_eq!(queued, ["occurrence.move", "parameters.change", crate::weld_wait::SAVE]);
    assert!(h.app.session.undo.len() == steps && std::fs::read(&file).unwrap() == written, "nothing is in, nothing written");

    drop(held);
    while crate::weld_wait::waiting(&h.app) || crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
        h.frames(1);
    }
    assert_eq!(h.app.session.undo.len(), steps + 2);
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    let at = saved.occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
    let width = saved.params.iter().find(|p| p.name == "W").map(|p| p.expr.clone());
    assert!((at - 5.0).abs() < 1e-9 && width.as_deref() == Some("9 mm"), "{at}, {width:?}");
}

/// W588: a saved design with a move waiting is not torn off into a window of its own, which would read the file without
/// the move, and a program that asks for no question gets none: its close and its quit are refused.
#[test]
fn a_waiting_move_is_unsaved_work_w588() {
    let (mut h, part, held) = part_with_beads_held();
    let file = h.dir.join("torn.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    crate::documents::check_close_without_prompt(&h.app, None, false).unwrap();
    crate::documents::check_quit_without_prompt(&h.app, false).unwrap();
    moved(&mut h, part, 5).unwrap();
    assert!(crate::documents::check_close_without_prompt(&h.app, None, false).is_err());
    assert!(crate::documents::check_quit_without_prompt(&h.app, false).is_err());
    let (design, ctx) = (h.app.session.document_id.clone(), h.ctx.clone());
    assert!(crate::design_view_ui::handle(&mut h.app, &ctx, crate::app_bar::TabAction::TearOff(0)));
    assert!(h.app.session.document_id == design && h.app.deferred_queue.len() == 1, "still here, the move too");
    drop(held);
}

/// W588: a move (5) waits, then OK of New Component is pressed, then the design is closed with Save. The save goes last:
/// the file has the move and the second component.
#[test]
fn a_save_goes_after_an_ok_that_waited_w588() {
    use crate::documents::{Answer, answer_prompt, close};
    let (mut h, part, held) = part_with_beads_held();
    let file = h.dir.join("last.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    let design = h.app.session.document_id.clone();
    h.app.start("component.create");
    h.frames(2);
    moved(&mut h, part, 5).unwrap();
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK").center();
    h.step(&json!({"click": [ok.x, ok.y]})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.op_auto.ok_waiting.is_some()), "OK waits for the move");
    close(&mut h.app, 0, false);
    answer_prompt(&mut h.app, Answer::Save);
    drop(held);
    while h.app.docs.closing.is_some() || h.app.saving.is_some() {
        h.frames(1);
    }
    assert!(h.app.session.document_id != design, "saved and closed");
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    let at = saved.occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
    assert!((at - 5.0).abs() < 1e-9 && saved.components.len() == 2, "{at}, {} components", saved.components.len());
}

/// W588: Save As of a design never saved while a move (5) waits, and another move (7) asked for after it: the file is
/// asked for once, when both are done, and holds both: 12.
#[test]
fn save_as_goes_after_every_waiting_move_w588() {
    let (mut h, part, held) = part_with_beads_held();
    let file = h.dir.join("both.solidcraft");
    let (to, asked) = (file.to_string_lossy().into_owned(), std::rc::Rc::new(std::cell::Cell::new(0)));
    let count = asked.clone();
    h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| {
        count.set(count.get() + 1);
        Box::pin(std::future::ready(Some(to.clone())))
    }));
    moved(&mut h, part, 5).unwrap();
    crate::toolbar::save(&mut h.app);
    moved(&mut h, part, 7).unwrap();
    h.frames(2);
    assert_eq!((h.app.deferred_queue.len(), asked.get()), (3, 0));
    drop(held);
    while h.app.session.path.is_none() || h.app.saving.is_some() {
        h.frames(1);
    }
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    let at = saved.occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
    assert!((at - 12.0).abs() < 1e-9 && asked.get() == 1, "{at}, asked {} times", asked.get());
}

/// W588: two saved designs, a move waiting in each (5 and 7), the app quit with Save: each is saved with its move, one
/// after the other, and only then the app quits.
#[test]
fn quitting_with_two_waiting_designs_saves_both_moves_w588() {
    let (mut h, first, held) = part_with_beads_held();
    let mut designs = Vec::new();
    for (name, by) in [("one", 5), ("two", 7)] {
        let part = if by == 5 {
            first
        } else {
            crate::documents::new_design(&mut h.app);
            h.app.home.open = false;
            let made = h.app.run("component.create", json!({"name": "Block", "grounded": false})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
            h.app.run("component.activate", json!({"component": 0})).unwrap();
            made["occurrence"].as_u64().unwrap()
        };
        let file = h.dir.join(format!("{name}.solidcraft"));
        h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
        moved(&mut h, part, by).unwrap();
        designs.push((file, part, by));
    }
    crate::documents::request_quit(&mut h.app);
    assert!(h.app.docs.save_prompt_busy(), "asked, as for unsaved changes");
    crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
    h.frames(2);
    assert!(!h.app.quit_requested && h.app.saving.is_none(), "waits for the moves");
    drop(held);
    while !h.app.quit_requested {
        h.frames(1);
    }
    for (file, part, by) in designs {
        let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
        let at = saved.occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
        assert!((at - f64::from(by)).abs() < 1e-9, "{at} of {by}");
    }
}

/// A second design in a tab of its own, saved to `file` and changed after that.
fn second_design(h: &mut Harness, file: &std::path::Path) {
    crate::documents::new_design(&mut h.app);
    h.app.home.open = false;
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 6})).unwrap();
}

/// W588: the first design's close waits (Save answered, its move waits), and the whole window is closed: the second
/// design's changes are asked about, not thrown away once the first is saved.
#[test]
fn quitting_while_a_close_waits_asks_about_the_others_w588() {
    use crate::documents::{Answer, answer_prompt, close, request_quit, switch};
    let (mut h, part, held) = part_with_beads_held();
    let file = h.dir.join("first.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    let other = h.dir.join("other.solidcraft");
    second_design(&mut h, &other);
    switch(&mut h.app, 0);
    moved(&mut h, part, 5).unwrap();
    close(&mut h.app, 0, false);
    answer_prompt(&mut h.app, Answer::Save);
    request_quit(&mut h.app);
    drop(held);
    h.frames(6);
    while h.app.saving.is_some() || crate::weld_wait::pending(&h.app) {
        h.frames(1);
    }
    assert!(!h.app.quit_requested && h.app.docs.save_prompt_busy() && h.app.docs.count() == 2, "asked again, nothing gone");
    assert!((x(&h, part) - 5.0).abs() < 1e-9);
}

/// W588: quitting with Save, the first design is written; while the second waits for its move the first is changed
/// again (by a program): it is asked about once more, not discarded.
#[test]
fn a_design_changed_after_its_save_is_asked_about_again_w588() {
    use crate::documents::{Answer, answer_prompt, for_each_session_mut, request_quit, switch};
    let mut h = Harness::new();
    h.app.home.open = false;
    let (one, two) = (h.dir.join("one.solidcraft"), h.dir.join("two.solidcraft"));
    second_design(&mut h, &one);
    crate::documents::new_design(&mut h.app);
    h.app.home.open = false;
    let made = h.app.run("component.create", json!({"name": "Block", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("file.save_as", json!({"path": two.to_string_lossy()})).unwrap();
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    let held = crate::weld_wait::hold();
    moved(&mut h, made["occurrence"].as_u64().unwrap(), 5).unwrap();
    // (the design shown is saved first where a move waits in it: the first is shown)
    let first = crate::documents::open_sessions(&h.app).iter().position(|s| s.path.as_deref() == one.to_str()).unwrap();
    switch(&mut h.app, first);
    request_quit(&mut h.app);
    answer_prompt(&mut h.app, Answer::Save);
    while !crate::weld_wait::save_waits(&h.app) {
        h.frames(1);
    }
    for_each_session_mut(&mut h.app, |i, _, s| {
        if i == first {
            s.execute("solid.sphere", &json!({"diameter": 8})).unwrap();
        }
    });
    drop(held);
    h.frames(6);
    while h.app.saving.is_some() || crate::weld_wait::pending(&h.app) {
        h.frames(1);
    }
    assert!(!h.app.quit_requested && h.app.docs.closing == Some(first), "{:?}", h.app.docs.closing);
}

/// W588: OK of New Component with bodies held for a bead, nothing in the queue: the saved design counts as unsaved, and
/// Save waits until the component is made. The dialog closed meanwhile, the save goes too.
#[test]
fn a_save_waits_for_an_ok_held_alone_w588() {
    for given_up in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
        let file = h.dir.join("held.solidcraft");
        h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
        let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: body }];
        h.app.start("component.create");
        h.frames(2);
        h.app.apply_off_thread = Some(Duration::from_secs(3600));
        let held = crate::weld_wait::hold();
        let ok = crate::scenario::rect_of("dialog:ok").expect("OK").center();
        h.step(&json!({"click": [ok.x, ok.y]})).unwrap();
        h.frames(2);
        assert!(h.app.deferred_queue.is_empty() && !h.app.session.is_dirty());
        assert!(crate::documents::check_close_without_prompt(&h.app, None, false).is_err(), "unsaved work");
        crate::toolbar::save(&mut h.app);
        h.frames(2);
        assert!(h.app.saving.is_none() && crate::weld_wait::save_waits(&h.app));
        if given_up {
            crate::dialogs::cancel(&mut h.app);
            assert!(!crate::weld_wait::save_waits(&h.app), "nor is it written without the component");
            drop(held);
            continue;
        }
        drop(held);
        while crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
            h.frames(1);
        }
        let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved.components.len(), 1);
    }
}

type Computed = Result<solidcraft_engine::ComputedCommands, String>;

/// A design with a 10 mm square, saved, and an Extrude of it whose OK is being computed until the returned sender answers
/// with the result given beside it.
fn extrude_computing(h: &mut Harness, file: &std::path::Path) -> (std::sync::mpsc::Sender<Computed>, Computed) {
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.finish_sketch();
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.op_auto.manual = true;
    let d = d.clone();
    h.app.op_check = Default::default();
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let result = h.app.session.scratch().compute_commands(&cmds, None).map_err(|e| e.to_string());
    let (finish, done) = std::sync::mpsc::channel();
    let started = crate::now_ms();
    let job = crate::dialogs::Applying { done, ready: None, seen: true, started, cmds, progress: Default::default(), quality: Default::default() };
    h.app.applying = Some(job);
    (finish, result)
}

/// W588: OK of an Extrude is still being computed when the design is closed with Save: it is written and closed once the
/// extrude is in it. The computing failed or cancelled, nothing is written or closed.
#[test]
fn a_save_waits_for_an_ok_being_computed_w588() {
    use crate::documents::{Answer, answer_prompt, close};
    for case in ["done", "failed", "cancelled"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        let file = h.dir.join("computing.solidcraft");
        let (finish, result) = extrude_computing(&mut h, &file);
        let (design, before) = (h.app.session.document_id.clone(), h.app.session.doc.features.len());
        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing, Some(0), "asked, as for unsaved changes");
        answer_prompt(&mut h.app, Answer::Save);
        h.frames(2);
        assert!(h.app.saving.is_none() && crate::weld_wait::save_waits(&h.app) && h.app.session.document_id == design);
        match case {
            "done" => finish.send(result).ok().unwrap(),
            "failed" => finish.send(Err("no volume".into())).ok().unwrap(),
            _ => crate::operations::cancel(&mut h.app, "apply").unwrap(),
        }
        while crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
            h.frames(1);
        }
        let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved.features.len(), before + usize::from(case == "done"), "{case}");
        assert_eq!(h.app.session.document_id != design, case == "done", "{case}: closed");
        assert!(h.app.docs.closing.is_none());
    }
}

/// W588: a command of the queue done, the save behind it still waits: the next frame is asked for at once, also where nothing on screen
/// moves (here nothing is drawn at all).
#[test]
fn what_waits_behind_a_command_asks_for_the_next_frame_w588() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut h = Harness::new();
    h.app.deferred_queue = vec![
        ("solid.box".into(), json!({"length": 10, "width": 10, "height": 10}), crate::operations::serial()),
        (crate::weld_wait::SAVE.into(), json!({}), crate::operations::serial()),
    ];
    let (ctx, asked) = (egui::Context::default(), std::sync::Arc::new(AtomicBool::new(false)));
    let heard = asked.clone();
    ctx.set_request_repaint_callback(move |info| heard.store(info.delay.is_zero(), Ordering::Relaxed));
    h.app.poll_deferred(&ctx);
    assert!(h.app.session.doc.features.len() == 1 && crate::weld_wait::save_waits(&h.app), "the box is made, the save is next");
    assert!(asked.load(Ordering::Relaxed));
}

/// W588: quitting while the design shown has an OK being computed and the one in the tab before it has changes: the one
/// shown is saved first, as leaving its tab would cancel the computing.
#[test]
fn quitting_saves_the_design_whose_ok_is_computed_first_w588() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let (one, two) = (h.dir.join("one.solidcraft"), h.dir.join("two.solidcraft"));
    second_design(&mut h, &one);
    crate::documents::new_design(&mut h.app);
    h.app.home.open = false;
    let (finish, result) = extrude_computing(&mut h, &two);
    let before = h.app.session.doc.features.len();
    crate::documents::request_quit(&mut h.app);
    crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
    h.frames(2);
    assert!(h.app.applying.is_some() && h.app.docs.active == 1 && !h.app.quit_requested);
    finish.send(result).ok().unwrap();
    while !h.app.quit_requested {
        h.frames(1);
    }
    let features = |file: &std::path::Path| solidcraft_engine::io::read_design(&std::fs::read(file).unwrap()).unwrap().features.len();
    assert_eq!((features(&one), features(&two)), (2, before + 1));
}

/// W588: a Delete is still being checked when the design is closed with Save: it is written and closed once the boss is
/// gone. Where the check has to ask (an extrude stands on the sketch), nothing is written or closed.
#[test]
fn a_save_waits_for_a_delete_being_checked_w588() {
    use crate::documents::{Answer, answer_prompt, close};
    for asks in [false, true] {
        let mut h = block_boss_hole();
        h.app.apply_off_thread = None;
        let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [110, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 5, "operation": "new"})).unwrap();
        let file = h.dir.join("delete.solidcraft");
        h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
        let (design, before) = (h.app.session.document_id.clone(), h.app.session.doc.features.len());
        let gone = if asks { sketch } else { feature_ids(&h)[1] };
        h.app.apply_off_thread = Some(Duration::ZERO);
        crate::timeline::delete_features(&mut h.app, vec![gone]);
        assert!(h.app.delete_check.is_some(), "checking");
        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing, Some(0), "asked, as for unsaved changes");
        answer_prompt(&mut h.app, Answer::Save);
        assert!(h.app.saving.is_none() && crate::weld_wait::save_waits(&h.app));
        while crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
            h.frames(1);
        }
        let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved.features.len(), before - usize::from(!asks), "asks: {asks}");
        assert_eq!((h.app.session.document_id != design, h.app.dialog.is_some()), (!asks, asks));
    }
}

/// W588: another tab clicked while an OK is computed cancels it: the status line says so, and the save that waited for it
/// writes nothing.
#[test]
fn an_ok_cut_off_by_another_tab_is_told_w588() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let (one, two) = (h.dir.join("one.solidcraft"), h.dir.join("two.solidcraft"));
    second_design(&mut h, &one);
    crate::documents::new_design(&mut h.app);
    h.app.home.open = false;
    let (_finish, _) = extrude_computing(&mut h, &two);
    crate::toolbar::save(&mut h.app);
    assert!(crate::weld_wait::save_waits(&h.app));
    crate::documents::switch(&mut h.app, 0);
    assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.as_str() == tr!("ui.weld.ok_cut_off")), "{:?}", h.app.status);
    assert!(h.app.applying.is_none() && !crate::documents::tabs_info(&h.app)[1].1, "as it was saved");
}

/// W887: the first feature of a blank design is being computed when another design comes up, as a program opens one: that
/// one gets a tab of its own, and the status line says that the OK was cancelled.
#[test]
fn an_ok_cut_off_in_a_blank_design_is_told_w887() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.start("solid.box");
    h.frames(1);
    let (_finish, done) = std::sync::mpsc::channel::<Computed>();
    let (cmds, started) = (Vec::new(), crate::now_ms());
    let job = crate::dialogs::Applying { done, ready: None, seen: true, started, cmds, progress: Default::default(), quality: Default::default() };
    h.app.applying = Some(job);
    assert!(crate::documents::active_is_blank(&h.app));
    assert!(crate::documents::adopt(&mut h.app, solidcraft_engine::Session::default()));
    assert!(h.app.docs.count() == 2 && h.app.applying.is_none());
    assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.as_str() == tr!("ui.weld.ok_cut_off")), "{:?}", h.app.status);
}

/// W887: a file opened while an OK is computed, Wait for files to open on, comes up in its own tab: that the OK was
/// cancelled stays in the status line, not that the file is open.
#[test]
fn an_ok_cut_off_by_a_file_opened_is_told_w887() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let (one, two) = (h.dir.join("one.solidcraft"), h.dir.join("two.solidcraft"));
    second_design(&mut h, &one);
    crate::documents::close(&mut h.app, 0, true);
    h.app.home.open = false;
    let (_finish, _) = extrude_computing(&mut h, &two);
    h.app.preferences.file_operations_wait = true;
    let (answer, _) = h.call_queued("engine.execute", json!({"command": "doc.open", "params": {"path": one.to_string_lossy()}}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(h.app.docs.count() == 2 && h.app.applying.is_none());
    assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.as_str() == tr!("ui.weld.ok_cut_off")), "{:?}", h.app.status);
}

/// W887: a Delete asks what goes with it (an extrude stands on the sketch) when the design is closed with Save: nothing is
/// written or closed, and the question stays. Answered no, the same Save closes the design.
#[test]
fn a_save_waits_for_a_delete_that_asks_w887() {
    use crate::documents::{Answer, answer_prompt, close};
    let mut h = block_boss_hole();
    h.app.apply_off_thread = None;
    let file = h.dir.join("asks.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [110, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5, "operation": "new"})).unwrap();
    let (design, written) = (h.app.session.document_id.clone(), std::fs::read(&file).unwrap());
    crate::timeline::delete_features(&mut h.app, vec![sketch]);
    assert!(crate::weld_wait::delete_asked(&h.app));
    close(&mut h.app, 0, false);
    answer_prompt(&mut h.app, Answer::Save);
    h.frames(1);
    assert!(crate::weld_wait::delete_asked(&h.app) && h.app.docs.closing.is_none() && h.app.saving.is_none());
    assert!(h.app.session.document_id == design && std::fs::read(&file).unwrap() == written);
    crate::dialogs::cancel(&mut h.app);
    close(&mut h.app, 0, false);
    answer_prompt(&mut h.app, Answer::Save);
    while h.app.saving.is_some() {
        h.frames(1);
    }
    assert!(h.app.session.document_id != design && std::fs::read(&file).unwrap() != written);
}

/// W588: a parameter is computed beside the window, no weld about: the saved design counts as unsaved, in a tab not shown
/// too. Save waits for it and for the parameter asked for after Save: the file has both.
#[test]
fn a_save_waits_for_a_command_being_computed_w588() {
    let mut h = block_boss_hole();
    let file = h.dir.join("parameter.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    let gap = json!({"name": "gap", "expression": "1 mm"});
    let (job, done) = crate::deferred::Deferred::never_done("parameters.add", gap, h.app.session.revision);
    crate::documents::check_close_without_prompt(&h.app, None, false).unwrap();
    h.app.deferred = Some(job);
    assert!(crate::documents::check_close_without_prompt(&h.app, None, false).is_err());
    crate::documents::new_tab(&mut h.app);
    assert!(crate::documents::tabs_info(&h.app)[0].1, "unsaved, not shown");
    crate::documents::switch(&mut h.app, 0);

    crate::toolbar::save(&mut h.app);
    h.app.run_heavy("parameters.add", json!({"name": "width", "expression": "2 mm"})).unwrap();
    h.frames(2);
    let queue: Vec<&str> = h.app.deferred_queue.iter().map(|(id, ..)| id.as_str()).collect();
    assert_eq!(queue, ["parameters.add", crate::weld_wait::SAVE]);
    assert!(h.app.saving.is_none() && !crate::weld_wait::waiting(&h.app), "it waits for no weld");
    done.send(None).unwrap();
    while crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
        h.frames(1);
    }
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved.params.len(), 2);
}

/// W588: three designs, two with changes, all closed with Don't Save. The third was clean when that was asked and has
/// changed since (by a program): it is asked about, and nothing is closed yet. Don't Save again closes them all.
#[test]
fn a_design_changed_while_closing_all_is_asked_about_w588() {
    use crate::documents::{Answer, answer_prompt, close_many, for_each_session_mut, open_sessions};
    let mut h = Harness::new();
    h.app.home.open = false;
    for name in ["one", "two", "three"] {
        let file = h.dir.join(format!("{name}.solidcraft"));
        second_design(&mut h, &file);
    }
    h.app.run("file.save", json!({})).unwrap();
    let (last, design) = (h.app.docs.active, h.app.session.document_id.clone());
    let all = h.app.docs.count();
    close_many(&mut h.app, (0..all).collect());
    assert!(h.app.docs.save_prompt_busy());
    for_each_session_mut(&mut h.app, |i, _, s| {
        if i == last {
            s.execute("solid.sphere", &json!({"diameter": 8})).unwrap();
        }
    });
    answer_prompt(&mut h.app, Answer::DontSave);
    assert_eq!((h.app.docs.closing, h.app.docs.count()), (Some(last), all));
    answer_prompt(&mut h.app, Answer::DontSave);
    assert!(h.app.docs.count() == 1 && open_sessions(&h.app).iter().all(|s| s.document_id != design));
}

/// W588: OK of New Component with two bodies picked, a bead still being built: nothing is made until it is ready, then
/// the component with both bodies, in one undo step and one History folder.
#[test]
fn new_component_with_bodies_waits_as_a_whole_w588() {
    use crate::dialogs_assembly::Asm;
    let mut h = Harness::new();
    h.app.home.open = false;
    for at in [0, 40] {
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [at, 0, 0], "operation": "new"})).unwrap();
    }
    h.app.session.selection = ["Body1", "Body2"].map(|name| solidcraft_engine::Sel::Body { name: name.into() }).into();
    h.app.start("component.create");
    h.frames(2);
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    let steps = h.app.session.undo.len();
    let held = crate::weld_wait::hold();
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK").center();
    h.step(&json!({"click": [ok.x, ok.y]})).unwrap();
    h.frames(3);
    let open = h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Assembly(Asm::NewComponent { .. })));
    assert!(open && h.app.session.doc.components.is_empty() && h.app.session.undo.len() == steps);
    drop(held);
    h.frames(3);
    let doc = &h.app.session.doc;
    assert!(h.app.dialog.is_none() && doc.components.len() == 1, "{:?}", h.app.status);
    assert_eq!(doc.timeline_groups.iter().map(|g| g.features.len()).collect::<Vec<_>>(), [2]);
    assert_eq!(h.app.session.undo.len(), steps + 1);
}

/// W588b: while Save All waits for the other tab, a component picked in the tab shown stays picked, also once the move
/// there is done; and Cancel on the toast (of a move in the tab shown) saves nothing.
#[test]
fn save_all_waiting_leaves_the_shown_tab_alone_w588b() {
    let (mut h, part, held) = part_with_beads_held();
    moved(&mut h, part, 5).unwrap();
    crate::documents::new_design(&mut h.app);
    h.app.home.open = false;
    let file = h.dir.join("shown.solidcraft");
    let made = h.app.run("component.create", json!({"name": "Picked", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    let written = std::fs::read(&file).unwrap();
    crate::toolbar::save_all(&mut h.app);
    h.app.tree.picked_components = vec![made["component"].as_u64().unwrap()];
    h.frames(4);
    assert!(h.app.save_all_waits && h.app.tree.picked_components.len() == 1, "nothing is swapped while the bead is built");
    drop(held);
    while h.app.save_all_waits || h.app.saving.is_some() {
        h.frames(1);
    }
    assert_eq!(h.app.tree.picked_components.len(), 1);

    let held = crate::weld_wait::hold();
    moved(&mut h, made["occurrence"].as_u64().unwrap(), 7).unwrap();
    crate::toolbar::save_all(&mut h.app);
    h.app.cancel_computing();
    drop(held);
    h.frames(3);
    assert!(!h.app.save_all_waits && h.app.saving.is_none() && std::fs::read(&file).unwrap() == written);
}

/// W588b: a move of 7 taken back by Undo, then a feature suppressed in the timeline, computed beside the window: a new
/// edit, so Redo does not bring the move back.
#[test]
fn an_edit_computed_beside_the_window_ends_redo_w588b() {
    let (mut h, part, held) = part_with_beads_held();
    moved(&mut h, part, 7).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(crate::weld_wait::can_redo(&h.app));
    let feature = h.app.session.doc.features[0].id;
    h.app.run_heavy("timeline.suppress", json!({"features": [feature], "suppressed": true})).unwrap();
    until_settled(&mut h);
    let _ = h.app.run("edit.redo", json!({}));
    assert!(!crate::weld_wait::can_redo(&h.app) && h.app.deferred_queue.is_empty() && x(&h, part).abs() < 1e-9);
    drop(held);
}

/// W588b: a design never saved whose move and Save wait in its tab, Save All in another one: no file is asked for, and
/// the other design is written to its own.
#[test]
fn save_all_asks_no_file_for_a_tab_not_shown_w588b() {
    let (mut h, part, held) = part_with_beads_held();
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let (count, wrong) = (asked.clone(), h.dir.join("wrong.solidcraft").to_string_lossy().into_owned());
    h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| {
        count.set(count.get() + 1);
        Box::pin(std::future::ready(Some(wrong.clone())))
    }));
    moved(&mut h, part, 5).unwrap();
    crate::toolbar::save(&mut h.app);
    let file = h.dir.join("own.solidcraft");
    second_design(&mut h, &file);
    crate::toolbar::save_all(&mut h.app);
    drop(held);
    while h.app.save_all_waits || h.app.saving.is_some() {
        h.frames(1);
    }
    h.frames(2);
    assert!(asked.get() == 0 && h.app.session.path.as_deref() == file.to_str());
    assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap().features.len(), 2);
}

/// W588b: Save All with a parameter still computed in the other tab, no weld about: nothing is written until it is done
/// there, and its file has it.
#[test]
fn save_all_waits_for_a_command_computed_in_another_tab_w588b() {
    let mut h = block_boss_hole();
    let (first, second) = (h.dir.join("first.solidcraft"), h.dir.join("second.solidcraft"));
    h.app.run("file.save_as", json!({"path": first.to_string_lossy()})).unwrap();
    let gap = json!({"name": "gap", "expression": "1 mm"});
    let (job, done) = crate::deferred::Deferred::never_done("parameters.add", gap, h.app.session.revision);
    h.app.deferred = Some(job);
    second_design(&mut h, &second);
    crate::toolbar::save_all(&mut h.app);
    h.frames(3);
    assert!(h.app.save_all_waits && h.app.saving.is_none());
    done.send(None).unwrap();
    while h.app.save_all_waits || h.app.saving.is_some() {
        h.frames(1);
    }
    let read = |path: &std::path::Path| solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!((read(&first).params.len(), read(&second).features.len()), (1, 2));
}

/// W588b: Save All while an OK (New Component with a body) is held in the other tab: that design is left out and the
/// status line says why, the one shown is written.
#[test]
fn save_all_names_a_tab_with_an_ok_held_w588b() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.keep_work_on_tab_switch = true;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    let (first, second) = (h.dir.join("held.solidcraft"), h.dir.join("shown.solidcraft"));
    h.app.run("file.save_as", json!({"path": first.to_string_lossy()})).unwrap();
    let written = std::fs::read(&first).unwrap();
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: body }];
    h.app.start("component.create");
    h.frames(2);
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    let held = crate::weld_wait::hold();
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK").center();
    h.step(&json!({"click": [ok.x, ok.y]})).unwrap();
    h.frames(2);
    second_design(&mut h, &second);
    crate::toolbar::save_all(&mut h.app);
    while h.app.save_all_waits || h.app.saving.is_some() {
        h.frames(1);
    }
    assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&second).unwrap()).unwrap().features.len(), 2);
    let said = h.app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
    assert!(std::fs::read(&first).unwrap() == written && said.contains(tr!("ui.weld.ok_held")), "{said}");
    drop(held);
}

/// W588b: the part hidden while its move (5) waits: hidden at once, the move goes on waiting. Undo takes the move back
/// first, then shows the part. Redo goes the other way: hidden again, then the move.
#[test]
fn hiding_a_part_works_at_once_while_its_move_waits_w588b() {
    let (mut h, part, held) = part_with_beads_held();
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    let steps = h.app.session.undo.len();
    moved(&mut h, part, 5).unwrap();
    h.app.run("browser.visibility", json!({"items": [body.clone()], "visible": false})).unwrap();
    let now = |h: &Harness| (h.app.session.body_visible(&body), h.app.deferred_queue.len(), h.app.session.undo.len() - steps);
    assert_eq!(now(&h), (false, 1, 1));
    for (id, then) in [("edit.undo", (false, 0, 1)), ("edit.undo", (true, 0, 0)), ("edit.redo", (false, 0, 1)), ("edit.redo", (false, 1, 1))] {
        h.app.run(id, json!({})).unwrap();
        assert_eq!(now(&h), then, "{id}");
    }
    drop(held);
    h.frames(3);
    assert!((x(&h, part) - 5.0).abs() < 1e-9 && now(&h) == (false, 0, 2), "{}", x(&h, part));
}

/// W588b: moves of 5 and 7 taken back by Undo come back with Redo, in their order. One taken back stays for Redo when
/// the one before it is done meanwhile, and a new edit ends it.
#[test]
fn redo_brings_a_waiting_move_back_w588b() {
    use crate::toolbar::FileAction;
    let (mut h, part, held) = part_with_beads_held();
    for by in [5, 7] {
        moved(&mut h, part, by).unwrap();
    }
    for (id, waiting) in [("edit.undo", 1), ("edit.undo", 0), ("edit.redo", 1), ("edit.redo", 2), ("edit.undo", 1)] {
        h.app.run(id, json!({})).unwrap();
        assert_eq!(h.app.deferred_queue.len(), waiting, "{id}");
    }
    drop(held);
    h.frames(3);
    assert!((x(&h, part) - 5.0).abs() < 1e-9 && FileAction::Redo.enabled(&h.app), "5 is done, 7 can still be redone");
    h.app.run("edit.redo", json!({})).unwrap();
    assert!((x(&h, part) - 12.0).abs() < 1e-9, "at once, the bead is there: {}", x(&h, part));

    let held = crate::weld_wait::hold();
    moved(&mut h, part, 30).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.run("parameters.add", json!({"name": "gap", "expression": "1 mm"})).unwrap();
    assert!(!FileAction::Redo.enabled(&h.app));
    let _ = h.app.run("edit.redo", json!({}));
    assert!(h.app.deferred_queue.is_empty(), "a new edit ends it");
    drop(held);
}

/// W588b: Save All with a move (5) waiting in the other tab: nothing is written until it is done there, though that tab
/// is not shown. Then both files are, and the same tab is still the one shown.
#[test]
fn save_all_waits_for_a_move_in_another_tab_w588b() {
    let (mut h, part, held) = part_with_beads_held();
    let (first, second) = (h.dir.join("first.solidcraft"), h.dir.join("second.solidcraft"));
    h.app.run("file.save_as", json!({"path": first.to_string_lossy()})).unwrap();
    moved(&mut h, part, 5).unwrap();
    crate::documents::new_design(&mut h.app);
    h.app.home.open = false;
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    h.app.run("file.save_as", json!({"path": second.to_string_lossy()})).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 6})).unwrap();
    let (shown, tabs) = (h.app.session.document_id.clone(), h.app.docs.count());
    let read = |path: &std::path::Path| solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap();

    crate::toolbar::save_all(&mut h.app);
    h.frames(3);
    assert!(h.app.save_all_waits && h.app.saving.is_none() && read(&second).features.len() == 1, "waits");
    drop(held);
    while h.app.save_all_waits || h.app.saving.is_some() {
        h.frames(1);
    }
    assert_eq!((h.app.session.document_id.clone(), h.app.docs.count()), (shown, tabs));
    assert_eq!(read(&second).features.len(), 2);
    let at = read(&first).occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
    assert!((at - 5.0).abs() < 1e-9, "{at}");
}

/// W588: commands kept while a design was rebuilt, a move (5) and a parameter: the move waits for its bead, the
/// parameter for the move, and a move asked for then (7) for both. All are done, in that order, and Save pressed
/// meanwhile goes last: the file has them all.
#[test]
fn commands_kept_for_a_rebuild_wait_behind_a_move_w588() {
    let (mut h, part, held) = part_with_beads_held();
    let file = h.dir.join("kept.solidcraft");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    let tab = h.app.docs.current_tab();
    let move_by_5 = json!({"occurrence": part, "translate": [5, 0, 0], "capture": true});
    h.app.rebuild_queue.push((tab, "occurrence.move".into(), move_by_5));
    h.app.rebuild_queue.push((tab, "parameters.add".into(), json!({"name": "gap", "expression": "1 mm"})));
    crate::file_load::run_after_rebuild(&mut h.app);
    crate::toolbar::save(&mut h.app);
    moved(&mut h, part, 7).unwrap();
    h.frames(2);
    assert_eq!((h.app.deferred_queue.len(), h.app.rebuild_queue.len()), (2, 2));
    assert!(h.app.session.doc.params.is_empty() && x(&h, part).abs() < 1e-9);
    drop(held);
    while crate::weld_wait::save_waits(&h.app) || h.app.saving.is_some() {
        h.frames(1);
    }
    assert!((x(&h, part) - 12.0).abs() < 1e-9 && h.app.session.doc.params.len() == 1, "{}", x(&h, part));
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    let at = saved.occurrences.iter().find(|o| o.id == part).unwrap().transform[3][0];
    assert!((at - 12.0).abs() < 1e-9 && saved.params.len() == 1, "{at}");
}

/// W588: what does not wait its turn. Undo with a drawing shown is the drawing's: the move goes on waiting. Commands
/// that open an edit, leave Assemble mode or show parts elsewhere are refused. And Undo takes back only what was asked
/// for since something waits, not an older command in the queue.
#[test]
fn undo_and_edits_keep_their_turn_behind_a_waiting_move_w588() {
    let (mut h, part, held) = part_with_beads_held();
    // (making the drawing shows its sheet)
    let model = h.app.docs.views.active().id;
    h.app.run("drawing.create", json!({})).unwrap();
    let drawing = h.app.session.drawing("drawing.inspect").unwrap();
    let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
    let sheet = crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(subject), false);
    crate::documents::view_activate(&mut h.app, model);
    moved(&mut h, part, 5).unwrap();
    crate::documents::view_activate(&mut h.app, sheet);
    assert!(crate::weld_wait::before(&mut h.app, "edit.undo", &json!({})).is_none(), "the drawing's own");
    assert_eq!(h.app.deferred_queue.len(), 1);
    crate::documents::view_activate(&mut h.app, model);
    for id in ["sketch.edit", "assemble.cancel", "component.activate.parent", "explode.show"] {
        assert!(crate::weld_wait::before(&mut h.app, id, &json!({})).is_some_and(|r| r.is_err()), "{id}");
    }

    h.app.deferred_queue.insert(0, ("edit.redo".into(), json!({}), 0));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.deferred_queue.iter().map(|(id, ..)| id.as_str()).collect::<Vec<_>>(), ["edit.redo"]);
    h.app.deferred_queue.clear();
    drop(held);
}

/// W588, with no flag held: the bead of a T is really being built. Its web is moved by a program (0.1 mm in Y), and at
/// once again by the window: that move finds the bead out of date, starts its build and waits. (A build over before
/// the window looks again lets the move run: tried anew.) Every move is done once, and the bead is there.
#[test]
fn a_move_waits_for_a_bead_really_being_built_w588() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let weld = crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
    h.frames(2);
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    let y = |h: &Harness| h.app.session.world_state().unwrap().body("Web0").unwrap().body.exact_bounds().unwrap().min.y;
    let (from, step) = (y(&h), json!({"bodies": ["Web0"], "translate": [0, 0.1, 0]}));
    let mut asked = 0.0;
    let waited = (0..20).any(|_| {
        crate::control::execute(&mut h.app, "solid.move", step.clone()).unwrap();
        asked += 0.2;
        h.app.run("solid.move", step.clone()).unwrap().is_null()
    });
    assert!(waited && crate::weld_wait::waiting(&h.app));
    assert!((y(&h) - from - asked + 0.1).abs() < 1e-6, "the last one is not done yet");
    while crate::weld_wait::waiting(&h.app) {
        h.frames(1);
    }
    assert!((y(&h) - from - asked).abs() < 1e-6, "{} of {asked}", y(&h) - from);
    h.frames(2);
    assert_eq!(h.app.session.weld_problem(weld), None);
}

/// The heights of Top and Under, and the undo steps.
fn lap_at(h: &Harness) -> (f64, f64, usize) {
    let world = h.app.session.world_state().unwrap();
    let z = |name: &str| world.body(name).unwrap().body.exact_bounds().unwrap().min.z;
    (z("Top"), z("Under"), h.app.session.undo.len())
}

/// Top is fixed to the grounded Base, and a spot picked on Top alone holds Under, the sheet below it. The spot, made
/// 6 wide since, has no bead of that size yet, and the joint lifts Top by 5 with the next edit that solves it.
fn lap_about_to_lift() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    let parts = [
        ("Base", [60.0, 40.0, 1.5], [70.0, -20.0, -1.5]),
        ("Under", [60.0, 40.0, 1.5], [-30.0, -20.0, -1.5]),
        ("Top", [60.0, 40.0, 1.0], [-30.0, -20.0, 0.0]),
    ];
    let s = &mut h.app.session;
    for (name, size, corner) in parts {
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.create", &json!({"name": name, "grounded": name == "Base"})).unwrap();
        let p = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    s.execute("parameters.add", &json!({"name": "lap", "expression": "1 mm"})).unwrap();
    let (_, face) = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([0.0, 0.0, 1.0].into()).unwrap();
    let picks = json!({"point": [{"body": "Top", "index": face, "face": [0.0, 0.0, 1.0]}]});
    s.execute("weld.create", &json!({"weld_type": "spot", "size": {"d": 5}, "picks": picks})).unwrap();
    let _ = s.weld_beads();
    let mut joint = s.doc.weld_joints(&s.model.state(), &[]).remove(0);
    let at: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    (joint.id, joint.name) = (9001, "Lift".into());
    (joint.a.occurrence, joint.b.occurrence) = (at[0], at[2]);
    s.doc_mut().assembly.joints.push(joint);
    s.execute("joint.solve", &json!({})).unwrap();
    h.frames(2);
    // (the window asks for beads built beside it; the view of a test has them built in place, and nothing ever waits)
    let _ = h.app.session.with_weld_beads_soon(h.app.session.world_state().unwrap());
    let doc = h.app.session.doc_mut();
    doc.welds[0].settings.size.insert("d".into(), 6.0);
    doc.assembly.joints[0].offset = 5.0;
    h.app.apply_off_thread = Some(Duration::from_secs(3600));
    h
}

/// W897: an edit after which the joint moves Top, the bead that holds Under still to be built. In the window it waits:
/// the model stays as it was, and Undo takes the edit back with nothing done. Asked for again and the bead ready, the
/// parts, the undo steps, Undo and Redo are those of a program's edit, which builds the bead in place.
#[test]
fn an_edit_that_moves_a_part_waits_and_ends_as_in_place_w897() {
    let lap = || json!({"name": "lap"});
    let ends = |h: &mut Harness| {
        let mut ends = vec![lap_at(h)];
        for id in ["edit.undo", "edit.redo"] {
            h.app.run_now(id, json!({})).unwrap();
            ends.push(lap_at(h));
        }
        ends
    };
    let mut program = lap_about_to_lift();
    program.app.run_now("parameters.delete", lap()).unwrap();
    let as_ever = ends(&mut program);
    let (top, under, _) = as_ever[0];
    assert!((top.abs() - 5.0).abs() < 1e-6 && (under - (top - 1.5)).abs() < 1e-6, "Under goes along: {top}, {under}");

    let mut h = lap_about_to_lift();
    let before = lap_at(&h);
    assert!(before.0.abs() < 1e-6, "not solved yet");
    assert!(h.app.run("parameters.delete", lap()).unwrap().is_null() && crate::weld_wait::waiting(&h.app));
    assert_eq!(lap_at(&h), before);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!crate::weld_wait::waiting(&h.app) && lap_at(&h) == before);

    // (taken back before a frame was drawn: the bead is still to be built)
    assert!(h.app.run("parameters.add", json!({"name": "gap", "expression": "1 mm"})).is_err(), "its caller reads the answer");
    assert!(h.app.run("parameters.delete", lap()).unwrap().is_null());
    while crate::weld_wait::waiting(&h.app) {
        h.frames(1);
    }
    for (now, then) in ends(&mut h).into_iter().zip(as_ever) {
        assert!((now.0 - then.0).abs() < 1e-6 && (now.1 - then.1).abs() < 1e-6 && now.2 == then.2, "{now:?}, in place {then:?}");
    }
}

/// W966: Paste of a part goes on with the answer, so while a bead it needs is still to be built it is refused with a
/// line and nothing done. A program's runs.
#[test]
fn a_paste_is_refused_while_a_bead_is_to_be_built_w966() {
    let mut h = lap_about_to_lift();
    let before = lap_at(&h);
    let copy = json!({"occurrence": h.app.session.doc.occurrences[2].id, "translate": [0, 100, 0]});
    assert!(h.app.run("occurrence.copy", copy.clone()).is_err());
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "said in the status line");
    assert!(lap_at(&h) == before && h.app.session.doc.occurrences.len() == 3 && !crate::weld_wait::waiting(&h.app));
    h.app.run_now("occurrence.copy", copy).unwrap();
    assert_eq!(h.app.session.doc.occurrences.len(), 4);
}

/// W897: a configuration edit waits for the beads, as it solves the design more than once. One whose answer is read, and
/// a feature edited, are refused with a line; a program's runs.
#[test]
fn configuration_edits_wait_for_the_weld_beads_w897() {
    let (mut h, _, held) = part_with_beads_held();
    for id in ["config.update_from_design", "timeline.redefine"] {
        assert!(crate::weld_wait::before(&mut h.app, id, &json!({})).is_some_and(|r| r.is_err()), "{id}");
        assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "said in the status line");
        assert!(h.app.at_once(|app| crate::weld_wait::before(app, id, &json!({}))).is_none(), "{id}");
    }
    assert!(h.app.deferred_queue.is_empty());
    assert_eq!(h.app.run("config.row", json!({"name": "Long"})), Ok(serde_json::Value::Null));
    assert_eq!(h.app.deferred_queue.len(), 1);
    drop(held);
}

/// W588: what waits goes with its design's tab and with Cancel. One that no longer fits (its part is gone) says so,
/// and the one behind it is still done. A program's command does not wait: its answer is the finished one.
#[test]
fn a_waiting_move_goes_with_its_design_and_says_when_it_fails_w588() {
    let (mut h, part, held) = part_with_beads_held();
    moved(&mut h, part, 5).unwrap();
    let jobs = h.app.swap_jobs(Default::default());
    assert!(!crate::weld_wait::waiting(&h.app), "another design waits for nothing");
    let _ = h.app.swap_jobs(jobs);
    assert!(crate::weld_wait::waiting(&h.app));
    h.app.cancel_computing();
    h.frames(2);
    assert!(x(&h, part).abs() < 1e-9 && !crate::weld_wait::waiting(&h.app));

    moved(&mut h, part + 1000, 1).unwrap();
    moved(&mut h, part, 3).unwrap();
    crate::control::execute(&mut h.app, "occurrence.move", json!({"occurrence": part, "translate": [20, 0, 0]})).unwrap();
    assert!((x(&h, part) - 20.0).abs() < 1e-9 && h.app.deferred_queue.len() == 2, "{}", x(&h, part));
    drop(held);
    h.app.status = None;
    let mut told = false;
    for _ in 0..4 {
        h.frames(1);
        told |= h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
    }
    assert!(told, "the move of no part said nothing");
    assert!((x(&h, part) - 23.0).abs() < 1e-9 && !crate::weld_wait::waiting(&h.app), "{}", x(&h, part));
}

/// The command runs for real with what was evaluated off the window thread: nothing is
/// evaluated twice, even once the evaluation cache no longer holds it (a large design's states
/// are past its budget, and the window thread evaluated the whole command again).
#[test]
fn a_command_computed_off_the_thread_is_not_evaluated_again() {
    let mut h = block_boss_hole();
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    until_settled(&mut h);
    h.app.session.model.cache = Default::default();
    h.app.run_heavy("timeline.roll_to", json!({})).unwrap();
    for _ in 0..500 {
        if h.app.deferred.as_mut().is_some_and(crate::deferred::Deferred::finished) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // What it evaluated is gone from the cache.
    h.app.session.model.cache = Default::default();
    until_settled(&mut h);
    assert_eq!(marker(&h), None);
    assert_eq!((h.app.session.model.last_recomputed, h.app.session.model.last_restored), (0, 2), "the boss and the hole as evaluated off the thread");
    let hole = std::f64::consts::PI * 4.0 * 15.0;
    let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - (12500.0 - hole)).abs() < 1.0, "{v}");
}

/// #13480: a feature's value changed on the model computes off the window thread too, typed in its
/// box or dragged by its arrowhead, and an expression that can't be read says so.
#[test]
fn a_value_changed_on_the_model_computes_off_the_window_thread() {
    let mut h = block_boss_hole();
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let before = volume(&mut h);
    let rows = h.app.run("parameters.list", json!({})).unwrap();
    let length = rows["parameters"].as_array().unwrap().iter().find(|r| r["value"] == 60.0).unwrap()["name"].as_str().unwrap().to_string();
    crate::feature_dims::change(&mut h.app, &length, "70 mm".into());
    assert!(h.app.computing_since().is_some(), "computing");
    assert_eq!(volume(&mut h), before, "the design is as it was while it computes");
    until_settled(&mut h);
    let v = volume(&mut h);
    assert!((v - before - 2000.0).abs() < 1.0, "{v}");
    crate::feature_dims::change(&mut h.app, &length, "70 mm +".into());
    until_settled(&mut h);
    assert_eq!(volume(&mut h), v);
}

/// A value changed on the model is not lost to a save (#13480): one started while the change still
/// computes writes the design with it, and a change that is done while a save runs waits for its end.
#[test]
fn a_value_changed_on_the_model_is_not_lost_to_a_save() {
    let mut h = block_boss_hole();
    // Asked of the session: the window refuses commands while a save runs.
    let volume = |h: &mut Harness| h.app.session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let before = volume(&mut h);
    let rows = h.app.run("parameters.list", json!({})).unwrap();
    let length = rows["parameters"].as_array().unwrap().iter().find(|r| r["value"] == 60.0).unwrap()["name"].as_str().unwrap().to_string();
    let path = std::env::temp_dir().join(format!("solidcraft-value-and-save-{}.scraft", std::process::id()));
    // Two changes: the second waits its turn, and both are in the file.
    crate::feature_dims::change(&mut h.app, &length, "65 mm".into());
    crate::feature_dims::change(&mut h.app, &length, "70 mm".into());
    assert!(h.app.computing_since().is_some(), "computing");
    crate::save_job::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut h) - before - 2000.0).abs() < 1.0, "in before the save");
    for _ in 0..500 {
        if h.app.saving.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut saved = solidcraft_engine_app::session();
    saved.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let v = saved.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!((v - before - 2000.0).abs() < 1.0, "{v}");
    // A save under way when the change is done.
    crate::feature_dims::change(&mut h.app, &length, "80 mm".into());
    let (_held, done) = std::sync::mpsc::channel();
    h.app.saving = Some(crate::save_job::Saving::single("file.save", done, Default::default()));
    for _ in 0..30 {
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.app.computing_since().is_some(), "waits for the save");
    h.app.saving = None;
    until_settled(&mut h);
    assert!((volume(&mut h) - before - 4000.0).abs() < 1.0);
}

/// A parameter change computed off the window thread runs here without computing a feature
/// again, even with the evaluation cache emptied meanwhile (a design whose states pass its
/// budget): it evaluates once before its sketch stores the new solution and once after, and the
/// first of those is kept for the run here too, not only the last.
#[test]
fn a_parameter_change_computed_off_the_thread_is_not_evaluated_again() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, p) in [
        ("parameters.add", json!({"name": "W", "expression": "40 mm"})),
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})),
        ("sketch.dimension", json!({"entities": ["l1"], "value": "W"})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10})),
        ("solid.box", json!({"corner": [5, 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join"})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run_heavy("parameters.change", json!({"name": "W", "expression": "50 mm"})).unwrap();
    for _ in 0..500 {
        if h.app.deferred.as_mut().is_some_and(crate::deferred::Deferred::finished) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    h.app.session.model.cache = Default::default();
    let before = h.app.session.model.recomputed;
    until_settled(&mut h);
    assert_eq!(h.app.session.model.recomputed - before, 0, "nothing computed again on the window thread, in either evaluation");
    let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - (50.0 * 20.0 * 10.0 + 500.0)).abs() < 1.0, "{v}");
}

#[test]
fn playback_waits_for_each_background_rebuild_before_timing_the_next_step() {
    let mut h = block_boss_hole();
    h.app.run("timeline.roll_to", json!({"position": 0})).unwrap();
    h.app.start("timeline.play");
    h.frames(1);
    for position in 1..=3 {
        assert!(h.app.deferred.is_some(), "step {position} is computed in the background");
        assert!(h.app.deferred_queue.is_empty(), "playback must not queue steps that supersede each other");
        for _ in 0..500 {
            if h.app.deferred.as_mut().is_some_and(crate::deferred::Deferred::finished) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // A large design can evict these states before the UI receives the completed step.
        // Playback must consume the worker's evaluated features, not rebuild them again.
        h.app.session.model.cache = Default::default();
        until_settled(&mut h);
        assert_eq!(h.app.session.model.last_recomputed, 0, "playback step {position} uses the background evaluation");
        assert_eq!(marker(&h).unwrap_or(3), position);
        h.frames(10);
        assert_eq!(marker(&h).unwrap_or(3), position, "step {position} stays visible after computation");
        if position < 3 {
            // Advance only until the next step starts; never sleep through a whole playback.
            for _ in 0..40 {
                if h.app.deferred.is_some() {
                    break;
                }
                h.frames(1);
            }
        }
    }
    assert!(h.app.timeline_playback.is_none());
    assert!(h.app.deferred_queue.is_empty());
}

#[test]
fn interrupted_playback_never_applies_its_pending_background_step() {
    for action in ["stop", "last", "edit", "marker", "tool", "palette", "new"] {
        let mut h = block_boss_hole();
        h.app.run("timeline.roll_to", json!({"position": 0})).unwrap();
        h.app.start("timeline.play");
        h.frames(1);
        assert!(h.app.deferred.is_some());
        match action {
            "stop" => h.app.start("timeline.play"),
            "last" => {
                crate::timeline::run_transport(&mut h.app, crate::ui_kit::HistoryTransport::Last);
                until_settled(&mut h);
                assert_eq!(marker(&h), None, "Go to end supersedes the pending playback step");
            }
            "edit" => {
                h.app.run("timeline.rename", json!({"feature": 1, "name": "Renamed"})).unwrap();
            }
            "marker" => {
                h.app.run("timeline.roll_to", json!({"position": 2})).unwrap();
            }
            "tool" => h.app.start("solid.box"),
            "palette" => {
                h.app.start("ui.palette");
                assert!(h.app.timeline_playback.is_some());
                h.app.start("timeline.play");
            }
            _ => {
                h.app.run("file.new", json!({})).unwrap();
            }
        }
        assert!(h.app.timeline_playback.is_none(), "{action}");
        assert!(h.app.deferred.is_none(), "{action}: the worker cannot apply the old marker");
        let marker = marker(&h);
        h.frames(90);
        assert_eq!(h.app.session.doc.marker, marker, "{action}");
    }
}

#[test]
fn a_marker_moved_again_replaces_the_move_still_waiting() {
    let mut h = block_boss_hole();
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    assert!(h.app.computing_since().is_some());
    // A drag: two more slots while the first computes. Only the last one waits.
    h.app.run_heavy("timeline.roll_to", json!({"position": 2})).unwrap();
    h.app.run_heavy("timeline.roll_to", json!({"position": 3})).unwrap();
    assert_eq!(h.app.deferred_queue.len(), 1, "{:?}", h.app.deferred_queue);
    until_settled(&mut h);
    assert_eq!(marker(&h), None, "where the drag ended: the end of the history");
}

/// The "Computing" toast has a Cancel (#8266): it gives up on a marker move that takes too long, and
/// on the moves waiting behind it, and the design stays as it was.
#[test]
fn cancel_on_the_computing_toast_gives_up_on_the_move() {
    let mut h = block_boss_hole();
    h.app.preferences.operations_panel = false;
    // A move that does not finish, with another waiting behind it.
    let (job, _keep) = crate::deferred::Deferred::never_done("timeline.roll_to", json!({"position": 1}), h.app.session.revision);
    h.app.deferred = Some(job);
    h.app.deferred_queue.push(("timeline.roll_to".into(), json!({"position": 2}), 0));
    h.frames(2);
    let toast = crate::scenario::rect_of("toast:computing").expect("the computing toast");
    let cancel = crate::scenario::handle_at("toast:computing:cancel").expect("its Cancel");
    assert!(toast.contains(cancel), "{cancel:?} in {toast:?}");
    assert!(h.widget("Cancel").is_some(), "Cancel has an accessible name");
    h.step(&json!({"click": {"handle": "toast:computing:cancel"}})).unwrap();
    h.frames(2);
    assert!(h.app.deferred.is_none() && h.app.deferred_queue.is_empty(), "nothing computes or waits");
    assert!(h.app.computing_since().is_none());
    assert!(crate::scenario::rect_of("toast:computing").is_none(), "the toast is gone");
    assert_eq!(marker(&h), None, "the marker stays where it was");
    // And the history moves again afterwards.
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    until_settled(&mut h);
    assert_eq!(marker(&h), Some(1));
}

/// A sketch being edited with three loose lines in it (12 degrees of freedom), and an Auto
/// Constrain started from the ribbon that is held computing until the returned sender is used.
fn auto_constraining() -> (Harness, std::sync::mpsc::Sender<()>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.operations_panel = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    for (a, b) in [([5, 5], [30, 5]), ([40, 8], [40, 25]), ([10, 30], [25, 42])] {
        h.app.run("sketch.line", json!({"points": [a, b]})).unwrap();
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    let (go, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    h.step(&json!({"start": "sketch.auto_constrain"})).unwrap();
    assert!(h.app.auto_constraining(), "it computes beside the window");
    (h, go)
}

/// The constraints and dimensions of the design's only sketch.
fn constraints(h: &Harness) -> usize {
    let id = h.app.session.doc.features.first().map(|f| f.id).unwrap();
    solidcraft_engine::cmd::family_support::read_sketch(&h.app.session.doc, id).unwrap().constraints.len()
}

/// Auto Constrain solves the sketch up to thousands of times: the window goes on meanwhile, with
/// the "Computing" toast and its Cancel, and the sketch being edited is no reason to wait (#40053).
#[test]
fn auto_constrain_computes_off_the_window_thread_and_lands_in_the_open_sketch() {
    let (mut h, go) = auto_constraining();
    h.frames(2);
    assert_eq!(constraints(&h), 0, "the sketch is as it was while it computes");
    assert!(crate::scenario::handle_at("toast:computing:cancel").is_some(), "the toast has a Cancel");
    go.send(()).unwrap();
    until_settled(&mut h);
    // One horizontal and one vertical line, then a dimension for each of the 10 freedoms left.
    assert_eq!(constraints(&h), 12);
    assert!(h.app.session.active_sketch.is_some(), "the sketch stays open");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(constraints(&h), 0, "one step to undo");
}

#[test]
fn cancel_on_the_computing_toast_gives_up_on_auto_constrain() {
    let (mut h, go) = auto_constraining();
    h.frames(2);
    h.step(&json!({"click": {"handle": "toast:computing:cancel"}})).unwrap();
    go.send(()).unwrap();
    until_settled(&mut h);
    assert!(!h.app.auto_constraining());
    assert_eq!(constraints(&h), 0);
    assert!(h.app.session.active_sketch.is_some(), "the sketch stays open");
}

/// Finish Sketch waits for the Auto Constrain it was asked after; Cancel Sketch gives it up.
#[test]
fn leaving_the_sketch_while_auto_constrain_computes() {
    let (mut h, go) = auto_constraining();
    h.app.finish_sketch();
    assert!(h.app.session.active_sketch.is_some(), "Finish waits its turn");
    // For the Auto Constrain, and for the Finish behind it.
    go.send(()).unwrap();
    go.send(()).unwrap();
    until_settled(&mut h);
    assert!(h.app.session.active_sketch.is_none());
    assert_eq!(constraints(&h), 12);

    let (mut h, go) = auto_constraining();
    h.app.cancel_sketch();
    drop(go);
    until_settled(&mut h);
    assert!(h.app.session.active_sketch.is_none() && !h.app.auto_constraining());
    assert!(h.app.session.doc.features.is_empty(), "the new sketch is gone");
    assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
}

/// A feature edit applying has the dialog's own Cancel, so its toast has none.
#[test]
fn the_computing_toast_has_no_cancel_for_what_cannot_be_given_up() {
    let mut h = block_boss_hole();
    assert!(!h.app.can_cancel_computing(), "nothing computes");
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    assert!(h.app.can_cancel_computing(), "a move can be given up");
    until_settled(&mut h);
    assert!(!h.app.can_cancel_computing());
}

#[test]
fn undo_computes_off_the_window_thread() {
    let mut h = block_boss_hole();
    let features = h.app.session.doc.features.len();
    h.app.start("edit.undo");
    assert!(h.app.computing_since().is_some(), "undo computing");
    assert_eq!(h.app.session.doc.features.len(), features, "nothing undone yet");
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features - 1, "the hole undone");
    h.step(&json!({"expect": {"volume": 12500}})).unwrap();
    h.app.start("edit.redo");
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features, "and redone");
}

#[test]
fn a_design_changed_while_a_move_computes_is_computed_again() {
    let mut h = block_boss_hole();
    h.app.run_heavy("timeline.roll_to", json!({"position": 2})).unwrap();
    assert!(h.app.computing_since().is_some());
    // Something else changes the design meanwhile (a command that just runs).
    h.app.run("solid.box", json!({"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"})).unwrap();
    let revision = h.app.session.revision;
    until_settled(&mut h);
    assert!(h.app.session.revision > revision, "the move ran after the change");
    assert_eq!(marker(&h), Some(2));
}

fn sketches_with_later_bodies() -> (Harness, Vec<u64>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut sketches = Vec::new();
    for x in [0, 20] {
        let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        sketches.push(sketch);
        h.app.run("sketch.line", json!({"points": [[x, 0], [x + 10, 0]]})).unwrap();
        h.app.finish_sketch();
        h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    }
    h.app.run("solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    (h, sketches)
}

#[test]
fn palette_plane_finish_waits_behind_another_job_and_opens_the_picker() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let sketch = sketches[0];
    h.app.edit_sketch(sketch);
    let owner = (h.app.session.uid, sketch);
    let (job, _hold) = crate::deferred::Deferred::held("parameters.change");
    let first = job.serial;
    h.app.deferred = Some(job);
    h.app.leave_sketch("sketch.finish", Some(owner));
    assert_eq!(h.app.deferred_queue[0].0, "sketch.finish");
    assert!(h.app.tree.redefine.is_none());

    // Cancelling the job ahead of Finish must keep the queued plane request.
    crate::operations::cancel(&mut h.app, &format!("history:{first}")).unwrap();
    until_settled(&mut h);
    assert!(h.app.session.active_sketch.is_none());
    assert_eq!(h.app.tree.redefine, Some(sketch));
    assert!(h.app.redefine_after_finish.is_none());
}

#[test]
fn palette_plane_finish_does_not_survive_cancellation() {
    for (queued, toast) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut h, sketches) = sketches_with_later_bodies();
        let sketch = sketches[0];
        h.app.edit_sketch(sketch);
        let owner = (h.app.session.uid, sketch);
        let (job, _hold) = crate::deferred::Deferred::held("parameters.change");
        if queued {
            h.app.deferred = Some(job);
        }
        h.app.leave_sketch("sketch.finish", Some(owner));
        let serial = h.app.redefine_after_finish.unwrap().0;
        assert!(h.app.heavy_waiting(serial));
        if toast {
            h.app.cancel_computing();
        } else {
            crate::operations::cancel(&mut h.app, &format!("history:{serial}")).unwrap();
        }
        assert!(h.app.redefine_after_finish.is_none());
        assert_eq!(h.app.session.active_sketch, Some(sketch));
        h.app.cancel_computing();
        h.app.finish_sketch();
        until_settled(&mut h);
        assert!(h.app.session.active_sketch.is_none());
        assert!(h.app.tree.redefine.is_none(), "an ordinary Finish must leave the picker closed");
    }
}

/// #5435: switching editors must not leave a background restore from the first sketch that
/// moves the second editor's marker, or make Finish restore to the first sketch's rollback.
#[test]
fn switching_sketches_keeps_the_original_marker_with_background_rebuilds() {
    for original_marker in [None, Some(4)] {
        for cancel in [false, true] {
            let (mut h, sketches) = sketches_with_later_bodies();
            h.app.run("timeline.roll_to", json!({"position": original_marker})).unwrap();
            let bodies = h.app.session.model.state().bodies.len();
            h.app.edit_sketch(sketches[0]);
            h.app.edit_sketch(sketches[1]);
            until_settled(&mut h);
            assert_eq!(h.app.session.active_sketch, Some(sketches[1]));
            assert_eq!(marker(&h), Some(3), "stay at the sketch being edited");
            if cancel {
                h.app.cancel_sketch();
            } else {
                h.app.finish_sketch();
            }
            until_settled(&mut h);
            assert_eq!(marker(&h), original_marker, "restore the marker from before either edit");
            assert_eq!(h.app.session.model.state().bodies.len(), bodies, "all later bodies return");
        }
    }
}

/// #35580: Edit Feature from its key while a Cancel Sketch is still rebuilding the history waits
/// and says so, rather than opening the editor on the sketch as it was: the sketch's changes stay
/// cancelled.
#[test]
fn an_edit_feature_key_waits_for_a_pending_sketch_cancel() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let curves = h.app.session.doc.sketch(sketches[0]).unwrap().curves.len();
    let last = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_sketch(sketches[0]);
    h.app.run("sketch.line", json!({"points": [[0, 2], [10, 2]]})).unwrap();
    h.app.cancel_sketch();
    assert!(h.app.deferred.is_some());
    h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id: last }];
    h.app.start("timeline.edit");
    assert!(h.app.dialog.is_none(), "no editor opens while the cancel is pending");
    let (text, _, error) = h.app.status.clone().expect("a status line says to wait");
    assert!(error && text == h.app.tr_by_id("ui.edit_in_place_wait"), "{text}");
    until_settled(&mut h);
    assert_eq!(h.app.session.active_sketch, None);
    assert_eq!(h.app.session.doc.sketch(sketches[0]).unwrap().curves.len(), curves, "the cancelled line is gone");
    // the rebuild ends the selection; picking the feature again opens it
    h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id: last }];
    h.app.start("timeline.edit");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.editing).map(|(f, _)| f), Some(last), "once settled, the key edits it");
}

/// #35580: Edit Feature from the History bar (or any caller of `edit_feature`) while a Cancel
/// Sketch is still rebuilding waits too, so the cancelled line never comes back.
#[test]
fn a_history_bar_edit_waits_for_a_pending_sketch_cancel() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let curves = h.app.session.doc.sketch(sketches[0]).unwrap().curves.len();
    let last = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_sketch(sketches[0]);
    h.app.run("sketch.line", json!({"points": [[0, 2], [10, 2]]})).unwrap();
    h.app.cancel_sketch();
    assert!(h.app.deferred.is_some());
    h.app.edit_feature(last);
    assert!(h.app.dialog.is_none(), "no editor opens while the cancel is pending");
    let (text, _, error) = h.app.status.clone().expect("a status line says to wait");
    assert!(error && text == h.app.tr_by_id("ui.edit_in_place_wait"), "{text}");
    until_settled(&mut h);
    assert_eq!(h.app.session.active_sketch, None);
    assert_eq!(h.app.session.doc.sketch(sketches[0]).unwrap().curves.len(), curves, "the cancelled line is gone");
    h.app.edit_feature(last);
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.editing).map(|(f, _)| f), Some(last), "once settled, it edits");
}

#[test]
fn finishing_a_sketch_in_the_background_restores_the_design_and_its_undo_snapshot() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let before = h.app.session.doc.to_json();
    h.app.edit_sketch(sketches[0]);
    h.app.run("sketch.line", json!({"points": [[0, 2], [10, 2]]})).unwrap();
    h.app.finish_sketch();
    assert!(h.app.deferred.is_some());
    until_settled(&mut h);
    assert_eq!(marker(&h), None);
    assert_eq!(h.app.session.active_sketch, None);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.active_sketch, None);
}

#[test]
fn a_pending_sketch_exit_cannot_close_the_next_editor() {
    for cancel in [false, true] {
        let (mut h, sketches) = sketches_with_later_bodies();
        let curves = h.app.session.doc.sketch(sketches[0]).unwrap().curves.len();
        h.app.edit_sketch(sketches[0]);
        h.app.run("sketch.line", json!({"points": [[0, 2], [10, 2]]})).unwrap();
        if cancel {
            h.app.cancel_sketch();
        } else {
            h.app.finish_sketch();
        }
        assert!(h.app.deferred.is_some());
        h.app.edit_sketch(sketches[1]);
        until_settled(&mut h);
        assert_eq!(h.app.session.active_sketch, Some(sketches[1]));
        assert_eq!(marker(&h), Some(3));
        assert_eq!(h.app.session.doc.sketch(sketches[0]).unwrap().curves.len(), curves + usize::from(!cancel));
        h.app.finish_sketch();
        until_settled(&mut h);
        assert_eq!(h.app.session.active_sketch, None);
        assert_eq!(marker(&h), None);
    }
}

#[test]
fn switching_from_a_sketch_to_a_feature_keeps_the_original_marker_with_background_rebuilds() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let feature = h.app.session.doc.features[3].id;
    let bodies = h.app.session.model.state().bodies.len();
    h.app.edit_sketch(sketches[0]);
    h.app.edit_feature(feature);
    until_settled(&mut h);
    assert_eq!(h.app.session.active_sketch, None);
    assert_eq!(marker(&h), Some(3), "stay just before the feature being edited");
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.editing), Some((feature, None)));
    crate::dialogs::cancel(&mut h.app);
    until_settled(&mut h);
    assert_eq!(marker(&h), None);
    assert_eq!(h.app.session.model.state().bodies.len(), bodies, "all later bodies return");
}

#[test]
fn switching_from_a_sketch_to_a_feature_restores_partial_markers_and_sketch_changes() {
    for original_marker in [None, Some(4)] {
        let (mut h, sketches) = sketches_with_later_bodies();
        h.app.run("timeline.roll_to", json!({"position": original_marker})).unwrap();
        let bodies = h.app.session.model.state().bodies.len();
        let feature = h.app.session.doc.features[3].id;
        h.app.edit_sketch(sketches[0]);
        h.app.run("sketch.line", json!({"points": [[0, 2], [10, 2]]})).unwrap();
        h.app.edit_feature(feature);
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        let changed = h.app.session.doc.sketch(sketches[0]).unwrap().clone();
        until_settled(&mut h);
        for _ in 0..500 {
            if h.app.dialog.is_some() {
                break;
            }
            h.frames(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(h.app.dialog.is_some());
        h.app.session.selection = vec![solidcraft_engine::Sel::Axis { name: "X".into(), feature: None }];
        *h.app.session.model.cache.lock().unwrap() = Default::default();
        let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        solidcraft_engine::doc::progress::watch(window.clone(), || crate::dialogs::cancel(&mut h.app));
        assert_eq!(window.features(), (0, 0), "Cancel uses the pinned matching model");
        assert_eq!(marker(&h), original_marker);
        assert_eq!(h.app.session.model.state().bodies.len(), bodies);
        assert_eq!(h.app.session.doc.sketch(sketches[0]).unwrap(), &changed);
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Axis { name: "X".into(), feature: None }]);
    }
}

/// An editor that is still opening when it is cancelled leaves the finished sketch's refresh to
/// run afterwards: the model shows the sketch as finished, not as it was before the edit.
#[test]
fn a_feature_editor_cancelled_while_opening_still_refreshes_the_finished_sketch() {
    for when in ["opening", "open"] {
        let (mut h, sketches) = sketches_with_later_bodies();
        let feature = h.app.session.doc.features[3].id;
        h.app.edit_sketch(sketches[0]);
        h.app.run("sketch.line", json!({"points": [[0, 2], [10, 2]]})).unwrap();
        h.app.edit_feature(feature);
        if when == "open" {
            until_settled(&mut h);
            assert!(h.app.dialog.is_some());
        }
        crate::dialogs::cancel(&mut h.app);
        until_settled(&mut h);
        assert!(h.app.dialog.is_none(), "{when}");
        assert!(!h.app.session.needs_sketch_finish_evaluation(), "{when}: the finished sketch was evaluated");
        let drawn = h.app.session.doc.sketch(sketches[0]).unwrap().curves.len();
        let shown = h.app.session.model.state().sketch(sketches[0]).unwrap().sketch.curves.len();
        assert_eq!(shown, drawn, "{when}: the model shows the line the sketch finished with");
    }
}

#[test]
fn switching_from_a_sketch_to_a_feature_rejects_replaced_or_changed_documents() {
    for action in ["new", "change"] {
        let (mut h, sketches) = sketches_with_later_bodies();
        let feature = h.app.session.doc.features[3].id;
        h.app.edit_sketch(sketches[0]);
        h.app.edit_feature(feature);
        assert!(h.app.computing_since().is_some());
        match action {
            "new" => {
                h.app.run("file.new", json!({})).unwrap();
            }
            "change" => {
                h.app.run("solid.box", json!({"corner": [80, 0, 0], "length": 2, "width": 2, "height": 2})).unwrap();
            }
            _ => assert_eq!(action, "change", "unexpected test action"),
        }
        let current = h.app.session.doc.clone();
        let sketch = h.app.session.active_sketch;
        until_settled(&mut h);
        assert!(h.app.dialog.is_none(), "{action} must not open the obsolete editor");
        assert!(std::sync::Arc::ptr_eq(&current, &h.app.session.doc), "{action} must preserve the current document");
        assert_eq!(h.app.session.active_sketch, sketch);
    }
}

#[test]
fn switching_from_a_sketch_to_a_feature_applies_with_one_undo_and_redo() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let feature = h.app.session.doc.features[3].id;
    let before = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    h.app.edit_sketch(sketches[0]);
    h.app.edit_feature(feature);
    let undo = h.app.session.undo.len();
    until_settled(&mut h);
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:ui.length"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"12 mm"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    for _ in 0..500 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.app.dialog.is_none(), "the edit must finish");
    assert_eq!(marker(&h), None);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let after = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((after - before - 200.0).abs() < 0.001);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(marker(&h), None);
    let restored = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((restored - before).abs() < 0.001);
    h.app.run("edit.redo", json!({})).unwrap();
    let redone = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((redone - after).abs() < 0.001);
}

#[test]
fn switching_from_a_sketch_to_a_feature_preserves_the_marker_through_cancel_and_superseding_editors() {
    for next in ["cancel", "escape", "sketch", "feature", "tab", "tab_back_pending"] {
        let (mut h, sketches) = sketches_with_later_bodies();
        let feature = h.app.session.doc.features[3].id;
        h.app.edit_sketch(sketches[0]);
        h.app.edit_feature(feature);
        match next {
            "cancel" => crate::dialogs::cancel(&mut h.app),
            "escape" => {
                h.step(&json!({"key":"Escape"})).unwrap();
            }
            "sketch" => {
                h.app.edit_sketch(sketches[1]);
                h.app.finish_sketch();
            }
            "feature" => {
                h.app.edit_feature(feature);
                until_settled(&mut h);
                crate::dialogs::cancel(&mut h.app);
            }
            _ => {
                let other = solidcraft_engine_app::session_new(Default::default());
                crate::documents::open_tab(&mut h.app, other).unwrap();
                if next == "tab" {
                    h.frames(10);
                }
                assert!(h.app.session.doc.features.is_empty());
                crate::documents::switch(&mut h.app, 0);
            }
        }
        until_settled(&mut h);
        assert!(h.app.dialog.is_none(), "{next} must leave no feature editor");
        assert_eq!(marker(&h), None, "{next} must restore the original marker");
        assert_eq!(h.app.session.model.state().bodies.len(), 3);
    }
}

#[test]
fn switching_from_a_sketch_to_a_feature_defers_a_new_command_until_restoration() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let feature = h.app.session.doc.features[3].id;
    let count = h.app.session.doc.features.len();
    h.app.edit_sketch(sketches[0]);
    h.app.edit_feature(feature);
    h.app.start("solid.box");
    assert!(h.app.dialog.is_none(), "the next dialog waits for the matching model");
    until_settled(&mut h);
    assert_eq!(marker(&h), None);
    assert_eq!(h.app.dialog.as_ref().unwrap().editing, None);
    let undo = h.app.session.undo.len();
    // Wait for the box's preview and its automatic operation, as a person does: the window's
    // height changes while the preview computes, and again when the operation turns to Join
    // (Target Bodies come with it), and a click aimed at OK a frame earlier can miss it.
    for _ in 0..3000 {
        if !h.app.preview.busy && h.app.applying.is_none() && !h.app.dialog.as_ref().is_some_and(|d| d.op_auto.pending) {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    for _ in 0..500 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.app.dialog.is_none());
    assert_eq!(marker(&h), None);
    assert_eq!(h.app.session.doc.features.len(), count + 1);
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn starting_forms_waits_for_the_sketch_to_restore_its_history() {
    let (mut h, sketches) = sketches_with_later_bodies();
    h.app.edit_sketch(sketches[0]);
    until_settled(&mut h);
    assert_eq!(h.app.session.active_sketch, Some(sketches[0]));
    assert!(marker(&h).is_some());
    h.app.start("form.prototype.create");
    assert!(h.app.session.forms_prototype.is_none(), "the Form waits for the sketch to finish");
    assert_eq!(h.app.start_after_roll.as_ref().map(|(id, _)| id.as_str()), Some("form.prototype.create"));
    until_settled(&mut h);
    assert!(h.app.session.active_sketch.is_none());
    assert!(h.app.session.forms_prototype.is_some());
    assert_eq!(marker(&h), None);
}

#[test]
fn switching_from_a_sketch_to_a_feature_defers_press_pull_with_its_pick_contract() {
    let (mut h, sketches) = sketches_with_later_bodies();
    let feature = h.app.session.doc.features[3].id;
    h.app.edit_sketch(sketches[0]);
    h.app.edit_feature(feature);
    h.app.session.selection.clear();
    h.app.start("solid.press_pull");
    assert!(h.app.dialog.is_none());
    until_settled(&mut h);
    assert_eq!(marker(&h), None);
    let dialog = h.app.dialog.as_ref().unwrap();
    assert!(dialog.press_pull);
    let picks = dialog.inputs[0].accept;
    assert_ne!(picks & crate::selection::FACES, 0);
    assert_ne!(picks & crate::selection::EDGES, 0);
}

/// A control request for the app, and where its reply lands.
fn ask(tx: &std::sync::mpsc::Sender<crate::ControlRequest>, method: &str, params: serde_json::Value) -> std::sync::mpsc::Receiver<serde_json::Value> {
    let (req, reply) = crate::ControlRequest::new(method, params);
    tx.send(req).unwrap();
    reply
}

/// The block with its boss and hole, driven over the control channel.
fn agent_harness() -> (Harness, std::sync::mpsc::Sender<crate::ControlRequest>) {
    let mut h = block_boss_hole();
    h.app.preferences.agent_off_thread = true;
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    (h, tx)
}

/// Frames until `reply` lands (a few seconds at most).
fn reply_to(h: &mut Harness, reply: &std::sync::mpsc::Receiver<serde_json::Value>) -> serde_json::Value {
    for _ in 0..500 {
        if let Ok(v) = reply.try_recv() {
            return v;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no reply");
}

fn second_hole() -> serde_json::Value {
    json!({"command": "solid.cylinder", "params": {"base": [50, 10, -1], "axis": [0, 0, 1], "radius": 3, "height": 20, "operation": "cut"}})
}

/// While an agent's batch computes, the chip says which step it is on, of how many, and that
/// step's command (`2/3 · Cylinder`); a single command shows just its name. The chip is what
/// shows with the operations panel off.
#[test]
fn a_computing_batch_says_its_step() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.operations_panel = false;
    let hole = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 10, -1], "axis": [0, 0, 1], "radius": 3, "height": 20, "operation": "cut"}});
    let batch = ask(&tx, "engine.batch", json!({"commands": [hole(50.0), hole(30.0), hole(70.0)]}));
    h.frames(1);
    let (_, label) = h.app.agent_computing().expect("the batch computes");
    let (step, command) = label.split_once(" · ").expect(&label);
    assert!(["1/3", "2/3", "3/3"].contains(&step), "{label}");
    assert!(!command.is_empty() && !command.contains('.'), "the toolbar's name, not the id: {label}");
    // Centred on the navigation bar and above it, clear of the window's own toasts.
    let chip = crate::scenario::rect_of("agent:chip").expect("the chip is drawn");
    let nav = h.app.viewport.layout.as_ref().expect("laid out").navigation;
    assert!((chip.center().x - nav.center().x).abs() < 1.0 && chip.bottom() < nav.top(), "{chip:?} not centred above {nav:?}");
    for toast in ["toast", "toast:computing"].into_iter().filter_map(crate::scenario::rect_of) {
        assert!(!chip.intersects(toast), "{chip:?} over {toast:?}");
    }
    assert_eq!(reply_to(&mut h, &batch)["ok"], true);
    let single = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    if let Some((_, label)) = h.app.agent_computing() {
        assert!(!label.contains('/'), "{label}");
    }
    assert_eq!(reply_to(&mut h, &single)["ok"], true);
}

/// #1989: an agent's design change computes off the window thread. The window keeps answering
/// (`ui.*`, inspection) while it computes and shows which command it is; the agent's next
/// design change waits its turn; each lands as its own undo step with its usual reply.
#[test]
fn an_agent_design_change_computes_off_the_window_thread() {
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let undo = h.app.session.undo.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    let view = ask(&tx, "ui.inspect", json!({}));
    let inspect = ask(&tx, "document.inspect", json!({}));
    let boss = ask(
        &tx,
        "engine.execute",
        json!({"command": "solid.box", "params": {"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"}}),
    );
    h.frames(1);
    assert!(h.app.agent_computing().is_some_and(|(_, label)| !label.is_empty()), "the window says the agent's command computes");
    assert!(view.try_recv().is_ok_and(|v| v["ok"] == true), "ui.* answered while it computes");
    assert!(boss.try_recv().is_err(), "the next design change waits its turn");
    assert_eq!(h.app.session.doc.features.len(), features, "nothing applied yet");
    // The inspection reads a copy of the design as it was when asked, off the window thread.
    let seen = reply_to(&mut h, &inspect);
    assert_eq!(seen["result"]["timeline"].as_array().map(Vec::len), Some(features), "the design as it was: {seen}");
    let r = reply_to(&mut h, &hole);
    assert_eq!(r["ok"], true, "{r}");
    let r = reply_to(&mut h, &boss);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 2);
    assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step each");
    assert!(h.app.agent_computing().is_none());
    // In the order they were asked for: undo takes the boss, the hole stays.
    h.app.run("edit.undo", json!({})).unwrap();
    let holes = std::f64::consts::PI * (4.0 * 15.0 + 9.0 * 10.0);
    let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - (12500.0 - holes)).abs() < 1.0, "{v}");
}

/// A continuous member keeps the worker's sweep instead of computing it again on the window thread.
#[test]
fn an_agent_continuous_frame_member_reuses_the_worker_result() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Chassis"})).unwrap();
    let mut lines = Vec::new();
    for (command, params) in [
        ("sketch.line", json!({"points": [[100, -200], [100, 0]]})),
        ("sketch.arc.three_point", json!({"start": [100, 0], "through": [100.0 / 2f64.sqrt(), 100.0 / 2f64.sqrt()], "end": [0, 100]})),
        ("sketch.line", json!({"points": [[0, 100], [-300, 100]]})),
    ] {
        let result = h.app.run(command, params).unwrap();
        lines.extend(result["created"]["curves"].as_array().unwrap().iter().cloned());
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let member = ask(
        &tx,
        "engine.execute",
        json!({"command": "frame.member", "params": {
            "sketch": "Chassis", "lines": lines, "continuous": true,
            "profile": {"kind": "round_tube", "diameter": 20, "wall": 2}, "body_name": "Hoop"
        }}),
    );
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert!(view.try_recv().is_ok_and(|r| r["ok"] == true), "the window answers meanwhile");
    if h.app.agent_computing().is_some() {
        assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
    }
    let reply = reply_to(&mut h, &member);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(h.app.session.doc.features.len(), before.features.len() + 1);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.model.last_recomputed, 0, "the window reuses the computed member");
    assert_eq!(h.app.session.model.state().bodies.len(), 1);
    assert_eq!(h.app.session.model.state().bodies[0].name, "Hoop");
}

/// A person's edit while the agent's command computes goes first; the agent's command is
/// computed again for the design as it is and lands after it, never in between.
#[test]
fn a_persons_edit_meanwhile_goes_first_and_the_agents_lands_after() {
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let asked_at = h.app.session.design_revision();
    let hole = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    h.app.run("solid.box", json!({"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"})).unwrap();
    let theirs = h.app.session.design_revision();
    let r = reply_to(&mut h, &hole);
    assert_eq!(r["ok"], true, "{r}");
    // The reply says it ran on the design with the person's edit in it (#41617).
    assert!(theirs > asked_at);
    assert_eq!(r["revisions"], json!({"before": theirs, "after": h.app.session.design_revision()}), "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 2, "both kept");
    // Undo takes the agent's hole first: it came last.
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.features.len(), features + 1);
    let boss = 12500.0 + 125.0 - std::f64::consts::PI * 4.0 * 15.0;
    let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - boss).abs() < 1.0, "the person's boss stays: {v}");
}

/// A design replaced while the agent's command computes (another tab, a new design) is not
/// where it lands: it is refused, saying so, and nothing is applied.
#[test]
fn an_agent_command_is_refused_when_its_design_was_replaced() {
    let (mut h, tx) = agent_harness();
    let hole = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    h.app.run("file.new", json!({})).unwrap();
    let r = reply_to(&mut h, &hole);
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().is_some_and(|e| e.contains("replaced") && e.contains("nothing was applied")), "{r}");
    assert!(h.app.session.doc.features.is_empty(), "nothing went into the new design");
}

/// The tab of a design whose command is still computing closes: the requests behind it are for
/// the design shown now, and don't wait for a computation that may take minutes. The worker is
/// held open here by an agent command that never finishes on this frame's clock: it is refused
/// on the next frame, whether or not its result has come in.
#[test]
fn an_agent_command_for_a_closed_design_is_refused_at_once_and_holds_up_nothing() {
    let (mut h, tx) = agent_harness();
    let hole = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    crate::documents::close(&mut h.app, 0, true);
    h.frames(1);
    let r = hole.try_recv().expect("refused on the next frame");
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().is_some_and(|e| e.contains("replaced")), "{r}");
    assert!(h.app.agent_computing().is_none());
    let next = ask(&tx, "engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
    assert_eq!(reply_to(&mut h, &next)["ok"], true);
    assert_eq!(h.app.session.doc.features.len(), 1, "only the new design's box");
}

/// A history command of a design closed while it computes (the last tab: a blank design takes its
/// place), and those waiting behind it, go with it: the new design starts with nothing computing,
/// its Extrude from a finished sketch doesn't wait for them, and their late result is dropped.
#[test]
fn a_design_closed_while_its_history_computes_holds_up_nothing() {
    let mut h = block_boss_hole();
    let (job, late) = crate::deferred::Deferred::never_done("timeline.roll_to", json!({"position": 1}), h.app.session.revision);
    h.app.deferred = Some(job);
    h.app.deferred_queue.push(("timeline.roll_to".into(), json!({"position": 2}), 0));
    h.app.start_after_roll = Some(("solid.extrude".into(), Some(1)));
    crate::documents::close(&mut h.app, 0, true);
    assert!(h.app.computing_since().is_none(), "the blank design has nothing computing");
    assert!(h.app.deferred.is_none() && h.app.deferred_queue.is_empty() && h.app.start_after_roll.is_none());
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.app.start("solid.extrude");
    assert!(h.app.start_after_roll.is_none(), "the extrude waits for nothing");
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
    assert!(late.send(None).is_err(), "nobody is left to take the closed design's result");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
}

/// Closing a design or replacing it stops the kernel work still computing for it; showing another
/// tab doesn't, since that design is still there to come back to.
#[test]
fn closing_a_design_stops_what_it_has_computing_and_a_tab_switch_does_not() {
    let mut h = block_boss_hole();
    let first = h.app.session.stop_token();
    let copy = h.app.session.ahead();
    crate::documents::new_tab(&mut h.app);
    assert!(!first.is_stopped(), "only another tab shown");
    let second = h.app.session.stop_token();
    assert!(!second.is_stopped());
    crate::documents::close(&mut h.app, 0, true);
    assert!(first.is_stopped(), "the first design closed");
    assert!(!second.is_stopped(), "this design goes on");
    assert!(
        copy.replies(&[("solid.box".to_string(), json!({"length": 1, "width": 1, "height": 1}))]).iter().all(Result::is_err),
        "its job gets nowhere"
    );
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    assert!(second.is_stopped(), "replaced in its tab");
    assert!(!h.app.session.stop_token().is_stopped());
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    crate::documents::close(&mut h.app, 0, true);
    assert!(!h.app.session.stop_token().is_stopped(), "the blank design that took the last tab's place");
}

/// #37271: every tab opened from a sample is a design of its own. Closing one stops its own work
/// only, so the sample opened again still rebuilds off the window thread after a sketch edit, as
/// does a second tab of it left open.
#[test]
fn a_sample_opened_again_after_its_tab_closed_rebuilds_after_a_sketch_edit() {
    let mut h = Harness::new();
    // The start page builds the sample on its own thread, then opens it.
    crate::home::open_sample(&mut h.app, 0);
    for _ in 0..3000 {
        if !h.app.home.open {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.app.session.doc.name, "Sample Plate");
    let (first, first_uid) = (h.app.session.stop_token(), h.app.session.uid);
    crate::home::open_sample(&mut h.app, 0);
    let second = h.app.session.stop_token();
    assert_eq!(h.app.docs.count(), 2);
    assert_ne!(h.app.session.uid, first_uid, "two designs");
    crate::documents::close(&mut h.app, 0, true);
    assert!(first.is_stopped(), "the closed tab's own work");
    assert!(!second.is_stopped(), "the other tab goes on");
    crate::documents::close(&mut h.app, 0, true);
    crate::home::open_sample(&mut h.app, 0);
    assert!(!h.app.session.stop_token().is_stopped(), "opened again");

    let holes = h.app.session.doc.features.iter().find(|f| f.name == "Holes").unwrap().id;
    h.app.edit_sketch(holes);
    h.app.run("sketch.move_point", json!({"point": "c1.center", "to": [14, 25]})).unwrap();
    h.app.run("sketch.move_point", json!({"point": "c2.center", "to": [66, 25]})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.finish_sketch();
    assert!(h.app.computing_since().is_some(), "the features after the sketch compute off the window thread");
    until_settled(&mut h);
    // `until_settled` gives up after a while: the sketch is finished and nothing computes.
    assert!(h.app.computing_since().is_none(), "the rebuild ended");
    assert_eq!((h.app.session.active_sketch, marker(&h)), (None, None), "the sketch is finished and the history is at its end");
    let failed: Vec<_> = h.app.session.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
    assert!(failed.is_empty(), "{failed:?}");
    assert!(!h.app.session.model.is_stale());
}

/// A design's history command stays with its tab: another tab doesn't wait for it and doesn't get
/// its result, even once it is in. Shown again, the design picks it up.
#[test]
fn a_history_command_stays_with_its_tab() {
    let mut h = block_boss_hole();
    let (job, done) = crate::deferred::Deferred::never_done("timeline.roll_to", json!({"position": 1}), h.app.session.revision);
    h.app.deferred = Some(job);
    h.app.deferred_queue.push(("timeline.roll_to".into(), json!({"position": 2}), 0));

    crate::documents::new_tab(&mut h.app);
    assert_eq!(h.app.docs.active, 1);
    assert!(h.app.computing_since().is_none(), "the new tab has nothing computing");
    assert!(h.app.deferred.is_none() && h.app.deferred_queue.is_empty());
    // The other design's command finishes while this one is shown: nothing lands here.
    done.send(None).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run_heavy("timeline.roll_to", json!({"position": 0})).unwrap();
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), 1, "this tab's box and nothing else");
    assert_eq!(marker(&h), Some(0), "this tab's own marker move ran at once");

    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.deferred_queue.len(), 1, "the first tab's command and the one behind it came back with it");
    assert!(h.app.computing_since().is_some());
    until_settled(&mut h);
    assert_eq!(marker(&h), Some(2), "they ran on the design they were asked for");
}

/// Stop answers the agent at once, applies nothing, and lets the requests behind it go on.
#[test]
fn stopping_an_agent_command_applies_nothing_and_goes_on() {
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    let boss = ask(
        &tx,
        "engine.execute",
        json!({"command": "solid.box", "params": {"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"}}),
    );
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    h.app.stop_agent_command();
    let r = hole.try_recv().expect("answered at once");
    assert!(r["ok"] == false && r["stopped"] == true, "{r}");
    let r = reply_to(&mut h, &boss);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 1, "only the boss");
}

/// A control request for the app, where its reply lands, and its ticket (what its connection
/// cancels with `control.cancel`).
fn ask_ticket(
    tx: &std::sync::mpsc::Sender<crate::ControlRequest>,
    method: &str,
    params: serde_json::Value,
) -> (std::sync::mpsc::Receiver<serde_json::Value>, std::sync::Arc<crate::control_job::Ticket>) {
    let (req, reply) = crate::ControlRequest::new(method, params);
    let ticket = req.ticket.clone();
    tx.send(req).unwrap();
    (reply, ticket)
}

fn boss_step() -> serde_json::Value {
    json!({"command": "solid.box", "params": {"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"}})
}

/// #1989: the agent cancels its design change while it computes off the window thread
/// (`control.cancel`): stopped as Stop stops it, nothing applied, its worker told to stop, and
/// the requests behind it go on.
#[test]
fn cancelling_an_agent_command_while_it_computes_applies_nothing() {
    use crate::control_job::Cancel;
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let undo = h.app.session.undo.len();
    let (hole, ticket) = ask_ticket(&tx, "engine.execute", second_hole());
    let boss = ask(&tx, "engine.execute", boss_step());
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    assert_eq!(ticket.cancel(), Cancel::Stopped { writes_file: false });
    assert_eq!(ticket.cancel(), Cancel::Already, "once");
    let r = reply_to(&mut h, &hole);
    assert!(r["ok"] == false && r["stopped"] == true, "{r}");
    assert!(r["error"].as_str().is_some_and(|e| e.contains("control.cancel") && e.contains("nothing was applied")), "{r}");
    let r = reply_to(&mut h, &boss);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 1, "only the boss");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(h.app.agent_computing().is_none());
}

/// A request still waiting its turn behind one that computes is removed when its client cancels
/// it: answered as cancelled, never run. One that already ran can't be cancelled.
#[test]
fn a_queued_agent_request_cancelled_never_runs() {
    use crate::control_job::Cancel;
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    let (boss, ticket) = ask_ticket(&tx, "engine.execute", boss_step());
    h.frames(1);
    assert!(h.app.agent_computing().is_some() && boss.try_recv().is_err(), "the boss waits its turn");
    assert_eq!(ticket.cancel(), Cancel::Removed);
    let r = reply_to(&mut h, &hole);
    assert_eq!(r["ok"], true, "{r}");
    let r = reply_to(&mut h, &boss);
    assert!(r["ok"] == false && r["cancelled"] == true, "{r}");
    assert!(r["error"].as_str().is_some_and(|e| e.starts_with("cancelled:") && e.contains("nothing was applied")), "{r}");
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features + 1, "only the hole");
    // With the preference off it runs on the window thread at once: done, it can't be cancelled.
    h.app.preferences.agent_off_thread = false;
    let (boss, ticket) = ask_ticket(&tx, "engine.execute", boss_step());
    h.frames(1);
    assert!(boss.try_recv().is_ok_and(|r| r["ok"] == true));
    assert_eq!(ticket.cancel(), Cancel::Running);
    assert_eq!(h.app.session.doc.features.len(), features + 2);
}

/// With the agent cursor shown, a design change the pointer acts out can be cancelled until it
/// runs: nothing applied, and the pointer is free for the next request.
#[test]
fn cancelling_a_design_change_the_agent_cursor_acts_out_applies_nothing() {
    use crate::control_job::Cancel;
    let (mut h, tx) = agent_harness();
    h.app.ui.agent_cursor.show = true;
    h.frames(2);
    let features = h.app.session.doc.features.len();
    let (hole, ticket) = ask_ticket(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent.busy(), "the pointer acts it out");
    assert_eq!(ticket.cancel(), Cancel::Stopped { writes_file: false });
    let r = reply_to(&mut h, &hole);
    assert!(r["ok"] == false && r["stopped"] == true, "{r}");
    assert!(!h.app.agent.busy());
    let boss = ask(&tx, "engine.execute", boss_step());
    let r = reply_to(&mut h, &boss);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 1, "only the boss");
}

/// A batch computes off the window thread too, with the reply a batch run here gives.
#[test]
fn an_agent_batch_computes_off_the_window_thread() {
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let steps = json!({"commands": [second_hole(), {"command": "solid.box", "params": {"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"}}]});
    let batch = ask(&tx, "engine.batch", steps);
    h.frames(1);
    assert!(h.app.agent_computing().is_some(), "computing");
    assert_eq!(h.app.session.doc.features.len(), features);
    let r = reply_to(&mut h, &batch);
    assert_eq!((&r["ok"], &r["result"]["completed"], &r["result"]["undone"]), (&json!(true), &json!(2), &json!(0)), "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 2);
}

/// An export changes nothing in the design: it runs on a copy and answers from there, the file
/// written; a design change asked for meanwhile does not wait for it.
#[test]
fn an_agent_export_runs_on_a_copy() {
    let (mut h, tx) = agent_harness();
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-agent-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.stl").to_string_lossy().to_string();
    let export = ask(&tx, "engine.execute", json!({"command": "file.export", "params": {"path": path}}));
    let r = reply_to(&mut h, &export);
    assert_eq!(r["ok"], true, "{r}");
    assert!(std::fs::metadata(&path).is_ok_and(|m| m.len() > 0), "written");
    assert!(h.app.session.log.iter().any(|l| l.contains("Export")), "echoed as when it runs here: {:?}", h.app.session.log);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_agent_cope_computes_ahead_and_its_template_export_reads_a_copy() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, points, diameter) in [("Rail", json!([[0, 0], [200, 0]]), 40), ("Mate", json!([[0, -150], [0, 150]]), 60)] {
        let sketch = format!("{name} path");
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY", "name":sketch})),
            ("sketch.line", json!({"points":points, "ids":["l1"], "infer":false})),
            ("sketch.finish", json!({})),
            ("frame.member", json!({"sketch":sketch, "profile":{"kind":"round_tube", "diameter":diameter, "wall":2}, "body_name":name})),
        ] {
            h.app.run(command, params).unwrap();
        }
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let cope = ask(&tx, "engine.execute", json!({"command":"frame.cope", "params":{"member":"Rail", "tools":["Mate"], "end":"start"}}));
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert!(view.try_recv().is_ok_and(|r| r["ok"] == true), "the window answers meanwhile");
    // The worker may already have finished; while it computes, the design is untouched.
    if h.app.agent_computing().is_some() {
        assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
    }
    let reply = reply_to(&mut h, &cope);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(h.app.session.doc.features.len(), before.features.len() + 1);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.model.last_recomputed, 0, "the window reuses the computed cut");

    let treated = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let path = h.dir.join("rail-start.dxf");
    let export = ask(
        &tx,
        "engine.execute",
        json!({"command":"frame.export_cope_dxf", "params":{"member":"Rail", "end":"start", "tolerance":0.05, "path":path}}),
    );
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    // The worker may already have finished; while it reads its copy, no design change waits on it.
    if !h.app.control_answering.is_empty() {
        assert!(h.app.agent_computing().is_none(), "export holds no design-change slot");
    }
    assert!(view.try_recv().is_ok_and(|r| r["ok"] == true));
    let reply = reply_to(&mut h, &export);
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(path.is_file());
    assert!(std::sync::Arc::ptr_eq(&treated, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
}

/// An agent's `parts.insert` is computed ahead on a copy like its other design changes: building
/// the part and finding the holes it is seated on took the window thread minutes on a large
/// assembly. The part is the one the command makes when it runs here, as one undo step.
#[test]
fn an_agent_part_insert_computes_ahead() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 30, "height": 10})).unwrap();
    for x in [15, 45] {
        h.app.run("solid.hole", json!({"position": [x, 15, 10], "diameter": 6.4})).unwrap();
    }
    let params = json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [[18.2, 15, 10], [48.2, 15, 10]]});
    let mut here = h.app.session.scratch();
    let expected = here.execute("parts.insert", &params).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let insert = ask(&tx, "engine.execute", json!({"command": "parts.insert", "params": params}));
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert!(view.try_recv().is_ok_and(|r| r["ok"] == true), "the window answers meanwhile");
    // The worker may already have finished; while it computes, the design is untouched.
    if h.app.agent_computing().is_some() {
        assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
    }
    let reply = reply_to(&mut h, &insert);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(expected["joints"].as_array().map(Vec::len), Some(2), "{expected}");
    assert_eq!(h.app.session.doc.to_json(), here.doc.to_json());
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

/// #4604: measuring the whole design (an inspection measures every body) reads a copy off the
/// window thread, preference or not: on a large assembly it took a minute, the window answered
/// nothing meanwhile and was closed as not responding. The window answers `ui.*` while it
/// measures, and the measure comes back as when it runs here.
#[test]
fn a_measure_reads_a_copy_off_the_window_thread_preference_or_not() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.agent_off_thread = false;
    let here = h.app.run("inspect.measure", json!({})).unwrap();
    let log = h.app.session.log.len();
    let measure = ask(&tx, "engine.execute", json!({"command": "inspect.measure", "params": {}}));
    let inspect = ask(&tx, "document.inspect", json!({"measure": true}));
    let command = ask(&tx, "command", json!({"command": "document.inspect", "params": {"measure": true}}));
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert!(view.try_recv().is_ok_and(|v| v["ok"] == true), "ui.* answered meanwhile");
    assert_eq!(h.app.control_answering.len(), 3, "all three read a copy");
    let r = reply_to(&mut h, &measure);
    assert_eq!(r["result"]["total"], here["total"], "{r}");
    for reply in [inspect, command] {
        let r = reply_to(&mut h, &reply);
        assert_eq!(r["ok"], true, "{r}");
        assert!(r["result"]["timeline"].is_array(), "{r}");
    }
    assert!(h.app.control_answering.is_empty());
    assert_eq!(h.app.session.log.len(), log, "a reading leaves no echo: {:?}", h.app.session.log);
}

/// #9624: an inspection read on a copy reports the design's undo and redo counts and its file,
/// as one run here does; the copy has no history and no file, and it said undo 0, redo 0, path
/// none, so an agent could not tell how far to roll back a failed batch.
#[test]
fn an_inspection_on_a_copy_reports_the_history_and_the_file() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let inspect = |h: &mut Harness| {
        let reply = ask(&tx, "document.inspect", json!({}));
        h.frames(1);
        assert_eq!(h.app.control_answering.len(), 1, "read a copy");
        let r = reply_to(h, &reply);
        assert_eq!(r["ok"], true, "{r}");
        let here = h.app.run("document.inspect", json!({})).unwrap();
        for key in ["undo", "redo", "path"] {
            assert_eq!(r["result"][key], here[key], "{key}: {r}");
        }
        (r["result"]["undo"].clone(), r["result"]["redo"].clone(), r["result"]["path"].clone())
    };
    for corner in [[0, 0, 0], [20, 0, 0]] {
        h.app.run("solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 10})).unwrap();
    }
    assert_eq!(inspect(&mut h), (json!(2), json!(0), json!(null)));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(inspect(&mut h), (json!(1), json!(1), json!(null)));
    let path = h.dir.join("boxes.solidcraft");
    h.app.run("file.save_as", json!({"path": path})).unwrap();
    let (undo, redo, saved) = inspect(&mut h);
    assert_eq!((undo, redo), (json!(1), json!(1)));
    assert_eq!(saved, json!(h.app.session.path), "the file it was saved to");
    assert!(saved.as_str().is_some_and(|p| p.ends_with("boxes.solidcraft")), "{saved}");
}

/// A reading on a copy keeps the request's own `param_check` (#9184), as one run here does: its
/// reply says the level, and a word that is no level is refused.
#[test]
fn a_reading_on_a_copy_keeps_the_requests_param_check() {
    let (mut h, tx) = agent_harness();
    let measure = ask(&tx, "engine.execute", json!({"command": "inspect.measure", "params": {}, "param_check": "strict"}));
    h.frames(1);
    assert_eq!(h.app.control_answering.len(), 1, "read a copy");
    let r = reply_to(&mut h, &measure);
    assert_eq!((&r["ok"], &r["param_check"]), (&json!(true), &json!("strict")), "{r}");
    let loud = ask(&tx, "engine.execute", json!({"command": "inspect.measure", "params": {}, "param_check": "loud"}));
    let r = reply_to(&mut h, &loud);
    assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains("`param_check` must be off, warn or strict")), "{r}");
    // A design change computed ahead off the window thread runs here at the request's level.
    let features = h.app.session.doc.features.len();
    let misspelt = |level: &str| {
        let mut call = second_hole();
        call["params"]["operaton"] = json!("cut");
        call["param_check"] = json!(level);
        call
    };
    let strict = ask(&tx, "engine.execute", misspelt("strict"));
    h.frames(1);
    assert!(h.app.agent_computing().is_some(), "computed ahead off the window thread");
    let r = reply_to(&mut h, &strict);
    assert_eq!((&r["ok"], &r["param_check"]), (&json!(false), &json!("strict")), "{r}");
    assert_eq!(h.app.session.doc.features.len(), features, "refused unrun");
    let warn = ask(&tx, "engine.execute", misspelt("warn"));
    let r = reply_to(&mut h, &warn);
    assert_eq!(
        (&r["param_check"], &r["result"]["param_warnings"]),
        (&json!("warn"), &json!(["unknown key `operaton`; did you mean `operation`?"])),
        "{r}"
    );
    assert_eq!(h.app.session.param_check, solidcraft_engine::schema::ParamCheck::Off, "the app's own level again");
}

/// A clearance or interference check of every pair of bodies reads a copy off the window thread
/// too: on an assembly of 150 bodies it computed for minutes with the window not responding. The
/// answers are the ones running it here gives.
#[test]
fn a_clearance_check_reads_a_copy_off_the_window_thread() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.agent_off_thread = false;
    // The answers but their timing.
    let untimed = |mut v: serde_json::Value| {
        if let Some(o) = v.as_object_mut() {
            o.remove("ms");
            o.remove("elapsed_ms");
        }
        v
    };
    let clearance_here = untimed(h.app.run("inspect.clearance", json!({})).unwrap());
    let interference_here = untimed(h.app.run("inspect.interference", json!({})).unwrap());
    let clearance = ask(&tx, "engine.execute", json!({"command": "inspect.clearance", "params": {}}));
    let interference = ask(&tx, "engine.execute", json!({"command": "inspect.interference", "params": {}}));
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert!(view.try_recv().is_ok_and(|v| v["ok"] == true), "ui.* answered meanwhile");
    assert_eq!(h.app.control_answering.len(), 2, "both read a copy");
    let r = reply_to(&mut h, &clearance);
    assert_eq!(untimed(r["result"].clone()), clearance_here, "{r}");
    let r = reply_to(&mut h, &interference);
    assert_eq!(untimed(r["result"].clone()), interference_here, "{r}");
    assert!(h.app.control_answering.is_empty());
}

/// A parameter sweep rebuilds the design once per value, and a machinability check compares every
/// face of a body with the others: both read a copy, with the answers they give here.
#[test]
fn a_parameter_sweep_and_a_machinability_check_read_a_copy_off_the_window_thread() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.agent_off_thread = false;
    h.app.run("parameters.add", json!({"name": "tall", "expression": "5 mm"})).unwrap();
    h.app
        .run("solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": "tall", "operation": "new", "body_name": "Tall"}))
        .unwrap();
    // The answers but their timing.
    fn untimed(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(o) => {
                for key in ["ms", "elapsed_ms", "slowest_ms"] {
                    o.remove(key);
                }
                o.values_mut().for_each(untimed);
            }
            serde_json::Value::Array(list) => list.iter_mut().for_each(untimed),
            _ => {}
        }
    }
    let asked = [("inspect.parameter_sweep", json!({"parameter": "tall", "values": [4, "8 mm", 0]})), ("inspect.machinability", json!({}))];
    let doc = h.app.session.doc.clone();
    let mut here: Vec<_> = asked.iter().map(|(id, p)| h.app.run(id, p.clone()).unwrap()).collect();
    here.iter_mut().for_each(untimed);
    let replies: Vec<_> = asked.iter().map(|(id, p)| ask(&tx, "engine.execute", json!({"command": id, "params": p}))).collect();
    h.frames(1);
    assert_eq!(h.app.control_answering.len(), 2, "both read a copy");
    for (reply, here) in replies.iter().zip(&here) {
        let r = reply_to(&mut h, reply);
        let mut there = r["result"].clone();
        untimed(&mut there);
        assert_eq!(&there, here, "{r}");
    }
    assert!(h.app.control_answering.is_empty());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &doc), "the design is left as it was");
}

/// Prints how long the window draws nothing while an agent sweeps a parameter of a plate with
/// many holes, and while it checks the plate's machinability: the longest frame until the reply.
/// Run with `--ignored --nocapture` in a `profiling` build.
#[test]
#[ignore = "a measure, not a check"]
fn bench_the_window_during_an_agents_sweep() {
    for n in [6, 12] {
        let (mut h, tx) = agent_harness();
        let size = 10 * n + 10;
        h.app.run("parameters.add", json!({"name": "tall", "expression": "5 mm"})).unwrap();
        h.app
            .run(
                "solid.box",
                json!({"corner": [100, 0, 0], "length": size, "width": size, "height": "tall", "operation": "new", "body_name": "Plate"}),
            )
            .unwrap();
        h.app
            .run("solid.cylinder", json!({"base": [110, 10, -5], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut", "name": "Bore"}))
            .unwrap();
        h.app
            .run(
                "solid.pattern.rectangular",
                json!({"features": ["Bore"], "dir1": [1, 0, 0], "count1": n, "spacing1": 10, "dir2": [0, 1, 0], "count2": n, "spacing2": 10}),
            )
            .unwrap();
        h.frames(3);
        for (id, p) in
            [("inspect.parameter_sweep", json!({"parameter": "tall", "from": 4, "to": 8, "steps": 10})), ("inspect.machinability", json!({}))]
        {
            let reply = ask(&tx, "engine.execute", json!({"command": id, "params": p}));
            let asked = std::time::Instant::now();
            let mut longest = Duration::ZERO;
            let answer = loop {
                let frame = std::time::Instant::now();
                h.frames(1);
                longest = longest.max(frame.elapsed());
                if let Ok(v) = reply.try_recv() {
                    break v;
                }
                std::thread::yield_now();
            };
            assert_eq!(answer["ok"], true, "{answer}");
            println!(
                "SWEEP holes={} {id} longest_frame_ms={:.1} answered_ms={:.1}",
                n * n,
                longest.as_secs_f64() * 1e3,
                asked.elapsed().as_secs_f64() * 1e3
            );
        }
    }
}

/// With the preference off (Preferences > AI, the default) an agent's design change runs on the
/// window thread, as before: answered in the frame it arrives.
#[test]
fn with_the_preference_off_an_agent_command_runs_at_once() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.agent_off_thread = false;
    let features = h.app.session.doc.features.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent_computing().is_none());
    assert!(hole.try_recv().is_ok_and(|r| r["ok"] == true), "answered in the same frame");
    assert_eq!(h.app.session.doc.features.len(), features + 1);
}

/// #1989: with the agent cursor shown, the pointer acts out the agent's design change while it
/// computes off the window thread. Meanwhile the window answers `ui.*` and inspection (it used to
/// answer nothing at all until the command had run: a client polling the window saw it frozen),
/// and the next design change waits its turn.
#[test]
fn the_window_answers_while_the_agent_cursor_acts_out_a_design_change() {
    let (mut h, tx) = agent_harness();
    h.app.ui.agent_cursor.show = true;
    h.frames(2);
    let features = h.app.session.doc.features.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent.busy(), "the pointer acts it out");
    let view = ask(&tx, "ui.inspect", json!({}));
    let inspect = ask(&tx, "document.inspect", json!({}));
    let boss = ask(
        &tx,
        "engine.execute",
        json!({"command": "solid.box", "params": {"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"}}),
    );
    h.frames(1);
    assert!(h.app.agent.busy());
    assert!(view.try_recv().is_ok_and(|v| v["ok"] == true), "ui.* answered while the pointer acts out the command");
    assert!(boss.try_recv().is_err(), "the next design change waits its turn");
    assert_eq!(h.app.session.doc.features.len(), features, "nothing applied yet");
    assert!(reply_to(&mut h, &inspect)["ok"] == true, "inspection answered too, from a copy");
    let r = reply_to(&mut h, &hole);
    assert_eq!(r["ok"], true, "{r}");
    let r = reply_to(&mut h, &boss);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(h.app.session.doc.features.len(), features + 2, "both, in order");
}

/// #1989: the run on the window thread reuses what was computed ahead, even when the evaluation
/// cache dropped it meanwhile (a design with large bodies keeps only a few states there): it
/// computes nothing again, so the window waits only for the bookkeeping. A parameter that drives
/// the whole timeline, changed by the agent with the cursor off and with it shown.
#[test]
fn the_window_thread_run_reuses_what_was_computed_ahead() {
    for cursor in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "len", "expression": "60 mm"})).unwrap();
        for (id, p) in [
            ("solid.box", json!({"length": "len", "width": 20, "height": 10})),
            ("solid.box", json!({"corner": ["len / 2", 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join"})),
            ("solid.cylinder", json!({"base": ["len / 2 + 5", 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut"})),
        ] {
            h.app.run(id, p).unwrap();
        }
        h.app.apply_off_thread = Some(Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        h.app.ui.agent_cursor.show = cursor;
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        h.frames(2);
        let recomputed = h.app.session.model.recomputed;
        let change = ask(&tx, "engine.execute", json!({"command": "parameters.change", "params": {"name": "len", "expression": "70 mm"}}));
        let mut reply = None;
        for _ in 0..500 {
            // The cache drops everything the evaluation ahead puts there.
            for _ in 0..2 {
                *h.app.session.model.cache.lock().unwrap() = Default::default();
                std::thread::sleep(Duration::from_millis(5));
            }
            h.frames(1);
            if let Ok(v) = change.try_recv() {
                reply = Some(v);
                break;
            }
        }
        let r = reply.expect("answered");
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(h.app.session.model.recomputed, recomputed, "cursor {cursor}: nothing computed again on the window thread");
        let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let want = 70.0 * 200.0 + 500.0 - std::f64::consts::PI * 4.0 * 15.0;
        assert!((v - want).abs() < 1.0, "the design as changed: {v}");
    }
}

/// A block, a boss and a hole all placed by the parameter `len` (60 mm), driven over the control
/// channel with every design change computed ahead: a change of `len` evaluates every feature.
fn len_driven() -> (Harness, std::sync::mpsc::Sender<crate::ControlRequest>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "len", "expression": "60 mm"})).unwrap();
    for (id, p) in [
        ("solid.box", json!({"length": "len", "width": 20, "height": 10})),
        ("solid.box", json!({"corner": ["len / 2", 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join"})),
        ("solid.cylinder", json!({"base": ["len / 2 + 5", 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut"})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    h.app.ui.agent_cursor.show = false;
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    h.frames(2);
    (h, tx)
}

/// An agent's `edit.restore_checkpoint`, sent alone or as a batch's last step, is computed ahead
/// as an undo is: the copy takes the checkpoint and evaluates the design it goes back to, and the
/// run on the window thread finds it all, even once the evaluation cache dropped it. The window
/// thread evaluated the whole design again, and froze for seconds on a large one. The reply (but
/// for how many features the window thread recomputed or took from the cache), the design and the
/// history are those of the same request run at once on the window thread.
#[test]
fn a_checkpoint_restored_by_an_agent_is_computed_ahead() {
    // A reply without its times (`ms`, `*_ms`) and without the counts of features the window
    // thread recomputed or took from the cache (`recomputed`, `restored` of the batch's
    // `parameters.change`): computed ahead, the window recomputes none, which is the point. The
    // restore's own `restored` (true) stays.
    fn comparable(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(o) => {
                o.retain(|k, v| k != "ms" && !k.ends_with("_ms") && !(matches!(k.as_str(), "recomputed" | "restored") && v.is_u64()));
                o.values_mut().for_each(comparable);
            }
            serde_json::Value::Array(list) => list.iter_mut().for_each(comparable),
            _ => {}
        }
    }
    let restore = |checkpoint: u64| json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": checkpoint}});
    for batch in [false, true] {
        let request = |checkpoint: u64| {
            if batch {
                let change = json!({"command": "parameters.change", "params": {"name": "len", "expression": "80 mm"}});
                ("engine.batch", json!({"commands": [change, {"command": "inspect.measure", "params": {}}, restore(checkpoint)]}))
            } else {
                ("engine.execute", restore(checkpoint))
            }
        };
        let mut seen = Vec::new();
        for ahead in [true, false] {
            let (mut h, tx) = len_driven();
            let checkpoint = h.app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].as_u64().unwrap();
            h.app.run("parameters.change", json!({"name": "len", "expression": "70 mm"})).unwrap();
            // The same request run at once on the window thread.
            h.app.preferences.agent_off_thread = ahead;
            // Nothing of the design it goes back to is left in the cache.
            *h.app.session.model.cache.lock().unwrap() = Default::default();
            let doc = h.app.session.doc.clone();
            let recomputed = h.app.session.model.recomputed;
            let (method, params) = request(checkpoint);
            let reply = ask(&tx, method, params);
            let mut r = if ahead {
                h.frames(1);
                assert!(h.app.control_job.is_some(), "batch {batch}: computed ahead");
                assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "batch {batch}: nothing applied while it computes");
                let mut answered = None;
                for _ in 0..500 {
                    // The cache drops everything the evaluation ahead puts there.
                    *h.app.session.model.cache.lock().unwrap() = Default::default();
                    h.frames(1);
                    if let Ok(v) = reply.try_recv() {
                        answered = Some(v);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let r = answered.expect("answered");
                assert_eq!(h.app.session.model.recomputed, recomputed, "batch {batch}: nothing computed again on the window thread");
                r
            } else {
                reply_to(&mut h, &reply)
            };
            assert_eq!(r["ok"], true, "batch {batch}: {r}");
            let v = volume(&mut h);
            let want = 60.0 * 200.0 + 500.0 - std::f64::consts::PI * 4.0 * 15.0;
            assert!((v - want).abs() < 1.0, "batch {batch}: the design at the checkpoint: {v}");
            comparable(&mut r);
            // Their numbers differ from one run to the next: whether the design changed.
            if let Some(revisions) = r.get("revisions").cloned() {
                r["revisions"] = json!(revisions["after"] != revisions["before"]);
            }
            seen.push((r, h.app.session.doc.clone(), h.app.session.undo.len()));
        }
        let ((beside, doc, history), (here, twin, twin_history)) = (&seen[0], &seen[1]);
        assert_eq!(beside, here, "batch {batch}: the same reply");
        assert!(**doc == **twin, "batch {batch}: the same design");
        assert_eq!(history, twin_history, "batch {batch}: the same history");
    }
}

/// What an agent's `engine.batch` came to on the design [`len_driven`] makes, after a checkpoint
/// the agent took earlier (`request` is given its id): the reply, without its times and the counts
/// of features recomputed or taken from the cache, the volume, the design and the history, and
/// how many features the window thread evaluated running it. `ahead`: the batch is computed ahead
/// beside the window, and the window thread runs it once the evaluation cache has dropped all of
/// that; otherwise it runs at once on the window thread.
fn agent_batch(
    ahead: bool,
    request: impl Fn(u64) -> serde_json::Value,
) -> (serde_json::Value, f64, std::sync::Arc<solidcraft_engine::doc::Document>, usize, usize) {
    fn comparable(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(o) => {
                o.retain(|k, v| k != "ms" && !k.ends_with("_ms") && !(matches!(k.as_str(), "recomputed" | "restored") && v.is_u64()));
                o.values_mut().for_each(comparable);
            }
            serde_json::Value::Array(list) => list.iter_mut().for_each(comparable),
            _ => {}
        }
    }
    let (mut h, _tx) = len_driven();
    h.app.preferences.agent_off_thread = ahead;
    let checkpoint = h.app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].as_u64().unwrap();
    let (req, reply) = crate::ControlRequest::new("engine.batch", request(checkpoint));
    assert!(req.ticket.take());
    let doc = h.app.session.doc.clone();
    let left = h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App);
    let recomputed = if ahead {
        assert!(left.is_none(), "the batch leaves the window thread");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "nothing applied while it computes");
        h.app.wait_control_job_for_test();
        // The evaluation cache dropped all the copy computed and the design before the batch: the
        // window thread finds only what the copy kept.
        *h.app.session.model.cache.lock().unwrap() = Default::default();
        let recomputed = h.app.session.model.recomputed;
        h.app.poll_control_jobs(&h.ctx);
        h.app.session.model.recomputed - recomputed
    } else {
        h.app.run_control(&h.ctx, left.expect("runs at once"));
        0
    };
    let mut r = reply.try_recv().expect("answered");
    comparable(&mut r);
    let v = volume(&mut h);
    (r, v, h.app.session.doc.clone(), h.app.session.undo.len(), recomputed)
}

/// The volume of the design [`len_driven`] makes with `len` at `len` mm.
fn len_driven_volume(len: f64) -> f64 {
    len * 200.0 + 500.0 - std::f64::consts::PI * 4.0 * 15.0
}

/// #32460: a batch with `rollback` (the default) whose last step fails goes back to the checkpoint
/// it took before its first step. That restore is computed ahead with the rest: the copy takes the
/// same checkpoint and goes back to it when the step fails there, so the window thread finds the
/// design before the batch evaluated and evaluates no feature. It evaluated the whole design again
/// there, and froze for seconds on a large one. The reply, the design and the history are those of
/// the batch run at once on the window thread.
#[test]
fn a_batch_rolled_back_after_a_failing_step_is_computed_ahead() {
    let request = |_: u64| {
        json!({"commands": [
            {"command": "parameters.change", "params": {"name": "len", "expression": "80 mm"}},
            {"command": "inspect.measure", "params": {}},
            {"command": "solid.fillet", "params": {"edges": ["no-such-edge"], "radius": 2}},
        ]})
    };
    let (beside, volume, doc, history, recomputed) = agent_batch(true, request);
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["failed"]["index"], 2, "{beside}");
    assert_eq!(beside["result"]["rolled_back"], true, "{beside}");
    assert!((volume - len_driven_volume(60.0)).abs() < 1.0, "the design before the batch: {volume}");
    assert_eq!(recomputed, 0, "the window thread evaluated no feature");
    let (here, _, twin, twin_history, _) = agent_batch(false, request);
    assert_eq!(beside, here, "the same reply");
    assert!(*doc == *twin, "the same design");
    assert_eq!(history, twin_history, "the same history");
}

/// #32460: a batch that takes a checkpoint in a step and goes back to it in a later step has that
/// restore, and every step after it, computed ahead: the copy takes the batch's own checkpoint
/// first, then the step's, so the step's gets the id it gets on the window, and the restore finds
/// it there. The restore failed on the copy, which ended what it computed ahead, and the window
/// thread evaluated the whole design again for the restore and for each step after it. The reply,
/// the design and the history are those of the batch run at once on the window thread.
#[test]
fn a_checkpoint_taken_and_restored_in_one_batch_is_computed_ahead() {
    // The batch's own checkpoint (`rollback`) comes after the agent's, then its step's.
    let request = |earlier: u64| {
        let len = |expression: &str| json!({"command": "parameters.change", "params": {"name": "len", "expression": expression}});
        json!({"commands": [
            {"command": "edit.checkpoint", "params": {}},
            len("80 mm"),
            {"command": "inspect.measure", "params": {}},
            {"command": "edit.restore_checkpoint", "params": {"checkpoint": earlier + 2}},
            len("70 mm"),
        ]})
    };
    let (beside, volume, doc, history, recomputed) = agent_batch(true, request);
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["completed"], 5, "{beside}");
    assert_eq!(beside["result"]["results"][3]["restored"], true, "{beside}");
    assert!((volume - len_driven_volume(70.0)).abs() < 1.0, "the last change on the design at the checkpoint: {volume}");
    assert_eq!(recomputed, 0, "the window thread evaluated no feature");
    let (here, _, twin, twin_history, _) = agent_batch(false, request);
    assert_eq!(beside, here, "the same reply");
    assert!(*doc == *twin, "the same design");
    assert_eq!(history, twin_history, "the same history");
}

/// #32460: a batch that starts with readings answered on a copy of their own, a checkpoint taken
/// among them, then goes back to that checkpoint in a later step has the restore computed ahead
/// too: the copy that computes the steps after the readings takes a checkpoint for each one they
/// took, so the restore finds it there. That copy only moved its next checkpoint id past them: the
/// restore failed on it, which ended what it computed ahead, and the window thread evaluated the
/// steps after it. The reply, the design and the history are those of the batch run at once on the
/// window thread.
#[test]
fn a_checkpoint_taken_among_the_first_readings_and_restored_is_computed_ahead() {
    // The batch's own checkpoint (`rollback`) comes after the agent's, then its step's.
    let request = |earlier: u64| {
        let len = |expression: &str| json!({"command": "parameters.change", "params": {"name": "len", "expression": expression}});
        json!({"commands": [
            {"command": "inspect.clearance", "params": {}},
            {"command": "edit.checkpoint", "params": {}},
            len("80 mm"),
            {"command": "edit.restore_checkpoint", "params": {"checkpoint": earlier + 2}},
            len("70 mm"),
        ]})
    };
    let (beside, volume, doc, history, recomputed) = agent_batch(true, request);
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["completed"], 5, "{beside}");
    assert_eq!(beside["result"]["results"][3]["restored"], true, "{beside}");
    assert!((volume - len_driven_volume(70.0)).abs() < 1.0, "the last change on the design at the checkpoint: {volume}");
    assert_eq!(recomputed, 0, "the window thread evaluated no feature");
    let (here, _, twin, twin_history, _) = agent_batch(false, request);
    assert_eq!(beside, here, "the same reply");
    assert!(*doc == *twin, "the same design");
    assert_eq!(history, twin_history, "the same history");
}

fn feature_ids(h: &Harness) -> Vec<u64> {
    h.app.session.doc.features.iter().map(|f| f.id).collect()
}

/// Volume of the block with the hole through it, once the boss is deleted.
fn block_with_hole() -> f64 {
    12000.0 - std::f64::consts::PI * 4.0 * 10.0
}

fn volume(h: &mut Harness) -> f64 {
    h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
}

/// The timeline's Delete checks what the delete breaks off the window thread (#2678): the design
/// is as it was while it checks, and the feature goes once the check is in.
#[test]
fn the_timelines_delete_checks_off_the_window_thread() {
    let mut h = block_boss_hole();
    let boss = feature_ids(&h)[1];
    crate::timeline::delete_features(&mut h.app, vec![boss]);
    assert!(h.app.computing_since().is_some(), "checking");
    assert!(h.app.session.doc.feature(boss).is_some(), "the design is as it was while it checks");
    until_settled(&mut h);
    assert!(h.app.session.doc.feature(boss).is_none(), "deleted once the check is in");
    assert!(h.app.dialog.is_none(), "nothing breaks, so nothing to confirm");
    assert!((volume(&mut h) - block_with_hole()).abs() < 1.0);
}

/// Delete on the selection (the Delete key) runs its dry run off the window thread too.
#[test]
fn delete_on_the_selection_checks_off_the_window_thread() {
    let mut h = block_boss_hole();
    let boss = feature_ids(&h)[1];
    h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id: boss }];
    let params = crate::delete::selection_params(&h.app);
    crate::delete::request(&mut h.app, params);
    assert!(h.app.computing_since().is_some(), "checking");
    assert!(h.app.session.doc.feature(boss).is_some());
    until_settled(&mut h);
    assert!(h.app.session.doc.feature(boss).is_none());
    assert!(h.app.menu.confirm.is_none());
    assert!((volume(&mut h) - block_with_hole()).abs() < 1.0);
}

/// #9917: with the history rolled back, the check builds the features after the marker off the
/// window thread and keeps them; the confirmation carries them to the delete, which runs with
/// them instead of building that history again on the window thread.
#[test]
fn a_confirmed_delete_runs_with_what_its_check_kept() {
    let mut h = Harness::new();
    h.app.home.open = false;
    // Include a structural deletion: sketch-only deletes defer later failures to Finish Sketch.
    let spare = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sk = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let side = h.app.run("sketch.line", json!({"points": [[0, 0], [40, 0], [30, 20], [10, 20]], "closed": true})).unwrap()["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5, "name": "Plate"})).unwrap();
    for i in 0..3 {
        h.app.run("solid.cylinder", json!({"base": [12 + 6 * i, 8, -1], "radius": 1, "height": 10, "operation": "cut"})).unwrap();
    }
    h.app.run("timeline.roll_to", json!({"position": 2})).unwrap();
    h.app.run("sketch.edit", json!({"sketch": sk})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    crate::delete::request(&mut h.app, json!({"items": [{"type": "sketch_curve", "id": side}, {"type": "feature", "id": spare}]}));
    assert!(h.app.computing_since().is_some(), "checking");
    until_settled(&mut h);
    let pending = h.app.menu.confirm.clone().expect("what the delete breaks after the marker is confirmed first");
    assert!(pending.report["would_fail"].as_array().is_some_and(|a| !a.is_empty()), "{}", pending.report);
    let kept = pending.kept.expect("the check's results go with the confirmation");
    let built = kept.len();
    assert!(built > 0, "the check kept the features after the marker it built");
    assert!(crate::delete::confirm(&mut h.app, true));
    let curves = |h: &Harness| h.app.session.model.state().sketch(sk).map(|s| s.sketch.curves.len()).unwrap_or(0);
    assert_eq!(curves(&h), 3, "deleted");
    assert!(h.app.session.doc.feature(spare).is_none(), "the structural item is deleted too");
    assert_eq!(kept.len(), built, "the delete built nothing the check had not kept");
}

/// A check that is not waited for leaves its reply for a later frame, even one that is already
/// in: the frame finds it there. Read at once and not used, the reply was gone when the frame
/// looked, and its delete was dropped as one that could not be checked (on a busy machine the
/// worker is done before the window thread goes on). With a wait, a reply that is in is taken.
#[test]
fn a_reply_already_in_is_left_for_the_frame_when_the_check_is_not_waited_for() {
    let (tx, done) = std::sync::mpsc::channel();
    tx.send("replies").unwrap();
    drop(tx);
    assert_eq!(crate::deferred::reply_within(&done, Duration::ZERO), None, "not taken without a wait");
    assert_eq!(done.try_recv(), Ok("replies"), "the frame finds the reply");
    let (tx, done) = std::sync::mpsc::channel();
    tx.send("replies").unwrap();
    assert_eq!(crate::deferred::reply_within(&done, Duration::from_millis(150)), Some("replies"), "taken within a wait");
    let (_tx, done) = std::sync::mpsc::channel::<&str>();
    assert_eq!(crate::deferred::reply_within(&done, Duration::from_millis(1)), None, "none in time: left computing");
}

/// A design changed while its delete is checked is checked again before anything is deleted, and
/// a second Delete meanwhile is left out.
#[test]
fn a_design_changed_while_a_delete_is_checked_is_checked_again() {
    let mut h = block_boss_hole();
    let ids = feature_ids(&h);
    crate::timeline::delete_features(&mut h.app, vec![ids[1]]);
    crate::timeline::delete_features(&mut h.app, vec![ids[2]]);
    h.app.run("solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    until_settled(&mut h);
    assert!(h.app.session.doc.feature(ids[1]).is_none(), "the boss is deleted");
    assert!(h.app.session.doc.feature(ids[2]).is_some(), "the second Delete was left out");
    assert!((volume(&mut h) - (block_with_hole() + 1000.0)).abs() < 1.0, "the box added meanwhile stays");
}

/// Without a wait (headless use, tests) the check runs in place, as before.
#[test]
fn without_a_wait_the_delete_checks_in_place() {
    let mut h = block_boss_hole();
    h.app.apply_off_thread = None;
    let boss = feature_ids(&h)[1];
    crate::timeline::delete_features(&mut h.app, vec![boss]);
    assert!(h.app.delete_check.is_none());
    assert!(h.app.session.doc.feature(boss).is_none());
}

/// A body renamed in its rename box (#2467): off the window thread, the features after the one
/// that made it (a pattern, a chamfer) kept as they are, and the body's lock following the new
/// name.
#[test]
fn a_body_renamed_in_the_browser_keeps_the_pattern_after_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10})),
        ("solid.hole", json!({"position": [15, 12, 10], "diameter": 5, "name": "Hole1"})),
        (
            "solid.pattern.rectangular",
            json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25, "dir2": [0, 1, 0], "count2": 2, "spacing2": 25}),
        ),
        ("solid.chamfer", json!({"edges": [[40, 0, 10]], "distance": 1})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.session.visibility.locked_bodies.push("Body1".into());
    h.app.apply_off_thread = Some(Duration::ZERO);
    crate::context_menu::start_rename(&mut h.app, crate::context_menu::RenameWhat::Body("Body1".into()), egui::pos2(0.0, 0.0));
    h.frames(2);
    h.step(&json!({"text": "Plate"})).unwrap();
    let names = |h: &Harness| h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let mesh = |h: &Harness| h.app.session.model.state().bodies.first().map(|b| b.mesh());
    let before = mesh(&h);
    // What Enter does, without the frames after it that would see the rename in.
    let rename = h.app.menu.rename.take().unwrap();
    let _ = crate::context_menu::commit_rename(&mut h.app, &rename);
    assert!(h.app.computing_since().is_some(), "computing");
    assert_eq!(names(&h), ["Body1"], "the design is as it was while it computes");
    until_settled(&mut h);
    assert_eq!(names(&h), ["Plate"]);
    let kept = before.zip(mesh(&h)).is_some_and(|(a, b)| std::sync::Arc::ptr_eq(&a, &b));
    assert!(kept, "no feature computed again");
    assert_eq!(h.app.session.visibility.locked_bodies, ["Plate"]);
}

/// With the operations panel (the default), an agent's computing batch is a row named after the
/// step's command, with how many of the batch's steps are done, and no chip; its X stops it as
/// the chip's Stop did: answered as stopped, nothing applied.
#[test]
fn a_computing_batch_is_a_row_of_the_operations_panel_that_stops_it() {
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let hole = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 10, -1], "axis": [0, 0, 1], "radius": 3, "height": 20, "operation": "cut"}});
    let batch = ask(&tx, "engine.batch", json!({"commands": [hole(50.0), hole(30.0), hole(70.0)]}));
    h.frames(1);
    assert!(h.app.agent_computing().is_some(), "the batch computes");
    let rows = crate::operations::current(&h.app);
    let row = rows.iter().find(|r| r.key == "agent").expect("a row for the agent's command");
    assert!(!row.label.is_empty() && !row.label.contains('.'), "the toolbar's name: {row:?}");
    assert_eq!(row.steps.map(|(_, total)| total), Some(3), "{row:?}");
    assert!(row.cancellable());
    assert!(crate::scenario::rect_of("agent:chip").is_none(), "no chip besides the row");
    let steps = h.app.agent_steps().expect("its steps");
    crate::operations::cancel(&mut h.app, "agent").unwrap();
    assert!(steps.progress.is_cancelled(), "its computation stops, not left to compute unseen");
    let reply = reply_to(&mut h, &batch);
    assert_eq!((reply["ok"].clone(), reply["stopped"].clone()), (json!(false), json!(true)), "{reply}");
    h.frames(2);
    assert_eq!(h.app.session.doc.features.len(), features, "nothing applied");
    let finished = crate::operations::control(&mut h.app, &json!({})).unwrap()["finished"].clone();
    assert_eq!(finished[0]["key"], "agent");
    assert_eq!(finished[0]["outcome"], "cancelled", "{finished}");
    // One that computes to its end is listed as done, its reply passed on as ever.
    let single = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert_eq!(reply_to(&mut h, &single)["ok"], true);
    h.frames(1);
    let finished = crate::operations::control(&mut h.app, &json!({})).unwrap()["finished"].clone();
    if h.app.operations.rows(crate::operations::frame_ms(&h.ctx)).any(|(r, _)| r.key == "agent") || finished[0]["key"] == "agent" {
        assert_eq!(finished[0]["outcome"], "done", "{finished}");
    }
}

/// A batch stopped by a failing step answers `ok` with the step in `failed`: the operation is
/// listed as failed, saying why, not as done.
#[test]
fn a_batch_stopped_by_a_failing_step_ends_failed() {
    let (mut h, tx) = agent_harness();
    let hole = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 10, -1], "axis": [0, 0, 1], "radius": 3, "height": 20, "operation": "cut"}});
    let bad = json!({"command": "solid.fillet", "params": {"edges": ["no-such-edge"], "radius": 2}});
    let batch = ask(&tx, "engine.batch", json!({"commands": [hole(50.0), hole(30.0), bad]}));
    h.frames(1);
    assert!(h.app.agent_computing().is_some(), "the batch computes off the window thread");
    let reply = reply_to(&mut h, &batch);
    assert!(reply["result"]["failed"].is_object(), "{reply}");
    h.frames(1);
    let finished = crate::operations::control(&mut h.app, &json!({})).unwrap()["finished"].clone();
    assert_eq!(finished[0]["key"], "agent", "{finished}");
    assert_eq!(finished[0]["outcome"], "failed", "{finished}");
    assert!(finished[0]["error"].as_str().is_some_and(|e| e.contains("Fillet") || e.contains("edge")), "{finished}");
}

/// With the agent cursor shown, a batch it acts out is computed off the window thread, also when
/// a person's edit goes first meanwhile: the run for real finds every feature computed and
/// computes none on the window thread.
#[test]
fn a_batch_the_cursor_acts_out_computes_nothing_on_the_window_thread() {
    for edit in [false, true] {
        let (mut h, tx) = agent_harness();
        h.app.ui.agent_cursor = crate::agent_cursor::Settings { show: true, speed: crate::agent_cursor::Speed::Times(5.0), follow_camera: false };
        let features = h.app.session.doc.features.len();
        let hole = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut"}});
        let batch = ask(&tx, "engine.batch", json!({"commands": [hole(50.0), hole(30.0)]}));
        h.frames(1);
        assert!(h.app.agent.busy(), "the pointer acts the batch out");
        if edit {
            h.app.run("solid.box", json!({"corner": [40, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"})).unwrap();
        }
        let recomputed = h.app.session.model.recomputed;
        let r = reply_to(&mut h, &batch);
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(h.app.session.doc.features.len(), features + 2 + usize::from(edit), "edit {edit}");
        assert_eq!(h.app.session.model.recomputed, recomputed, "edit {edit}: nothing computed on the window thread");
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn plugin_package_for_worker_test(tag: &str) -> std::path::PathBuf {
    let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-plugin-worker-{}-{tag}", std::process::id()));
    let dir = root.join("sample");
    std::fs::create_dir_all(&dir).unwrap();
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let wat = include_str!("plugin_fixture.wat").replace("PLUGIN_PACKAGE", package).replace("PLUGIN_VERSION", version);
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(&wat).unwrap()).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({"id":"sample","name":"Worker sample","version":"1","capabilities":["commands@0.1"],"runtime":{
        "module":"plugin.wasm","entries":["make"],"commands":[]}})
        .to_string(),
    )
    .unwrap();
    root
}

#[test]
fn design_notifications_coalesce_a_burst_and_preserve_the_latest_token() {
    let mut session = solidcraft_engine_app::session();
    let mut events = crate::plugin_events::State::default();
    let initial = session.design_token();
    events.observe(Some(initial), 0.0);
    session.execute("document.metadata.set", &json!({"key":"description","value":"First"})).unwrap();
    events.observe(Some(session.design_token()), 0.02);
    session.execute("document.metadata.set", &json!({"key":"description","value":"Second"})).unwrap();
    let latest = session.design_token();
    events.observe(Some(latest.clone()), 0.04);
    assert!(events.take_due(0.099).is_none());
    assert_eq!(events.take_due(0.1), Some(Some(latest)));
    assert!(events.take_due(1.0).is_none(), "one invalidation for the whole burst");
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn linked_file_notifications_retry_and_deliver_without_a_design_edit() {
    let mut h = Harness::new();
    let root = plugin_package_for_worker_test("link-events");
    let dir = root.join("sample");
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let wat = include_str!("plugin_fixture.wat").replace("PLUGIN_PACKAGE", package).replace("PLUGIN_VERSION", version).replace(
        "i32.const 0\n    )\n    (data",
        "i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store i32.const 0\n    )\n    (data",
    );
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({
            "id":"sample","name":"Worker sample","version":"1","capabilities":["commands@0.1","design@0.1"],
            "runtime":{"module":"plugin.wasm","entries":[{"name":"design-refresh","effect":"read"},{"name":"refresh","effect":"read"}],"commands":[],
                "listeners":[{"entry":"design-refresh","on":["design.changed"]},{"entry":"refresh","on":["design.links_changed"]}],
                "permissions":{"files":[{"name":"work","read":true,"write":false}]}}
        })
        .to_string(),
    )
    .unwrap();
    let inspected = h.app.session.execute("plugin.inspect", &json!({"path":dir})).unwrap();
    h.app.preferences.plugin_grants.insert(
        "sample".into(),
        solidcraft_engine::plugin::Grants {
            package_hash: Some(inspected["approval"].as_str().unwrap().into()),
            folders: vec![solidcraft_engine::plugin::FileGrant { name: "work".into(), folder: root.clone(), read: true, write: false }],
            ..Default::default()
        },
    );
    let source = root.join("part.sc");
    let mut part = solidcraft_engine_app::session();
    part.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    part.execute("file.save", &json!({"path":source})).unwrap();
    let inserted = h.app.session.execute("component.insert_design", &json!({"path":source,"name":"Bracket"})).unwrap();
    let component = inserted["component"].as_u64().unwrap();
    h.app.now = 1.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 1.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert!(!h.app.session.plugin_state.listener_data.contains_key("sample.refresh"), "links-only listeners skip design-only invalidation");
    let token = h.app.session.design_token();
    part.execute("document.metadata.set", &json!({"key":"description","value":"New source bytes"})).unwrap();
    part.execute("file.save", &json!({})).unwrap();
    h.app.session.execute("component.links", &json!({})).unwrap();
    h.app.now = 2.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 2.11;
    crate::plugin_events::tick_with_spawner_for_test(&mut h.app, &h.ctx, |_, _| None);
    h.app.now = 2.22;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert_eq!(h.app.session.design_token(), token);
    assert_eq!(
        h.app.session.plugin_state.listener_data["sample.refresh"],
        json!({"design":token,"links":[{"component":component,"name":"Bracket","path":source,"read":false}]})
    );
    assert!(h.app.session.plugin_state.listener_failures.is_empty(), "{:?}", h.app.session.plugin_state.listener_failures);
    h.app.session.execute("component.links", &json!({})).unwrap();
    h.app.now = 3.0;
    crate::plugin_events::observe(&mut h.app);
    assert!(h.app.plugins.events.take_due(3.11).is_none(), "the same observed file is not delivered again");
    let cached = h.app.session.plugin_state.listener_data["sample.refresh"].clone();
    h.app.session.execute("document.metadata.set", &json!({"key":"description","value":"Unrelated edit"})).unwrap();
    h.app.now = 4.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 4.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert_eq!(h.app.session.plugin_state.listener_data["sample.refresh"], cached, "uninvoked listeners retain their output");
    part.execute("document.metadata.set", &json!({"key":"description","value":"Another source change"})).unwrap();
    part.execute("file.save", &json!({})).unwrap();
    h.app.session.execute("component.links", &json!({})).unwrap();
    h.app.now = 5.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 5.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    h.app.session.execute("document.metadata.set", &json!({"key":"description","value":"Edit while the links listener runs"})).unwrap();
    let latest = h.app.session.design_token();
    h.app.now = 5.12;
    crate::plugin_events::observe(&mut h.app);
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert_eq!(h.app.session.plugin_state.listener_data["sample.refresh"], cached, "superseded output is not published");
    h.app.now = 5.23;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert_eq!(
        h.app.session.plugin_state.listener_data["sample.refresh"],
        json!({"design":latest,"links":[{"component":component,"name":"Bracket","path":source,"read":false}]}),
        "a links-only listener retries at the latest design token"
    );
    assert_eq!(
        h.app.session.plugin_state.listener_data["sample.design-refresh"],
        json!({"design":latest}),
        "merging the links retry preserves the pending design invalidation"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn design_notifications_retry_a_failed_worker_spawn_after_the_interval() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    let token = app.session.design_token();
    app.now = 0.11;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, event| {
        assert_eq!(event, Some(token.clone()));
        None
    });
    assert!(app.plugins.events.take_due(0.209).is_none());
    assert_eq!(app.plugins.events.take_due(0.211), Some(Some(token)));
    assert!(app.plugins.events.take_due(1.0).is_none(), "the failed spawn retains one invalidation");
}

/// The web has no worker threads: the notification runs on the window's frame and is delivered,
/// rather than failing to spawn and retrying every tenth of a second, which kept the window
/// repainting at rest.
#[test]
fn design_notifications_without_threads_are_delivered_and_come_to_rest() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    let token = app.session.design_token();
    app.now = 0.11;
    crate::plugin_events::tick_on(&mut app, &ctx, false);
    assert!(app.plugins.events.take_due(0.11).is_none(), "the notification left the queue");
    app.now = 0.12;
    crate::plugin_events::tick_on(&mut app, &ctx, false);
    assert!(app.plugins.events.take_due(10.0).is_none(), "the answer was taken, nothing to retry");
    for step in 1..=20 {
        app.now = 0.12 + f64::from(step) * 0.05;
        crate::plugin_events::tick_on(&mut app, &ctx, false);
        assert!(app.plugins.events.take_due(10.0).is_none(), "nothing comes due again at rest ({step})");
    }
    assert_eq!(app.session.design_token(), token);
    app.run("document.metadata.set", json!({"key":"description","value":"An edit"})).unwrap();
    app.now = 2.0;
    crate::plugin_events::observe(&mut app);
    assert_eq!(app.plugins.events.take_due(2.11), Some(Some(app.session.design_token())), "a later edit still notifies");
}

/// The answer comes in after the frame's panels are drawn: without another frame it would show
/// only at the next mouse move.
#[test]
fn a_finished_listener_asks_for_one_frame_to_show_its_answer() {
    let now = std::time::Duration::ZERO;
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    // A context of its own for each frame, so that every frame's request is seen.
    let frame = || {
        let ctx = egui::Context::default();
        let asked = asked.clone();
        ctx.set_request_repaint_callback(move |info| asked.lock().unwrap().push(info.delay));
        ctx
    };
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    crate::plugin_events::observe(&mut app);
    app.now = 0.11;
    let (send, done) = std::sync::mpsc::channel();
    let mut reply = None;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &frame(), |scratch, _| {
        reply = Some(scratch.plugin_state);
        Some(done)
    });
    app.now = 0.12;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &frame(), |_, _| None);
    assert!(!asked.lock().unwrap().contains(&now), "nothing to show while the listener runs");
    send.send(reply.unwrap()).unwrap();
    app.now = 0.13;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &frame(), |_, _| None);
    assert!(asked.lock().unwrap().contains(&now), "the answer is shown at once");
    asked.lock().unwrap().clear();
    app.now = 0.14;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &frame(), |_, _| None);
    assert!(asked.lock().unwrap().is_empty(), "one frame is enough");
}

#[test]
fn design_notifications_retry_a_disconnected_worker_after_the_interval() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    let token = app.session.design_token();
    app.now = 0.11;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        let (send, done) = std::sync::mpsc::channel();
        drop(send);
        Some(done)
    });
    // View settlement has a separate notification; this test exercises design retry only.
    assert!(app.plugins.events.take_due(0.11).is_none());
    app.now = 0.12;
    let mut spawned = false;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        spawned = true;
        None
    });
    assert!(!spawned, "a disconnected worker waits before retrying");
    assert!(app.plugins.events.take_due(0.219).is_none());
    assert_eq!(app.plugins.events.take_due(0.221), Some(Some(token)));
}

#[test]
fn design_notifications_preserve_a_newer_pending_token_when_a_worker_disconnects() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    let initial = app.session.design_token();
    app.now = 0.11;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        let (send, done) = std::sync::mpsc::channel();
        drop(send);
        Some(done)
    });
    // View settlement has a separate notification; this test exercises design retry only.
    assert!(app.plugins.events.take_due(0.11).is_none());
    app.now = 0.12;
    app.run("document.metadata.set", json!({"key":"description","value":"Newer state"})).unwrap();
    let latest = app.session.design_token();
    assert_ne!(latest, initial);
    app.now = 0.15;
    let mut spawned = false;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        spawned = true;
        None
    });
    assert!(!spawned);
    assert!(app.plugins.events.take_due(0.219).is_none());
    assert_eq!(app.plugins.events.take_due(0.221), Some(Some(latest)), "a newer invalidation keeps its token and deadline");
}

/// Finishing a sketch right after drawing in it changes no geometry, so a panel that follows the
/// design was not told until the next edit.
#[test]
fn design_notifications_fire_when_a_sketch_is_opened_or_finished() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    crate::plugin_events::observe(&mut app);
    app.plugins.events.take_due(0.11);
    let open = app.session.active_sketch;
    assert!(open.is_some(), "drawing in it");
    app.now = 1.0;
    crate::plugin_events::observe(&mut app);
    assert!(app.plugins.events.take_due(1.11).is_none(), "nothing changed");
    // Only which sketch is open changes, so only that can be what notifies.
    for (time, sketch) in [(2.0, None), (3.0, open)] {
        app.session.active_sketch = sketch;
        app.now = time;
        crate::plugin_events::observe(&mut app);
        let token = app.session.design_token();
        assert_eq!(app.plugins.events.take_due(time + 0.11), Some(Some(token)), "{sketch:?}");
        crate::plugin_events::observe(&mut app);
        assert!(app.plugins.events.take_due(time + 0.5).is_none(), "once for {sketch:?}");
    }
    app.now = 4.0;
    app.run("sketch.finish", json!({})).unwrap();
    crate::plugin_events::observe(&mut app);
    assert!(app.plugins.events.take_due(4.11).is_some(), "Finish Sketch notifies");
}

#[test]
fn design_notifications_fire_after_visibility_undo_redo_but_not_failed_history_actions() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    crate::plugin_events::observe(&mut app);
    app.plugins.events.take_due(0.11);
    let token = app.session.design_token();
    let initially_hidden = app.session.visibility.hidden_origin.iter().any(|name| name == "XY");
    app.now = 1.0;
    app.run("browser.visibility", json!({"items":["XY"],"visible":initially_hidden})).unwrap();
    assert_eq!(app.session.visibility.hidden_origin.iter().any(|name| name == "XY"), !initially_hidden);
    assert_eq!(app.session.design_token(), token, "display history keeps the design token");
    assert!(app.plugins.events.take_due(1.11).is_none());
    for (command, time, hidden) in [("edit.undo", 2.0, initially_hidden), ("edit.redo", 3.0, !initially_hidden)] {
        app.now = time;
        app.run(command, json!({})).unwrap();
        assert_eq!(app.session.visibility.hidden_origin.iter().any(|name| name == "XY"), hidden);
        assert_eq!(app.session.design_token(), token);
        assert!(app.plugins.events.take_due(time + 0.099).is_none());
        assert_eq!(app.plugins.events.take_due(time + 0.11), Some(Some(token.clone())), "{command}");
    }
    app.now = 4.0;
    assert!(app.run("edit.redo", json!({})).is_err());
    assert!(app.plugins.events.take_due(4.11).is_none(), "failed redo emits no invalidation");
    app.now = 5.0;
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.plugins.events.take_due(5.11), Some(Some(token)));
    app.now = 6.0;
    assert!(app.run("edit.undo", json!({})).is_err());
    assert!(app.plugins.events.take_due(6.11).is_none(), "failed undo emits no invalidation");
}

#[test]
fn design_notifications_observe_undo_redo_document_switch_and_close() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut events = crate::plugin_events::State::default();
    events.observe(Some(app.session.design_token()), 0.0);
    events.take_due(0.1);
    app.session.execute("document.metadata.set", &json!({"key":"description","value":"Edited"})).unwrap();
    events.observe(Some(app.session.design_token()), 1.0);
    assert_eq!(events.take_due(1.1), Some(Some(app.session.design_token())));
    for (command, time) in [("edit.undo", 2.0), ("edit.redo", 3.0)] {
        app.session.execute(command, &json!({})).unwrap();
        events.observe(Some(app.session.design_token()), time);
        assert_eq!(events.take_due(time + 0.11), Some(Some(app.session.design_token())), "{command}");
    }
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    events.observe(Some(app.session.design_token()), 4.0);
    assert_eq!(events.take_due(4.11), Some(Some(app.session.design_token())));
    let active = app.docs.active;
    crate::documents::close(&mut app, active, true);
    events.observe(Some(app.session.design_token()), 5.0);
    assert_eq!(events.take_due(5.11), Some(Some(app.session.design_token())));
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn design_notifications_fire_when_an_unchanged_design_is_reopened_or_switched() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.now = 0.0;
    crate::plugin_events::observe(&mut app);
    let token = app.session.design_token();
    assert_eq!(app.plugins.events.take_due(0.11), Some(Some(token.clone())));
    let authored = app.session.doc.to_json();
    let reopened = solidcraft_engine::Session::opened((*app.session.doc).clone(), None);
    assert_eq!(reopened.doc.to_json(), authored, "opening preserves the complete authored design");
    let reopened_token = reopened.design_token();
    assert_ne!(reopened_token, token);
    assert_ne!(reopened_token.document_id, token.document_id, "each open has its own session identity");
    assert_ne!(reopened.uid, app.session.uid);
    std::sync::Arc::make_mut(&mut app.session.plugin_state.listener_data).insert("sample.refresh".into(), json!({"old":true}));
    crate::documents::open_tab(&mut app, reopened).unwrap();
    app.now = 1.0;
    crate::plugin_events::observe(&mut app);
    assert!(app.session.plugin_state.listener_data.is_empty(), "the old tab's panel data does not follow it");
    assert_eq!(app.plugins.events.take_due(1.11), Some(Some(reopened_token)));
    crate::documents::switch(&mut app, 0);
    app.now = 2.0;
    crate::plugin_events::observe(&mut app);
    assert_eq!(app.session.design_token(), token, "switching back restores the original tab's token");
    assert_eq!(app.plugins.events.take_due(2.11), Some(Some(token)));
    // Two switches inside one frame still invalidate once, even though the final context
    // is exactly the one whose last invalidation has already been delivered.
    app.now = 3.0;
    crate::documents::switch(&mut app, 1);
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.plugins.events.take_due(3.11), Some(Some(app.session.design_token())));
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn design_notifications_run_on_the_command_worker_and_return_panel_data() {
    let mut h = Harness::new();
    let root = plugin_package_for_worker_test("design-events");
    let dir = root.join("sample");
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let wat = include_str!("plugin_fixture.wat").replace("PLUGIN_PACKAGE", package).replace("PLUGIN_VERSION", version).replace(
        "i32.const 0\n    )\n    (data",
        "i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store i32.const 0\n    )\n    (data",
    );
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({
            "id":"sample","name":"Worker sample","version":"1","capabilities":["commands@0.1","design@0.1"],
            "runtime":{"module":"plugin.wasm","entries":[{"name":"refresh","effect":"read"}],"commands":[],
                "listeners":[{"entry":"refresh","on":["design.changed"]}]}
        })
        .to_string(),
    )
    .unwrap();
    let inspected = h.app.session.execute("plugin.inspect", &json!({"path":dir})).unwrap();
    h.app.session.plugin_state.grants.insert(
        "sample".into(),
        solidcraft_engine::plugin::Grants { package_hash: Some(inspected["approval"].as_str().unwrap().into()), ..Default::default() },
    );
    h.app.preferences.plugin_grants.clone_from(&h.app.session.plugin_state.grants);
    h.app.now = 1.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 1.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    assert!(h.app.session.plugin_state.listener_data.is_empty(), "the window does not run the handler");
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert_eq!(h.app.session.plugin_state.listener_data["sample.refresh"], json!({"design":h.app.session.design_token()}));
    assert!(h.app.session.plugin_state.listener_failures.is_empty());
    h.app.session.execute("document.metadata.set", &json!({"key":"description","value":"Changed"})).unwrap();
    h.app.now = 2.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 2.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    h.app.preferences.disabled_plugins.insert("sample".into());
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert!(h.app.session.plugin_state.listener_data.is_empty(), "disabled listeners cannot publish a result already in flight");
    h.app.preferences.disabled_plugins.remove("sample");
    h.app.session.execute("document.metadata.set", &json!({"key":"description","value":"Changed again"})).unwrap();
    h.app.now = 3.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 3.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    h.app.preferences.plugin_grants.remove("sample");
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert!(h.app.session.plugin_state.listener_data.is_empty(), "revoking approval prevents publication before the next frame");
    let trapping = include_str!("plugin_fixture.wat")
        .replace("PLUGIN_PACKAGE", package)
        .replace("PLUGIN_VERSION", version)
        .replace("i32.const 0\n    )\n    (data", "unreachable\n    )\n    (data");
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(trapping).unwrap()).unwrap();
    let inspected = h.app.session.execute("plugin.inspect", &json!({"path":dir})).unwrap();
    h.app.preferences.plugin_grants.insert(
        "sample".into(),
        solidcraft_engine::plugin::Grants { package_hash: Some(inspected["approval"].as_str().unwrap().into()), ..Default::default() },
    );
    h.app.session.execute("document.metadata.set", &json!({"key":"description","value":"Failure"})).unwrap();
    h.app.now = 4.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 4.11;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    h.app.preferences.plugin_grants.remove("sample");
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert!(h.app.session.plugin_state.listener_failures.is_empty(), "revoked listeners cannot publish failures already in flight");
    let _ = std::fs::remove_dir_all(root);
}

/// A listener's time limit is the wall clock in the app, so a busy machine counts against it. In
/// these tests the harness stops that clock, and the stopped clock goes with the call to the
/// worker that runs it: the worker's session reads it, and a listener with a 1 ms limit returns its
/// panel data however busy the machine is.
#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn a_busy_machine_cannot_stop_a_test_listener_on_the_command_worker() {
    let mut h = Harness::new();
    let root = plugin_package_for_worker_test("busy-machine");
    let dir = root.join("sample");
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let wat = include_str!("plugin_fixture.wat").replace("PLUGIN_PACKAGE", package).replace("PLUGIN_VERSION", version).replace(
        "i32.const 0\n    )\n    (data",
        "i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store i32.const 0\n    )\n    (data",
    );
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({
            "id":"sample","name":"Worker sample","version":"1","capabilities":["commands@0.1","design@0.1"],
            "runtime":{"module":"plugin.wasm","entries":[{"name":"refresh","effect":"read"}],"commands":[],
                "listeners":[{"entry":"refresh","on":["design.changed"]}],"limits":{"fuel":1000000,"memory_mib":16,"deadline_ms":1}}
        })
        .to_string(),
    )
    .unwrap();
    let inspected = h.app.session.execute("plugin.inspect", &json!({"path":dir})).unwrap();
    h.app.session.plugin_state.grants.insert(
        "sample".into(),
        solidcraft_engine::plugin::Grants { package_hash: Some(inspected["approval"].as_str().unwrap().into()), ..Default::default() },
    );
    h.app.preferences.plugin_grants.clone_from(&h.app.session.plugin_state.grants);
    h.app.now = 1.0;
    crate::plugin_events::observe(&mut h.app);
    h.app.now = 1.11;
    let mut worker_clock_stopped = None;
    crate::plugin_events::tick_with_spawner_for_test(&mut h.app, &h.ctx, |scratch, _| {
        worker_clock_stopped = Some(scratch.plugin_state.time_limit_clock_stopped());
        None
    });
    assert_eq!(worker_clock_stopped, Some(true), "the listener's worker reads the harness's stopped clock");
    h.app.now = 1.22;
    crate::plugin_events::tick(&mut h.app, &h.ctx);
    crate::plugin_events::drain(&mut h.app).unwrap();
    assert!(h.app.session.plugin_state.listener_failures.is_empty(), "{:?}", h.app.session.plugin_state.listener_failures);
    assert_eq!(h.app.session.plugin_state.listener_data.get("sample.refresh"), Some(&json!({"design":h.app.session.design_token()})));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn plugin_execution_is_off_thread_even_with_agent_off_thread_disabled() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.agent_off_thread = false;
    h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[100,100,100]})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    let own_level = h.app.session.param_check;
    let root = plugin_package_for_worker_test("responsive");
    let path = root.join("sample").to_string_lossy().into_owned();
    let inspection = ask(&tx, "engine.execute", json!({"command":"plugin.inspect","params":{"path":path}}));
    let inspection = reply_to(&mut h, &inspection);
    assert_eq!(inspection["ok"], true, "{inspection}");
    let inspected = &inspection["result"];
    assert_eq!(h.app.session.plugin_state.packages.get("sample"), Some(&path), "async inspection registers namespaced entries");
    assert_eq!(
        h.app.run("PLUGIN.RUN", json!({"path":path,"approval":inspected["approval"],"entry":"make"})).unwrap_err(),
        h.app.tr_by_id("ui.plugin_standalone")
    );
    let (release, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let request =
        ask(&tx, "engine.execute", json!({"command":"sample.make","param_check":"strict","params":{"approval":inspected["approval"],"params":{}}}));
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert_eq!(view.try_recv().unwrap()["ok"], true, "window answers while external code waits");
    release.send(()).unwrap();
    let reply = reply_to(&mut h, &request);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["param_check"], "strict");
    assert_eq!(h.app.session.param_check, own_level);
    assert_eq!(reply["result"]["result"], serde_json::Value::Null);
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history, "a read-only plugin preserves history");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn a_plugin_result_is_discarded_after_design_or_selection_changes() {
    for context in ["document", "expected_design", "selection", "plugin_limits", "plugin_grants"] {
        let (mut h, tx) = agent_harness();
        h.app.preferences.language = if context == "selection" { "ja" } else { "en" }.into();
        h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[200,200,200]})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(!h.app.session.redo.is_empty());
        let root = plugin_package_for_worker_test(&format!("stale-{context}"));
        if context == "expected_design" {
            let manifest_path = root.join("sample/plugin.json");
            let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
            manifest["capabilities"] = json!(["commands@0.1", "design@0.1"]);
            std::fs::write(manifest_path, manifest.to_string()).unwrap();
        }
        if context == "plugin_grants" {
            let manifest_path = root.join("sample/plugin.json");
            let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
            manifest["runtime"]["permissions"] = json!({"command_groups":["file"],"files":[{"name":"work","read":true,"write":false}]});
            std::fs::write(manifest_path, manifest.to_string()).unwrap();
            crate::prefs::set(
                &mut h.app,
                &json!({"plugin_grants":{"sample":{"command_groups":["file"],"folders":[{"name":"work","folder":root,"read":true,"write":false}]}}}),
            )
            .unwrap();
        }
        let path = root.join("sample").to_string_lossy().into_owned();
        let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let expected = h.app.session.design_token();
        let mut params = json!({"path":path,"approval":inspected["approval"],"entry":"make"});
        if context == "expected_design" {
            params["expected_design"] = json!(expected);
        }
        let request = ask(&tx, "engine.execute", json!({"command":"plugin.run","params":params}));
        h.frames(1);
        assert!(h.app.agent_computing().is_some());
        if matches!(context, "document" | "expected_design") {
            h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[100,100,100]})).unwrap();
        } else if context == "plugin_limits" {
            crate::prefs::set(&mut h.app, &json!({"plugin_max_memory_mib":512})).unwrap();
        } else if context == "plugin_grants" {
            crate::prefs::set(&mut h.app, &json!({"plugin_grants":{}})).unwrap();
            assert!(!h.app.session.plugin_state.grants.contains_key("sample"));
        } else {
            let selection = vec![solidcraft_engine::Sel::Feature { id: feature_ids(&h)[0] }];
            if h.app.session.selection == selection {
                h.app.session.selection.clear();
            } else {
                h.app.session.selection = selection;
            }
        }
        let before = h.app.session.doc.to_json();
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        release.send(()).unwrap();
        let reply = reply_to(&mut h, &request);
        assert_eq!(reply["ok"], false, "{context}: {reply}");
        let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
        if context == "expected_design" {
            let error = reply["error"].as_str().unwrap();
            assert!(error.contains(&expected.to_string()), "{reply}");
            assert!(error.contains(&h.app.session.design_token().to_string()), "{reply}");
            assert_eq!(reply["kind"], "stale_revision", "{reply}");
            assert_eq!(reply["expected"], json!(expected), "{reply}");
            assert_eq!(reply["actual"], json!(h.app.session.design_token()), "{reply}");
        } else {
            assert_eq!(reply["error"], language.text("ui.plugin_context_changed"), "{context}: {reply}");
            for key in ["kind", "expected", "actual"] {
                assert!(reply.get(key).is_none(), "{context}: {reply}");
            }
        }
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// #30451: a run that the worker refuses because the design moved on before it started answers
/// `stale_revision` and leaves the plugin's last recorded failure as it was.
#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn a_plugin_run_the_worker_refuses_as_stale_keeps_the_last_failure() {
    let (mut h, tx) = agent_harness();
    let root = plugin_package_for_worker_test("stale-at-worker");
    let manifest_path = root.join("sample/plugin.json");
    let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["capabilities"] = json!(["commands@0.1", "design@0.1"]);
    std::fs::write(manifest_path, manifest.to_string()).unwrap();
    let path = root.join("sample").to_string_lossy().into_owned();
    let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
    let expected = h.app.session.design_token();
    // The design moves on before the run is asked for: the worker's copy refuses it.
    h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[100,100,100]})).unwrap();
    h.app.session.plugin_state.run_failures.record("sample", "make", "an earlier trap");
    let earlier = h.app.session.plugin_state.run_failures.get("sample").cloned();
    let params = json!({"path":path,"approval":inspected["approval"],"entry":"make","expected_design":expected});
    let reply = reply_to(&mut h, &ask(&tx, "engine.execute", json!({"command":"plugin.run","params":params})));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["kind"], "stale_revision", "{reply}");
    assert_eq!(reply["expected"], json!(expected), "{reply}");
    assert_eq!(h.app.session.plugin_state.run_failures.get("sample").cloned(), earlier, "a stale refusal is not a failed run");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn cancelling_a_plugin_worker_answers_stopped_without_adopting_its_result() {
    let (mut h, tx) = agent_harness();
    let root = plugin_package_for_worker_test("cancelled");
    let path = root.join("sample").to_string_lossy().into_owned();
    let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let before = h.app.session.doc.to_json();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    let (reply, ticket) =
        ask_ticket(&tx, "engine.execute", json!({"command":"plugin.run","params":{"path":path,"approval":inspected["approval"],"entry":"make"}}));
    h.frames(1);
    assert_eq!(ticket.cancel(), crate::control_job::Cancel::Stopped { writes_file: true });
    let response = reply_to(&mut h, &reply);
    assert_eq!((response["ok"].clone(), response["stopped"].clone()), (json!(false), json!(true)), "{response}");
    assert!(response["error"].as_str().unwrap().contains("file may still be written"), "{response}");
    release.send(()).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn plugin_commands_in_batches_and_scripts_are_refused_before_an_earlier_edit() {
    let mut h = Harness::new();
    h.app.preferences.agent_off_thread = false;
    let root = h.dir.join("plugin-management");
    let package = root.join("sample");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("plugin.json"), "invalid manifest: review must never read this").unwrap();
    std::fs::write(package.join("keep.txt"), "removal must never reach this folder").unwrap();
    h.app.session.plugin_state.plugins_dir = Some(root);
    h.app.preferences.plugin_grants.insert("sample".into(), solidcraft_engine::plugin::Grants::default());
    let grants = h.app.preferences.plugin_grants.clone();
    let before = h.app.session.doc.to_json();
    for command in ["plugin.run", "PLUGIN.RUN", "plugin.install", "PLUGIN.INSTALL", "plugin.remove", "PLUGIN.REMOVE"] {
        for method in ["engine.batch", "engine.script"] {
            let params = if command.eq_ignore_ascii_case("plugin.install") {
                json!({"path":package})
            } else if command.eq_ignore_ascii_case("plugin.remove") {
                json!({"id":"sample"})
            } else {
                json!({})
            };
            let reply = h.call(
                method,
                json!({"commands":[
                    {"command":"solid.box","params":{"length":2,"width":3,"height":4}},
                    {"command":command,"params":params}
                ]}),
            );
            let key = if command.eq_ignore_ascii_case("plugin.run") { "ui.plugin_standalone" } else { "ui.plugin_management_standalone" };
            assert_eq!(reply["ok"], false, "{method}: {reply}");
            assert_eq!(reply["error"], h.app.tr_by_id(key), "{method}: {reply}");
            assert_eq!(h.app.session.doc.to_json(), before, "{method}: {command}");
            assert!(h.app.session.undo.is_empty());
            assert_eq!(std::fs::read_to_string(package.join("keep.txt")).unwrap(), "removal must never reach this folder");
            assert_eq!(h.app.preferences.plugin_grants, grants, "refused management commands never revoke stored grants");
            assert!(!crate::plugins::busy(&h.app), "refused batches start no package I/O worker");
        }
    }
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn plugin_preflight_checks_namespaced_calls_after_ten_thousand_steps() {
    let mut h = Harness::new();
    let root = plugin_package_for_worker_test("long-script");
    let inspected = h.app.run("plugin.inspect", json!({"path":root.join("sample")})).unwrap();
    let before = h.app.session.doc.to_json();
    let mut steps = vec![json!({"command":"document.inspect","params":{}}); 10_000];
    steps[0] = json!({"command":"solid.box","params":{"length":2,"width":3,"height":4}});
    steps.push(json!({"command":"sample.make","params":{"approval":inspected["approval"]}}));
    let (reply, _) = h.call_queued("engine.script", json!({"commands":steps}));
    assert_eq!(reply["error"], h.app.tr_by_id("ui.plugin_standalone"), "{reply}");
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.session.undo.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn plugin_inspections_reject_another_session_and_older_results() {
    for context in ["tab", "worker", "direct"] {
        let (mut h, tx) = agent_harness();
        let root = plugin_package_for_worker_test(&format!("inspect-{context}"));
        let path = root.join("sample").to_string_lossy().into_owned();
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let first = ask(&tx, "engine.execute", json!({"command":"plugin.inspect","params":{"path":path}}));
        h.frames(1);
        assert_eq!(h.app.control_answering.len(), 1);
        h.app.apply_gate = None;
        let newer_root = if context == "tab" {
            crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
            None
        } else {
            let newer_root = plugin_package_for_worker_test(&format!("inspect-new-{context}"));
            if context == "direct" {
                h.app.run("PLUGIN.INSPECT", json!({"path":newer_root.join("sample")})).unwrap();
            } else {
                let newer = ask(&tx, "engine.execute", json!({"command":"plugin.inspect","params":{"path":newer_root.join("sample")}}));
                assert_eq!(reply_to(&mut h, &newer)["ok"], true);
            }
            Some(newer_root)
        };
        release.send(()).unwrap();
        let reply = reply_to(&mut h, &first);
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["error"], h.app.tr_by_id("ui.plugin_context_changed"));
        if let Some(newer_root) = newer_root {
            assert_eq!(h.app.session.plugin_state.packages["sample"], newer_root.join("sample").to_string_lossy());
            let _ = std::fs::remove_dir_all(newer_root);
        } else {
            assert!(!h.app.session.plugin_state.packages.contains_key("sample"));
        }
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Approvals belong to the plugin, not to a design: the grants a person or `plugin.install` gave
/// (a folder among them) are in force in a design opened in a new tab, and `plugin.run` there is
/// not refused for want of them. Each tab keeps its own design: the run changes only the one shown.
#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn a_design_in_a_new_tab_runs_a_plugin_with_the_approvals_already_given() {
    let (mut h, tx) = agent_harness();
    let root = plugin_package_for_worker_test("new-tab");
    let manifest_path = root.join("sample/plugin.json");
    let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["runtime"]["permissions"] = json!({"command_groups":["file"],"files":[{"name":"queue","read":true,"write":false}]});
    std::fs::write(manifest_path, manifest.to_string()).unwrap();
    let path = root.join("sample").to_string_lossy().into_owned();
    // What `plugin.install` with approvals stores: bound to the package that was reviewed.
    let reviewed = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
    let grants = json!({"sample":{"package_hash":reviewed["approval"],"command_groups":["file"],"folders":[{"name":"queue","folder":root,"read":true,"write":false}]}});
    crate::prefs::set(&mut h.app, &json!({"plugin_grants": grants})).unwrap();

    let first = h.app.session.document_id.clone();
    let before = h.app.session.doc.to_json();
    h.app.run("file.new", json!({"name":"Sheet 2","new_tab":true})).unwrap();
    assert_eq!(h.app.docs.count(), 2);
    assert_ne!(h.app.session.document_id, first);
    // The new design's session starts with no grants of its own; the next command brings them in.
    h.app.run("document.list", json!({})).unwrap();
    let kept = &h.app.session.plugin_state.grants["sample"];
    assert_eq!((kept.command_groups.len(), kept.folders.len(), kept.folders[0].name.as_str()), (1, 1, "queue"));

    let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
    let reply = reply_to(
        &mut h,
        &ask(&tx, "engine.execute", json!({"command":"plugin.run","params":{"path":path,"approval":inspected["approval"],"entry":"make"}})),
    );
    let error = reply["error"].as_str().unwrap_or_default();
    assert!(!error.contains("files.read") && !error.contains("re-approval") && !error.contains("grant"), "refused for a missing approval: {reply}");
    // Whatever the run did, it did to the design shown, and the first tab is as it was.
    h.app.run("document.activate", json!({"document_id": first})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn stopping_a_plugin_at_the_window_warns_about_possible_file_writes() {
    let (mut h, tx) = agent_harness();
    let root = plugin_package_for_worker_test("stop-warning");
    let path = root.join("sample");
    let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let reply = ask(&tx, "engine.execute", json!({"command":"plugin.run","params":{"path":path,"entry":"make","approval":inspected["approval"]}}));
    h.frames(1);
    h.app.stop_agent_command();
    let response = reply.try_recv().unwrap();
    assert_eq!(response["stopped"], true);
    assert!(response["error"].as_str().unwrap().contains("file may still be written"), "{response}");
    release.send(()).unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancelled_plugin_display_warmup_leaves_parallel_body_meshes_cold() {
    let mut session = solidcraft_engine_app::session();
    for i in 0..17 {
        session.execute("solid.box", &json!({"length":1,"width":1,"height":1,"corner":[i*3,0,0]})).unwrap();
    }
    let prepared = session.scratch().compute_commands(&[], None).unwrap();
    let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    let worker_progress = progress.clone();
    let (release, gate) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        gate.recv().unwrap();
        crate::control_job::warm_plugin_display(&prepared, solidcraft_engine::doc::display_quality::DisplayQuality::Normal, &worker_progress)
            .unwrap();
        prepared
    });
    progress.cancel();
    release.send(()).unwrap();
    session.accept_commands(worker.join().unwrap()).unwrap();
    assert_eq!(session.model.state().bodies.len(), 17);
    assert!(session.model.state().bodies.iter().all(|body| body.cached_mesh().is_none()), "a stop must reach the parallel display workers");
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn accepted_plugin_sketch_exits_clear_the_window_tool() {
    for command in ["sketch.finish", "sketch.cancel"] {
        let (mut h, tx) = agent_harness();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.tool = crate::tools::Tool::for_command("sketch.line");
        assert!(h.app.tool.is_some());
        let root = plugin_package_for_worker_test(command);
        let path = root.join("sample");
        let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
        let open_args = json!({"sketch":sketch,"restore_marker":false}).to_string();
        let open = format!(
            "(func $open i32.const 2048 i32.const 11 i32.const 3072 i32.const {} i32.const 0 call $run)\n    (func $execute",
            open_args.len()
        );
        let fixture = include_str!("../../engine/src/plugin/fixture.wat").replace("\r\n", "\n");
        let component = |source: &str| {
            let wat = source
                .replace("\r\n", "\n")
                .replace("__PACKAGE__", package)
                .replace("__VERSION__", version)
                .replace("call $box\n      call $box", "call $open\n      call $box")
                .replacen("(func $execute (;3;)", &format!("{open} (;3;)"), 1)
                .replace("file.export", "sketch.edit")
                .replacen("    (@producers", &format!("    (data (i32.const 3072) \"{}\")\n    (@producers", open_args.replace('"', r"\22")), 1)
                .replace(
                    "i32.const 9\n      i32.const 1024\n      i32.const 33",
                    &format!("i32.const {}\n      i32.const 1024\n      i32.const 2", command.len()),
                )
                .replace("solid.box", command)
                .replace(r#"{\22length\22:2,\22width\22:3,\22height\22:4}"#, "{}");
            wat::parse_str(wat).unwrap()
        };
        let wasm = component(&fixture);
        assert_eq!(component(&fixture.replace('\n', "\r\n")), wasm, "fixture line endings must not change the invoked command");
        std::fs::write(path.join("plugin.wasm"), wasm).unwrap();
        let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path.join("plugin.json")).unwrap()).unwrap();
        manifest["runtime"]["commands"] = json!(["sketch.edit", command]);
        std::fs::write(path.join("plugin.json"), manifest.to_string()).unwrap();
        let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
        let request =
            ask(&tx, "engine.execute", json!({"command":"plugin.run","params":{"path":path,"entry":"make","approval":inspected["approval"]}}));
        let reply = reply_to(&mut h, &request);
        assert_eq!(reply["ok"], true, "{command}: {reply}");
        assert!(h.app.session.active_sketch.is_none());
        assert!(h.app.tool.is_none(), "{command} must perform sketch window cleanup");
        let _ = std::fs::remove_dir_all(root);
    }
}

/// A plugin's `drawing.create` and `drawing.open` show the drawing's sheet in the window once the
/// run is accepted, as the same commands sent directly do (#35874).
#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn an_accepted_plugin_drawing_command_shows_its_sheet() {
    for command in ["drawing.create", "drawing.open"] {
        let (mut h, tx) = agent_harness();
        h.app.preferences.design_sub_tab_sheets = true;
        // The plugin's drawing is in third angle, the template's: one made here isn't spoken of.
        h.app.preferences.warn_other_projection = true;
        h.app.preferences.default_projection = solidcraft_engine::geom::cell::Projection::First;
        let args = if command == "drawing.open" {
            // A drawing made directly, then the window back on the model.
            h.app.run("drawing.create", json!({"name":"Plate"})).unwrap();
            let model = h.app.docs.views.views().iter().find(|view| view.kind == solidcraft_views::ViewKind::Model).unwrap().id;
            crate::documents::view_activate(&mut h.app, model);
            json!({"drawing":"Plate"}).to_string()
        } else {
            "{}".to_owned()
        };
        h.frames(1);
        assert_eq!(h.app.docs.views.active().kind, solidcraft_views::ViewKind::Model, "{command}: starts on the model");
        let root = plugin_package_for_worker_test(&format!("sheet-{command}"));
        let path = root.join("sample");
        let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
        let wat = include_str!("../../engine/src/plugin/fixture.wat")
            .replace("\r\n", "\n")
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("call $box\n      call $box", "call $box")
            .replace(
                "i32.const 9\n      i32.const 1024\n      i32.const 33",
                &format!("i32.const {}\n      i32.const 1024\n      i32.const {}", command.len(), args.len()),
            )
            .replace("\"solid.box\"", &format!("\"{command}\""))
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, &format!("\"{}\"", args.replace('"', r"\22")));
        std::fs::write(path.join("plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
        let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path.join("plugin.json")).unwrap()).unwrap();
        manifest["runtime"]["commands"] = json!([command]);
        std::fs::write(path.join("plugin.json"), manifest.to_string()).unwrap();
        let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
        let request =
            ask(&tx, "engine.execute", json!({"command":"plugin.run","params":{"path":path,"entry":"make","approval":inspected["approval"]}}));
        let reply = reply_to(&mut h, &request);
        assert_eq!(reply["ok"], true, "{command}: {reply}");
        let open = h.app.session.open_drawing.expect("the plugin's drawing is open");
        let drawing = h.app.session.doc.drawing(open).unwrap();
        let shown = h.app.docs.views.active();
        assert_eq!(shown.kind, solidcraft_views::ViewKind::Sheet, "{command}: the window shows the sheet");
        assert_eq!(shown.subject.as_deref(), Some(crate::sheet_views::subject(drawing.id, drawing.sheets[0].id).as_str()), "{command}");
        h.frames(2);
        let notices = crate::drawing_workspace::projection_notices(&h.app);
        assert!(notices.is_empty(), "{command}: a drawing just made was not opened: {notices:?}");
        let _ = std::fs::remove_dir_all(root);
    }
}

/// A run's drawing steps show what the run left (#35874): a sheet the run closed again, or of a
/// drawing it deleted, is not shown, and the drawing stays closed.
#[test]
fn plugin_drawing_steps_show_only_the_sheets_the_run_left() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.design_sub_tab_sheets = true;
    // A drawing needs something to draw.
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    let made = h.app.run("drawing.create", json!({"name":"Plate"})).unwrap();
    h.app.run("drawing.close", json!({})).unwrap();
    h.frames(1);
    let sheet_views = |h: &crate::scenario::Harness| h.app.docs.views.views().iter().filter(|v| v.kind == solidcraft_views::ViewKind::Sheet).count();
    assert_eq!(sheet_views(&h), 0, "the close took the sheet");
    let (drawing, sheet) = (made["id"].clone(), made["sheets"][0]["id"].clone());
    let gone = solidcraft_engine::doc::ids::encode(u64::MAX - 7);
    h.app.status = None;
    crate::sheet_views::plugin_steps(
        &mut h.app,
        &json!({"drawing_steps": [
            {"command": "drawing.open", "drawing": drawing, "sheet": sheet},
            {"command": "drawing.close", "drawing": drawing},
            {"command": "drawing.create", "drawing": gone, "sheet": gone},
        ]}),
    );
    h.frames(1);
    assert_eq!(sheet_views(&h), 0, "no sheet of a drawing the run closed or does not have");
    assert_eq!(h.app.session.open_drawing, None, "the drawing stays closed");
    assert!(h.app.status.is_none(), "no error for a sheet the run left out: {:?}", h.app.status);
}

/// The agent's row of the operations panel and the rows queued behind it, as listed by
/// `ui.operations` (newest first).
fn agent_rows(h: &mut Harness) -> Vec<serde_json::Value> {
    let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
    let rows = listed["operations"].as_array().unwrap().clone();
    rows.into_iter().filter(|r| r["key"].as_str().is_some_and(|k| k.starts_with("agent"))).collect()
}

/// A design change waiting behind the agent's computing one is a row of its own until it runs,
/// and its X cancels just that one: answered as cancelled, never run, the others still run. A
/// request that does not change the design is no row.
#[test]
fn an_agent_request_waiting_its_turn_is_a_row_the_x_cancels() {
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    let boss = ask(&tx, "engine.execute", boss_step());
    let last = ask(
        &tx,
        "engine.execute",
        json!({"command": "solid.box", "params": {"corner": [70, 5, 10], "length": 5, "width": 5, "height": 5, "operation": "join"}}),
    );
    h.frames(1);
    assert!(h.app.agent_computing().is_some() && boss.try_recv().is_err());
    let rows = agent_rows(&mut h);
    let held: Vec<_> = rows.iter().filter(|r| r["queued"] == true).collect();
    assert!(held.len() == 2 && held.iter().all(|r| r["cancellable"] == true && !r["label"].as_str().unwrap().is_empty()), "{rows:?}");
    // The first one waiting (newest first: the last in the list) is the boss.
    let key = held[1]["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("agent:held:"));
    crate::operations::cancel(&mut h.app, &key).unwrap();
    let r = boss.try_recv().expect("answered at once");
    assert!(r["ok"] == false && r["cancelled"] == true, "{r}");
    assert_eq!(agent_rows(&mut h).iter().filter(|r| r["queued"] == true).count(), 1);
    assert_eq!(reply_to(&mut h, &hole)["ok"], true);
    assert_eq!(reply_to(&mut h, &last)["ok"], true);
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features + 2, "the hole and the last box; the boss never ran");
    assert!(agent_rows(&mut h).is_empty(), "all ran");
    // A request that only reads is no row of the agent's work.
    let (req, _reply) = crate::ControlRequest::new("ui.status", json!({}));
    h.app.control_held.push_back(req);
    assert!(agent_rows(&mut h).is_empty());
}

/// An agent's change to the design it names in `document`, or to the one in front when it names none,
/// lands there, also when the person opens a file while it computes: it waits for the file, which
/// then has its own tab in front. It changed the design just opened (#42338). With its design closed
/// meanwhile it is refused, and no other design changes.
#[test]
fn an_agents_change_stays_in_its_design_when_a_file_opens_meanwhile() {
    for case in 0..8 {
        let (batch, closed, names_it) = (case & 1 != 0, case & 2 != 0, case & 4 != 0);
        let (mut h, tx) = agent_harness();
        h.app.preferences.file_operations_wait = true;
        let opened = h.dir.join("opened.sc");
        let mut other = solidcraft_engine_app::session();
        other.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4})).unwrap();
        other.execute("file.save", &json!({"path": opened})).unwrap();
        let named = h.app.session.document_id.clone();
        let features = h.app.session.doc.features.len();
        h.app.run("file.new", json!({"new_tab": true})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let beside = h.app.session.document_id.clone();
        crate::documents::switch(&mut h.app, 0);
        until_settled(&mut h);
        assert_eq!(h.app.session.document_id, named);
        let mut request = if batch { json!({"commands": [second_hole(), boss_step()]}) } else { second_hole() };
        if names_it {
            request["document"] = json!(named);
        }
        let reply = ask(&tx, if batch { "engine.batch" } else { "engine.execute" }, request);
        h.frames(1);
        assert!(h.app.agent_computing().is_some(), "computed off the window thread");
        crate::file_load::begin(&mut h.app, opened.to_str().unwrap(), false);
        assert!(h.app.file_load_holds(), "the file is opening");
        h.app.wait_control_job_for_test();
        let ctx = h.ctx.clone();
        h.app.poll_control_jobs(&ctx);
        assert_eq!(h.app.control_held.len(), 1, "computed, it waits for the file");
        if closed {
            crate::documents::close(&mut h.app, 0, true);
            assert_eq!(h.app.session.document_id, beside, "its design is closed");
        }
        let reply = reply_to(&mut h, &reply);
        for _ in 0..500 {
            if !h.app.file_load.busy() {
                break;
            }
            h.frames(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        until_settled(&mut h);
        let designs: Vec<_> = crate::documents::open_sessions(&h.app).into_iter().map(|s| (s.document_id.clone(), s.doc.features.len())).collect();
        // Closing the design the file was opened from can end that open.
        assert!(if closed { !designs.is_empty() } else { designs.len() == 3 }, "{designs:?}: {reply}");
        for (id, now) in &designs {
            let want = if *id == named { features + 1 + usize::from(batch) } else { 1 };
            assert_eq!(*now, want, "batch {batch}, names it {names_it}, {id} (its design {named}, beside {beside}): {reply}");
        }
        assert_eq!(reply["ok"] == true, !closed, "{reply}");
        if closed {
            assert!(reply["error"].as_str().unwrap().contains(&named), "it names the design: {reply}");
        }
    }
}

/// An agent's change waits for a file, and the design it names is closed before it runs: it is
/// refused, also when another open design has the title it gave by then, or its id for a title
/// (#42338).
#[test]
fn an_agents_change_that_waits_never_goes_by_a_title_to_another_design() {
    for by_title in [true, false] {
        let (mut h, tx) = agent_harness();
        h.app.preferences.file_operations_wait = true;
        h.app.preferences.names_from_file = false;
        let opened = h.dir.join("opened.sc");
        let mut other = solidcraft_engine_app::session();
        other.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4})).unwrap();
        other.execute("file.save", &json!({"path": opened})).unwrap();
        h.app.run("file.new", json!({"new_tab": true})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let beside = h.app.session.document_id.clone();
        crate::documents::switch(&mut h.app, 0);
        std::sync::Arc::make_mut(&mut h.app.session.doc).name = "Bracket".into();
        until_settled(&mut h);
        let named = if by_title { "Bracket".to_owned() } else { h.app.session.document_id.clone() };
        crate::file_load::begin(&mut h.app, opened.to_str().unwrap(), false);
        assert!(h.app.file_load_holds(), "the file is opening");
        let mut request = second_hole();
        request["document"] = json!(named);
        let (req, reply) = crate::ControlRequest::new("engine.execute", request);
        tx.send(req).unwrap();
        let ctx = h.ctx.clone();
        h.app.drain_control(&ctx);
        assert_eq!(h.app.control_held.len(), 1, "it waits for the file");
        let slot = h.app.docs.background_mut().next().unwrap();
        std::sync::Arc::make_mut(&mut slot.session.doc).name = named.clone();
        crate::documents::close(&mut h.app, 0, true);
        assert_eq!(h.app.session.document_id, beside, "its design is closed");
        let reply = reply_to(&mut h, &reply);
        until_settled(&mut h);
        assert_eq!(reply["ok"], false, "by title {by_title}: {reply}");
        assert!(reply["error"].as_str().unwrap().contains("nothing was applied"), "{reply}");
        for s in crate::documents::open_sessions(&h.app) {
            assert_eq!(s.doc.features.len(), 1, "by title {by_title}, {}: {reply}", s.document_id);
        }
    }
}

/// An agent's change that names no design is refused when the person turns to another design and opens
/// a file while it computes: neither of those two changes, nor the one it was computed for (#42338).
#[test]
fn an_agents_unnamed_change_is_refused_after_a_turn_and_an_opened_file() {
    let (mut h, tx) = agent_harness();
    h.app.preferences.file_operations_wait = true;
    let opened = h.dir.join("opened.sc");
    let mut other = solidcraft_engine_app::session();
    other.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4})).unwrap();
    other.execute("file.save", &json!({"path": opened})).unwrap();
    h.app.run("file.new", json!({"new_tab": true})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    crate::documents::switch(&mut h.app, 0);
    until_settled(&mut h);
    let designs = |h: &Harness| -> Vec<(String, usize)> {
        crate::documents::open_sessions(&h.app).into_iter().map(|s| (s.document_id.clone(), s.doc.features.len())).collect()
    };
    let before = designs(&h);
    let reply = ask(&tx, "engine.execute", second_hole());
    h.frames(1);
    assert!(h.app.agent_computing().is_some(), "computed off the window thread");
    crate::documents::switch(&mut h.app, 1);
    crate::file_load::begin(&mut h.app, opened.to_str().unwrap(), false);
    assert!(h.app.file_load_holds(), "the file is opening");
    h.app.wait_control_job_for_test();
    let ctx = h.ctx.clone();
    h.app.poll_control_jobs(&ctx);
    let reply = reply_to(&mut h, &reply);
    until_settled(&mut h);
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("nothing was applied"), "{reply}");
    let after = designs(&h);
    for design in &before {
        assert!(after.contains(design), "{design:?} is as it was: {after:?} {reply}");
    }
    assert!(after.iter().all(|(id, n)| before.iter().any(|(b, _)| b == id) || *n == 1), "nor did the file's design change: {after:?}");
}

/// A batch waiting its turn is one row named for its commands ("Batch: Box, Cylinder"), and a
/// command named the way an MCP client names it reads as its label, in the panel and in the echo
/// the status line and the undo toast follow: never an id with `mcp` in it.
#[test]
fn waiting_agent_rows_and_echoes_name_commands_not_ids() {
    let (mut h, tx) = agent_harness();
    let _hole = ask(&tx, "engine.execute", second_hole());
    let _batch = ask(&tx, "engine.batch", json!({"commands": [boss_step(), second_hole(), boss_step()]}));
    h.frames(1);
    let rows = agent_rows(&mut h);
    let held: Vec<&str> = rows.iter().filter(|r| r["queued"] == true).filter_map(|r| r["label"].as_str()).collect();
    assert_eq!(held.len(), 1, "{rows:?}");
    assert!(held[0].ends_with("Batch: Box, Cylinder, Box") && !held[0].contains("solid."), "{held:?}");
    until_settled(&mut h);
    h.app.finish_command("mcp.solidcraft_solid_box", &Ok(json!({})));
    let echo = h.app.session.log.last().cloned().unwrap_or_default();
    assert!(echo.contains("Box") && !echo.contains("mcp"), "{echo}");
}

/// An agent that queues dozens of design changes still gets the operations panel: it shows the
/// first few waiting ones and one row standing for the rest, whose X cancels exactly those. Every
/// waiting one stays listed, and cancellable by its own key, over the control channel.
#[test]
fn many_waiting_agent_commands_keep_the_panel_and_fold_into_one_row() {
    use crate::operations::MAX_WAITING_SHOWN;
    let (mut h, tx) = agent_harness();
    let features = h.app.session.doc.features.len();
    let hole = ask(&tx, "engine.execute", second_hole());
    let waiting: Vec<_> = (0..40).map(|_| ask(&tx, "engine.execute", boss_step())).collect();
    h.frames(1);
    assert!(h.app.agent_computing().is_some());
    assert!(h.app.operations.panel_drew, "the panel is drawn with 40 commands waiting");
    let shown = h.app.operations.rows(crate::operations::frame_ms(&h.ctx)).count();
    assert_eq!(shown, 1 + MAX_WAITING_SHOWN + 1, "the computing one, the first waiting ones and the summary row");
    let rows = agent_rows(&mut h);
    assert_eq!(rows.iter().filter(|r| r["queued"] == true).count(), 40, "all of them stay listed");
    // The summary row's X cancels those past the shown ones, and only them.
    crate::operations::cancel(&mut h.app, "agent:held:more").unwrap();
    let status = h.app.status.as_ref().map(|s| s.0.clone());
    assert_eq!(status.as_deref(), Some("36 waiting commands canceled"), "one message for the whole action");
    for (i, w) in waiting.iter().enumerate() {
        match w.try_recv() {
            Ok(r) => assert!(i >= MAX_WAITING_SHOWN && r["cancelled"] == true, "{i}: {r}"),
            Err(_) => assert!(i < MAX_WAITING_SHOWN, "{i} was not answered"),
        }
    }
    assert_eq!(reply_to(&mut h, &hole)["ok"], true);
    for w in &waiting[..MAX_WAITING_SHOWN] {
        assert_eq!(reply_to(&mut h, w)["ok"], true);
    }
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features + 1 + MAX_WAITING_SHOWN, "none of the cancelled ones ran");
}

/// The summary row's X cancels the commands it stood for when it was drawn: a queue that moved
/// before the click does not pull in one that had a row of its own.
#[test]
fn the_summary_row_cancels_the_commands_it_was_drawn_for() {
    use crate::operations::MAX_WAITING_SHOWN;
    let (mut h, tx) = agent_harness();
    let hole = ask(&tx, "engine.execute", second_hole());
    let waiting: Vec<_> = (0..MAX_WAITING_SHOWN + 2).map(|_| ask(&tx, "engine.execute", boss_step())).collect();
    h.frames(1);
    // The first waiting one goes, with no frame between that and the click on the summary row.
    let rows = agent_rows(&mut h);
    let first = rows.iter().rfind(|r| r["queued"] == true).unwrap()["key"].as_str().unwrap().to_string();
    crate::operations::cancel(&mut h.app, &first).unwrap();
    crate::operations::cancel(&mut h.app, "agent:held:more").unwrap();
    let status = h.app.status.as_ref().map(|s| s.0.clone());
    assert_eq!(status.as_deref(), Some("2 waiting commands canceled"), "the two the row stood for");
    for (i, w) in waiting.iter().enumerate() {
        match w.try_recv() {
            Ok(r) => assert!((i == 0 || i >= MAX_WAITING_SHOWN) && r["cancelled"] == true, "{i}: {r}"),
            Err(_) => assert!((1..MAX_WAITING_SHOWN).contains(&i), "{i} was not answered"),
        }
    }
    assert_eq!(reply_to(&mut h, &hole)["ok"], true);
    for w in &waiting[1..MAX_WAITING_SHOWN] {
        assert_eq!(reply_to(&mut h, w)["ok"], true);
    }
    until_settled(&mut h);
}

/// Waiting rows stay in queue order with the summary row above them all, also when the queue
/// advances and a folded command unfolds into a row of its own.
#[test]
fn the_summary_row_stays_above_the_waiting_rows_when_one_unfolds() {
    use crate::operations::MAX_WAITING_SHOWN;
    let (mut h, tx) = agent_harness();
    let _hole = ask(&tx, "engine.execute", second_hole());
    let _waiting: Vec<_> = (0..MAX_WAITING_SHOWN + 2).map(|_| ask(&tx, "engine.execute", boss_step())).collect();
    h.frames(1);
    // The first waiting one (newest first: the last in the list) goes, and the next unfolds.
    let rows = agent_rows(&mut h);
    let first = rows.iter().rfind(|r| r["queued"] == true).unwrap()["key"].as_str().unwrap().to_string();
    crate::operations::cancel(&mut h.app, &first).unwrap();
    h.frames(1);
    let shown: Vec<_> = h.app.operations.rows(crate::operations::frame_ms(&h.ctx)).map(|(r, _)| (r.key.clone(), r.label.clone(), r.queued)).collect();
    assert_eq!(shown.last().map(|r| r.0.as_str()), Some("agent:held:more"), "the summary row is the top one: {shown:?}");
    // Those still waiting: the cancelled one is fading out, no longer queued (fully opaque on the
    // frame it went, since its fade starts on that frame's clock).
    let live: Vec<_> = shown.iter().filter(|r| r.0.starts_with("agent:held:") && r.0 != "agent:held:more" && r.2).collect();
    let places: Vec<_> = live.iter().map(|r| r.1.split('.').next().unwrap().to_string()).collect();
    assert_eq!(places, (1..=MAX_WAITING_SHOWN).map(|n| n.to_string()).collect::<Vec<_>>(), "in queue order: {shown:?}");
}

#[cfg(not(target_arch = "wasm32"))]
fn form_validation_harness(prepared: bool) -> (Harness, std::sync::Arc<solidcraft_engine::forms_prototype::validation::Input>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[1,1,1],"levels":0})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = false;
    let input = std::sync::Arc::new(solidcraft_engine::forms_prototype::validation::Input::capture(&h.app.session).unwrap());
    if prepared {
        crate::forms_prototype::install_validation_input_for_test(&mut h.app, input.clone());
    }
    (h, input)
}

#[cfg(not(target_arch = "wasm32"))]
fn request_form_validation(h: &mut Harness, method: &str, params: serde_json::Value) -> std::sync::mpsc::Receiver<serde_json::Value> {
    let (req, reply) = crate::ControlRequest::new(method, params);
    assert!(h.app.offload_control(&egui::Context::default(), req).is_none());
    reply
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_reads_pin_the_prepared_input_without_waiting_or_mutating_later_edits() {
    let (mut h, input) = form_validation_harness(true);
    let expected =
        serde_json::to_value(input.check(&solidcraft_engine::schema::forms_prototype::Validate { tolerance: Some(0.01) }).unwrap()).unwrap();
    h.app.apply_off_thread = Some(Duration::from_secs(10));
    let reply = request_form_validation(
        &mut h,
        "engine.execute",
        json!({"command":"form.prototype.validate","params":{"tolerance":0.01},"param_check":"strict"}),
    );
    assert_eq!(h.app.control_answering.len(), 1, "the special read never consumes within_wait, even if already completed");
    assert!(h.app.control_form_validation.is_empty());
    let p = h.app.session.forms_prototype.as_ref().unwrap().control_positions()[0];
    h.app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z+1.0]]})).unwrap();
    let edited = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
    h.app.finish_control_answers_for_test().unwrap();
    let answer = reply.recv().unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["param_check"], "strict");
    assert_eq!(answer["result"], expected, "an immutable old read is allowed to finish after a later edit");
    assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), edited);
    assert_eq!(h.app.session.param_check, solidcraft_engine::schema::ParamCheck::Off);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_waiting_preparation_refuses_changed_sources_documents_and_producer_errors() {
    for case in 0..3 {
        let (mut h, input) = form_validation_harness(false);
        let reply =
            request_form_validation(&mut h, "command", json!({"id":"form.prototype.validate","params":{"tolerance":0.01},"param_check":"warn"}));
        assert_eq!(h.app.control_form_validation.len(), 1);
        assert!(h.app.control_answering.is_empty());
        match case {
            0 => {
                let p = h.app.session.forms_prototype.as_ref().unwrap().control_positions()[0];
                h.app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z+1.0]]})).unwrap();
            }
            1 => {
                h.app.session = solidcraft_engine_app::session();
                h.app
                    .session
                    .execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[1,1,1],"levels":0}))
                    .unwrap();
            }
            _ => {}
        }
        let stamp = solidcraft_engine::forms_prototype::validation::Stamp::current(&h.app.session).unwrap();
        let before = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
        h.app.advance_form_validation_for_test(Some(&stamp), Some(&input), (case == 2).then_some("producer stopped"));
        let answer = reply.recv().unwrap();
        assert_eq!(answer["ok"], false, "case {case}: {answer}");
        assert_eq!(answer["param_check"], "warn");
        assert!(answer["error"].as_str().unwrap().contains(if case == 2 { "producer stopped" } else { "source changed" }));
        assert!(h.app.control_form_validation.is_empty());
        assert!(h.app.control_answering.is_empty());
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), before);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_waiting_for_slots_keeps_the_original_ready_arc_and_ui_requests_answer() {
    let (mut h, input) = form_validation_harness(true);
    let expected =
        serde_json::to_value(input.check(&solidcraft_engine::schema::forms_prototype::Validate { tolerance: Some(0.01) }).unwrap()).unwrap();
    let held: Vec<_> = (0..4).map(|_| h.app.hold_form_answer_for_test(None)).collect();
    let count = std::sync::Arc::strong_count(&input);
    let reply = request_form_validation(&mut h, "engine.execute", json!({"command":"form.prototype.validate","params":{"tolerance":0.01}}));
    assert_eq!(h.app.control_answering.len(), 4);
    assert_eq!(h.app.control_form_validation.len(), 1);
    assert!(std::sync::Arc::strong_count(&input) > count, "the awaiting read owns its prepared source");
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let inspect = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert_eq!(inspect.try_recv().unwrap()["ok"], true, "inspection answers while all answer slots are held");
    assert_eq!(h.app.control_form_validation.len(), 1);
    h.app.session.execute("form.prototype.close", &json!({})).unwrap();
    let after = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
    for (done, _) in held {
        done.send(Some(json!({"ok":true}))).unwrap();
    }
    h.app.finish_control_answers_for_test().unwrap();
    h.app.advance_form_validation_for_test(None, None, None);
    assert_eq!(h.app.control_answering.len(), 1, "a captured read does not retarget or refuse a later document");
    h.app.finish_control_answers_for_test().unwrap();
    let answer = reply.recv().unwrap();
    assert_eq!(answer["result"], expected);
    assert!(answer.get("param_check").is_none());
    assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), after);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_awaiting_queue_is_bounded_and_cancelled_chats_never_launch() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let (mut h, input) = form_validation_harness(true);
    let held: Vec<_> = (0..4).map(|_| h.app.hold_form_answer_for_test(None)).collect();
    let turn = Arc::new(AtomicBool::new(true));
    let mut replies = Vec::new();
    for _ in 0..256 {
        let (mut req, reply) = crate::ControlRequest::new("engine.execute", json!({"command":"form.prototype.validate","params":{}}));
        req.chat_turn = Some(turn.clone());
        assert!(h.app.offload_control(&egui::Context::default(), req).is_none());
        replies.push(reply);
    }
    let overflow = request_form_validation(&mut h, "command", json!({"command":"form.prototype.validate","params":{},"param_check":"strict"}));
    let answer = overflow.recv().unwrap();
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["param_check"], "strict");
    assert!(answer["error"].as_str().unwrap().contains("maximum 256"));
    assert_eq!(h.app.control_form_validation.len(), 256);
    assert_eq!(h.app.control_answering.len(), 4);
    turn.store(false, Ordering::Relaxed);
    let stamp = solidcraft_engine::forms_prototype::validation::Stamp::current(&h.app.session).unwrap();
    h.app.advance_form_validation_for_test(Some(&stamp), Some(&input), None);
    assert!(h.app.control_form_validation.is_empty());
    for reply in replies {
        assert_eq!(reply.recv().unwrap(), crate::control::cancelled_chat_response());
    }
    assert_eq!(h.app.control_answering.len(), 4, "none of the dropped chat reads starts a worker");
    for (done, _) in held {
        done.send(Some(json!({"ok":true}))).unwrap();
    }
    h.app.finish_control_answers_for_test().unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_ticket_cancellation_drops_a_waiting_read() {
    let (mut h, input) = form_validation_harness(true);
    let held: Vec<_> = (0..4).map(|_| h.app.hold_form_answer_for_test(None)).collect();
    let (req, reply) = crate::ControlRequest::new("engine.execute", json!({"command":"form.prototype.validate","params":{}}));
    let ticket = req.ticket.clone();
    assert!(h.app.offload_control(&egui::Context::default(), req).is_none());
    assert_eq!(h.app.control_form_validation.len(), 1);

    assert_eq!(ticket.cancel(), crate::control_job::Cancel::Stopped { writes_file: false });
    let stamp = solidcraft_engine::forms_prototype::validation::Stamp::current(&h.app.session).unwrap();
    h.app.advance_form_validation_for_test(Some(&stamp), Some(&input), None);
    assert!(h.app.control_form_validation.is_empty());
    assert_eq!(h.app.control_answering.len(), 4);
    let cancelled = reply.try_recv().unwrap();
    assert_eq!(cancelled["stopped"], true);
    assert!(!cancelled["error"].as_str().unwrap().contains("file"));

    for (done, _) in held {
        done.send(Some(json!({"ok":true}))).unwrap();
    }
    h.app.finish_control_answers_for_test().unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn cancelled_form_cad_control_workers_drain_before_releasing_their_answer_slots() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let (mut h, _) = form_validation_harness(true);
    let turn = Arc::new(AtomicBool::new(true));
    let held: Vec<_> = (0..4).map(|_| h.app.hold_form_answer_for_test(Some(turn.clone()))).collect();
    turn.store(false, Ordering::Relaxed);
    let ctx = egui::Context::default();
    h.app.poll_control_jobs(&ctx);
    for (_, reply) in &held {
        assert_eq!(reply.recv().unwrap(), crate::control::cancelled_chat_response());
    }
    h.app.poll_control_jobs(&ctx);
    for (_, reply) in &held {
        assert!(reply.try_recv().is_err(), "a chat cancellation is answered once");
    }
    assert_eq!(h.app.control_answering.len(), 4, "cancelled CPU jobs still own the four slots");
    let reply = request_form_validation(&mut h, "engine.execute", json!({"command":"form.prototype.validate","params":{"tolerance":0.01}}));
    assert_eq!(h.app.control_form_validation.len(), 1);
    for (done, _) in held {
        done.send(Some(json!({"ok":true}))).unwrap();
    }
    h.app.poll_control_jobs(&ctx);
    assert!(h.app.control_form_validation.is_empty());
    assert_eq!(h.app.control_answering.len(), 1);
    h.app.finish_control_answers_for_test().unwrap();
    assert_eq!(reply.recv().unwrap()["ok"], true);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_spawn_failure_and_scope_metadata_errors_never_run_synchronously() {
    let (mut h, _) = form_validation_harness(true);
    let held: Vec<_> = (0..4).map(|_| h.app.hold_form_answer_for_test(None)).collect();
    let before = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
    let root = h.dir.to_string_lossy().into_owned();
    let reply = request_form_validation(
        &mut h,
        "command",
        json!({"command":"form.prototype.validate","params":{},"allow_paths":[root],"param_check":"warn"}),
    );
    for (done, _) in held {
        done.send(Some(json!({"ok":true}))).unwrap();
    }
    h.app.finish_control_answers_for_test().unwrap();
    let scope = h.app.fail_form_validation_spawn_for_test().unwrap().unwrap();
    assert!(scope.check(&root).is_ok(), "the original validated folder scope reaches the launcher");
    let answer = reply.recv().unwrap();
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["param_check"], "warn");
    assert!(answer["error"].as_str().unwrap().contains("could not start"));
    assert!(h.app.control_answering.is_empty());
    assert!(h.app.control_form_validation.is_empty());
    for (params, text) in [
        (json!({"command":"form.prototype.validate","params":{},"allow_paths":false,"param_check":"strict"}), "allow_paths"),
        (json!({"command":"form.prototype.validate","params":{},"allow_paths":false,"param_check":"loud"}), "param_check"),
    ] {
        let reply = request_form_validation(&mut h, "engine.execute", params).recv().unwrap();
        assert_eq!(reply["ok"], false);
        assert!(reply["error"].as_str().unwrap().contains(text));
        assert!(reply.get("param_check").is_none(), "metadata errors match control::handle before dispatch_checked");
    }
    assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), before);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_checks_keep_canonical_schema_levels_and_headless_compatibility() {
    use solidcraft_engine::schema::ParamCheck;
    for (level, params) in [
        (ParamCheck::Strict, json!({"tolerance":0.01})),
        (ParamCheck::Strict, json!({"tolerence":0.01})),
        (ParamCheck::Warn, json!({"tolerence":0.01})),
        (ParamCheck::Off, json!({"tolerance":"invalid"})),
    ] {
        let (mut h, _) = form_validation_harness(true);
        h.app.session.param_check = level;
        let canonical = h.app.session.execute("form.prototype.validate", &params);
        let before = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
        let reply = request_form_validation(
            &mut h,
            "engine.execute",
            json!({"command":"form.prototype.validate","params":params,"param_check":level.name()}),
        );
        h.app.finish_control_answers_for_test().unwrap();
        let answer = reply.recv().unwrap();
        assert_eq!(answer["param_check"], level.name());
        match canonical {
            Ok(result) => {
                assert_eq!(answer["ok"], true);
                assert_eq!(answer["result"], result);
            }
            Err(error) => {
                assert_eq!(answer["ok"], false);
                assert_eq!(answer["error"], error.to_string());
            }
        }
        assert_eq!(h.app.session.param_check, level);
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), before);
    }
    let (mut h, _) = form_validation_harness(false);
    h.app.apply_off_thread = None;
    let (req, reply) = crate::ControlRequest::new("engine.execute", json!({"command":"form.prototype.validate","params":{"tolerance":0.01}}));
    let req = h.app.offload_control(&egui::Context::default(), req).expect("headless callers keep the existing direct execution path");
    h.app.run_control(&egui::Context::default(), req);
    assert_eq!(reply.recv().unwrap()["ok"], true);
    assert!(h.app.control_form_validation.is_empty());
    assert!(h.app.control_answering.is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn form_cad_control_honours_the_scoped_host_check_once_and_restores_effective_parameters() {
    use solidcraft_engine::schema::ParamCheck;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    for panic in [false, true] {
        let (mut h, _) = form_validation_harness(true);
        let root = h.dir.to_string_lossy().into_owned();
        let folder = root.clone();
        let uid = h.app.session.uid;
        let source = h.app.session.forms_prototype.as_ref().unwrap().source_revision();
        let calls = Arc::new(AtomicUsize::new(0));
        let called = calls.clone();
        h.app.session.set_command_check(Some(Arc::new(move |id, params, session| {
            called.fetch_add(1, Ordering::Relaxed);
            assert_eq!(id, "form.prototype.validate");
            assert_eq!(params, &json!({"tolerance":0.01}));
            assert_eq!(session.uid, uid);
            assert_eq!(session.forms_prototype.as_ref().unwrap().source_revision(), source);
            assert_eq!(session.param_check, ParamCheck::Strict);
            assert!(solidcraft_engine::io::vfs::current_scope().unwrap().check(&folder).is_ok());
            if panic {
                panic!("deliberate host query check panic");
            }
            Err("host policy refused this CAD check".into())
        })));
        let before = solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap();
        let answer = request_form_validation(
            &mut h,
            "engine.execute",
            json!({"command":"form.prototype.validate","params":{"tolerance":0.01},"allow_paths":[root],"param_check":"strict"}),
        )
        .recv()
        .unwrap();
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["param_check"], "strict");
        assert!(answer["error"].as_str().unwrap().contains(if panic { "host's command check failed" } else { "host policy refused" }));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(h.app.session.param_check, ParamCheck::Off);
        assert!(h.app.control_answering.is_empty());
        assert!(h.app.control_form_validation.is_empty());
        assert!(solidcraft_engine::io::vfs::current_scope().is_none());
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&h.app.session).unwrap(), before);
    }
}

/// A plugin run is a row of the operations panel named for the plugin and its entry, and its X
/// stops it: nothing of it lands.
#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn a_plugin_run_is_an_operation_named_for_the_plugin_and_its_x_stops_it() {
    let (mut h, tx) = agent_harness();
    let root = plugin_package_for_worker_test("operations");
    let path = root.join("sample").to_string_lossy().into_owned();
    let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let before = h.app.session.doc.to_json();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    let reply = ask(&tx, "engine.execute", json!({"command":"plugin.run","params":{"path":path,"approval":inspected["approval"],"entry":"make"}}));
    h.frames(1);
    let rows = crate::operations::current(&h.app);
    let row = rows.iter().find(|r| r.key == "agent").expect("the run is an operation");
    assert_eq!(row.label, "sample: make");
    crate::operations::cancel(&mut h.app, "agent").unwrap();
    let response = reply_to(&mut h, &reply);
    assert_eq!((response["ok"].clone(), response["stopped"].clone()), (json!(false), json!(true)), "{response}");
    release.send(()).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    let _ = std::fs::remove_dir_all(root);
}

/// A block whose length is the parameter `len` (60 mm), with a boss and a hole placed by `len`: a
/// change of `len` recomputes every feature. Every command computes off the window thread.
fn block_of_len() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "len", "expression": "60 mm"})).unwrap();
    for (id, p) in [
        ("solid.box", json!({"length": "len", "width": 20, "height": 10})),
        ("solid.box", json!({"corner": ["len / 2", 5, 10], "length": 10, "width": 10, "height": 5, "operation": "join"})),
        ("solid.cylinder", json!({"base": ["len / 2 + 5", 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut"})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    h
}

fn len(h: &Harness) -> Option<String> {
    h.app.session.doc.param("len").map(|p| p.expr.clone())
}

fn volume_at_len(h: &mut Harness, mm: f64) -> f64 {
    let v = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    v - (mm * 200.0 + 500.0 - std::f64::consts::PI * 4.0 * 15.0)
}

/// Hold the work of the heavy commands started from here on until the sender is dropped. A key
/// press or a click takes several frames, and this design computes in a moment: on a busy
/// machine the work was in before the test looked, where it expects the app to be computing.
fn hold_work(h: &mut Harness) -> std::sync::mpsc::Sender<()> {
    let (release, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    release
}

/// A parameter changed in the Parameters dialog computes off the window thread (#6777): the
/// design stays as it was while the window goes on, saying it computes, the row shows the
/// expression being applied, and the change is in once computed.
#[test]
fn a_parameter_changed_in_the_dialog_computes_off_the_window_thread() {
    let mut h = block_of_len();
    // The toast says it (with the operations panel on, its row does).
    h.app.preferences.operations_panel = false;
    h.step(&json!({"start": "parameters.change"})).unwrap();
    h.frames(4);
    let release = hold_work(&mut h);
    h.run(&json!([{"click": {"handle": "param:len"}}, {"key": "A", "cmd": true}, {"text": "70 mm"}, {"key": "Enter"}])).unwrap();
    assert!(h.app.computing_since().is_some(), "computing");
    assert_eq!(len(&h).as_deref(), Some("60 mm"), "the design is as it was while it computes");
    let applying = h.app.params.as_ref().and_then(|d| d.applying.get("len").cloned());
    assert_eq!(applying.as_deref(), Some("70 mm"), "the row shows the expression it applies");
    h.frames(1);
    assert!(crate::scenario::rect_of("toast:computing").is_some(), "the window says it computes");
    drop(release);
    until_settled(&mut h);
    assert_eq!(len(&h).as_deref(), Some("70 mm"));
    assert!(volume_at_len(&mut h, 70.0).abs() < 1.0);
    h.frames(1);
    assert!(h.app.params.as_ref().is_some_and(|d| d.applying.is_empty() && d.editing.is_empty()), "nothing left pending");
}

/// Edits held for Apply (#9279) go in one change, off the window thread too.
#[test]
fn held_parameter_edits_applied_compute_off_the_window_thread() {
    let mut h = block_of_len();
    h.app.preferences.parameters_apply_live = false;
    h.step(&json!({"start": "parameters.change"})).unwrap();
    h.frames(4);
    h.run(&json!([{"click": {"handle": "param:len"}}, {"key": "A", "cmd": true}, {"text": "80 mm"}, {"key": "Enter"}])).unwrap();
    h.frames(2);
    assert_eq!(h.app.params.as_ref().and_then(|d| d.editing.get("len").cloned()).as_deref(), Some("80 mm"), "held for Apply");
    let release = hold_work(&mut h);
    h.step(&json!({"click": {"handle": "dialog:apply"}})).unwrap();
    assert!(h.app.computing_since().is_some(), "computing");
    assert_eq!(len(&h).as_deref(), Some("60 mm"));
    drop(release);
    until_settled(&mut h);
    assert_eq!(len(&h).as_deref(), Some("80 mm"));
    assert!(volume_at_len(&mut h, 80.0).abs() < 1.0);
}

/// A configuration activated in the configurations table computes off the window thread too.
#[test]
fn a_configuration_activated_computes_off_the_window_thread() {
    let mut h = block_of_len();
    h.app.run("config.configure", json!({"params": ["len"]})).unwrap();
    h.app.run("config.row", json!({"name": "Long", "values": {"len": "80 mm"}})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    let release = hold_work(&mut h);
    h.step(&json!({"click": {"handle": "config:activate:Long"}})).unwrap();
    assert!(h.app.computing_since().is_some(), "computing");
    assert_ne!(h.app.session.doc.configs.active.as_deref(), Some("Long"), "not active while it computes");
    drop(release);
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert_eq!(len(&h).as_deref(), Some("80 mm"));
    assert!(volume_at_len(&mut h, 80.0).abs() < 1.0);
}

/// Cancel puts back a live edit that computed off the window thread (#15377, #6777), whether it
/// is in already or still computing when Cancel is clicked.
#[test]
fn cancel_puts_back_a_parameter_change_computed_off_the_window_thread() {
    for in_before_cancel in [true, false] {
        let mut h = block_of_len();
        h.app.preferences.parameters_apply_live = true;
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.frames(4);
        let mut release = Some(hold_work(&mut h));
        h.run(&json!([{"click": {"handle": "param:len"}}, {"key": "A", "cmd": true}, {"text": "70 mm"}, {"key": "Enter"}])).unwrap();
        assert!(h.app.computing_since().is_some(), "computing");
        if in_before_cancel {
            release.take();
            until_settled(&mut h);
            assert_eq!(len(&h).as_deref(), Some("70 mm"), "the edit is in");
        }
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        assert!(h.app.params.is_none(), "Cancel closes the dialog");
        release.take();
        until_settled(&mut h);
        assert_eq!(len(&h).as_deref(), Some("60 mm"), "Cancel puts the edit back (in before Cancel: {in_before_cancel})");
        assert!(volume_at_len(&mut h, 60.0).abs() < 1.0);
    }
}

/// #15333: an agent's interference check of a motion study ran on the window thread, so a slow
/// pair froze the window until the app was closed as not responding (the session then ended
/// without a clean exit). The check only reads the design, so it is read on a copy now, as
/// `inspect.interference` is, and answers from there.
#[test]
fn an_interference_check_of_a_motion_study_is_read_on_a_copy() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("A", 0), ("B", 20)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.ground", json!({"occurrence": "A:1", "grounded": true})).unwrap();
    h.app.run("joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"})).unwrap();
    h.app.run("joint.drive", json!({"joint": "Rail", "value": 10})).unwrap();
    h.app.run("motion.study", json!({"name": "Push", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 10], [15, -5]]}]})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let check = ask(&tx, "engine.execute", json!({"command": "motion.interference", "params": {"study": "Push"}}));
    h.frames(1);
    assert_eq!(h.app.control_answering.len(), 1, "read on a copy, off the window thread");
    let r = reply_to(&mut h, &check);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["result"]["study"], json!("Push"), "{r}");
    // B slides into A over the study: they collide from step 11 on.
    let hits = r["result"]["collisions"].as_array().cloned().unwrap_or_default();
    assert_eq!(hits.len(), 1, "{r}");
    assert_eq!((&hits[0]["a"], &hits[0]["first_step"]), (&json!("A:1"), &json!(11.0)), "{r}");
}

/// Sweeps (unless `apply: true`), joint limit searches, motion plots and cable route checks only
/// read the design, so they answer on a copy even with `agent_off_thread` off, matching the window
/// thread and leaving the design and undo stack untouched.
#[test]
fn motion_sweeps_limits_plots_and_route_checks_are_read_on_a_copy() {
    fn untimed(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(o) => {
                serde_json::Value::Object(o.iter().filter(|(k, _)| *k != "ms" && !k.ends_with("_ms")).map(|(k, v)| (k.clone(), untimed(v))).collect())
            }
            serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(untimed).collect()),
            _ => v.clone(),
        }
    }

    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("A", 0), ("B", 20)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.ground", json!({"occurrence": "A:1", "grounded": true})).unwrap();
    h.app.run("joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"})).unwrap();
    h.app.run("joint.drive", json!({"joint": "Rail", "value": 10})).unwrap();
    h.app.run("motion.study", json!({"name": "Push", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 10], [15, -5]]}]})).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = false;

    let readings = [
        ("joint.sweep", json!({"joint": "Rail", "from": 10, "to": -5, "step": 1})),
        ("joint.sweep", json!({"joint": "Rail", "from": 10, "to": -5, "step": 1, "apply": false})),
        ("joint.find_limits", json!({"joint": "Rail", "step": 1})),
        ("motion.plot", json!({"study": "Push"})),
        (
            "route.check",
            json!({"anchors": [{"occurrence": "A:1", "point": [10, 5, 5]}, {"occurrence": "B:1", "point": [20, 5, 5]}], "study": "Push", "samples": 4}),
        ),
    ];
    for (id, params) in readings {
        let here = h.app.run(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
        let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let (req, reply) = crate::ControlRequest::new("engine.execute", json!({"command": id, "params": params}));
        assert!(crate::control_job::copy_read_for(&h.app.session, &req).is_some(), "{id} is read on a copy");
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App).is_none(), "{id} left the window thread");
        assert_eq!(h.app.control_answering.len(), 1, "{id} computing on a copy off the window thread");
        let mut beside = None;
        for _ in 0..3000 {
            h.app.poll_control_jobs(&h.ctx);
            beside = reply.try_recv().ok();
            if beside.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let beside = beside.unwrap_or_else(|| panic!("{id} answered"));
        assert_eq!(beside["ok"], true, "{id}: {beside}");
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{id}");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "{id} left the design as it was");
        assert_eq!(history, h.app.session.undo.len(), "{id}");
    }

    let (applied, _reply) = crate::ControlRequest::new(
        "engine.execute",
        json!({"command": "joint.sweep", "params": {"joint": "Rail", "from": 10, "to": -5, "step": 1, "apply": true}}),
    );
    assert!(crate::control_job::copy_read_for(&h.app.session, &applied).is_none(), "applying a joint sweep changes the design: it runs here");
}

/// #20484: `drawing.view.snapshot`, an automatic drawing's `drawing.scene`, and `drawing.export`
/// run on a copy off the window thread so large-assembly hidden-line projection does not block the
/// control channel; `ui.*` answers meanwhile and the replies match running on the window thread.
#[test]
fn drawing_snapshot_scene_and_export_answer_on_a_copy_without_blocking_control() {
    let (mut h, tx) = agent_harness();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150, 150]})).unwrap();

    let untimed_stats = |mut v: serde_json::Value| {
        if let Some(stats) = v.pointer_mut("/stats").and_then(serde_json::Value::as_object_mut) {
            for k in ["prepare_ms", "projection_ms", "occlusion_ms"] {
                stats.remove(k);
            }
        }
        if let Some(views) = v.pointer_mut("/views").and_then(serde_json::Value::as_array_mut) {
            for view in views {
                if let Some(stats) = view.pointer_mut("/stats").and_then(serde_json::Value::as_object_mut) {
                    for k in ["prepare_ms", "projection_ms", "occlusion_ms"] {
                        stats.remove(k);
                    }
                }
            }
        }
        v
    };

    let snapshot_here = untimed_stats(h.app.run("drawing.view.snapshot", json!({"view": "front"})).unwrap());
    let scene_here = untimed_stats(h.app.run("drawing.scene", json!({"sheet": "Sheet 1"})).unwrap());
    let export_here = untimed_stats(h.app.run("drawing.export", json!({"sheet": "Sheet 1", "format": "svg"})).unwrap());

    let snapshot = ask(&tx, "engine.execute", json!({"command": "drawing.view.snapshot", "params": {"view": "front"}}));
    let scene = ask(&tx, "engine.execute", json!({"command": "drawing.scene", "params": {"sheet": "Sheet 1"}}));
    let export = ask(&tx, "engine.execute", json!({"command": "drawing.export", "params": {"sheet": "Sheet 1", "format": "svg"}}));
    let view = ask(&tx, "ui.inspect", json!({}));
    h.frames(1);
    assert!(view.try_recv().is_ok_and(|v| v["ok"] == true), "ui.* answered while drawing commands ran");
    // `drawing.view.snapshot` and `drawing.scene` run on copies in `control_answering`;
    // `drawing.export` is dispatched off-thread through `file_load`.
    assert_eq!(h.app.control_answering.len(), 2, "snapshot and scene answered on copies");

    let r = reply_to(&mut h, &snapshot);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(untimed_stats(r["result"].clone()), snapshot_here);
    let r = reply_to(&mut h, &scene);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(untimed_stats(r["result"].clone()), scene_here);
    let r = reply_to(&mut h, &export);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(untimed_stats(r["result"].clone()), export_here);
    assert!(h.app.control_answering.is_empty());
}

#[test]
fn design_notifications_coalesce_changes_during_a_running_listener() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    app.now = 0.11;
    let (send, done) = std::sync::mpsc::channel();
    let mut reply = None;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |scratch, _| {
        assert_eq!(scratch.plugin_state.listener_open_plugins, Some(Default::default()));
        reply = Some(scratch.plugin_state);
        Some(done)
    });
    for index in 0..3 {
        app.now = 0.12 + f64::from(index) * 0.01;
        app.run("document.metadata.set", json!({"key":"description","value":format!("Change {index}")})).unwrap();
    }
    app.now = 0.3;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        panic!("an active listener must not spawn another call");
    });
    send.send(reply.unwrap()).unwrap();
    let latest = app.session.design_token();
    let (send, done) = std::sync::mpsc::channel();
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |scratch, token| {
        assert_eq!(token, Some(latest));
        send.send(scratch.plugin_state).unwrap();
        Some(done)
    });
    crate::plugin_events::drain(&mut app).unwrap();
    app.now = 1.0;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        panic!("the coalesced follow-up must drain the entire burst");
    });
}

#[test]
fn listener_panel_adoption_budgets_the_panels_still_open_at_completion() {
    use solidcraft_engine::plugin::{PanelPackage, ui};
    fn package(panels: usize) -> PanelPackage {
        let mut data = std::collections::BTreeMap::new();
        for index in 0..panels {
            let mut panel = ui::PanelData::default();
            panel.set_data(&[ui::Datum { path: "/text".into(), value: ui::UiValue::Text("x".repeat(900 * 1024)) }]).unwrap();
            // Leave updates pending: those bytes count before the next rendering frame.
            data.insert(format!("panel{index}"), panel);
        }
        PanelPackage {
            name: "Budget test".into(),
            approval: "approved".into(),
            declarations: ui::Declarations::default(),
            data,
            visible: Default::default(),
            visibility_revision: Default::default(),
        }
    }
    let mut h = Harness::new();
    for (id, count) in [("a", 8), ("b", 8), ("c", 1)] {
        h.app.session.plugin_state.panels.insert(id.into(), package(count));
        h.app
            .preferences
            .plugin_grants
            .insert(id.into(), solidcraft_engine::plugin::Grants { package_hash: Some("approved".into()), ..Default::default() });
    }
    let mut result = h.app.session.plugin_state.clone();
    result.grants = h.app.preferences.plugin_grants.clone();
    result.panels.insert("a".into(), package(1));
    result.panels.insert("c".into(), package(8));
    let all_open = ["a", "b", "c"].into_iter().map(String::from).collect();
    let candidate = crate::plugin_events::panel_candidate(&h.app, &result, &all_open).unwrap();
    assert_eq!(candidate.plugin_state.panels, result.panels, "all-open results are adopted unchanged");
    let before = h.app.session.plugin_state.panels.clone();
    let remaining = ["b", "c"].into_iter().map(String::from).collect();
    assert!(crate::plugin_events::panel_candidate(&h.app, &result, &remaining).is_none(), "keeping A's live data would exceed 16 MiB");
    assert_eq!(h.app.session.plugin_state.panels, before, "rejected candidates publish nothing");
    // A worker retried with A closed must keep its eight live panels in its budget.
    result.panels = before.clone();
    let candidate = crate::plugin_events::panel_candidate(&h.app, &result, &remaining).unwrap();
    assert_eq!(candidate.plugin_state.panels, before);
}

/// An agent's `timeline.compute_all` builds the design again from nothing beside the window, and
/// the run on the window thread takes what that rebuild made: it builds nothing again (the whole
/// rebuild ran on the window, frozen for seconds, minutes on a large assembly).
#[test]
fn compute_all_is_built_beside_the_window_and_not_again_on_it() {
    let mut direct = block_boss_hole();
    let want = direct.app.run("timeline.compute_all", json!({})).unwrap();
    let (mut h, tx) = agent_harness();
    h.frames(2);
    let rebuild = ask(&tx, "engine.execute", json!({"command": "timeline.compute_all", "params": {}}));
    let r = reply_to(&mut h, &rebuild);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(h.app.session.model.recomputed, 0, "nothing built again on the window thread");
    for key in ["features", "errors"] {
        assert_eq!(r["result"][key], want[key], "{key}: {r}");
    }
    assert_eq!(want["features"], 3, "{want}");
    assert!((volume(&mut h) - volume(&mut direct)).abs() < 1e-6, "the same design");
}

#[test]
fn design_listener_result_survives_camera_movement() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    app.now = 0.11;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |scratch, _| {
        let (send, done) = std::sync::mpsc::channel();
        let mut state = scratch.plugin_state;
        state.listener_failures.insert("sample".into(), "design diagnostic".into());
        send.send(state).unwrap();
        Some(done)
    });
    app.cam.yaw += 0.5;
    crate::plugin_events::drain(&mut app).unwrap();
    assert_eq!(app.session.plugin_state.listener_failures.get("sample").map(String::as_str), Some("design diagnostic"));
}

/// A design saved in `folder` that links the plates `a.sc` and `b.sc` in a folder beside it by
/// their relative paths, both picked in the Browser, and the two linked components. Every
/// command computes off the window thread.
fn two_linked_plates(tag: &str) -> (Harness, [u64; 2], std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!("solidcraft-break-links-off-thread-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("parts")).unwrap();
    let mut h = Harness::new();
    h.app.home.open = false;
    let components = [("a", 0), ("b", 100)].map(|(name, x)| {
        let part = folder.join("parts").join(format!("{name}.sc"));
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [10, 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 30, "operation": "cut"})).unwrap();
        s.execute("file.save", &json!({"path": part})).unwrap();
        h.app.run("component.insert_design", json!({"path": part, "translate": [x, 0, 0]})).unwrap()["component"].as_u64().unwrap()
    });
    h.app.run("file.save_as", json!({"path": folder.join("assembly.sc")})).unwrap();
    // Saving writes relative paths to the file only; a design recovered from an older autosave
    // holds them in its links.
    for (name, component) in ["a", "b"].into_iter().zip(components) {
        h.app.session.doc_mut().links.get_mut(&component).unwrap().path = format!("parts/{name}.sc");
    }
    h.app.tree.picked_components = components.to_vec();
    h.app.status = None;
    h.app.apply_off_thread = Some(Duration::ZERO);
    (h, components, folder)
}

fn linked(h: &Harness, components: [u64; 2]) -> [bool; 2] {
    components.map(|component| h.app.session.doc.links.contains_key(&component))
}

fn status(h: &Harness) -> Option<(String, bool)> {
    h.app.status.clone().map(|(text, _, error)| (text, error))
}

/// Break Link from the ribbon held the window until the linked designs' histories were in
/// (#37964). The window goes on drawing while they compute, a second press meanwhile asks for
/// nothing more, and what is picked meanwhile stays picked. Then both links are broken with
/// their histories, the status line names both, and each is an undo step.
#[test]
fn break_link_computes_off_the_window_thread_and_then_says_so() {
    let (mut h, components, folder) = two_linked_plates("ribbon");
    let (undo, features) = (h.app.session.undo.len(), h.app.session.doc.features.len());
    let release = hold_work(&mut h);
    h.app.start("component.break_link");
    h.frames(3);
    assert!(h.app.computing_since().is_some(), "the window draws while it computes");
    assert_eq!((linked(&h, components), status(&h)), ([true, true], None), "the design is as it was");
    h.app.start("component.break_link");
    assert_eq!(h.app.deferred_queue.len(), 1, "the second plate waits, and pressing again adds nothing");
    let picked = vec![solidcraft_engine::Sel::Occurrence { path: vec![h.app.session.doc.occurrence_of(components[1]).unwrap().id] }];
    h.app.session.selection = picked.clone();
    drop(release);
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || until_settled(&mut h));
    assert_eq!(window.features(), (0, 0), "nothing is evaluated on the window thread");
    assert_eq!(linked(&h, components), [false, false], "{:?}", status(&h));
    assert_eq!(status(&h), Some((h.app.tr_by_id("ui.break_link_done").replace("{name}", "a, b"), false)));
    // Each plate's one Import is now its box and its hole.
    assert_eq!(h.app.session.doc.features.len(), features + 2, "the histories came in");
    assert_eq!(h.app.session.selection, picked, "picked while it computed");
    assert_eq!(h.app.session.undo.len(), undo + 2);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(linked(&h, components), [false, true], "one step for each link");
    let _ = std::fs::remove_dir_all(folder);
}

/// A component's menu breaks its link off the window thread too, and says so.
#[test]
fn break_link_in_a_components_menu_computes_off_the_window_thread() {
    fn find(items: Vec<crate::ui_kit::Item>) -> Option<crate::ui_kit::Item> {
        items.into_iter().find_map(|item| if item.id == "component.break_link" { Some(item) } else { find(item.children) })
    }
    let (mut h, components, folder) = two_linked_plates("menu");
    let item = find(crate::context_menu::items(&h.app, &crate::context_menu::Target::Component { id: components[0] })).expect("Break Link");
    let release = hold_work(&mut h);
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    h.frames(3);
    assert!(h.app.computing_since().is_some());
    assert_eq!(linked(&h, components), [true, true]);
    drop(release);
    until_settled(&mut h);
    assert_eq!(linked(&h, components), [false, true], "{:?}", status(&h));
    assert_eq!(status(&h), Some((h.app.tr_by_id("ui.break_link_done").replace("{name}", "a"), false)));
    let _ = std::fs::remove_dir_all(folder);
}

/// A link that can't be broken leaves the message it leaves when nothing runs off the window
/// thread, and the ones after it stay linked.
#[test]
fn a_break_link_that_fails_off_the_window_thread_keeps_its_message() {
    let said = |off_thread: bool| {
        let (mut h, components, folder) = two_linked_plates(if off_thread { "fails-beside" } else { "fails-here" });
        // Break Link needs the marker at the end.
        h.app.apply_off_thread = None;
        h.app.run("timeline.roll_to", json!({"position": 1})).unwrap();
        h.app.apply_off_thread = off_thread.then_some(Duration::ZERO);
        h.app.start("component.break_link");
        assert_eq!(h.app.computing_since().is_some(), off_thread);
        until_settled(&mut h);
        assert_eq!(linked(&h, components), [true, true]);
        assert!(h.app.breaking_links.is_empty());
        let _ = std::fs::remove_dir_all(folder);
        status(&h).expect("a message")
    };
    let beside = said(true);
    assert!(beside.1 && beside.0.contains("move the timeline marker to the end"), "{beside:?}");
    assert_eq!(beside, said(false));
}

/// An edit made while links are being broken stays, and the links are broken in the design it
/// leaves; a sketch opened meanwhile is not closed for them, they wait until it is finished.
#[test]
fn an_edit_made_during_break_link_stays() {
    let (mut h, components, folder) = two_linked_plates("edited");
    let release = hold_work(&mut h);
    h.app.start("component.break_link");
    let made = h.app.run("solid.box", json!({"corner": [0, 200, 0], "length": 5, "width": 5, "height": 5, "name": "Meanwhile"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64();
    drop(release);
    for _ in 0..100 {
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.app.session.active_sketch, sketch, "still drawing");
    assert_eq!(linked(&h, components), [true, true], "nothing lands in the open sketch");
    h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    h.app.finish_sketch();
    until_settled(&mut h);
    assert_eq!(linked(&h, components), [false, false], "{:?}", status(&h));
    assert!(h.app.session.doc.features.iter().any(|f| f.name == "Meanwhile"), "{made}");
    let _ = std::fs::remove_dir_all(folder);
}

/// Cancel leaves the link, and closing the design while its links are being broken drops the work.
#[test]
fn a_break_link_cancelled_or_whose_design_is_closed_changes_nothing() {
    let (mut h, components, folder) = two_linked_plates("dropped");
    let release = hold_work(&mut h);
    h.app.start("component.break_link");
    h.app.cancel_computing();
    h.frames(2);
    assert_eq!((linked(&h, components), h.app.breaking_links.len(), status(&h)), ([true, true], 0, None));
    h.app.start("component.break_link");
    assert!(h.app.computing_since().is_some(), "it can be asked for again");
    crate::documents::close(&mut h.app, 0, true);
    drop(release);
    assert!(h.app.computing_since().is_none() && h.app.deferred_queue.is_empty() && h.app.breaking_links.is_empty());
    h.frames(3);
    assert!(h.app.session.doc.features.is_empty(), "nothing lands in the blank design");
    let _ = std::fs::remove_dir_all(folder);
}

/// What is picked while one link is broken stays picked, though breaking it brings in the history
/// of another component; a pick of the Import it removes does not stay.
#[test]
fn a_pick_made_during_break_link_stays_unless_break_link_removed_it() {
    for import in [false, true] {
        let (mut h, components, folder) = two_linked_plates(if import { "picks-import" } else { "picks-other" });
        h.app.tree.picked_components = vec![components[0]];
        let pick = if import {
            solidcraft_engine::Sel::Feature { id: h.app.session.doc.links[&components[0]].feature }
        } else {
            solidcraft_engine::Sel::Occurrence { path: vec![h.app.session.doc.occurrence_of(components[1]).unwrap().id] }
        };
        let release = hold_work(&mut h);
        h.app.start("component.break_link");
        h.app.session.selection = vec![pick.clone()];
        drop(release);
        until_settled(&mut h);
        assert_eq!(linked(&h, components), [false, true], "{:?}", status(&h));
        assert_eq!(h.app.session.selection, if import { Vec::new() } else { vec![pick] });
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Links held back by an open sketch are broken in the order asked for, whether the second was
/// asked for before an Undo in that sketch or after it, and Undo takes them back in reverse.
#[test]
fn break_links_held_by_a_sketch_keep_their_order() {
    for before_undo in [true, false] {
        let (mut h, components, folder) = two_linked_plates(if before_undo { "held-before" } else { "held-after" });
        let ask = |h: &mut Harness, component: u64| crate::break_links::start(&mut h.app, vec![component], false);
        let release = hold_work(&mut h);
        ask(&mut h, components[0]);
        if before_undo {
            ask(&mut h, components[1]);
        }
        let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64();
        h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
        h.app.run_heavy("edit.undo", json!({})).unwrap();
        drop(release);
        for _ in 0..100 {
            h.frames(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(h.app.session.active_sketch, sketch, "still drawing");
        assert_eq!(linked(&h, components), [true, true]);
        if !before_undo {
            ask(&mut h, components[1]);
        }
        h.app.finish_sketch();
        until_settled(&mut h);
        assert_eq!(linked(&h, components), [false, false], "{:?}", status(&h));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(linked(&h, components), [false, true], "the second asked for is undone first");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(linked(&h, components), [true, true]);
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// A design of two components, each a drilled block, both copied; what is computed runs off the
/// window thread.
fn two_copied_parts() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    let paths = [("Left", 0), ("Right", 60)].map(|(name, x)| {
        let made = h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [x + 10, 10, -1], "axis": [0, 0, 1], "radius": 2, "height": 30, "operation": "cut"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        vec![made["occurrence"].as_u64().unwrap()]
    });
    let items: Vec<_> = paths.iter().map(|path| json!({"type": "occurrence", "path": path})).collect();
    h.app.run("select.set", json!({"items": items})).unwrap();
    assert!(crate::edit_clipboard::copy(&mut h.app));
    h.app.status = None;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h
}

fn component_names(h: &Harness) -> Vec<String> {
    h.app.session.doc.components.iter().map(|c| c.name.clone()).collect()
}

/// Paste New held the window until every copy was made and checked: most of a minute for four
/// hundred parts (#35940). The window goes on drawing, nothing is in until a copy is whole, and
/// then both are, selected whatever was picked meanwhile, with one message and an undo step each.
#[test]
fn paste_new_computes_off_the_window_thread_and_then_selects_the_copies() {
    let mut h = two_copied_parts();
    let (undo, features) = (h.app.session.undo.len(), h.app.session.doc.features.len());
    let before = component_names(&h);
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    h.frames(3);
    assert!(h.app.computing_since().is_some(), "it computes beside the window");
    assert_eq!((component_names(&h), h.app.session.doc.features.len()), (before.clone(), features), "nothing half pasted");
    h.app.run("select.clear", json!({})).unwrap();
    drop(release);
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || until_settled(&mut h));
    assert_eq!(window.features(), (0, 0), "nothing is evaluated on the window thread");
    assert_eq!(component_names(&h).len(), before.len() + 2, "{:?}", status(&h));
    assert_eq!(h.app.session.doc.features.len(), 2 * features, "both histories came along");
    assert_eq!(h.app.session.undo.len(), undo + 2, "a step for each copy");
    assert_eq!(status(&h), Some(("Pasted a new copy of Left:1, Right:1".into(), false)));
    let picked: Vec<String> = h
        .app
        .session
        .selection
        .iter()
        .map(|sel| {
            let Sel::Occurrence { path } = sel else { panic!("a component is selected, not {sel:?}") };
            let component = h.app.session.occurrence_placement(path).unwrap().component;
            h.app.session.doc.components.iter().find(|c| c.id == component).unwrap().name.clone()
        })
        .collect();
    assert_eq!(picked.len(), 2);
    assert!(picked.iter().all(|name| !before.contains(name)), "the copies are selected, not {picked:?}");
    assert!(h.app.pastes.is_empty());
}

/// A paste waits for the sketch opened while it computed, and an Auto Constrain of that sketch goes
/// past it: it lands in the open sketch, and after Finish Sketch the copies are in, once.
#[test]
fn auto_constrain_goes_past_a_paste_that_waits_for_the_sketch() {
    let mut h = two_copied_parts();
    let (before, features) = (component_names(&h), h.app.session.doc.features.len());
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    h.app.run("select.clear", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    for (a, b) in [([5, 5], [30, 5]), ([40, 8], [40, 25]), ([10, 30], [25, 42])] {
        h.app.run("sketch.line", json!({"points": [a, b]})).unwrap();
    }
    h.step(&json!({"start": "sketch.auto_constrain"})).unwrap();
    assert!(h.app.auto_constraining(), "it waits its turn behind the paste that computes");
    let constraints = |h: &Harness| solidcraft_engine::cmd::family_support::read_sketch(&h.app.session.doc, sketch).unwrap().constraints.len();
    assert_eq!(constraints(&h), 0);
    drop(release);
    for _ in 0..500 {
        if !h.app.auto_constraining() {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(constraints(&h), 12, "{:?}", status(&h));
    assert_eq!(h.app.session.active_sketch, Some(sketch), "the sketch stays open");
    assert_eq!(component_names(&h), before, "the paste waits for the sketch to close");
    h.app.finish_sketch();
    until_settled(&mut h);
    assert!(h.app.session.active_sketch.is_none());
    assert_eq!(constraints(&h), 12);
    assert_eq!(component_names(&h).len(), before.len() + 2, "both copies are in, once: {:?}", status(&h));
    assert_eq!(h.app.session.doc.features.len(), 2 * features + 1, "their histories, and the sketch");
}

/// Cancel leaves the design as it was and drops the copies still waiting; the same paste can be
/// asked for again.
#[test]
fn a_cancelled_paste_new_changes_nothing() {
    let mut h = two_copied_parts();
    let doc = h.app.session.doc.clone();
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    h.app.cancel_computing();
    drop(release);
    h.frames(5);
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc) || doc.features == h.app.session.doc.features);
    assert_eq!((h.app.pastes.len(), h.app.deferred_queue.len(), status(&h)), (0, 0, None));
    h.app.apply_gate = None;
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    until_settled(&mut h);
    assert_eq!(h.app.session.doc.features.len(), 2 * doc.features.len(), "{:?}", status(&h));
}

/// The first of two copies is in and left a joint behind, and the second is cancelled: what is in and
/// what it left are said, which only the end of the whole paste said before (#42177 review).
#[test]
fn a_paste_cancelled_midway_says_what_its_copy_left_behind() {
    let mut h = two_copied_parts();
    h.app.run("joint.as_built", json!({"type": "rigid", "a": "Left:1", "b": "Right:1", "name": "Seat"})).unwrap();
    h.app.status = None;
    let before = component_names(&h).len();
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    assert_eq!((component_names(&h).len(), status(&h)), (before + 1, None), "the second computes");
    h.app.cancel_computing();
    h.frames(2);
    assert_eq!((component_names(&h).len(), h.app.pastes.len()), (before + 1, 0));
    let said = status(&h).expect("a message");
    assert!(said.0.starts_with("Pasted a new copy of Left:1. ") && said.0.contains("Seat") && !said.1, "{said:?}");
}

/// A paste of two is cancelled with one copy in, and nothing left behind: that copy is named as well
/// (#42177 review).
#[test]
fn a_paste_cancelled_midway_names_the_copies_that_are_in() {
    let mut h = two_copied_parts();
    h.app.status = None;
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    h.app.cancel_computing();
    h.frames(2);
    assert_eq!(status(&h), Some(("Pasted a new copy of Left:1".into(), false)));
}

/// A new design takes the place of one in which the first of two copies is in and the second computes:
/// nothing is said of a copy in it (#42177 review).
#[test]
fn a_new_design_is_not_told_of_a_paste_into_the_old_one() {
    let mut h = two_copied_parts();
    h.app.status = None;
    let before = component_names(&h).len();
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    assert_eq!((component_names(&h).len(), h.app.pastes.len()), (before + 1, 1), "the second computes");
    h.app.run("file.new", json!({})).unwrap();
    h.frames(2);
    assert_eq!((component_names(&h).len(), h.app.pastes.len()), (0, 0));
    let said = status(&h);
    assert!(said.as_ref().is_none_or(|(text, _)| !text.contains("Pasted")), "{said:?}");
}

/// The first of two copies is taken out again while the second computes: the second is selected. With
/// one that is gone in the list, nothing was (#42177 review).
#[test]
fn a_copy_taken_out_during_the_paste_does_not_keep_the_others_unselected() {
    let mut h = two_copied_parts();
    let there: Vec<u64> = h.app.session.doc.components.iter().map(|c| c.id).collect();
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    let new = |h: &Harness| -> Vec<u64> { h.app.session.doc.components.iter().map(|c| c.id).filter(|id| !there.contains(id)).collect() };
    let first = new(&h);
    assert_eq!(first.len(), 1, "the second computes");
    h.app.run("component.delete", json!({"component": first[0]})).unwrap();
    until_settled(&mut h);
    let second = new(&h);
    assert_eq!(second.len(), 1, "{:?}", status(&h));
    let placed = h.app.session.doc.occurrence_of(second[0]).unwrap().id;
    assert_eq!(h.app.session.selection, [Sel::Occurrence { path: vec![placed] }]);
}

/// A sheet that took the focus while a paste computed keeps its own picks when the copies are in
/// (#42177 review). One copy: here the view of the model is the active one, and a second copy that
/// starts would take the focus back to it, as any command run there does.
#[test]
fn a_paste_that_ends_leaves_the_picks_of_a_focused_sheet() {
    let mut h = two_copied_parts();
    h.app.copied_placements.truncate(1);
    let before = component_names(&h).len();
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    crate::drawing_workspace::select_receiver(&mut h.app, true);
    let of_the_sheet = h.app.session.selection.clone();
    drop(release);
    let ctx = egui::Context::default();
    while h.app.deferred.is_some() || !h.app.deferred_queue.is_empty() {
        h.app.poll_deferred(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(component_names(&h).len(), before + 1, "{:?}", status(&h));
    assert_eq!(h.app.session.selection, of_the_sheet);
    crate::drawing_workspace::select_receiver(&mut h.app, false);
    assert_eq!(h.app.session.selection.len(), 2, "the model's own picks, the two parts copied, come back");
}

/// The window waits for the first of several copies alone, however quick each one is: waited for
/// one after another, they hold it for as long as all of them take.
#[test]
fn many_small_copies_do_not_hold_the_window_one_after_another() {
    let mut h = two_copied_parts();
    let before = component_names(&h).len();
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    assert_eq!(component_names(&h).len(), before + 1, "the first is in, the second computes");
    assert!(h.app.computing_since().is_some());
    assert_eq!(h.app.apply_off_thread, Some(Duration::from_secs(60)), "what is run next is waited for as before");
    until_settled(&mut h);
    assert_eq!(component_names(&h).len(), before + 2);
    assert_eq!(status(&h), Some(("Pasted a new copy of Left:1, Right:1".into(), false)));
}

/// Small copies that wait their turn go in together, those done within the moment the window grants
/// any one command: a frame drawn for each made a paste of hundreds take twice as long (#42177 review).
/// Two frames here: the one that the paste started beside the window, then the rest.
#[test]
fn small_copies_that_wait_go_in_together() {
    let mut h = two_copied_parts();
    let before = component_names(&h).len();
    let again = h.app.copied_placements.first().cloned().unwrap();
    h.app.copied_placements.extend(std::iter::repeat_n(again, 10));
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    assert_eq!((component_names(&h).len(), h.app.deferred_queue.len()), (before + 1, 10));
    let ctx = egui::Context::default();
    while h.app.deferred.is_some() {
        assert_eq!(h.app.deferred_queue.len(), 10, "none goes before the one that computes");
        std::thread::sleep(Duration::from_millis(5));
        h.app.poll_deferred(&ctx);
    }
    assert_eq!(component_names(&h).len(), before + 12, "the frame that found the second in took the rest");
    assert_eq!((h.app.deferred_queue.len(), h.app.pastes.len()), (0, 0));
}

/// A copy computed beside the window wakes it as soon as it is in. The window looked every 100 ms, and
/// a paste of hundreds stood idle for most of that in each of its frames (#42177 review).
#[test]
fn a_copy_that_is_in_wakes_the_window() {
    let mut h = two_copied_parts();
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    let woken = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ctx = egui::Context::default();
    let wakes = woken.clone();
    ctx.set_request_repaint_callback(move |info| wakes.lock().unwrap().push(info.delay));
    h.app.poll_deferred(&ctx);
    h.app.poll_deferred(&ctx);
    assert!(h.app.deferred.is_some() && !woken.lock().unwrap().contains(&Duration::ZERO), "it still computes");
    drop(release);
    let since = std::time::Instant::now();
    while !woken.lock().unwrap().contains(&Duration::ZERO) {
        assert!(since.elapsed() < Duration::from_secs(60), "nobody woke the window");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Copies that wait behind one that computes are computed with it, and are still operations of their
/// own: each has its undo step, and one cancelled meanwhile is not pasted, nor is its name said
/// (#42177 review).
#[test]
fn copies_computed_together_stay_operations_of_their_own() {
    let mut h = two_copied_parts();
    let before = component_names(&h).len();
    let again = h.app.copied_placements.first().cloned().unwrap();
    h.app.copied_placements.extend(std::iter::repeat_n(again, 4));
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    // The second, alone; then the third with the three behind it, one of which goes meanwhile.
    let ctx = egui::Context::default();
    while !h.app.deferred.as_mut().expect("the second computes").finished() {
        std::thread::sleep(Duration::from_millis(5));
    }
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.poll_deferred(&ctx);
    let job = h.app.deferred.as_ref().expect("the third computes");
    assert_eq!((job.ahead.len(), h.app.deferred_queue.len(), component_names(&h).len()), (3, 3, before + 2));
    let gone = h.app.deferred_queue.get(1).map(|(_, _, serial)| *serial).unwrap();
    // It goes only once its copy is among those computed.
    let job = h.app.deferred.as_mut().unwrap();
    while !job.finished() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(job.computed_ahead().contains(&gone), "{gone} is not among {:?}", job.computed_ahead());
    crate::operations::control(&mut h.app, &json!({ "cancel": format!("history:{gone}") })).unwrap();
    until_settled(&mut h);
    assert_eq!(component_names(&h).len(), before + 5, "{:?}", status(&h));
    assert_eq!(status(&h), Some(("Pasted a new copy of Left:1, Right:1, Left:1, Left:1, Left:1".into(), false)));
    assert_eq!(h.app.session.selection.len(), 5);
    h.app.apply_off_thread = None;
    for left in (0..5).rev() {
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(component_names(&h).len(), before + left, "an undo step each");
    }
}

/// What waits goes on by itself: while the next command can start, the next frame is asked for at once,
/// whether or not anything on screen moves (#42177 review). Here two undos asked for during a paste,
/// a frame each after its copies, looked at through a context of its own, which nothing else asks.
#[test]
fn the_queue_asks_for_the_next_frame_while_a_command_can_start() {
    let mut h = two_copied_parts();
    let before = component_names(&h).len();
    h.app.apply_off_thread = Some(Duration::from_secs(60));
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    h.app.undo_or_redo("edit.undo");
    h.app.undo_or_redo("edit.undo");
    assert_eq!((component_names(&h).len(), h.app.deferred_queue.len()), (before + 1, 2));
    let mut waited_at_once = Vec::new();
    while h.app.deferred.is_some() || !h.app.deferred_queue.is_empty() {
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let ctx = egui::Context::default();
        let asks = asked.clone();
        ctx.set_request_repaint_callback(move |info| asks.lock().unwrap().push(info.delay));
        h.app.poll_deferred(&ctx);
        let (waiting, soonest) = (h.app.deferred_queue.len(), asked.lock().unwrap().iter().min().copied());
        if h.app.deferred.is_some() {
            assert!(soonest.is_some_and(|delay| delay <= Duration::from_millis(100)), "{soonest:?} while one computes");
            std::thread::sleep(Duration::from_millis(5));
        } else if waiting > 0 {
            assert_eq!(soonest, Some(Duration::ZERO), "{waiting} can start");
            waited_at_once.push(waiting);
        }
    }
    assert_eq!(waited_at_once, [1], "an undo in each of the last two frames");
    assert_eq!(component_names(&h).len(), before, "both copies are taken back");
}

/// A paste of many parts keeps the operations panel: the first few that wait have a row each and one
/// row stands for the rest, whose Cancel leaves none of them waiting (#42177 review). A row each made
/// the panel taller than the view, and then it is not drawn.
#[test]
fn many_waiting_copies_keep_the_panel_and_fold_into_one_row() {
    use crate::operations::MAX_WAITING_SHOWN;
    let mut h = two_copied_parts();
    let before = component_names(&h).len();
    let again = h.app.copied_placements.first().cloned().unwrap();
    h.app.copied_placements.extend(std::iter::repeat_n(again, 59));
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    h.frames(1);
    assert_eq!(h.app.deferred_queue.len(), 60, "one computes, the rest wait");
    assert!(h.app.operations.rect.is_some(), "the panel is drawn");
    let shown = h.app.operations.rows(crate::operations::frame_ms(&h.ctx)).count();
    assert_eq!(shown, 1 + MAX_WAITING_SHOWN + 1, "the computing one, the first that wait and the row for the rest");
    crate::operations::cancel(&mut h.app, "history:more").unwrap();
    assert_eq!(status(&h).map(|said| said.0).as_deref(), Some("56 waiting commands canceled"));
    assert_eq!(h.app.deferred_queue.len(), MAX_WAITING_SHOWN, "only those with a row of their own wait still");
    h.frames(1);
    assert!(h.app.operations.rect.is_some());
    drop(release);
    until_settled(&mut h);
    assert_eq!(component_names(&h).len(), before + 1 + MAX_WAITING_SHOWN);
}

/// A copy that fails after another is in leaves that one selected and says both: why it failed, and
/// what was pasted (#42177 review). Here the second part is deleted before its turn.
#[test]
fn a_copy_that_fails_after_another_leaves_that_one_said_and_selected() {
    let mut h = two_copied_parts();
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    let right = h.app.copied_placements.last().cloned().unwrap();
    h.app.run("selection.delete", json!({"occurrences": [right.last().unwrap()]})).unwrap();
    let left = component_names(&h);
    drop(release);
    until_settled(&mut h);
    assert_eq!(component_names(&h).len(), left.len() + 1, "{:?}", status(&h));
    let (said, error) = status(&h).expect("a message");
    assert!(error && said.ends_with(". Pasted a new copy of Left:1") && !said.starts_with("Pasted"), "{said}");
    assert_eq!((h.app.session.selection.len(), h.app.pastes.len(), h.app.deferred_queue.len()), (1, 0, 0));
}

/// One of two copies cancelled by its own row is not said to be pasted: only the other one is.
#[test]
fn a_paste_new_says_only_the_copies_that_landed() {
    let mut h = two_copied_parts();
    let before = component_names(&h);
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste_as(&mut h.app, None, true));
    let left = format!("history:{}", h.app.deferred.as_ref().unwrap().serial);
    crate::operations::cancel(&mut h.app, &left).unwrap();
    drop(release);
    until_settled(&mut h);
    assert_eq!(component_names(&h).len(), before.len() + 1, "{:?}", status(&h));
    assert_eq!(status(&h), Some(("Pasted a new copy of Right:1".into(), false)));
    assert_eq!((h.app.session.selection.len(), h.app.pastes.len()), (1, 0));
}

/// An empty design that a paste is computing for, and the paste of the body Alpha into it, held
/// until the returned sender goes.
fn paste_on_its_way_into_an_empty_design() -> (Harness, std::sync::mpsc::Sender<()>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut other = solidcraft_engine_app::session();
    other.execute("solid.box", &json!({"length": 4, "width": 5, "height": 6, "body_name": "Alpha"})).unwrap();
    let copy = std::sync::Arc::new(solidcraft_engine::ForeignCopy::of(&other, vec!["Alpha".into()], Vec::new()).unwrap());
    h.app.apply_off_thread = Some(Duration::ZERO);
    let release = hold_work(&mut h);
    let params = json!({"component": 0, "component_path": [], "placement": "world"});
    assert!(crate::paste_job::foreign(&mut h.app, copy, params, Vec::new()));
    (h, release)
}

/// A design opened while a paste computes for the empty one gets a tab of its own: in the empty
/// one's place it would take the bodies that were asked for there.
#[test]
fn a_design_opened_during_a_paste_does_not_take_its_bodies() {
    let (mut h, release) = paste_on_its_way_into_an_empty_design();
    let mut opened = solidcraft_engine_app::session();
    opened.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "body_name": "Opened"})).unwrap();
    let tabs = h.app.docs.count();
    assert!(crate::documents::adopt(&mut h.app, opened));
    assert_eq!(h.app.docs.count(), tabs + 1);
    drop(release);
    h.frames(5);
    let bodies = |h: &Harness| -> Vec<String> { h.app.session.model.state().bodies.iter().map(|b| b.name.to_string()).collect() };
    assert_eq!(bodies(&h), ["Opened"]);
    crate::documents::switch(&mut h.app, 0);
    until_settled(&mut h);
    assert_eq!(bodies(&h), ["Alpha"], "{:?}", status(&h));
}

/// Bodies pasted into a browser group that went meanwhile are in, and the message says that they
/// are not in the group.
#[test]
fn a_paste_into_a_group_that_went_says_so() {
    let (mut h, release) = paste_on_its_way_into_an_empty_design();
    assert!(crate::paste_job::then_group(&mut h.app, None, json!({"component": 0, "folder": "bodies", "group": 987_654})));
    drop(release);
    until_settled(&mut h);
    let said = status(&h).expect("a message");
    assert!(said.0.starts_with("Pasted Alpha as imported bodies") && said.0.contains("but not into the group") && said.1, "{said:?}");
    assert_eq!(h.app.session.model.state().bodies.len(), 1);
}

/// Bodies copied in another design come in beside the window too, are selected, and go into the
/// browser group whose menu pasted them. Copying something else meanwhile changes nothing.
#[test]
fn bodies_of_another_design_paste_off_the_window_thread_into_a_group() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut other = solidcraft_engine_app::session();
    other.execute("solid.box", &json!({"length": 4, "width": 5, "height": 6, "body_name": "Alpha"})).unwrap();
    other.execute("solid.box", &json!({"corner": [20, 0, 0], "length": 1, "width": 1, "height": 1, "body_name": "Beta"})).unwrap();
    let copied = |name: &str| std::sync::Arc::new(solidcraft_engine::ForeignCopy::of(&other, vec![name.to_string()], Vec::new()).unwrap());
    let group = h.app.run("browser.group", json!({"component": 0, "folder": "bodies", "name": "Copies"})).unwrap()["group"].clone();
    h.app.apply_off_thread = Some(Duration::ZERO);
    let release = hold_work(&mut h);
    let params = json!({"component": 0, "component_path": [], "placement": "world"});
    assert!(crate::paste_job::foreign(&mut h.app, copied("Alpha"), params, Vec::new()));
    assert!(crate::paste_job::then_group(&mut h.app, None, json!({"component": 0, "folder": "bodies", "group": group})));
    h.app.session.foreign_copy = Some(copied("Beta"));
    drop(release);
    until_settled(&mut h);
    let bodies: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.to_string()).collect();
    assert_eq!(bodies, ["Alpha"], "{:?}", status(&h));
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Alpha".into() }]);
    let said = status(&h).expect("a message");
    assert!(said.0.starts_with("Pasted Alpha as imported bodies (without their history)") && !said.1, "{said:?}");
    let groups = &h.app.session.doc.browser_groups;
    assert!(groups.len() == 1 && groups.iter().all(|group| group.has_item("Alpha")), "{groups:?}");
}

/// A waiting timer costs no frame: the window looks again when the earliest one is due.
#[test]
fn a_waiting_panel_timer_lets_the_window_rest() {
    use std::time::Duration;
    let timer = |entry: &str, due_ms| solidcraft_engine::plugin::PanelTimer {
        plugin: "sample".into(),
        entry: entry.into(),
        approval: "approved".into(),
        due_ms,
        interval_ms: None,
        running: false,
        lost: 0,
    };
    let mut state = solidcraft_engine::Session::default().plugin_state;
    state.timer_now_ms = 1000;
    assert_eq!(crate::plugin_events::next_tick(false, &state), None);
    state.timers = vec![timer("later", 91_000), timer("first", 61_000)];
    assert_eq!(crate::plugin_events::next_tick(false, &state), Some(Duration::from_secs(60)));
    assert_eq!(crate::plugin_events::next_tick(true, &state), Some(Duration::from_millis(50)), "a job under way is looked at soon");
    state.timer_now_ms = 70_000;
    assert_eq!(
        crate::plugin_events::next_tick(false, &state),
        Some(Duration::from_millis(50)),
        "one already due never asks for frames without a pause"
    );
}

#[test]
fn panel_timers_are_cancelled_before_dispatch_when_the_panel_is_closed() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let ctx = egui::Context::default();
    crate::plugin_events::observe(&mut app);
    app.plugins.events.take_due(0.11);
    app.session.plugin_state.timers.push(solidcraft_engine::plugin::PanelTimer {
        plugin: "closed".into(),
        entry: "refresh".into(),
        approval: "approved".into(),
        due_ms: 250,
        interval_ms: Some(250),
        running: false,
        lost: 0,
    });
    app.now = 1.0;
    crate::plugin_events::tick_with_spawner_for_test(&mut app, &ctx, |_, _| {
        panic!("a closed panel cannot dispatch a timer");
    });
    assert!(app.session.plugin_state.timers.is_empty());
    assert_eq!(app.session.plugin_state.timer_now_ms, 1000);
}

/// A 40 x 30 x 20 block and a pin beside it, the block's feature copied.
fn copied_block() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Block"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [100, 0, 0], "axis": [0, 0, 1], "radius": 2, "height": 30, "name": "Pin"})).unwrap();
    copy_feature(&mut h, "Block");
    let pin = h.app.session.doc.find_feature("Pin").unwrap().id;
    h.app.status = None;
    h.app.apply_off_thread = Some(Duration::ZERO);
    (h, pin)
}

fn copy_feature(h: &mut Harness, name: &str) {
    let id = h.app.session.doc.find_feature(name).unwrap().id;
    h.app.run("select.set", json!({"items": [{"type": "feature", "id": id}]})).unwrap();
    assert!(crate::edit_clipboard::copy(&mut h.app));
}

fn feature_names(h: &Harness) -> Vec<String> {
    h.app.session.doc.features.iter().map(|f| f.name.clone()).collect()
}

/// Paste of copied features held the window until each was built and checked (#43814). They come in
/// whole, in one undo step; what is picked meanwhile stays picked, and what is copied meanwhile is
/// what the next Paste pastes, not this one.
#[test]
fn copied_features_paste_off_the_window_thread() {
    let (mut h, pin) = copied_block();
    let undo = h.app.session.undo.len();
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste(&mut h.app, None));
    h.frames(3);
    assert!(h.app.computing_since().is_some() && h.app.can_cancel_computing(), "it computes beside the window");
    assert_eq!(feature_names(&h), ["Block", "Pin"], "nothing half pasted");
    copy_feature(&mut h, "Pin");
    drop(release);
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || until_settled(&mut h));
    assert_eq!(window.features(), (0, 0), "nothing is evaluated on the window thread");
    assert_eq!(feature_names(&h), ["Block", "Pin", "Block (2)"], "{:?}", status(&h));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.selection, [Sel::Feature { id: pin }]);
    assert!(h.app.pastes.is_empty());
    h.app.apply_gate = None;
    assert!(crate::edit_clipboard::paste(&mut h.app, None));
    until_settled(&mut h);
    assert_eq!(feature_names(&h).last().map(String::as_str), Some("Pin (2)"), "{:?}", status(&h));
}

/// The design changed while the paste computed: it is computed again, still from what was copied
/// when it was asked for.
#[test]
fn a_feature_paste_computed_again_pastes_what_was_copied_then() {
    let (mut h, _) = copied_block();
    let release = hold_work(&mut h);
    assert!(crate::edit_clipboard::paste(&mut h.app, None));
    copy_feature(&mut h, "Pin");
    h.app.run("parameters.change", json!({"name": "gap", "expression": "5 mm"})).unwrap();
    drop(release);
    until_settled(&mut h);
    assert_eq!(feature_names(&h), ["Block", "Pin", "Block (2)"], "{:?}", status(&h));
    assert_eq!(h.app.session.clipboard.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Pin"], "the later copy stays copied");
}

/// Cancel leaves the design as it was, and the timeline menu's Paste can be asked for again.
#[test]
fn a_cancelled_feature_paste_changes_nothing() {
    let (mut h, _) = copied_block();
    let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
    let menu = crate::ui_kit::Item::action("timeline.paste", "Paste", "paste").with(json!({}));
    let release = hold_work(&mut h);
    crate::context_menu::run_item(&mut h.app, &menu, egui::Pos2::ZERO);
    assert!(h.app.can_cancel_computing(), "the menu's Paste computes beside the window too");
    h.app.cancel_computing();
    drop(release);
    h.frames(5);
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!((h.app.session.undo.len(), h.app.pastes.len(), status(&h)), (undo, 0, None));
    h.app.apply_gate = None;
    crate::context_menu::run_item(&mut h.app, &menu, egui::Pos2::ZERO);
    until_settled(&mut h);
    assert_eq!(feature_names(&h), ["Block", "Pin", "Block (2)"], "{:?}", status(&h));
}

/// A sketch copied in another design comes in beside the window and goes into the group whose menu
/// pasted it. Copying another there meanwhile changes nothing.
#[test]
fn sketches_of_another_design_paste_off_the_window_thread_into_a_group() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let copied = |name: &str| {
        let mut other = solidcraft_engine_app::session();
        other.execute("sketch.create", &json!({"plane": "XY", "name": name})).unwrap();
        other.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        other.execute("sketch.finish", &json!({})).unwrap();
        let id = other.doc.features[0].id;
        other.execute("timeline.copy", &json!({"features": [id]})).unwrap();
        other.foreign_copy.clone().unwrap()
    };
    let group = h.app.run("browser.group", json!({"component": 0, "folder": "sketches", "name": "Copies"})).unwrap()["group"].clone();
    let group = solidcraft_engine::doc::ids::ObjectId::from_json(&group).unwrap();
    h.app.apply_off_thread = Some(Duration::ZERO);
    let release = hold_work(&mut h);
    h.app.foreign_copy = Some(copied("Outline"));
    h.app.clipboard_stamp += 1;
    assert!(crate::edit_clipboard::paste_into_group(&mut h.app, None, Some((0, Vec::new())), Some(group), "sketches"));
    h.app.foreign_copy = Some(copied("Other"));
    h.app.session.foreign_copy = Some(copied("Other"));
    assert!(feature_names(&h).is_empty() && h.app.can_cancel_computing(), "it computes beside the window");
    drop(release);
    until_settled(&mut h);
    assert_eq!(feature_names(&h), ["Outline"], "{:?}", status(&h));
    let id = h.app.session.doc.features[0].id.to_string();
    assert!(h.app.session.doc.browser_groups.iter().any(|g| g.id == group && g.has_item(&id)));
}
