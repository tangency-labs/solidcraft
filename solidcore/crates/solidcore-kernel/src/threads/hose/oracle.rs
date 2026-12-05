//! What exists only to reproduce the database's files: the rows of `all/limits-hose.csv` and the NPSH rows of
//! `catalogue/threads.csv`, the database's spellings of the designations, its ids, its words for the hose sizes,
//! and which threads it lists.

use super::{Class, HoseSize, Series, Service, TableRow, Thread, TABLE_X2};
use crate::error::threads::ThreadFailure;
use crate::error::{Result, SolidError};
use crate::threads::num::{mm_as_written, py_round, Ratio, Tie};
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::pipe::Spelling;

const OP: &str = "threads::hose::oracle";

const ARITH: ThreadFailure = super::ARITH;

/// The failure of the exact arithmetic (`ARITH`), as this module's error.
fn arith() -> SolidError {
    SolidError::new(OP, ARITH)
}

/// The database's `family_id` of every hose thread.
pub const FAMILY_ID: &str = "hose";

/// The note of every row of `all/limits-hose.csv`.
pub const NOTE: &str =
    "the first figure of the designation is the hose size, not a diameter of the thread";

/// The database lists the garden hose thread once, under its largest hose size, 3/4 in (`.75-11.5NH`), and the
/// booster thread under both of its sizes (`.75-8NST`, `1-8NST`): which hose sizes of a row the database has.
pub fn database_hose_sizes(row: &TableRow) -> &'static [u32] {
    match row.service {
        Service::GardenHose => &[12],
        _ => row.hose_sizes,
    }
}

/// The database's `series` id of a thread: `garden_hose_nh`, `nh_nst_fire_hose`, `npsh_straight_hose`,
/// `other_nh` (the Navy's special thread).
pub fn series_id(t: Thread) -> &'static str {
    match (t.series(), t.service()) {
        (Series::Npsh, _) => "npsh_straight_hose",
        (Series::NhSpecial, _) => "other_nh",
        (Series::Nh, Service::GardenHose) => "garden_hose_nh",
        (Series::Nh, _) => "nh_nst_fire_hose",
    }
}

/// A number of sixteenths as the database writes a nominal size: a decimal without a leading zero (`.5`, `.75`,
/// `1`, `1.25`, `4.5`).
pub fn decimal_nominal(size: HoseSize) -> String {
    let n = size.in_sixteenths();
    let (whole, rest) = (n / 16, n % 16);
    let w = if whole == 0 {
        String::new()
    } else {
        whole.to_string()
    };
    if rest == 0 {
        return w;
    }
    // rest/16 = rest * 625 ten-thousandths, four digits with the trailing zeros dropped.
    let digits = format!("{:04}", rest * 625);
    format!("{w}.{}", digits.trim_end_matches('0'))
}

/// The database's designation, which follows its collection: the hose size and the threads per inch as decimals
/// and the symbol without a space (`.75-11.5NH`, `1.25-11.5NPSH`), the booster thread spelled `NST` (`.75-8NST`),
/// the Navy's thread `4-6NH (SPL)`.
pub fn designation(t: Thread) -> String {
    let halves = t.tpi_halves();
    let tpi = if halves % 2 == 1 {
        format!("{}.5", halves / 2)
    } else {
        (halves / 2).to_string()
    };
    let symbol = match (t.series(), t.service()) {
        (Series::Npsh, _) => "NPSH",
        (Series::NhSpecial, _) => "NH (SPL)",
        (Series::Nh, Service::ChemicalEngineAndBoosterHose) => "NST",
        (Series::Nh, _) => "NH",
    };
    format!("{}-{tpi}{symbol}", decimal_nominal(t.hose_size()))
}

/// The database's column `hose_sizes`: the sizes of the row as the handbook writes them, and for an NH row the
/// service in brackets (`1/2, 5/8, 3/4 (garden hose)`, `4 (fire hose, the Navy's special thread)`, `1 1/4`).
pub fn hose_sizes_text(row: &TableRow) -> String {
    let sizes: Vec<String> = row
        .hose_sizes
        .iter()
        .filter_map(|&s| HoseSize::sixteenths(s))
        .map(|s| s.label(Spelling::Spaced))
        .collect();
    let sizes = sizes.join(", ");
    match (row.series, row.service) {
        (Series::Npsh, _) => sizes,
        (Series::NhSpecial, _) => format!("{sizes} (fire hose, the Navy's special thread)"),
        (_, s) => format!("{sizes} ({})", s.words()),
    }
}

/// The threads the database lists in `all/limits-hose.csv`, in its order (the order of table X.2), each with its
/// row of the table.
pub fn database_threads() -> Vec<(Thread, &'static TableRow)> {
    let mut out = Vec::new();
    for row in &TABLE_X2 {
        for &s in database_hose_sizes(row) {
            if let Some(t) =
                HoseSize::sixteenths(s).and_then(|h| Thread::new(row.series, h, row.tpi_halves))
            {
                out.push((t, row));
            }
        }
    }
    out
}

