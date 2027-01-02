//! `weld.export` (#24180): the design's saved welds as a list for quality assurance, CSV or JSON.
//!
//! The list holds what each weld's record holds (`solidcraft_doc::weld`), and what its beads say
//! as they lie on the model now (built here where the session holds none): the passes a weld with no
//! layout saved is laid in by itself, the length of its joint and, with a density, its mass. A value
//! neither gives is `null` in JSON and an empty cell in CSV, so it never reads as zero. The format is the one agreed
//! on the weld tracker: one JSON object a weld with its sides nested, one CSV row a side, fixed
//! column order, a new column only at the end.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::weld::{WeldExportFormat, WeldExportParams, WeldExported, WeldReport, WeldStatusEntry};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde::Serialize;
use serde_json::Value;
use solidcraft_doc::ModelState;
use solidcraft_doc::weld::{MAX_WELDS, TYPES, WeldRecord, WeldSettings, WeldSpans};
use solidcraft_doc::weld_build::{BuiltWeld, SideLengths, WeldNotice};
use solidcraft_doc::weld_symbol_place::{Font, Look};
use std::collections::{BTreeMap, BTreeSet};

mod reports;

const CMD: &str = "weld.export";
const CONTRACT: TypedContract<WeldExportParams> = TypedContract::new();
/// The list's name in its JSON, so a reader knows the file.
const FORMAT: &str = "solidcraft.weld_qa";
/// Goes up when a key or column is taken away, renamed or changes its meaning; a new one leaves it.
const VERSION: u32 = 1;
/// The sizes a CSV row has a column for, in column order: lengths in millimetres, then the count.
const SIZE_COLUMNS: [&str; 13] = ["a", "z", "z1", "z2", "h", "s", "d", "w", "t", "l", "e", "c", "n"];
/// The sizes given a column after version 1's: the columns of version 1 never move, so each goes
/// after the last column of the row, in this order. ([`BEAD_AND_SYMBOL_COLUMNS`] came after `h2`:
/// the next size goes after those, never here.)
const LATER_SIZE_COLUMNS: [&str; 2] = ["h2", "o"];

/// The bead's mass and the symbol's settings, given their columns after `size_h2_mm`: the weld's own
/// values, repeated on the row of each side.
const BEAD_AND_SYMBOL_COLUMNS: &[&str] = &[
    "density_kg_m3",
    "mass_kg",
    "symbol_standard",
    "field_weld",
    "all_around",
    "symbol_colour",
    "symbol_line_width_pt",
    "symbol_font",
    "symbol_font_size_pt",
    "bead_colour",
    "finishing",
    "three_sides",
];

/// The weld's treatment, given its columns after all others; the weld's own values, repeated on the row of each side.
const TREATMENT_COLUMNS: [&str; 3] = ["preheat", "pwht", "low_hydrogen"];

