//! `weld.import_points` (#24180): resistance spot-weld points from a CSV file, one weld a row.
//!
//! The file is read and checked by `solidcraft_doc::weld_import`, each row is placed and built
//! once by `solidcraft_doc::weld_import_place` with the Weld command's own builder, and only then
//! is anything saved: every row, or with `partial` the rows that fit, in one undo step. A row is
//! never moved, merged or skipped without being reported, and no diameter is assumed.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::weld_import::{
    WeldImportCoordinates, WeldImportDuplicates, WeldImportFailedRow, WeldImportMissing, WeldImportPointsParams, WeldImportSkippedRow,
    WeldImportedPoint, WeldPointsImported,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::weld::{WeldRecord, next_number};
use solidcraft_doc::weld_import::{RowError, read_points};
use solidcraft_doc::weld_import_place::{Coordinates, DUPLICATE_DISTANCE, Duplicates, Options, Placed, place};
use solidcraft_doc::{BrowserEntry, BrowserGroup};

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
        "coordinates: top_face|interface (required; design coordinates, mm. top_face: each point lies on the outer face of its top sheet; ",
        "interface: between the top sheet, which every row must name, and a sheet under it: the point is moved to the outer face); ",
        "duplicate_distance?: mm (default 0.05); ",
        "duplicates?: refuse|skip|update, a row whose spot the design has (default refuse; update: the weld with the row's id takes its point, sheets and diameter); partial?: bool (default false: one failing row imports nothing); ",
        "group?: name of the Welds folder's group the new welds go in, made when there is none; ",
        "system?: the system the ids belong to → imported: [{row, external_id?, id, number, moved?: mm}], updated?: the same, skipped?: [{row, external_id?, id, number, reason}], missing?: [{external_id, id, number}] the design's ids the file has no row for (with skip or update), group?: id, failed: [{row, field?, reason}] (a weld the design had is told with its label too, where it has one); ",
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
    let coordinates = match params.coordinates {
        WeldImportCoordinates::TopFace => Coordinates::TopFace,
        WeldImportCoordinates::Interface => Coordinates::Interface,
    };
    let group = params.group.map(|name| name.trim().to_string());
    // the limit of browser.group
    if group.as_ref().is_some_and(|name| name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control)) {
        return Err(bad(CMD, "`group` must be a name of 1 to 128 characters"));
    }
    let bytes = match (params.text, params.path) {
        (Some(text), None) => text.into_bytes(),
        (None, Some(path)) => solidcraft_io::vfs::read(&path, MAX_FILE_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
        _ => return Err(bad(CMD, "give `text` or `path`, one of them")),
    };
    let rows = read_points(&bytes).map_err(|errors| refused(&errors))?;
    let duplicates = match params.duplicates.unwrap_or_default() {
        WeldImportDuplicates::Refuse => Duplicates::Refuse,
        WeldImportDuplicates::Skip => Duplicates::Skip,
        WeldImportDuplicates::Update => Duplicates::Update,
    };
    let options =
        Options { duplicate_distance: params.duplicate_distance.unwrap_or(DUPLICATE_DISTANCE), system: params.system, duplicates, coordinates };
    let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
    // The parts are the design's bodies; weld beads are display only and not among them (#24180 W77).
    let parts: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().collect();
    let mut placement = place(&rows, &parts, &s.doc.welds, &options).map_err(|e| refused(&[e]))?;
    if (placement.placed.is_empty() && placement.skipped.is_empty()) || (!placement.failed.is_empty() && !params.partial.unwrap_or(false)) {
        return Err(refused(&placement.failed));
    }
    // Imported welds take the design's standard when it names one (W42), like weld.create: the
    // drawing never mixes standards (#29347).
    if let Some(standard) = &s.doc.weld_standard {
        for placed in &mut placement.placed {
            placed.settings.symbol_standard = standard.clone();
        }
    }
    let (updates, placed): (Vec<Placed>, Vec<Placed>) = placement.placed.into_iter().partition(|p| p.updates.is_some());
    // Every number and identity is found before the design is touched, so a refusal leaves it as it was.
    let mut welds = s.doc.welds.clone();
    let first = s.doc.next_item_id()?;
    let count = u64::try_from(placed.len().saturating_add(usize::from(group.is_some()))).map_err(|e| bad(CMD, e.to_string()))?;
    if first.saturating_add(count).saturating_sub(1) > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(CMD, "too many document identities"));
    }
    let mut numbers = Vec::with_capacity(placed.len());
    for placed in &placed {
        let number = next_number(&welds).ok_or_else(|| bad(CMD, "too many weld numbers"))?;
        let symbol = placed.settings.symbol().ok();
        welds.push(WeldRecord {
            id: 0,
            number,
            label: None,
            settings: placed.settings.clone(),
            symbol,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
            review: None,
            tests: Vec::new(),
        });
        numbers.push(number);
    }
    let skipped = placement
        .skipped
        .into_iter()
        .map(|row| {
            let weld = &s.doc.welds[row.weld];
            WeldImportSkippedRow {
                row: row.row,
                external_id: row.external_id,
                id: weld.id,
                number: format!("W{}", weld.number),
                label: weld.label.clone(),
                reason: row.reason,
            }
        })
        .collect();
    let missing = placement
        .missing
        .into_iter()
        .map(|gone| {
            let weld = &s.doc.welds[gone.weld];
            WeldImportMissing { external_id: gone.external_id, id: weld.id, number: format!("W{}", weld.number), label: weld.label.clone() }
        })
        .collect();
    let mut updated = Vec::with_capacity(updates.len());
    for (weld, placed) in updates.into_iter().filter_map(|p| p.updates.map(|weld| (weld, p))) {
        let record = &s.doc.welds[weld];
        updated.push(WeldImportedPoint {
            row: placed.row,
            external_id: placed.external_id,
            id: record.id,
            number: format!("W{}", record.number),
            moved: placed.moved,
        });
        // a weld the file has as it is stays untouched, so a file that changes nothing is no undo step
        if record.settings == placed.settings {
            continue;
        }
        // as weld.edit: a symbol built from the weld's settings follows them, one given its own stays
        let built = record.symbol.is_some() && record.symbol == record.settings.as_known().symbol().ok();
        let symbol = if built { placed.settings.as_known().symbol().ok() } else { record.symbol.clone() };
        let record = &mut s.doc_mut().welds[weld];
        (record.settings, record.symbol) = (placed.settings, symbol);
    }
    let labels: std::collections::HashMap<u64, String> = s.doc.welds.iter().filter_map(|w| Some((w.id, w.label.clone()?))).collect();
    let updated = updated
        .into_iter()
        .map(|point: WeldImportedPoint| crate::schema::weld_import::WeldImportUpdated { label: labels.get(&point.id).cloned(), point })
        .collect();
    let mut imported = Vec::with_capacity(placed.len());
    let kept = s.doc.welds.len();
    for ((placed, number), mut record) in placed.iter().zip(numbers).zip(welds.into_iter().skip(kept)) {
        let id = s.doc_mut().allocate_id()?;
        record.id = id;
        s.doc_mut().welds.push(record);
        imported.push(WeldImportedPoint {
            row: placed.row,
            external_id: placed.external_id.clone(),
            id,
            number: format!("W{number}"),
            moved: placed.moved,
        });
    }
    let group = match group {
        Some(name) if !imported.is_empty() => Some(grouped(s, name, &imported)?),
        _ => None,
    };
    let failed = placement.failed.into_iter().map(|e| WeldImportFailedRow { row: e.row, field: e.field, reason: e.reason }).collect();
    serde_json::to_value(WeldPointsImported { imported, updated, skipped, missing, group, failed, param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}

/// Put the new `welds` in the Welds folder's group called `name`: the one there is, else a new one.
fn grouped(s: &mut Session, name: String, welds: &[WeldImportedPoint]) -> Result<ObjectId> {
    let items = welds.iter().map(|weld| BrowserEntry::item(&weld.id.to_string()));
    let d = s.doc_mut();
    if let Some(group) = d.browser_groups.iter_mut().find(|g| g.folder == "welds" && g.name == name) {
        group.items.extend(items);
        return Ok(group.id);
    }
    let id = d.new_object_id()?;
    d.browser_groups.push(BrowserGroup { id, name, component: 0, folder: "welds".into(), parent: None, items: items.collect() });
    Ok(id)
}

#[cfg(test)]
#[path = "weld_import_tests.rs"]
mod tests;
