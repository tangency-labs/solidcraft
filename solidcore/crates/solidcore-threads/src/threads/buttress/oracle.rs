//! The buttress family's rows of the database's files, `all/limits-buttress.csv` and the buttress rows of
//! `catalogue/threads.csv`, for the oracle tests.
//!
//! Built for the tests only: what is here exists only because of how the database wrote its files (its ids, the
//! words of its notes, a publisher's list it collected, the precision the collection stored a pitch with). A
//! program that uses the library has no need of it.

use super::{
    Class, ClassLimits, Series, TableValue, Thread, Tpi, ENGAGEMENT_HEIGHT, EXTERNAL_MINOR_FACTOR,
    INTERNAL_MAJOR_FACTOR, METRIC_INTERNAL_MINOR_FACTOR, METRIC_PITCH_DIAMETER_FACTOR,
    METRIC_ROOT_DEPTH,
};
use crate::threads::num::{format_g, py_round};
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::types::{Limits, Side};
use crate::threads::ThreadFailure;
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation the failures of this module name.
const OP: &str = "threads::buttress::oracle";

/// The database's family id.
pub const FAMILY_ID: &str = "buttress";

/// The database's series id of the handbook's preferred diameters with their suggested pitches.
pub const PREFERRED_SERIES_ID: &str = "ansi_b1_9_preferred";
/// The database's series id of the inch pairs it collected from a publisher's calculator ([`COLLECTED_INCH`]).
pub const COLLECTED_SERIES_ID: &str = "ansi_b1_9_inch";
/// The database's series id of the metric threads.
pub const METRIC_SERIES_ID: &str = "din513_s";

/// The inch pairs the collection took from one publisher's calculator ("Buttress thread calculator (ANSI
/// B1.9-1973)", Amesweb, source 303 of the family; `add_gap_families.BUTT`), as (sixteenths of an inch, threads per
/// inch). Not a standard series: `apply_primary.py` notes that the handbook introduces none and that all of these
/// lie within its suggestions but 3/4-20. The limits file writes a row of this list only when the handbook's
/// preferred series does not have the thread (`build_limits.buttress_rows`), so only 3/4-20 BUTT stands there.
pub const COLLECTED_INCH: [(u16, &[u16]); 20] = [
    (8, &[12, 16, 20]),
    (10, &[12, 16, 20]),
    (12, &[12, 16, 20]),
    (14, &[10, 12, 16]),
    (16, &[10, 12, 16]),
    (20, &[8, 10, 12]),
    (22, &[8, 10, 12]),
    (24, &[8, 10, 12]),
    (28, &[6, 8, 10]),
    (32, &[4, 6, 8, 10]),
    (36, &[6, 8, 10]),
    (40, &[6, 8, 10]),
    (44, &[5, 6, 8]),
    (48, &[5, 6, 8]),
    (56, &[5, 6, 8]),
    (64, &[5, 6, 8]),
    (72, &[4, 5, 6]),
    (80, &[4, 5, 6]),
    (88, &[4, 5, 6]),
    (96, &[4, 5, 6]),
];

/// The collected threads, in the collection's order.
pub fn collected_threads() -> Vec<Thread> {
    let mut out = Vec::new();
    for (s, tpis) in COLLECTED_INCH {
        for &n in tpis {
            let t = n
                .checked_mul(4)
                .and_then(Tpi::from_quarters)
                .and_then(|tpi| Thread::inch(u32::from(s) * 625, tpi));
            if let Some(t) = t {
                out.push(t);
            }
        }
    }
    out
}

/// The text of the column `length_of_engagement_basis`: the formula's length of engagement (par. 6 (a), "If the
/// length of engagement is taken as 10p").
pub const ENGAGEMENT_BASIS: &str = "ten pitches";

/// The threads per inch as `f"{tpi:g}"` writes them (`20`, `2.5`, `1.25`).
pub fn tpi_g(tpi: Tpi) -> String {
    format_g(tpi.value()).unwrap_or_else(|| tpi.label())
}

