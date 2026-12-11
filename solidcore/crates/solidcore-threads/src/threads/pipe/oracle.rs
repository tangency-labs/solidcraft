//! What exists only to reproduce the database's files: the rows of `all/limits-pipe-g.csv`,
//! `all/limits-pipe-r.csv`, `all/limits-pipe-npt.csv`, `all/limits-pipe-straight.csv` and the pipe rows of
//! `catalogue/threads.csv`, the database's spellings and ids, its free-text columns, the order its files list the
//! threads in, and the precision its collection stored a pitch with.

use super::american::{self, AngleOn, GaugePlane};
use super::iso;
use super::{float, Class, Series, Size, Spelling, Thread, ARITH};
use crate::threads::num::{mm_as_written, py_round, Ratio, Tie};
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::types::Side;
use crate::SolidError;

const OP: &str = "threads::pipe::oracle";

fn arith() -> SolidError {
    SolidError::new(OP, ARITH)
}

// ---------------------------------------------------------------------------------------------------------------
// Spellings, ids and order
// ---------------------------------------------------------------------------------------------------------------

/// The designation as the database spells it, which follows how each series entered the database: `1/16 NPT`
/// (no threads per inch), `1-11.5 NPTF`, `1-11.5 NPSC`, `1-11.5 NPSI` (threads per inch as a decimal),
/// `1-11 1/2 NPSM`, `1-11 1/2 NPSL`, `1-11 1/2 NPSF` (as a mixed number), `G 1 1/4`, `R 1 1/4`. Rc and Rp rows name
/// their size by the R designation in the column `designation` and by their own in `thread`.
pub fn designation(t: Thread) -> String {
    let nom = t.size().label(Spelling::Hyphenated);
    let halves = american::tpi_halves(t.size()).unwrap_or(0);
    let decimal = if halves % 2 == 1 {
        format!("{}.5", halves / 2)
    } else {
        (halves / 2).to_string()
    };
    match t.series() {
        Series::G | Series::R | Series::Rc | Series::Rp => t.designation(),
        Series::Npt => format!("{nom} NPT"),
        Series::Nptf | Series::Npsc | Series::Npsi => {
            format!("{nom}-{decimal} {}", t.series().name())
        }
        Series::Npsm | Series::Npsl | Series::Npsf => {
            format!(
                "{nom}-{} {}",
                american::tpi_label(halves),
                t.series().name()
            )
        }
    }
}

/// The database's `family_id` and `series` of a thread.
pub fn ids(series: Series) -> (&'static str, &'static str) {
    match series {
        Series::G => ("pipe_g", "parallel"),
        Series::R | Series::Rc | Series::Rp => ("pipe_r", "taper_r"),
        Series::Npt => ("pipe_npt", "pipe_taper"),
        Series::Nptf => ("pipe_us_other", "nptf"),
        Series::Npsm => ("pipe_us_other", "npsm"),
        Series::Npsl => ("pipe_us_other", "npsl"),
        Series::Npsc => ("pipe_us_other", "npsc"),
        Series::Npsf => ("pipe_us_other", "npsf"),
        Series::Npsi => ("pipe_us_other", "npsi"),
    }
}

/// The order of the NPTF sizes in the database's list (`threads-master.json`), which the limits file follows:
/// 1/8 to 3 in as collected, then 1/16, added from the handbook (sixteenths). The collected 4-8 NPTF row is not in
/// the handbook's table and has no limits.
pub const NPTF_MASTER_ORDER: [u32; 12] = [2, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48, 1];

/// The order of the NPSI sizes in the database's list: 1/16 and 1/4 to 3/4 from the scan's text, then 1/8 and 1,
/// which the page image added (sixteenths).
pub const NPSI_MASTER_ORDER: [u32; 7] = [1, 4, 6, 8, 12, 2, 16];

/// The order of the straight series in `limits-pipe-straight.csv` (the order of `threads-master.json`).
pub const STRAIGHT_SERIES_ORDER: [Series; 5] = [
    Series::Npsf,
    Series::Npsi,
    Series::Npsm,
    Series::Npsc,
    Series::Npsl,
];

