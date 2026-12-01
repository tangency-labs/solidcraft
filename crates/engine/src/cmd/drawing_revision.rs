//! A drawing's revision rows (#3874, W31): add, edit and delete them, each one undo step of the
//! drawing (none when nothing changes); `drawing.inspect` lists them. One revision record covers the whole drawing
//! ([`solidcraft_geom::revision`]): a new row gets the next revision, after the highest the record
//! has given, and people type the rest. The newest row is the drawing's revision, hidden or not.
//!
//! `drawing.revise` (#3874 R1) issues a revision: it appends a copy of a row to the issued history
//! with the design's version when there is one. The copy keeps what the row read, whatever becomes
//! of the row. It never fills in a date, a checker or an approval.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::ids;
use solidcraft_geom::revision::{Cloud, CloudOn, DEFAULT_CLOUD_ARC_MM, Field, ModelVersion, RevisionRecord, RevisionRow, Tag, TagText};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_revision::{
    CloudAddParams, CloudDeleteParams, CloudEditParams, CloudResult, ReviseParams, RevisionAddParams, RevisionDeleteParams, RevisionEditParams,
    RevisionsResult, RowResult, RowSet, TagAddParams, TagDeleteParams, TagEditParams, TagResult, VersionResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.revision.add";
const ADD_CONTRACT: TypedContract<RevisionAddParams> = TypedContract::new();
const EDIT: &str = "drawing.revision.edit";
const EDIT_CONTRACT: TypedContract<RevisionEditParams> = TypedContract::new();
const DELETE: &str = "drawing.revision.delete";
const DELETE_CONTRACT: TypedContract<RevisionDeleteParams> = TypedContract::new();
const TAG_ADD: &str = "drawing.revision.tag.add";
const TAG_ADD_CONTRACT: TypedContract<TagAddParams> = TypedContract::new();
const TAG_EDIT: &str = "drawing.revision.tag.edit";
const TAG_EDIT_CONTRACT: TypedContract<TagEditParams> = TypedContract::new();
const TAG_DELETE: &str = "drawing.revision.tag.delete";
const TAG_DELETE_CONTRACT: TypedContract<TagDeleteParams> = TypedContract::new();
const CLOUD_ADD: &str = "drawing.revision.cloud.add";
const CLOUD_ADD_CONTRACT: TypedContract<CloudAddParams> = TypedContract::new();
const CLOUD_EDIT: &str = "drawing.revision.cloud.edit";
const CLOUD_EDIT_CONTRACT: TypedContract<CloudEditParams> = TypedContract::new();
const CLOUD_DELETE: &str = "drawing.revision.cloud.delete";
const CLOUD_DELETE_CONTRACT: TypedContract<CloudDeleteParams> = TypedContract::new();
const REVISE: &str = "drawing.revise";
const REVISE_CONTRACT: TypedContract<ReviseParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Revision", crate::checked!("drawing.revision.add", add))
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("set?: {revision?, description?, designer?, checker?, date?, hidden?}: the new row's texts (the revision, when not given, the next one: after the highest the drawing has given) → {row: its id, rows, next}. One undo step."),
    CommandSpec::new(TAG_ADD, "Add Revision Tag", crate::checked!("drawing.revision.tag.add", tag_add)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&TAG_ADD_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("row: a row's id; sheet: id or name; at: [x, y] on paper; size_mm?: its side, 1 to 50 (default 8.3, for a 2.5 mm revision); text?: shown in place of the row's revision → {tag, rows, next, tags: [{tag, row, sheet, at, size_mm, shows, lost}]}. Drawn on the sheet as a triangle round what it shows, its place the centroid."),
    CommandSpec::new(TAG_EDIT, "Edit Revision Tag", crate::checked!("drawing.revision.tag.edit", tag_edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&TAG_EDIT_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("tag: a tag's id; set: {sheet?, at?, size_mm?, text?: text, or null to show the row's revision again} → as tag.add. One undo step, none when nothing changes."),
    CommandSpec::new(TAG_DELETE, "Delete Revision Tag", crate::checked!("drawing.revision.tag.delete", tag_delete))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&TAG_DELETE_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("tag: a tag's id → as tag.add. A row's delete leaves its tags, showing the revision they had; a sheet's delete takes the tags on it."),
    CommandSpec::new(CLOUD_ADD, "Add Revision Cloud", crate::checked!("drawing.revision.cloud.add", cloud_add)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&CLOUD_ADD_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("row: a row's id; sheet: id or name, or view: a view's id (one of the two); points: [[x, y], ...]: the outline's corners, 3 to 200, in paper millimetres from the sheet's lower-left corner, or from the view's centre for a cloud that moves with its view; arc_mm?: each arc's chord, about, 1 to 50 (default 10) → {cloud, rows, next, clouds: [{cloud, row, sheet?, view?, points, arc_mm, shows, lost}]}. A closed outline of arcs bulging outward. One undo step."),
    CommandSpec::new(CLOUD_EDIT, "Edit Revision Cloud", crate::checked!("drawing.revision.cloud.edit", cloud_edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&CLOUD_EDIT_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("cloud: a cloud's id; set: {points?, arc_mm?} → as cloud.add. What it is on stays: a cloud on another sheet or view is a new one. One undo step, none when nothing changes."),
    CommandSpec::new(CLOUD_DELETE, "Delete Revision Cloud", crate::checked!("drawing.revision.cloud.delete", cloud_delete))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&CLOUD_DELETE_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("cloud: a cloud's id → as cloud.add. A row's delete leaves its clouds, showing the revision they had; a sheet's or a view's delete takes the clouds on it."),
    CommandSpec::new(REVISE, "Issue Revision", crate::checked!("drawing.revise", revise))
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&REVISE_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("row?: a row's id, issued as it reads; set?: without `row`, the texts of a new revision to add and issue (as drawing.revision.add takes them) → {row, rows, next, issued: the issued history, the oldest first, version?: {path, change}, what it was issued against}. One undo step. A row is issued once; its copy keeps what it read when the row is edited, hidden or deleted. Nothing is filled in for you: no date, checker or approval."),
    CommandSpec::new(EDIT, "Edit Revision", crate::checked!("drawing.revision.edit", edit))
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("row: a row's id; set: {revision?, description?, designer?, checker?, date?: each as typed (a revision is one line); hidden?: left out of the revision table} → {row, rows, next, changed: [fields], warnings?: a change to an issued row, whose copy keeps what it read}. One undo step, none when nothing changes."),
    CommandSpec::new(DELETE, "Delete Revision", crate::checked!("drawing.revision.delete", delete))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<RevisionsResult>)
        .params("row: a row's id → {row, rows, next, tags_lost?, clouds_lost?: the revision tags and clouds bound to it, which keep the revision they showed}. Its revision is not given out again. One undo step."),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RevisionAddParams = crate::schema::read(ADD, p)?;
    let id = s.drawing(ADD)?.clone().allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    s.edit_drawing(ADD, |d| {
        let record = Arc::make_mut(&mut d.revisions);
        record.add(None, id).map_err(|e| bad(ADD, e.to_string()))?;
        apply(record, id, &request.set, ADD)
    })?;
    answer(s, ADD, RevisionsResult { row: Some(ids::encode(id)), ..Default::default() })
}

fn revise(s: &mut Session, p: &Value) -> Result<Value> {
    let version = s.design_version();
    revise_against(s, p, version)
}

/// `drawing.revise`, issuing against `version`.
fn revise_against(s: &mut Session, p: &Value, version: Option<ModelVersion>) -> Result<Value> {
    let request: ReviseParams = crate::schema::read(REVISE, p)?;
    if request.row.is_some() && request.set.is_some() {
        return Err(bad(REVISE, "a row is issued as it reads: `set` is for a new revision, with no `row`"));
    }
    let new = match request.row {
        Some(_) => None,
        None => Some(s.drawing(REVISE)?.clone().allocate_id(&mut s.ids).map_err(|e| bad(REVISE, e.to_string()))?),
    };
    let reported = version.as_ref().map(|v| VersionResult { path: v.path.clone(), change: v.change.clone() });
    let id = s.edit_drawing(REVISE, |d| {
        let record = Arc::make_mut(&mut d.revisions);
        let id = match (request.row, new) {
            (Some(row), _) => row.0,
            (None, Some(id)) => {
                record.add(None, id).map_err(|e| bad(REVISE, e.to_string()))?;
                apply(record, id, &request.set.unwrap_or_default(), REVISE)?;
                id
            }
            (None, None) => return Err(bad(REVISE, "no row to issue")),
        };
        record.issue(id, version).map_err(|e| bad(REVISE, e.to_string()))?;
        Ok(id)
    })?;
    answer(s, REVISE, RevisionsResult { row: Some(ids::encode(id)), version: reported, ..Default::default() })
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RevisionEditParams = crate::schema::read(EDIT, p)?;
    let id = request.row.0;
    let before = row(s.drawing(EDIT)?.revisions.as_ref(), id, EDIT)?.clone();
    s.edit_drawing(EDIT, |d| apply(Arc::make_mut(&mut d.revisions), id, &request.set, EDIT))?;
    let record = s.drawing(EDIT)?.revisions.clone();
    let after = row(&record, id, EDIT)?;
    let mut warnings = Vec::new();
    if *after != before && record.is_issued(id) {
        warnings.push("its issued copy keeps what it read".to_string());
    }
    let mut changed: Vec<String> =
        Field::ALL.into_iter().filter(|f| before.field(f.key()) != after.field(f.key())).map(|f| f.key().to_string()).collect();
    if before.hidden != after.hidden {
        changed.push("hidden".into());
    }
    answer(s, EDIT, RevisionsResult { row: Some(ids::encode(id)), changed, warnings, ..Default::default() })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RevisionDeleteParams = crate::schema::read(DELETE, p)?;
    let id = request.row.0;
    let lost = s.edit_drawing(DELETE, |d| Arc::make_mut(&mut d.revisions).delete(id).map_err(|e| bad(DELETE, e.to_string())))?;
    let encoded = |list: Vec<u64>| list.into_iter().map(ids::encode).collect();
    answer(
        s,
        DELETE,
        RevisionsResult { row: Some(ids::encode(id)), tags_lost: encoded(lost.tags), clouds_lost: encoded(lost.clouds), ..Default::default() },
    )
}

fn tag_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: TagAddParams = crate::schema::read(TAG_ADD, p)?;
    let id = s.drawing(TAG_ADD)?.clone().allocate_id(&mut s.ids).map_err(|e| bad(TAG_ADD, e.to_string()))?;
    s.edit_drawing(TAG_ADD, |d| {
        let sheet = crate::drawing_scene::sheet_id(d, &request.sheet, TAG_ADD)?;
        let record = Arc::make_mut(&mut d.revisions);
        record.add_tag(request.row.0, id, sheet, request.at).map_err(|e| bad(TAG_ADD, e.to_string()))?;
        record
            .edit_tag(id, |tag| {
                tag.size_mm = request.size_mm.unwrap_or(tag.size_mm);
                tag.text = request.text;
            })
            .map_err(|e| bad(TAG_ADD, e.to_string()))
    })?;
    answer(s, TAG_ADD, RevisionsResult { tag: Some(ids::encode(id)), ..Default::default() })
}

fn tag_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: TagEditParams = crate::schema::read(TAG_EDIT, p)?;
    let id = request.tag.0;
    s.edit_drawing(TAG_EDIT, |d| {
        let set = request.set;
        let sheet = set.sheet.as_deref().map(|named| crate::drawing_scene::sheet_id(d, named, TAG_EDIT)).transpose()?;
        let change = |tag: &mut Tag| {
            tag.sheet = sheet.unwrap_or(tag.sheet);
            tag.at = set.at.unwrap_or(tag.at);
            tag.size_mm = set.size_mm.unwrap_or(tag.size_mm);
            if let Some(text) = set.text {
                tag.text = text;
            }
        };
        Arc::make_mut(&mut d.revisions).edit_tag(id, change).map_err(|e| bad(TAG_EDIT, e.to_string()))
    })?;
    answer(s, TAG_EDIT, RevisionsResult { tag: Some(ids::encode(id)), ..Default::default() })
}

fn tag_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: TagDeleteParams = crate::schema::read(TAG_DELETE, p)?;
    let id = request.tag.0;
    s.edit_drawing(TAG_DELETE, |d| Arc::make_mut(&mut d.revisions).delete_tag(id).map_err(|e| bad(TAG_DELETE, e.to_string())))?;
    answer(s, TAG_DELETE, RevisionsResult { tag: Some(ids::encode(id)), ..Default::default() })
}

fn cloud_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CloudAddParams = crate::schema::read(CLOUD_ADD, p)?;
    let id = s.drawing(CLOUD_ADD)?.clone().allocate_id(&mut s.ids).map_err(|e| bad(CLOUD_ADD, e.to_string()))?;
    s.edit_drawing(CLOUD_ADD, |d| {
        let on = match (&request.sheet, request.view) {
            (Some(named), None) => CloudOn::Sheet(crate::drawing_scene::sheet_id(d, named, CLOUD_ADD)?),
            (None, Some(view)) => CloudOn::View(view.0),
            _ => return Err(bad(CLOUD_ADD, "a cloud is on a sheet or in a view: give one of `sheet` and `view`")),
        };
        let arc_mm = request.arc_mm.unwrap_or(DEFAULT_CLOUD_ARC_MM);
        // The record knows a view only by its id: the drawing's rules check that it is one of its views.
        Arc::make_mut(&mut d.revisions).add_cloud(request.row.0, id, on, request.points, arc_mm).map_err(|e| bad(CLOUD_ADD, e.to_string()))
    })?;
    answer(s, CLOUD_ADD, RevisionsResult { cloud: Some(ids::encode(id)), ..Default::default() })
}

fn cloud_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CloudEditParams = crate::schema::read(CLOUD_EDIT, p)?;
    let id = request.cloud.0;
    let set = request.set;
    let change = |cloud: &mut Cloud| {
        if let Some(points) = set.points {
            cloud.points = points;
        }
        cloud.arc_mm = set.arc_mm.unwrap_or(cloud.arc_mm);
    };
    s.edit_drawing(CLOUD_EDIT, |d| Arc::make_mut(&mut d.revisions).edit_cloud(id, change).map_err(|e| bad(CLOUD_EDIT, e.to_string())))?;
    answer(s, CLOUD_EDIT, RevisionsResult { cloud: Some(ids::encode(id)), ..Default::default() })
}

