//! The unified family's rows of the database's files, `all/limits-unified.csv` and the unified rows of
//! `catalogue/threads.csv`, for the oracle tests.
//!
//! Compiled for the tests only: what is here exists only because of how the database wrote its files (the
//! spelling of a row, the precision the collection stored a pitch with, the database's ids, its label for the
//! sizes table 2.21 leaves out). A program that uses the library has no need of it.

use super::{
    s16, Class, ClassLimits, Engagement, Series, Spelling, Thread, Tpi, K_MINOR_EXTERNAL,
    K_MINOR_INTERNAL, K_PITCH,
};
use crate::error::threads::ThreadFailure;
use crate::threads::num::{format_g, py_round};
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::types::{Limits, Provenance};
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation a failure of this module names.
const OP: &str = "threads::unified::oracle";

/// The database's series id (column `series`): `coarse`, `fine`, `extra_fine`, `un_4` to `un_32`, `uns`.
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::Unc => "coarse",
        Series::Unf => "fine",
        Series::Unef => "extra_fine",
        Series::Un4 => "un_4",
        Series::Un6 => "un_6",
        Series::Un8 => "un_8",
        Series::Un12 => "un_12",
        Series::Un16 => "un_16",
        Series::Un20 => "un_20",
        Series::Un28 => "un_28",
        Series::Un32 => "un_32",
        Series::Uns => "uns",
    }
}

/// The database's family id: `unified_coarse_fine` for UNC, UNF and UNEF, `unified_constant_pitch` otherwise.
pub const fn family_id(series: Series) -> &'static str {
    match series {
        Series::Unc | Series::Unf | Series::Unef => "unified_coarse_fine",
        _ => "unified_constant_pitch",
    }
}

/// Threads the database added from its own reading of the handbook to a series whose collected rows spell a size
/// with a space (`1 1/8`): these rows are spelled with a hyphen (`1-1/8`), as the handbook spells them, and stand
/// after the collected rows. The status of each in `threads-master.json` is "taken from the federal handbook
/// (primary source)". (size in ten-thousandths, threads per inch)
pub const ADDED_TO_A_SPACED_SERIES: [(Series, u32, u16); 16] = [
    (Series::Unef, s16(19), 18),
    (Series::Uns, s16(7), 36),
    (Series::Uns, s16(7), 40),
    (Series::Uns, s16(8), 36),
    (Series::Uns, s16(8), 40),
    (Series::Uns, s16(9), 36),
    (Series::Uns, s16(9), 40),
    (Series::Uns, s16(10), 36),
    (Series::Uns, s16(10), 40),
    (Series::Uns, s16(12), 36),
    (Series::Uns, s16(12), 40),
    (Series::Uns, s16(14), 36),
    (Series::Uns, s16(14), 40),
    (Series::Uns, s16(16), 36),
    (Series::Uns, s16(16), 40),
    (Series::Uns, s16(22), 24),
];

fn added_to_a_spaced_series(t: Thread) -> bool {
    ADDED_TO_A_SPACED_SERIES
        .iter()
        .any(|&(s, u, n)| s == t.series && u == t.size.ten_thousandths && Tpi::whole(n) == t.tpi)
}

/// The designation as the database writes it: `1 1/8-7 UNC`, `2-4 1/2 UNC`, `1-3/16-18 UNEF`, `1-1/8-12 UN`,
/// `0.390-27 UNS`. The collected UNC, UNF and UNEF rows spell a whole and a fraction with a space; the
/// constant-pitch and special rows, and the threads in [`ADDED_TO_A_SPACED_SERIES`], with a hyphen.
pub fn designation(t: Thread) -> String {
    let spelling = match t.series {
        Series::Unc | Series::Unf | Series::Unef if !added_to_a_spaced_series(t) => {
            Spelling::Spaced
        }
        _ => Spelling::Hyphenated,
    };
    t.designation_spelled(spelling)
}

