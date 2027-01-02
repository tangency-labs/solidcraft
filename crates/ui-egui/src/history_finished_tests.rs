//! The marker moved, a feature suppressed, a parameter changed: computed beside the window, and taken
//! from there finished (`deferred`, #46630). The design they leave is the one running them here leaves,
//! whatever happens meanwhile.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use crate::scenario::Harness;

fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h
}

fn run(h: &mut Harness, commands: &[(&str, Value)]) {
    for (id, p) in commands {
        h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// A block `tall` high with a round of `r` on one upright edge, a hole through it, and a body beside it.
fn block() -> Vec<(&'static str, Value)> {
    vec![
        ("parameters.add", json!({"name": "tall", "expression": "10 mm"})),
        ("parameters.add", json!({"name": "r", "expression": "3 mm"})),
        ("solid.box", json!({"length": 60, "width": 20, "height": "tall", "body_name": "Block", "name": "Block"})),
        ("solid.fillet", json!({"edges": [[60, 0, 5]], "radius": "r", "name": "Round"})),
        ("solid.cylinder", json!({"base": [10, 10, -1], "radius": 2, "height": 50, "operation": "cut", "name": "Hole"})),
        (
            "solid.box",
            json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "Other", "name": "Other"}),
        ),
    ]
}

/// The design with everything computed beside the window (no wait at all), each command held until the
/// sender lets it go or is dropped.
fn held(commands: &[(&str, Value)]) -> (Harness, mpsc::Sender<()>) {
    let mut h = harness();
    run(&mut h, commands);
    let (go, gate) = mpsc::channel();
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.apply_gate = Some(Arc::new(Mutex::new(gate)));
    (h, go)
}