fn ordered(series: Series, order: &[u32]) -> Vec<Thread> {
    order
        .iter()
        .filter_map(|&n| Thread::new(series, Size::sixteenths(n)))
        .collect()
}

fn in_master_order(series: Series) -> Vec<Thread> {
    match series {
        Series::Nptf => ordered(series, &NPTF_MASTER_ORDER),
        Series::Npsi => ordered(series, &NPSI_MASTER_ORDER),
        _ => series.threads(),
    }
}

fn num(x: f64) -> Cell {
    Cell::Number(x)
}

fn opt(x: Option<f64>) -> Cell {
    Cell::number(x)
}

fn ex(x: Option<Ratio>) -> crate::Result<Cell> {
    float(x).map(Cell::Number)
}

// ---------------------------------------------------------------------------------------------------------------
// limits-pipe-g.csv
// ---------------------------------------------------------------------------------------------------------------

/// The note of an internal G row.
pub const G_INTERNAL_NOTE: &str =
    "the internal thread has one class; its major diameter has no upper limit in the table";
/// The note of an external G row.
pub const G_EXTERNAL_NOTE: &str =
    "the minor diameter of the external thread has no lower limit in the table";

/// Every row of `all/limits-pipe-g.csv` (`build_limits.pipe_g_rows`): per size the internal thread, then classes A
/// and B. Key: designation, class, side.
pub fn limits_g_rows() -> crate::Result<Vec<Row>> {
    let mut out = Vec::new();
    for t in Series::G.threads() {
        for class in [Class::Internal, Class::A, Class::B] {
            let l = t.limits(class)?;
            let cls = if class == Class::Internal {
                ""
            } else {
                class.name()
            };
            let side = class.side().as_csv();
            let mut r = Row::new(format!("{}|{cls}|{side}", t.designation()));
            r.push("family_id", Cell::text("pipe_g"));
            r.push("series", Cell::text("parallel"));
            r.push("designation", Cell::text(t.designation()));
            r.push("class", Cell::text(cls));
            r.push("side", Cell::text(side));
            for (stem, v) in l.limits.named() {
                r.push(mm_column(stem), opt(v));
            }
            r.push(
                "note",
                Cell::text(if class == Class::Internal {
                    G_INTERNAL_NOTE
                } else {
                    G_EXTERNAL_NOTE
                }),
            );
            out.push(r);
        }
    }
    Ok(out)
}

fn mm_column(stem: &str) -> &'static str {
    match stem {
        "major_max" => "major_max_mm",
        "major_min" => "major_min_mm",
        "pitch_max" => "pitch_max_mm",
        "pitch_min" => "pitch_min_mm",
        "minor_max" => "minor_max_mm",
        _ => "minor_min_mm",
    }
}

fn in_column(stem: &str) -> &'static str {
    match stem {
        "major_max" => "major_max_in",
        "major_min" => "major_min_in",
        "pitch_max" => "pitch_max_in",
        "pitch_min" => "pitch_min_in",
        "minor_max" => "minor_max_in",
        _ => "minor_min_in",
    }
}

// ---------------------------------------------------------------------------------------------------------------
// limits-pipe-r.csv
// ---------------------------------------------------------------------------------------------------------------

const TURNS_FIRST: &str =
    "the turns of thread are the standard's mandatory figure, the millimetres informative";

/// The note of an R row.
pub fn r_note() -> String {
    format!("the tolerance is on the gauge length, the distance of the gauge plane from the small end; {TURNS_FIRST}")
}

/// The note of an Rc row.
pub fn rc_note() -> String {
    format!(
        "the gauge plane lies half a pitch behind the face of the internally threaded part; the tolerance is on that position; {TURNS_FIRST}"
    )
}

/// The note of an Rp row.
pub const RP_NOTE: &str = "the diametral tolerance is the turns named times the pitch over 16, either way from the gauge diameters; the standard's table gives no limits for the major diameter";

