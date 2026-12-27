//! The tap drill family's rows of the database's files, `all/tap-drills-iso.csv`, `all/tap-drills-unified.csv`
//! and the tap drill columns of `catalogue/threads.csv`, for the oracle tests.
//!
//! Compiled for the tests only: what is here exists only because of how the database wrote its files (its names
//! of the tables and readings, its notes, its spelling of a thread, the series label of a line). A program that
//! uses the kernel has no need of it.

use super::{
    handbook_thread, Class, Drill, Editions, HandbookThread, Of, Series, Thread, HANDBOOK,
};
use crate::error::threads::ThreadFailure;
use crate::threads::num::{format_g, py_round};
use crate::threads::oracle::{Cell, Row};
use crate::threads::{
    acme, buttress, hose, knuckle, metric, pg, pipe, square, sti, trapezoidal, unified, unj,
    whitworth,
};
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation a failure of this module names.
const OP: &str = "threads::tap_drills::oracle";

const ARITH: ThreadFailure = ThreadFailure::Arithmetic {
    what: "a tap drill row",
};

// ---------------------------------------------------------------------------------------------------------------
// all/tap-drills-iso.csv
// ---------------------------------------------------------------------------------------------------------------

/// The column `thread_system` (`build_limits.tap_drills_iso`).
pub const fn thread_system(s: Series) -> &'static str {
    match s {
        Series::MetricCoarse => "ISO metric coarse",
        Series::MetricFine => "ISO metric fine",
        Series::Unc => "UNC",
        Series::Unf => "UNF",
        Series::G => "G (ISO 228)",
        Series::Rp => "Rp (ISO 7)",
        Series::Handbook => "",
    }
}

/// The column `read_in` of the ISO file.
pub const ISO_READ_IN: &str = "ISO 2306:1972";

/// The note `iso_tapdrills.py` writes beside a drill the standard marks (`iso_tapdrills.MARKED`).
pub const MARKED_NOTE: &str =
    "the drill is marked: not shown in ISO/R 235 (the list of drill diameters of its day)";

/// Two cells of ISO 2306 the database's reader found printed oddly (`iso_tapdrills.ODD`). They are limits of the
/// minor diameter, which are not in the drill files, but the notes stand in the rows of these threads.
/// (series, size as the series holds it, note)
pub const ODD_NOTES: [(Series, u32, &str); 2] = [
    (
        Series::G,
        6,
        "the standard prints 16.395 for the upper limit of this thread's minor diameter; the lower limit plus the tolerance of this pitch (0.445, as for 1/4) gives 15.395, which is what ISO 228-1 has",
    ),
    (
        Series::Unf,
        1900,
        "the standard prints the upper limit of the minor diameter for class 3B (4.168) above that for class 2B (4.166)",
    ),
];

fn size_key(t: Thread) -> u32 {
    match t.of() {
        Of::Metric(m) => m.diameter_hundredths(),
        Of::Unified(u) => u.size().ten_thousandths(),
        Of::Pipe(p) => p.size().in_sixteenths(),
    }
}

fn iso_note(t: Thread, d: &Drill) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if d.not_in_iso_r_235 {
        parts.push(MARKED_NOTE);
    }
    if let Some(&(_, _, n)) = ODD_NOTES
        .iter()
        .find(|(s, k, _)| *s == t.series() && *k == size_key(t))
    {
        parts.push(n);
    }
    parts.join("; ")
}

/// The designation as `iso_tapdrills.py` writes it: `M8`, `M8x1`, `#1-64 UNC`, `1 1/8-7 UNC`, `2-4 1/2 UNC`,
/// `G 1/8`, `Rp 1/8` (each family's own spelling).
pub fn iso_designation(t: Thread) -> String {
    t.designation()
}

