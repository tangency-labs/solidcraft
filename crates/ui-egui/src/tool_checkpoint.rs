//! The checkpoint a window tool itself goes back to, on Escape or Cancel: an open dialog, a drag, a
//! turn. It takes no place of the 16 checkpoints kept for the person and their agents, and none of
//! theirs pushes it out while the tool is open (#40380).
use serde_json::json;
use solidcraft_engine::Session;

/// Take one of the design as it is now. `None` where the command is refused.
pub(crate) fn take(session: &mut Session) -> Option<u64> {
    let id = session.execute("edit.checkpoint", &json!({"internal": true})).ok()?["checkpoint"].as_u64()?;
    session.hold_checkpoint(id);
    Some(id)
}

/// Take 16 ordinary checkpoints, all there is place for.
#[cfg(test)]
pub(crate) fn sixteen(app: &mut crate::SolveApp) -> Vec<u64> {
    (0..16).map(|_| app.session.checkpoint()).collect()
}

/// All of `kept` can be gone back to, and no checkpoint taken after them is left. Leaves the
/// design as it was at the last of them.
#[cfg(test)]
#[track_caller]
pub(crate) fn assert_only(app: &mut crate::SolveApp, kept: &[u64], when: &str) {
    let last = kept.last().copied().unwrap_or_default();
    for own in last + 1..last + 40 {
        let r = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": own, "keep": true}));
        assert!(r.is_err(), "{when}: the tool's own checkpoint {own} is still there");
    }
    for id in kept {
        let r = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": id, "keep": true}));
        assert!(r.is_ok(), "{when}: checkpoint {id}: {r:?}");
    }
}
