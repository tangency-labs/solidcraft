//! `drawing.weld.add`, `.edit`, `.delete` and `.inspect` (W50, #24180, RFC 0025 4.6): a model
//! weld's own symbol on a saved view of the open drawing, its arrow on the weld's joint as the view
//! shows it. The drawing saves only where the symbol sits ([`WeldSymbol`]); what it says is read
//! from the weld each time, in the standard the drawing's drafting profile draws, with its arrow and
//! other sides as the view sees the joint.
//!
//! Adding a symbol, or moving its arrow along its joint, where the view hides the joint is refused
//! (ISO 2553:2019 4.6.1: the arrow points at the joint as drawn). One whose joint goes hidden or is
//! lost later keeps its symbol with no leader, and inspect says why. Adding and editing are one undo
//! step of the drawing each.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::weld_symbol::{Reading, WeldSymbol, convention};
use solidcraft_doc::drawing::{Drawing, OnSheet};
use solidcraft_doc::ids;
use solidcraft_feature_weld::symbol_drawing::Convention;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_weld::{AddParams, DeleteResult, EditParams, EditResult, SymbolParams, WeldSymbolResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.weld.add";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const DELETE: &str = "drawing.weld.delete";
const EDIT: &str = "drawing.weld.edit";
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const INSPECT: &str = "drawing.weld.inspect";
const SYMBOL_CONTRACT: TypedContract<SymbolParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Weld Symbol", crate::checked!("drawing.weld.add", add))
        .begins_edit()
        .icon("new")
        .in_drawing()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<WeldSymbolResult>)
        .params(
            "view: a saved view's id; weld: the weld it shows, by the identity weld.create returned; at: [x, y], its elbow (where its \
             reference line starts) on paper in mm from the view's centre; along?: where on the weld's joint its arrow lands, 0 (its \
             start) to 1, default its middle → what drawing.weld.inspect answers for it. The symbol is the weld's own, drawn in the \
             standard the drawing's drafting profile draws (ISO 2553, or AWS A2.4 on asme_y14_5), its arrow and other sides as the view \
             sees the joint. Refused where the view hides the joint there, or doesn't draw it. One undo step.",
        ),
    CommandSpec::new(DELETE, "Delete Weld Symbol", crate::checked!("drawing.weld.delete", delete))
        .begins_edit()
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&SYMBOL_CONTRACT)
        .output(output_schema_for::<DeleteResult>)
        .params("symbol: its id → {symbol}. Its weld stays in the model. One undo step; no model is evaluated."),
    CommandSpec::new(EDIT, "Edit Weld Symbol", crate::checked!("drawing.weld.edit", edit))
        .begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditResult>)
        .params(
            "symbol: its id; set: {at?: [x, y], along?: 0..1 or null for the joint's middle} → {symbol, changed: [fields]}. The weld it \
             shows stays: to show another, add a new one. Moving its arrow to where the view hides the joint is refused. One undo \
             step, none when nothing changes.",
        ),
    CommandSpec::new(INSPECT, "Inspect Weld Symbol", crate::checked!("drawing.weld.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .read_only()
        .contract(&SYMBOL_CONTRACT)
        .output(output_schema_for::<WeldSymbolResult>)
        .params(
            "symbol: its id → {symbol, view, weld, record: as saved, status: ok, hidden, joint_lost, no_symbol or no_weld, why?, name?: \
             its weld's name, drawn_to?: iso2553_2019_a, iso2553_2019_b or aws_a2_4_2020, point?: where its arrow lands on the joint in \
             the design's frame, arrow?: where its leader's arrowhead is drawn on paper from the view's centre, warnings?: such as its \
             weld saved to another standard than its drawing draws, or why an ok one's leader can't be drawn}. Read-only.",
        ),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    let mut candidate = (**s.drawing(ADD)?).clone();
    let view = request.view.0;
    candidate.view(view).ok_or_else(|| bad(ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    let id = candidate.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    let symbol = WeldSymbol { id, view, weld: request.weld, at: request.at, along: request.along };
    candidate.weld_symbols.add([Arc::new(symbol.clone())]);
    candidate.validate().map_err(|e| bad(ADD, e.to_string()))?;
    check_arrow(s, &candidate, id, ADD)?;
    s.edit_drawing(ADD, |d| {
        d.weld_symbols.add([Arc::new(symbol)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SymbolParams = crate::schema::read(DELETE, p)?;
    let id = request.symbol.0;
    s.edit_drawing(DELETE, |d| {
        d.weld_symbols.by_id(id).ok_or_else(|| unknown(DELETE, id))?;
        d.remove_objects(&OnSheet { weld_symbols: vec![id], ..Default::default() });
        Ok(())
    })?;
    serde_json::to_value(DeleteResult { symbol: ids::encode(id) }).map_err(|e| EngineError::Other(e.to_string()))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.symbol.0;
    let mut candidate = (**s.drawing(EDIT)?).clone();
    let at = candidate.weld_symbols.index_of(id).ok_or_else(|| unknown(EDIT, id))?;
    let Some(symbol) = candidate.weld_symbols.get_mut(at).map(Arc::make_mut) else { return Err(unknown(EDIT, id)) };
    let mut changed = Vec::new();
    if let Some(place) = request.set.at.filter(|place| *place != symbol.at) {
        symbol.at = place;
        changed.push("at".to_string());
    }
    if let Some(along) = request.set.along.filter(|along| *along != symbol.along) {
        symbol.along = along;
        changed.push("along".to_string());
    }
    let edited = symbol.clone();
    if !changed.is_empty() {
        candidate.validate().map_err(|e| bad(EDIT, e.to_string()))?;
        // Its arrow moves along its joint: as where it is added, it must land where the view shows it.
        if changed.iter().any(|field| field == "along") {
            check_arrow(s, &candidate, id, EDIT)?;
        }
        s.edit_drawing(EDIT, |d| {
            let at = d.weld_symbols.index_of(id).ok_or_else(|| unknown(EDIT, id))?;
            if let Some(symbol) = d.weld_symbols.get_mut(at) {
                *symbol = Arc::new(edited);
            }
            Ok(())
        })?;
    }
    let reply = EditResult { symbol: ids::encode(id), changed, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SymbolParams = crate::schema::read(INSPECT, p)?;
    answer(s, INSPECT, request.symbol.0)
}

/// Refuses weld symbol `id` of `candidate` unless its arrow lands where its view shows its joint,
/// with the sheet's own words for why not.
fn check_arrow(s: &Session, candidate: &Drawing, id: u64, cmd: &str) -> Result<()> {
    match crate::drawing_scene::weld_symbol_now(s, candidate, id) {
        Some((Some(_), _, _)) => Ok(()),
        Some((None, _, Some(why))) => Err(bad(cmd, format!("its arrow can't point at the weld here: {why}"))),
        Some((None, _, None)) | None => Err(bad(cmd, "its view draws nothing for its arrow to point at")),
    }
}

fn unknown(cmd: &str, id: u64) -> EngineError {
    bad(cmd, format!("the drawing has no weld symbol {}", ids::encode(id)))
}

/// Weld symbol `id` of the open drawing as the model has it now.
fn answer(s: &Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let symbol = d.weld_symbols.by_id(id).ok_or_else(|| unknown(cmd, id))?;
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_sessions_on(d, &[(id, symbol.view)], crate::drawing_scene::read_weld_symbols)
        .map_err(|e| bad(cmd, e.to_string()))?;
    let reading = read.into_iter().next().ok_or_else(|| bad(cmd, format!("weld symbol {} wasn't read", ids::encode(id))))?;
    let (lands, arrow, why) = crate::drawing_scene::weld_symbol_now(s, d, id).unwrap_or((None, None, reading.why()));
    let profile = d.drafting_profile();
    let (status, name, drawn_to, point, mut warnings) = match &reading {
        Reading::Found { symbol: weld, name, standard, tie } => {
            let drawn = convention(profile, standard, weld.arrow_side.is_none() && weld.other_side.is_some());
            let status = if lands.is_some() { "ok" } else { "hidden" };
            (status, Some(name.clone()), Some(drawn), Some(tie.at(symbol.along.unwrap_or(0.5))), standard_warning(standard, drawn))
        }
        Reading::JointLost { symbol: weld, name, standard } => {
            let drawn = convention(profile, standard, weld.arrow_side.is_none() && weld.other_side.is_some());
            ("joint_lost", Some(name.clone()), Some(drawn), None, standard_warning(standard, drawn))
        }
        Reading::NoSymbol { name } => ("no_symbol", Some(name.clone()), None, None, Vec::new()),
        Reading::NoWeld => ("no_weld", None, None, None, Vec::new()),
    };
    if status == "ok"
        && let Some(why) = &why
    {
        warnings.push(why.clone());
    }
    let reply = WeldSymbolResult {
        symbol: ids::encode(id),
        view: ids::encode(symbol.view),
        weld: symbol.weld,
        record: serde_json::to_value(symbol).map_err(|e| EngineError::Other(e.to_string()))?,
        status: status.to_string(),
        why: if status == "ok" { None } else { why },
        name,
        drawn_to: drawn_to.map(|c| standard_word(c).to_string()),
        point,
        arrow: arrow.map(|a| [a.x, a.y]),
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A weld standard's name, as a weld's `symbol_standard` names it.
fn standard_word(convention: Convention) -> &'static str {
    match convention {
        Convention::Iso2553_2019A { .. } => "iso2553_2019_a",
        Convention::Iso2553_2019B => "iso2553_2019_b",
        Convention::AwsA2_4_2020 => "aws_a2_4_2020",
    }
}

/// When a weld saved to `standard` is drawn to another, `drawn`, by its drawing's profile: a
/// warning, never a refusal (RFC 0025 4.6).
fn standard_warning(standard: &str, drawn: Convention) -> Vec<String> {
    let word = standard_word(drawn);
    if standard == word {
        return Vec::new();
    }
    vec![format!("its weld is saved to {standard}, and its drawing's drafting profile draws it to {word}")]
}

#[cfg(test)]
#[path = "drawing_weld_tests.rs"]
mod tests;
