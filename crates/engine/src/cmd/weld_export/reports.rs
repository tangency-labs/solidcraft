//! The reports of `weld.export` beside its QA list: an inspection sheet, one row a weld, and what each
//! filler lays (W57), how much of the welds of each WPS is to be tested (W71), and the weld table (W56).
use super::{CMD, Entry, NDT_COLUMNS, Ndt, Side, Units, number, runs_text, text, written_length};
use crate::Result;
use crate::params::bad;
use crate::schema::weld::WeldExportFormat;
use serde::Serialize;
use solidcraft_doc::bom::{Mass, Tree};
use solidcraft_doc::weld::{ExecutionClass, WeldRecord, WeldTest};
use solidcraft_doc::weld_build::flat_plate::flat_thickness;
use solidcraft_doc::{Document, ModelBody, ModelState};
use solidcraft_feature_weld::weld_ndt::LEAST_LENGTH;
use std::collections::{BTreeMap, BTreeSet};

/// As the QA list's: goes up when a key or column is taken away, renamed or changes its meaning.
const VERSION: u32 = 1;

/// What is filled in by hand at the weld, a column each: the items of a visual test's record (BS EN ISO 17637:2011 clause
/// 5, its letters below) that the design does not hold, but for the results entered on the weld ([`record_of`]). Nothing
/// written here comes back into the design.
const BY_HAND: [&str; 10] = [
    "component_manufacturer", // a)
    "testing_body",           // b)
    "joint_type",             // e)
    "imperfections",          // i)
    "imperfection_location",  // i)
    "extent_tested",          // j)
    "test_devices",           // k)
    "result",                 // l)
    "tester",                 // m)
    "test_date",              // m)
];

#[derive(Serialize)]
struct Sheet {
    format: &'static str,
    version: u32,
    /// The design the welds are of (clause 5 c).
    design: String,
    units: Units,
    welds: Vec<Inspected>,
}

/// One weld to inspect: what is planned for it, and its test record to fill in.
#[derive(Serialize)]
struct Inspected {
    id: u64,
    number: u32,
    label: Option<String>,
    weld_type: String,
    /// Its sizes to measure, as the QA list has them.
    sides: Vec<Side>,
    /// The acceptance criteria (clause 5 h).
    quality: Option<String>,
    execution_class: Option<String>,
    ndt: Option<Ndt>,
    position: Option<String>,
    wps: Option<String>,
    status: Option<String>,
    status_reason: Option<String>,
    process: Option<String>,
    parts: Vec<Part>,
    test_record: BTreeMap<&'static str, Option<String>>,
    /// The results kept on the weld (`weld.inspection`), which fill in what the record asks of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tests: Vec<WeldTest>,
}

/// The record to fill in, with what the results `tests` say in it, one after another with `;`. Who tested is not known.
fn record_of(tests: &[WeldTest]) -> BTreeMap<&'static str, Option<String>> {
    let all = |said: Vec<String>| (!said.is_empty()).then(|| said.join("; "));
    let result = |test: &WeldTest| {
        let report = test.report.as_ref().map(|report| format!(" ({report})")).unwrap_or_default();
        format!("{} {}{report}", test.method, test.result.name())
    };
    let filled = |item: &str| match item {
        "result" => all(tests.iter().map(result).collect()),
        "test_date" => all(tests.iter().filter_map(|test| test.date.clone()).collect()),
        "imperfections" => all(tests.iter().filter_map(|test| test.remark.clone()).collect()),
        _ => None,
    };
    BY_HAND.into_iter().map(|item| (item, filled(item))).collect()
}

/// A part the weld names.
#[derive(Clone, Serialize)]
struct Part {
    name: String,
    /// The material given to it; none where it has only the default one.
    material: Option<String>,
    /// Its thickness, where it is one flat plate ([`flat_thickness`]).
    thickness_mm: Option<f64>,
}

