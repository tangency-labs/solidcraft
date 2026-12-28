//! `weld.export` (#24180): the design's saved welds as a list for quality assurance, CSV or JSON.
//!
//! The list holds what each weld's record holds (`solidcraft_doc::weld`), and the passes a weld
//! with no layout saved was laid in by itself as its beads were last laid (built here only for
//! such a weld whose beads' notices are not at hand): no other value is built, measured or
//! filled in. A value the record does not hold is
//! `null` in JSON and an empty cell in CSV, so it never reads as zero. The format is the one agreed
//! on the weld tracker: one JSON object a weld with its sides nested, one CSV row a side, fixed
//! column order, a new column only at the end.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::weld::{WeldExportFormat, WeldExportParams, WeldExported, WeldStatusEntry};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde::Serialize;
use serde_json::Value;
use solidcraft_doc::weld::{MAX_WELDS, TYPES, WeldRecord, WeldSpans};
use solidcraft_doc::weld_build::WeldNotice;
use std::collections::BTreeMap;

const CMD: &str = "weld.export";
const CONTRACT: TypedContract<WeldExportParams> = TypedContract::new();
/// The list's name in its JSON, so a reader knows the file.
const FORMAT: &str = "solidcraft.weld_qa";
/// Goes up when a key or column is taken away, renamed or changes its meaning; a new one leaves it.
const VERSION: u32 = 1;
/// The sizes a CSV row has a column for, in column order: lengths in millimetres, then the count.
const SIZE_COLUMNS: [&str; 13] = ["a", "z", "z1", "z2", "h", "s", "d", "w", "t", "l", "e", "c", "n"];
/// The sizes given a column after version 1's: the columns of version 1 never move, so each goes
/// after the last column of the row, in this order.
const LATER_SIZE_COLUMNS: [&str; 1] = ["h2"];

/// The NDT methods with a CSV column, in column order. The list is the export's own, not
/// `solidcraft_doc::weld::NDT_METHODS`: the columns of version 1 never move, so a method added to
/// the records later gets its column after the last one of the row, never among these.
const NDT_COLUMNS: [&str; 5] = ["VT", "PT", "MT", "UT", "RT"];

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Export Welds", crate::checked!("weld.export", export))
    .icon("weld")
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<WeldExported>)
    .params(concat!(
        "format?: csv|json (default: by the path's ending, else json); path?: the file to write (left out: the text comes back as text); ",
        "bom?: true (csv only: a UTF-8 byte order mark first, for Excel); ids?: [weld identities]; numbers?: [weld numbers]; ",
        "process?: [ISO 4063 texts as saved]; weld_type?: [types]; statuses?: [built|no_longer_fits|lost|ambiguous|failed|suppressed|converted] ",
        "(each filter given narrows the list; a weld that does not exist is refused); with_status?: true (fill status and status_reason ",
        "as weld.status gives them: each weld built on a copy of the design, which takes longer; statuses does it too) ",
        "→ {format, welds, rows? (csv), path?, text?}. Every saved weld is listed in number order, whether it builds or not: ",
        "id, number, label, weld_type, process, position, wps, execution_class, quality, ndt, filler, tail_text, root_insert, joint_length_mm, ",
        "deposited_length_mm, passes, layer_count, pass_total, status, status_reason, and for each side its size and spans. ",
        "JSON nests the sides in the weld; CSV has one row a side with the weld's values repeated. A value the record does not hold ",
        "is null in JSON and empty in CSV (execution_class where the design has none, joint_length_mm always in this version; status and status_reason ",
        "unless with_status or statuses is given). passes: as saved, else as the weld lays them by itself. Nothing is changed.",
    ))];

/// The list as its JSON file holds it.
#[derive(Serialize)]
struct List {
    format: &'static str,
    version: u32,
    units: Units,
    welds: Vec<Entry>,
}

#[derive(Serialize)]
struct Units {
    length: &'static str,
    ndt: &'static str,
}

