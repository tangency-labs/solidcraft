//! The square family's rows of the database's files: the Square rows of `catalogue/threads.csv`, for the oracle
//! tests.
//!
//! Built for the tests only: what is here exists only because of how the database wrote its files (its ids). A
//! program that uses the library has no need of it.

use super::Series;
use crate::threads::oracle::{catalogue_row, Cell, Row};

/// The database's family id.
pub const FAMILY_ID: &str = "power_other";

/// The database's series id (column `series`).
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::Square => "square",
    }
}

/// The catalogue's group and item for the square threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "3. Power transmission and motion threads";
/// See [`CATALOGUE_GROUP`].
pub const CATALOGUE_ITEM: &str = "Square";

/// The Square rows of `catalogue/threads.csv`, in its order (by ascending diameter). Key: `item|designation`.
/// `build_all.FORMULAS` has no formula for the family and the collection stored no dimension, so every dimension
/// column, `tpi` and `dimensions_from` are empty.
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in Series::Square.threads() {
        let b = t.basic()?;
        let des = t.designation();
        rows.push(catalogue_row(
            format!("{CATALOGUE_ITEM}|{des}"),
            vec![
                ("group", Cell::text(CATALOGUE_GROUP)),
                ("item", Cell::text(CATALOGUE_ITEM)),
                ("designation", Cell::text(des)),
                ("nominal", Cell::text(format!("{}", t.diameter()))),
                ("major_diameter_mm", Cell::Number(b.major)),
                ("pitch_mm", Cell::Number(b.pitch)),
                ("source_family", Cell::text(FAMILY_ID)),
                ("series", Cell::text(series_id(Series::Square))),
            ],
        ));
    }
    Ok(rows)
}
