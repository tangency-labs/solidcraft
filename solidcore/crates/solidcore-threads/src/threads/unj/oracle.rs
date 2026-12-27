//! The UNJ family's rows of the database's files, `all/limits-unj.csv` and the UNJ rows of
//! `catalogue/threads.csv`, for the oracle tests.
//!
//! Compiled for the tests only: what is here exists only because of how the database wrote its files (which
//! rows it collected before it read the specification, the spelling and series id of a row, the precision a
//! collection stored a pitch with). A program that uses the library has no need of it.

use super::{
    tpi_text, ClassLimits, Series, Thread, COL_7, COL_8, K_MINOR_EXTERNAL, K_MINOR_INTERNAL,
    K_PITCH,
};
use crate::error::threads::ThreadFailure;
use crate::threads::num::py_round;
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::types::{Limits, Provenance};
use crate::threads::unified::{self, Spelling};
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation a failure of this module names.
const OP: &str = "threads::unj::oracle";

/// The database's family id of every UNJ row.
pub const FAMILY_ID: &str = "controlled_root";

/// The database's id of a series (`mil_unj.SERIES_ID`): `unjc`, `unjf`, `unjef`, `unj_8`, `unj_12`, `unj_16`.
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::Unjc => "unjc",
        Series::Unjf => "unjf",
        Series::Unjef => "unjef",
        Series::Unj8 => "unj_8",
        Series::Unj12 => "unj_12",
        Series::Unj16 => "unj_16",
    }
}

/// Whether the collection held the thread before the specification was read (the rows with sources 1 and 2 of
/// `threads-master.json` that `mil_unj.py` found in their own series): every UNJC fractional size up to 1 in and
/// every UNJF fractional size. These rows stand first in their series, and the collection stored their pitch to
/// four places; the rows `mil_unj.py` added from the tables follow them, with the pitch to five places
/// (`fixlib.row`). The eight threads the collection had filed under "UNJ other sizes" (13/16-16 and seven 12-thread
/// sizes) are added rows: `mil_unj.py` moves them into the series of the table that prints them as it adds every
/// other row of the tables, so they are not collected rows here.
pub fn collected(t: Thread) -> bool {
    let fractional = t.size.number_size().is_none();
    match t.series {
        Series::Unjc => fractional && t.size.ten_thousandths() <= 10_000,
        Series::Unjf => fractional,
        _ => false,
    }
}

/// The designation as the database writes it: the size as a fraction spelled with a hyphen or a number size, the
/// threads per inch as `%g` writes them, the symbol (`1/4-20 UNJC`, `1-1/8-7 UNJC`, `2-4.5 UNJC`, `#1-64 UNJC`,
/// `1-1/16-8 UNJ`): `mil_unj.main`, `f"{label}-{tpi:g} {suffix}"`, as the collected rows spell them too.
pub fn designation(t: Thread) -> String {
    format!("{}-{} {}", nominal(t), tpi_text(t.tpi), t.series.symbol())
}

/// The nominal size as the database writes it: `1/4`, `1-1/16`, `#1`, `2`.
pub fn nominal(t: Thread) -> String {
    t.size.label(Spelling::Hyphenated)
}

/// The text of the column `length_of_engagement_basis` (`h28_unified.engagement_basis` of the unified series).
pub fn engagement_basis(l: &ClassLimits) -> Option<String> {
    unified::oracle::engagement_basis(l.engagement)
}

/// The threads of `all/limits-unj.csv`, in its order: the series as `threads-master.json` lists them (`unjc`,
/// `unjf`, `unjef`, `unj_8`, `unj_12`, `unj_16`, the order of [`Series::ALL`]), in each the collected rows before
/// the ones added from the specification, each part in ascending size.
pub fn limits_file_threads() -> Vec<Thread> {
    let mut out = Vec::new();
    for series in Series::ALL {
        let mut threads: Vec<Thread> = series.threads();
        threads.sort_by_key_erased(|t| (!collected(*t), t.size, t.tpi));
        out.extend(threads);
    }
    out
}

/// The column `limits_from` as the database writes it: the library's own provenance (every thread of the six
/// series is printed in the specification's tables).
pub fn limits_from(l: &ClassLimits) -> Provenance {
    l.provenance
}

