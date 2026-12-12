//! Annotate mode (RFC 0025): the model's Annotate tab works like a sketch. `annotation.begin` enters
//! it on an annotation plane (or none yet: the first tool picks one), the tools add, edit and delete
//! annotations, each its own step while the mode is open, and `annotation.finish` leaves it with
//! everything done in it as one undo step. `annotation.cancel` leaves it and puts the design back as
//! it was when the mode began, as one step that Undo brings back. Another edit (Create Sketch, an
//! extrude) finishes the mode first, as it finishes a sketch.

use serde_json::{Value, json};

use super::CommandSpec;
use super::mode::{Mode, Verdict};
use crate::params::bad;
use crate::schema::annotation::{BeginParams, ModeResult};
use crate::schema::render_info::NoParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

pub(super) const BEGIN: &str = "annotation.begin";
pub(super) const FINISH: &str = "annotation.finish";
pub(super) const CANCEL: &str = "annotation.cancel";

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

/// Annotate mode's row in the mode table (`mode.rs`): its tools work inside it, and any other
/// command that begins an edit (Create Sketch, an extrude) finishes it first, as it finishes a
/// sketch. It refuses nothing.
pub(super) fn verdict(spec: &CommandSpec) -> Verdict {
    if TOOLS.contains(&spec.id) { Verdict::Inside } else { Verdict::Exits }
}

impl Session {
    /// Whether Annotate mode is open.
    pub fn annotating(&self) -> bool {
        self.in_mode(Mode::Annotate)
    }

    /// Annotate mode's active annotation plane, while the mode is open.
    pub fn annotation_plane_active(&self) -> Option<u64> {
        self.mode_entry().filter(|entry| entry.mode == Mode::Annotate).and_then(|entry| entry.plane)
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
    if s.annotating() {
        if let Some(entry) = s.mode.as_mut()
            && p.plane.is_some()
        {
            entry.plane = p.plane;
        }
        s.revision += 1;
    } else {
        s.begin_mode(Mode::Annotate, p.plane);
    }
    reply(s, 0)
}

fn finish(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(FINISH, p)?;
    annotating(s).map_err(|why| bad(FINISH, why))?;
    let steps = super::mode::fold(s, STEP);
    reply(s, steps)
}

fn cancel(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(CANCEL, p)?;
    annotating(s).map_err(|why| bad(CANCEL, why))?;
    let steps = super::mode::cancel(s, STEP)
        .ok_or_else(|| bad(CANCEL, "the undo history no longer leads back to where Annotate began: use Undo to go back"))?;
    reply(s, steps)
}