/// A butt weld's groove preparation and root settings, given their columns after all others:
/// `groove` and `penetration` are each side's own; the root fields are the weld's, repeated on each side's row.
const GROOVE_AND_ROOT_COLUMNS: [&str; 6] = ["groove", "penetration", "root", "back_run_after", "root_gap_mm", "root_height_mm"];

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
        "report?: qa|inspection|filler|ndt_lots|table (default qa, the list below; inspection: one row a weld with its size as built, quality level, NDT, WPS, process, ",
        "parts, their material and thickness where known, and empty fields for the record of its visual test, ISO 17637 clause 5; ",
        "filler: deposited length and mass a process and filler, suppressed welds left out; ",
        "ndt_lots: one row a WPS, its welds' length together, the length to test by each method planned (length times its %), and in a design of EXC2 to EXC4 ",
        "whether the lot is shorter than the 900 mm of BS EN 1090-2:2008+A1:2011 12.4.2.2, suppressed welds left out; ",
        "table: one row a weld with its size, length, count, process, filler, quality and mass, suppressed welds left out; in json also types and fillers, ",
        "the totals, and weight {parts_kg, weld_metal_kg, total_kg, welds_in_parts, welds_without_mass}: parts_kg and total_kg null when a filter is given ",
        "or the parts can't be weighed, welds_in_parts the numbers of those converted to bodies, whose metal parts_kg holds already); ",
        "bom?: true (csv only: a UTF-8 byte order mark first, for Excel); ids?: [weld identities]; numbers?: [weld numbers]; ",
        "process?: [ISO 4063 texts as saved]; weld_type?: [types]; statuses?: [built|no_longer_fits|lost|ambiguous|failed|suppressed|converted] ",
        "components?: [component names or ids: the welds on a body in them, or in a component inside them] ",
        "(each filter given narrows the list; a weld that does not exist is refused); with_status?: true (fill status and status_reason ",
        "as weld.status gives them: each weld built on a copy of the design, which takes longer; statuses does it too) ",
        "→ {format, welds, rows? (csv), path?, text?}. Every saved weld is listed in number order, whether it builds or not: ",
        "id, number, label, weld_type, process, position, wps, execution_class, quality, ndt, filler, tail_text, root_insert, joint_length_mm, ",
        "deposited_length_mm, passes, layer_count, pass_total, status, status_reason, density_kg_m3, mass_kg, spots_or_studs, symbol_standard, field_weld, ",
        "all_around, symbol_look, three_sides, bead_colour, finishing, review (the user's mark: draft|checked|approved), ",
        "symbol_text (what gost_2_312_72 writes, but for its signs on the knee and behind the text), treatment, root, back_run_after, root_gap_mm, root_height_mm (for butt welds), and for each side its weld_type, groove, penetration (for butt sides), size and spans, as built where the weld could not be laid as asked ",
        "(a side that is not built is not listed; the other side has its own weld_type). ",
        "JSON nests the sides in the weld; CSV has one row a side with the weld's values repeated. A value the record does not hold ",
        "is null in JSON and empty in CSV (execution_class where the design has none; status and status_reason ",
        "unless with_status or statuses is given). passes: as saved, else as the weld lays them by itself, ",
        "one side's: an other side laid in others has its own passes. ",
        "A side whose runs are of several sizes gives the smallest as its size and names each with the length laid of it: ",
        "runs in JSON, run_sizes_mm in CSV (a1.4 104;a3 100). joint_length_mm: the whole ",
        "path the weld runs along, once for both sides and all passes; null for a weld that runs along none or does not build. ",
        "deposited_length_mm: each side's intermittent lengths as laid, its From/To, else its joint's length, null where not known; a weld's is its sides' sum. ",
        "mass_kg: density times the volume of its beads as built, both sides; 0 for an interface weld, which adds no metal. spots_or_studs: how many a spot or stud weld has as built. Welds whose beads are not at hand are built to read ",
        "these, which takes longer. Metal that two welds both lie in counts for the one made first. Nothing is changed.",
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
    /// The whole path it runs along, once for both sides and whatever its passes
    /// ([`solidcraft_doc::weld_build::side_lengths`]); none for a weld that runs along none or does
    /// not build.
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
    density_kg_m3: Option<f64>,
    /// The density times the volume of its beads as they are built, both sides together, without a
    /// fillet's penetration: that is the parts' own metal.
    mass_kg: Option<f64>,
    /// How many spots or studs it has as it is built; none for another type or where it does not build.
    /// (Tacks are counted by their size n.)
    spots_or_studs: Option<usize>,
    symbol_standard: String,
    field_weld: bool,
    all_around: bool,
    /// The parts of its symbol's look set on the weld itself, as weld.create takes them.
    symbol_look: Option<Look>,
    /// Its own bead colour, sRGB.
    bead_colour: Option<[u8; 3]>,
    /// How its face is finished after welding, as weld.create takes it.
    finishing: Option<String>,
    /// The text its symbol is written as, where its standard writes one and it has a symbol
    /// ([`Session::weld_symbol_text`]).
    symbol_text: Option<String>,
    /// It is marked as one on three sides of a part, as weld.create takes it.
    three_sides: bool,
    /// The user's review mark (T283): draft, checked or approved.
    review: Option<&'static str>,
    /// Pre-heat, post-weld heat treatment and low hydrogen, as the user gave them.
    treatment: Option<Treatment>,
    /// A butt weld's root finish (`as_welded`, `melt_through`, `backing_run`, `backing_permanent`,
    /// `backing_removable`); none for any other type. One-sided lowered or omitted root beads keep the
    /// asked root, while welds laid from both sides (including double grooves on a sketch path) and
    /// stripped mitre/bore roots become `as_welded`.
    root: Option<String>,
    /// With a `backing_run` root on a butt weld: whether the run is welded after the groove (`true`)
    /// or before it (`false`); none otherwise.
    back_run_after: Option<bool>,
    /// A butt weld's asked-for root gap in mm; none for any other type or where no explicit gap was set.
    root_gap_mm: Option<f64>,
    /// With a `melt_through` root on a butt weld: the asked-for root reinforcement height in mm (not
    /// lowered where a narrow seam scales the drawn bead); none otherwise.
    root_height_mm: Option<f64>,
}

