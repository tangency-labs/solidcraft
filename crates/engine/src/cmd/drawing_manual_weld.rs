//! Manual weld symbols on a drawing (#33763): placed on a view, pointing at an edge or curved
//! face's outline, with strokes and lettering from
//! [`solidcraft_feature_weld::symbol_drawing::Weld::draw`]. These hold their own [`Weld`] content
//! and are only for welds that aren't modelled; a model weld's symbol is W50's (`drawing.weld.*`,
//! #33890), which saves only its placement. Both draw through the same feature-weld code.
//!
//! Adding or editing refuses a broken reference (when `controls` is set) or a symbol the
//! drawing's units, font or drawn convention refuse. The convention follows the drawing's
//! drafting profile at draw time (RFC 0025 4.6), so it is never saved: the one choice kept per
//! symbol is ISO 2553 system B, drawn only on ISO-profile drawings. Later model or drawing changes
//! never delete or alter the annotation: `drawing.manual_weld.inspect` and `drawing.check` report
//! what now needs attention.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::Controls;
use solidcraft_doc::drawing::weld::{WeldAnnotation, drawn_convention};
use solidcraft_doc::ids;
use solidcraft_feature_weld::symbol_drawing::{Convention, Weld};

use super::CommandSpec;
use super::drawing_dimension::status_words;
use super::drawing_view::check_drawn;
use crate::drawing_scene::manual_weld::draw_symbol;
use crate::params::bad;
use crate::schema::drawing_manual_weld::{
    ChangeResult, ManualWeldAddParams, ManualWeldControlsParam, ManualWeldEditParams, ManualWeldParams, ManualWeldResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const MANUAL_WELD_ADD: &str = "drawing.manual_weld.add";
const MANUAL_WELD_EDIT: &str = "drawing.manual_weld.edit";
const MANUAL_WELD_INSPECT: &str = "drawing.manual_weld.inspect";
const MANUAL_WELD_REMOVE: &str = "drawing.manual_weld.remove";

const MANUAL_WELD_ADD_CONTRACT: TypedContract<ManualWeldAddParams> = TypedContract::new();
const MANUAL_WELD_EDIT_CONTRACT: TypedContract<ManualWeldEditParams> = TypedContract::new();
const MANUAL_WELD_CONTRACT: TypedContract<ManualWeldParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(MANUAL_WELD_ADD, "Add Manual Weld Symbol", crate::checked!("drawing.manual_weld.add", weld_add))
        .icon("new").in_drawing().doc_only().contract(&MANUAL_WELD_ADD_CONTRACT).output(output_schema_for::<ManualWeldResult>)
        .params("view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); controls: {edge: pick} or {face: {face: pick, end: [x, y]}} (no dimension); at: [x, y] the symbol's elbow, paper mm from the view's centre; weld: {arrow_side?, other_side?, all_round, field, tail?}; system_b?: ISO 2553 system B instead of system A (default false; drawn only on an ISO-profile drawing — the drawing's drafting profile otherwise picks the convention: AWS A2.4 on asme_y14_5, ISO 2553-A, identification line below, elsewhere); dry_run? → {weld, view, record, drawn_to, text?, status, attention, dry_run}. One undo step."),
    CommandSpec::new(MANUAL_WELD_EDIT, "Edit Manual Weld Symbol", crate::checked!("drawing.manual_weld.edit", weld_edit))
        .icon("edit").in_drawing().doc_only().contract(&MANUAL_WELD_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("weld: id; set: {controls?, at?, weld?, system_b?}; dry_run? → what changed. Editing weld, system_b or at succeeds even if the model reference is lost; changing controls requires a live reference. One undo step if changed."),
    CommandSpec::new(MANUAL_WELD_INSPECT, "Inspect Manual Weld Symbol", crate::checked!("drawing.manual_weld.inspect", weld_inspect))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&MANUAL_WELD_CONTRACT).output(output_schema_for::<ManualWeldResult>)
        .params("weld: id → {weld, view, record, drawn_to: the convention the drawing's profile draws it in now, text?, status, attention, dry_run}. Read-only."),
    CommandSpec::new(MANUAL_WELD_REMOVE, "Remove Manual Weld Symbol", crate::checked!("drawing.manual_weld.remove", weld_remove))
        .icon("delete").in_drawing().doc_only().contract(&MANUAL_WELD_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("weld: id → removed. One undo step."),
];

fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(EngineError::from)
}

