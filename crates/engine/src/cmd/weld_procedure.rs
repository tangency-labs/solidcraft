//! `weld.procedure.*` (#24180 W38): the design's own copies of the welding procedures its welds name
//! by their `wps`. A procedure that changes changes no weld: its welds are told as different until it
//! is applied again.
use super::CommandSpec;
use super::weld::{named_welds, symbol_after};
use crate::params::bad;
use crate::schema::weld_cover::{WeldCoverCheckParams, WeldCoverChecked};
use crate::schema::weld_procedure::{
    WeldOfProcedure, WeldProcedureApplied, WeldProcedureApplyParams, WeldProcedureDeleteParams, WeldProcedureDeleted, WeldProcedureEntry,
    WeldProcedureListParams, WeldProcedureSaved, WeldProcedureSetParams, WeldProcedures,
};
use crate::schema::{TypedContract, output_schema_for, read};
use crate::{Result, Session};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use solidcraft_doc::Document;
use solidcraft_doc::weld_procedure::{KeptProcedure, MAX_PROCEDURES, WeldProcedure, origin_valid};

const SET: TypedContract<WeldProcedureSetParams> = TypedContract::new();
const DELETE: TypedContract<WeldProcedureDeleteParams> = TypedContract::new();
const LIST: TypedContract<WeldProcedureListParams> = TypedContract::new();
const APPLY: TypedContract<WeldProcedureApplyParams> = TypedContract::new();
const CHECK: TypedContract<WeldCoverCheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.procedure.set", "Set Weld Procedure", crate::checked!("weld.procedure.set", set))
        .icon("weld")
        .doc_only()
        .contract(&SET)
        .output(output_schema_for::<WeldProcedureSaved>)
        .params(concat!(
            "procedure: {number (a weld's wps), manufacturer?, wpqr?, preliminary?: bool, cover?: {processes?: [ISO 4063], weld_kinds?, ",
            "positions?: [PA..PK], materials?: [names], material_group?, thickness_mm?, outside_diameter_mm?: {min?, max?}}, ",
            "filler?: {designation, form?: rod|wire|covered_electrode, product?, diameter_mm?, handling?, density?}, backing?, back_gouging?, ",
            "preparation?, shielding_gas?, backing_gas?, preheat?, interpass?, preheat_maintenance?, postheat?, pwht?, ",
            "runs?: [{run?, process?, filler_size?, current?, voltage?, polarity?, wire_feed?, travel_speed?, heat_input?, transfer_mode?, ",
            "tungsten?}], quality?, note?}; origin?: the mark of the library copy it is, as the Weld panel sends it → ",
            "number, replaced, welds: [{id, name, differs: [settings]}]. Entered in the design as given, ",
            "in place of the one of its number; no weld is changed: the ones that name it are listed with the settings in which they differ"
        )),
    CommandSpec::new("weld.procedure.delete", "Delete Weld Procedure", crate::checked!("weld.procedure.delete", delete))
        .icon("delete")
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<WeldProcedureDeleted>)
        .params("number: the procedure's → deleted. The welds that name it keep their wps and settings"),
    CommandSpec::new("weld.procedure.list", "List Weld Procedures", crate::checked!("weld.procedure.list", list))
        .icon("weld")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&LIST)
        .output(output_schema_for::<WeldProcedures>)
        .params("→ procedures: [{procedure, welds: [{id, name, differs: [settings]}]}], the design's, each with the welds that name it"),
    CommandSpec::new("weld.procedure.apply", "Apply Weld Procedure", crate::checked!("weld.procedure.apply", apply))
        .icon("weld")
        .contract(&APPLY)
        .output(output_schema_for::<WeldProcedureApplied>)
        .params(concat!(
            "number: a procedure of the design; ids?: welds (left out: every weld that names it) → number, applied: ids. Each weld takes ",
            "its wps, process, filler, density, treatment and quality where the procedure gives them, and its position where it has just ",
            "one; a weld in one of its processes keeps it, another takes the first. One undo step, all or none"
        )),
    CommandSpec::new("weld.procedure.check", "Check Against Weld Procedures", crate::checked!("weld.procedure.check", check))
        .icon("weld")
        .noundo()
        .read_only()
        .contract(&CHECK)
        .output(output_schema_for::<WeldCoverChecked>)
        .params(concat!(
            "ids?: welds (left out: all); number?: one of the design's procedures (left out: all) → welds: [{id, name, procedures: [{number, ",
            "preliminary, fit: fits|not_checked|outside, points: [{on, clause, fit, found}]}]}], the best first. Each weld's process, type, ",
            "position, and its parts' materials, thicknesses and pipe diameters against the cover as it was typed; nothing is changed"
        )),
];

/// `given`, read by its contract, as the record that is kept.
pub(super) fn record<T: Serialize, U: DeserializeOwned>(cmd: &str, given: &T) -> Result<U> {
    serde_json::to_value(given).and_then(serde_json::from_value).map_err(|e| bad(cmd, e.to_string()))
}

/// A reply as JSON.
pub(super) fn reply<T: Serialize>(cmd: &str, reply: &T) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The welds of `doc` that name `own`, and where each differs from it.
fn welds_of(doc: &Document, own: &KeptProcedure) -> Vec<WeldOfProcedure> {
    let naming = doc.welds.iter().filter(|w| w.settings.wps.as_ref() == Some(&own.procedure.number));
    naming.map(|w| WeldOfProcedure { id: w.id, name: w.name(), differs: own.differs(&w.settings).into_iter().map(str::to_owned).collect() }).collect()
}

