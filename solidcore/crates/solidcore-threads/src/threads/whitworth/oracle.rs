//! The Whitworth family's rows of the database's files, `all/limits-whitworth.csv` and the BSW, BSF and BA rows
//! of `catalogue/threads.csv`, for the oracle tests.
//!
//! Built for the tests only: what is here exists only because of how the database wrote its files (its ids, its
//! notes, the precision its collection stored a pitch with, the unrounded millimetre formula of its catalogue). A
//! program that uses the library has no need of it.

use super::{ClassLimits, Misprint, Series, Side, Thread, BA_RULE, DEPTH_FACTOR};
use crate::threads::num::py_round;
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::types::Limits;
use crate::threads::ThreadFailure;
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

const OP: &str = "threads::whitworth::oracle";

/// The database's family id (`family_id`, `source_family`): `whitworth` for BSW and BSF, `british_association`
/// for BA.
pub const fn family_id(series: Series) -> &'static str {
    match series {
        Series::Ba => "british_association",
        _ => "whitworth",
    }
}

/// The database's series id (column `series`): `coarse`, `fine`, `ba`.
pub const fn series_id(series: Series) -> &'static str {
    match series {
        Series::Bsw => "coarse",
        Series::Bsf => "fine",
        Series::Ba => "ba",
    }
}

/// The text of the column `length_of_engagement_basis`: the tolerances are based on one diameter (footnote 1 of
/// tables 149 and 150).
pub const ENGAGEMENT_BASIS: &str = "one diameter";

/// The note of a screw row (`build_limits.whitworth_rows`, `screw`).
pub const SCREW_NOTE: &str = "minor_max is the British basic minor diameter, which the handbook gives as the largest minor diameter of the screw; \
the limits of the major diameter of the British form are not in the handbook, which tabulates the American truncated form";
/// The note of a nut row (`build_limits.whitworth_rows`, `nut`).
pub const NUT_NOTE: &str = "major_min is the basic major diameter; minor_max is the largest minor diameter of the nut, which the handbook set to \
agree with BS 84-1940; the smallest is given there for the American truncated form only";
/// Added to the note of every class 1 row (`build_limits.whitworth_rows`, `american`).
pub const CLASS_1_NOTE: &str =
    "; class 1 (loose) is an American class with an allowance: the handbook says it has no British equivalent";

/// What the database adds to the note of a row whose printed value is a misprint not followed
/// (`build_limits.whitworth_rows`, `misprint`), from the library's [`Misprint`]: the printed value, the limit in
/// words and the value given.
pub fn misprint_note(m: &Misprint) -> String {
    let quantity = match m.quantity {
        "pitch_max" => "largest pitch diameter".to_string(),
        other => other.replace('_', " "),
    };
    format!(
        "; the handbook's table prints {} for the {quantity} of this class, a misprint: the basic pitch diameter less the allowance is {}, which is kept",
        m.printed, m.given
    )
}

/// The column `note` as the database writes it: the screw's or the nut's text, the class 1 sentence, and the
/// misprint not followed ([`ClassLimits::misprint_not_followed`], [`misprint_note`]).
pub fn note(l: &ClassLimits) -> String {
    let mut note = match l.side {
        Side::External => SCREW_NOTE,
        Side::Internal => NUT_NOTE,
    }
    .to_string();
    if l.class.fit().has_allowance() {
        note.push_str(CLASS_1_NOTE);
    }
    if let Some(m) = &l.misprint_not_followed {
        note.push_str(&misprint_note(m));
    }
    note
}

/// The threads of `all/limits-whitworth.csv`, in its order: the sizes of table 149 (BSW), then of table 150 (BSF).
pub fn limits_file_threads() -> Vec<Thread> {
    [Series::Bsw, Series::Bsf]
        .into_iter()
        .flat_map(Series::threads)
        .filter(|t| t.in_handbook_tables())
        .collect()
}