fn cloud_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CloudDeleteParams = crate::schema::read(CLOUD_DELETE, p)?;
    let id = request.cloud.0;
    s.edit_drawing(CLOUD_DELETE, |d| Arc::make_mut(&mut d.revisions).delete_cloud(id).map_err(|e| bad(CLOUD_DELETE, e.to_string())))?;
    answer(s, CLOUD_DELETE, RevisionsResult { cloud: Some(ids::encode(id)), ..Default::default() })
}

/// Every cloud of `record`: what the revision commands and `drawing.inspect` list.
pub(super) fn clouds(record: &RevisionRecord) -> Vec<CloudResult> {
    let cloud = |c: &Cloud| {
        let shows = match record.cloud_text(c) {
            TagText::Revision(text) | TagText::Override(text) | TagText::Lost(text) => text,
        };
        let (sheet, view) = match c.on {
            CloudOn::Sheet(id) => (Some(ids::encode(id)), None),
            CloudOn::View(id) => (None, Some(ids::encode(id))),
        };
        CloudResult {
            cloud: ids::encode(c.id),
            row: ids::encode(c.row),
            sheet,
            view,
            points: c.points.clone(),
            arc_mm: c.arc_mm,
            shows,
            lost: c.lost.is_some(),
        }
    };
    record.clouds().iter().map(cloud).collect()
}

