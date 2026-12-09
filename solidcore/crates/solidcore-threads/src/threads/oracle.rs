//! What the oracle tests compare: a generated row of one of the database's csv files, cell by cell.
//!
//! This module is compiled for the tests only (`threads/tests`): a program that uses the kernel has no need of it.
//!
//! Each family keeps the things that exist only to reproduce the database's files (its rows, the database's
//! spellings and ids, the precision a collection stored a number with) in its own test-only submodule
//! `<family>::oracle`, never in its public API. This file holds only what those submodules share: the row and
//! cell types, and the columns of the catalogue (`catalogue/threads.csv`) with the helpers that fill a catalogue
//! row's empty cells.

use crate::threads::types::Provenance;

/// One cell of a generated row, as the oracle tests compare it with the csv file's cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// The csv cell is empty.
    Empty,
    /// A number: the csv cell read as an `f64` must be exactly this, the sign of a zero included.
    Number(f64),
    /// Text that must be the csv cell exactly.
    Text(String),
    /// A provenance: the csv cell must name exactly this one.
    Provenance(Provenance),
    /// Free text that is not reproduced: the csv cell is non-empty exactly when this is true.
    Present(bool),
}

impl Cell {
    /// A number, or an empty cell for `None`.
    pub fn number(v: Option<f64>) -> Cell {
        v.map_or(Cell::Empty, Cell::Number)
    }

    /// Text.
    pub fn text(s: impl Into<String>) -> Cell {
        Cell::Text(s.into())
    }
}

/// A row of a database csv file as a family generates it: a key that names the row, and its cells by column.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    /// What identifies the row in its file, built from the file's key columns joined by `|`.
    pub key: String,
    /// The generated cells, by column name.
    pub cells: Vec<(&'static str, Cell)>,
}

impl Row {
    /// An empty row with this key.
    pub fn new(key: impl Into<String>) -> Row {
        Row {
            key: key.into(),
            cells: Vec::new(),
        }
    }

    /// Adds a cell.
    pub fn push(&mut self, column: &'static str, cell: Cell) {
        self.cells.push((column, cell));
    }

    /// The cell of a column, if the row has one.
    pub fn get(&self, column: &str) -> Option<&Cell> {
        self.cells
            .iter()
            .find(|(c, _)| *c == column)
            .map(|(_, v)| v)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The catalogue's columns
// ---------------------------------------------------------------------------------------------------------------

/// Every column of `catalogue/threads.csv` but the three evidence columns (`grade`, `evidence`, `publishers`).
pub const CATALOGUE_COLUMNS: [&str; 26] = [
    "group",
    "item",
    "designation",
    "nominal",
    "major_diameter_mm",
    "pitch_mm",
    "tpi",
    "pitch_diameter_mm",
    "minor_diameter_internal_mm",
    "root_diameter_external_mm",
    "minor_diameter_mm",
    "major_diameter_internal_mm",
    "thread_depth_mm",
    "crest_clearance_mm",
    "root_radius_external_min_mm",
    "root_radius_external_max_mm",
    "pitch_diameter_at_small_end_E0_mm",
    "effective_thread_length_L2_mm",
    "thread_height_mm",
    "tap_drill_mm",
    "tap_drill_from",
    "tap_drills_in",
    "dimensions_from",
    "class_limits_in",
    "source_family",
    "series",
];

/// A catalogue row with the given cells, every other column of [`CATALOGUE_COLUMNS`] empty, in that order (a
/// column given twice takes its first cell).
pub fn catalogue_row(key: String, cells: Vec<(&'static str, Cell)>) -> Row {
    let given = Row {
        key: String::new(),
        cells,
    };
    let mut r = Row::new(key);
    for column in CATALOGUE_COLUMNS {
        r.push(column, given.get(column).cloned().unwrap_or(Cell::Empty));
    }
    r
}

/// The catalogue's three tap drill columns. The tap drill family generates them for every row of the catalogue
/// (`tap_drills::oracle::catalogue_rows`), so most families leave them out of their own rows.
pub const CATALOGUE_TAP_DRILL_COLUMNS: [&str; 3] =
    ["tap_drill_mm", "tap_drill_from", "tap_drills_in"];

/// Gives a catalogue row an empty cell for every column of [`CATALOGUE_COLUMNS`] it has no cell for, except the
/// columns of `left_out`, which the family does not generate (most leave out [`CATALOGUE_TAP_DRILL_COLUMNS`]).
/// The row's own cells stay as they are.
pub fn fill_catalogue_row(row: &mut Row, left_out: &[&str]) {
    for column in CATALOGUE_COLUMNS {
        if row.get(column).is_none() && !left_out.contains(&column) {
            row.push(column, Cell::Empty);
        }
    }
}
