//! Assemble mode (#28099): a mode for putting parts together by hand, entered and left like a
//! sketch or Annotate mode. While it is open a part is dragged straight into place: a left drag
//! moves it (as anywhere, `occurrence.drag`), and an Alt + left drag on a free part turns it about
//! one axis (`occurrence.drag` with `rotate`), which only this mode allows. Each drag is its own undo step
//! while the mode is open; `assemble.finish` (or Esc twice) keeps them as one step, and
//! `assemble.cancel` puts every part back where it was when the mode began.
//!
//! The mode's row in the mode table (`mode.rs`, [`verdict`]): commands that make or change
//! geometry are refused until the mode is finished ("Finish Assemble first"), so they show greyed
//! wherever they are offered; entering a sketch or Annotate mode finishes it first; everything
//! else (components, joints, positions, the view, files, drawings, rendering) works inside it.

use serde_json::{Value, json};

use super::CommandSpec;
use super::mode::{Mode, Verdict};
use crate::schema::assemble_mode::ModeResult;
use crate::schema::render_info::NoParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

pub(super) const BEGIN: &str = "assemble.begin";
pub(super) const FINISH: &str = "assemble.finish";
pub(super) const CANCEL: &str = "assemble.cancel";

/// The undo step that Finish makes of the mode's steps, and the one Cancel leaves.
const STEP: &str = "Assemble";

const CONTRACT: TypedContract<NoParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(BEGIN, "Assemble Mode", crate::checked!("assemble.begin", begin)).begins_edit()
        .icon("component").noundo().contract(&CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Enters Assemble mode: drag a part to move it, Alt-drag a free part to turn it. Commands that make or change geometry wait until the mode is finished. An open sketch is finished first. Nothing in the design changes; Finish keeps what the mode did as one undo step."),
    CommandSpec::new(FINISH, "Finish Assemble", crate::checked!("assemble.finish", finish))
        .icon("finish").noundo().enabled(assembling).contract(&CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Leaves Assemble mode, keeping what it did as one undo step → steps: how many changes were made in it. The parts stay where they were dragged."),
    CommandSpec::new(CANCEL, "Cancel Assemble", crate::checked!("assemble.cancel", cancel))
        .icon("sketch_cancel").noundo().enabled(assembling).contract(&CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Leaves Assemble mode without keeping what changed in it: every part goes back to where it was when the mode began, as one step that Undo brings back. Refused when the undo history no longer leads back there (use Undo instead)."),
];

/// The command families that make or change geometry: refused while Assemble mode is open.
const GEOMETRY: &[&str] = &[
    "solid",
    "surface",
    "construct",
    "sheet",
    "plastic",
    "weld",
    "frame",
    "form",
    "mesh",
    "canvas",
    "pointcloud",
    "face",
    "scan",
    "gear",
    "pulley",
    "shaft_spline",
];

/// The timeline commands that change what the features build: refused while Assemble mode is
/// open, as the geometry commands are. Rolling the timeline, renaming and grouping still work.
const TIMELINE_EDITS: &[&str] = &[
    "timeline.add",
    "timeline.delete",
    "timeline.edit",
    "timeline.move_many",
    "timeline.paste",
    "timeline.redefine",
    "timeline.reorder",
    "timeline.reorder_many",
    "timeline.suppress",
];

/// The commands that enter another mode: Assemble mode is finished first.
const OTHER_MODES: &[&str] = &["sketch.create", "sketch.create3d", "sketch.edit", "drawing.sketch.create", "drawing.sketch.edit", "annotation.begin"];

/// Assemble mode's row in the mode table (`mode.rs`). A geometry command that changes the design
/// (one with an undo step, or one that begins an edit) is blocked; reading, measuring or exporting
/// with one is not. Drawing and Render commands are never blocked: workspaces stay independent.
pub(super) fn verdict(spec: &CommandSpec) -> Verdict {
    if OTHER_MODES.contains(&spec.id) {
        return Verdict::Exits;
    }
    let family = spec.id.split('.').next().unwrap_or_default();
    let changes = spec.undoable || !matches!(spec.edit_start, crate::EditStart::Preserve);
    if (GEOMETRY.contains(&family) && changes && spec.effect == craft_plugin::Effect::Edit) || TIMELINE_EDITS.contains(&spec.id) {
        return Verdict::Blocked;
    }
    Verdict::Inside
}

impl Session {
    /// Whether Assemble mode is open in the design shown.
    pub fn assembling(&self) -> bool {
        self.in_mode(Mode::Assemble)
    }
}

fn assembling(s: &Session) -> std::result::Result<(), String> {
    if s.assembling() { Ok(()) } else { Err("not in Assemble mode (Assemble Mode first)".into()) }
}

fn reply(s: &Session, steps: usize) -> Result<Value> {
    Ok(json!(ModeResult { assembling: s.assembling(), steps, uncaptured_only: false }))
}

fn begin(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(BEGIN, p)?;
    if s.sheet_sketching() {
        return Err(crate::params::bad(BEGIN, "a sheet sketch is open: finish it first"));
    }
    if !s.assembling() {
        s.begin_mode(Mode::Assemble, None);
    }
    reply(s, 0)
}

fn finish(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(FINISH, p)?;
    assembling(s).map_err(|why| crate::params::bad(FINISH, why))?;
    let steps = super::mode::fold(s, STEP);
    reply(s, steps)
}

fn cancel(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(CANCEL, p)?;
    assembling(s).map_err(|why| crate::params::bad(CANCEL, why))?;
    let history = s.undo.len();
    let steps = super::mode::cancel(s, STEP)
        .ok_or_else(|| crate::params::bad(CANCEL, "the undo history no longer leads back to where Assemble began: use Undo to go back"))?;
    // With no step to drop, Cancel adds an undo step only when it took back uncaptured moves.
    let uncaptured_only = steps == 0 && s.undo.len() > history;
    Ok(json!(ModeResult { assembling: s.assembling(), steps, uncaptured_only }))
}
