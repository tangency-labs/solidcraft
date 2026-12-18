//! Weld symbols on a drawing (#33763): placed on a view, pointing at an edge or curved face's
//! outline, with strokes and lettering from [`solidcraft_feature_weld::symbol_drawing::Weld::draw`].
//!
//! Adding or editing refuses a broken reference (when `controls` is set) or a symbol the
//! drawing's units, font or convention refuse. Later model or drawing changes never delete or alter
//! the annotation: `drawing.weld.inspect` and `drawing.check` report what now needs attention.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::Controls;
use solidcraft_doc::drawing::weld::WeldAnnotation;
use solidcraft_doc::ids;
use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine, Weld};

use super::CommandSpec;
use super::drawing_dimension::status_words;
use super::drawing_view::check_drawn;
use crate::drawing_scene::weld::draw_symbol;
use crate::params::bad;
use crate::schema::drawing_weld::{ChangeResult, WeldAddParams, WeldControlsParam, WeldEditParams, WeldParams, WeldResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const WELD_ADD: &str = "drawing.weld.add";
const WELD_EDIT: &str = "drawing.weld.edit";
const WELD_INSPECT: &str = "drawing.weld.inspect";
const WELD_REMOVE: &str = "drawing.weld.remove";

const WELD_ADD_CONTRACT: TypedContract<WeldAddParams> = TypedContract::new();
const WELD_EDIT_CONTRACT: TypedContract<WeldEditParams> = TypedContract::new();
const WELD_CONTRACT: TypedContract<WeldParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(WELD_ADD, "Add Weld Symbol", crate::checked!("drawing.weld.add", weld_add))
        .icon("new").in_drawing().doc_only().contract(&WELD_ADD_CONTRACT).output(output_schema_for::<WeldResult>)
        .params("view: id; controls: {edge: pick} or {face: {face: pick, end: [x, y]}} (no dimension); at: [x, y] the symbol's elbow, paper mm from the view's centre; weld: {arrow_side?, other_side?, all_round, field, tail?}; convention?: iso2553_2019_b | aws_a2_4_2020 | {iso2553_2019_a: {identification: above|below}} (default: iso2553_2019_a below); dry_run? → the weld annotation, its semantic text and status. One undo step."),
    CommandSpec::new(WELD_EDIT, "Edit Weld Symbol", crate::checked!("drawing.weld.edit", weld_edit))
        .icon("edit").in_drawing().doc_only().contract(&WELD_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("weld: id; set: {controls?, at?, weld?, convention?}; dry_run? → what changed. Editing weld, convention or at succeeds even if the model reference is lost; changing controls requires a live reference. One undo step if changed."),
    CommandSpec::new(WELD_INSPECT, "Inspect Weld Symbol", crate::checked!("drawing.weld.inspect", weld_inspect))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&WELD_CONTRACT).output(output_schema_for::<WeldResult>)
        .params("weld: id → the saved record, its semantic text, its reference's status and why it needs attention."),
    CommandSpec::new(WELD_REMOVE, "Remove Weld Symbol", crate::checked!("drawing.weld.remove", weld_remove))
        .icon("delete").in_drawing().doc_only().contract(&WELD_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("weld: id → removed. One undo step."),
];

fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(EngineError::from)
}

fn default_convention(s: &Session, record: &Drawing) -> Convention {
    let is_asme = matches!(record.gdt_standard_in_use(), solidcraft_geom::gdt::Standard::AsmeY14_5_2018);
    let is_inch = matches!(s.doc.drawing_units(record), "in" | "ft");
    if is_asme || is_inch { Convention::AwsA2_4_2020 } else { Convention::Iso2553_2019A { identification: IdentificationLine::Below } }
}

