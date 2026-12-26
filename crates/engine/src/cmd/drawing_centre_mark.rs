//! Commands for manual marks on circular model edges.

use super::CommandSpec;
use super::drawing_dimension::status_words;
use super::drawing_view::{centre_warning, check_drawn};
use crate::params::bad;
use crate::schema::drawing_centre_mark::{AddParams, ChangeResult, EditParams, MarkParams, MarkResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_doc::drawing::centre_mark::CentreMark;
use solidcraft_doc::drawing::dimension::{EdgePick, Reference, Status};
use solidcraft_doc::ids;
use solidcraft_geom::Vec2Geom;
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
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: model edge pick with optional occurrence path; overshoot_mm: extension on paper at each end → mark and resolved circle. The view must draw the part and show the assembled design. One undo step."),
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
    let edge = s.doc.edge_reference(&s.model, &request.edge.pick, &request.edge.path).map_err(|e| bad(ADD, e.to_string()))?;
    check_drawn(s, &record, view, [Reference::Edge(&edge)], ADD)?;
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

/// The round edge of face `face` (named as a picked outline's face is, on body `body`, placed through
/// `path`) whose circle view `view` draws through `at_mm`, a point of the sheet in paper mm from its
/// lower-left corner, within `band_mm`: where a click lands on the outline of a round face (a
/// fillet's torus, a rounded corner) with no edge drawn under it, the rim the outline traces is the
/// face's edge that is a circle there (#33115). Of the face's round edges, the one a centre mark
/// takes in this view (face on) whose paper circle is nearest the point. None when neither is.
pub fn outline_rim(s: &Session, view: u64, body: &str, face: usize, path: &[u64], at_mm: Vec2, band_mm: f64) -> Option<usize> {
    let d = s.drawing(ADD).ok()?;
    let basis = d.resolve_view(view).ok()?.basis;
    let on = crate::drawing_view::view_on_sheet(s, d, view, true, ADD).ok()?;
    let ends = s.doc.face_round_edges(&s.model, &EdgePick::Index { body: body.to_owned(), index: face }, path);
    let id = d.centre_marks.iter().map(|m| m.id).max().map_or(1, |id| id + 1);
    let mut best: Option<(usize, f64)> = None;
    for index in ends {
        let Ok(edge) = s.doc.edge_reference(&s.model, &EdgePick::Index { body: body.to_owned(), index }, path) else { continue };
        let mut probe = (**d).clone();
        probe.add_centre_marks([Arc::new(CentreMark { id, view, edge, overshoot_mm: 0.0, end_overshoot_mm: None })]);
        let Ok(resolved) = s.doc.resolve_centre_marks(&s.model, &probe, &[id]) else { continue };
        let Some(resolved) = resolved.first() else { continue };
        let (Status::Ok, Some(centre), Some(radius)) = (&resolved.status, resolved.centre, resolved.radius_mm) else { continue };
        // An open arc seen at an angle has a centre to mark too, but the view draws it as an ellipse:
        // no outline runs along the circle.
        if resolved.projected_radii_mm.is_none_or(|seen| seen.iter().any(|r| (r - radius).abs() > 1e-6 * radius)) {
            continue;
        }
        let (at, out) = (on.frame.to_paper(centre), on.frame.to_paper(centre + basis.x * radius));
        let gap = (at_mm.dist(on.centre + at) - out.dist(at)).abs();
        if gap <= band_mm && best.is_none_or(|(_, nearest)| gap < nearest) {
            best = Some((index, gap));
        }
    }
    best.map(|(index, _)| index)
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
        warnings: centre_warning(s, d, mark.view, [Reference::Edge(&mark.edge)]),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(EngineError::from)
}