/// A drawn convention's name, as a weld's `symbol_standard` names it.
pub(super) fn standard_word(convention: Convention) -> &'static str {
    match convention {
        Convention::Iso2553_2019A { .. } => "iso2553_2019_a",
        Convention::Iso2553_2019B => "iso2553_2019_b",
        Convention::AwsA2_4_2020 => "aws_a2_4_2020",
        Convention::JisZ3021_2016 => "jis_z_3021_2016",
        Convention::GbT324_2008 { .. } => "gb_t_324_2008",
        Convention::Gost2_312_72 { .. } => "gost_2_312_72",
    }
}

/// `controls` as the record saves it, read on view `view`: refused when it names nothing, or a part
/// the view doesn't draw, or does not resolve to `Status::Ok`.
fn read_controls(s: &Session, record: &Drawing, view: u64, controls: &ManualWeldControlsParam, cmd: &str) -> Result<Controls> {
    let controls = match controls {
        ManualWeldControlsParam::Edge(edge) => {
            Controls::Edge { edge: s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(cmd, e.to_string()))?, along: None }
        }
        ManualWeldControlsParam::Face { face, end } => {
            Controls::Face { face: s.doc.face_reference(&s.model, &face.pick, &face.path).map_err(|e| bad(cmd, e.to_string()))?, end: *end }
        }
    };
    if let Some(reference) = controls.reference() {
        check_drawn(s, record, view, [reference], cmd)?;
    }
    let (status, _) = s.doc.resolve_controls(&s.model, record, &controls);
    if !matches!(status, Status::Ok) {
        let (word, why, _) = status_words(status);
        return Err(bad(cmd, why.unwrap_or_else(|| format!("the reference is {word}"))));
    }
    Ok(controls)
}

fn probe_draw(s: &Session, record: &Drawing, weld: &Weld, convention: Convention, cmd: &str) -> Result<()> {
    match draw_symbol(s, record, weld, convention, true) {
        Ok(_) => Ok(()),
        // Still waiting on a font (the web fallback search can stay pending even with wait): not a
        // refusal. Save the annotation; the sheet holds its group pending until the font arrives,
        // as it does for any other text still being set.
        Err((_, true)) => Ok(()),
        Err((why, false)) => Err(bad(cmd, why)),
    }
}