/// The nominal size as the catalogue's column `nominal` writes it: with a space for the collected UNC, UNF, UNEF
/// and special rows, with a hyphen for the constant-pitch rows and the added threads.
pub fn nominal(t: Thread) -> String {
    let spelling = match t.series {
        Series::Un4
        | Series::Un6
        | Series::Un8
        | Series::Un12
        | Series::Un16
        | Series::Un20
        | Series::Un28
        | Series::Un32 => Spelling::Hyphenated,
        _ if added_to_a_spaced_series(t) => Spelling::Hyphenated,
        _ => Spelling::Spaced,
    };
    t.size.label(spelling)
}

/// The text of the column `length_of_engagement_basis` (`h28_unified.engagement_basis`); none for a
/// length of engagement of the caller's own, which the database never writes.
pub fn engagement_basis(e: Engagement) -> Option<String> {
    match e {
        Engagement::OneDiameter => Some("one diameter".to_string()),
        Engagement::NinePitches { based_on } => Some(format!(
            "nine pitches; tolerance based on a diameter of {} in",
            format_g(based_on)?
        )),
        // The database writes no row with a length of engagement of the caller's own.
        Engagement::Given { .. } => None,
    }
}

/// The column `limits_from` as the database writes it: the library's own provenance.
///
/// The database used to count every thread of a standard series as printed in table 2.21. The handbook's own text
/// says the table leaves some sizes out ([`super::OMITTED_FROM_TABLE_2_21`]); since the database's tenth lock
/// entry (2026-11-14) its `build_limits.omitted_from_table_2_21` follows that sentence, and the 152 rows of those
/// 38 threads say "the handbook's construction" in the file as they do here.
pub fn limits_from(_t: Thread, _class: Class, l: &ClassLimits) -> Provenance {
    l.provenance
}

/// The threads of `all/limits-unified.csv`, in its order: the series as the database lists them, the collected
/// rows of a series before the ones added from the handbook, each in ascending size and threads per inch.
pub fn limits_file_threads() -> Vec<Thread> {
    let mut out = Vec::new();
    for s in Series::ALL {
        let mut threads = s.threads();
        threads.sort_by_key_erased(|t| (added_to_a_spaced_series(*t), t.size, t.tpi));
        out.extend(threads);
    }
    out
}

