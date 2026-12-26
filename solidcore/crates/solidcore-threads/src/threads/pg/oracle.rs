//! The Pg family's rows of the database's files: the Pg rows of `catalogue/threads.csv`, for the oracle tests.
//!
//! Compiled for the tests only: what is here exists only because of how the database wrote its files (its
//! spelling `PG 7`, the precision the collection stored each pitch with, its ids and labels). A program that uses
//! the library has no need of it.

use super::{Series, Thread};
use crate::error::threads::ThreadFailure;
use crate::error::{Result, SolidError};
use crate::threads::oracle::{catalogue_row, Cell, Row};

const OP: &str = "threads::pg::oracle";

/// The database's family id.
pub const FAMILY_ID: &str = "conduit_glands";

/// The database's series id (column `series`).
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::Pg => "pg",
    }
}

/// The catalogue's group and item for the Pg threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "2. Pipe and sealing threads";
/// See [`CATALOGUE_GROUP`].
pub const CATALOGUE_ITEM: &str = "Pg";

/// How many decimals the stored pitch of each band has, by threads per inch: 2 for 20 (1.27), 5 for 18 (1.41111), 3
/// for 16 (1.588), each 25.4 / n rounded half up (`rule_noformula.PG_PITCH_DECIMALS`, "a per-band choice"; the
/// database rewrote the printed 1.41 as 25.4/18, `threads-all.csv` extra `pitch_as_collected_mm`).
pub const STORED_PITCH_PLACES: [(u8, u32); 3] = [(20, 2), (18, 5), (16, 3)];

/// The pitch as the catalogue stores it: 25.4 / n rounded half up to the band's places ([`STORED_PITCH_PLACES`]).
pub fn stored_pitch(t: Thread) -> Result<f64> {
    let fail = || {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "stored pitch",
            },
        )
    };
    let n = t.tpi();
    let places = STORED_PITCH_PLACES
        .iter()
        .find(|&&(k, _)| k == n)
        .map(|&(_, p)| p)
        .ok_or_else(fail)?;
    // 25.4 / n mm = 254 x 10^(places - 1) / n units of 10^-places mm
    let scale = 10u64.checked_pow(places).ok_or_else(fail)?;
    let units = (2 * 254 * scale / 10 + u64::from(n)) / (2 * u64::from(n));
    let units = u32::try_from(units).map_err(|_| fail())?;
    let scale = u32::try_from(scale).map_err(|_| fail())?;
    Ok(f64::from(units) / f64::from(scale))
}

/// The database's spelling of a designation: `PG 7`, `PG 13.5`.
pub fn designation(t: Thread) -> String {
    format!("PG {}", t.number())
}

/// The Pg rows of `catalogue/threads.csv`, in its order (by ascending diameter). Key: `item|designation`. The
/// pitch diameter, minor diameter and tap drill are the library's rule, which the catalogue's publisher values
/// equal; `dimensions_from` and `tap_drill_from` are the database's labels for where it took them.
pub fn catalogue_rows() -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in Series::Pg.threads() {
        let b = t.basic()?;
        let des = designation(t);
        rows.push(catalogue_row(
            format!("{CATALOGUE_ITEM}|{des}"),
            vec![
                ("group", Cell::text(CATALOGUE_GROUP)),
                ("item", Cell::text(CATALOGUE_ITEM)),
                ("designation", Cell::text(des)),
                ("nominal", Cell::text(t.number())),
                ("major_diameter_mm", Cell::Number(b.major)),
                ("pitch_mm", Cell::Number(stored_pitch(t)?)),
                ("tpi", Cell::Number(f64::from(b.tpi))),
                ("pitch_diameter_mm", Cell::Number(b.pitch_diameter)),
                ("minor_diameter_mm", Cell::Number(b.minor_diameter)),
                ("tap_drill_mm", Cell::Number(b.tap_drill)),
                ("tap_drill_from", Cell::text("collected")),
                ("dimensions_from", Cell::text("the publisher's table")),
                ("source_family", Cell::text(FAMILY_ID)),
                ("series", Cell::text(series_id(Series::Pg))),
            ],
        ));
    }
    Ok(rows)
}
