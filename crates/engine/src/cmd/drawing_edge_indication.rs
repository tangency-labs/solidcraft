//! Edge indications on a drawing (#37705): what is asked of an edge of undefined shape
//! ([`Indication`], ISO 13715), placed on a view and pointing at one of its edges. They belong to
//! the sheet and never change the model.
//!
//! Adding one, or pointing it at another edge, refuses an edge the view doesn't draw, and a symbol
//! the drawing can't write. Later changes to the model or the drawing never delete or alter it:
//! `drawing.edge_indication.inspect` and `drawing.check` report what then needs attention.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::{ModelEdge, Reference, Status};
use solidcraft_doc::drawing::edge_indication::EdgeIndication;
use solidcraft_doc::ids;
use solidcraft_geom::edge_indication::Indication;

use super::CommandSpec;
use super::drawing_dimension::status_words;
use super::drawing_view::check_drawn;
use crate::drawing_scene::edge_indication::{draw_symbol, unsupported_view};
use crate::params::bad;
use crate::schema::drawing_dimension::EdgeParam;
use crate::schema::drawing_edge_indication::{
    EdgeIndicationAddParams, EdgeIndicationChange, EdgeIndicationEditParams, EdgeIndicationParams, EdgeIndicationResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.edge_indication.add";
const EDIT: &str = "drawing.edge_indication.edit";
const INSPECT: &str = "drawing.edge_indication.inspect";
const REMOVE: &str = "drawing.edge_indication.remove";

const ADD_CONTRACT: TypedContract<EdgeIndicationAddParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EdgeIndicationEditParams> = TypedContract::new();
const CONTRACT: TypedContract<EdgeIndicationParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Edge Indication", crate::checked!("drawing.edge_indication.add", add))
        .icon("new").in_drawing().doc_only().contract(&ADD_CONTRACT).output(output_schema_for::<EdgeIndicationResult>)
        .params("view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: pick, an edge the view draws; along?: where on it the leader ends, 0 to 1 of its length (default: the point of a straight edge nearest the symbol, a curved one's middle); at: [x, y] the corner of the symbol's two legs, paper mm from the view's centre; indication: {limits: {one: {sign: plus|minus|either, size_mm}} or {two: {upper_mm, lower_mm}}, direction?: horizontal|vertical, all_round?}; dry_run? → {edge_indication, view, record, text?, status, attention, dry_run}. An ISO 13715 indication for an edge of undefined shape: plus allows a burr or a passing up to the size, minus asks for an undercut of up to it, either allows both; two limits carry their own signs. direction is the way the burr or the undercut goes on paper; all_round holds for every edge around the outline shown. It belongs to this sheet and changes nothing in the model. Limits are kept in mm and written in the drawing's units and number format, up to four decimals. One undo step."),
    CommandSpec::new(EDIT, "Edit Edge Indication", crate::checked!("drawing.edge_indication.edit", edit))
        .icon("edit").in_drawing().doc_only().contract(&EDIT_CONTRACT).output(output_schema_for::<EdgeIndicationChange>)
        .params("edge_indication: id; set: {edge?, along?, at?, indication?} as drawing.edge_indication.add takes them; dry_run? → {id, changed: [fields], dry_run}. indication is replaced as a whole; another edge starts without along unless it is given. at and indication change even while the edge is lost; edge needs one the view draws now, and a symbol the drawing can write. One undo step if changed."),
    CommandSpec::new(INSPECT, "Inspect Edge Indication", crate::checked!("drawing.edge_indication.inspect", inspect))
        .icon("inspect").in_drawing().noundo().read_only().doc_only().contract(&CONTRACT).output(output_schema_for::<EdgeIndicationResult>)
        .params("edge_indication: id → {edge_indication, view, record, text?: what it asks for in words, status: ok|lost|ambiguous|suppressed|failed (its edge's), attention, dry_run}. Read-only."),
    CommandSpec::new(REMOVE, "Remove Edge Indication", crate::checked!("drawing.edge_indication.remove", remove))
        .icon("delete").in_drawing().doc_only().contract(&CONTRACT).output(output_schema_for::<EdgeIndicationChange>)
        .params("edge_indication: id → removed. One undo step."),
];

fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(EngineError::from)
}

fn none_called(id: u64, cmd: &str) -> EngineError {
    bad(cmd, format!("no edge indication {}", ids::encode(id)))
}

/// `edge` as the record saves it, read on view `view`: refused when it is no edge, one of a part the
/// view doesn't draw, or the view shows another state of the model than the edge is read on.
fn read_edge(s: &Session, record: &Drawing, view: u64, edge: &EdgeParam, cmd: &str) -> Result<ModelEdge> {
    if let Some(why) = unsupported_view(record, view) {
        return Err(bad(cmd, why));
    }
    let edge = s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(cmd, e.to_string()))?;
    check_drawn(s, record, view, [Reference::Edge(&edge)], cmd)?;
    match status_words(s.doc.edge_along(&s.model, &edge, None).0) {
        ("ok", ..) => Ok(edge),
        (word, why, _) => Err(bad(cmd, why.unwrap_or_else(|| format!("the edge is {word}")))),
    }
}

