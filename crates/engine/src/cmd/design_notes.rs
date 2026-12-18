//! Design notes (#33142): what each Assistant turn changed, saved with the design while the design
//! records them. `design_notes.record` is the per-design switch (the Assistant panel's Save notes
//! checkbox); the Assistant adds the entries itself at the end of a turn
//! (`solidcraft_doc::design_notes`).

use serde_json::Value;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::design_notes::{DesignNotesRecord, DesignNotesRecordParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const RECORD: TypedContract<DesignNotesRecordParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("design_notes.record", "Save Notes", crate::checked!("design_notes.record", record))
    .icon("drawing_note")
    .contract(&RECORD)
    .output(output_schema_for::<DesignNotesRecord>)
    .params("on?: bool (true: each Assistant turn that changes the design adds an entry to the design's notes: the time, the request, the features and parameters it changed; false: stop; neither: reads it) → on, entries: how many the design keeps. Saved with the design; off by default")];

/// Turn recording on or off, or read it. Setting what it already is changes nothing (no undo step).
fn record(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design_notes.record";
    let params: DesignNotesRecordParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(on) = params.on
        && s.doc.design_notes.record != on
    {
        s.doc_mut().design_notes.record = on;
    }
    let notes = &s.doc.design_notes;
    serde_json::to_value(DesignNotesRecord { on: notes.record, entries: notes.entries.len() }).map_err(|e| bad(CMD, e.to_string()))
}