/// The rows of `all/limits-unj.csv`, one per thread and class, as `build_limits.unj_rows` writes them. Key:
/// `series|designation|class`. The column `note` is free text and is given as [`Cell::Present`]: a row has a note
/// exactly when a cell of its class is kept as printed or a misprint in it is not followed.
pub fn limits_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in limits_file_threads() {
        let designation = designation(t);
        let sid = series_id(t.series);
        for class in t.classes() {
            let l = t.limits(class)?;
            let mm = l.limits.to_mm_as_written()?;
            let mut r = Row::new(format!("{sid}|{designation}|{}", class.name()));
            r.push("family_id", Cell::text(FAMILY_ID));
            r.push("series", Cell::text(sid));
            r.push("designation", Cell::text(designation.clone()));
            r.push("class", Cell::text(class.name()));
            r.push("side", Cell::text(l.side.as_csv()));
            r.push("allowance_in", Cell::number(l.allowance));
            for ((name_in, v), (name_mm, w)) in
                inch_columns(&l.limits).into_iter().zip(mm_columns(&mm))
            {
                r.push(name_in, Cell::number(v));
                r.push(name_mm, Cell::number(w));
            }
            let basis = engagement_basis(&l).ok_or_else(|| {
                SolidError::new(
                    OP,
                    ThreadFailure::Arithmetic {
                        what: "engagement basis",
                    },
                )
            })?;
            r.push("length_of_engagement_basis", Cell::Text(basis));
            let mm = |v: Option<f64>| -> crate::Result<Option<f64>> {
                v.map(|x| {
                    crate::threads::num::mm_as_written(x).ok_or_else(|| {
                        SolidError::new(
                            OP,
                            ThreadFailure::Arithmetic {
                                what: "root radius",
                            },
                        )
                    })
                })
                .transpose()
            };
            r.push("root_radius_min_in", Cell::number(l.root_radius_min));
            r.push("root_radius_max_in", Cell::number(l.root_radius_max));
            r.push("root_radius_min_mm", Cell::number(mm(l.root_radius_min)?));
            r.push("root_radius_max_mm", Cell::number(mm(l.root_radius_max)?));
            r.push("limits_from", Cell::Provenance(limits_from(&l)));
            r.push(
                "note",
                Cell::Present(
                    !l.kept_as_printed.is_empty() || !l.misprints_not_followed.is_empty(),
                ),
            );
            rows.push(r);
        }
    }
    Ok(rows)
}

fn inch_columns(l: &Limits) -> [(&'static str, Option<f64>); 6] {
    [
        ("major_max_in", l.major_max),
        ("major_min_in", l.major_min),
        ("pitch_max_in", l.pitch_max),
        ("pitch_min_in", l.pitch_min),
        ("minor_max_in", l.minor_max),
        ("minor_min_in", l.minor_min),
    ]
}

fn mm_columns(l: &Limits) -> [(&'static str, Option<f64>); 6] {
    [
        ("major_max_mm", l.major_max),
        ("major_min_mm", l.major_min),
        ("pitch_max_mm", l.pitch_max),
        ("pitch_min_mm", l.pitch_min),
        ("minor_max_mm", l.minor_max),
        ("minor_min_mm", l.minor_min),
    ]
}

/// The dimensions the catalogue (`catalogue/threads.csv`) gives a UNJ thread, in millimetres, exactly as it
/// writes them (`build_all.j_form`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogueDimensions {
    /// `major_diameter_mm`: `round(D * 25.4, 4)`.
    pub major_diameter_mm: f64,
    /// `pitch_mm`: 25.4 / n to four or five places, as the collection stored it (see [`catalogue_pitch_places`]).
    pub pitch_mm: f64,
    /// `tpi`.
    pub tpi: f64,
    /// `pitch_diameter_mm`: `round(D_mm - 0.649519 p_mm, 4)`.
    pub pitch_diameter_mm: f64,
    /// `minor_diameter_internal_mm`: `round(D_mm - 0.974279 p_mm, 4)`.
    pub minor_diameter_internal_mm: f64,
    /// `root_diameter_external_mm`: `round(D_mm - 1.154701 p_mm, 4)`.
    pub root_diameter_external_mm: f64,
    /// `root_radius_external_min_mm`: `round(0.15011 p_mm, 4)`.
    pub root_radius_external_min_mm: f64,
    /// `root_radius_external_max_mm`: `round(0.18042 p_mm, 4)`.
    pub root_radius_external_max_mm: f64,
}

/// The number of decimals the collection stored the pitch in millimetres with: four for the collected rows
/// ([`collected`]), five (`fixlib.row`: `round(25.4 / tpi, 5)`) for the rows `mil_unj.py` added. The catalogue's
/// diameters are computed from that stored pitch (`build_all.py` takes `pitch_mm` of `threads-master.json`).
pub fn catalogue_pitch_places(t: Thread) -> u32 {
    if collected(t) {
        4
    } else {
        5
    }
}

/// The table I factor of a column as an `f64` (0.15011).
fn factor(c: super::TableIColumn) -> crate::Result<f64> {
    crate::threads::num::Decimal::new(c.factor.0, c.factor.1)
        .and_then(crate::threads::num::Decimal::to_f64)
        .ok_or_else(|| {
            SolidError::new(
                OP,
                ThreadFailure::Arithmetic {
                    what: "table I factor",
                },
            )
        })
}

/// The catalogue's dimensions, in millimetres, exactly as `catalogue/threads.csv` writes them.
pub fn catalogue_dimensions(t: Thread) -> crate::Result<CatalogueDimensions> {
    let fail = || {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "catalogue dimension",
            },
        )
    };
    let d = py_round(t.diameter_in() * 25.4, 4).ok_or_else(fail)?;
    let p = py_round(25.4 / t.tpi(), catalogue_pitch_places(t)).ok_or_else(fail)?;
    Ok(CatalogueDimensions {
        major_diameter_mm: py_round(d, 4).ok_or_else(fail)?,
        pitch_mm: py_round(p, 5).ok_or_else(fail)?,
        tpi: t.tpi(),
        pitch_diameter_mm: py_round(d - K_PITCH * p, 4).ok_or_else(fail)?,
        minor_diameter_internal_mm: py_round(d - K_MINOR_INTERNAL * p, 4).ok_or_else(fail)?,
        root_diameter_external_mm: py_round(d - K_MINOR_EXTERNAL * p, 4).ok_or_else(fail)?,
        root_radius_external_min_mm: py_round(factor(COL_7)? * p, 4).ok_or_else(fail)?,
        root_radius_external_max_mm: py_round(factor(COL_8)? * p, 4).ok_or_else(fail)?,
    })
}