#[derive(Serialize)]
struct Treatment {
    preheat: Option<String>,
    pwht: Option<String>,
    low_hydrogen: bool,
}

#[derive(Serialize)]
struct Ndt {
    methods: BTreeMap<String, f64>,
    note: Option<String>,
}

/// One side of a weld's joint, its size and lengths as they are built, as the symbol gives them
/// (`WeldSettings::as_built`); as asked where nothing is laid. The other side of a weld on both sides has its own type
/// and sizes where it differs from the arrow side.
#[derive(Serialize)]
struct Side {
    side: &'static str,
    weld_type: String,
    /// A butt weld's groove shape on this side, as built; none for any other type.
    groove: Option<String>,
    /// A butt weld's penetration on this side (`full` or `partial`), as built; none for any other type.
    penetration: Option<String>,
    size: BTreeMap<String, f64>,
    spans: Option<WeldSpans>,
    /// An intermittent weld's elements together, as they are laid; a From/To's stretch of the joint;
    /// else the joint's length. Never times the passes; none where it is not known.
    deposited_length_mm: Option<f64>,
    /// The other side's own passes, where they are not the weld's (the arrow side's).
    #[serde(skip_serializing_if = "Option::is_none")]
    passes: Option<Vec<u32>>,
    /// Each size its runs are laid at, where they are several; `size` is then the smallest.
    #[serde(skip_serializing_if = "Option::is_none")]
    runs: Option<Vec<RunSize>>,
}

/// The runs of a side that are laid at one size.
#[derive(Serialize)]
struct RunSize {
    size: BTreeMap<String, f64>,
    /// Their length together; none where the runs' lengths do not add up to the side's.
    deposited_length_mm: Option<f64>,
}

/// The sizes the runs of the weld `s`, laid on `parts` as `built`, have on its arrow side (or its only one) and on its
/// other one, as its symbols give them ([`WeldSettings::runs_laid`]); none for a side of one size. `lengths`: the weld's.
fn sizes_of_runs(
    s: &WeldSettings,
    parts: &[(&str, &solidcraft_doc::kernel::Body)],
    built: &BuiltWeld,
    lengths: Option<SideLengths>,
) -> [Option<Vec<RunSize>>; 2] {
    let runs = s.runs_laid(&built.notices);
    let long = lengths.map(|whole| solidcraft_doc::weld_build::run_lengths(&runs, parts, &built.bodies, whole.deposited));
    [false, true].map(|other| {
        let mut sizes: Vec<RunSize> = Vec::new();
        for (i, (run, told)) in runs.iter().enumerate() {
            let is = run.as_built(told, 1.0);
            let size = is.other_side.as_ref().filter(|_| other).map_or(&is.size, |own| &own.size).clone();
            let length: Option<f64> = long.as_ref().and_then(|long| long.get(i)).and_then(|run| run[usize::from(other)]);
            match sizes.iter_mut().find(|one| one.size == size) {
                Some(one) => one.deposited_length_mm = one.deposited_length_mm.zip(length).map(|(a, b)| a + b),
                None => sizes.push(RunSize { size, deposited_length_mm: length }),
            }
        }
        (sizes.len() > 1).then_some(sizes)
    })
}