/// The rows of `all/tap-drills-iso.csv` in its order, as `build_limits.tap_drills_iso` writes them. Key:
/// `thread_system|designation`.
pub fn iso_file_rows() -> crate::Result<Vec<Row>> {
    let arith = || SolidError::new(OP, ARITH);
    let mut rows = Vec::new();
    for s in Series::ALL {
        let Some(table) = s.iso_table() else { continue };
        for t in s.threads() {
            let d = t.drills(Class::Iso)?.into_iter().next().ok_or_else(arith)?;
            let b = t.basic()?;
            let des = iso_designation(t);
            let mut r = Row::new(format!("{}|{des}", thread_system(s)));
            r.push("thread_system", Cell::text(thread_system(s)));
            r.push("designation", Cell::text(des));
            let (nominal, tpi, pitch) = match t.of() {
                Of::Metric(m) => (
                    format_g(m.diameter()).ok_or_else(arith)?,
                    Cell::Empty,
                    m.pitch(),
                ),
                Of::Unified(u) => (
                    u.nominal(),
                    Cell::Number(u.tpi()),
                    py_round(25.4 / u.tpi(), 5).ok_or_else(arith)?,
                ),
                Of::Pipe(p) => (
                    p.size().label(pipe::Spelling::Spaced),
                    Cell::Number(p.tpi()),
                    py_round(25.4 / p.tpi(), 5).ok_or_else(arith)?,
                ),
            };
            r.push("nominal", Cell::text(nominal));
            r.push("major_diameter_mm", Cell::Number(b.major));
            r.push("tpi", tpi);
            r.push("pitch_mm", Cell::Number(pitch));
            r.push("drill_mm", Cell::Number(d.diameter));
            r.push(
                "percent_of_thread",
                Cell::number(d.percent_of_thread.map(|p| p as f64)),
            );
            r.push("table", Cell::Number(f64::from(table)));
            r.push("read_in", Cell::text(ISO_READ_IN));
            r.push("note", Cell::text(iso_note(t, &d)));
            rows.push(r);
        }
    }
    Ok(rows)
}

// ---------------------------------------------------------------------------------------------------------------
// all/tap-drills-unified.csv
// ---------------------------------------------------------------------------------------------------------------

/// The column `read_in`: the readings that have a line, as `build_limits.tap_drills` joins them.
pub const fn read_in(e: Editions) -> &'static str {
    match e {
        Editions::Both => "Handbook H28 (1969), tables A3.1 and A3.2; FED-STD-H28/2B (1991), tables II.A.1 and II.A.2",
        Editions::Only1969 => "Handbook H28 (1969), tables A3.1 and A3.2",
        Editions::Only1991 => "FED-STD-H28/2B (1991), tables II.A.1 and II.A.2",
    }
}

/// The note of a line only the 1991 reading has and found without a hole (`fed_unified.drill_lines`).
pub const NO_HOLE_NOTE: &str =
    "drill and its percentage only; the table gives no probable hole here, or it was not read";
/// The note of a line only the 1991 reading has whose hole was not read: the hole is the drill plus the oversize
/// the table gives the same drill on its other lines (`fed_unified.drill_lines`).
pub const HOLE_FROM_OTHER_LINES_NOTE: &str =
    "hole not read on this line; drill plus the oversize of the same drill's other lines";
/// The two lines of that kind: (size in ten-thousandths of an inch, threads per inch in halves, class, drill in
/// ten-thousandths): 1-14 and 1-1/16-16, both in table II.A.1 (`primary/fed_unified.json`).
pub const HOLE_FROM_OTHER_LINES: [(u32, u32, Class, u32); 2] = [
    (10000, 28, Class::B1And2B, 9219),
    (10625, 32, Class::B1And2B, 10000),
];

/// The database's label of a thread's line: `#0-80`, `1-1/8-7`, `2-4.5` (`h28_tapdrills.py`: the size as the
/// handbook writes it, then `f"{tpi:g}"`).
pub fn thread_label(t: unified::Thread) -> crate::Result<String> {
    let tpi = format_g(t.tpi()).ok_or_else(|| SolidError::new(OP, ARITH))?;
    Ok(format!(
        "{}-{tpi}",
        t.size().label(unified::Spelling::Hyphenated)
    ))
}

