//! Commands for manual marks on circular model edges.

use super::CommandSpec;
use super::drawing_dimension::{flat_hole, status_words};
use super::drawing_view::{centre_warning, check_drawn};
use crate::params::bad;
use crate::schema::drawing_centre_mark::{
    AddParams, AlignParams, AlignResult, ChangeResult, EditParams, MarkParams, MarkResult, StyleParams, StyleResult,
};
use crate::schema::drawing_dimension::{EdgeParam, OrFlatHole};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::centre_circle::DEFAULT_PITCH_TEXT;
use solidcraft_doc::drawing::centre_mark::{CentreMark, CentreStyle, MAX_CENTRE_MARKS, MarkRim};
use solidcraft_doc::drawing::dimension::{ModelEdge, Reference, Status};
use solidcraft_doc::ids;
use std::collections::BTreeSet;
use std::sync::Arc;

const ADD: &str = "drawing.center_mark.add";
const ALIGN: &str = "drawing.center_mark.align";
const EDIT: &str = "drawing.center_mark.edit";
const INSPECT: &str = "drawing.center_mark.inspect";
const REMOVE: &str = "drawing.center_mark.remove";
const STYLE: &str = "drawing.center_style.set";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const ALIGN_CONTRACT: TypedContract<AlignParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const MARK_CONTRACT: TypedContract<MarkParams> = TypedContract::new();
const STYLE_CONTRACT: TypedContract<StyleParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Center Mark", crate::checked!("drawing.center_mark.add", add))
        .icon("new").in_drawing().doc_only().contract(&ADD_CONTRACT).output(output_schema_for::<MarkResult>)
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: model edge pick with optional occurrence path, or on a flat pattern view {hole: [x, y]}, the round cut-out nearest that point of the flat (its own millimetres, as sheet.flat_pattern reports them; centre is then answered there, at z 0); overshoot_mm: extension on paper at each end → mark and resolved circle. The view must draw the part and show the assembled design. One undo step."),
    CommandSpec::new(ALIGN, "Align Center Marks to Edge", crate::checked!("drawing.center_mark.align", align))
        .icon("edit").in_drawing().doc_only().contract(&ALIGN_CONTRACT).output(output_schema_for::<AlignResult>)
        .params("marks: [id], 1 to 10000, each once, all on one view; edge?: a straight edge pick drawn in their view (left out or null: back on the sheet's axes) → {marks, changed: the marks whose alignment changed}. Each mark turns to lie along the edge as its view shows it, its +x arm along the edge's way nearest the sheet's +x, and turns with the edge as the model changes; an edge later lost, curved or seen end on leaves it on the sheet's axes, with a warning in its inspect reply. Refused when the edge isn't straight or is seen end on in the view. One undo step if changed."),
    CommandSpec::new(EDIT, "Edit Center Mark", crate::checked!("drawing.center_mark.edit", edit))
        .icon("edit").in_drawing().doc_only().contract(&EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("mark: id; overshoot_mm: extension on paper at each end; end?: one arm only, +x, +y, -x or -y along the mark's own axes (the sheet's, or its edge's when it lies along one), as a drag on its end sets it. One undo step if changed."),
    CommandSpec::new(INSPECT, "Inspect Center Mark", crate::checked!("drawing.center_mark.inspect", inspect))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&MARK_CONTRACT).output(output_schema_for::<MarkResult>)
        .params("mark: id → saved record and current circle or reference status, with a warning if its view no longer draws the part or draws another configuration or position."),
    CommandSpec::new(REMOVE, "Remove Center Mark", crate::checked!("drawing.center_mark.remove", remove))
        .icon("delete").in_drawing().doc_only().contract(&MARK_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("mark: id → removed mark. One undo step."),
    CommandSpec::new(STYLE, "Set Center Mark Style", crate::checked!("drawing.center_style.set", style))
        .icon("edit").in_drawing().doc_only().contract(&STYLE_CONTRACT).output(output_schema_for::<StyleResult>)
        .params("extension_mm?: how far automatic centre marks and lines run past their circle or ends, on paper, and where the Center Mark and Center Line tools start; gap_mm?: the gap between a centre mark's small cross and its arms (0: one stroke each way through the centre); mark_mm?: the small cross's size end to end, drawn once there is a gap; break_mm?: the break each side of a dimension's line or text that a centre mark or line crosses. Each 0 to 5000 mm; one left out keeps its value. breaks?: text_and_lines (the default) or text, where a centre mark or line runs on through a dimension's lines; break_at_text?: true to break them at every other annotation that carries text too: notes, balloons, GD&T frames and datum boxes, view labels, detail and section letters, placed symbols' text and revision tags, not tables (default false). pitch_text?: the text a new pitch circle dimension starts with, {value} being its number (null: the default, {value} PCD); placed ones keep their own → {style: {extension_mm, gap_mm, mark_mm, break_mm, breaks, break_at_text, pitch_text}, own: whether the drawing keeps a style of its own (false: the default, saved as nothing), changed: [lengths, breaks, break_at_text and pitch_text]}. A manual mark or line keeps its own overshoot. With nothing given it changes nothing and answers the style. One undo step if changed."),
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
    let mark = CentreMark { id, view, edge, overshoot_mm: request.overshoot_mm, end_overshoot_mm: None, along: None };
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

/// `drawing.center_mark.align`: marks of one view turn to lie along a straight edge drawn there, or
/// go back on the sheet's axes, in one undo step. The edge must be straight and not end on in the
/// view now. It is read again each time the marks are drawn, so they turn with it.
fn align(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AlignParams = crate::schema::read(ALIGN, p)?;
    let marks: Vec<u64> = request.marks.iter().map(|mark| mark.0).collect();
    if !(1..=MAX_CENTRE_MARKS).contains(&marks.len()) {
        return Err(bad(ALIGN, format!("marks: 1 to {MAX_CENTRE_MARKS} centre marks")));
    }
    if marks.iter().collect::<BTreeSet<_>>().len() != marks.len() {
        return Err(bad(ALIGN, "marks: a centre mark is named twice"));
    }
    let record = s.drawing(ALIGN)?.clone();
    let view_of = |id: &u64| record.centre_mark(*id).map(|mark| mark.view).ok_or_else(|| bad(ALIGN, format!("no centre mark {}", ids::encode(*id))));
    let mut views = marks.iter().map(view_of).collect::<Result<BTreeSet<u64>>>()?.into_iter();
    let (Some(view), None) = (views.next(), views.next()) else {
        return Err(bad(ALIGN, "the marks are on more than one view: align each view's marks on their own"));
    };
    crate::drawing_view::check_centre_source(&record, view, "centre marks", ALIGN)?;
    let along = match &request.edge {
        Some(pick) => {
            let edge = s.doc.edge_reference(&s.model, &pick.pick, &pick.path).map_err(|e| bad(ALIGN, e.to_string()))?;
            check_drawn(s, &record, view, [Reference::Edge(&edge)], ALIGN)?;
            Some(edge)
        }
        None => None,
    };
    let mut probe = (*record).clone();
    set_along(&mut probe, &marks, along.as_ref());
    probe.validate().map_err(|e| bad(ALIGN, e.to_string()))?;
    // Every mark is on one view, so one mark tells whether the view sees the edge as a line.
    if let Some(first) = marks.first().filter(|_| along.is_some()) {
        let resolved = s.doc.resolve_centre_marks(&s.model, &probe, std::slice::from_ref(first)).map_err(|e| bad(ALIGN, e.to_string()))?;
        if let Some(Some(Err(status))) = resolved.into_iter().next().map(|r| r.along) {
            let (status, why, _) = status_words(status);
            return Err(bad(ALIGN, why.unwrap_or_else(|| format!("the edge is {status}"))));
        }
    }
    let changed = s.edit_drawing(ALIGN, |d| Ok(set_along(d, &marks, along.as_ref())))?;
    let encode = |list: &[u64]| list.iter().map(|id| ids::encode(*id)).collect();
    serde_json::to_value(AlignResult { marks: encode(&marks), changed: encode(&changed), param_warnings: Vec::new() }).map_err(EngineError::from)
}

/// Marks `marks` of `d` set to lie along `along` (none: on the sheet's axes). The marks this changed.
fn set_along(d: &mut Drawing, marks: &[u64], along: Option<&ModelEdge>) -> Vec<u64> {
    let mut changed = Vec::new();
    for id in marks {
        if let Some(mark) = d.centre_mark_index(*id).and_then(|index| d.centre_marks.get_mut(index)).map(Arc::make_mut)
            && mark.along.as_ref() != along
        {
            mark.along = along.cloned();
            changed.push(*id);
        }
    }
    changed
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

/// `drawing.center_style.set`: the lengths given replace the drawing's own, the rest stay. A style back
/// at the default is kept as none, so the drawing saves as before ([`Drawing::set_centre_style`]).
///
/// [`Drawing::set_centre_style`]: solidcraft_doc::drawing::Drawing::set_centre_style
fn style(s: &mut Session, p: &Value) -> Result<Value> {
    let request: StyleParams = crate::schema::read(STYLE, p)?;
    let record = s.drawing(STYLE)?;
    let before = record.centre_style();
    let after = CentreStyle {
        extension_mm: request.extension_mm.unwrap_or(before.extension_mm),
        gap_mm: request.gap_mm.unwrap_or(before.gap_mm),
        mark_mm: request.mark_mm.unwrap_or(before.mark_mm),
        break_mm: request.break_mm.unwrap_or(before.break_mm),
        breaks: request.breaks.unwrap_or(before.breaks),
        break_at_text: request.break_at_text.unwrap_or(before.break_at_text),
    };
    let text_before = record.pitch_text().to_owned();
    let text_after = match &request.pitch_text {
        None => text_before.clone(),
        Some(text) => text.as_deref().unwrap_or(DEFAULT_PITCH_TEXT).to_owned(),
    };
    s.edit_drawing(STYLE, |d| {
        d.set_centre_style(after);
        d.set_pitch_text(&text_after);
        Ok(())
    })?;
    let lengths = [
        ("extension_mm", before.extension_mm, after.extension_mm),
        ("gap_mm", before.gap_mm, after.gap_mm),
        ("mark_mm", before.mark_mm, after.mark_mm),
        ("break_mm", before.break_mm, after.break_mm),
    ];
    let mut changed: Vec<String> = lengths.into_iter().filter(|(_, was, now)| was != now).map(|(name, ..)| name.to_owned()).collect();
    let choices = [("breaks", before.breaks != after.breaks), ("break_at_text", before.break_at_text != after.break_at_text)];
    changed.extend(choices.into_iter().filter(|(_, differs)| *differs).map(|(name, _)| name.to_owned()));
    if text_before != text_after {
        changed.push("pitch_text".into());
    }
    let record = s.drawing(STYLE)?;
    let own = record.centre_style.is_some() || record.pitch_text.is_some();
    // The record saves the breaks only when set; the reply always shows them.
    let mut style = serde_json::to_value(after).map_err(EngineError::from)?;
    if let Value::Object(fields) = &mut style {
        fields.insert("breaks".into(), serde_json::to_value(after.breaks).map_err(EngineError::from)?);
        fields.insert("break_at_text".into(), Value::Bool(after.break_at_text));
        fields.insert("pitch_text".into(), Value::String(text_after));
    }
    serde_json::to_value(StyleResult { style, own, changed, param_warnings: Vec::new() }).map_err(EngineError::from)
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
    let references = mark.edge.reference().into_iter().chain(mark.along.as_ref().map(Reference::Edge));
    let mut warnings = centre_warning(s, d, mark.view, references);
    // A mark whose edge is lost, curved or seen end on is drawn on the sheet's axes: say why.
    if let Some(Err(lost)) = r.along {
        let (status, why, _) = status_words(lost);
        warnings.push(format!("it can't lie along its edge ({}), so it is drawn on the sheet's axes", why.unwrap_or_else(|| status.into())));
    }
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
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(EngineError::from)
}