/// Refuses an indication the drawing can't write. One still waiting for a font is no refusal: the
/// sheet holds it back until the font arrives, as it does any other text.
fn check_symbol(s: &Session, record: &Drawing, indication: &Indication, cmd: &str) -> Result<()> {
    match draw_symbol(s, record, indication, None, true) {
        Ok(_) | Err((_, true)) => Ok(()),
        Err((why, false)) => Err(bad(cmd, why)),
    }
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EdgeIndicationAddParams = crate::schema::read(ADD, p)?;
    let mut d = (**s.drawing(ADD)?).clone();
    let view = request.view.resolve(s, ADD)?;
    let edge = read_edge(s, &d, view, &request.edge, ADD)?;
    check_symbol(s, &d, &request.indication, ADD)?;
    let id = d.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    let added = Arc::new(EdgeIndication { id, view, edge, along: request.along, at: request.at, indication: request.indication });
    d.edge_indications.add([added.clone()]);
    d.validate().map_err(|e| bad(ADD, e.to_string()))?;
    if request.dry_run {
        return json(EdgeIndicationResult { dry_run: true, ..reply(s, &d, id, ADD)? });
    }
    s.edit_drawing(ADD, |d| {
        d.edge_indications.add([added]);
        Ok(())
    })?;
    json(reply(s, s.drawing(ADD)?, id, ADD)?)
}

/// Puts `new` in the place of the edge indication with its id.
fn replace(d: &mut Drawing, new: EdgeIndication, cmd: &str) -> Result<()> {
    let slot = d.edge_indications.index_of(new.id).and_then(|at| d.edge_indications.get_mut(at)).ok_or_else(|| none_called(new.id, cmd))?;
    *slot = Arc::new(new);
    Ok(())
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EdgeIndicationEditParams = crate::schema::read(EDIT, p)?;
    let id = request.edge_indication.0;
    let mut d = (**s.drawing(EDIT)?).clone();
    let old = d.edge_indication(id).ok_or_else(|| none_called(id, EDIT))?.clone();
    let mut new = old.clone();
    if let Some(edge) = &request.set.edge {
        new.edge = read_edge(s, &d, old.view, edge, EDIT)?;
        new.along = None;
    }
    new.along = request.set.along.or(new.along);
    new.at = request.set.at.unwrap_or(new.at);
    let placed_only = request.set.edge.is_none() && request.set.indication.is_none();
    new.indication = request.set.indication.unwrap_or(new.indication);
    // One that a change of units left unwritable can still be moved.
    if !placed_only {
        check_symbol(s, &d, &new.indication, EDIT)?;
    }
    let changed: Vec<String> = [
        ("edge", new.edge != old.edge),
        ("along", new.along != old.along),
        ("at", new.at != old.at),
        ("indication", new.indication != old.indication),
    ]
    .into_iter()
    .filter(|(_, differs)| *differs)
    .map(|(field, _)| field.to_owned())
    .collect();
    replace(&mut d, new.clone(), EDIT)?;
    d.validate().map_err(|e| bad(EDIT, e.to_string()))?;
    if !request.dry_run && !changed.is_empty() {
        s.edit_drawing(EDIT, |d| replace(d, new, EDIT))?;
    }
    json(EdgeIndicationChange { id: ids::encode(id), changed, dry_run: request.dry_run })
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<EdgeIndicationParams>(REMOVE, p)?.edge_indication.0;
    s.edit_drawing(REMOVE, |d| {
        let at = d.edge_indications.index_of(id).ok_or_else(|| none_called(id, REMOVE))?;
        d.edge_indications.remove(at);
        Ok(())
    })?;
    json(EdgeIndicationChange { id: ids::encode(id), changed: vec!["removed".into()], dry_run: false })
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<EdgeIndicationParams>(INSPECT, p)?.edge_indication.0;
    json(reply(s, s.drawing(INSPECT)?, id, INSPECT)?)
}

fn reply(s: &Session, d: &Drawing, id: u64, cmd: &str) -> Result<EdgeIndicationResult> {
    let record = d.edge_indication(id).ok_or_else(|| none_called(id, cmd))?;
    let status = s.doc.resolve_edge_indication(&s.model, record).0;
    let found = matches!(status, Status::Ok);
    let (status, why, _) = status_words(status);
    let mut attention: Vec<String> = unsupported_view(d, record.view).into_iter().collect();
    if !found {
        attention.push(why.unwrap_or_else(|| format!("its edge is {status}")));
    }
    if let Err((why, false)) = draw_symbol(s, d, &record.indication, None, true) {
        attention.push(why);
    }
    Ok(EdgeIndicationResult {
        edge_indication: ids::encode(id),
        view: ids::encode(record.view),
        record: json(record)?,
        text: record.indication.text().ok(),
        status: status.into(),
        attention,
        dry_run: false,
    })
}

#[cfg(test)]
#[path = "drawing_edge_indication_tests.rs"]
mod tests;
