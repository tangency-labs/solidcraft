//! Note commands (#1631): personal notes anchored to points in model space, saved with the
//! design and drawn in the viewport as screen-facing callouts. `note.add` anchors a note,
//! `note.update` edits its text, anchor, color, or its hidden or requirement flag, `note.delete` removes
//! it, and `note.list` reads them back. Everything lives in the document, so notes are saved and
//! undone like any other design change. A note with `requirement` set is an instruction for whoever
//! makes the part (#36559); without it, a note is personal.

use serde_json::{Value, json};

use solidcraft_doc::Note;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::notes::NoteColor;

use super::CommandSpec;
use crate::params::{bad, bool_, req_vec3, str_};
use crate::schema::notes::{NoteAddParams, NoteDeleteParams, NoteDeleted, NoteId, NoteItem, NoteListParams, NoteUpdateParams, NotesList};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ADD: TypedContract<NoteAddParams> = TypedContract::new();
const UPDATE: TypedContract<NoteUpdateParams> = TypedContract::new();
const DELETE: TypedContract<NoteDeleteParams> = TypedContract::new();
const LIST: TypedContract<NoteListParams> = TypedContract::new();

/// Notes a design may hold.
pub(super) const MAX_NOTES: usize = 1000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("note.add", "Add Note", crate::checked!("note.add", note_add)).begins_edit()
        .at("SOLID", "INSPECT")
        .icon("drawing_note")
        .contract(&ADD)
        .output(output_schema_for::<NoteId>)
        .params("anchor?: [x,y,z] (the point in model space, mm; without it, where the selection points, or the origin); text: the note (may span lines); hidden?: bool (saved but not drawn); requirement?: bool (part of the requirements: an instruction for whoever makes the part; default false, a personal note); color?: red, orange, yellow, green, blue or purple (the callout's fill; default: none); plane?: an annotation plane's id (the note lies on it: listed under it, hidden with it, removed with it); component?: id (default: the plane's, else 0, the root) → note: id"),
    CommandSpec::new("note.update", "Edit Note", crate::checked!("note.update", note_update)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .contract(&UPDATE)
        .output(output_schema_for::<NoteId>)
        .params("note: id; text?: the new text; anchor?: [x,y,z] (move the anchor); hidden?: bool (show or hide); requirement?: bool (part of the requirements, or a personal note again); color?: red, orange, yellow, green, blue, purple, or default (no color) → note: id"),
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
        .params("requirement?: bool (true: only the notes that are part of the requirements; false: only the personal ones; default: all) → notes: [{id, anchor: [x,y,z], text, hidden, component, plane?, requirement, color?}] in creation order"),
];

fn note_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "note.add";
    // Without an anchor the note lands where the selection points, or at the origin (#16015).
    let anchor = match p.get("anchor") {
        Some(_) => req_vec3(CMD, p, "anchor")?,
        None => super::selection::anchor_from_selection(s),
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
    let color = color(CMD, p)?.flatten();
    let id = s.doc_mut().new_object_id()?;
    let hidden = bool_(p, "hidden").unwrap_or(false);
    let requirement = bool_(p, "requirement").unwrap_or(false);
    s.doc_mut().notes.push(Note { id, anchor, text: text.to_string(), hidden, component, plane, color, requirement });
    Ok(json!({ "note": id }))
}

/// `color` as given: `Some(None)` for `default`, no colour; None when it is left out.
fn color(cmd: &str, p: &Value) -> Result<Option<Option<NoteColor>>> {
    match p.get("color") {
        None | Some(Value::Null) => Ok(None),
        Some(v) if v.as_str() == Some("default") => Ok(Some(None)),
        Some(v) => match v.as_str().and_then(NoteColor::from_name) {
            Some(color) => Ok(Some(Some(color))),
            None => Err(bad(cmd, format!("`color` must be {} or default", NoteColor::ALL.map(NoteColor::name).join(", ")))),
        },
    }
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
    let requirement = bool_(p, "requirement");
    let color = color(CMD, p)?;
    if text.is_none() && anchor.is_none() && hidden.is_none() && color.is_none() && requirement.is_none() {
        return Err(bad(CMD, "give at least one of `text`, `anchor`, `hidden`, `color`, `requirement`"));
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
        if let Some(r) = requirement {
            n.requirement = r;
        }
        if let Some(c) = color {
            n.color = c;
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

fn note_list(s: &mut Session, p: &Value) -> Result<Value> {
    let requirement = bool_(p, "requirement");
    let notes: Vec<NoteItem> = s
        .doc
        .notes
        .iter()
        .filter(|n| requirement.is_none_or(|r| n.requirement == r))
        .map(|n| NoteItem {
            id: n.id,
            anchor: [n.anchor.x, n.anchor.y, n.anchor.z],
            text: n.text.clone(),
            hidden: n.hidden,
            component: n.component,
            plane: n.plane,
            requirement: n.requirement,
            color: n.color.map(NoteColor::name),
        })
        .collect();
    Ok(json!({ "notes": notes }))
}