fn part(name: &str, doc: &Document, world: Option<&ModelState>) -> Part {
    let body = world.and_then(|world| world.body(name));
    // (typed in for its component, it stands before the one assigned, as in the bill of materials)
    let typed = body.and_then(|body| match body.component {
        0 => doc.metadata.material(),
        id => doc.components.iter().find(|c| c.id == id).and_then(|c| c.metadata.material()),
    });
    let material = typed.or_else(|| doc.resolved_body_material(body.map_or(name, ModelBody::definition_name)));
    Part { name: name.to_owned(), material: material.map(str::to_owned), thickness_mm: body.and_then(|body| flat_thickness(&body.body)) }
}

/// The parts `weld`'s picks name, each once; `read`: those of the welds before it.
fn parts_of(weld: &WeldRecord, doc: &Document, world: Option<&ModelState>, read: &mut BTreeMap<String, Part>) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for name in weld.settings.picks.values().flatten().filter_map(|pick| pick.body.as_deref()) {
        if parts.iter().all(|part| part.name != name) {
            parts.push(read.entry(name.to_owned()).or_insert_with(|| part(name, doc, world)).clone());
        }
    }
    parts
}

/// The inspection sheet of `entries`, one row a weld, and its CSV's rows.
pub(super) fn inspection(
    doc: &Document,
    world: Option<&ModelState>,
    entries: Vec<Entry>,
    format: WeldExportFormat,
) -> Result<(String, Option<usize>)> {
    let mut read = BTreeMap::new();
    let mut sheet = Vec::new();
    for weld in entries {
        let record = doc.welds.iter().find(|record| record.id == weld.id);
        sheet.push(Inspected {
            id: weld.id,
            number: weld.number,
            label: weld.label,
            weld_type: weld.weld_type,
            sides: weld.sides,
            quality: weld.quality,
            execution_class: weld.execution_class,
            ndt: weld.ndt,
            position: weld.position,
            wps: weld.wps,
            // (a suppressed weld is not laid: said without asking for the statuses, which builds every weld)
            status: weld.status.or_else(|| record.filter(|record| record.suppressed).map(|_| "suppressed".to_owned())),
            status_reason: weld.status_reason,
            process: weld.process,
            parts: record.map_or_else(Vec::new, |record| parts_of(record, doc, world, &mut read)),
            test_record: record_of(record.map_or(&[][..], |record| &record.tests[..])),
            // (what the weld was then is the weld check's: the sheet lists the weld as it is)
            tests: record.map(|record| record.tests.iter().map(|test| WeldTest { of: None, ..test.clone() }).collect()).unwrap_or_default(),
        });
    }
    if format == WeldExportFormat::Json {
        let units = Units { length: "mm", ndt: "percent" };
        return json(&Sheet { format: "solidcraft.weld_inspection", version: VERSION, design: doc.name.clone(), units, welds: sheet });
    }
    let mut header = ["design", "id", "number", "label", "weld_type", "other_side_weld_type"].map(String::from).to_vec();
    header.extend(["arrow_side_size", "other_side_size", "quality", "execution_class"].map(String::from));
    header.extend(NDT_COLUMNS.iter().map(|method| format!("ndt_{}_percent", method.to_ascii_lowercase())));
    header.extend(["ndt_note", "position", "wps", "status", "status_reason", "process", "parts", "material", "thickness_mm"].map(String::from));
    header.extend(BY_HAND.map(String::from));
    let rows = sheet.iter().map(|weld| {
        let mut row = vec![doc.name.clone(), weld.id.to_string(), weld.number.to_string(), text(&weld.label), weld.weld_type.clone()];
        row.push(text(&other_type(&weld.weld_type, &weld.sides)));
        row.extend(["arrow", "other"].map(|name| size(&weld.sides, name)));
        row.extend([&weld.quality, &weld.execution_class].map(text));
        row.extend(NDT_COLUMNS.iter().map(|method| number(weld.ndt.as_ref().and_then(|ndt| ndt.methods.get(*method)))));
        row.push(text(&weld.ndt.as_ref().and_then(|ndt| ndt.note.clone())));
        row.extend([&weld.position, &weld.wps, &weld.status, &weld.status_reason, &weld.process].map(text));
        row.push(joined(weld.parts.iter().map(|part| part.name.clone())));
        row.push(joined(weld.parts.iter().map(|part| text(&part.material))));
        row.push(joined(weld.parts.iter().map(|part| number(part.thickness_mm))));
        row.extend(BY_HAND.map(|item| text(&weld.test_record.get(item).cloned().flatten())));
        row
    });
    Ok(csv(header, rows))
}