/// One weld. Every key is always written: `None` is `null`.
#[derive(Serialize)]
struct Entry {
    id: u64,
    number: u32,
    label: Option<String>,
    weld_type: String,
    process: Option<String>,
    position: Option<String>,
    wps: Option<String>,
    /// Kept for the weldment's execution class, which no record holds yet.
    execution_class: Option<String>,
    quality: Option<String>,
    ndt: Option<Ndt>,
    filler: Option<String>,
    tail_text: Option<String>,
    /// The spacer or the consumable insert in its root, in words, with its material and dimensions.
    root_insert: Option<String>,
    /// Kept for the joint's length, which no record holds and nothing here measures.
    joint_length_mm: Option<f64>,
    /// What its sides deposit together, when each side's is known.
    deposited_length_mm: Option<f64>,
    /// Passes a layer, root first: the layout saved, else the one its beads were laid in by
    /// themselves; none when the weld has neither.
    passes: Option<Vec<u32>>,
    layer_count: Option<usize>,
    pass_total: Option<u64>,
    sides: Vec<Side>,
    /// Where the weld stands with its parts (`weld.status`), when the export was asked for it:
    /// building it takes longer.
    status: Option<String>,
    /// weld.status's `why`, for a weld that is not built.
    status_reason: Option<String>,
}

#[derive(Serialize)]
struct Ndt {
    methods: BTreeMap<String, f64>,
    note: Option<String>,
}

/// One side of a weld's joint. A weld on both sides has the same settings on each today.
#[derive(Serialize)]
struct Side {
    side: &'static str,
    size: BTreeMap<String, f64>,
    spans: Option<WeldSpans>,
    /// An intermittent weld's elements together, their count times their length; none for a
    /// continuous weld, which deposits its joint's length.
    deposited_length_mm: Option<f64>,
    /// The other side's own passes, where they are not the weld's (the arrow side's).
    #[serde(skip_serializing_if = "Option::is_none")]
    passes: Option<Vec<u32>>,
}

/// Weld `record`'s entry; `laid`: what its builder said when its beads were last laid
/// (`Session::weld_notices`), which gives the passes a weld with no layout saved
/// was laid in by itself; `status`: where it stands, when asked for; `class`: the design's
/// execution class (EN 1090-2), which every weld of it takes.
fn entry(record: &WeldRecord, laid: Option<&[WeldNotice]>, status: Option<&WeldStatusEntry>, class: Option<String>) -> Entry {
    let s = &record.settings;
    let deposited = s.spans.as_ref().map(|spans| f64::from(spans.count) * spans.length_mm);
    let side = |side| Side { side, size: s.size.clone(), spans: s.spans.clone(), deposited_length_mm: deposited, passes: None };
    let sides = match (s.both_sides, s.side.as_str()) {
        (true, _) => vec![side("arrow"), side("other")],
        (false, "other") => vec![side("other")],
        (false, _) => vec![side("arrow")],
    };
    let by_itself = || {
        laid?.iter().find_map(|n| match n {
            WeldNotice::PassLayout { layout } => Some(layout.clone()),
            _ => None,
        })
    };
    let passes = if s.passes.is_empty() { by_itself() } else { Some(s.passes.clone()) };
    Entry {
        id: record.id,
        number: record.number,
        label: record.label.clone(),
        weld_type: s.weld_type.clone(),
        process: s.process.clone(),
        position: s.position.clone(),
        wps: s.wps.clone(),
        execution_class: class,
        quality: s.quality.clone(),
        ndt: s.ndt.as_ref().map(|ndt| Ndt { methods: ndt.methods.clone(), note: ndt.note.clone() }),
        filler: s.filler.clone(),
        tail_text: s.tail_text.clone(),
        root_insert: s.root_insert_words(),
        joint_length_mm: None,
        deposited_length_mm: sides.iter().map(|side| side.deposited_length_mm).sum(),
        layer_count: passes.as_ref().map(Vec::len),
        pass_total: passes.as_ref().map(|layers| layers.iter().map(|&n| u64::from(n)).sum()),
        passes,
        sides,
        status: status.map(|status| super::drawing_view::snake_name(status.status)),
        status_reason: status.and_then(|status| status.why.clone()),
    }
}

/// Whether a weld of `s` may be laid in passes without a layout saved: a fillet or a butt weld
/// with a pass height, or a process whose single-pass limits the standard gives
/// (`solidcraft_doc::weld_passes::pass_limits`).
fn lays_passes_itself(s: &solidcraft_doc::weld::WeldSettings) -> bool {
    let fillet = s.weld_type == "fillet";
    s.passes.is_empty()
        && (fillet || s.weld_type == "butt")
        && (s.pass_height.is_some() || solidcraft_doc::weld_passes::pass_limits(s.process.as_deref(), s.position.as_deref(), fillet).is_some())
}

/// A number as the JSON writes it, so both files show the same text; empty for none.
fn number<T: Serialize>(value: Option<T>) -> String {
    match value.map(serde_json::to_value) {
        Some(Ok(number @ Value::Number(_))) => number.to_string(),
        _ => String::new(),
    }
}

