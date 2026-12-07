//! The knuckle family's rows of the database's files: the Knuckle (Rd, DIN 405) rows of `catalogue/threads.csv`,
//! for the oracle tests.
//!
//! Built for the tests only: what is here exists only because of how the database wrote its files (the precision
//! the collection stored the pitch with, its ids). A program that uses the library has no need of it. The sizes the
//! catalogue holds out live in the family module ([`HELD_OUT_OF_THE_CATALOGUE`], [`in_catalogue`]), since the
//! catalogue module leaves them out too; they are named here as well.

pub(crate) use super::{in_catalogue, HELD_OUT_OF_THE_CATALOGUE};
use super::{
    Series, Thread, MAJOR_INTERNAL_FACTOR, MINOR_INTERNAL_FACTOR, PITCH_DIAMETER_FACTOR,
    ROOT_DIAMETER_FACTOR,
};
use crate::threads::num::py_round;
use crate::threads::oracle::{catalogue_row, Cell, Row};
use crate::threads::ThreadFailure;
use crate::SolidError;

/// The operation the failures of this module name.
const OP: &str = "threads::knuckle::oracle";

/// The database's family id.
pub const FAMILY_ID: &str = "round_edison";

/// The database's series id (column `series`).
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::One => "din405_series_1",
        Series::Two => "din405_series_2",
    }
}

/// The catalogue's group and item for the knuckle threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "4. Speciality and legacy threads";
/// See [`CATALOGUE_GROUP`].
pub const CATALOGUE_ITEM: &str = "Knuckle (Rd, DIN 405)";

/// The number of decimals the collection stored the pitch with: `round(25.4 / n, 4)` (`raw/round_edison.json`:
/// 2.54, 3.175, 4.2333, 6.35). `build_all.py` computes the catalogue's diameters from this stored pitch, not from
/// 25.4 / n, so Rd 40's pitch diameter is 37.8834, not 37.8833.
pub const STORED_PITCH_PLACES: u32 = 4;

/// The dimensions the catalogue gives a knuckle thread, millimetres, exactly as it writes them
/// (`build_all.round_din405`, each `round(value, 4)`).
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::struct_field_names)] // each field is named after the catalogue's column
pub struct CatalogueDimensions {
    /// `major_diameter_mm`: `round(d, 4)`.
    pub major_diameter_mm: f64,
    /// `pitch_mm`: `round(p, 5)` of the stored pitch.
    pub pitch_mm: f64,
    /// `pitch_diameter_mm`: `round(d - 0.5 * p, 4)`.
    pub pitch_diameter_mm: f64,
    /// `root_diameter_external_mm`: `round(d - p, 4)`.
    pub root_diameter_external_mm: f64,
    /// `minor_diameter_internal_mm`: `round(d - 0.9 * p, 4)`.
    pub minor_diameter_internal_mm: f64,
    /// `major_diameter_internal_mm`: `round(d + 0.1 * p, 4)`.
    pub major_diameter_internal_mm: f64,
}

/// The catalogue's dimensions of a thread, in the script's float steps: d the float of `threads-master.json`, p the
/// stored pitch ([`STORED_PITCH_PLACES`]).
pub fn catalogue_dimensions(t: Thread) -> crate::Result<CatalogueDimensions> {
    let fail = || {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "catalogue dimension",
            },
        )
    };
    let d = t.diameter_mm();
    let p = py_round(25.4 / f64::from(t.tpi()), STORED_PITCH_PLACES).ok_or_else(fail)?;
    let r4 = |x: f64| py_round(x, 4).ok_or_else(fail);
    Ok(CatalogueDimensions {
        major_diameter_mm: r4(d)?,
        pitch_mm: py_round(p, 5).ok_or_else(fail)?,
        pitch_diameter_mm: r4(d - PITCH_DIAMETER_FACTOR * p)?,
        root_diameter_external_mm: r4(d - ROOT_DIAMETER_FACTOR * p)?,
        minor_diameter_internal_mm: r4(d - MINOR_INTERNAL_FACTOR * p)?,
        major_diameter_internal_mm: r4(d + MAJOR_INTERNAL_FACTOR * p)?,
    })
}

/// The knuckle rows of `catalogue/threads.csv`, in its order (by ascending diameter): every thread of both series
/// but [`HELD_OUT_OF_THE_CATALOGUE`]. Key: `item|designation`.
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in super::all_threads()
        .into_iter()
        .filter(|&t| in_catalogue(t))
    {
        let c = catalogue_dimensions(t)?;
        let designation = t.designation();
        rows.push(catalogue_row(
            format!("{CATALOGUE_ITEM}|{designation}"),
            vec![
                ("group", Cell::text(CATALOGUE_GROUP)),
                ("item", Cell::text(CATALOGUE_ITEM)),
                ("designation", Cell::text(designation)),
                (
                    "nominal",
                    Cell::text(format!("{} x 1/{}", t.diameter(), t.tpi())),
                ),
                ("major_diameter_mm", Cell::Number(c.major_diameter_mm)),
                ("pitch_mm", Cell::Number(c.pitch_mm)),
                ("tpi", Cell::Number(f64::from(t.tpi()))),
                ("pitch_diameter_mm", Cell::Number(c.pitch_diameter_mm)),
                (
                    "minor_diameter_internal_mm",
                    Cell::Number(c.minor_diameter_internal_mm),
                ),
                (
                    "root_diameter_external_mm",
                    Cell::Number(c.root_diameter_external_mm),
                ),
                (
                    "major_diameter_internal_mm",
                    Cell::Number(c.major_diameter_internal_mm),
                ),
                ("dimensions_from", Cell::text("formula")),
                ("source_family", Cell::text(FAMILY_ID)),
                ("series", Cell::text(series_id(t.series()))),
            ],
        ));
    }
    Ok(rows)
}