/// `controls` as the record saves it, read on view `view`: refused when it names nothing, or a part
/// the view doesn't draw, or does not resolve to `Status::Ok`.
fn read_controls(s: &Session, record: &Drawing, view: u64, controls: &WeldControlsParam, cmd: &str) -> Result<Controls> {
    let controls = match controls {
        WeldControlsParam::Edge(edge) => {
            Controls::Edge { edge: s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(cmd, e.to_string()))?, along: None }
        }
        WeldControlsParam::Face { face, end } => {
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
    let request: WeldAddParams = crate::schema::read(WELD_ADD, p)?;
    let record = s.drawing(WELD_ADD)?.clone();
    let view = request.view.0;
    record.view(view).ok_or_else(|| bad(WELD_ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    let controls = read_controls(s, &record, view, &request.controls, WELD_ADD)?;
    let convention = request.convention.unwrap_or_else(|| default_convention(s, &record));
    request.weld.validate().map_err(|e| bad(WELD_ADD, e.0))?;
    probe_draw(s, &record, &request.weld, convention, WELD_ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(WELD_ADD, e.to_string()))?;
    let annotation = WeldAnnotation { id, view, controls, at: request.at, weld: request.weld, convention };
    let mut probe = (*record).clone();
    probe.weld_annotations.add([Arc::new(annotation.clone())]);
    probe.validate().map_err(|e| bad(WELD_ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = weld_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.edit_drawing(WELD_ADD, |d| {
        d.weld_annotations.add([Arc::new(annotation)]);
        Ok(())
    })?;
    json(weld_reply(s, s.drawing(WELD_ADD)?, id)?)
}

fn weld_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: WeldEditParams = crate::schema::read(WELD_EDIT, p)?;
    let id = request.weld.0;
    let record = s.drawing(WELD_EDIT)?.clone();
    let old = record.weld_annotation(id).ok_or_else(|| bad(WELD_EDIT, format!("no weld annotation {}", ids::encode(id))))?;
    let set = &request.set;
    let mut new = old.clone();
    let mut changed = Vec::new();
    if let Some(controls) = &set.controls {
        new.controls = read_controls(s, &record, old.view, controls, WELD_EDIT)?;
    }
    if let Some(at) = set.at {
        new.at = at;
    }
    if let Some(weld) = &set.weld {
        new.weld = weld.clone();
    }
    if let Some(convention) = set.convention {
        new.convention = convention;
    }
    for (field, differs) in [
        ("controls", new.controls != old.controls),
        ("at", new.at != old.at),
        ("weld", new.weld != old.weld),
        ("convention", new.convention != old.convention),
    ] {
        if differs {
            changed.push(field.to_owned());
        }
    }
    if set.weld.is_some() || set.convention.is_some() {
        new.weld.validate().map_err(|e| bad(WELD_EDIT, e.0))?;
        probe_draw(s, &record, &new.weld, new.convention, WELD_EDIT)?;
    }
    let mut probe = (*record).clone();
    let index = probe.weld_annotations.index_of(id).ok_or_else(|| bad(WELD_EDIT, "the weld annotation no longer exists"))?;
    if let Some(slot) = probe.weld_annotations.get_mut(index) {
        *slot = Arc::new(new.clone());
    }
    probe.validate().map_err(|e| bad(WELD_EDIT, e.to_string()))?;
    let reply = ChangeResult { id: ids::encode(id), changed: changed.clone(), dry_run: request.dry_run };
    if request.dry_run || changed.is_empty() {
        return json(reply);
    }
    s.edit_drawing(WELD_EDIT, |d| {
        let index = d.weld_annotations.index_of(id).ok_or_else(|| bad(WELD_EDIT, "the weld annotation no longer exists"))?;
        if let Some(slot) = d.weld_annotations.get_mut(index) {
            *slot = Arc::new(new);
        }
        Ok(())
    })?;
    json(reply)
}

fn weld_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<WeldParams>(WELD_REMOVE, p)?.weld.0;
    s.edit_drawing(WELD_REMOVE, |d| {
        let index = d.weld_annotations.index_of(id).ok_or_else(|| bad(WELD_REMOVE, format!("no weld annotation {}", ids::encode(id))))?;
        d.weld_annotations.remove(index);
        Ok(())
    })?;
    json(ChangeResult { id: ids::encode(id), changed: vec!["removed".into()], dry_run: false })
}

fn weld_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<WeldParams>(WELD_INSPECT, p)?.weld.0;
    json(weld_reply(s, s.drawing(WELD_INSPECT)?, id)?)
}

fn weld_reply(s: &Session, d: &Drawing, id: u64) -> Result<WeldResult> {
    let w = d.weld_annotation(id).ok_or_else(|| bad(WELD_INSPECT, format!("no weld annotation {}", ids::encode(id))))?;
    let resolved = s.doc.resolve_weld(&s.model, d, w).0;
    let is_ok = matches!(resolved, Status::Ok | Status::Overridden);
    let (status, why, _) = status_words(resolved);
    let mut attention = Vec::new();
    if !is_ok {
        attention.push(why.unwrap_or_else(|| format!("its reference is {status}")));
    }
    if let Err((why, false)) = draw_symbol(s, d, &w.weld, w.convention, true) {
        attention.push(why);
    }
    Ok(WeldResult {
        weld: ids::encode(id),
        view: ids::encode(w.view),
        record: json(w)?,
        text: w.weld.text().ok(),
        status: status.into(),
        attention,
        dry_run: false,
    })
}

#[cfg(test)]
#[path = "drawing_weld_tests.rs"]
mod tests;