/// The rows of `all/limits-whitworth.csv`, one per thread, class and side, as `build_limits.whitworth_rows`
/// writes them. Key: `series|designation|class|side`.
pub fn limits_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in limits_file_threads() {
        let designation = t.designation();
        for class in t.classes() {
            let l = t.limits(class)?;
            let mm = l.limits.to_mm_as_written()?;
            let s = series_id(t.series());
            let mut r = Row::new(format!(
                "{s}|{designation}|{}|{}",
                class.fit().name(),
                l.side.as_csv()
            ));
            r.push("family_id", Cell::text(family_id(t.series())));
            r.push("series", Cell::text(s));
            r.push("designation", Cell::text(designation.clone()));
            r.push("class", Cell::text(class.fit().name()));
            r.push("side", Cell::text(l.side.as_csv()));
            r.push("allowance_in", Cell::number(l.allowance));
            for ((name_in, v), (name_mm, w)) in
                inch_columns(&l.limits).into_iter().zip(mm_columns(&mm))
            {
                r.push(name_in, Cell::number(v));
                r.push(name_mm, Cell::number(w));
            }
            r.push("length_of_engagement_basis", Cell::text(ENGAGEMENT_BASIS));
            r.push("note", Cell::Text(note(&l)));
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

/// The dimensions the catalogue gives a thread, millimetres, exactly as it writes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogueDimensions {
    /// `major_diameter_mm`.
    pub major_diameter_mm: f64,
    /// `pitch_mm`.
    pub pitch_mm: f64,
    /// `tpi` (BSW and BSF).
    pub tpi: Option<f64>,
    /// `pitch_diameter_mm`.
    pub pitch_diameter_mm: f64,
    /// `minor_diameter_mm`.
    pub minor_diameter_mm: f64,
    /// `thread_depth_mm`.
    pub thread_depth_mm: f64,
}

/// The catalogue's dimensions (`build_all.py` with `build_core.whitworth` and `build_core.ba`).
///
/// BSW and BSF: from the collection's major diameter `round(D * 25.4, 4)` and its pitch, which `fixlib` stored
/// as `round(25.4 / n, 6)`: h = 0.640327 p, `round(D - h, 4)`, `round(D - 2 * h, 4)`, `round(h, 4)`, and the pitch
/// written `round(p, 5)`. These are the unrounded formula in millimetres, not the handbook's four-place inch
/// values. BA: the library's two-figure pitch and diameter, `round(D - 0.6 * p, 4)`, `round(D - 1.2 * p, 4)`,
/// `round(0.6 * p, 4)`.
pub fn catalogue_dimensions(t: Thread) -> crate::Result<CatalogueDimensions> {
    let fail = || {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "catalogue dimension",
            },
        )
    };
    let r = |x: f64, n: u32| py_round(x, n).ok_or_else(fail);
    if let (Some(d_in), Some(n)) = (t.diameter_in(), t.tpi()) {
        let d = r(d_in * 25.4, 4)?;
        let p = r(25.4 / n, 6)?;
        let h = DEPTH_FACTOR * p;
        Ok(CatalogueDimensions {
            major_diameter_mm: r(d, 4)?,
            pitch_mm: r(p, 5)?,
            tpi: Some(n),
            pitch_diameter_mm: r(d - h, 4)?,
            minor_diameter_mm: r(d - 2.0 * h, 4)?,
            thread_depth_mm: r(h, 4)?,
        })
    } else {
        let b = t.basic()?;
        let (d, p) = (b.major, b.pitch);
        let k = BA_RULE.depth_factor;
        Ok(CatalogueDimensions {
            major_diameter_mm: r(d, 4)?,
            pitch_mm: r(p, 5)?,
            tpi: None,
            pitch_diameter_mm: r(d - k * p, 4)?,
            minor_diameter_mm: r(d - 1.2 * p, 4)?,
            thread_depth_mm: r(k * p, 4)?,
        })
    }
}

/// The catalogue's group for the family (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "4. Speciality and legacy threads";

/// The catalogue's items for the family and the series each holds (`build_all.CHECKLIST`).
pub const CATALOGUE_ITEMS: [(&str, Series); 3] = [
    ("Whitworth BSW", Series::Bsw),
    ("Whitworth BSF", Series::Bsf),
    ("BA", Series::Ba),
];

/// The catalogue's nominal size: `1-1/8 in` for BSW and BSF, the number for BA.
pub fn nominal(t: Thread) -> String {
    match t.series() {
        Series::Ba => t.nominal(),
        _ => format!("{} in", t.nominal()),
    }
}

/// The catalogue's designation: `1-1/8 BSW`, `2BA` (the library's own).
pub fn designation(t: Thread) -> String {
    t.designation()
}

/// The BSW, BSF and BA rows of `catalogue/threads.csv`, in its order (item by item, each by major diameter and
/// then by pitch from the coarsest, as `build_catalogue.py` sorts them). Key: `item|designation`.
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for (item, series) in CATALOGUE_ITEMS {
        let mut threads: Vec<(Thread, CatalogueDimensions)> = Vec::new();
        for t in series.threads() {
            threads.push((t, catalogue_dimensions(t)?));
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
            r.push("tpi", Cell::number(c.tpi));
            r.push("pitch_diameter_mm", Cell::Number(c.pitch_diameter_mm));
            r.push("minor_diameter_mm", Cell::Number(c.minor_diameter_mm));
            r.push("thread_depth_mm", Cell::Number(c.thread_depth_mm));
            r.push("dimensions_from", Cell::text("formula"));
            r.push(
                "class_limits_in",
                Cell::text(if t.in_handbook_tables() {
                    "limits-whitworth.csv"
                } else {
                    ""
                }),
            );
            r.push("source_family", Cell::text(family_id(series)));
            r.push("series", Cell::text(series_id(series)));
            fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
            rows.push(r);
        }
    }
    Ok(rows)
}