/// The column `series`: the series of `primary/h28_unified.json` that list the size and pitch, joined by `/`
/// (`UNC/4UN`: a constant-pitch series' own table lists the UNC, UNF and UNEF threads of its pitch in its range),
/// and `UNS` for a special thread (`fed_unified.py` adds the collected special threads it finds).
pub fn series_label(t: unified::Thread) -> String {
    use unified::Series as U;
    let pair = (t.size(), t.tpi_exact());
    let names: Vec<&str> = U::ALL
        .into_iter()
        .filter(|&s| s != U::Uns)
        .filter(|&s| {
            unified::Thread::new(s, pair.0, pair.1).is_some()
                || (s.constant_pitch().is_some() && s.table_pairs().contains(&pair))
        })
        .map(U::name)
        .collect();
    if names.is_empty() {
        U::Uns.name().to_string()
    } else {
        names.join("/")
    }
}

fn line_note(h: &HandbookThread, class: Class, d: &Drill, drill: u32) -> &'static str {
    if d.editions != Some(Editions::Only1991) {
        return "";
    }
    if d.probable_hole.is_none() {
        return NO_HOLE_NOTE;
    }
    if HOLE_FROM_OTHER_LINES
        .iter()
        .any(|&(s, t, c, x)| s == h.size && t == h.tpi_halves && c == class && x == drill)
    {
        return HOLE_FROM_OTHER_LINES_NOTE;
    }
    ""
}

/// The rows of `all/tap-drills-unified.csv` in its order (by size, threads per inch, table and drill), as
/// `build_limits.tap_drills` writes them. Key: `thread|classes|drill_in`.
pub fn unified_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for h in &HANDBOOK {
        let u = handbook_thread(h)?;
        let t = Thread::new(Series::Handbook, Of::Unified(u))
            .ok_or_else(|| SolidError::new(OP, ARITH))?;
        let label = thread_label(u)?;
        let series = series_label(u);
        for (class, lines) in [(Class::B1And2B, h.table_a3_1), (Class::B3, h.table_a3_2)] {
            if lines.is_empty() {
                continue;
            }
            let drills = t.drills(class)?;
            for (d, &(drill, _)) in drills.iter().zip(lines) {
                let mut r = Row::new(format!("{label}|{}|{:?}", class.name(), d.diameter));
                r.push("thread", Cell::text(label.clone()));
                r.push("nominal_in", Cell::Number(u.diameter_in()));
                r.push("tpi", Cell::Number(u.tpi()));
                r.push("series", Cell::text(series.clone()));
                r.push("classes", Cell::text(class.name()));
                r.push(
                    "drill_fraction",
                    Cell::text(d.fraction.clone().unwrap_or_default()),
                );
                r.push("drill_in", Cell::Number(d.diameter));
                r.push("drill_mm", Cell::Number(d.diameter_mm));
                r.push(
                    "percent_of_thread",
                    Cell::number(d.percent_of_thread.map(|p| p as f64)),
                );
                r.push("probable_oversize_in", Cell::number(d.probable_oversize));
                r.push("probable_hole_in", Cell::number(d.probable_hole));
                r.push("probable_hole_mm", Cell::number(d.probable_hole_mm));
                r.push(
                    "percent_of_thread_at_probable_hole",
                    Cell::number(d.percent_at_probable_hole.map(|p| p as f64)),
                );
                r.push("read_in", Cell::text(d.editions.map_or("", read_in)));
                r.push("note", Cell::text(line_note(h, class, d, drill)));
                rows.push(r);
            }
        }
    }
    Ok(rows)
}

// ---------------------------------------------------------------------------------------------------------------
// catalogue/threads.csv, the columns tap_drill_mm, tap_drill_from, tap_drills_in
// ---------------------------------------------------------------------------------------------------------------

