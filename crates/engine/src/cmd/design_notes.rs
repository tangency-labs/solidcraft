//! Design notes (#33142): what each Assistant turn changed, saved with the design while the design
//! records them. `design_notes.record` is the per-design switch (the Assistant panel's Save notes
//! checkbox); the Assistant adds the entries itself at the end of a turn
//! (`solidcraft_doc::design_notes`). The entries hold the person's own requests and go with the
//! file, so `design_notes.list` shows them, `design_notes.update` and `design_notes.delete` change
//! and delete single ones, and `design_notes.clear` deletes them all. `design_notes.add` writes one:
//! by hand, or by the agent during a turn, whose entry then holds it as the reason.

use serde_json::{Value, json};
use solidcraft_doc::design_notes::{DesignNote, MAX_REQUEST_CHARS, MAX_TEXT_CHARS};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::design_notes::{
    DesignNotesAddParams, DesignNotesClearParams, DesignNotesCleared, DesignNotesDeleteParams, DesignNotesDeleted, DesignNotesList,
    DesignNotesListParams, DesignNotesRecord, DesignNotesRecordParams, DesignNotesUpdateParams, DesignNotesWritten,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ADD: TypedContract<DesignNotesAddParams> = TypedContract::new();
const CLEAR: TypedContract<DesignNotesClearParams> = TypedContract::new();
const DELETE: TypedContract<DesignNotesDeleteParams> = TypedContract::new();
const LIST: TypedContract<DesignNotesListParams> = TypedContract::new();
const RECORD: TypedContract<DesignNotesRecordParams> = TypedContract::new();
const UPDATE: TypedContract<DesignNotesUpdateParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("design_notes.add", "Add Design Note", crate::checked!("design_notes.add", add))
        .icon("drawing_note")
        .contract(&ADD)
        .output(output_schema_for::<DesignNotesWritten>)
        .params("text: what was decided and why (at most 4000 characters; may be empty with a request), request?: what was asked (at most 500 characters), features?: [feature ids it is about] → entry. While the Assistant answers a message, the text becomes the reason in that message's own entry; with a request it stays an entry of its own"),
    CommandSpec::new("design_notes.clear", "Delete Saved Notes", crate::checked!("design_notes.clear", clear))
        .icon("delete")
        .contract(&CLEAR)
        .output(output_schema_for::<DesignNotesCleared>)
        .params("no parameters: deletes every entry of the design's notes as one undo step (none when there are none); recording stays on or off as it was → deleted: how many, on. The design's file keeps them until it is saved"),
    CommandSpec::new("design_notes.delete", "Delete Design Note", crate::checked!("design_notes.delete", delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<DesignNotesDeleted>)
        .params("ids: [note ids, from design_notes.list] → deleted, entries: how many are left. One undo step; the design's file keeps them until it is saved"),
    CommandSpec::new("design_notes.list", "List Saved Notes", crate::checked!("design_notes.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<DesignNotesList>)
        .noundo()
        .read_only()
        .doc_only()
        .params("no parameters → on, entries: [{id, at: ms since 1970 UTC, agent, request, text, added, edited, deleted: [feature ids], about: [feature ids it names without changing them], parameters: [{name, from?, from_unit?, to?, to_unit?}]}], oldest first"),
    CommandSpec::new("design_notes.record", "Save Notes", crate::checked!("design_notes.record", record))
        .icon("drawing_note")
        .contract(&RECORD)
        .output(output_schema_for::<DesignNotesRecord>)
        .params("on?: bool (true: each Assistant turn that changes the design adds an entry to the design's notes: the time, the request, the features and parameters it changed; false: stop; neither: reads it) → on, entries: how many the design keeps. Saved with the design; off by default"),
    CommandSpec::new("design_notes.update", "Edit Design Note", crate::checked!("design_notes.update", update))
        .icon("edit")
        .contract(&UPDATE)
        .output(output_schema_for::<DesignNotesWritten>)
        .params("id, text?: what was decided and why (at most 4000 characters; empty takes it out, of a note that still has a request, changes or features), request?: what was asked (at most 500 characters), features?: [feature ids it is about] → entry. What is left out stays; the features and parameters the turn changed always stay"),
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
    let deleted = if s.doc.has_saved_notes() { s.doc_mut().clear_saved_notes() } else { 0 };
    serde_json::to_value(DesignNotesCleared { deleted, on: s.doc.design_notes.record }).map_err(|e| bad(CMD, e.to_string()))
}

/// Write a note, dated now. It names no agent: the Assistant puts its own name on what it wrote
/// when its turn ends.
fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design_notes.add";
    let DesignNotesAddParams { text, request, features } = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if text.trim().is_empty() && request.trim().is_empty() {
        return Err(bad(CMD, "text is empty"));
    }
    whole(CMD, "text", &text, MAX_TEXT_CHARS)?;
    whole(CMD, "request", &request, MAX_REQUEST_CHARS)?;
    let about = linked(CMD, s, features, &[])?;
    let at = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let id = s.doc_mut().design_notes.push(DesignNote { at, text, request, about, ..DesignNote::default() });
    written(CMD, s, id)
}

/// Change a note's reason, request or the features it is about. Without a change, no undo step.
fn update(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design_notes.update";
    let DesignNotesUpdateParams { id, text, request, features } = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let Some(was) = s.doc.design_notes.entries.iter().find(|e| e.id == id).cloned() else {
        return Err(bad(CMD, format!("there is no note {id}")));
    };
    whole(CMD, "text", text.as_deref().unwrap_or_default(), MAX_TEXT_CHARS)?;
    whole(CMD, "request", request.as_deref().unwrap_or_default(), MAX_REQUEST_CHARS)?;
    // What the turn changed is listed as such already.
    let about = features.map(|f| linked(CMD, s, f.into_iter().filter(|id| !was.changed(*id)).collect(), &was.about)).transpose()?;
    let mut notes = s.doc.design_notes.clone();
    notes.amend(id, |note| {
        note.text = text.unwrap_or_else(|| std::mem::take(&mut note.text));
        note.request = request.unwrap_or_else(|| std::mem::take(&mut note.request));
        note.about = about.unwrap_or_else(|| std::mem::take(&mut note.about));
    });
    if notes != s.doc.design_notes {
        if notes.entries.iter().any(|e| e.id == id && says_nothing(e)) {
            return Err(bad(CMD, "text is empty, and the note has nothing else: delete it with design_notes.delete"));
        }
        s.doc_mut().design_notes = notes;
    }
    written(CMD, s, id)
}

/// Delete single notes; all of them must be there.
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design_notes.delete";
    let DesignNotesDeleteParams { ids } = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let ids: std::collections::HashSet<u64> = ids.into_iter().collect();
    if ids.is_empty() {
        return Err(bad(CMD, "ids names no note"));
    }
    if let Some(id) = ids.iter().filter(|id| !s.doc.design_notes.entries.iter().any(|e| e.id == **id)).min() {
        return Err(bad(CMD, format!("there is no note {id}")));
    }
    let deleted = s.doc_mut().design_notes.delete(&ids);
    serde_json::to_value(DesignNotesDeleted { deleted, entries: s.doc.design_notes.entries.len() }).map_err(|e| bad(CMD, e.to_string()))
}

/// Whether a note has nothing to read: no text, no request, no change and no feature it is about.
fn says_nothing(note: &DesignNote) -> bool {
    note.text.is_empty() && note.request.is_empty() && note.about.is_empty() && !note.has_changes()
}

/// Put the design back to `doc` as a cancelled sketch or mode does, with the notes as they are now:
/// a note is about the design's history, not part of what is cancelled (#33142). The step that
/// Undo of the cancel goes back to holds the same notes.
pub(super) fn restore_design(s: &mut Session, doc: std::sync::Arc<solidcraft_doc::Document>) {
    let left = std::mem::replace(&mut s.doc, doc);
    if left.design_notes != s.doc.design_notes {
        s.doc_mut().design_notes = left.design_notes.clone();
    }
    // Nor do a newer version's notes, kept unread, come back once they were taken out.
    let unread = |doc: &solidcraft_doc::Document| doc.has_saved_notes_beside(&doc.design_notes.entries);
    if unread(&s.doc) && !unread(&left) {
        s.doc_mut().leave_out_saved_notes(&left.design_notes.entries);
    }
}

/// Refuse a text or request (`what`) longer than a note keeps: it is never cut without a word. (The
/// message a turn answers is not given by anyone here: the turn's entry shortens it.)
fn whole(cmd: &str, what: &str, given: &str, most: usize) -> Result<()> {
    let length = given.trim().chars().count();
    if length > most {
        return Err(bad(cmd, format!("{what} has {length} characters and a note holds at most {most}: shorten it, or write it as several notes")));
    }
    Ok(())
}

/// The features a note is about, each once: ones the design has, or ones the note named already
/// (`had`), which may have been deleted since.
fn linked(cmd: &str, s: &Session, features: Vec<u64>, had: &[u64]) -> Result<Vec<u64>> {
    let mut about = Vec::new();
    for id in features {
        if !had.contains(&id) && s.doc.feature(id).is_none() {
            return Err(bad(cmd, format!("there is no feature {id}")));
        }
        if !about.contains(&id) {
            about.push(id);
        }
    }
    Ok(about)
}

/// The note `id` as it is now.
fn written(cmd: &str, s: &Session, id: u64) -> Result<Value> {
    let Some(entry) = s.doc.design_notes.entries.iter().find(|e| e.id == id) else {
        return Err(bad(cmd, format!("there is no note {id}")));
    };
    serde_json::to_value(DesignNotesWritten { entry: entry.into() }).map_err(|e| bad(cmd, e.to_string()))
}

/// The parameters of a command that takes none: an empty object, or nothing at all.
fn none<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value) -> Result<T> {
    let p = if p.is_null() { json!({}) } else { p.clone() };
    serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))
}
