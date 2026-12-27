//! The whole of `catalogue/threads.csv`, row by row, for the catalogue's oracle test (`threads/tests/catalogue.rs`).
//!
//! Compiled for the tests only: every family already reproduces its own rows (`<family>::oracle::catalogue_rows`)
//! and the tap drill family the three tap drill columns of every row (`tap_drills::oracle::catalogue_rows`). This
//! module puts them together in the file's order and adds the column `grade` where a rule gives it.

use super::{find, readings, Item, Thread};
use crate::error::threads::ThreadFailure;
use crate::threads::oracle::{Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::{
    acme, buttress, hose, knuckle, metric, pg, pipe, square, sti, tap_drills, trapezoidal, unified,
    unj, whitworth,
};
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation a failure of this module names.
const OP: &str = "threads::catalogue::oracle";

/// The grade `build_catalogue.grade` writes for a thread found in its defining standard: `A`.
pub const GRADE_STANDARD: &str = "A";

/// The item a row names, as text.
fn item_of(r: &Row) -> Option<Item> {
    match r.get("item") {
        Some(Cell::Text(s)) => Item::from_name(s),
        _ => None,
    }
}

/// The designation a row names, as text.
pub fn designation_of(r: &Row) -> String {
    match r.get("designation") {
        Some(Cell::Text(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Every family's catalogue rows, chained and put in the catalogue's order of items (the families' own rows are
/// each in the catalogue's order within an item; the pipe family's items stand on both sides of NPSH, so the rows
/// are sorted by item, which keeps each family's order within an item).
pub fn family_rows() -> crate::Result<Vec<Row>> {
    let mut all: Vec<Row> = Vec::new();
    for rows in [
        acme::oracle::catalogue_rows()?,
        buttress::oracle::catalogue_rows()?,
        hose::oracle::catalogue_rows()?,
        knuckle::oracle::catalogue_rows()?,
        metric::oracle::catalogue_rows()?,
        pg::oracle::catalogue_rows()?,
        pipe::oracle::catalogue_rows()?,
        square::oracle::catalogue_rows()?,
        sti::oracle::catalogue_rows()?,
        trapezoidal::oracle::catalogue_rows()?,
        unified::oracle::catalogue_rows()?,
        unj::oracle::catalogue_rows()?,
        whitworth::oracle::catalogue_rows()?,
    ] {
        all.extend(rows);
    }
    // A row whose item is unknown sorts last and then fails the comparison by its key.
    all.sort_by_key_erased(|r| {
        item_of(r)
            .and_then(|i| Item::ALL.iter().position(|x| *x == i))
            .unwrap_or(Item::ALL.len())
    });
    Ok(all)
}

/// Every row of `catalogue/threads.csv`, in its order. Key: `item|designation`. The cells:
///
/// - the 23 columns the families give (`group` to `thread_height_mm`, `dimensions_from`, `class_limits_in`,
///   `source_family`, `series`), from each family's `catalogue_rows`;
/// - the three tap drill columns from `tap_drills::oracle::catalogue_rows`, which replace any tap drill cell a
///   family gives itself (Pg gives its drill, STI its label, trapezoidal three empty cells);
/// - `grade`: `A` for a thread the library gives class limits for ([`Thread::classes`] not empty), the STI
///   family's own grade for the STI rows (`sti::oracle::grade`), and no cell for the other rows (grades B and C
///   count the collection's publishers, which no rule gives);
/// - `evidence` and `publishers` for the STI rows, which the STI family gives.
///
/// `Err` when the tap drill rows do not stand beside the families' rows key for key, or a row's designation is
/// not a catalogue thread.
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let rows = family_rows()?;
    let drills = tap_drills::oracle::catalogue_rows()?;
    if rows.len() != drills.len() {
        return Err(SolidError::new(
            OP,
            ThreadFailure::Invalid {
                why: "the tap drill rows are not as many as the families' rows",
            },
        ));
    }
    let mut out = Vec::with_capacity(rows.len());
    for (r, d) in rows.into_iter().zip(drills) {
        if r.key != d.key {
            return Err(SolidError::new(
                OP,
                ThreadFailure::Invalid {
                    why: "a tap drill row does not stand beside the family's row",
                },
            ));
        }
        let is_sti = matches!(item_of(&r), Some(Item::StiInch | Item::StiMetric));
        let thread = find(&designation_of(&r))?;
        let mut row = Row::new(r.key.clone());
        for (column, cell) in r.cells {
            if !CATALOGUE_TAP_DRILL_COLUMNS.contains(&column) {
                row.push(column, cell);
            }
        }
        for (column, cell) in d.cells {
            row.push(column, cell);
        }
        if !is_sti && !thread.classes().is_empty() {
            row.push("grade", Cell::text(GRADE_STANDARD));
        }
        out.push(row);
    }
    Ok(out)
}

/// Every catalogue thread some family reads a designation as: one for every catalogue designation, the test
/// checks.
pub fn readings_of(designation: &str) -> Vec<Thread> {
    readings(designation)
}
