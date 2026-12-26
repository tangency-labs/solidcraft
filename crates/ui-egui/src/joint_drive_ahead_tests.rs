//! An agent's `joint.drive` is computed ahead on a copy with the rest of its batch, then the
//! window runs the batch for real (#32462). The window's run solved every drive again: the whole
//! assembly, and with contact sets on the motion sampled and its contact geometry built again, on
//! the window thread. It now takes each drive the copy computed from the same start.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use solidcraft_engine::cmd::drives_solved;

use crate::control::ControlRequest;
use crate::control_job::JobTarget;

/// A reply without its times (`ms`, `*_ms`), which differ from one run to the next.
fn untimed(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            Value::Object(o.iter().filter(|(k, _)| *k != "ms" && !k.ends_with("_ms")).map(|(k, v)| (k.clone(), untimed(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(untimed).collect()),
        _ => v.clone(),
    }
}

/// The batch of an agent exploring a mechanism: the arm driven, a measure, the arm driven again,
/// and the follower driven.
fn drives(arm: u64, follower: u64) -> Value {
    let step = |command: &str, params: Value| json!({"command": command, "params": params});
    json!({"commands": [
        step("joint.drive", json!({"joint": arm, "value": 30})),
        step("inspect.measure", json!({})),
        step("joint.drive", json!({"joint": arm, "value": 60})),
        step("joint.drive", json!({"joint": follower, "value": 45})),
    ]})
}

/// The batch leaves the window thread and its drives are solved on the copy. The window's run
/// of the batch solves none of them again: it counts no drive solved on the window thread, where
/// the same batch run at once solves each. The reply (but for times), the design and the undo
/// history are those of the batch run at once.
#[test]
fn drives_computed_ahead_are_not_solved_again_on_the_window_thread() {
    let (mut h, arm, follower) = crate::control::tests::joint_drive_design();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let request = drives(arm, follower);
    let base = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    let (req, reply) = ControlRequest::new("engine.batch", request.clone());
    assert!(req.ticket.take());
    let solved = drives_solved();
    let left = h.app.offload_control_into(&h.ctx, req, JobTarget::App);
    assert!(left.is_none(), "the batch leaves the window thread");
    assert!(Arc::ptr_eq(&base, &h.app.session.doc), "nothing applied while it computes");
    h.app.wait_control_job_for_test();
    h.app.poll_control_jobs(&h.ctx);
    let beside = reply.try_recv().expect("answered once the copy is done");
    assert_eq!(drives_solved() - solved, 0, "the window thread solved no drive: {beside}");
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["completed"], 4, "{beside}");
    let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
    assert!(history > undo);
    assert!(*doc != *base, "the drives moved the design");

    let (mut twin, ..) = crate::control::tests::joint_drive_design();
    twin.app.home.open = false;
    twin.app.apply_off_thread = None;
    assert!(*base == *twin.app.session.doc, "the design the batch was sent for");
    let (req, at_once) = ControlRequest::new("engine.batch", request);
    assert!(req.ticket.take());
    let req = twin.app.offload_control_into(&twin.ctx, req, JobTarget::App).expect("runs at once");
    let solved = drives_solved();
    twin.app.run_control(&twin.ctx, req);
    assert_eq!(drives_solved() - solved, 3, "run at once, the window thread solves each drive");
    let here = at_once.try_recv().expect("answered at once");
    assert_eq!(untimed(&beside), untimed(&here));
    assert!(*doc == *twin.app.session.doc, "the same design");
    assert_eq!(history, twin.app.session.undo.len(), "the same history");
}
