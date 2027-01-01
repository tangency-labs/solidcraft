//! Modes: Sketch, Annotate, Assemble and Form are each entered, worked in and left with Finish or
//! Cancel. This side table has one row per mode (D6 in `docs/design/ui-architecture.md`: command
//! state lives in a table keyed by command id, not in new `CommandSpec` fields). A row names the
//! mode's Begin, Finish and Cancel commands, says when it is open, and gives each command a
//! [`Verdict`]: it works inside the mode, it leaves the mode (Finish first), or it is refused
//! until the mode is finished. A refusal goes through [`CommandSpec::allowed`], so the ribbon,
//! command search, shortcuts and agents all see the same greyed command with the same reason.
//!
//! Annotate and Assemble keep their state here, in one [`Entry`] (`Session::mode`): the design
//! when the mode began, for Cancel, and the place in the undo history its steps start, so Finish
//! folds them into one step. Sketch and Form are rows through adapters: they keep their own state
//! and their own rules for what ends them (`edit_start.rs`, `forms_prototype.rs`), and the table
//! only reports them, so nothing about them changes here. Drawing and Render are workspaces, not
//! modes: no row ever refuses a command of theirs.

use std::sync::Arc;

use solidcraft_doc::Document;

use super::CommandSpec;
use crate::{Session, Snapshot};

/// A mode a design can be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Sketch,
    Annotate,
    Assemble,
    Form,
}

/// What a command does while a mode is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It works inside the mode, which stays open.
    Inside,
    /// When it begins an edit, the mode is finished first (its steps kept as one).
    Exits,
    /// It is refused until the mode is finished: "Finish <mode> first".
    Blocked,
}

/// One mode's row.
pub struct Row {
    pub mode: Mode,
    /// The mode's name, as the refusal says it: "Finish Assemble first".
    pub name: &'static str,
    /// The commands that enter it.
    pub begin: &'static [&'static str],
    pub finish: &'static str,
    pub cancel: &'static str,
    /// Whether the mode is open in the design shown.
    pub open: fn(&Session) -> bool,
    /// Each command's verdict while it is open; `None` for a mode that decides that itself
    /// (Sketch, Form: the adapters).
    pub verdict: Option<fn(&CommandSpec) -> Verdict>,
}

/// Every mode, in the order the open one is looked for.
pub static MODES: &[Row] = &[
    // Adapter: the open sketch (model or sheet) and its rules, unchanged.
    Row {
        mode: Mode::Sketch,
        name: "Sketch",
        begin: &["sketch.create", "sketch.create3d", "sketch.edit", "drawing.sketch.create", "drawing.sketch.edit"],
        finish: "sketch.finish",
        cancel: "sketch.cancel",
        open: |s| s.active_sketch.is_some() || s.sheet_sketching(),
        verdict: None,
    },
    Row {
        mode: Mode::Annotate,
        name: "Annotate",
        begin: &[super::annotation_mode::BEGIN],
        finish: super::annotation_mode::FINISH,
        cancel: super::annotation_mode::CANCEL,
        open: Session::annotating,
        verdict: Some(super::annotation_mode::verdict),
    },
    Row {
        mode: Mode::Assemble,
        name: "Assemble",
        begin: &[super::assemble_mode::BEGIN],
        finish: super::assemble_mode::FINISH,
        cancel: super::assemble_mode::CANCEL,
        open: Session::assembling,
        verdict: Some(super::assemble_mode::verdict),
    },
    // Adapter: a Form being edited and its rules, unchanged.
    Row {
        mode: Mode::Form,
        name: "Form",
        begin: &["form.prototype.create", "form.edit", "form.extrude", "form.pipe", "form.revolve", "form.surface"],
        finish: "form.prototype.commit",
        cancel: "form.prototype.close",
        open: |s| s.forms_prototype.is_some(),
        verdict: None,
    },
];

/// The row of `mode`.
pub fn row(mode: Mode) -> Option<&'static Row> {
    MODES.iter().find(|row| row.mode == mode)
}