/// `runs` in one CSV field: the sizes that differ, then the length, as a symbol gives them: "a1.4 104;a3 100".
fn runs_text(runs: Option<&Vec<RunSize>>) -> String {
    let runs = runs.map_or(&[][..], Vec::as_slice);
    let written = |v: f64| ((v * 1000.0).round() / 1000.0).to_string();
    let differs = |key: &str| runs.windows(2).any(|two| two[0].size.get(key) != two[1].size.get(key));
    let one = |run: &RunSize| {
        let sizes = run.size.iter().filter(|(key, _)| differs(key)).map(|(key, v)| format!("{key}{}", written(*v)));
        sizes.chain(run.deposited_length_mm.map(written)).collect::<Vec<_>>().join(" ")
    };
    runs.iter().map(one).collect::<Vec<_>>().join(";")
}

/// Weld `record`'s entry; `laid`: its beads on the model now (`Session::weld_laid_on`), whose
/// notices give the passes a weld with no layout saved was laid in by itself; `lengths`: how long
/// its sides are there; `status`: where it stands, when asked for; `class`: the design's execution
/// class (EN 1090-2), which every weld of it takes.
fn entry(
    record: &WeldRecord,
    laid: Option<&BuiltWeld>,
    lengths: Option<SideLengths>,
    status: Option<&WeldStatusEntry>,
    class: Option<String>,
) -> Entry {
    let s = &record.settings;
    let notices = laid.map_or(&[][..], |built| built.notices.as_slice());
    let [first, second] = lengths.map_or([None; 2], |l| l.deposited);
    let is = s.as_built(notices, 1.0);
    // (lengths no one row says are listed as asked, beside what they deposit)
    let spans = |other: bool| is.spans_of(other).filter(|row| row.count > 1).or(s.spans_of(other)).cloned();
    let by_itself = || {
        notices.iter().find_map(|n| match n {
            WeldNotice::PassLayout { layout } => Some(layout.clone()),
            _ => None,
        })
    };
    let passes = if s.passes.is_empty() { by_itself() } else { Some(s.passes.clone()) };
    // the other side's, where it is laid in others than the arrow side
    let behind = notices.iter().find_map(|n| match n {
        WeldNotice::OtherSidePasses { layout, .. } if s.passes.is_empty() && passes.as_ref() != Some(layout) => Some(layout.clone()),
        _ => None,
    });
    let side = |side: &'static str, deposited| {
        // the other side's own weld has its own size and type
        let own = is.other_side.as_ref().filter(|_| is.both_sides && side == "other");
        // (the weld's type is the arrow side's: the other side alone, where that one is not built, tells its own)
        let weld_type = own.map_or(&is.weld_type, |own| &own.weld_type).clone();
        let butt_side = weld_type == "butt";
        let groove = butt_side.then(|| own.map_or(&is.groove, |own| &own.groove).clone());
        let penetration = butt_side.then(|| own.map_or(&is.penetration, |own| &own.penetration).clone());
        let mut size = own.map_or(&is.size, |own| &own.size).clone();
        // (the symbol gives the tacks of both sides together where they are not alike)
        if let Some([_, there]) = s.tacks_there(notices, is.both_sides && side == "other") {
            size.insert("n".to_owned(), there as f64);
        }
        Side {
            side,
            weld_type,
            groove,
            penetration,
            size,
            spans: spans(side == "other"),
            deposited_length_mm: deposited,
            passes: behind.clone().filter(|_| is.both_sides && side == "other"),
            runs: None,
        }
    };
    let sides = match (is.both_sides, is.side.as_str()) {
        (true, _) => vec![side("arrow", first), side("other", second)],
        (false, "other") => vec![side("other", first)],
        (false, _) => vec![side("arrow", first)],
    };
    // mm³ to m³, at kg/m³; nothing lies where the weld is suppressed
    let mass = laid.filter(|built| !record.suppressed && !built.bodies.is_empty()).zip(s.density).and_then(|(built, density)| {
        // (a weld over a contact area adds no metal: its layer is the parts' own)
        if s.weld_type == "interface" {
            return Some(0.0);
        }
        let volume = built.bodies.iter().map(|bead| bead.volume_at(1e-9)).sum::<Option<f64>>()?;
        // (what is melted under a weld-on part is the parts' own metal: a nut on its projections adds none, W207)
        let melted: f64 = built.notices.iter().map(WeldNotice::melted_under).sum();
        let added = if volume - melted > 1e-6 * volume { volume - melted } else { 0.0 };
        Some(added * 1e-9 * density)
    });
    let butt = is.weld_type == "butt";
    // When welded from both sides (including a double groove on a sketch path, or even where the
    // other side could not build), the other side's weld takes the place of a backing run or
    // melt-through root bead (matching `WeldSettings::sides_apart`, `cmd/weld.rs` and the symbol).
    let both = s.both_sides || (s.path.is_some() && matches!(s.groove.as_str(), "x" | "k" | "uu" | "jj"));
    let effective_root = if both && matches!(is.root.as_str(), "backing_run" | "melt_through") { "as_welded" } else { is.root.as_str() };
    let root = butt.then(|| effective_root.to_owned());
    let back_run_after = (butt && effective_root == "backing_run").then_some(is.back_run_after);
    let root_gap_mm = is.root_gap.filter(|_| butt);
    let root_height_mm = is.root_height.filter(|_| butt && effective_root == "melt_through");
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
        joint_length_mm: lengths.and_then(|l| l.joint[0]),
        deposited_length_mm: sides.iter().map(|side| side.deposited_length_mm).sum(),
        layer_count: passes.as_ref().map(Vec::len),
        pass_total: passes.as_ref().map(|layers| layers.iter().map(|&n| u64::from(n)).sum()),
        passes,
        sides,
        status: status.map(|status| super::drawing_view::snake_name(status.status)),
        status_reason: status.and_then(|status| status.why.clone()),
        density_kg_m3: s.density,
        mass_kg: mass,
        spots_or_studs: laid.filter(|_| !record.suppressed).and_then(|built| s.spots_or_studs_laid(built)),
        symbol_standard: s.symbol_standard.clone(),
        field_weld: s.field_weld,
        all_around: is.all_around,
        symbol_look: s.symbol_look.clone(),
        bead_colour: s.bead_colour,
        treatment: s.treatment.as_ref().map(|t| Treatment { preheat: t.preheat.clone(), pwht: t.pwht.clone(), low_hydrogen: t.low_hydrogen }),
        finishing: s.finishing.clone(),
        symbol_text: None,
        three_sides: s.three_sides,
        review: record.review.map(solidcraft_doc::weld::WeldReview::name),
        root,
        back_run_after,
        root_gap_mm,
        root_height_mm,
    }
}

