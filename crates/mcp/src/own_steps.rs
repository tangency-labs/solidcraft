//! Whether anyone else changed the design while a `batch`, a `run_script` or a `check_parameters`
//! ran its steps.
//!
//! They go back by restoring a checkpoint of the whole design, its undo history included. In a
//! running app a person can edit the design meanwhile, and the restore would take that edit back
//! too, with nothing left to redo it from. So the app says with each command's reply which
//! revision the design had right before and right after it ran (`revisions`,
//! `docs/control-protocol.md`). A step that did not start from the revision the step before it
//! left comes after somebody else's change, and then the design is left as it is and the reply
//! says so.

use serde_json::json;

use crate::backend::{Backend, DesignState, Revisions};

/// Why a rollback was refused, for the reply's `rollback_refused`.
pub(crate) const REFUSED: &str = "the design also changed outside these steps while they ran (someone else edited it, or the app finished rebuilding \
     a design saved by another version), and going back would have removed that change: the steps that ran are still in the design. \
     Inspect it, and undo or delete what they made before sending them again";

/// Why it is not known whether the design went back: no reply to the restore came, or it was sent
/// twice, and its own first run may be what the second one failed on. The app's error follows.
const UNSURE: &str = "the app did not confirm that the design went back, and it may have: inspect it before undoing anything or sending \
     the steps again";

/// The design the steps ran in is closed: there is nothing to go back in, and no other design is
/// touched. Said only where the requests named it by its id: a title or path that no open design has
/// any more may be that of one saved under another name.
pub(crate) const CLOSED: &str = "the design these steps ran in was closed before they were done, so there is nothing to go back in; no other \
     open design was changed";

/// The design as the call's own steps leave it.
#[derive(Default)]
pub(crate) struct OwnSteps {
    /// The design's revision after the last own step. `None`: not known, and then nothing is
    /// compared: the commands run in this process (which has no second editor), the app does not
    /// say, or a step may still be running.
    left: Option<u64>,
    /// Somebody else changed the design between two own steps.
    others: bool,
}

impl OwnSteps {
    /// Right after the call's checkpoint was taken: the design the checkpoint holds.
    pub(crate) fn begin(b: &dyn Backend) -> OwnSteps {
        OwnSteps { left: if let Revisions::Said { after, .. } = b.last_revisions() { Some(after) } else { None }, others: false }
    }

    /// Right after step `id` was answered, `ok` or not: a command can change the design before its
    /// error.
    pub(crate) fn ran(&mut self, b: &mut dyn Backend, id: &str, ok: bool) {
        match b.last_revisions() {
            Revisions::Said { before, after } => {
                self.others |= self.left.zip(before).is_some_and(|(left, before)| left != before);
                self.left = Some(after);
            }
            // The app answers a few commands elsewhere (a file loaded, a plugin run), without the
            // revisions. A refused one applied nothing.
            Revisions::Unsaid if ok && self.left.is_some() && !crate::code_mode::is_pure_read(id) => {
                let now = b.call("document.revision", json!({})).ok();
                self.left = now.and_then(|v| DesignState::from_revision_reply(&v)).map(|s| s.revision);
            }
            Revisions::Unsaid => {}
            // It may still change the design, and that is no one else.
            Revisions::NoReply => self.left = None,
        }
    }

    /// Restore checkpoint `id`, unless that takes back somebody else's change. The checkpoint then
    /// stays: a request to drop it could reach another design, shown meanwhile, that has its own
    /// checkpoint of that number.
    ///
    /// # Errors
    /// Why the design did not go back: [`explained`] tells what the caller must know from a failed
    /// restore.
    pub(crate) fn go_back(&self, b: &mut dyn Backend, id: u64) -> Result<(), String> {
        if self.others {
            return Err(REFUSED.to_owned());
        }
        // The app compares once more in the restore itself, so no edit fits in between.
        match crate::tools::restore(b, id, self.left) {
            Ok(_) => Ok(()),
            Err(e) if e.contains(crate::server::NO_TAB_MATCHES) && b.names_design_by_id() => Err(CLOSED.to_owned()),
            Err(e) if matches!(b.last_revisions(), Revisions::Said { before: None, .. }) => Err(format!("{UNSURE} ({e})")),
            Err(e) if b.last_revisions() == Revisions::NoReply && !b.in_process() => Err(format!("{UNSURE} ({e})")),
            Err(e) if e.contains("external edit detected") => Err(REFUSED.to_owned()),
            Err(e) => Err(e),
        }
    }
}

/// Whether [`OwnSteps::go_back`] gave this error for the reply's `rollback_refused` (for
/// `check_parameters`, for its note): somebody else changed the design, it is closed, or it is not
/// known whether it went back.
pub(crate) fn explained(error: &str) -> bool {
    error == REFUSED || error == CLOSED || error.starts_with(UNSURE)
}
