//! `weld.import_points` (#24180): resistance spot-weld points from a CSV file, one weld a row.
//!
//! The file is read and checked by `solidcraft_doc::weld_import`, each row is placed and built
//! once by `solidcraft_doc::weld_import_place` with the Weld command's own builder, and only then
//! is anything saved: every row, or with `partial` the rows that fit, in one undo step. A row is
//! never moved, merged or skipped without being reported, and no diameter is assumed.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::weld_import::{WeldImportCoordinates, WeldImportFailedRow, WeldImportPointsParams, WeldImportedPoint, WeldPointsImported};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::weld::{WeldRecord, next_number};
use solidcraft_doc::weld_import::{RowError, read_points};
use solidcraft_doc::weld_import_place::{DUPLICATE_DISTANCE, Options, place};

const CMD: &str = "weld.import_points";
const CONTRACT: TypedContract<WeldImportPointsParams> = TypedContract::new();
/// The largest file read, in bytes.
const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
/// The most failing rows an error lists; the rest are counted.
const LISTED: usize = 100;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Import Weld Points", crate::checked!("weld.import_points", import_points))
    .icon("import")
    .contract(&CONTRACT)
    .output(output_schema_for::<WeldPointsImported>)
    .params(concat!(
        "text?|path?: the CSV (header row; columns by name: x_mm, y_mm, z_mm, diameter_mm, and optionally external_id, top_sheet, sheets separated by `;`); ",
        "coordinates: top_face (required: each point lies on the outer face of its top sheet, design coordinates, mm); ",
        "duplicate_distance?: mm (default 0.05); partial?: bool (default false: one failing row imports nothing); ",
        "system?: the system the ids belong to → imported: [{row, external_id?, id, number}], failed: [{row, field?, reason}]; ",
        "one resistance spot weld (process 21) a row, each built once before anything is saved, one undo step"
    ))];

/// Nothing was imported: the rows' problems, the first [`LISTED`] of them.
fn refused(errors: &[RowError]) -> EngineError {
    let mut lines: Vec<String> = errors.iter().take(LISTED).map(ToString::to_string).collect();
    if errors.len() > LISTED {
        lines.push(format!("and {} more", errors.len() - LISTED));
    }
    let count = if errors.len() == 1 { "1 problem".to_string() } else { format!("{} problems", errors.len()) };
    bad(CMD, format!("nothing was imported, {count}:\n{}", lines.join("\n")))
}

fn import_points(s: &mut Session, p: &Value) -> Result<Value> {
    let params: WeldImportPointsParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let WeldImportCoordinates::TopFace = params.coordinates;
    let bytes = match (params.text, params.path) {
        (Some(text), None) => text.into_bytes(),
        (None, Some(path)) => solidcraft_io::vfs::read(&path, MAX_FILE_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
        _ => return Err(bad(CMD, "give `text` or `path`, one of them")),
    };
    let rows = read_points(&bytes).map_err(|errors| refused(&errors))?;
    let options = Options { duplicate_distance: params.duplicate_distance.unwrap_or(DUPLICATE_DISTANCE), system: params.system };
    let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
    // The parts are the design's bodies: a weld's own beads, laid on the model after every feature
    // under their weld's identity, are not sheets a spot can lie on or go through. This filter goes
    // once beads are display only again and no longer bodies of the model (#24180 W77).
    let parts: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().filter(|body| !s.doc.welds.iter().any(|weld| weld.id == body.feature)).collect();
    let mut placement = place(&rows, &parts, &s.doc.welds, &options).map_err(|e| refused(&[e]))?;
    if placement.placed.is_empty() || (!placement.failed.is_empty() && !params.partial.unwrap_or(false)) {
        return Err(refused(&placement.failed));
    }
    // Imported welds take the design's standard when it names one (W42), like weld.create: the
    // drawing never mixes standards (#29347).
    if let Some(standard) = &s.doc.weld_standard {
        for placed in &mut placement.placed {
            placed.settings.symbol_standard = standard.clone();
        }
    }
    // Every number and identity is found before the design is touched, so a refusal leaves it as it was.
    let mut welds = s.doc.welds.clone();
    let first = s.doc.next_item_id()?;
    let count = u64::try_from(placement.placed.len()).map_err(|e| bad(CMD, e.to_string()))?;
    if first.saturating_add(count).saturating_sub(1) > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(CMD, "too many document identities"));
    }
    let mut numbers = Vec::with_capacity(placement.placed.len());
    for placed in &placement.placed {
        let number = next_number(&welds).ok_or_else(|| bad(CMD, "too many weld numbers"))?;
        let symbol = placed.settings.symbol().ok();
        welds.push(WeldRecord { id: 0, number, label: None, settings: placed.settings.clone(), symbol, symbol_place: None });
        numbers.push(number);
    }
    let mut imported = Vec::with_capacity(placement.placed.len());
    let kept = s.doc.welds.len();
    for ((placed, number), mut record) in placement.placed.iter().zip(numbers).zip(welds.into_iter().skip(kept)) {
        let id = s.doc_mut().allocate_id()?;
        record.id = id;
        s.doc_mut().welds.push(record);
        imported.push(WeldImportedPoint { row: placed.row, external_id: placed.external_id.clone(), id, number: format!("W{number}") });
    }
    let failed = placement.failed.into_iter().map(|e| WeldImportFailedRow { row: e.row, field: e.field, reason: e.reason }).collect();
    serde_json::to_value(WeldPointsImported { imported, failed, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

#[cfg(test)]
#[path = "weld_import_tests.rs"]
mod tests;