const R_COLUMNS: [&str; 18] = [
    "gauge_length_mm",
    "gauge_length_max_mm",
    "gauge_length_min_mm",
    "tolerance_turns",
    "tolerance_mm",
    "useful_thread_min_mm",
    "useful_thread_min_at_longest_gauge_length_mm",
    "useful_thread_min_at_shortest_gauge_length_mm",
    "fitting_allowance_turns",
    "fitting_allowance_mm",
    "diametral_tolerance_mm",
    "pitch_max_mm",
    "pitch_min_mm",
    "minor_max_mm",
    "minor_min_mm",
    "form",
    "side",
    "note",
];

/// Every row of `all/limits-pipe-r.csv` (`build_limits.pipe_r_rows`): per size the rows R, Rc and Rp, each named
/// in the column `thread`; the column `designation` names the size's R row. Key: designation, thread.
pub fn limits_r_rows() -> crate::Result<Vec<Row>> {
    let mut out = Vec::new();
    for size in Series::R.sizes() {
        let r = iso::iso7(size)?;
        let b = r.basic;
        let name = |s: Series| {
            Thread::new(s, size)
                .map(Thread::designation)
                .ok_or_else(arith)
        };
        let des = name(Series::R)?;
        for series in [Series::R, Series::Rc, Series::Rp] {
            let thread = name(series)?;
            let mut row = Row::new(format!("{des}|{thread}"));
            row.push("family_id", Cell::text("pipe_r"));
            row.push("series", Cell::text("taper_r"));
            row.push("designation", Cell::text(des.clone()));
            row.push("thread", Cell::text(thread));
            row.push("major_gauge_mm", ex(Some(b.major))?);
            row.push("pitch_gauge_mm", ex(Some(b.pitch_diameter))?);
            row.push("minor_gauge_mm", ex(Some(b.minor))?);
            let mut cells: Vec<(&'static str, Cell)> = Vec::new();
            match series {
                Series::R => {
                    cells.push(("side", Cell::text("external")));
                    cells.push(("form", Cell::text("taper 1:16")));
                    cells.push(("gauge_length_mm", ex(Some(r.gauge))?));
                    cells.push(("gauge_length_max_mm", ex(Some(r.gauge_max))?));
                    cells.push(("gauge_length_min_mm", ex(Some(r.gauge_min))?));
                    cells.push(("tolerance_turns", Cell::text(r.t1.label())));
                    cells.push(("tolerance_mm", ex(Some(r.t1_mm))?));
                    cells.push(("useful_thread_min_mm", ex(Some(r.useful))?));
                    cells.push((
                        "useful_thread_min_at_longest_gauge_length_mm",
                        ex(Some(r.useful_max))?,
                    ));
                    cells.push((
                        "useful_thread_min_at_shortest_gauge_length_mm",
                        ex(Some(r.useful_min))?,
                    ));
                    cells.push(("fitting_allowance_turns", Cell::text(r.allowance.label())));
                    cells.push(("fitting_allowance_mm", ex(Some(r.allowance_mm))?));
                    cells.push(("note", Cell::text(r_note())));
                }
                Series::Rc => {
                    cells.push(("side", Cell::text("internal")));
                    cells.push(("form", Cell::text("taper 1:16")));
                    cells.push(("tolerance_turns", Cell::text(r.t2.label())));
                    cells.push(("tolerance_mm", ex(Some(r.t2_mm))?));
                    cells.push(("note", Cell::text(rc_note())));
                }
                _ => {
                    let l = iso::rp_limits(size)?;
                    cells.push(("side", Cell::text("internal")));
                    cells.push(("form", Cell::text("parallel")));
                    cells.push(("tolerance_turns", Cell::text(r.t2.label())));
                    cells.push(("diametral_tolerance_mm", opt(l.diametral_tolerance)));
                    cells.push(("pitch_max_mm", opt(l.limits.pitch_max)));
                    cells.push(("pitch_min_mm", opt(l.limits.pitch_min)));
                    cells.push(("minor_max_mm", opt(l.limits.minor_max)));
                    cells.push(("minor_min_mm", opt(l.limits.minor_min)));
                    cells.push(("note", Cell::text(RP_NOTE)));
                }
            }
            for c in R_COLUMNS {
                let cell = cells
                    .iter()
                    .find(|(k, _)| *k == c)
                    .map_or(Cell::Empty, |(_, v)| v.clone());
                row.push(c, cell);
            }
            out.push(row);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// limits-pipe-npt.csv
// ---------------------------------------------------------------------------------------------------------------

/// The text of the column `gauged_at`.
pub fn gauged_at(g: GaugePlane) -> &'static str {
    match g {
        GaugePlane::EndOfPipe => {
            "the end of the pipe (basic pitch diameter E0): the face of the ring gauge is flush with it at basic size"
        }
        GaugePlane::EndOfFitting => {
            "the end of the fitting, or the bottom of its chamfer (basic pitch diameter E1): the notch of the plug gauge is flush with it at basic size"
        }
    }
}

/// The text of the column `pitch_limits_are`.
pub const PITCH_LIMITS_ARE: &str = "one turn of the working gauge either way, as a diameter, for a thread of basic taper (not limits of size the handbook prints)";

/// The text of the column `angle_tolerance_on`.
pub fn angle_on(a: AngleOn) -> &'static str {
    match a {
        AngleOn::Angle60 => "the 60 degree angle of the thread",
        AngleOn::HalfAngle30 => "the 30 degree half angle of the thread",
    }
}

/// The note of a row of `limits-pipe-npt.csv`: the lead notes of tables VII.3 and VIII.1 and the note to the 8
/// threads per inch flats of table VIII.2, by series and threads per inch (half threads).
pub fn npt_note(series: Series, tpi_halves: u32) -> &'static str {
    match (series, tpi_halves) {
        (Series::Npt, h) if h <= 28 => {
            "where the effective thread is longer than 1 in the lead tolerance is 0.003 in per inch"
        }
        (Series::Nptf, 23) => {
            "a thread of special length greater than 1 in takes the lead tolerance of the 2 1/2 in size (0.0040, and not more than 0.003 in in any inch)"
        }
        (Series::Nptf, 16) => {
            "the lead shall not be out by more than 0.003 in in any inch of thread length; the handbook doubts that the flat widths of 8 threads per inch are practicable in hard materials"
        }
        _ => "",
    }
}

/// Every row of `all/limits-pipe-npt.csv` (`build_limits.taper_npt_rows`): NPT in size order, then NPTF in the
/// database's order ([`NPTF_MASTER_ORDER`]), each size external then internal. Key: series, designation, side.
pub fn limits_npt_rows() -> crate::Result<Vec<Row>> {
    let mut out = Vec::new();
    for series in [Series::Npt, Series::Nptf] {
        let (fid, sid) = ids(series);
        for t in in_master_order(series) {
            let halves = american::tpi_halves(t.size()).ok_or_else(arith)?;
            let des = designation(t);
            for side in [Side::External, Side::Internal] {
                let tol = american::taper(series, t.size(), side)?;
                let f = tol.form;
                let mut r = Row::new(format!("{sid}|{des}|{}", side.as_csv()));
                r.push("family_id", Cell::text(fid));
                r.push("series", Cell::text(sid));
                r.push("designation", Cell::text(des.clone()));
                r.push("class", Cell::text(""));
                r.push("side", Cell::text(side.as_csv()));
                r.push("gauged_at", Cell::text(gauged_at(tol.gauged_at)));
                r.push("tolerance_turns", num(f64::from(tol.tolerance_turns)));
                r.push("pitch_limits_are", Cell::text(PITCH_LIMITS_ARE));
                r.push("pitch_basic_in", num(tol.pitch_basic));
                r.push("pitch_max_in", num(tol.pitch_max));
                r.push("pitch_min_in", num(tol.pitch_min));
                r.push("pitch_basic_mm", opt(mm_as_written(tol.pitch_basic)));
                r.push("pitch_max_mm", opt(mm_as_written(tol.pitch_max)));
                r.push("pitch_min_mm", opt(mm_as_written(tol.pitch_min)));
                r.push("taper_basic_in_per_ft", num(tol.taper_basic_in_per_ft));
                r.push("taper_max_in_per_ft", num(f.taper_max));
                r.push("taper_min_in_per_ft", num(f.taper_min));
                r.push("thread_height_max_in", num(f.thread_height_max));
                r.push("thread_height_min_in", num(f.thread_height_min));
                r.push("crest_truncation_min_in", num(f.crest_truncation_min));
                r.push("crest_truncation_max_in", num(f.crest_truncation_max));
                r.push("root_truncation_min_in", num(f.root_truncation_min));
                r.push("root_truncation_max_in", num(f.root_truncation_max));
                r.push("crest_flat_min_in", num(f.crest_flat_min));
                r.push("crest_flat_max_in", num(f.crest_flat_max));
                r.push("root_flat_min_in", num(f.root_flat_min));
                r.push("root_flat_max_in", num(f.root_flat_max));
                r.push("lead_tolerance_in", num(f.lead_tolerance));
                r.push("angle_tolerance_deg", num(f.angle_tolerance_deg));
                r.push("angle_tolerance_on", Cell::text(angle_on(f.angle_on)));
                r.push("note", Cell::text(npt_note(series, halves)));
                out.push(r);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// limits-pipe-straight.csv
// ---------------------------------------------------------------------------------------------------------------

/// Every row of `all/limits-pipe-straight.csv` (`build_limits.pipe_straight_rows`): NPSF, NPSI, NPSM, NPSC, NPSL
/// in the database's order, NPSM 2A and 2B, NPSL external and internal, the others internal only. The millimetres
/// are the inch values as the database writes them (`round(v * 25.4, 4)`; the allowance has none). Key: series,
/// designation, side.
pub fn limits_straight_rows() -> crate::Result<Vec<Row>> {
    let mut out = Vec::new();
    for series in STRAIGHT_SERIES_ORDER {
        let (fid, sid) = ids(series);
        for t in in_master_order(series) {
            let des = designation(t);
            for class in t.classes() {
                let l = t.limits(class)?;
                let cls = match class {
                    Class::A2 | Class::B2 => class.name(),
                    _ => "",
                };
                let side = class.side().as_csv();
                let mut r = Row::new(format!("{sid}|{des}|{side}"));
                r.push("family_id", Cell::text(fid));
                r.push("series", Cell::text(sid));
                r.push("designation", Cell::text(des.clone()));
                r.push("class", Cell::text(cls));
                r.push("side", Cell::text(side));
                r.push("allowance_in", opt(l.allowance));
                for (stem, v) in l.limits.named() {
                    r.push(in_column(stem), opt(v));
                }
                for (stem, v) in l.limits.named() {
                    r.push(mm_column(stem), opt(v.and_then(mm_as_written)));
                }
                r.push("length_of_engagement_basis", Cell::Empty);
                out.push(r);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// catalogue/threads.csv
// ---------------------------------------------------------------------------------------------------------------

/// The catalogue's group of every pipe item.
pub const CATALOGUE_GROUP: &str = "2. Pipe and sealing threads";

/// The catalogue's items of this family, in the catalogue's order, with the series of each.
pub const CATALOGUE_ITEMS: [(&str, Series); 6] = [
    ("NPT", Series::Npt),
    ("NPTF", Series::Nptf),
    ("NPSM", Series::Npsm),
    ("NPSL", Series::Npsl),
    ("BSPP (G)", Series::G),
    ("BSPT (R, Rp, Rc)", Series::R),
];

/// The places the collection stored a series' pitch in millimetres with, the input of `build_all.py`'s formulas:
/// G the three-place pitch of ISO 228-1's table (0.907); R and NPT six places (0.907143, 0.940741); NPTF five
/// (0.94074, 2.2087 for 2.20870); NPSM and NPSL four (0.9407), as collected. `None`: the pitch as the standard
/// prints it (G).
pub fn catalogue_pitch_places(series: Series) -> Option<u32> {
    match series {
        Series::G => None,
        Series::R | Series::Npt => Some(6),
        Series::Nptf => Some(5),
        _ => Some(4),
    }
}

/// The limits file the catalogue's column `class_limits_in` names for a series.
pub fn limits_file(series: Series) -> &'static str {
    match series {
        Series::G => "limits-pipe-g.csv",
        Series::R | Series::Rc | Series::Rp => "limits-pipe-r.csv",
        Series::Npt | Series::Nptf => "limits-pipe-npt.csv",
        _ => "limits-pipe-straight.csv",
    }
}

/// The pitch the collection stored for a thread, millimetres, as a float (see [`catalogue_pitch_places`]).
pub fn stored_pitch_mm(t: Thread) -> crate::Result<f64> {
    let n = Ratio::from_f64_repr(t.tpi()).ok_or_else(arith)?;
    let p = Ratio::new(254, 10)
        .and_then(|i| i.checked_div(n))
        .ok_or_else(arith)?;
    match catalogue_pitch_places(t.series()) {
        None => float(p.round(3, Tie::Up)),
        Some(places) => float(p.round(places, Tie::Even)),
    }
}

fn r4(x: f64) -> crate::Result<Cell> {
    py_round(x, 4).map(Cell::Number).ok_or_else(arith)
}

/// The pipe rows of `catalogue/threads.csv`, item by item in the catalogue's order, each item's threads by major
/// diameter (`build_catalogue.py` sorts by it). The diameters are `build_all.py`'s: for G and R the 55 degree
/// formula (`build_core.whitworth`: h = 0.640327 P, d2 = d - h, d1 = d - 2h, each to four places) on the stored
/// major and pitch; for NPT and NPTF `build_core.npt` (E0, L2 and h = 0.8 P in millimetres from inch values); for
/// NPSM and NPSL the collected figures (the external largest major and pitch diameters in millimetres). Key: item,
/// designation.
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut out = Vec::new();
    for (item, series) in CATALOGUE_ITEMS {
        let (fid, sid) = ids(series);
        for t in series.threads() {
            let des = designation(t);
            let nominal = t.size().label(if series.is_iso() {
                Spelling::Spaced
            } else {
                Spelling::Hyphenated
            });
            let p = stored_pitch_mm(t)?;
            let mut dims: Vec<(&'static str, Cell)> = Vec::new();
            let (major, from) = match series {
                Series::G | Series::R => {
                    let d = iso::basic(t.size())?.major;
                    let h = 0.640327 * p;
                    dims.push(("pitch_diameter_mm", r4(d - h)?));
                    dims.push(("minor_diameter_mm", r4(d - 2.0 * h)?));
                    dims.push(("thread_depth_mm", r4(h)?));
                    (d, "formula")
                }
                Series::Npt | Series::Nptf => {
                    let b = american::npt_basic(t.size())?;
                    let d = float(
                        Ratio::from_f64_repr(b.outside_diameter)
                            .and_then(|x| x.checked_mul(Ratio::new(254, 10)?)),
                    )?;
                    let (di, pi) = (d / 25.4, p / 25.4);
                    dims.push((
                        "pitch_diameter_at_small_end_E0_mm",
                        r4((di - (0.05 * di + 1.1) * pi) * 25.4)?,
                    ));
                    dims.push((
                        "effective_thread_length_L2_mm",
                        r4((0.8 * di + 6.8) * pi * 25.4)?,
                    ));
                    dims.push(("thread_height_mm", r4(0.8 * p)?));
                    (d, "formula")
                }
                _ => {
                    let l = t.limits(Class::External).or_else(|_| t.limits(Class::A2))?;
                    let major = l
                        .limits
                        .major_max
                        .and_then(mm_as_written)
                        .ok_or_else(arith)?;
                    dims.push((
                        "pitch_diameter_mm",
                        opt(l.limits.pitch_max.and_then(mm_as_written)),
                    ));
                    (major, "computed when collected")
                }
            };
            let mut r = Row::new(format!("{item}|{des}"));
            r.push("group", Cell::text(CATALOGUE_GROUP));
            r.push("item", Cell::text(item));
            r.push("designation", Cell::text(des));
            r.push("nominal", Cell::text(nominal));
            r.push("major_diameter_mm", r4(major)?);
            r.push(
                "pitch_mm",
                py_round(p, 5).map(Cell::Number).ok_or_else(arith)?,
            );
            r.push("tpi", num(t.tpi()));
            for (c, cell) in dims {
                r.push(c, cell);
            }
            r.push("dimensions_from", Cell::text(from));
            r.push("class_limits_in", Cell::text(limits_file(series)));
            r.push("source_family", Cell::text(fid));
            r.push("series", Cell::text(sid));
            fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
            out.push(r);
        }
    }
    Ok(out)
}
