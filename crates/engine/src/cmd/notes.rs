//! Note commands (#1631): personal notes anchored to points in model space, saved with the
//! design and drawn in the viewport as screen-facing callouts. `note.add` anchors a note,
//! `note.update` edits its text, anchor, color, link, or its hidden or requirement flag, `note.delete`
//! removes it, and `note.list` reads them back. Everything lives in the document, so notes are saved and
//! undone like any other design change. A linked note follows a face, an edge, a corner, a body, a
//! construction plane or a feature (#34414). A note with `requirement` set is an instruction for
//! whoever makes the part (#36559); without it, a note is personal.

use serde_json::{Value, json};

use cad_values::Vec3;
use solidcraft_doc::Note;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::notes::{LinkPlace, LinkState, NoteColor, NoteLink};

use super::CommandSpec;
use crate::params::{bad, bool_, req_vec3, str_};
use crate::schema::notes::{
    NoteAddParams, NoteDeleteParams, NoteDeleted, NoteId, NoteItem, NoteLinkItem, NoteLinkParam, NoteListParams, NoteUpdateParams, NotesList,
};
use crate::schema::types::Point3;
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
        .params("anchor?: [x,y,z] (the point in model space, mm; without it, where the selection points, or the origin); text: the note (may span lines); hidden?: bool (saved but not drawn); requirement?: bool (part of the requirements: an instruction for whoever makes the part; default false, a personal note); color?: red, orange, yellow, green, blue or purple (the callout's fill; default: none); plane?: an annotation plane's id (the note lies on it: listed under it, hidden with it, removed with it); component?: id (default: the plane's, else 0, the root); link?: true (follow the corner, edge or face the anchor lies on; a point on none of them stays a point; on a face, the note is at the face's point nearest its place on the body, so a face that moves away along itself has it on its rim) | {body: name, path?, offset?} | {feature: id, path?, offset?} (follow it; offset: [x,y,z] in its own frame, in place of anchor; a body's turns and shifts with its Moves); default: a point in space → note: id"),
    CommandSpec::new("note.update", "Edit Note", crate::checked!("note.update", note_update)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .contract(&UPDATE)
        .output(output_schema_for::<NoteId>)
        .params("note: id; text?: the new text; anchor?: [x,y,z] (move the anchor; a linked note stays linked); link?: true | false | {body: name, path?, offset?} | {feature: id, path?, offset?} (what it follows, as note.add takes it; true links it where it is, false lets its link go); hidden?: bool (show or hide); requirement?: bool (part of the requirements, or a personal note again); color?: red, orange, yellow, green, blue, purple, or default (no color) → note: id"),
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
        .params("requirement?: bool (true: only the notes that are part of the requirements; false: only the personal ones; default: all) → notes: [{id, anchor: [x,y,z] (where a linked note is now), text, hidden, component, plane?, requirement, color?, link?: {kind: face|edge|corner|body|plane|feature, body?, name?, feature?, path?, status: ok|ambiguous|lost, why?}}] in creation order"),
];

/// The `link` parameter of `cmd`, when it is given.
fn link_param(cmd: &str, p: &Value) -> Result<Option<NoteLinkParam>> {
    match p.get("link") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|_| bad(cmd, "`link` must be true, false, {body: name, path?, offset?} or {feature: id, path?, offset?}")),
    }
}

/// Where a note is, and what it is linked to, for the link asked for. `given`: the anchor the
/// command gave; `at`: where the note is without one.
fn linked(s: &Session, cmd: &str, link: &NoteLinkParam, given: Option<Vec3>, at: Vec3) -> Result<(Vec3, Option<NoteLink>)> {
    let anchor = given.unwrap_or(at);
    let place = |offset: &Option<Point3>| match offset {
        None => Ok(LinkPlace::At(anchor)),
        Some(_) if given.is_some() => Err(bad(cmd, "give `anchor` or the link's `offset`, not both")),
        Some(Point3(offset)) => Ok(LinkPlace::Offset(*offset)),
    };
    let refused = |e: solidcraft_doc::DocError| bad(cmd, e.to_string());
    let link = match link {
        NoteLinkParam::What(false) => None,
        NoteLinkParam::What(true) => s.doc.note_link_at(&s.model, anchor),
        NoteLinkParam::Body(b) => Some(s.doc.note_link_to_body(&s.model, &b.body, &b.path, place(&b.offset)?).map_err(refused)?),
        NoteLinkParam::Feature(f) => Some(s.doc.note_link_to_feature(&s.model, f.feature, &f.path, place(&f.offset)?).map_err(refused)?),
    };
    found_at(s, cmd, anchor, link)
}

/// `link` with the note where it finds it: a link just made that isn't found is refused.
fn found_at(s: &Session, cmd: &str, anchor: Vec3, link: Option<NoteLink>) -> Result<(Vec3, Option<NoteLink>)> {
    let note = Note {
        id: ObjectId::numbered(0),
        anchor,
        text: String::new(),
        hidden: false,
        component: 0,
        plane: None,
        requirement: false,
        color: None,
        link,
    };
    let place = s.doc.note_place(&s.model, &note);
    match place.state {
        LinkState::Lost(why) => Err(bad(cmd, format!("the note can't be linked: {why}"))),
        LinkState::Ok | LinkState::Split(_) => Ok((place.anchor, note.link)),
    }
}