/// The catalogue's items in its order (`build_all.CHECKLIST`).
pub const CATALOGUE_ORDER: [&str; 29] = [
    "ISO metric coarse (M)",
    "ISO metric fine (M)",
    "MJ",
    "UNC",
    "UNF",
    "UNEF",
    "UN constant pitch",
    "UNS special sizes",
    "UNJ",
    "NPT",
    "NPTF",
    "NPSM",
    "NPSL",
    "NPSH",
    "BSPP (G)",
    "BSPT (R, Rp, Rc)",
    "Pg",
    "Acme",
    "Stub Acme",
    "Trapezoidal (Tr)",
    "Square",
    "Buttress, metric (DIN 513)",
    "Buttress, inch (ANSI B1.9)",
    "Whitworth BSW",
    "Whitworth BSF",
    "BA",
    "Knuckle (Rd, DIN 405)",
    "STI, inch",
    "STI, metric",
];

/// The items whose catalogue drill a family's own rule gives: Pg, whose drill is d1 rounded half up to 0.1 mm
/// (`rule_noformula.t_pg_sizes`: "Tap drill = d1 rounded to 0.1 mm"; [`pg::Basic::tap_drill`]). The database took
/// those drills from the publishers' table, and `build_catalogue.drill_from` labels every drill that is not ISO
/// 2306's `collected` ([`FROM_COLLECTED`]), so these rows say `collected` although the rule gives every one of them.
pub const ITEMS_WITH_A_RULE_DRILL: [&str; 1] = [pg::oracle::CATALOGUE_ITEM];

/// The column `tap_drill_from` for a drill of ISO 2306 (`build_catalogue.drill_from`).
pub const FROM_ISO: &str = "ISO 2306:1972";
/// The column `tap_drill_from` for any other drill (`build_catalogue.drill_from`: a figure collected from a
/// publisher's chart, or a drill the collection took from a publisher's table).
pub const FROM_COLLECTED: &str = "collected";
/// The file names of `tap_drills_in` (`build_catalogue.drills_in`).
pub const UNIFIED_FILE: &str = "tap-drills-unified.csv";
/// See [`UNIFIED_FILE`].
pub const ISO_FILE: &str = "tap-drills-iso.csv";

/// What the catalogue's tap drill columns say of a thread.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogueDrill {
    /// The ISO 2306 drill the database puts in `tap_drill_mm`: only on the rows of the metric and G threads
    /// (`iso_tapdrills.py` corrects those rows of the collection; a unified row keeps its collected figure).
    pub iso_drill_mm: Option<f64>,
    /// The drill a family's own rule gives, for the items of [`ITEMS_WITH_A_RULE_DRILL`] (the Pg drill,
    /// [`pg::Basic::tap_drill`]); the database labels it `collected`.
    pub rule_drill_mm: Option<f64>,
    /// The column `tap_drills_in`.
    pub drills_in: String,
}

fn text_of(r: &Row, column: &str) -> String {
    match r.get(column) {
        Some(Cell::Text(s)) => s.clone(),
        _ => String::new(),
    }
}