/// The catalogue's group for UNJ (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "1. Metric and unified fastener threads";

/// The catalogue's item for UNJ (`build_all.CHECKLIST`).
pub const CATALOGUE_ITEM: &str = "UNJ";

/// The UNJ rows of `catalogue/threads.csv`, in its order (by major diameter and then by pitch from the coarsest,
/// as `build_catalogue.py` sorts them). Key: `item|designation`. Only the columns the rules give are filled; the
/// evidence columns are the collection's (see the test that compares them).
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut threads: Vec<(Thread, CatalogueDimensions)> = Vec::new();
    for t in limits_file_threads() {
        threads.push((t, catalogue_dimensions(t)?));
    }
    threads.sort_by_erased(|a, b| {
        a.1.major_diameter_mm
            .total_cmp(&b.1.major_diameter_mm)
            .then(b.1.pitch_mm.total_cmp(&a.1.pitch_mm))
    });
    let mut rows = Vec::new();
    for (t, c) in threads {
        let designation = designation(t);
        let mut r = Row::new(format!("{CATALOGUE_ITEM}|{designation}"));
        r.push("group", Cell::text(CATALOGUE_GROUP));
        r.push("item", Cell::text(CATALOGUE_ITEM));
        r.push("designation", Cell::text(designation));
        r.push("nominal", Cell::text(nominal(t)));
        r.push("major_diameter_mm", Cell::Number(c.major_diameter_mm));
        r.push("pitch_mm", Cell::Number(c.pitch_mm));
        r.push("tpi", Cell::Number(c.tpi));
        r.push("pitch_diameter_mm", Cell::Number(c.pitch_diameter_mm));
        r.push(
            "minor_diameter_internal_mm",
            Cell::Number(c.minor_diameter_internal_mm),
        );
        r.push(
            "root_diameter_external_mm",
            Cell::Number(c.root_diameter_external_mm),
        );
        r.push(
            "root_radius_external_min_mm",
            Cell::Number(c.root_radius_external_min_mm),
        );
        r.push(
            "root_radius_external_max_mm",
            Cell::Number(c.root_radius_external_max_mm),
        );
        r.push("dimensions_from", Cell::text("formula"));
        r.push("class_limits_in", Cell::text("limits-unj.csv"));
        r.push("source_family", Cell::text(FAMILY_ID));
        r.push("series", Cell::text(series_id(t.series)));
        fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
        rows.push(r);
    }
    Ok(rows)
}
