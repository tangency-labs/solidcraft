//! The trapezoidal family's rows of the database's files, `all/limits-trapezoidal.csv` and the Tr rows of
//! `catalogue/threads.csv`, for the oracle tests.
//!
//! Built for the tests only: what is here exists only because of how the database wrote its files (in what order
//! it lists the threads, its ids, its note). A program that uses the library has no need of it.

use super::{crest_clearance_um, Class, ClassLimits, Pitch, Series, Source, Thread};
use crate::threads::num::py_round;
use crate::threads::oracle::{fill_catalogue_row, Cell, Row};
use crate::threads::types::Side;
use crate::threads::ThreadFailure;
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation the failures of this module name.
const OP: &str = "threads::trapezoidal::oracle";

/// The database's family id.
pub const FAMILY_ID: &str = "trapezoidal";

/// The database's series id (column `series`) for the one series.
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::Tr => "all_pitches",
    }
}

/// The two threads of the plan the collection lacked, which the database added from ISO 2902's sample
/// (`iso_primary.py`: `added = ... sorted(tr - have)`). They stand after the collected rows. (mm, µm)
pub const PLAN_SIZES_ADDED: [(u16, u32); 2] = [(16, 4000), (160, 6000)];

fn added_threads() -> crate::Result<Vec<Thread>> {
    PLAN_SIZES_ADDED
        .iter()
        .map(|&(d, um)| {
            Pitch::from_um(um)
                .and_then(|pitch| Thread::new(d, pitch))
                .ok_or_else(|| {
                    SolidError::new(
                        OP,
                        ThreadFailure::NotFound {
                            what: "thread of the plan",
                        },
                    )
                })
        })
        .collect()
}

/// The threads of `all/limits-trapezoidal.csv`, in its order: the threads of ISO 2902's plan, which are the
/// trapezoidal sizes of `threads-master.json` that are not rejected (`build_limits.trapezoidal_rows` skips a size
/// whose status begins "not in"). First the collected rows (the plan without [`PLAN_SIZES_ADDED`]) by ascending
/// diameter and pitch, then [`PLAN_SIZES_ADDED`].
pub fn limits_file_threads() -> crate::Result<Vec<Thread>> {
    let added = added_threads()?;
    let mut threads: Vec<Thread> = Series::Tr
        .threads()
        .into_iter()
        .filter(|t| !added.contains(t))
        .collect();
    threads.sort_erased();
    threads.extend(added);
    Ok(threads)
}

/// The note the database writes on a row: a nut row whose TD2 is ISO 965-1's value rather than the chart's
/// (`build_limits.trapezoidal_rows`, `odd`). The one cell that gives it ([`super::TOLERANCE_CELLS`], 180 to 355 mm,
/// P 4) holds no thread of the plan, so no row of the file has a note.
pub fn has_note(l: &ClassLimits) -> bool {
    l.side == Side::Internal && l.pitch_tolerance_from == Source::Iso965InsteadOfChart
}

/// The rows of `all/limits-trapezoidal.csv`, one per thread and class, as `build_limits.trapezoidal_rows` writes
/// them: every class of [`Class::ALL`] whose range holds the diameter and whose tolerances a free page gives.
/// Key: `series|designation|class`. The column `note` is free text and is given as [`Cell::Present`].
pub fn limits_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in limits_file_threads()? {
        let designation = t.designation();
        for class in Class::ALL {
            let (low, high) = class.diameters();
            if t.diameter() < low || t.diameter() > high {
                continue;
            }
            let l = match t.limits(class) {
                Ok(l) => l,
                Err(e) if matches!(e.thread_failure(), Some(ThreadFailure::NotFound { .. })) => {
                    continue
                }
                Err(e) => return Err(e),
            };
            let mut r = Row::new(format!(
                "{}|{}|{}",
                series_id(Series::Tr),
                designation,
                class.name()
            ));
            r.push("family_id", Cell::text(FAMILY_ID));
            r.push("series", Cell::text(series_id(Series::Tr)));
            r.push("designation", Cell::text(designation.clone()));
            r.push("class", Cell::text(class.name()));
            r.push("side", Cell::text(l.side.as_csv()));
            for (name, v) in l.limits.named() {
                r.push(mm_column(name), Cell::number(v));
            }
            r.push("tolerances_from", Cell::Provenance(l.provenance));
            r.push("note", Cell::Present(has_note(&l)));
            rows.push(r);
        }
    }
    Ok(rows)
}