/// Whether the list reads the beads of a weld of `s`: the length and the passes of one that runs
/// along a joint, the mass of one with a density, the depth and the face a plug's hole takes.
fn reads_beads(s: &WeldSettings) -> bool {
    s.density.is_some() || matches!(s.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam") || (s.weld_type == "plug" && !s.size.is_empty())
}

/// Whether the list reads the beads of a weld of `s` for how many of its tacks are there.
fn counts_tacks(s: &WeldSettings) -> bool {
    let tack = s.weld_type == "tack" || (s.both_sides && s.other_side.as_ref().is_some_and(|other| other.weld_type == "tack"));
    tack && s.tack_mode != "pitch"
}

/// How long the weld `settings` is on `world`, where it was laid as `built`: its picks
/// found again by name there, as its beads were.
fn lengths_of(settings: &WeldSettings, world: &ModelState, built: &BuiltWeld) -> SideLengths {
    let bodies: Vec<&solidcraft_doc::ModelBody> = world.bodies.iter().collect();
    let settings = solidcraft_doc::weld_follow::on_sketches(settings, world);
    let now = solidcraft_doc::weld_follow::follow_picks(&settings, &bodies).unwrap_or_else(|_| settings.into_owned());
    let parts: Vec<(&str, &solidcraft_doc::kernel::Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::side_lengths(&now, &parts, built)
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

/// An sRGB colour as `#RRGGBB`; empty for none.
fn colour(value: Option<[u8; 3]>) -> String {
    value.map(|[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}")).unwrap_or_default()
}

/// The weld's fields of [`BEAD_AND_SYMBOL_COLUMNS`].
fn bead_and_symbol(weld: &Entry) -> [String; BEAD_AND_SYMBOL_COLUMNS.len()] {
    let look = weld.symbol_look.as_ref();
    let font = look.and_then(|look| look.font.as_ref()).map(|font| match font {
        Font::Proportional => "proportional".to_owned(),
        Font::Monospace => "monospace".to_owned(),
        Font::Named(name) => name.clone(),
    });
    [
        number(weld.density_kg_m3),
        number(weld.mass_kg),
        weld.symbol_standard.clone(),
        weld.field_weld.to_string(),
        weld.all_around.to_string(),
        colour(look.and_then(|look| look.colour)),
        number(look.and_then(|look| look.line_width)),
        text(&font),
        number(look.and_then(|look| look.font_size)),
        colour(weld.bead_colour),
        text(&weld.finishing),
        weld.three_sides.to_string(),
    ]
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
    header.push("side_weld_type".into());
    header.extend(BEAD_AND_SYMBOL_COLUMNS.iter().copied().map(String::from));
    header.extend(["spots_or_studs", "symbol_text", "run_sizes_mm", "review"].map(String::from));
    header.push("root_insert".into());
    header.extend(TREATMENT_COLUMNS.map(String::from));
    header.extend(GROOVE_AND_ROOT_COLUMNS.map(String::from));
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
            row.push(side.weld_type.clone());
            row.extend(bead_and_symbol(weld));
            row.push(number(weld.spots_or_studs));
            row.push(text(&weld.symbol_text));
            row.push(runs_text(side.runs.as_ref()));
            row.push(weld.review.unwrap_or_default().to_owned());
            row.push(text(&weld.root_insert));
            let treatment = weld.treatment.as_ref();
            row.extend([
                treatment.and_then(|t| t.preheat.clone()).unwrap_or_default(),
                treatment.and_then(|t| t.pwht.clone()).unwrap_or_default(),
                treatment.map(|t| t.low_hydrogen.to_string()).unwrap_or_default(),
            ]);
            row.extend([
                text(&side.groove),
                text(&side.penetration),
                text(&weld.root),
                weld.back_run_after.map(|after| after.to_string()).unwrap_or_default(),
                number(weld.root_gap_mm),
                number(weld.root_height_mm),
            ]);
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
        request.components.as_ref().map(Vec::len),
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

/// What asks for the weld table of `component` (0: the design).
fn table_request(component: u64) -> Value {
    let mut request = serde_json::json!({"report": "table"});
    if component != 0 {
        request["components"] = serde_json::json!([component.to_string()]);
    }
    request
}

/// The weld table of `component` (0: the design) as its JSON holds it, for the bill of materials.
pub(super) fn table_of(s: &mut Session, component: u64) -> Result<Value> {
    let reply = export(s, &table_request(component))?;
    serde_json::from_str(reply["text"].as_str().unwrap_or_default()).map_err(|e| bad(CMD, e.to_string()))
}

/// The same table as CSV.
pub(super) fn table_csv(s: &mut Session, component: u64) -> Result<String> {
    let mut request = table_request(component);
    request["format"] = "csv".into();
    Ok(export(s, &request)?["text"].as_str().unwrap_or_default().to_owned())
}

/// The same table written to `path` as CSV.
pub(super) fn table_to(s: &mut Session, component: u64, path: &str) -> Result<()> {
    let mut request = table_request(component);
    (request["path"], request["format"]) = (path.into(), "csv".into());
    export(s, &request).map(drop)
}

/// Whether the request leaves some of the welds out.
fn narrows(request: &WeldExportParams) -> bool {
    let numbered = request.ids.is_some() || request.numbers.is_some() || request.statuses.is_some();
    numbered || request.process.is_some() || request.weld_type.is_some() || request.components.is_some()
}

/// The bodies the picks of `weld` name.
fn bodies_of(weld: &WeldRecord) -> impl Iterator<Item = &str> {
    weld.settings.picks.values().flatten().filter_map(|pick| pick.body.as_deref())
}

/// The welds a warning names at most.
const NAMED: usize = 12;

/// Leaves of `chosen` the welds on a body in one of the components `asked`, or in one inside it. A weld on no body the design
/// has now (its parts deleted, or a weld on a sketch) is in no component: those are named in the warning given back.
fn keep_in_components(s: &Session, chosen: &mut Vec<&WeldRecord>, asked: &[String]) -> Result<Option<String>> {
    let mut roots = BTreeSet::new();
    for key in asked {
        let found = s.doc.resolve_component(key).map_err(|e| bad(CMD, e.to_string()))?;
        roots.insert(found.ok_or_else(|| bad(CMD, format!("`components`: no component `{key}`")))?);
    }
    // (the design itself holds them all)
    if roots.contains(&0) {
        return Ok(None);
    }
    let inside = s.doc.components_within(&roots);
    let world = s.world_state()?;
    let nowhere: Vec<String> = chosen.iter().filter(|weld| !bodies_of(weld).any(|name| world.body(name).is_some())).map(|weld| weld.name()).collect();
    chosen.retain(|weld| bodies_of(weld).any(|name| world.body(name).is_some_and(|b| inside.contains(&b.component))));
    Ok((!nowhere.is_empty()).then(|| {
        let more = nowhere.len().saturating_sub(NAMED);
        let named = nowhere.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!("on no body the design has now, so in no component's list: {named}{more}")
    }))
}

impl Session {
    /// The welds [`CMD`] lists for `component`: those on a body in it, or in a component inside it.
    pub fn welds_in_component(&self, component: u64) -> BTreeSet<u64> {
        let Ok(world) = self.world_state() else { return BTreeSet::new() };
        let inside = self.doc.components_within(&BTreeSet::from([component]));
        let there = |weld: &&WeldRecord| bodies_of(weld).any(|name| world.body(name).is_some_and(|b| inside.contains(&b.component)));
        self.doc.welds.iter().filter(there).map(|weld| weld.id).collect()
    }

    /// The components with a weld on a body in them, or in a component inside them: what [`CMD`] can be narrowed to, by id
    /// and name, in the design's order.
    pub fn welded_components(&self) -> Vec<(u64, String)> {
        let Ok(world) = self.world_state() else { return Vec::new() };
        let parents: BTreeMap<u64, u64> = self.doc.components.iter().map(|c| (c.id, c.parent)).collect();
        let mut welded = BTreeSet::new();
        for name in self.doc.welds.iter().flat_map(bodies_of) {
            let mut next = world.body(name).map(|b| b.component);
            while let Some(id) = next.filter(|id| *id != 0 && welded.insert(*id)) {
                next = parents.get(&id).copied();
            }
        }
        self.doc.components.iter().filter(|c| welded.contains(&c.id)).map(|c| (c.id, c.name.clone())).collect()
    }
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
    let mut chosen = chosen(&s.doc.welds, &request)?;
    let mut nowhere = None;
    if let Some(asked) = &request.components {
        nowhere = keep_in_components(s, &mut chosen, asked)?;
    }
    // Built only when asked for: the chosen welds, on a copy of the design.
    let statuses: Option<Vec<WeldStatusEntry>> = if request.with_status || request.statuses.is_some() {
        let mut doc = (*s.doc).clone();
        doc.welds = chosen.iter().map(|weld| (*weld).clone()).collect();
        Some(super::weld::statuses_of(s, doc, CMD)?)
    } else {
        None
    };
    let status_of = |weld: &WeldRecord| statuses.as_ref().and_then(|all| all.iter().find(|status| status.id == weld.id));
    let mut read_welds = Vec::new();
    // (a model that cannot be placed lays no weld: the list is then what the records hold)
    let world = s.world_state().ok();
    for w in chosen {
        if w.suppressed && matches!(request.report, WeldReport::Filler | WeldReport::NdtLots | WeldReport::Table) {
            continue;
        }
        let status = status_of(w);
        if request.statuses.as_ref().is_some_and(|wanted| !status.is_some_and(|status| wanted.contains(&status.status))) {
            continue;
        }
        let along = reads_beads(&w.settings);
        let counted = counts_tacks(&w.settings) || matches!(w.settings.weld_type.as_str(), "spot" | "stud");
        let read = world.as_ref().filter(|_| along || counted);
        let laid = read.and_then(|world| s.weld_laid_on(w.id, world));
        let read = read.map(|world| s.without_its_bodies(w.id, world));
        let read = read.as_ref();
        let lengths =
            read.filter(|_| along).zip(laid.as_ref()).map(|(world, built)| lengths_of(&crate::weld_beads::deposited_only(&w.settings), world, built));
        let runs = read.zip(laid.as_ref()).map(|(world, built)| {
            let parts: Vec<(&str, &solidcraft_doc::kernel::Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            sizes_of_runs(&w.settings, &parts, built, lengths)
        });
        read_welds.push((w, laid, lengths, status, runs.unwrap_or_default()));
    }
    // (as long as they are, but weighed without the metal of a weld made before them: cut once the lengths are read)
    if let Some(world) = &world {
        let weighed = read_welds.iter_mut().filter(|(w, ..)| w.settings.density.is_some());
        s.leave_shared(weighed.filter_map(|(w, laid, ..)| Some((w.id, laid.as_mut()?))).collect(), world);
    }
    let class = s.doc.weld_execution_class.map(|c| c.name().to_owned());
    let listed = read_welds.into_iter().map(|(w, laid, lengths, status, runs)| {
        let mut listed = entry(w, laid.as_ref(), lengths, status, class.clone());
        listed.symbol_text = s.weld_symbol_text(w.id);
        listed.sides.iter_mut().zip(runs).for_each(|(side, runs)| side.runs = runs);
        listed
    });
    let entries: Vec<_> = listed.collect();
    let welds = entries.len();
    let (mut text, rows) = match format {
        _ if request.report == WeldReport::Inspection => reports::inspection(&s.doc, world.as_deref(), entries, format)?,
        _ if request.report == WeldReport::Filler => reports::filler(&entries, format)?,
        _ if request.report == WeldReport::NdtLots => reports::ndt_lots(&entries, s.doc.weld_execution_class, format)?,
        _ if request.report == WeldReport::Table => {
            let parts_kg = if narrows(&request) { None } else { reports::parts_mass(&s.doc, &s.model.state()) };
            reports::table(&entries, &s.converted_welds(), parts_kg, format)?
        }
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
    let mut reply = WeldExported { format, welds, rows, path: None, text: None, param_warnings: nowhere.into_iter().collect() };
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
