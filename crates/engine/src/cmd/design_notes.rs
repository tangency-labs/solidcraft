//! Design notes (#33142): what each Assistant turn changed, saved with the design while the design
//! records them. `design_notes.record` is the per-design switch (the Assistant panel's Save notes
//! checkbox); the Assistant adds the entries itself at the end of a turn
//! (`solidcraft_doc::design_notes`). The entries hold the person's own requests and go with the
//! file, so `design_notes.list` shows them and `design_notes.clear` deletes them all.

use serde_json::{Value, json};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::design_notes::{
    DesignNotesClearParams, DesignNotesCleared, DesignNotesList, DesignNotesListParams, DesignNotesRecord, DesignNotesRecordParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CLEAR: TypedContract<DesignNotesClearParams> = TypedContract::new();
const LIST: TypedContract<DesignNotesListParams> = TypedContract::new();
const RECORD: TypedContract<DesignNotesRecordParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("design_notes.clear", "Delete Saved Notes", crate::checked!("design_notes.clear", clear))
        .icon("delete")
        .contract(&CLEAR)
        .output(output_schema_for::<DesignNotesCleared>)
        .params("no parameters: deletes every entry of the design's notes as one undo step (none when there are none); recording stays on or off as it was → deleted: how many, on. The design's file keeps them until it is saved"),
    CommandSpec::new("design_notes.list", "List Saved Notes", crate::checked!("design_notes.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<DesignNotesList>)
        .noundo()
        .read_only()
        .doc_only()
        .params("no parameters → on, entries: [{id, at: ms since 1970 UTC, agent, request, text, added, edited, deleted: [feature ids], parameters: [{name, from?, from_unit?, to?, to_unit?}]}], oldest first"),
    CommandSpec::new("design_notes.record", "Save Notes", crate::checked!("design_notes.record", record))
        .icon("drawing_note")
        .contract(&RECORD)
        .output(output_schema_for::<DesignNotesRecord>)
        .params("on?: bool (true: each Assistant turn that changes the design adds an entry to the design's notes: the time, the request, the features and parameters it changed; false: stop; neither: reads it) → on, entries: how many the design keeps. Saved with the design; off by default"),
];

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

/// Every entry the design keeps, oldest first.
fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design_notes.list";
    let DesignNotesListParams {} = none(CMD, p)?;
    let notes = &s.doc.design_notes;
    serde_json::to_value(DesignNotesList { on: notes.record, entries: notes.entries.iter().map(Into::into).collect() })
        .map_err(|e| bad(CMD, e.to_string()))
}

/// Delete every entry the design keeps. With none there is nothing to change (no undo step).
fn clear(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design_notes.clear";
    let DesignNotesClearParams {} = none(CMD, p)?;
    let deleted = if s.doc.design_notes.entries.is_empty() { 0 } else { s.doc_mut().design_notes.clear() };
    serde_json::to_value(DesignNotesCleared { deleted, on: s.doc.design_notes.record }).map_err(|e| bad(CMD, e.to_string()))
}

/// The parameters of a command that takes none: an empty object, or nothing at all.
fn none<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value) -> Result<T> {
    let p = if p.is_null() { json!({}) } else { p.clone() };
    serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))
}