/// The tap drill columns of a catalogue row, by its item and designation: the unified threads that have lines in
/// the handbook's tables are in `tap-drills-unified.csv`; the threads of ISO 2306's tables in `tap-drills-iso.csv`,
/// and an R thread whose Rp is there too (`build_catalogue.drills_in`: "for an R thread the file has the drill of
/// the parallel internal thread Rp of its size"). No thread of the buttress, hose (NPSH), knuckle, Pg or square
/// families is in either file, and none but Pg has a drill: the collection holds none for them.
pub fn catalogue_drill(item: &str, designation: &str) -> crate::Result<CatalogueDrill> {
    let mut files: Vec<&str> = Vec::new();
    let mut iso_drill_mm = None;
    let mut rule_drill_mm = None;
    let iso_of = |s: Series, of: Of| -> crate::Result<Option<f64>> {
        match Thread::new(s, of) {
            Some(t) => Ok(t.drills(Class::Iso)?.first().map(|d| d.diameter)),
            None => Ok(None),
        }
    };
    let unified_items = unified::oracle::CATALOGUE_ITEMS
        .iter()
        .any(|(i, _)| *i == item);
    if unified_items {
        let u = unified::Thread::from_designation(designation)?;
        if Thread::new(Series::Handbook, Of::Unified(u)).is_some() {
            files.push(UNIFIED_FILE);
        }
        let on_iso = [Series::Unc, Series::Unf]
            .into_iter()
            .map(|s| iso_of(s, Of::Unified(u)))
            .collect::<Result<Vec<_>, _>>()?;
        if on_iso.iter().any(Option::is_some) {
            files.push(ISO_FILE);
        }
    } else if item == "ISO metric coarse (M)" || item == "ISO metric fine (M)" {
        if let Ok(m) = metric::Thread::from_designation(designation) {
            for s in [Series::MetricCoarse, Series::MetricFine] {
                if let Some(d) = iso_of(s, Of::Metric(m))? {
                    iso_drill_mm = Some(d);
                    files.push(ISO_FILE);
                }
            }
        }
    } else if item == "BSPP (G)" || item == "BSPT (R, Rp, Rc)" {
        let p = pipe::Thread::from_designation(designation)?;
        let rp = match p.series() {
            pipe::Series::R => pipe::Thread::new(pipe::Series::Rp, p.size()),
            _ => Some(p),
        };
        for s in [Series::G, Series::Rp] {
            let Some(rp) = rp else { continue };
            if let Some(d) = iso_of(s, Of::Pipe(rp))? {
                if s == Series::G {
                    iso_drill_mm = Some(d);
                }
                files.push(ISO_FILE);
            }
        }
    } else if ITEMS_WITH_A_RULE_DRILL.contains(&item) {
        rule_drill_mm = Some(
            pg::Thread::from_designation(designation)?
                .basic()?
                .tap_drill,
        );
    }
    Ok(CatalogueDrill {
        iso_drill_mm,
        rule_drill_mm,
        drills_in: files.join("; "),
    })
}

/// The tap drill columns of every row of the catalogue, in its order. Key: `item|designation`. `tap_drill_mm` is
/// the ISO 2306 drill (`tap_drill_from` then says `ISO 2306:1972`), the drill of a family's rule (Pg, which the
/// database labels `collected`), or empty (`tap_drill_from` empty too). Any other row whose drill the collection
/// holds (`collected`) has a publisher's figure the library does not give: the library leaves its drill empty, and
/// the test names those two cells for those rows.
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut all: Vec<Row> = Vec::new();
    for rows in [
        metric::oracle::catalogue_rows()?,
        unified::oracle::catalogue_rows()?,
        unj::oracle::catalogue_rows()?,
        pipe::oracle::catalogue_rows()?,
        acme::oracle::catalogue_rows()?,
        trapezoidal::oracle::catalogue_rows()?,
        whitworth::oracle::catalogue_rows()?,
        sti::oracle::catalogue_rows()?,
        hose::oracle::catalogue_rows()?,
        pg::oracle::catalogue_rows()?,
        square::oracle::catalogue_rows()?,
        buttress::oracle::catalogue_rows()?,
        knuckle::oracle::catalogue_rows()?,
    ] {
        all.extend(rows);
    }
    let order = |r: &Row| {
        CATALOGUE_ORDER
            .iter()
            .position(|i| *i == text_of(r, "item"))
            .unwrap_or(CATALOGUE_ORDER.len())
    };
    all.sort_by_key_erased(order);
    let mut out = Vec::with_capacity(all.len());
    for r in all {
        let c = catalogue_drill(&text_of(&r, "item"), &text_of(&r, "designation"))?;
        let mut row = Row::new(r.key.clone());
        let from = match (c.iso_drill_mm, c.rule_drill_mm) {
            (Some(_), _) => FROM_ISO,
            (None, Some(_)) => FROM_COLLECTED,
            (None, None) => "",
        };
        row.push(
            "tap_drill_mm",
            Cell::number(c.iso_drill_mm.or(c.rule_drill_mm)),
        );
        row.push("tap_drill_from", Cell::text(from));
        row.push("tap_drills_in", Cell::text(c.drills_in));
        out.push(row);
    }
    Ok(out)
}
