//! Assemble mode (#28099): a mode for putting parts together by hand, entered like a sketch or
//! Annotate mode. While it is open a part is dragged straight into place: a left drag moves it
//! (as anywhere, `occurrence.drag`), and a right drag on a free part spins it freely
//! (`occurrence.drag` with `rotate`), which only this mode allows. Each drag captures the part's
//! position as its own undo step, so the mode itself keeps no history: `assemble.finish` (or Esc
//! twice) just leaves it. Entering a sketch or Annotate mode leaves it too.

use serde_json::{Value, json};

use super::CommandSpec;
use crate::schema::assemble_mode::ModeResult;
use crate::schema::render_info::NoParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const BEGIN: &str = "assemble.begin";
const FINISH: &str = "assemble.finish";

const CONTRACT: TypedContract<NoParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(BEGIN, "Assemble Mode", crate::checked!("assemble.begin", begin)).begins_edit()
        .icon("component").noundo().contract(&CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Enters Assemble mode: drag a part to move it, right-drag a free part to spin it; each drag captures its position as one undo step. An open sketch is finished first. Nothing in the design changes."),
    CommandSpec::new(FINISH, "Finish Assemble", crate::checked!("assemble.finish", finish))
        .icon("finish").noundo().enabled(assembling).contract(&CONTRACT).output(output_schema_for::<ModeResult>)
        .params("Leaves Assemble mode. The parts stay where they were dragged (each drag is already its own undo step)."),
];

impl Session {
    /// Whether Assemble mode is open in the design shown.
    pub fn assembling(&self) -> bool {
        self.assembling.as_deref() == Some(self.document_id.as_str())
    }

    /// Another mode begins (a sketch, a sheet sketch, Annotate mode): Assemble mode ends first.
    pub(crate) fn finish_assembling_for(&mut self, command: &str) {
        let other_mode = command.starts_with("sketch.") || matches!(command, "drawing.sketch.create" | "drawing.sketch.edit" | "annotation.begin");
        if self.assembling.is_some() && other_mode {
            self.assembling = None;
            self.revision += 1;
        }
    }
}

fn assembling(s: &Session) -> std::result::Result<(), String> {
    if s.assembling() { Ok(()) } else { Err("not in Assemble mode (Assemble Mode first)".into()) }
}

fn reply(s: &Session) -> Result<Value> {
    Ok(json!(ModeResult { assembling: s.assembling() }))
}

fn begin(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(BEGIN, p)?;
    if s.sheet_sketching() {
        return Err(crate::params::bad(BEGIN, "a sheet sketch is open: finish it first"));
    }
    if !s.assembling() {
        s.assembling = Some(s.document_id.clone());
        s.revision += 1;
    }
    reply(s)
}

fn finish(s: &mut Session, p: &Value) -> Result<Value> {
    crate::schema::read::<NoParams>(FINISH, p)?;
    assembling(s).map_err(|why| crate::params::bad(FINISH, why))?;
    s.assembling = None;
    s.revision += 1;
    reply(s)
}