fn mm(v: Option<f64>) -> Result<Cell> {
    match v {
        None => Ok(Cell::Empty),
        Some(x) => mm_as_written(x).map(Cell::Number).ok_or_else(arith),
    }
}

/// Every row of `all/limits-hose.csv`: for each thread the nipple (external) and then the coupling (internal).
pub fn limits_file_rows() -> Result<Vec<Row>> {
    let mut out = Vec::new();
    for (t, row) in database_threads() {
        let des = designation(t);
        for class in Class::ALL {
            let l = t.limits(class)?;
            let mut r = Row::new(format!("{des}|{}", l.side.as_csv()));
            r.push("family_id", Cell::text(FAMILY_ID));
            r.push("series", Cell::text(series_id(t)));
            r.push("designation", Cell::text(des.clone()));
            r.push("class", Cell::Empty);
            r.push("side", Cell::text(l.side.as_csv()));
            r.push(
                "allowance_in",
                if class == Class::Nipple {
                    Cell::Number(l.allowance)
                } else {
                    Cell::Empty
                },
            );
            for (stem, v) in l.limits.named() {
                r.push(column_in(stem), Cell::number(v));
            }
            for (stem, v) in l.limits.named() {
                r.push(column_mm(stem), mm(v)?);
            }
            r.push("length_of_engagement_basis", Cell::Empty);
            r.push("hose_sizes", Cell::text(hose_sizes_text(row)));
            r.push("note", Cell::text(NOTE));
            out.push(r);
        }
    }
    Ok(out)
}

fn column_in(stem: &str) -> &'static str {
    match stem {
        "major_max" => "major_max_in",
        "major_min" => "major_min_in",
        "pitch_max" => "pitch_max_in",
        "pitch_min" => "pitch_min_in",
        "minor_max" => "minor_max_in",
        _ => "minor_min_in",
    }
}

fn column_mm(stem: &str) -> &'static str {
    match stem {
        "major_max" => "major_max_mm",
        "major_min" => "major_min_mm",
        "pitch_max" => "pitch_max_mm",
        "pitch_min" => "pitch_min_mm",
        "minor_max" => "minor_max_mm",
        _ => "minor_min_mm",
    }
}

// ---------------------------------------------------------------------------------------------------------------
// catalogue/threads.csv
// ---------------------------------------------------------------------------------------------------------------

/// The catalogue's group of the NPSH item.
pub const CATALOGUE_GROUP: &str = "2. Pipe and sealing threads";
/// The catalogue's item of this family (the NH threads are not in the catalogue).
pub const CATALOGUE_ITEM: &str = "NPSH";
/// The catalogue's column `dimensions_from` of every NPSH row: the collection worked the diameters out.
pub const DIMENSIONS_FROM: &str = "computed when collected";

/// The NPSH rows of `catalogue/threads.csv`, by nominal size: the nipple's largest major diameter in millimetres as
/// the limits files write them (`round(D * 25.4, 4)`), the pitch to five places, the nipple's largest pitch
/// diameter (E1 to four places) in millimetres to five places (`round(E * 25.4, 5)`, as `apply_primary.py` corrected
/// the 1 in row), and `limits-hose.csv` for the sizes that have limits.
pub fn catalogue_rows() -> Result<Vec<Row>> {
    let mut out = Vec::new();
    for t in Series::Npsh.threads() {
        let b = t.basic()?;
        let des = designation(t);
        let n = Ratio::new(i128::from(t.tpi_halves()), 2).ok_or_else(arith)?;
        let p = Ratio::new(254, 10)
            .and_then(|i| i.checked_div(n))
            .and_then(|x| x.round(5, Tie::Even))
            .and_then(Ratio::to_f64)
            .ok_or_else(arith)?;
        let mut r = Row::new(format!("{CATALOGUE_ITEM}|{des}"));
        r.push("group", Cell::text(CATALOGUE_GROUP));
        r.push("item", Cell::text(CATALOGUE_ITEM));
        r.push("designation", Cell::text(des));
        r.push("nominal", Cell::text(decimal_nominal(t.hose_size())));
        r.push("major_diameter_mm", mm(Some(b.major))?);
        r.push("pitch_mm", Cell::Number(p));
        r.push("tpi", Cell::Number(t.tpi()));
        // Of the catalogue's dimension columns an NPSH row fills only the pitch diameter; the others are empty.
        r.push(
            "pitch_diameter_mm",
            py_round(b.pitch_diameter * 25.4, 5)
                .map(Cell::Number)
                .ok_or_else(arith)?,
        );
        r.push("dimensions_from", Cell::text(DIMENSIONS_FROM));
        r.push(
            "class_limits_in",
            if t.classes().is_empty() {
                Cell::Empty
            } else {
                Cell::text("limits-hose.csv")
            },
        );
        r.push("source_family", Cell::text(FAMILY_ID));
        r.push("series", Cell::text(series_id(t)));
        fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
        out.push(r);
    }
    Ok(out)
}