fn mm_column(name: &str) -> &'static str {
    match name {
        "major_max" => "major_max_mm",
        "major_min" => "major_min_mm",
        "pitch_max" => "pitch_max_mm",
        "pitch_min" => "pitch_min_mm",
        "minor_max" => "minor_max_mm",
        _ => "minor_min_mm",
    }
}

/// The catalogue's group and item for the trapezoidal threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "3. Power transmission and motion threads";
/// See [`CATALOGUE_GROUP`].
pub const CATALOGUE_ITEM: &str = "Trapezoidal (Tr)";

/// The dimensions the catalogue gives a trapezoidal thread, millimetres, exactly as it writes them
/// (`build_core.trapezoidal`, each `round(value, 4)`).
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::struct_field_names)] // each field is named after the catalogue's column
pub struct CatalogueDimensions {
    /// `major_diameter_mm`: `round(d, 4)`.
    pub major_diameter_mm: f64,
    /// `pitch_mm`: `round(p, 5)`.
    pub pitch_mm: f64,
    /// `pitch_diameter_mm`: `round(d - 0.5 * p, 4)`.
    pub pitch_diameter_mm: f64,
    /// `minor_diameter_internal_mm`: `round(d - p, 4)`.
    pub minor_diameter_internal_mm: f64,
    /// `root_diameter_external_mm`: `round(d - p - 2 * ac, 4)`.
    pub root_diameter_external_mm: f64,
    /// `major_diameter_internal_mm`: `round(d + 2 * ac, 4)`.
    pub major_diameter_internal_mm: f64,
    /// `crest_clearance_mm`: `round(ac, 4)`.
    pub crest_clearance_mm: f64,
}

/// The catalogue's dimensions of a thread, in the script's float steps: d and p the floats of
/// `threads-master.json`, ac the float `0.15`, `0.25`, `0.5` or `1.0` of `build_core.trapezoidal`.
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
    let p = t.pitch().mm();
    let ac = f64::from(crest_clearance_um(t.pitch())) / 1000.0;
    let r4 = |x: f64| py_round(x, 4).ok_or_else(fail);
    Ok(CatalogueDimensions {
        major_diameter_mm: r4(d)?,
        pitch_mm: py_round(p, 5).ok_or_else(fail)?,
        pitch_diameter_mm: r4(d - 0.5 * p)?,
        minor_diameter_internal_mm: r4(d - p)?,
        root_diameter_external_mm: r4(d - p - 2.0 * ac)?,
        major_diameter_internal_mm: r4(d + 2.0 * ac)?,
        crest_clearance_mm: r4(ac)?,
    })
}

/// The Tr rows of `catalogue/threads.csv`, in its order (by major diameter, then by pitch from the coarsest, as
/// `build_catalogue.py` sorts them): the threads of ISO 2902's plan. Key: `item|designation`. Only the columns the
/// rules give are filled; the evidence columns are the collection's (see the test that compares them).
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in Series::Tr.threads() {
        let c = catalogue_dimensions(t)?;
        let designation = t.designation();
        let mut r = Row::new(format!("{CATALOGUE_ITEM}|{designation}"));
        r.push("group", Cell::text(CATALOGUE_GROUP));
        r.push("item", Cell::text(CATALOGUE_ITEM));
        r.push("designation", Cell::text(designation));
        r.push("nominal", Cell::text(format!("{}", t.diameter())));
        r.push("major_diameter_mm", Cell::Number(c.major_diameter_mm));
        r.push("pitch_mm", Cell::Number(c.pitch_mm));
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
            "major_diameter_internal_mm",
            Cell::Number(c.major_diameter_internal_mm),
        );
        r.push("crest_clearance_mm", Cell::Number(c.crest_clearance_mm));
        r.push("dimensions_from", Cell::text("formula"));
        r.push("class_limits_in", Cell::text("limits-trapezoidal.csv"));
        r.push("source_family", Cell::text(FAMILY_ID));
        r.push("series", Cell::text(series_id(Series::Tr)));
        fill_catalogue_row(&mut r, &[]);
        rows.push(r);
    }
    Ok(rows)
}