/// Every tag of `record`: what the revision commands and `drawing.inspect` list.
pub(super) fn tags(record: &RevisionRecord) -> Vec<TagResult> {
    let tag = |t: &Tag| {
        let shows = crate::drawing_revision_paper::shows(record, t);
        TagResult {
            tag: ids::encode(t.id),
            row: ids::encode(t.row),
            sheet: ids::encode(t.sheet),
            at: t.at,
            size_mm: t.size_mm,
            shows,
            lost: t.lost.is_some(),
        }
    };
    record.tags().iter().map(tag).collect()
}

/// Sets what `set` gives on row `id`.
fn apply(record: &mut RevisionRecord, id: u64, set: &RowSet, cmd: &str) -> Result<()> {
    let texts = [
        (Field::Revision, &set.revision),
        (Field::Description, &set.description),
        (Field::Designer, &set.designer),
        (Field::Checker, &set.checker),
        (Field::Date, &set.date),
    ];
    for (field, text) in texts {
        let Some(text) = text else { continue };
        record.set(id, field, text).map_err(|e| bad(cmd, e.to_string()))?;
    }
    if let Some(hidden) = set.hidden {
        record.hide(id, hidden).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(())
}

fn row<'a>(record: &'a RevisionRecord, id: u64, cmd: &str) -> Result<&'a RevisionRow> {
    record.rows().iter().find(|r| r.id == id).ok_or_else(|| bad(cmd, format!("no revision row {}", ids::encode(id))))
}