/// The design's procedure of this number.
fn found(s: &Session, cmd: &str, number: &str) -> Result<WeldProcedure> {
    let own = s.doc.weld_procedures.iter().find(|own| own.procedure.number == number);
    own.map(|own| own.procedure.clone()).ok_or_else(|| bad(cmd, format!("the design has no weld procedure `{number}`")))
}

/// The copy of `procedure` that `doc` would hold, and where the one of its number is now. `origin`: the
/// mark of the library it is taken from; without one a copy that stays the same keeps its own.
pub(super) fn kept(doc: &Document, procedure: &WeldProcedure, origin: Option<String>) -> (Option<usize>, KeptProcedure) {
    let at = doc.weld_procedures.iter().position(|own| own.procedure.number == procedure.number);
    let mut own = match at {
        Some(at) => doc.weld_procedures[at].replaced_by(procedure.clone(), doc.welds.iter().map(|w| &w.settings)),
        None => KeptProcedure { procedure: procedure.clone(), ..Default::default() },
    };
    if origin.is_some() {
        own.origin = origin;
    }
    (at, own)
}

/// `own` saved in the design, in place of the one `at`. The same again changes nothing (no undo step).
fn save(s: &mut Session, cmd: &str, at: Option<usize>, own: KeptProcedure) -> Result<()> {
    match at {
        Some(at) if s.doc.weld_procedures[at] == own => {}
        Some(at) => s.doc_mut().weld_procedures[at] = own,
        None if s.doc.weld_procedures.len() >= MAX_PROCEDURES => {
            return Err(bad(cmd, format!("a design holds at most {MAX_PROCEDURES} weld procedures")));
        }
        None => s.doc_mut().weld_procedures.push(own),
    }
    Ok(())
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.procedure.set";
    let params: WeldProcedureSetParams = read(CMD, p)?;
    let procedure: WeldProcedure = record(CMD, &params.procedure)?;
    procedure.validate().map_err(|why| bad(CMD, why))?;
    if params.origin.as_deref().is_some_and(|origin| !origin_valid(origin)) {
        return Err(bad(CMD, "origin must be a weld library's mark: 32 hexadecimal digits"));
    }
    let (at, own) = kept(&s.doc, &procedure, params.origin);
    let welds = welds_of(&s.doc, &own);
    save(s, CMD, at, own)?;
    reply(CMD, &WeldProcedureSaved { number: procedure.number, replaced: at.is_some(), welds, param_warnings: Vec::new() })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.procedure.delete";
    let params: WeldProcedureDeleteParams = read(CMD, p)?;
    let number = found(s, CMD, &params.number)?.number;
    s.doc_mut().weld_procedures.retain(|own| own.procedure.number != number);
    reply(CMD, &WeldProcedureDeleted { deleted: number, param_warnings: Vec::new() })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.procedure.list";
    let WeldProcedureListParams {} = read(CMD, p)?;
    let entry = |own: &KeptProcedure| WeldProcedureEntry { procedure: own.procedure.clone(), welds: welds_of(&s.doc, own) };
    let procedures = s.doc.weld_procedures.iter().map(entry).collect();
    reply(CMD, &WeldProcedures { procedures, param_warnings: Vec::new() })
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.procedure.check";
    let params: WeldCoverCheckParams = read(CMD, p)?;
    let procedures = s.doc.weld_procedures.iter().map(|own| own.procedure.clone()).collect();
    super::weld_cover::check(s, CMD, params, procedures, "the design")
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.procedure.apply";
    let params: WeldProcedureApplyParams = read(CMD, p)?;
    let procedure = found(s, CMD, &params.number)?;
    apply_to(s, CMD, &procedure, None, params.ids)
}

/// `procedure`, of a library that marks it `origin`, saved in the design and given to the welds `ids`, or to every weld that names it. Every
/// weld is checked first, as weld.edit checks it: all of them change or none.
pub(super) fn apply_to(s: &mut Session, cmd: &str, procedure: &WeldProcedure, origin: Option<String>, ids: Option<Vec<u64>>) -> Result<Value> {
    let (place, own) = kept(&s.doc, procedure, origin);
    let ids = ids.unwrap_or_else(|| welds_of(&s.doc, &own).into_iter().map(|w| w.id).collect());
    if ids.is_empty() {
        return Err(bad(cmd, format!("no weld names `{}`: give the welds in `ids`", procedure.number)));
    }
    let ids = named_welds(s, cmd, ids)?;
    let mut changed = Vec::new();
    for (at, weld) in s.doc.welds.iter().enumerate().filter(|(_, w)| ids.contains(&w.id)) {
        let mut before = weld.settings.clone();
        KeptProcedure::split_legacy_preheat_from(&s.doc.weld_procedures, std::iter::empty(), &own, &mut before);
        let settings = own.applied(&before);
        settings.as_known().validate().map_err(|why| bad(cmd, format!("{}: {why}", weld.name())))?;
        if settings != weld.settings {
            let symbol = symbol_after(weld, &settings);
            changed.push((at, settings, symbol));
        }
    }
    save(s, cmd, place, own)?;
    if !changed.is_empty() {
        let doc = s.doc_mut();
        for (at, settings, symbol) in changed {
            (doc.welds[at].settings, doc.welds[at].symbol) = (settings, symbol);
        }
    }
    reply(cmd, &WeldProcedureApplied { number: procedure.number.clone(), applied: ids, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "weld_procedure_tests.rs"]
mod tests;