/// The note of a row (`h28_power.buttress_tolerance`, the key `note`): the misprint not followed, or that the
/// class's table has no value (and whether the pitch is one the handbook suggests for the range), then whether
/// the allowance was worked out too. Empty when both values are the tables'.
pub fn note(l: &ClassLimits) -> String {
    let t = &l.tolerances;
    let mut parts: Vec<String> = Vec::new();
    match t.pitch_diameter_from {
        TableValue::MisprintNotFollowed(m) => parts.push(m.why.to_string()),
        TableValue::NotPrinted { suggested } => {
            let outside = if suggested {
                String::new()
            } else {
                let tpi = tpi_g(t.tpi);
                format!(
                    " ({tpi} threads per inch is not among the pitches it suggests for this range)"
                )
            };
            parts.push(format!(
                "the handbook's table of class {} tolerances has no value for this diameter range and pitch{outside}; its formula is worked out",
                l.class.name()
            ));
        }
        TableValue::Printed | TableValue::KeptAsPrinted(_) => {}
    }
    if matches!(t.allowance_from, TableValue::NotPrinted { .. }) {
        parts.push("the allowance likewise".to_string());
    }
    parts.join("; ")
}

fn row(series_id: &'static str, t: Thread, class: Class, side: Side) -> crate::Result<Row> {
    let l = t.limits(class, side)?;
    let mm = l.limits.to_mm_as_written()?;
    let designation = t.designation();
    let mut r = Row::new(format!(
        "{series_id}|{designation}|{}|{}",
        class.name(),
        side.as_csv()
    ));
    r.push("family_id", Cell::text(FAMILY_ID));
    r.push("series", Cell::text(series_id));
    r.push("designation", Cell::text(designation));
    r.push("class", Cell::text(class.name()));
    r.push("side", Cell::text(side.as_csv()));
    r.push(
        "allowance_in",
        if side == Side::External {
            Cell::Number(l.allowance())
        } else {
            Cell::Empty
        },
    );
    for ((name_in, v), (name_mm, w)) in inch_columns(&l.limits).into_iter().zip(mm_columns(&mm)) {
        r.push(name_in, Cell::number(v));
        r.push(name_mm, Cell::number(w));
    }
    r.push("length_of_engagement_basis", Cell::text(ENGAGEMENT_BASIS));
    r.push("tolerances_from", Cell::Provenance(l.provenance));
    let n = note(&l);
    r.push(
        "note",
        if n.is_empty() {
            Cell::Empty
        } else {
            Cell::Text(n)
        },
    );
    Ok(r)
}