/// `reply` with the drawing's rows and its next revision, as every revision command answers.
fn answer(s: &Session, cmd: &str, reply: RevisionsResult) -> Result<Value> {
    let record = &s.drawing(cmd)?.revisions;
    let reply = RevisionsResult {
        rows: rows(record),
        next: record.next_revision(None),
        issued: issued(record),
        tags: tags(record),
        clouds: clouds(record),
        ..reply
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn row_result(r: &RevisionRow) -> RowResult {
    RowResult {
        row: ids::encode(r.id),
        revision: r.revision.clone(),
        description: r.description.clone(),
        designer: r.designer.clone(),
        checker: r.checker.clone(),
        date: r.date.clone(),
        hidden: r.hidden,
        version: r.model_version.as_ref().map(|v| VersionResult { path: v.path.clone(), change: v.change.clone() }),
    }
}

/// Every row of `record`, the oldest first: what the revision commands and `drawing.inspect` list.
pub(super) fn rows(record: &RevisionRecord) -> Vec<RowResult> {
    record.rows().iter().map(row_result).collect()
}

/// The issued history of `record`, the oldest first.
pub(super) fn issued(record: &RevisionRecord) -> Vec<RowResult> {
    record.issued().iter().map(row_result).collect()
}

#[cfg(test)]
#[path = "drawing_revision_tests.rs"]
mod tests;