#[derive(Serialize)]
struct Fillers {
    format: &'static str,
    version: u32,
    fillers: Vec<Filler>,
}

/// What the welds of one process and filler lay together. A sum is of the welds whose value is known;
/// the count beside it says how many are not in it.
#[derive(Serialize)]
struct Filler {
    process: Option<String>,
    filler: Option<String>,
    ids: Vec<u64>,
    /// The same welds as the app names them (3 for W3).
    numbers: Vec<u32>,
    weld_count: usize,
    deposited_length_mm: Option<f64>,
    welds_without_length: usize,
    mass_kg: Option<f64>,
    welds_without_mass: usize,
}

/// The sum of the values known, none where none is, and how many are not.
fn total(values: impl Iterator<Item = Option<f64>>) -> (Option<f64>, usize) {
    values.fold((None::<f64>, 0_usize), |(sum, without), value| match value {
        Some(value) => (Some(sum.unwrap_or(0.0) + value), without),
        None => (sum, without + 1),
    })
}

/// What `welds` lay, one row a process and filler.
fn fillers_of(welds: &[Entry]) -> Vec<Filler> {
    let mut groups: BTreeMap<(Option<String>, Option<String>), Vec<&Entry>> = BTreeMap::new();
    for weld in welds {
        groups.entry((weld.process.clone(), weld.filler.clone())).or_default().push(weld);
    }
    groups
        .into_iter()
        .map(|((process, filler), welds)| {
            let (deposited_length_mm, welds_without_length) = total(welds.iter().map(|weld| weld.deposited_length_mm));
            let (mass_kg, welds_without_mass) = total(welds.iter().map(|weld| weld.mass_kg));
            Filler {
                process,
                filler,
                ids: welds.iter().map(|weld| weld.id).collect(),
                numbers: welds.iter().map(|weld| weld.number).collect(),
                weld_count: welds.len(),
                deposited_length_mm,
                welds_without_length,
                mass_kg,
                welds_without_mass,
            }
        })
        .collect()
}

/// What `welds` lay, one row a process and filler, and its CSV's rows.
pub(super) fn filler(welds: &[Entry], format: WeldExportFormat) -> Result<(String, Option<usize>)> {
    let fillers = fillers_of(welds);
    if format == WeldExportFormat::Json {
        return json(&Fillers { format: "solidcraft.weld_filler", version: VERSION, fillers });
    }
    let header =
        ["process", "filler", "ids", "numbers", "weld_count", "deposited_length_mm", "welds_without_length", "mass_kg", "welds_without_mass"]
            .map(String::from);
    let rows = fillers.iter().map(|row| {
        vec![
            text(&row.process),
            text(&row.filler),
            joined(row.ids.iter().map(u64::to_string)),
            joined(row.numbers.iter().map(u32::to_string)),
            row.weld_count.to_string(),
            written_length(row.deposited_length_mm),
            row.welds_without_length.to_string(),
            number(row.mass_kg),
            row.welds_without_mass.to_string(),
        ]
    });
    Ok(csv(header.to_vec(), rows))
}

#[derive(Serialize)]
struct Lots {
    format: &'static str,
    version: u32,
    units: Units,
    execution_class: Option<&'static str>,
    lots: Vec<Lot>,
}

/// The welds of one WPS, which BS EN 1090-2:2008+A1:2011 12.4.2.2 takes as one inspection lot; those with none named
/// together. A length is of the welds whose own is known.
#[derive(Serialize)]
struct Lot {
    wps: Option<String>,
    ids: Vec<u64>,
    /// The same welds as the app names them (3 for W3).
    numbers: Vec<u32>,
    weld_count: usize,
    weld_length_mm: Option<f64>,
    welds_without_length: usize,
    /// Whether it is shorter than the 900 mm the clause asks of a lot; none where the design's class asks for no
    /// test, for welds with no WPS, and where the lengths not known could make it up.
    shorter_than_900_mm: Option<bool>,
    /// By method, each weld's length times the extent planned on it.
    to_test_mm: BTreeMap<String, f64>,
    /// How many have no test planned.
    welds_without_ndt: usize,
}