/// The rows of `all/limits-buttress.csv` in its order (`build_limits.buttress_rows`): the collected threads the
/// preferred series does not have, then the preferred series by diameter, each from the finest suggested pitch;
/// each thread in classes 1, 2, 3, each class external then internal. Key: `series|designation|class|side`.
pub fn limits_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    let preferred = Series::Inch.threads();
    let collected: Vec<Thread> = collected_threads()
        .into_iter()
        .filter(|t| !preferred.contains(t))
        .collect();
    for (series_id, threads) in [
        (COLLECTED_SERIES_ID, collected),
        (PREFERRED_SERIES_ID, preferred),
    ] {
        for t in threads {
            for class in t.classes() {
                for side in [Side::External, Side::Internal] {
                    rows.push(row(series_id, t, class, side)?);
                }
            }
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

/// The number of decimals the collection stored the pitch in millimetres with (`fixlib.row`: `round(25.4 / tpi,
/// 5)`; the metric pitches are whole or half millimetres). The catalogue's diameters are computed from that stored
/// pitch (`build_all.py` takes `pitch_mm` of `threads-master.json`).
pub const CATALOGUE_PITCH_PLACES: u32 = 5;

/// The dimensions the catalogue gives a buttress thread, in millimetres, exactly as it writes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogueDimensions {
    /// `major_diameter_mm`: `round(D * 25.4, 4)` (`fixlib.row`), or the metric diameter.
    pub major_diameter_mm: f64,
    /// `pitch_mm`: the stored pitch.
    pub pitch_mm: f64,
    /// `tpi` (inch threads only).
    pub tpi: Option<f64>,
    /// `pitch_diameter_mm`: `round(d - 0.6 p, 4)` (inch), `round(d - 0.75 P, 4)` (metric).
    pub pitch_diameter_mm: f64,
    /// `minor_diameter_internal_mm`: `round(d - 1.2 p, 4)`, `round(d - 1.5 P, 4)`.
    pub minor_diameter_internal_mm: f64,
    /// `root_diameter_external_mm`: `round(d - 1.32542 p, 4)`, `round(d - 2 * 0.86777 * P, 4)`.
    pub root_diameter_external_mm: f64,
    /// `major_diameter_internal_mm`: `round(d + 0.12542 p, 4)` (inch threads only).
    pub major_diameter_internal_mm: Option<f64>,
}

/// The catalogue's dimensions of a buttress thread (`build_all.buttress_7_45`, `build_all.buttress_3_30`, each
/// value `round(v, 4)`), worked in millimetres from the stored diameter and pitch, in the scripts' order.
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
    if let Some(tpi) = t.tpi() {
        let n = tpi.value();
        let d = r(t.major_diameter() * 25.4, 4)?;
        let p = r(25.4 / n, CATALOGUE_PITCH_PLACES)?;
        Ok(CatalogueDimensions {
            major_diameter_mm: d,
            pitch_mm: p,
            tpi: Some(n),
            pitch_diameter_mm: r(d - ENGAGEMENT_HEIGHT * p, 4)?,
            minor_diameter_internal_mm: r(d - 1.2 * p, 4)?,
            root_diameter_external_mm: r(d - EXTERNAL_MINOR_FACTOR * p, 4)?,
            major_diameter_internal_mm: Some(r(d + INTERNAL_MAJOR_FACTOR * p, 4)?),
        })
    } else {
        let d = t.major_diameter();
        let p = t.metric_pitch().ok_or_else(fail)?.mm();
        Ok(CatalogueDimensions {
            major_diameter_mm: d,
            pitch_mm: p,
            tpi: None,
            pitch_diameter_mm: r(d - METRIC_PITCH_DIAMETER_FACTOR * p, 4)?,
            minor_diameter_internal_mm: r(d - METRIC_INTERNAL_MINOR_FACTOR * p, 4)?,
            root_diameter_external_mm: r(d - 2.0 * METRIC_ROOT_DEPTH * p, 4)?,
            major_diameter_internal_mm: None,
        })
    }
}

/// The catalogue's group for the buttress threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "3. Power transmission and motion threads";

/// The catalogue's items, in its order, with the series each holds (`build_all.CHECKLIST`: `("buttress",
/// "din513")` and `("buttress", "ansi_b1_9_preferred")`).
pub const CATALOGUE_ITEMS: [(&str, Series); 2] = [
    ("Buttress, metric (DIN 513)", Series::Metric),
    ("Buttress, inch (ANSI B1.9)", Series::Inch),
];

/// The buttress rows of `catalogue/threads.csv`, in its order (by item, each by major diameter and then by pitch
/// from the coarsest). Key: `item|designation`.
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
        let (series_id, limits_file) = match series {
            Series::Inch => (PREFERRED_SERIES_ID, Cell::text("limits-buttress.csv")),
            Series::Metric => (METRIC_SERIES_ID, Cell::Empty),
        };
        for (t, c) in threads {
            let designation = t.designation();
            let mut r = Row::new(format!("{item}|{designation}"));
            r.push("group", Cell::text(CATALOGUE_GROUP));
            r.push("item", Cell::text(item));
            r.push("designation", Cell::text(designation));
            r.push("nominal", Cell::text(t.nominal()));
            r.push("major_diameter_mm", Cell::Number(c.major_diameter_mm));
            r.push("pitch_mm", Cell::Number(c.pitch_mm));
            r.push("tpi", Cell::number(c.tpi));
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
                Cell::number(c.major_diameter_internal_mm),
            );
            r.push("dimensions_from", Cell::text("formula"));
            r.push("class_limits_in", limits_file.clone());
            r.push("source_family", Cell::text(FAMILY_ID));
            r.push("series", Cell::text(series_id));
            fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
            rows.push(r);
        }
    }
    Ok(rows)
}
