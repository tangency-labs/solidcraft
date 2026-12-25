//! Bend notes (RFC 0025, §4.6): a sheet-metal bend's note shown at the bend in the model. Off until
//! asked for: `sheet.bend_notes.add` adds one per bend of a body as one undo step. A note keeps only
//! where it shows; its text is read from the bend (`bend_note.list`), its angle as the design's
//! notes read theirs (`sheet.bend_notes.angles`), and deleting one removes the placement and
//! nothing else.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::bend_notes::{BendNote, MAX_BEND_NOTES, offset_is_valid};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::model_ref::Status;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::bend_notes::{
    BendNoteAngles, BendNoteAnglesParams, BendNoteDeleteParams, BendNoteDeleted, BendNoteItem, BendNoteListParams, BendNotePlaceParams,
    BendNotePlaced, BendNotesAddParams, BendNotesAdded, BendNotesList,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ADD: TypedContract<BendNotesAddParams> = TypedContract::new();
const ANGLES: TypedContract<BendNoteAnglesParams> = TypedContract::new();
const PLACE: TypedContract<BendNotePlaceParams> = TypedContract::new();
const DELETE: TypedContract<BendNoteDeleteParams> = TypedContract::new();
const LIST: TypedContract<BendNoteListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sheet.bend_notes.add", "Bend Notes", crate::checked!("sheet.bend_notes.add", add))
        .icon("drawing_note")
        .contract(&ADD)
        .output(output_schema_for::<BendNotesAdded>)
        .params("body?: a sheet metal body (default: the last one) → body, notes: [id] (one per bend that has none yet, in the bend table's order; one undo step)"),
    CommandSpec::new("sheet.bend_notes.angles", "Bend Note Angles", crate::checked!("sheet.bend_notes.angles", angles))
        .icon("drawing_note")
        .contract(&ANGLES)
        .output(output_schema_for::<BendNoteAngles>)
        .params(
            "display?: bend|included (how the design's bend notes read their angles, in its flat patterns' DXFs, its drawings and beside its bends: \
             the bend angle, default, or the included angle left between a bend's sides, 180° less it; the bend table gives both, and a flange's \
             `angle` is always the bend angle) → display",
        ),
    CommandSpec::new("bend_note.place", "Move Bend Note", crate::checked!("bend_note.place", place))
        .icon("move")
        .contract(&PLACE)
        .output(output_schema_for::<BendNotePlaced>)
        .params("id: bend note id; at?: [x,y,z] mm, the label's offset from the bend in the design's frame; reset?: bool, back to the default place first → id, at?"),
    CommandSpec::new("bend_note.delete", "Delete Bend Note", crate::checked!("bend_note.delete", delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<BendNoteDeleted>)
        .params("id: bend note id (removes the note's placement; the bend is untouched) → deleted"),
    CommandSpec::new("bend_note.list", "List Bend Notes", crate::checked!("bend_note.list", list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<BendNotesList>)
        .noundo()
        .read_only()
        .params("→ notes: [{id, component, body, face, status: ok|lost|ambiguous|suppressed|failed|unmeasurable, why?, text? (read from the bend now, its radius in the design's length unit), anchor?: [x,y,z], at?, plane?, hidden}]"),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "sheet.bend_notes.add";
    let params: BendNotesAddParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let state = s.model.state();
    let body = match params.body {
        Some(b) => state
            .surface_sheets
            .iter()
            .find(|x| x.body == b)
            .map(|x| x.body.clone())
            .ok_or_else(|| bad(CMD, solidcraft_doc::sheet::not_sheet_metal(&b)))?,
        None => state.surface_sheets.last().map(|x| x.body.clone()).ok_or_else(|| bad(CMD, "the design has no sheet metal body"))?,
    };
    let faces = s.doc.bend_faces(&s.model, &body).map_err(|e| bad(CMD, e.to_string()))?;
    if faces.is_empty() {
        return Err(bad(CMD, format!("`{body}` has no bends")));
    }
    let new: Vec<_> = faces.into_iter().filter(|f| !s.doc.bend_notes.iter().any(|n| n.face == *f)).collect();
    if s.doc.bend_notes.len() + new.len() > MAX_BEND_NOTES {
        return Err(bad(CMD, "too many bend notes"));
    }
    let mut ids = Vec::with_capacity(new.len());
    for face in new {
        let id = s.doc_mut().new_object_id()?;
        s.doc_mut().bend_notes.push(BendNote { id, component: 0, face, plane: None, at: None, hidden: false });
        ids.push(id);
    }
    serde_json::to_value(BendNotesAdded { body, notes: ids }).map_err(|e| bad(CMD, e.to_string()))
}

fn angles(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "sheet.bend_notes.angles";
    let params: BendNoteAnglesParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("`display` {e}")))?;
    // Asking for what it already is changes nothing (no undo step), and no body is built again.
    if let Some(display) = params.display.map(|d| d.0).filter(|d| *d != s.doc.bend_note_angles) {
        s.doc_mut().bend_note_angles = display;
    }
    serde_json::to_value(BendNoteAngles { display: s.doc.bend_note_angles.name().into() }).map_err(|e| bad(CMD, e.to_string()))
}

