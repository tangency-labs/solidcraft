//! Annotate mode (RFC 0025): the model's Annotate tab works like a sketch. `annotation.begin` enters
//! it on an annotation plane (or none yet: the first tool picks one), the tools add, edit and delete
//! annotations, each its own step while the mode is open, and `annotation.finish` leaves it with
//! everything done in it as one undo step. `annotation.cancel` leaves it and puts the design back as
//! it was when the mode began, as one step that Undo brings back. Another edit (Create Sketch, an
//! extrude) finishes the mode first, as it finishes a sketch.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::Document;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::annotation::{BeginParams, ModeResult};
use crate::schema::render_info::NoParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session, Snapshot};

const BEGIN: &str = "annotation.begin";
const FINISH: &str = "annotation.finish";
const CANCEL: &str = "annotation.cancel";

/// The tools on the Annotate tab that begin an edit of their own, and so would finish the mode,
/// were they not part of it.
const TOOLS: &[&str] = &["note.add"];

/// The undo step that Finish makes of the mode's steps, and the one Cancel leaves.
const STEP: &str = "Annotate";

const BEGIN_CONTRACT: TypedContract<BeginParams> = TypedContract::new();
const EXIT_CONTRACT: TypedContract<NoParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(BEGIN, "Annotate", crate::checked!("annotation.begin", begin)).begins_edit()
        .icon("drawing_gdt").noundo().contract(&BEGIN_CONTRACT).output(output_schema_for::<ModeResult>)
        .params("plane?: an annotation plane's id → enters Annotate mode on that plane (none: the first tool picks one), or, already in it, makes that plane the active one. An open sketch is finished first. Nothing in the design changes; Finish keeps what the mode did as one undo step."),
    CommandSpec::new(FINISH, "Finish Annotate", crate::checked!("annotation.finish", finish))
        .icon("finish").noundo().enabled(annotating).contract(&EXIT_CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Leaves Annotate mode, keeping what it did as one undo step → steps: how many changes were made in it."),
    CommandSpec::new(CANCEL, "Cancel Annotate", crate::checked!("annotation.cancel", cancel))
        .icon("sketch_cancel").noundo().enabled(annotating).contract(&EXIT_CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Leaves Annotate mode without keeping what changed in it: the design goes back to how it was when the mode began, as one step that Undo brings back. Refused when the undo history no longer leads back there (use Undo instead)."),
];

/// The mode as it was entered.
#[derive(Clone)]
pub(crate) struct AnnotateEntry {
    /// The design it was entered in: another design open in the session is never in the mode.
    document_id: String,
    /// The design as it was then, for Cancel.
    pub(crate) doc: Arc<Document>,
    /// The newest undo step then: the mode's steps are the ones after it.
    pub(crate) undo_top: Option<Arc<Document>>,
    /// How many undo steps there were then. Two steps can hold the same design (a visibility
    /// change keeps it), so the entry is the newest step holding it at or before this place.
    undo_len: usize,
    /// The active annotation plane, the one the tools put annotations on.
    pub(crate) plane: Option<u64>,
}

impl Session {
    /// Annotate mode, while it is open in the design shown.
    pub(crate) fn annotate_entry(&self) -> Option<&AnnotateEntry> {
        self.annotating.as_ref().filter(|entry| entry.document_id == self.document_id)
    }

    /// Whether Annotate mode is open.
    pub fn annotating(&self) -> bool {
        self.annotate_entry().is_some()
    }

    /// Annotate mode's active annotation plane, while the mode is open.
    pub fn annotation_plane_active(&self) -> Option<u64> {
        self.annotate_entry().and_then(|entry| entry.plane)
    }

    /// Another edit begins: the mode ends first, keeping what it did, as Finish does.
    pub(crate) fn finish_annotating_for(&mut self, command: &str) {
        if self.annotating.is_some() && !matches!(command, BEGIN | FINISH | CANCEL) && !TOOLS.contains(&command) {
            fold(self);
        }
    }
}

fn annotating(s: &Session) -> std::result::Result<(), String> {
    if s.annotating() { Ok(()) } else { Err("not in Annotate mode (Annotate first)".into()) }
}

fn reply(s: &Session, steps: usize) -> Result<Value> {
    Ok(json!(ModeResult { annotating: s.annotating(), plane: s.annotation_plane_active(), steps }))
}

fn begin(s: &mut Session, p: &Value) -> Result<Value> {
    let p = crate::schema::read::<BeginParams>(BEGIN, p)?;
    if s.sheet_sketching() {
        return Err(bad(BEGIN, "a sheet sketch is open: finish it first"));
    }
    if let Some(plane) = p.plane
        && !s.doc.annotations.planes.iter().any(|candidate| candidate.id == plane)
    {
        return Err(bad(BEGIN, format!("no annotation plane {plane}")));
    }
    match s.annotating.as_mut().filter(|entry| entry.document_id == s.document_id) {
        Some(entry) => {
            if p.plane.is_some() {
                entry.plane = p.plane;
            }
        }
        None => {
            s.annotating = Some(AnnotateEntry {
                document_id: s.document_id.clone(),
                doc: s.doc.clone(),
                undo_top: s.undo.last().map(|step| step.doc.clone()),
                undo_len: s.undo.len(),
                plane: p.plane,
            });
        }
    }
    s.revision += 1;
    reply(s, 0)
}

/// Where the mode's steps begin in the history, while it still leads back to where the mode was
/// entered: the step after the newest one then (found at or before its place, which the undo
/// limit may have moved down), and every step since is the model's.
fn steps_start(s: &Session, entry: &AnnotateEntry) -> Option<usize> {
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

impl Session {
    /// A computed session's Annotate mode, adopted with its result: an entry the worker began binds
    /// to the live history it follows; one it ended ends here too.
    pub(crate) fn adopt_annotating(&mut self, computed: Option<AnnotateEntry>) {
        self.annotating = match (self.annotating.take(), computed) {
            (Some(live), Some(worker)) => Some(AnnotateEntry { plane: worker.plane, ..live }),
            (None, Some(worker)) => {
                Some(AnnotateEntry { undo_top: self.undo.last().map(|step| step.doc.clone()), undo_len: self.undo.len(), ..worker })
            }
            (_, None) => None,
        };
    }
}

/// Leave the mode, its steps made one: the first step holds the design from before them all.
/// Returns how many steps it had.
fn fold(s: &mut Session) -> usize {
    let Some(entry) = s.annotating.take() else { return 0 };
    if entry.document_id != s.document_id {
        return 0;
    }
    let Some(start) = steps_start(s, &entry) else { return 0 };
    let steps = s.undo.len().saturating_sub(start);
    if steps > 0 {
        s.undo.truncate(start + 1);
        if let Some(step) = s.undo.get_mut(start) {
            step.label = STEP.to_string();
        }
    }
    s.revision += 1;
    steps
}

fn finish(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(FINISH, p)?;
    annotating(s).map_err(|why| bad(FINISH, why))?;
    let steps = fold(s);
    reply(s, steps)
}

fn cancel(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(CANCEL, p)?;
    annotating(s).map_err(|why| bad(CANCEL, why))?;
    let Some(entry) = s.annotate_entry().cloned() else { return reply(s, 0) };
    let Some(start) = steps_start(s, &entry) else {
        return Err(bad(CANCEL, "the undo history no longer leads back to where Annotate began: use Undo to go back"));
    };
    let steps = s.undo.len().saturating_sub(start);
    s.annotating = None;
    if steps > 0 {
        // One step that Undo brings back: the design as the mode left it.
        let left = Snapshot::of(s, STEP);
        s.undo.truncate(start);
        s.undo.push(left);
        // A drawing's undone steps stay; the model's are replaced, as by any model change.
        s.redo.retain(|step| step.part.is_some());
        s.doc = entry.doc;
        s.selection.clear();
    }
    s.revision += 1;
    reply(s, steps)
}
