//! Commands for associative manual centre lines.

use super::CommandSpec;
use super::drawing_centre_mark::check_draws_model;
use super::drawing_dimension::{flat_hole, status_words};
use super::drawing_view::{centre_warning, check_drawn};
use crate::params::bad;
use crate::schema::drawing_centre_line::{AddParams, BetweenParams, ChangeResult, EditParams, LineParams, LineResult};
use crate::schema::drawing_dimension::{CornerParam, OrFlatHole};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::centre_line::{CentreLine, LineEnds};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::ids;
use std::sync::Arc;

const ADD: &str = "drawing.center_line.add";
const BETWEEN: &str = "drawing.center_line.between";
const EDIT: &str = "drawing.center_line.edit";
const INSPECT: &str = "drawing.center_line.inspect";
const REMOVE: &str = "drawing.center_line.remove";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const BETWEEN_CONTRACT: TypedContract<BetweenParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const LINE_CONTRACT: TypedContract<LineParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Center Line", crate::checked!("drawing.center_line.add", add))
        .icon("new")
        .in_drawing()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<LineResult>)
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); a and b: model point picks, or on a flat pattern view {hole: [x, y]}, the centre of the round cut-out nearest that point of the flat (its own millimetres, as sheet.flat_pattern reports them; points are then answered there, at z 0); overshoot_mm: extension on paper at each end. The view must draw both parts and show the assembled design. One undo step."),
    CommandSpec::new(BETWEEN, "Add Center Line Between Edges", crate::checked!("drawing.center_line.between", between))
        .icon("new")
        .in_drawing()
        .contract(&BETWEEN_CONTRACT)
        .output(output_schema_for::<LineResult>)
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); a and b: straight edge picks; overshoot_mm: extension on paper at each end. Parallel edges get the line midway between them, other edges the line halving the angle between them; either runs over the length both edges share in the view. Refused when an edge isn't straight or is seen end on, when the edges lie on one line or share no length, or when it names one edge twice. The view must draw both parts and show the assembled design. One undo step."),
    CommandSpec::new(EDIT, "Edit Center Line", crate::checked!("drawing.center_line.edit", edit))
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<ChangeResult>)
        .params("line: id; overshoot_mm: extension on paper at each end; end?: one end only, a or b, as a drag on it sets it. One undo step if changed."),
    CommandSpec::new(INSPECT, "Inspect Center Line", crate::checked!("drawing.center_line.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .contract(&LINE_CONTRACT)
        .output(output_schema_for::<LineResult>)
        .params("line: id → saved record and current endpoints or reference status, with a warning if its view no longer draws a part or draws another configuration or position."),
    CommandSpec::new(REMOVE, "Remove Center Line", crate::checked!("drawing.center_line.remove", remove))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&LINE_CONTRACT)
        .output(output_schema_for::<ChangeResult>)
        .params("line: id → removed line. One undo step."),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    let record = s.drawing(ADD)?.clone();
    let view = request.view.resolve(s, ADD)?;
    record.view(view).ok_or_else(|| bad(ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    crate::drawing_view::check_centre_view(&record, view, "centre lines", ADD)?;
    let runs = match (&request.a, &request.b) {
        (OrFlatHole::Hole(a), OrFlatHole::Hole(b)) => {
            let cutout = |at: &[f64; 2]| flat_hole(s, &record, view, *at, ADD);
            LineEnds::Cutouts { a: cutout(a)?, b: cutout(b)? }
        }
        (OrFlatHole::Model(a), OrFlatHole::Model(b)) => {
            check_draws_model(&record, view, ADD)?;
            let point = |pick: &CornerParam| s.doc.corner_reference(&s.model, &pick.pick, &pick.path).map_err(|e| bad(ADD, e.to_string()));
            LineEnds::Points { a: point(a)?, b: point(b)? }
        }
        // One view draws the model or a flat, so one of the two ends isn't on it: say which.
        (OrFlatHole::Hole(at), OrFlatHole::Model(_)) | (OrFlatHole::Model(_), OrFlatHole::Hole(at)) => {
            check_draws_model(&record, view, ADD)?;
            flat_hole(s, &record, view, *at, ADD)?;
            return Err(bad(ADD, "`a` and `b` are both points of the model, or both round cut-outs of the flat"));
        }
    };
    add_line(s, ADD, &record, view, runs, request.overshoot_mm)
}

/// `drawing.center_line.between`: the centre line between two straight edges, as the Center Line
/// tool makes from two picked edges.
fn between(s: &mut Session, p: &Value) -> Result<Value> {
    let request: BetweenParams = crate::schema::read(BETWEEN, p)?;
    let record = s.drawing(BETWEEN)?.clone();
    let view = request.view.resolve(s, BETWEEN)?;
    record.view(view).ok_or_else(|| bad(BETWEEN, format!("the drawing has no view {}", ids::encode(view))))?;
    crate::drawing_view::check_centre_view(&record, view, "centre lines", BETWEEN)?;
    let resolve = |edge: &crate::schema::drawing_dimension::EdgeParam| {
        s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(BETWEEN, e.to_string()))
    };
    let (a, b) = (resolve(&request.a)?, resolve(&request.b)?);
    add_line(s, BETWEEN, &record, view, LineEnds::Between { a, b }, request.overshoot_mm)
}

/// Adds the centre line between what `runs` names to view `view` in one undo step, once its
/// references are drawn in the view, the drawing with it is valid and its ends are found on the
/// model now; otherwise says why and changes nothing.
fn add_line(s: &mut Session, cmd: &str, record: &Drawing, view: u64, runs: LineEnds, overshoot_mm: f64) -> Result<Value> {
    check_drawn(s, record, view, runs.references(), cmd)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(cmd, e.to_string()))?;
    let line = CentreLine { id, view, runs, overshoot_mm, end_overshoot_mm: None };
    let mut probe = record.clone();
    probe.add_centre_lines([Arc::new(line.clone())]);
    probe.validate().map_err(|e| bad(cmd, e.to_string()))?;
    let result = s
        .doc
        .resolve_centre_lines(&s.model, &probe, &[id])
        .map_err(|e| bad(cmd, e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| bad(cmd, "the centre line could not be resolved"))?;
    if !matches!(&result.status, Status::Ok) {
        let (status, why, _) = status_words(result.status);
        return Err(bad(cmd, why.unwrap_or_else(|| format!("the reference is {status}"))));
    }
    s.edit_drawing(cmd, |d| {
        d.add_centre_lines([Arc::new(line)]);
        Ok(())
    })?;
    answer(s, cmd, id)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.line.0;
    let record = s.drawing(EDIT)?;
    let view = record.centre_line(id).ok_or_else(|| bad(EDIT, format!("no centre line {}", ids::encode(id))))?.view;
    crate::drawing_view::check_centre_source(record, view, "centre lines", EDIT)?;
    let changed = s.edit_drawing(EDIT, |d| {
        let index = d.centre_line_index(id).ok_or_else(|| bad(EDIT, format!("no centre line {}", ids::encode(id))))?;
        let line = d.centre_lines.get_mut(index).map(Arc::make_mut).ok_or_else(|| bad(EDIT, "centre line no longer exists"))?;
        let before = (line.overshoot_mm, line.end_overshoot_mm);
        match request.end {
            Some(end) => line.set_end(end.0, request.overshoot_mm),
            None => {
                line.overshoot_mm = request.overshoot_mm;
                line.end_overshoot_mm = None;
            }
        }
        Ok(super::drawing_centre_mark::changed_overshoot(before, (line.overshoot_mm, line.end_overshoot_mm)))
    })?;
    change_reply(id, changed)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<LineParams>(REMOVE, p)?.line.0;
    s.edit_drawing(REMOVE, |d| {
        let index = d.centre_line_index(id).ok_or_else(|| bad(REMOVE, format!("no centre line {}", ids::encode(id))))?;
        d.centre_lines.remove(index);
        Ok(())
    })?;
    change_reply(id, vec!["removed".into()])
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<LineParams>(INSPECT, p)?.line.0;
    answer(s, INSPECT, id)
}

fn change_reply(id: u64, changed: Vec<String>) -> Result<Value> {
    serde_json::to_value(ChangeResult { line: ids::encode(id), changed, param_warnings: Vec::new() }).map_err(EngineError::from)
}

fn answer(s: &Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let line = d.centre_line(id).ok_or_else(|| bad(cmd, format!("no centre line {}", ids::encode(id))))?;
    crate::drawing_view::check_centre_source(d, line.view, "centre lines", cmd)?;
    let r = s
        .doc
        .resolve_centre_lines(&s.model, d, &[id])
        .map_err(|e| bad(cmd, e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| bad(cmd, "the centre line could not be resolved"))?;
    let (status, why, candidates) = status_words(r.status);
    let reply = LineResult {
        line: ids::encode(id),
        view: ids::encode(line.view),
        record: serde_json::to_value(line).map_err(EngineError::from)?,
        status: status.into(),
        why,
        points: r.points.map(|points| points.map(|p| [p.x, p.y, p.z])),
        exact: r.exact,
        candidates,
        warnings: centre_warning(s, d, line.view, line.runs.references()),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(EngineError::from)
}