/// The mode open in the design shown, if any: Annotate or Assemble (`Session::mode`) first, then
/// the adapters' modes in table order.
pub fn open(s: &Session) -> Option<&'static Row> {
    s.mode_entry().and_then(|entry| row(entry.mode)).or_else(|| MODES.iter().find(|row| (row.open)(s)))
}

/// What `spec` does in the mode open now: [`Verdict::Inside`] with no mode open, for a mode's own
/// commands, and for the adapters.
pub fn verdict(s: &Session, spec: &CommandSpec) -> Verdict {
    let Some(row) = open(s) else { return Verdict::Inside };
    if row.begin.contains(&spec.id) || spec.id == row.finish || spec.id == row.cancel {
        return Verdict::Inside;
    }
    row.verdict.map_or(Verdict::Inside, |verdict| verdict(spec))
}

/// The refusal for a command the open mode blocks. Only a command asked for directly (from the
/// window, a script or an agent) is refused: one that a running command runs for itself
/// (`frames::depth`) is part of that command.
pub(crate) fn gate(s: &Session, spec: &CommandSpec) -> std::result::Result<(), String> {
    if crate::frames::depth() > 0 || verdict(s, spec) != Verdict::Blocked {
        return Ok(());
    }
    let name = open(s).map_or("the mode", |row| row.name);
    Err(format!("Finish {name} first"))
}

/// A mode as it was entered (Annotate, Assemble).
#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) mode: Mode,
    /// The design it was entered in: another design open in the session is never in the mode.
    pub(crate) document_id: String,
    /// The design as it was then, for Cancel.
    pub(crate) doc: Arc<Document>,
    /// The newest undo step then: the mode's steps are the ones after it.
    pub(crate) undo_top: Option<Arc<Document>>,
    /// How many undo steps there were then. Two steps can hold the same design (a visibility
    /// change keeps it), so the entry is the newest step holding it at or before this place.
    pub(crate) undo_len: usize,
    /// Annotate mode's active annotation plane, the one its tools put annotations on.
    pub(crate) plane: Option<u64>,
    /// The placements not captured yet then (moved but not written to the design), for Cancel.
    pub(crate) pending: Pending,
    /// What the timeline came to then, for Cancel: without it the next evaluation takes the steps
    /// Cancel drops for a changed capture, and puts the joints driven before the mode back to it.
    capture_state: CaptureState,
}

/// [`Session::last_capture_state`].
type CaptureState = Option<(std::collections::BTreeMap<u64, solidcraft_doc::Mat>, std::collections::BTreeMap<u64, solidcraft_doc::CapturedJoint>)>;

/// The placements not captured yet, kept beside the design (`Session::pending_moves` and its
/// records).
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Pending {
    moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    exploded: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    records: Vec<crate::PendingMoveRecord>,
    joint_bases: crate::joint_places::JointBases,
}

impl Pending {
    fn of(s: &Session) -> Pending {
        Pending {
            moves: s.pending_moves.clone(),
            exploded: s.exploded.clone(),
            records: s.pending_move_records.clone(),
            joint_bases: s.pending_joint_bases.clone(),
        }
    }
}

impl Session {
    /// The mode entry open in the design shown.
    pub(crate) fn mode_entry(&self) -> Option<&Entry> {
        self.mode.as_ref().filter(|entry| entry.document_id == self.document_id)
    }

    /// Whether `mode` is open in the design shown (Annotate or Assemble).
    pub(crate) fn in_mode(&self, mode: Mode) -> bool {
        self.mode_entry().is_some_and(|entry| entry.mode == mode)
    }

    /// Enter `mode`, recording where it began. Another entry (in another design) is replaced.
    pub(crate) fn begin_mode(&mut self, mode: Mode, plane: Option<u64>) {
        self.mode = Some(Entry {
            mode,
            document_id: self.document_id.clone(),
            doc: self.doc.clone(),
            undo_top: self.undo.last().map(|step| step.doc.clone()),
            undo_len: self.undo.len(),
            plane,
            pending: Pending::of(self),
            capture_state: self.last_capture_state.clone(),
        });
        self.revision += 1;
    }