fn settle(h: &mut Harness) {
    for _ in 0..3000 {
        if h.app.deferred.is_none() && h.app.deferred_queue.is_empty() && h.app.saving.is_none() && !crate::weld_wait::save_waits(&h.app) {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.app.deferred.is_none() && h.app.deferred_queue.is_empty(), "nothing computes any more");
    h.frames(2);
}

/// All that a command leaves: the design, its bodies and their faces, what each feature says, the undo
/// and redo steps, the selection and what is hidden.
fn left(h: &Harness) -> Vec<String> {
    let s = &h.app.session;
    let world = s.world_state().unwrap();
    let mut out = vec![s.doc.to_json().to_string()];
    out.extend(
        world.bodies.iter().map(|b| format!("{} {} {:?} {:?}", b.name, b.feature, b.mesh().positions, solidcraft_engine::doc::naming::face_names(b))),
    );
    out.extend(s.model.results.iter().map(|r| format!("{} {:?} {:?} {} {}", r.id, r.error, r.warning, r.skipped, r.stale)));
    out.push(format!("undo {:?}", s.undo.iter().map(|step| step.label.clone()).collect::<Vec<_>>()));
    out.push(format!("redo {:?}", s.redo.iter().map(|step| step.label.clone()).collect::<Vec<_>>()));
    out.push(format!("{:?} {:?}", s.selection, s.visibility.hidden_bodies));
    out
}

fn same(a: &Harness, b: &Harness, when: &str) {
    let (a, b) = (left(a), left(b));
    for (a, b) in a.iter().zip(&b) {
        assert!(a == b, "{when}:\n{}\n{}", a.chars().take(600).collect::<String>(), b.chars().take(600).collect::<String>());
    }
    assert_eq!(a.len(), b.len(), "{when}");
}

/// `steps` with `heavy` (each waited for), on a design computing beside the window and on one that runs
/// each command here: the same is left after every step, and the same is said of it.
fn compare(what: &str, design: &[(&str, Value)], steps: &[(&str, Value)]) {
    let (mut beside, mut here) = (harness(), harness());
    run(&mut beside, design);
    run(&mut here, design);
    beside.app.apply_off_thread = Some(Duration::ZERO);
    for (i, (id, p)) in steps.iter().enumerate() {
        let when = format!("{what}, step {i}: {id} {p}");
        for h in [&mut beside, &mut here] {
            h.app.status = None;
            h.app.run_heavy(id, p.clone()).ok();
            settle(h);
        }
        same(&beside, &here, &when);
    }
}

fn history(mid: usize, feature: u64, change: Option<(&str, &str)>) -> Vec<(&'static str, Value)> {
    let mut steps = vec![
        ("timeline.roll_to", json!({"position": mid})),
        ("timeline.roll_to", json!({})),
        ("timeline.roll_to", json!({})),
        ("timeline.suppress", json!({"feature": feature, "suppressed": true})),
        ("timeline.roll_to", json!({"position": mid})),
        ("edit.undo", json!({})),
        ("timeline.suppress", json!({"feature": feature, "suppressed": false})),
    ];
    if let Some((name, expression)) = change {
        steps.push(("parameters.change", json!({"name": name, "expression": expression})));
    }
    steps.extend([("edit.undo", json!({})), ("edit.undo", json!({})), ("edit.redo", json!({})), ("edit.redo", json!({}))]);
    steps
}

/// The window evaluates nothing for a command its worker finished, not even to find that the results fit.
#[test]
fn a_history_command_finished_beside_the_window_evaluates_nothing_here() {
    let (mut h, go) = held(&block());
    drop(go);
    let round = h.app.session.doc.features.iter().find(|f| f.name == "Round").unwrap().id;
    for (id, p) in [
        ("timeline.roll_to", json!({"position": 1})),
        ("timeline.roll_to", json!({})),
        ("timeline.suppress", json!({"feature": round, "suppressed": true})),
        ("parameters.change", json!({"name": "tall", "expression": "12 mm"})),
    ] {
        let (undo, revision) = (h.app.session.undo.len(), h.app.session.revision);
        let window = Arc::new(solidcraft_engine::doc::progress::Progress::default());
        solidcraft_engine::doc::progress::watch(window.clone(), || {
            h.app.run_heavy(id, p).unwrap();
            settle(&mut h);
        });
        assert_eq!(window.features(), (0, 0), "{id}");
        assert!(h.app.session.undo.len() == undo + 1 && h.app.session.revision > revision, "{id}: one undo step");
    }
    h.step(&json!({"expect": {"errors": 0}})).unwrap();
}

/// A block whose round fails at the new size and comes back with Undo; commands that are refused.
#[test]
fn what_is_taken_finished_is_what_running_it_here_leaves() {
    let round = 2;
    let mut steps = history(3, round, Some(("tall", "14 mm")));
    steps.extend([
        ("parameters.change", json!({"name": "r", "expression": "80 mm"})),
        ("timeline.roll_to", json!({"position": 1})),
        ("timeline.roll_to", json!({})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("parameters.change", json!({"name": "nowhere", "expression": "1 mm"})),
        ("parameters.change", json!({"name": "tall", "expression": "1 +"})),
        ("timeline.suppress", json!({"feature": 9999, "suppressed": true})),
        ("timeline.roll_to", json!({"position": "nowhere"})),
        ("edit.redo", json!({})),
    ]);
    compare("the block", &block(), &steps);
}

/// The sample designs: sheet metal, two components on a joint, a lip and bosses, patterns on parameters.
#[test]
fn the_samples_are_the_same_taken_finished() {
    for sample in solidcraft_engine::sample::samples() {
        let script = (sample.script)();
        let design: Vec<(&str, Value)> = script["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["command"].as_str().unwrap(), c.get("params").cloned().unwrap_or(json!({}))))
            .collect();
        let mut h = harness();
        run(&mut h, &design);
        let doc = &h.app.session.doc;
        let mid = doc.features.len() / 2;
        let feature = doc.features.last().unwrap().id;
        let change = doc.params.iter().find(|p| !p.model).map(|p| (p.name.clone(), format!("({}) * 1.05", p.expr)));
        let steps = history(mid, feature, change.as_ref().map(|(n, e)| (n.as_str(), e.as_str())));
        compare(sample.name, &design, &steps);
    }
}

/// Changed while the marker computes, the design is not overwritten: the move is computed again on it.
#[test]
fn an_edit_made_meanwhile_is_kept() {
    let (mut h, go) = held(&block());
    h.app.run_heavy("timeline.roll_to", json!({"position": 2})).unwrap();
    h.frames(2);
    assert!(h.app.computing_since().is_some());
    h.app.run("parameters.change", json!({"name": "tall", "expression": "17 mm"})).unwrap();
    drop(go);
    settle(&mut h);
    let mut here = harness();
    run(&mut here, &block());
    run(&mut here, &[("parameters.change", json!({"name": "tall", "expression": "17 mm"})), ("timeline.roll_to", json!({"position": 2}))]);
    same(&h, &here, "the edit, then the move");
}

/// The same where a save can't wait for the next frame and lands the value at once: the value and the
/// edit made meanwhile are both in the file.
#[test]
fn a_value_landed_for_a_save_keeps_an_edit_made_meanwhile() {
    let (mut h, go) = held(&block());
    h.app.run_heavy("parameters.change", json!({"name": "tall", "expression": "17 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "later", "expression": "1 mm"})).unwrap();
    drop(go);
    let file = h.dir.join("both.sc");
    crate::save_job::start(&mut h.app, "file.save_as", json!({"path": file.to_string_lossy()}));
    settle(&mut h);
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    assert!(saved.params.iter().any(|p| p.name == "later"), "the edit");
    assert!(saved.params.iter().any(|p| p.name == "tall" && p.expr == "17 mm"), "the value");
}

/// A body hidden and another selected while it computes stay so, and Undo takes back the move alone.
#[test]
fn what_is_hidden_or_picked_meanwhile_stays() {
    let (mut h, go) = held(&block());
    h.app.run_heavy("parameters.change", json!({"name": "tall", "expression": "17 mm"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Other"], "visible": false})).unwrap();
    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Block"}]})).unwrap();
    drop(go);
    settle(&mut h);
    let s = &h.app.session;
    assert!(s.visibility.hidden_bodies.iter().any(|b| b == "Other"));
    assert_eq!(s.selection, [solidcraft_engine::Sel::Body { name: "Block".into() }]);
    let tall = |h: &Harness| h.app.session.doc.params.iter().find(|p| p.name == "tall").unwrap().expr.clone();
    assert_eq!(tall(&h), "17 mm");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(tall(&h), "10 mm");
    assert!(h.app.session.visibility.hidden_bodies.iter().any(|b| b == "Other"), "Undo leaves it hidden");
}

/// Save pressed while it computes waits for it; a file picked or written when it is done holds it back.
#[test]
fn a_save_right_after_has_it_and_a_file_operation_holds_it_back() {
    let (mut h, go) = held(&block());
    let file = h.dir.join("held.sc");
    h.app.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
    h.app.run_heavy("parameters.change", json!({"name": "tall", "expression": "17 mm"})).unwrap();
    crate::toolbar::save(&mut h.app);
    h.frames(3);
    drop(go);
    settle(&mut h);
    let saved = solidcraft_engine::io::read_design(&std::fs::read(&file).unwrap()).unwrap();
    assert!(saved.params.iter().any(|p| p.name == "tall" && p.expr == "17 mm"), "the file has the value");
    assert!(!h.app.session.is_dirty());

    let (go, gate) = mpsc::channel::<()>();
    h.app.apply_gate = Some(Arc::new(Mutex::new(gate)));
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    let picked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done = picked.clone();
    h.app.begin_file_task(
        std::future::poll_fn(
            move |_| if done.load(std::sync::atomic::Ordering::Relaxed) { std::task::Poll::Ready(()) } else { std::task::Poll::Pending },
        ),
        |_, ()| {},
    );
    drop(go);
    while !h.app.deferred.as_mut().expect("it waits").finished() {
        std::thread::sleep(Duration::from_millis(5));
    }
    h.frames(3);
    assert!(h.app.deferred.is_some() && h.app.session.doc.marker.is_none(), "done, and held while the file dialog is open");
    picked.store(true, std::sync::atomic::Ordering::Relaxed);
    settle(&mut h);
    assert_eq!(h.app.session.doc.marker, Some(1), "and done after");
}

/// Cancelled, nothing changes. In an open sketch a parameter is changed as before, and the sketch stays.
#[test]
fn cancelled_or_asked_for_in_a_sketch() {
    let (mut h, go) = held(&block());
    let before = left(&h);
    h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
    h.frames(1);
    h.app.cancel_computing();
    drop(go);
    settle(&mut h);
    assert!(left(&h) == before, "the design is as it was");

    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run_heavy("parameters.change", json!({"name": "tall", "expression": "17 mm"})).unwrap();
    settle(&mut h);
    assert!(h.app.session.active_sketch.is_some(), "the sketch is still open");
    assert!(h.app.session.doc.params.iter().any(|p| p.name == "tall" && p.expr == "17 mm"));
}

/// A played study whose keys change a parameter keeps the design it started from in the session: a
/// command that changes nothing leaves it there, and an earlier step is that design's again.
#[test]
fn a_command_that_changes_nothing_keeps_a_played_studys_start() {
    let study = json!({"name": "Grow", "steps": 10, "params": [{"step": 5, "name": "tall", "value": "20 mm"}]});
    let mut design = block();
    design.push(("motion.study", study));
    let round = json!(2);
    for (id, p) in [
        ("timeline.roll_to", json!({})),
        ("timeline.suppress", json!({"feature": round, "suppressed": false})),
        ("parameters.change", json!({"name": "r", "expression": "3 mm"})),
    ] {
        let (mut beside, mut here) = (harness(), harness());
        for h in [&mut beside, &mut here] {
            run(h, &design);
        }
        beside.app.apply_off_thread = Some(Duration::ZERO);
        let mut tall = Vec::new();
        for h in [&mut beside, &mut here] {
            let value = |h: &Harness| h.app.session.doc.params.iter().find(|p| p.name == "tall").unwrap().expr.clone();
            h.app.run("motion.play", json!({"study": "Grow", "step": 10})).unwrap();
            assert_eq!(value(h), "20 mm");
            h.app.run_heavy(id, p.clone()).unwrap();
            settle(h);
            h.app.run("motion.play", json!({"study": "Grow", "step": 0})).unwrap();
            tall.push(value(h));
        }
        assert_eq!(tall[0], tall[1], "{id}");
        if id == "timeline.roll_to" {
            assert_eq!(tall[0], "10 mm", "step 0 is the design the study started from");
        }
        same(&beside, &here, id);
    }

    // Played while the command is computed.
    let (mut h, go) = held(&design);
    h.app.run_heavy("timeline.roll_to", json!({})).unwrap();
    h.app.run("motion.play", json!({"study": "Grow", "step": 10})).unwrap();
    drop(go);
    settle(&mut h);
    h.app.run("motion.play", json!({"study": "Grow", "step": 0})).unwrap();
    assert!(h.app.session.doc.params.iter().any(|p| p.name == "tall" && p.expr == "10 mm"), "played meanwhile");
}