/// The type of the weld's other side, where that is a weld of its own type.
fn other_type(weld_type: &str, sides: &[Side]) -> Option<String> {
    sides.iter().find(|side| side.weld_type != weld_type).map(|side| side.weld_type.clone())
}

/// How much of a weld there is to test: what each side deposits, but a joint welded from both sides with a groove is one
/// weld through the plate, as long as its longer side.
pub(super) fn test_length(sides: &[Side]) -> Option<f64> {
    let (mut groove, mut rest) = (0.0_f64, 0.0);
    for side in sides {
        let length = side.deposited_length_mm?;
        if side.weld_type == "butt" {
            groove = groove.max(length);
        } else {
            rest += length;
        }
    }
    Some(groove + rest)
}

/// What is to be tested of `welds`, one row a WPS, in a design of the execution class `class`, and its CSV's rows.
pub(super) fn ndt_lots(welds: &[Entry], class: Option<ExecutionClass>, format: WeldExportFormat) -> Result<(String, Option<usize>)> {
    let mut groups: BTreeMap<Option<String>, Vec<&Entry>> = BTreeMap::new();
    for weld in welds {
        groups.entry(weld.wps.clone()).or_default().push(weld);
    }
    let asks = class.is_some_and(|class| class != ExecutionClass::Exc1);
    let lots: Vec<Lot> = groups
        .into_iter()
        .map(|(wps, welds)| {
            let length = |weld: &Entry| test_length(&weld.sides);
            let (weld_length_mm, welds_without_length) = total(welds.iter().map(|weld| length(weld)));
            let mut to_test_mm = BTreeMap::new();
            for (weld, ndt) in welds.iter().filter_map(|weld| Some((weld, weld.ndt.as_ref()?))) {
                let Some(length) = length(weld) else { continue };
                for (method, percent) in &ndt.methods {
                    *to_test_mm.entry(method.clone()).or_insert(0.0) += length * percent / 100.0;
                }
            }
            let long_enough = weld_length_mm.is_some_and(|length| length >= LEAST_LENGTH);
            Lot {
                ids: welds.iter().map(|weld| weld.id).collect(),
                numbers: welds.iter().map(|weld| weld.number).collect(),
                weld_count: welds.len(),
                weld_length_mm,
                welds_without_length,
                shorter_than_900_mm: (asks && wps.is_some() && (long_enough || welds_without_length == 0)).then_some(!long_enough),
                to_test_mm,
                welds_without_ndt: welds.iter().filter(|weld| weld.ndt.as_ref().is_none_or(|ndt| ndt.methods.is_empty())).count(),
                wps,
            }
        })
        .collect();
    let execution_class = class.map(ExecutionClass::name);
    if format == WeldExportFormat::Json {
        let units = Units { length: "mm", ndt: "percent" };
        return json(&Lots { format: "solidcraft.weld_ndt_lots", version: VERSION, units, execution_class, lots });
    }
    let mut header = ["wps", "execution_class", "ids", "numbers", "weld_count", "weld_length_mm", "welds_without_length"].map(String::from).to_vec();
    header.extend(["shorter_than_900_mm", "welds_without_ndt"].map(String::from));
    header.extend(NDT_COLUMNS.iter().map(|method| format!("{}_to_test_mm", method.to_ascii_lowercase())));
    let rows = lots.iter().map(|lot| {
        let mut row = vec![text(&lot.wps), execution_class.unwrap_or_default().to_owned(), joined(lot.ids.iter().map(u64::to_string))];
        row.push(joined(lot.numbers.iter().map(u32::to_string)));
        row.extend([lot.weld_count.to_string(), written_length(lot.weld_length_mm), lot.welds_without_length.to_string()]);
        row.extend([lot.shorter_than_900_mm.map(|shorter| shorter.to_string()).unwrap_or_default(), lot.welds_without_ndt.to_string()]);
        row.extend(NDT_COLUMNS.iter().map(|method| written_length(lot.to_test_mm.get(*method).copied())));
        row
    });
    Ok(csv(header, rows))
}