/// A length of a weld in a CSV table, to 0.01 mm, as the parts report shows it: the kernel ends a joint a hair inside its face.
fn written_length(mm: Option<f64>) -> String {
    number(mm.map(|mm| (mm * 100.0).round() / 100.0))
}

fn text(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

/// The list as CSV: a header, then one row a side of each weld. Every field is quoted, and one a
/// spreadsheet would run as a formula is written as text (`solidcraft_doc::csv`).
fn csv(entries: &[Entry]) -> (String, usize) {
    let quote = solidcraft_doc::csv::quoted;
    let mut header: Vec<String> = ["id", "number", "label", "side", "side_count", "weld_type"].map(String::from).to_vec();
    header.extend(SIZE_COLUMNS.iter().map(|key| if *key == "n" { "size_n".to_string() } else { format!("size_{key}_mm") }));
    header.extend(["spans_count", "spans_length_mm", "spans_pitch_mm", "joint_length_mm", "deposited_length_mm"].map(String::from));
    header.extend(["passes", "layer_count", "pass_total", "process", "position", "wps", "execution_class", "quality"].map(String::from));
    header.extend(NDT_COLUMNS.iter().map(|method| format!("ndt_{}_percent", method.to_ascii_lowercase())));
    header.extend(["ndt_note", "filler", "tail_text", "status", "status_reason"].map(String::from));
    header.extend(LATER_SIZE_COLUMNS.iter().map(|key| format!("size_{key}_mm")));
    header.push("root_insert".into());
    let mut out = header.iter().map(|name| quote(name)).collect::<Vec<_>>().join(",");
    out.push('\n');
    let mut rows = 0;
    for weld in entries {
        for side in &weld.sides {
            let mut row = vec![
                weld.id.to_string(),
                weld.number.to_string(),
                text(&weld.label),
                side.side.to_string(),
                weld.sides.len().to_string(),
                weld.weld_type.clone(),
            ];
            row.extend(SIZE_COLUMNS.iter().map(|key| number(side.size.get(*key))));
            row.push(number(side.spans.as_ref().map(|spans| spans.count)));
            row.push(number(side.spans.as_ref().map(|spans| spans.length_mm)));
            row.push(number(side.spans.as_ref().map(|spans| spans.pitch_mm)));
            row.push(written_length(weld.joint_length_mm));
            row.push(written_length(side.deposited_length_mm));
            let passes = side.passes.as_ref().or(weld.passes.as_ref());
            row.push(passes.into_iter().flatten().map(u32::to_string).collect::<Vec<_>>().join(";"));
            row.push(number(passes.map(Vec::len)));
            row.push(number(passes.map(|layers| layers.iter().map(|&n| u64::from(n)).sum::<u64>())));
            row.extend([&weld.process, &weld.position, &weld.wps, &weld.execution_class, &weld.quality].map(text));
            row.extend(NDT_COLUMNS.iter().map(|method| number(weld.ndt.as_ref().and_then(|ndt| ndt.methods.get(*method)))));
            row.push(text(&weld.ndt.as_ref().and_then(|ndt| ndt.note.clone())));
            row.extend([&weld.filler, &weld.tail_text, &weld.status, &weld.status_reason].map(text));
            row.extend(LATER_SIZE_COLUMNS.iter().map(|key| number(side.size.get(*key))));
            row.push(text(&weld.root_insert));
            out.push_str(&row.iter().map(|field| quote(field)).collect::<Vec<_>>().join(","));
            out.push('\n');
            rows += 1;
        }
    }
    (out, rows)
}

/// The welds the request names, in number order: every saved weld, narrowed by each filter given.
fn chosen<'a>(welds: &'a [WeldRecord], request: &WeldExportParams) -> Result<Vec<&'a WeldRecord>> {
    let filters = [
        request.ids.as_ref().map(Vec::len),
        request.numbers.as_ref().map(Vec::len),
        request.process.as_ref().map(Vec::len),
        request.weld_type.as_ref().map(Vec::len),
        request.statuses.as_ref().map(Vec::len),
    ];
    if filters.into_iter().flatten().any(|n| n > MAX_WELDS) {
        return Err(bad(CMD, format!("a filter names at most {MAX_WELDS} values")));
    }
    for id in request.ids.iter().flatten() {
        if !welds.iter().any(|weld| weld.id == *id) {
            return Err(bad(CMD, format!("`ids`: no weld has the identity {id}")));
        }
    }
    for number in request.numbers.iter().flatten() {
        if !welds.iter().any(|weld| weld.number == *number) {
            return Err(bad(CMD, format!("`numbers`: there is no weld W{number}")));
        }
    }
    if let Some(unknown) = request.weld_type.iter().flatten().find(|name| !TYPES.contains(&name.as_str())) {
        return Err(bad(CMD, format!("`weld_type`: `{unknown}` is not a weld type ({})", TYPES.join(", "))));
    }
    let kept = |weld: &&WeldRecord| {
        request.ids.as_ref().is_none_or(|ids| ids.contains(&weld.id))
            && request.numbers.as_ref().is_none_or(|numbers| numbers.contains(&weld.number))
            && request.process.as_ref().is_none_or(|wanted| weld.settings.process.as_ref().is_some_and(|process| wanted.contains(process)))
            && request.weld_type.as_ref().is_none_or(|types| types.contains(&weld.settings.weld_type))
    };
    let mut chosen: Vec<&WeldRecord> = welds.iter().filter(kept).collect();
    chosen.sort_by_key(|weld| (weld.number, weld.id));
    Ok(chosen)
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let request: WeldExportParams = crate::schema::read(CMD, p)?;
    let ending = |ending: &str| request.path.as_ref().is_some_and(|path| path.to_ascii_lowercase().ends_with(ending));
    let format = match request.format {
        Some(format) => format,
        None if ending(".csv") => WeldExportFormat::Csv,
        None if ending(".json") || request.path.is_none() => WeldExportFormat::Json,
        None => return Err(bad(CMD, "`path` must end in .csv or .json, or give `format`")),
    };
    if request.bom && format != WeldExportFormat::Csv {
        return Err(bad(CMD, "`bom` is for csv only"));
    }
    let chosen = chosen(&s.doc.welds, &request)?;
    // Built only when asked for: the chosen welds, on a copy of the design.
    let statuses: Option<Vec<WeldStatusEntry>> = if request.with_status || request.statuses.is_some() {
        let mut doc = (*s.doc).clone();
        doc.welds = chosen.iter().map(|weld| (*weld).clone()).collect();
        Some(super::weld::statuses_of(s, doc, CMD)?)
    } else {
        None
    };
    let status_of = |weld: &WeldRecord| statuses.as_ref().and_then(|all| all.iter().find(|status| status.id == weld.id));
    let mut entries = Vec::new();
    let mut world = None;
    for w in chosen {
        let status = status_of(w);
        if request.statuses.as_ref().is_some_and(|wanted| !status.is_some_and(|status| wanted.contains(&status.status))) {
            continue;
        }
        let mut laid = s.weld_notices(w.id).map(|n| n.to_vec());
        // a weld just placed keeps its beads without their notices: one that may lay its passes
        // by itself is built here to read them
        if laid.is_none() && lays_passes_itself(&w.settings) {
            if world.is_none() {
                world = Some(s.world_state()?);
            }
            if let Some(state) = &world {
                let parts: Vec<(&str, &solidcraft_doc::kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
                laid = solidcraft_doc::weld_build::build_weld(&w.settings, &parts).ok().map(|built| built.notices);
            }
        }
        entries.push(entry(w, laid.as_deref(), status, s.doc.weld_execution_class.map(|c| c.name().to_owned())));
    }
    let welds = entries.len();
    let (mut text, rows) = match format {
        WeldExportFormat::Csv => {
            let (text, rows) = csv(&entries);
            (text, Some(rows))
        }
        WeldExportFormat::Json => {
            let list = List { format: FORMAT, version: VERSION, units: Units { length: "mm", ndt: "percent" }, welds: entries };
            (serde_json::to_string_pretty(&list).map_err(|e| bad(CMD, e.to_string()))?, None)
        }
    };
    if request.bom {
        text.insert(0, '\u{feff}');
    }
    let mut reply = WeldExported { format, welds, rows, path: None, text: None, param_warnings: Vec::new() };
    match request.path {
        Some(path) => {
            // Checked just before writing, then written whole or not at all: a failed write
            // leaves the list that was there, as the sheet export does.
            solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(e.to_string()))?;
            solidcraft_io::write_atomic(std::path::Path::new(&path), text.as_bytes(), false)
                .map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            reply.path = Some(path);
        }
        None => reply.text = Some(text),
    }
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

#[cfg(test)]
#[path = "weld_export_tests.rs"]
mod tests;
