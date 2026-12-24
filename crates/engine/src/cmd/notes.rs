//! Note commands (#1631): personal notes anchored to points in model space, saved with the
//! design and drawn in the viewport as screen-facing callouts. `note.add` anchors a note,
//! `note.update` edits its text, anchor, hidden or done flag, `note.delete` removes it, and
//! `note.list` reads them back. Everything lives in the document, so notes are saved and
//! undone like any other design change.

use serde_json::{Value, json};

use solidcraft_doc::Note;
use solidcraft_doc::ids::ObjectId;

use super::CommandSpec;
use crate::params::{bad, bool_, req_vec3, str_};
use crate::schema::notes::{
    NoteAddParams, NoteDeleteParams, NoteDeleted, NoteId, NoteItem, NoteListParams, NoteTargetItem, NoteUpdateParams, NotesList, NotesPanelParams,
    NotesPanelResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: TypedContract<NoteAddParams> = TypedContract::new();
const UPDATE: TypedContract<NoteUpdateParams> = TypedContract::new();
const DELETE: TypedContract<NoteDeleteParams> = TypedContract::new();
const LIST: TypedContract<NoteListParams> = TypedContract::new();
const PANEL: TypedContract<NotesPanelParams> = TypedContract::new();

/// Notes a design may hold.
const MAX_NOTES: usize = 1000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("note.add", "Add Note", crate::checked!("note.add", note_add)).begins_edit()
        .at("SOLID", "INSPECT")
        .icon("drawing_note")
        .contract(&ADD)
        .output(output_schema_for::<NoteId>)
        .params("anchor?: [x,y,z] (the point in model space, mm; without it, where the selection points, or the origin, and the note keeps the selected body, face or edge as its target); text: the note (may span lines); hidden?: bool (saved but not drawn); plane?: an annotation plane's id (the note lies on it: listed under it, hidden with it, removed with it); component?: id (default: the plane's, else 0, the root) → note: id"),
    CommandSpec::new("note.update", "Edit Note", crate::checked!("note.update", note_update)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .contract(&UPDATE)
        .output(output_schema_for::<NoteId>)
        .params("note: id; text?: the new text; anchor?: [x,y,z] (move the anchor); hidden?: bool (show or hide); done?: bool (worked off, or open again) → note: id"),
    CommandSpec::new("note.delete", "Delete Note", crate::checked!("note.delete", note_delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<NoteDeleted>)
        .params("note: id → deleted: id"),
    CommandSpec::new("note.list", "List Notes", crate::checked!("note.list", note_list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<NotesList>)
        .noundo()
        .read_only()
        .doc_only()
        .params("→ notes: [{id, anchor: [x,y,z], text, hidden, done, target?: {kind: body|face|edge|vertex, body, index?}, component, plane?}] in creation order"),
    CommandSpec::new("ui.notes", "Toggle Notes", crate::checked!("ui.notes", notes_panel))
        .any_part()
        .icon("text")
        .key("Ctrl+Shift+N")
        .noundo()
        .doc_only()
        .contract(&PANEL)
        .output(output_schema_for::<NotesPanelResult>)
        .params("Show or hide the Notes panel in the app. Headless calls are refused without changing the design"),
];

fn notes_panel(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other("ui.notes shows or hides the Notes panel in the app; no panel exists in a headless session".into()))
}

fn note_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "note.add";
    // Without an anchor the note lands where the selection points, or at the origin (#16015).
    let (anchor, target) = match p.get("anchor") {
        Some(_) => (req_vec3(CMD, p, "anchor")?, None),
        None => (super::selection::anchor_from_selection(s), super::selection::target_from_selection(s)),
    };
    let text = str_(p, "text").ok_or_else(|| bad(CMD, "`text` is required"))?;
    if !Note::text_is_valid(text) {
        return Err(bad(CMD, format!("`text` must not be empty and must be at most {} characters", solidcraft_doc::notes::MAX_NOTE_CHARS)));
    }
    if s.doc.notes.len() >= MAX_NOTES {
        return Err(bad(CMD, "too many notes"));
    }
    let plane = match p.get("plane") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(CMD, "`plane` must be an annotation plane's id"))?),
    };
    let given = match p.get("component") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(CMD, "`component` must be a component id"))?),
    };
    let component = match plane {
        Some(plane) => {
            let on = s.doc.annotations.plane(plane).ok_or_else(|| bad(CMD, format!("no annotation plane {plane}")))?.component;
            if given.is_some_and(|c| c != on) {
                return Err(bad(CMD, format!("annotation plane {plane} is component {on}'s: a note on it is that component's")));
            }
            on
        }
        None => given.unwrap_or(0),
    };
    if component != 0 && !s.doc.components.iter().any(|c| c.id == component) {
        return Err(bad(CMD, format!("no component {component}")));
    }
    let id = s.doc_mut().new_object_id()?;
    let hidden = bool_(p, "hidden").unwrap_or(false);
    s.doc_mut().notes.push(Note { id, anchor, text: text.to_string(), hidden, done: false, target, component, plane });
    Ok(json!({ "note": id }))
}

/// The index of a note by id.
fn note_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let id = p.get("note").and_then(Value::as_u64).map(ObjectId::numbered).ok_or_else(|| bad(cmd, "`note` must be a note id"))?;
    s.doc.notes.iter().position(|n| n.id == id).ok_or_else(|| bad(cmd, format!("no note {id}")))
}

fn note_update(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "note.update";
    let i = note_index(s, p, CMD)?;
    let text = match str_(p, "text") {
        Some(t) if Note::text_is_valid(t) => Some(t.to_string()),
        Some(_) => {
            return Err(bad(CMD, format!("`text` must not be empty and must be at most {} characters", solidcraft_doc::notes::MAX_NOTE_CHARS)));
        }
        None => None,
    };
    let anchor = match p.get("anchor") {
        Some(_) => Some(req_vec3(CMD, p, "anchor")?),
        None => None,
    };
    let hidden = bool_(p, "hidden");
    let done = bool_(p, "done");
    if text.is_none() && anchor.is_none() && hidden.is_none() && done.is_none() {
        return Err(bad(CMD, "give at least one of `text`, `anchor`, `hidden`, `done`"));
    }
    let id = {
        let n = &mut s.doc_mut().notes[i];
        if let Some(t) = text {
            n.text = t;
        }
        if let Some(a) = anchor {
            n.anchor = a;
        }
        if let Some(h) = hidden {
            n.hidden = h;
        }
        if let Some(d) = done {
            n.done = d;
        }
        n.id
    };
    Ok(json!({ "note": id }))
}

fn note_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let i = note_index(s, p, "note.delete")?;
    let n = s.doc_mut().notes.remove(i);
    Ok(json!({ "deleted": n.id }))
}

fn note_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let notes: Vec<NoteItem> = s
        .doc
        .notes
        .iter()
        .map(|n| NoteItem {
            id: n.id,
            anchor: [n.anchor.x, n.anchor.y, n.anchor.z],
            text: n.text.clone(),
            hidden: n.hidden,
            done: n.done,
            target: n.target.as_ref().map(|t| NoteTargetItem { kind: t.kind.clone(), body: t.body.clone(), index: t.index }),
            component: n.component,
            plane: n.plane,
        })
        .collect();
    Ok(json!({ "notes": notes }))
}