    /// A command begins an edit: the open mode is finished first when its row says the command
    /// leaves it, keeping what it did as one step, as Finish does.
    pub(crate) fn finish_mode_for(&mut self, spec: &CommandSpec) {
        if let Some(entry) = self.mode_entry()
            && verdict(self, spec) == Verdict::Exits
        {
            let label = row(entry.mode).map_or("Mode", |row| row.name);
            fold(self, label);
        }
    }

    /// Whether `entry` (a computed session's) is the live session's own mode entry, copied.
    pub(crate) fn is_live_mode(&self, entry: &Entry) -> bool {
        self.mode.as_ref().is_some_and(|live| live.mode == entry.mode && live.document_id == entry.document_id)
    }

    /// A computed session's mode, adopted with its result. An entry the worker began was bound
    /// to the live history before its steps were appended (`accept_computed`); one it ended ends
    /// here too.
    pub(crate) fn adopt_mode(&mut self, computed: Option<Entry>) {
        self.mode = match (self.mode.take(), computed) {
            (Some(live), Some(worker)) if live.mode == worker.mode && live.document_id == worker.document_id => {
                Some(Entry { plane: worker.plane, ..live })
            }
            (_, worker) => worker,
        };
    }
}

/// Where the mode's steps begin in the history, while it still leads back to where the mode was
/// entered: the step after the newest one then (found at or before its place, which the undo
/// limit may have moved down), and every step since is the model's.
fn steps_start(s: &Session, entry: &Entry) -> Option<usize> {
    let start = match &entry.undo_top {
        Some(top) => {
            let before = s.undo.get(..entry.undo_len.min(s.undo.len()))?;
            before.iter().rposition(|step| Arc::ptr_eq(&step.doc, top))? + 1
        }
        None if entry.undo_len == 0 => 0,
        None => return None,
    };
    let since = s.undo.get(start..)?;
    since.iter().all(|step| step.part.is_none()).then_some(start)
}

/// Leave the mode, its steps made one step labelled `label`: the first step holds the design
/// from before them all. Returns how many steps it had.
pub(crate) fn fold(s: &mut Session, label: &str) -> usize {
    let Some(entry) = s.mode.take() else { return 0 };
    if entry.document_id != s.document_id {
        return 0;
    }
    s.revision += 1;
    let Some(start) = steps_start(s, &entry) else { return 0 };
    let steps = s.undo.len().saturating_sub(start);
    if steps > 0 {
        // A Section Analysis turned on or off in the mode keeps its undo: the folded step puts
        // back the section from before the first change to it.
        let section = s.undo.get(start..).and_then(|since| since.iter().find_map(|step| step.section.clone()));
        let owner = s.undo.get(start..).and_then(Snapshot::shared_owner);
        s.undo.truncate(start + 1);
        if let Some(step) = s.undo.get_mut(start) {
            step.plugin_owner = owner;
            step.label = label.to_string();
            if step.section.is_none() {
                step.section = section;
            }
        }
    }
    steps
}

/// Leave the mode without keeping what changed in it: the design, and the placements not
/// captured yet, go back to how they were when the mode began, as one step labelled `label` that
/// Undo brings back. `None` when the undo history no longer leads back there; otherwise how many
/// steps were dropped.
pub(crate) fn cancel(s: &mut Session, label: &str) -> Option<usize> {
    let entry = s.mode_entry().cloned()?;
    let start = steps_start(s, &entry)?;
    let steps = s.undo.len().saturating_sub(start);
    s.mode = None;
    let moved = Pending::of(s) != entry.pending;
    if steps > 0 || moved {
        // One step that Undo brings back: the design as the mode left it.
        let left = Snapshot::of(s, label);
        s.undo.truncate(start);
        // A drawing's undone steps stay; the model's are replaced, as by any model change.
        s.redo.retain(|step| step.part.is_some());
        s.doc = entry.doc;
        s.pending_moves = entry.pending.moves;
        s.exploded = entry.pending.exploded;
        s.pending_move_records = entry.pending.records;
        s.pending_joint_bases = entry.pending.joint_bases;
        s.last_capture_state = entry.capture_state;
        s.forget_joint_places_of(&left);
        s.undo.push(left);
        s.selection.clear();
    }
    s.revision += 1;
    Some(steps)
}

#[cfg(test)]
#[path = "mode_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