#[derive(Serialize)]
struct WeldTable {
    format: &'static str,
    version: u32,
    units: Units,
    welds: Vec<TableRow>,
    types: Vec<TypeTotal>,
    fillers: Vec<Filler>,
    weight: Weight,
}

/// One weld of the table. A value not known is `null`, never 0.
#[derive(Serialize)]
struct TableRow {
    id: u64,
    number: u32,
    label: Option<String>,
    weld_type: String,
    /// The other side's own weld type, where it is not the weld's.
    other_side_weld_type: Option<String>,
    /// Each side's sizes under their letters ([`size`]); empty for a side with no weld.
    arrow_side_size: String,
    other_side_size: String,
    /// The same as numbers in mm (`n` a count), a side each, the arrow side first.
    sizes: Vec<BTreeMap<String, f64>>,
    /// How many spots or studs it has.
    count: Option<usize>,
    deposited_length_mm: Option<f64>,
    process: Option<String>,
    filler: Option<String>,
    quality: Option<String>,
    mass_kg: Option<f64>,
    /// It is bodies of the design now (`weld.to_bodies`): the parts' mass holds its metal.
    counted_in_parts: bool,
}

/// The welds of one type together. A sum is of those whose value is known; the count beside it says how many are not in it.
#[derive(Serialize)]
struct TypeTotal {
    weld_type: String,
    numbers: Vec<u32>,
    weld_count: usize,
    deposited_length_mm: Option<f64>,
    welds_without_length: usize,
    mass_kg: Option<f64>,
    welds_without_mass: usize,
}

/// What the design weighs with its welds.
#[derive(Serialize)]
struct Weight {
    /// Its bodies, those of converted welds among them; none for a list of some of the welds.
    parts_kg: Option<f64>,
    /// The welds whose mass is known, but for the converted ones.
    weld_metal_kg: Option<f64>,
    /// Both together, where the parts' is known.
    total_kg: Option<f64>,
    /// The numbers of the converted welds.
    welds_in_parts: Vec<u32>,
    /// The numbers of the welds whose metal is in none of these.
    welds_without_mass: Vec<u32>,
}

/// What the bodies of `state` weigh together (kg), as the bill of materials weighs the design; none where it cannot say.
pub(super) fn parts_mass(doc: &Document, state: &ModelState) -> Option<f64> {
    match Tree::new(doc, state).component(0) {
        Ok((Mass::Grams(grams), _)) => Some(grams / 1000.0),
        _ => None,
    }
}

