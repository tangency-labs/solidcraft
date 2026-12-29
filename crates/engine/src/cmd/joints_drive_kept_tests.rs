//! A drive a copy computed ahead is taken by the run that follows from the same start, and solved
//! again from any other (#32462).

use serde_json::{Value, json};

use crate::Session;
use crate::cmd::drives_solved;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A grounded frame and an arm on a revolute joint that turns from 0 to 90°.
fn mechanism() -> (Session, u64) {
    let mut s = Session::default();
    for (name, x) in [("Frame", 0), ("Arm", 30)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Frame:1", "grounded": true}));
    let made = run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Frame:1", "b": "Arm:1", "limits": [[0, 90]]}));
    (s, made["joint"].as_u64().expect("the joint"))
}

fn drive(joint: u64, value: f64) -> (String, Value) {
    ("joint.drive".to_string(), json!({"joint": joint, "value": value}))
}

/// The drives a copy computed ahead: the run that follows on the session solves none of them, and
/// leaves it as solving them there does (the replies, the design, the moves, the revision and the
/// history).
#[test]
fn the_run_after_a_copy_takes_the_drives_it_computed() {
    let (mut s, arm) = mechanism();
    let steps = [drive(arm, 30.0), drive(arm, 60.0)];
    let ahead = s.ahead();
    let kept = ahead.kept();
    let copied: Vec<Value> = ahead.replies(&steps).into_iter().map(|r| r.expect("driven on the copy")).collect();
    s.model.keep(Some(kept));
    let solved = drives_solved();
    let here: Vec<Value> = steps.iter().map(|(id, p)| run(&mut s, id, p.clone())).collect();
    s.model.keep(None);
    assert_eq!(drives_solved() - solved, 0, "no drive solved again");
    assert_eq!(here, copied);

    let (mut twin, _) = mechanism();
    let solved = drives_solved();
    let there: Vec<Value> = steps.iter().map(|(id, p)| run(&mut twin, id, p.clone())).collect();
    assert_eq!(drives_solved() - solved, 2, "each drive solved");
    assert_eq!(here, there);
    assert_eq!(s.doc.occurrences, twin.doc.occurrences);
    assert_eq!(s.doc.assembly.joints, twin.doc.assembly.joints);
    assert_eq!(s.pending_moves, twin.pending_moves);
    assert_eq!(s.exploded, twin.exploded);
    assert_eq!(s.pending_move_records, twin.pending_move_records);
    assert_eq!(s.pending_joint_bases, twin.pending_joint_bases);
    assert_eq!(s.revision, twin.revision);
    assert_eq!(s.undo.len(), twin.undo.len());
}

/// A drive that starts elsewhere than the copy's did (a person's edit came first) finds nothing
/// kept for it and is solved, as before.
#[test]
fn a_drive_from_another_start_is_solved_again() {
    let (mut s, arm) = mechanism();
    let (id, p) = drive(arm, 30.0);
    let ahead = s.ahead();
    let kept = ahead.kept();
    let copied = ahead.replies(&[(id.clone(), p.clone())]);
    assert!(copied.iter().all(Result::is_ok), "{copied:?}");
    run(&mut s, "joint.drive", json!({"joint": arm, "value": 10}));
    s.model.keep(Some(kept));
    let solved = drives_solved();
    let here = run(&mut s, &id, p.clone());
    s.model.keep(None);
    assert_eq!(drives_solved() - solved, 1, "solved from where the arm is");

    let (mut twin, _) = mechanism();
    run(&mut twin, "joint.drive", json!({"joint": arm, "value": 10}));
    let there = run(&mut twin, &id, p);
    assert_eq!(here, there);
    assert_eq!(s.doc.occurrences, twin.doc.occurrences);
}

/// A move not captured yet, made on the session after the copy started (the design itself the
/// same): the drive finds nothing kept for it and is solved, as before.
#[test]
fn a_drive_after_a_move_not_captured_is_solved_again() {
    let (mut s, arm) = mechanism();
    let (id, p) = drive(arm, 30.0);
    let ahead = s.ahead();
    let kept = ahead.kept();
    let copied = ahead.replies(&[(id.clone(), p.clone())]);
    assert!(copied.iter().all(Result::is_ok), "{copied:?}");
    let moved = |s: &mut Session| {
        let o = s.doc.occurrences.last().cloned().expect("the arm's occurrence");
        let mut placed = o.transform;
        placed[3][1] += 5.0;
        s.pending_moves.insert(o.id, placed);
    };
    let doc = s.doc.clone();
    moved(&mut s);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the same design");
    s.model.keep(Some(kept));
    let solved = drives_solved();
    let here = run(&mut s, &id, p.clone());
    s.model.keep(None);
    assert_eq!(drives_solved() - solved, 1, "solved with the move");

    let (mut twin, _) = mechanism();
    moved(&mut twin);
    let there = run(&mut twin, &id, p);
    assert_eq!(here, there);
    assert_eq!(s.doc.occurrences, twin.doc.occurrences);
    assert_eq!(s.pending_moves, twin.pending_moves);
}

/// A grounded Frame, a Carriage on a slider whose value is the parameter `travel`, and a Reader
/// 4 x 4 mm as tall as `travel + 1 mm`.
fn slider_with_reader() -> (Session, u64) {
    let mut s = Session::default();
    for (name, x) in [("Frame", 0), ("Carriage", 30)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Frame:1", "grounded": true}));
    let made = run(&mut s, "joint.as_built", json!({"type": "slider", "a": "Frame:1", "b": "Carriage:1", "limits": [[0, 50]]}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": made["joint"].clone(), "name": "travel"}));
    run(&mut s, "component.create", json!({"name": "Reader"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "travel + 1 mm", "corner": [100, 0, 0], "body_name": "Reader"}));
    (s, made["joint"].as_u64().expect("the joint"))
}

/// A drive a copy computed ahead leaves the readers of a named joint value as solving it on the
/// session does.
#[test]
fn joint_value_drive_kept_from_a_copy_builds_the_reader_as_a_solve_does() {
    let reader = |s: &Session| s.model.state().body("Reader").and_then(|b| b.volume()).unwrap_or(f64::NAN);
    let (mut s, slide) = slider_with_reader();
    let steps = [drive(slide, 12.0)];
    let ahead = s.ahead();
    let kept = ahead.kept();
    let copied: Vec<Value> = ahead.replies(&steps).into_iter().map(|r| r.expect("driven on the copy")).collect();
    s.model.keep(Some(kept));
    let here: Vec<Value> = steps.iter().map(|(id, p)| run(&mut s, id, p.clone())).collect();
    s.model.keep(None);
    assert_eq!(here, copied);
    let (mut twin, slide) = slider_with_reader();
    let there: Vec<Value> = [drive(slide, 12.0)].iter().map(|(id, p)| run(&mut twin, id, p.clone())).collect();
    assert_eq!(here, there);
    assert!((reader(&s) - 16.0 * 13.0).abs() < 1e-6, "{}", reader(&s));
    assert!((reader(&s) - reader(&twin)).abs() < 1e-9);
    assert_eq!(s.doc.assembly.joints, twin.doc.assembly.joints);
}