fn index(s: &Session, id: u64, cmd: &str) -> Result<usize> {
    // A bend note's id arrives as a number, as it is saved (#1017).
    let id = ObjectId::numbered(id);
    s.doc.bend_notes.iter().position(|n| n.id == id).ok_or_else(|| bad(cmd, format!("no bend note {id}")))
}

fn place(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "bend_note.place";
    let params: BendNotePlaceParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let i = index(s, params.id, CMD)?;
    let mut at = if params.reset.unwrap_or(false) { None } else { s.doc.bend_notes[i].at };
    if let Some([x, y, z]) = params.at {
        let v = Vec3::new(x, y, z);
        if !offset_is_valid(v) {
            return Err(bad(CMD, "`at` must be three finite numbers"));
        }
        at = Some(v);
    }
    // Asking for the place it already has changes nothing (no undo step).
    if s.doc.bend_notes[i].at != at {
        s.doc_mut().bend_notes[i].at = at;
    }
    serde_json::to_value(BendNotePlaced { id: s.doc.bend_notes[i].id, at: at.map(|v| [v.x, v.y, v.z]) }).map_err(|e| bad(CMD, e.to_string()))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "bend_note.delete";
    let params: BendNoteDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let i = index(s, params.id, CMD)?;
    let n = s.doc_mut().bend_notes.remove(i);
    serde_json::to_value(BendNoteDeleted { deleted: n.id }).map_err(|e| bad(CMD, e.to_string()))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "bend_note.list";
    let _: BendNoteListParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let notes = s
        .doc
        .bend_notes
        .iter()
        .map(|n| {
            let shown = s.doc.bend_note_shown(&s.model, n);
            let (status, why) = match &shown {
                Ok(_) => ("ok", None),
                Err(Status::Lost(why, _)) => ("lost", Some(why.clone())),
                Err(Status::Ambiguous(_)) => ("ambiguous", None),
                Err(Status::Suppressed) => ("suppressed", None),
                Err(Status::Failed(why)) => ("failed", Some(why.clone())),
                Err(Status::Unmeasurable(why)) => ("unmeasurable", Some(why.clone())),
                Err(Status::Ok | Status::Overridden) => ("ok", None),
            };
            let shown = shown.ok();
            BendNoteItem {
                id: n.id,
                component: n.component,
                body: n.face.body.clone(),
                face: n.face.name.clone(),
                status: status.into(),
                why,
                text: shown.as_ref().map(|b| b.text.clone()),
                anchor: shown.as_ref().map(|b| [b.anchor.x, b.anchor.y, b.anchor.z]),
                at: n.at.map(|v| [v.x, v.y, v.z]),
                plane: n.plane,
                hidden: n.hidden,
            }
        })
        .collect();
    serde_json::to_value(BendNotesList { notes }).map_err(|e| bad(CMD, e.to_string()))
}