/// The table of `welds`, one row a weld, and its CSV's rows; `converted`: those that are bodies now; `parts_kg`: what the
/// design's bodies weigh.
pub(super) fn table(welds: &[Entry], converted: &BTreeSet<u64>, parts_kg: Option<f64>, format: WeldExportFormat) -> Result<(String, Option<usize>)> {
    let row = |weld: &Entry| TableRow {
        id: weld.id,
        number: weld.number,
        label: weld.label.clone(),
        weld_type: weld.weld_type.clone(),
        other_side_weld_type: other_type(&weld.weld_type, &weld.sides),
        arrow_side_size: size(&weld.sides, "arrow"),
        other_side_size: size(&weld.sides, "other"),
        sizes: weld.sides.iter().map(|side| side.size.clone()).collect(),
        count: weld.spots_or_studs,
        deposited_length_mm: weld.deposited_length_mm,
        process: weld.process.clone(),
        filler: weld.filler.clone(),
        quality: weld.quality.clone(),
        mass_kg: weld.mass_kg,
        counted_in_parts: converted.contains(&weld.id),
    };
    let rows: Vec<TableRow> = welds.iter().map(row).collect();
    if format == WeldExportFormat::Json {
        let mut groups: BTreeMap<&str, Vec<&TableRow>> = BTreeMap::new();
        for row in &rows {
            groups.entry(&row.weld_type).or_default().push(row);
        }
        let of_type = |(weld_type, rows): (&str, Vec<&TableRow>)| {
            let (deposited_length_mm, welds_without_length) = total(rows.iter().map(|row| row.deposited_length_mm));
            let (mass_kg, welds_without_mass) = total(rows.iter().map(|row| row.mass_kg));
            TypeTotal {
                weld_type: weld_type.to_owned(),
                numbers: rows.iter().map(|row| row.number).collect(),
                weld_count: rows.len(),
                deposited_length_mm,
                welds_without_length,
                mass_kg,
                welds_without_mass,
            }
        };
        let types = groups.into_iter().map(of_type).collect();
        // (metal that is bodies now is weighed with the parts: never twice)
        let added = || rows.iter().filter(|row| !row.counted_in_parts);
        let (weld_metal_kg, _) = total(added().map(|row| row.mass_kg));
        let weight = Weight {
            parts_kg,
            weld_metal_kg,
            total_kg: parts_kg.map(|parts| parts + weld_metal_kg.unwrap_or(0.0)),
            welds_in_parts: rows.iter().filter(|row| row.counted_in_parts).map(|row| row.number).collect(),
            welds_without_mass: added().filter(|row| row.mass_kg.is_none()).map(|row| row.number).collect(),
        };
        let units = Units { length: "mm", ndt: "percent" };
        let fillers = fillers_of(welds);
        return json(&WeldTable { format: "solidcraft.weld_table", version: VERSION, units, welds: rows, types, fillers, weight });
    }
    let mut header = ["number", "label", "weld_type", "other_side_weld_type", "arrow_side_size", "other_side_size"].map(String::from).to_vec();
    header.extend(["count", "deposited_length_mm", "process", "filler", "quality", "mass_kg", "counted_in_parts"].map(String::from));
    let lines = rows.iter().map(|row| {
        let mut line = vec![row.number.to_string(), text(&row.label), row.weld_type.clone(), text(&row.other_side_weld_type)];
        line.extend([row.arrow_side_size.clone(), row.other_side_size.clone(), number(row.count), written_length(row.deposited_length_mm)]);
        line.extend([&row.process, &row.filler, &row.quality].map(text));
        line.extend([number(row.mass_kg), row.counted_in_parts.to_string()]);
        line
    });
    Ok(csv(header, lines))
}

/// The size of the side `name`, each value under its letter (`a 4.0;s 6.0`); empty for a side with no weld. One whose
/// runs are of several sizes has its smallest, then each with the length laid of it (`a 1.4;(a1.4 104;a3 100)`).
pub(super) fn size(sides: &[Side], name: &str) -> String {
    let there = sides.iter().filter(|side| side.side == name);
    joined(there.flat_map(|side| {
        let sizes = side.size.iter().map(|(letter, value)| format!("{letter} {}", number(Some(value))));
        sizes.chain(side.runs.as_ref().map(|runs| format!("({})", runs_text(Some(runs)))))
    }))
}

/// Several values in one field, `;` between them as in the QA list's passes; empty where all are.
fn joined(values: impl Iterator<Item = String>) -> String {
    let values: Vec<String> = values.collect();
    if values.iter().all(String::is_empty) { String::new() } else { values.join(";") }
}

fn json(list: &impl Serialize) -> Result<(String, Option<usize>)> {
    Ok((serde_json::to_string_pretty(list).map_err(|e| bad(CMD, e.to_string()))?, None))
}

/// A CSV text as the QA list writes it: every field quoted, a formula written as text.
fn csv(header: Vec<String>, rows: impl Iterator<Item = Vec<String>>) -> (String, Option<usize>) {
    let line = |row: &[String]| row.iter().map(|field| solidcraft_doc::csv::quoted(field)).collect::<Vec<_>>().join(",") + "\n";
    let (mut out, mut count) = (line(&header), 0);
    for row in rows {
        out.push_str(&line(&row));
        count += 1;
    }
    (out, Some(count))
}
