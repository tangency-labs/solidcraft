//! Commands for manual marks on circular model edges.

use super::CommandSpec;
use super::drawing_dimension::{flat_hole, status_words};
use super::drawing_view::{centre_warning, check_drawn};
use crate::params::bad;
use crate::schema::drawing_centre_mark::{AddParams, ChangeResult, EditParams, MarkParams, MarkResult};
use crate::schema::drawing_dimension::{EdgeParam, OrFlatHole};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::centre_mark::{CentreMark, MarkRim};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::ids;
use std::sync::Arc;

const ADD: &str = "drawing.center_mark.add";
const EDIT: &str = "drawing.center_mark.edit";
const INSPECT: &str = "drawing.center_mark.inspect";
const REMOVE: &str = "drawing.center_mark.remove";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const MARK_CONTRACT: TypedContract<MarkParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Center Mark", crate::checked!("drawing.center_mark.add", add))
        .icon("new").in_drawing().doc_only().contract(&ADD_CONTRACT).output(output_schema_for::<MarkResult>)
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: model edge pick with optional occurrence path, or on a flat pattern view {hole: [x, y]}, the round cut-out nearest that point of the flat (its own millimetres, as sheet.flat_pattern reports them; centre is then answered there, at z 0); overshoot_mm: extension on paper at each end → mark and resolved circle. The view must draw the part and show the assembled design. One undo step."),
    CommandSpec::new(EDIT, "Edit Center Mark", crate::checked!("drawing.center_mark.edit", edit))
        .icon("edit").in_drawing().doc_only().contract(&EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("mark: id; overshoot_mm: extension on paper at each end; end?: one arm only, +x, +y, -x or -y along the sheet, as a drag on its end sets it. One undo step if changed."),
    CommandSpec::new(INSPECT, "Inspect Center Mark", crate::checked!("drawing.center_mark.inspect", inspect))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&MARK_CONTRACT).output(output_schema_for::<MarkResult>)
        .params("mark: id → saved record and current circle or reference status, with a warning if its view no longer draws the part or draws another configuration or position."),
    CommandSpec::new(REMOVE, "Remove Center Mark", crate::checked!("drawing.center_mark.remove", remove))
        .icon("delete").in_drawing().doc_only().contract(&MARK_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("mark: id → removed mark. One undo step."),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    let record = s.drawing(ADD)?.clone();
    let view = request.view.resolve(s, ADD)?;
    record.view(view).ok_or_else(|| bad(ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    crate::drawing_view::check_centre_view(&record, view, "centre marks", ADD)?;
    let edge = rim(s, &record, view, &request.edge, ADD)?;
    check_drawn(s, &record, view, edge.reference(), ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    let mark = CentreMark { id, view, edge, overshoot_mm: request.overshoot_mm, end_overshoot_mm: None };
    let mut probe = (*record).clone();
    probe.add_centre_marks([Arc::new(mark.clone())]);
    probe.validate().map_err(|e| bad(ADD, e.to_string()))?;
    let resolved = s.doc.resolve_centre_marks(&s.model, &probe, &[id]).map_err(|e| bad(ADD, e.to_string()))?;
    let result = resolved.into_iter().next().ok_or_else(|| bad(ADD, "the centre mark could not be resolved"))?;
    if !matches!(&result.status, Status::Ok) {
        let (status, why, _) = status_words(result.status);
        return Err(bad(ADD, why.unwrap_or_else(|| format!("the reference is {status}"))));
    }
    s.edit_drawing(ADD, |d| {
        d.add_centre_marks([Arc::new(mark)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

/// What a mark on view `view` of `record` is on, as `pick` gives it: a rim of the model by name, or a
/// round cut-out of the flat the view draws.
pub(super) fn rim(s: &Session, record: &Drawing, view: u64, pick: &OrFlatHole<EdgeParam>, cmd: &str) -> Result<MarkRim> {
    match pick {
        OrFlatHole::Hole(at) => flat_hole(s, record, view, *at, cmd).map(MarkRim::Flat),
        OrFlatHole::Model(edge) => {
            check_draws_model(record, view, cmd)?;
            s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map(MarkRim::Edge).map_err(|e| bad(cmd, e.to_string()))
        }
    }
}

/// Refuses a pick of the model on a flat pattern view, saying what to give there.
pub(super) fn check_draws_model(record: &Drawing, view: u64, cmd: &str) -> Result<()> {
    if record.view(view).and_then(crate::drawing_view::no_model_edges).is_none() {
        return Ok(());
    }
    Err(bad(cmd, "a flat pattern view draws its body's flat, not the model's edges: give a round cut-out of the flat, {hole: [x, y]}"))
}

#[cfg(test)]
#[path = "drawing_centre_mark_tests.rs"]
mod tests;

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.mark.0;
    let record = s.drawing(EDIT)?;
    let view = record.centre_mark(id).ok_or_else(|| bad(EDIT, format!("no centre mark {}", ids::encode(id))))?.view;
    crate::drawing_view::check_centre_source(record, view, "centre marks", EDIT)?;
    let changed = s.edit_drawing(EDIT, |d| {
        let index = d.centre_mark_index(id).ok_or_else(|| bad(EDIT, format!("no centre mark {}", ids::encode(id))))?;
        let mark = d.centre_marks.get_mut(index).map(Arc::make_mut).ok_or_else(|| bad(EDIT, "centre mark no longer exists"))?;
        let before = (mark.overshoot_mm, mark.end_overshoot_mm);
        match request.end {
            Some(arm) => mark.set_end(arm.0, request.overshoot_mm),
            None => {
                mark.overshoot_mm = request.overshoot_mm;
                mark.end_overshoot_mm = None;
            }
        }
        Ok(changed_overshoot(before, (mark.overshoot_mm, mark.end_overshoot_mm)))
    })?;
    change_reply(id, changed)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<MarkParams>(REMOVE, p)?.mark.0;
    s.edit_drawing(REMOVE, |d| {
        let index = d.centre_mark_index(id).ok_or_else(|| bad(REMOVE, format!("no centre mark {}", ids::encode(id))))?;
        d.centre_marks.remove(index);
        Ok(())
    })?;
    change_reply(id, vec!["removed".into()])
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<MarkParams>(INSPECT, p)?.mark.0;
    answer(s, INSPECT, id)
}

/// The saved fields an edit of a centre mark's or line's overshoots changed, in the record's order.
pub(super) fn changed_overshoot<const N: usize>(before: (f64, Option<[f64; N]>), after: (f64, Option<[f64; N]>)) -> Vec<String> {
    let mut changed = Vec::new();
    if before.0 != after.0 {
        changed.push("overshoot_mm".into());
    }
    if before.1 != after.1 {
        changed.push("end_overshoot_mm".into());
    }
    changed
}

fn change_reply(id: u64, changed: Vec<String>) -> Result<Value> {
    serde_json::to_value(ChangeResult { mark: ids::encode(id), changed, param_warnings: Vec::new() }).map_err(EngineError::from)
}

fn answer(s: &Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let mark = d.centre_mark(id).ok_or_else(|| bad(cmd, format!("no centre mark {}", ids::encode(id))))?;
    crate::drawing_view::check_centre_source(d, mark.view, "centre marks", cmd)?;
    let r = s
        .doc
        .resolve_centre_marks(&s.model, d, &[id])
        .map_err(|e| bad(cmd, e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| bad(cmd, "the centre mark could not be resolved"))?;
    let (status, why, candidates) = status_words(r.status);
    let reply = MarkResult {
        mark: ids::encode(id),
        view: ids::encode(mark.view),
        record: serde_json::to_value(mark).map_err(EngineError::from)?,
        status: status.into(),
        why,
        centre: r.centre.map(|p| [p.x, p.y, p.z]),
        radius_mm: r.radius_mm,
        exact: r.exact,
        candidates,
        warnings: centre_warning(s, d, mark.view, mark.edge.reference()),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(EngineError::from)
}