/// The rows of `all/limits-unified.csv`, one per thread and class, as `build_limits.unified_rows` writes them.
/// Key: `series|designation|class`. The column `note` is free text and is given as [`Cell::Present`]: a row has a
/// note exactly when a cell of it is kept as printed or a misprint in it is not followed.
pub fn limits_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in limits_file_threads() {
        let designation = designation(t);
        for class in t.classes() {
            let l = t.limits(class)?;
            let mm = l.limits.to_mm_as_written()?;
            let mut r = Row::new(format!(
                "{}|{}|{}",
                series_id(t.series),
                designation,
                class.name()
            ));
            r.push("family_id", Cell::text(family_id(t.series)));
            r.push("series", Cell::text(series_id(t.series)));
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
            let basis = engagement_basis(l.engagement).ok_or_else(|| {
                SolidError::new(
                    OP,
                    ThreadFailure::Arithmetic {
                        what: "engagement basis",
                    },
                )
            })?;
            r.push("length_of_engagement_basis", Cell::Text(basis));
            r.push(
                "minor_min_four_places_in",
                Cell::number(l.minor_min_four_places),
            );
            r.push(
                "minor_max_four_places_in",
                Cell::number(l.minor_max_four_places),
            );
            r.push("limits_from", Cell::Provenance(limits_from(t, class, &l)));
            r.push(
                "note",
                Cell::Present(!l.kept_as_printed.is_empty() || l.misprint_not_followed.is_some()),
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

/// The dimensions the catalogue (`catalogue/threads.csv`) gives a unified thread, in millimetres, exactly as it
/// writes them.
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
    /// `minor_diameter_internal_mm`: `round(D_mm - 1.082532 p_mm, 4)`.
    pub minor_diameter_internal_mm: f64,
    /// `root_diameter_external_mm`: `round(D_mm - 1.226869 p_mm, 4)`.
    pub root_diameter_external_mm: f64,
}

/// The number of decimals the collection stored the pitch in millimetres with. The catalogue's diameters are
/// computed from that stored pitch (`build_all.py` takes `pitch_mm` of `threads-master.json`), so they follow it.
/// As collected (`raw/unified_coarse_fine.json`, `raw/unified_constant_pitch.json`): four places for the collected
/// UNC, UNF and UNEF rows, for 28UN and 32UN, and for 6UN and 12UN up to 2 in; five places (`fixlib.row`:
/// `round(25.4 / tpi, 5)`) for the threads added from the handbook and every other row.
pub fn catalogue_pitch_places(t: Thread) -> u32 {
    let four = match t.series {
        Series::Unc | Series::Unf | Series::Unef => !added_to_a_spaced_series(t),
        Series::Un28 | Series::Un32 => true,
        Series::Un6 | Series::Un12 => t.size.ten_thousandths <= s16(32),
        _ => false,
    };
    if four {
        4
    } else {
        5
    }
}

/// The catalogue's dimensions, in millimetres, exactly as `catalogue/threads.csv` writes them: `D_mm` =
/// `round(D * 25.4, 4)`, `p_mm` = `round(25.4 / n, places)` with the places the collection stored, and the three
/// diameters `round(D_mm - k p_mm, 4)` (`build_core.v60`).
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
        major_diameter_mm: d,
        pitch_mm: py_round(p, 5).ok_or_else(fail)?,
        tpi: t.tpi(),
        pitch_diameter_mm: py_round(d - K_PITCH * p, 4).ok_or_else(fail)?,
        minor_diameter_internal_mm: py_round(d - K_MINOR_INTERNAL * p, 4).ok_or_else(fail)?,
        root_diameter_external_mm: py_round(d - K_MINOR_EXTERNAL * p, 4).ok_or_else(fail)?,
    })
}

/// The catalogue's group for the unified threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "1. Metric and unified fastener threads";

/// The catalogue's items for the unified threads and the series each holds (`build_all.CHECKLIST`).
pub const CATALOGUE_ITEMS: [(&str, &[Series]); 5] = [
    ("UNC", &[Series::Unc]),
    ("UNF", &[Series::Unf]),
    ("UNEF", &[Series::Unef]),
    (
        "UN constant pitch",
        &[
            Series::Un4,
            Series::Un6,
            Series::Un8,
            Series::Un12,
            Series::Un16,
            Series::Un20,
            Series::Un28,
            Series::Un32,
        ],
    ),
    ("UNS special sizes", &[Series::Uns]),
];

/// The unified rows of `catalogue/threads.csv`, in its order (item by item, each by major diameter and then by
/// pitch from the coarsest, as `build_catalogue.py` sorts them). Key: `item|designation`. Only the columns the
/// rules give are filled; the evidence columns are the collection's (see the test that compares them).
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for (item, series) in CATALOGUE_ITEMS {
        let mut threads: Vec<(Thread, CatalogueDimensions)> = Vec::new();
        for s in series {
            for t in s.threads() {
                threads.push((t, catalogue_dimensions(t)?));
            }
        }
        threads.sort_by_erased(|a, b| {
            a.1.major_diameter_mm
                .total_cmp(&b.1.major_diameter_mm)
                .then(b.1.pitch_mm.total_cmp(&a.1.pitch_mm))
        });
        for (t, c) in threads {
            let designation = designation(t);
            let mut r = Row::new(format!("{item}|{designation}"));
            r.push("group", Cell::text(CATALOGUE_GROUP));
            r.push("item", Cell::text(item));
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
            r.push("dimensions_from", Cell::text("formula"));
            r.push("class_limits_in", Cell::text("limits-unified.csv"));
            r.push("source_family", Cell::text(family_id(t.series)));
            r.push("series", Cell::text(series_id(t.series)));
            fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
            rows.push(r);
        }
    }
    Ok(rows)
}
