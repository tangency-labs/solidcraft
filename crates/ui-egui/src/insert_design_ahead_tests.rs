//! An agent's batch that inserts a saved design (or relinks one) is computed ahead on a copy like
//! its other design changes: its `path` names a design it only reads. The batch ran whole on the
//! window thread, and the clearance checks after the insert measured every pair there, which froze
//! the window for up to a minute and a half on an assembly.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use serde_json::{Value, json};

use crate::control_job::{JobTarget, computes_ahead};
use crate::scenario::Harness;

/// A 40 × 40 × 5 plate, the window's design.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 5})).unwrap();
    h
}

/// A 10 mm block saved at `path`, for the plate's design to link.
fn save_block(path: &Path) {
    let mut block = solidcraft_engine::Session::default();
    block.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    block.execute("file.save", &json!({"path": path})).unwrap();
}

/// The batch as an agent sends it: a checkpoint, the block inserted above the plate, a clearance
/// check, the block moved, and the check again.
fn insert_and_check(block: &Path) -> Value {
    let step = |command: &str, params: Value| json!({"command": command, "params": params});
    let clearance = step("inspect.clearance", json!({"clearance": 50}));
    json!({"commands": [
        step("edit.checkpoint", json!({})),
        step("component.insert_design", json!({"path": block, "name": "Block", "translate": [5, 5, 10]})),
        clearance.clone(),
        step("occurrence.move", json!({"occurrence": "Block:1", "translate": [10, 0, 0], "move_grounded": true})),
        clearance,
    ]})
}

/// A reply without its times (`ms`, `*_ms`) and without how many pairs were reused, which differ
/// from one run to the next.
fn comparable(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.iter().filter(|(k, _)| *k != "ms" && !k.ends_with("_ms") && *k != "pairs_reused").map(|(k, v)| (k.clone(), comparable(v))).collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(comparable).collect()),
        _ => v.clone(),
    }
}

/// Poll the window's control jobs until `reply` lands (a minute at most).
fn answered(h: &mut Harness, reply: &Receiver<Value>) -> Value {
    for _ in 0..6000 {
        h.app.poll_control_jobs(&h.ctx);
        if let Ok(v) = reply.try_recv() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no reply");
}

/// Insert Design and Relink Source only read the design their `path` names: they compute ahead.
/// A file an importer plugin reads, another parameter naming a file, or a command that writes
/// the file it names keeps the command on the window thread, as before.
#[test]
fn a_command_that_only_reads_the_design_it_names_computes_ahead() {
    let insert = |params: Value| computes_ahead("component.insert_design", &params);
    assert!(insert(json!({"path": "block.sc", "translate": [5, 5, 10]})));
    assert!(insert(json!({"path": "block.json", "format": null})));
    assert!(computes_ahead("component.relink", &json!({"component": 3, "path": "block.sc"})));

    assert!(!insert(json!({"path": "board.kicad_pcb"})), "an importer reads it");
    assert!(!insert(json!({"path": "block.sc", "format": "acme.importer"})), "an importer reads it");
    assert!(!insert(json!({"path": "block.sc", "file": "other.sc"})));
    assert!(!computes_ahead("component.extract", &json!({"component": 3, "path": "block.sc"})), "it writes the file");
    assert!(!computes_ahead("file.save_as", &json!({"path": "block.sc"})));
}

/// The batch leaves the window thread: the insert, the move and both clearance checks are
/// computed ahead on a copy, so the window's run of the batch measures no pair, each comes from
/// the pair cache the copy filled. The reply (but for how many pairs were reused), the design and
/// its history are those of the batch run at once on the window thread.
#[test]
fn a_batch_that_inserts_a_design_measures_its_clearance_checks_beside_the_window() {
    let mut h = plate();
    let block = h.dir.join("block.sc");
    save_block(&block);
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let request = insert_and_check(&block);
    let base = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let (req, reply) = crate::ControlRequest::new("engine.batch", request.clone());
    assert!(req.ticket.take());
    let left = h.app.offload_control_into(&h.ctx, req, JobTarget::App);
    assert!(left.is_none(), "the batch leaves the window thread");
    assert!(h.app.agent_computing().is_some(), "its insert computes ahead");
    assert!(Arc::ptr_eq(&base, &h.app.session.doc), "nothing applied while it computes");
    let beside = answered(&mut h, &reply);
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["completed"], 5, "{beside}");
    for k in [2, 4] {
        let check = &beside["result"]["results"][k];
        let tested = check["pairs_tested"].as_u64().unwrap_or_default();
        assert!(tested > 0, "step {k} checks pairs: {check}");
        assert_eq!(check["pairs_reused"].as_u64(), Some(tested), "step {k}: the window measured no pair: {check}");
    }
    let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
    assert!(history > undo);

    let mut twin = plate();
    twin.app.apply_off_thread = None;
    assert!(*base == *twin.app.session.doc, "the design the batch was sent for");
    let (req, at_once) = crate::ControlRequest::new("engine.batch", request);
    assert!(req.ticket.take());
    let req = twin.app.offload_control_into(&twin.ctx, req, JobTarget::App).expect("runs at once");
    twin.app.run_control(&twin.ctx, req);
    let here = at_once.try_recv().expect("answered at once");
    assert_eq!(comparable(&beside), comparable(&here));
    assert!(*doc == *twin.app.session.doc, "the same design");
    assert_eq!(history, twin.app.session.undo.len(), "the same history");
}