/// A linked note's link once its anchor is moved to `at`: the same body or feature, or whatever
/// corner, edge or face is there.
fn moved(s: &Session, cmd: &str, note: &Note, link: &NoteLink, at: Vec3) -> Result<(Vec3, Option<NoteLink>)> {
    let refuse = |why: &str| bad(cmd, format!("{why}: give `link: false` to let its link go"));
    let refused = |e: solidcraft_doc::DocError| refuse(&e.to_string());
    let link = match link {
        // By its own body, never another that took its name.
        NoteLink::Body { body, .. } => {
            if let LinkState::Lost(why) = s.doc.note_place(&s.model, note).state {
                return Err(refuse(&why));
            }
            let path = s.doc.note_path(&s.model, link);
            Some(s.doc.note_link_to_body(&s.model, body, &path, LinkPlace::At(at)).map_err(refused)?)
        }
        NoteLink::Plane { feature, path, .. } | NoteLink::Feature { feature, path, .. } => {
            Some(s.doc.note_link_to_feature(&s.model, *feature, path, LinkPlace::At(at)).map_err(refused)?)
        }
        NoteLink::Face { .. } | NoteLink::Edge { .. } | NoteLink::Corner { .. } => s.doc.note_link_at(&s.model, at),
    };
    found_at(s, cmd, at, link)
}

/// Save where each linked note is now, so that one whose link is lost later stays at its last good
/// place. True when a note had moved.
pub(crate) fn keep_places(s: &mut Session) -> bool {
    if s.model.is_stale() || s.doc.notes.iter().all(|n| n.link.is_none()) {
        return false;
    }
    let places = s.doc.moved_notes(&s.model);
    if places.is_empty() {
        return false;
    }
    let notes = &mut s.doc_mut().notes;
    for place in places {
        if let Some(note) = notes.get_mut(place.index) {
            place.keep(note);
        }
    }
    true
}

/// The start of a note's text, to name it by.
pub(super) fn note_name(note: &Note) -> String {
    let text: String = note.text.lines().next().unwrap_or_default().chars().take(40).collect();
    format!("the note \"{text}\"")
}

/// Put the links of the notes from place `from` on, which were brought in from another design or part, where the notes
/// are on the bodies evaluated now. A link that is not found is let go, its note a point in space: returns those notes,
/// by name.
pub(super) fn settle_links(s: &mut Session, from: usize) -> Vec<String> {
    let mut let_go = Vec::new();
    let mut settled = Vec::new();
    for (i, note) in s.doc.notes.iter().enumerate().skip(from) {
        if note.link.is_none() {
            continue;
        }
        let link = s.doc.note_link_at_anchor(&s.model, note);
        if link.is_none() {
            let_go.push(note_name(note));
        }
        settled.push((i, link));
    }
    if !settled.is_empty() {
        let notes = &mut s.doc_mut().notes;
        for (i, link) in settled {
            if let Some(note) = notes.get_mut(i) {
                note.link = link;
            }
        }
    }
    let_go
}

fn note_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "note.add";
    // Without an anchor the note lands where the selection points, or at the origin (#16015).
    let given = match p.get("anchor") {
        Some(_) => Some(req_vec3(CMD, p, "anchor")?),
        None => None,
    };
    let at = given.unwrap_or_else(|| super::selection::anchor_from_selection(s));
    let (anchor, link) = match link_param(CMD, p)? {
        Some(link) => linked(s, CMD, &link, given, at)?,
        None => (at, None),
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
    s.doc_mut().notes.push(Note { id, anchor, text: text.to_string(), hidden, component, plane, color, requirement, link });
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
    let link = link_param(CMD, p)?;
    if text.is_none() && anchor.is_none() && hidden.is_none() && color.is_none() && link.is_none() && requirement.is_none() {
        return Err(bad(CMD, "give at least one of `text`, `anchor`, `link`, `hidden`, `color`, `requirement`"));
    }
    let placed = match (link, anchor, s.doc.notes.get(i)) {
        (Some(link), given, Some(note)) => {
            let at = s.doc.note_place(&s.model, note).anchor;
            Some(linked(s, CMD, &link, given, at)?)
        }
        (None, Some(at), Some(note @ Note { link: Some(link), .. })) => Some(moved(s, CMD, note, link, at)?),
        (None, Some(at), _) => Some((at, None)),
        _ => None,
    };
    let id = {
        let n = &mut s.doc_mut().notes[i];
        if let Some(t) = text {
            n.text = t;
        }
        if let Some((at, link)) = placed {
            (n.anchor, n.link) = (at, link);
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
        .zip(s.doc.note_places(&s.model))
        .filter(|(n, _)| requirement.is_none_or(|r| n.requirement == r))
        .map(|(n, place)| NoteItem {
            id: n.id,
            anchor: [place.anchor.x, place.anchor.y, place.anchor.z],
            text: n.text.clone(),
            hidden: n.hidden,
            component: n.component,
            plane: n.plane,
            requirement: n.requirement,
            color: n.color.map(NoteColor::name),
            link: n.link.as_ref().map(|link| {
                let (status, why) = match place.state {
                    LinkState::Ok => ("ok", None),
                    LinkState::Split(why) => ("ambiguous", Some(why)),
                    LinkState::Lost(why) => ("lost", Some(why)),
                };
                NoteLinkItem {
                    kind: link.kind().into(),
                    body: link.body().map(str::to_owned),
                    name: link.name(),
                    feature: link.feature(),
                    path: link.path().to_vec(),
                    status: status.into(),
                    why,
                }
            }),
        })
        .collect();
    Ok(json!({ "notes": notes }))
}