fn weld_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ManualWeldAddParams = crate::schema::read(MANUAL_WELD_ADD, p)?;
    let record = s.drawing(MANUAL_WELD_ADD)?.clone();
    let view = request.view.resolve(s, MANUAL_WELD_ADD)?;
    record.view(view).ok_or_else(|| bad(MANUAL_WELD_ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    let controls = read_controls(s, &record, view, &request.controls, MANUAL_WELD_ADD)?;
    // The profile decides the drawn convention; `system_b` is only saved, to be honoured on an
    // ISO-profile drawing (kept, unrefused, on an ASME one, where AWS A2.4 draws instead).
    let system_b = request.system_b.unwrap_or(false);
    let convention = drawn_convention(record.drafting_profile(), system_b);
    request.weld.validate().map_err(|e| bad(MANUAL_WELD_ADD, e.0))?;
    probe_draw(s, &record, &request.weld, convention, MANUAL_WELD_ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(MANUAL_WELD_ADD, e.to_string()))?;
    let annotation = WeldAnnotation { id, view, controls, at: request.at, weld: request.weld, system_b };
    let mut probe = (*record).clone();
    probe.weld_annotations.add([Arc::new(annotation.clone())]);
    probe.validate().map_err(|e| bad(MANUAL_WELD_ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = weld_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.edit_drawing(MANUAL_WELD_ADD, |d| {
        d.weld_annotations.add([Arc::new(annotation)]);
        Ok(())
    })?;
    json(weld_reply(s, s.drawing(MANUAL_WELD_ADD)?, id)?)
}

fn system_b_note(system_b: bool, convention: Convention) -> Option<String> {
    (system_b && convention == Convention::AwsA2_4_2020)
        .then(|| "saved as ISO 2553 system B, but this drawing's profile draws it to AWS A2.4".to_owned())
}

fn weld_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ManualWeldEditParams = crate::schema::read(MANUAL_WELD_EDIT, p)?;
    let id = request.weld.0;
    let record = s.drawing(MANUAL_WELD_EDIT)?.clone();
    let old = record.weld_annotation(id).ok_or_else(|| bad(MANUAL_WELD_EDIT, format!("no weld annotation {}", ids::encode(id))))?;
    let set = &request.set;
    let mut new = old.clone();
    let mut changed = Vec::new();
    if let Some(controls) = &set.controls {
        new.controls = read_controls(s, &record, old.view, controls, MANUAL_WELD_EDIT)?;
    }
    if let Some(at) = set.at {
        new.at = at;
    }
    if let Some(weld) = &set.weld {
        new.weld = weld.clone();
    }
    if let Some(system_b) = set.system_b {
        new.system_b = system_b;
    }
    for (field, differs) in [
        ("controls", new.controls != old.controls),
        ("at", new.at != old.at),
        ("weld", new.weld != old.weld),
        ("system_b", new.system_b != old.system_b),
    ] {
        if differs {
            changed.push(field.to_owned());
        }
    }
    if set.weld.is_some() || set.system_b.is_some() {
        new.weld.validate().map_err(|e| bad(MANUAL_WELD_EDIT, e.0))?;
        let convention = drawn_convention(record.drafting_profile(), new.system_b);
        probe_draw(s, &record, &new.weld, convention, MANUAL_WELD_EDIT)?;
    }
    let mut probe = (*record).clone();
    let index = probe.weld_annotations.index_of(id).ok_or_else(|| bad(MANUAL_WELD_EDIT, "the weld annotation no longer exists"))?;
    if let Some(slot) = probe.weld_annotations.get_mut(index) {
        *slot = Arc::new(new.clone());
    }
    probe.validate().map_err(|e| bad(MANUAL_WELD_EDIT, e.to_string()))?;
    let convention = drawn_convention(record.drafting_profile(), new.system_b);
    let attention: Vec<String> = system_b_note(new.system_b, convention).into_iter().collect();
    let reply = ChangeResult { id: ids::encode(id), changed: changed.clone(), attention, dry_run: request.dry_run };
    if request.dry_run || changed.is_empty() {
        return json(reply);
    }
    s.edit_drawing(MANUAL_WELD_EDIT, |d| {
        let index = d.weld_annotations.index_of(id).ok_or_else(|| bad(MANUAL_WELD_EDIT, "the weld annotation no longer exists"))?;
        if let Some(slot) = d.weld_annotations.get_mut(index) {
            *slot = Arc::new(new);
        }
        Ok(())
    })?;
    json(reply)
}

fn weld_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<ManualWeldParams>(MANUAL_WELD_REMOVE, p)?.weld.0;
    s.edit_drawing(MANUAL_WELD_REMOVE, |d| {
        let index = d.weld_annotations.index_of(id).ok_or_else(|| bad(MANUAL_WELD_REMOVE, format!("no weld annotation {}", ids::encode(id))))?;
        d.weld_annotations.remove(index);
        Ok(())
    })?;
    json(ChangeResult { id: ids::encode(id), changed: vec!["removed".into()], attention: Vec::new(), dry_run: false })
}

fn weld_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<ManualWeldParams>(MANUAL_WELD_INSPECT, p)?.weld.0;
    json(weld_reply(s, s.drawing(MANUAL_WELD_INSPECT)?, id)?)
}

fn weld_reply(s: &Session, d: &Drawing, id: u64) -> Result<ManualWeldResult> {
    let w = d.weld_annotation(id).ok_or_else(|| bad(MANUAL_WELD_INSPECT, format!("no weld annotation {}", ids::encode(id))))?;
    let resolved = s.doc.resolve_weld(&s.model, d, w).0;
    let is_ok = matches!(resolved, Status::Ok | Status::Overridden);
    let (status, why, _) = status_words(resolved);
    let convention = drawn_convention(d.drafting_profile(), w.system_b);
    let mut attention = Vec::new();
    if !is_ok {
        attention.push(why.unwrap_or_else(|| format!("its reference is {status}")));
    }
    if let Some(note) = system_b_note(w.system_b, convention) {
        attention.push(note);
    }
    if let Err((why, false)) = draw_symbol(s, d, &w.weld, convention, true) {
        attention.push(why);
    }
    Ok(ManualWeldResult {
        weld: ids::encode(id),
        view: ids::encode(w.view),
        record: json(w)?,
        drawn_to: standard_word(convention).to_owned(),
        text: w.weld.text().ok(),
        status: status.into(),
        attention,
        dry_run: false,
    })
}

#[cfg(test)]
#[path = "drawing_manual_weld_tests.rs"]
mod tests;
