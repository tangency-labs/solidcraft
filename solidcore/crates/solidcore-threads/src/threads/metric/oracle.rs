//! The metric family's rows of the database's files, `all/limits-metric.csv` and the ISO metric and MJ rows of
//! `catalogue/threads.csv`, for the oracle tests.
//!
//! Compiled for the tests only: what is here exists only because of how the database wrote its files (the
//! order its collection holds the sizes in, its spelling of an MJ designation, its ids, the order it lists the
//! classes in, and its note on a row). A program that uses the library has no need of it.

use super::iso965::{self, Position, Tolerance};
use super::{
    class, mm_text, Class, ClassLimits, Profile, Series, Thread, ISO_COARSE_MAX, K_MINOR_EXTERNAL,
    K_MINOR_INTERNAL, K_MJ_MINOR_INTERNAL, K_MJ_ROOT, K_PITCH, MJ_ROOT_RADIUS,
};
use crate::error::threads::ThreadFailure;
use crate::threads::num::py_round;
use crate::threads::oracle::{fill_catalogue_row, Cell, Row, CATALOGUE_TAP_DRILL_COLUMNS};
use crate::threads::types::Side;
use crate::SolidError;
use solidcore_kernel::sort::SliceSort as _;

/// The operation a failure of this module names.
const OP: &str = "threads::metric::oracle";

/// The database's family id: `controlled_root` for MJ, `iso_metric_large` for M threads from 68 mm, else
/// `iso_metric_small`. (A size in both of the database's metric families, 68 to 100 mm, is written once, under
/// `iso_metric_large`, which comes first in its list of families.)
pub fn family_id(t: Thread) -> &'static str {
    match t.profile() {
        Profile::Mj => "controlled_root",
        Profile::M if t.diameter >= ISO_COARSE_MAX => "iso_metric_large",
        Profile::M => "iso_metric_small",
    }
}

/// The database's series id: `coarse`, `fine`, `mj`, `mj_screw`.
pub const fn series_id(s: Series) -> &'static str {
    match s {
        Series::Coarse => "coarse",
        Series::Fine => "fine",
        Series::MjFastener => "mj",
        Series::MjScrew => "mj_screw",
    }
}

fn comma(hundredths: u32) -> String {
    mm_text(hundredths).replace('.', ",")
}

/// The designation as the database writes it: `M8`, `M8x1`, and for MJ `MJ1,6 x 0,35` (`mil_unj.mj`, with the
/// decimal comma).
pub fn designation(t: Thread) -> String {
    match t.series {
        Series::Coarse => format!("M{}", mm_text(t.diameter)),
        Series::Fine => format!("M{}x{}", mm_text(t.diameter), mm_text(t.pitch)),
        Series::MjFastener | Series::MjScrew => {
            format!("MJ{} x {}", comma(t.diameter), comma(t.pitch))
        }
    }
}

/// The catalogue's column `nominal`: the diameter, with a decimal comma for MJ.
pub fn nominal(t: Thread) -> String {
    match t.profile() {
        Profile::M => mm_text(t.diameter),
        Profile::Mj => comma(t.diameter),
    }
}

/// The order `all/limits-metric.csv` lists the classes of an M thread in: the internal classes
/// (`build_limits.METRIC_INTERNAL`), then the external ones (`build_limits.METRIC_EXTERNAL`, the eighteen of ISO
/// 965-3:2021 table 1). Together they are [`Class::RECOMMENDED`] in another order (a test checks it).
pub const FILE_ORDER: [Class; 27] = [
    class(Position::InternalH, 4, 4),
    class(Position::InternalH, 5, 5),
    class(Position::InternalH, 6, 6),
    class(Position::InternalH, 7, 7),
    class(Position::InternalH, 8, 8),
    class(Position::InternalG, 5, 5),
    class(Position::InternalG, 6, 6),
    class(Position::InternalG, 7, 7),
    class(Position::InternalG, 8, 8),
    class(Position::ExternalH, 3, 4),
    class(Position::ExternalH, 4, 4),
    class(Position::ExternalH, 5, 4),
    class(Position::ExternalH, 5, 6),
    class(Position::ExternalH, 6, 6),
    class(Position::ExternalH, 7, 6),
    class(Position::ExternalG, 4, 4),
    class(Position::ExternalG, 5, 4),
    class(Position::ExternalG, 5, 6),
    class(Position::ExternalG, 6, 6),
    class(Position::ExternalG, 7, 6),
    class(Position::ExternalG, 8, 8),
    class(Position::ExternalG, 9, 8),
    class(Position::ExternalF, 6, 6),
    class(Position::ExternalE, 6, 6),
    class(Position::ExternalE, 7, 6),
    class(Position::ExternalE, 8, 8),
    class(Position::ExternalE, 9, 8),
];

/// The classes of a thread ([`Thread::classes`]) in the order of the file: [`FILE_ORDER`] for an M thread; for
/// an MJ thread 4h6h, then 4H6H or 4H5H, the order [`Thread::classes`] gives them in.
pub fn file_classes(t: Thread) -> Vec<Class> {
    let classes = t.classes();
    match t.profile() {
        Profile::Mj => classes,
        Profile::M => FILE_ORDER
            .into_iter()
            .filter(|c| classes.contains(c))
            .collect(),
    }
}

/// The MJ fastener sizes the database's collection held before it read the federal standard (`raw/controlled_root.json`,
/// series `mj`): every diameter up to 39 mm with one pitch, the fine one where table XXI.1 has one. They stand
/// first, then the rest of table XXI.1 in its order (`mil_unj.mj` adds what the collection lacks).
pub const MJ_COLLECTED_UP_TO: u32 = 3900;

/// The fine-pitch sizes from 68 mm that the database's metric collection held before it read ISO 261
/// (`raw/iso_metric_large.json`, every pair to 100 mm except the single-pitch diameters 78 and 82 mm, which ISO 261
/// added), and the sizes over 100 mm added to it first (`fix/iso_metric_large.json`, the rows whose diameter and
/// pitch `tidy.py` reads from the designation). They stand first, in ascending order; the rest of ISO 261's plan
/// from 68 mm follows (`iso_primary.py`). (diameter, pitch, hundredths of a millimetre)
pub const LARGE_COLLECTED_OVER_100: [(u32, u32); 11] = [
    (10500, 200),
    (11000, 200),
    (12000, 200),
    (13000, 200),
    (14000, 200),
    (15000, 200),
    (16000, 300),
    (17000, 300),
    (18000, 300),
    (19000, 300),
    (20000, 300),
];

/// Fine-pitch sizes below 68 mm that the collection lacked and ISO 261 added (`iso_primary.py`): they stand after
/// the collected rows.
pub const SMALL_ADDED_FROM_ISO_261: [(u32, u32); 2] = [(2600, 150), (3800, 150)];

fn sorted(mut v: Vec<Thread>) -> Vec<Thread> {
    v.sort_by_key_erased(|t| (t.diameter, t.pitch));
    v
}

/// The sizes of `all/limits-metric.csv`, in its order: the MJ fastener and screw threads, then the M threads
/// from 68 mm (coarse, then fine), then those below (coarse, then fine), each group as the database's collection
/// holds it (see [`MJ_COLLECTED_UP_TO`], [`LARGE_COLLECTED_OVER_100`], [`SMALL_ADDED_FROM_ISO_261`]). Every
/// thread of every series, each once.
pub fn limits_file_sizes() -> Vec<Thread> {
    let mut out = Vec::new();

    // MJ fastener: the collected rows, then table XXI.1 by diameter, coarse before fine.
    let fastener = Series::MjFastener.threads();
    let collected: Vec<Thread> = super::MJ_DIAMETERS
        .iter()
        .filter(|&&d| d <= MJ_COLLECTED_UP_TO)
        .filter_map(|&d| {
            fastener
                .iter()
                .filter(|t| t.diameter == d)
                .min_by_key(|t| t.pitch)
                .copied()
        })
        .collect();
    out.extend(collected.iter().copied());
    out.extend(fastener.iter().filter(|t| !collected.contains(t)).copied());
    out.extend(Series::MjScrew.threads());

    let coarse = Series::Coarse.threads();
    let fine = Series::Fine.threads();

    // From 68 mm.
    out.extend(
        coarse
            .iter()
            .filter(|t| t.diameter >= ISO_COARSE_MAX)
            .copied(),
    );
    let large: Vec<Thread> = fine
        .iter()
        .filter(|t| t.diameter >= ISO_COARSE_MAX)
        .copied()
        .collect();
    let held = |t: &Thread| {
        (t.diameter <= 10000 && !super::ISO_SINGLE.iter().any(|s| s.0 == t.diameter))
            || LARGE_COLLECTED_OVER_100.contains(&(t.diameter, t.pitch))
    };
    out.extend(sorted(large.iter().filter(|t| held(t)).copied().collect()));
    out.extend(sorted(large.iter().filter(|t| !held(t)).copied().collect()));

    // Below 68 mm.
    out.extend(
        coarse
            .iter()
            .filter(|t| t.diameter < ISO_COARSE_MAX)
            .copied(),
    );
    let small: Vec<Thread> = fine
        .iter()
        .filter(|t| t.diameter < ISO_COARSE_MAX)
        .copied()
        .collect();
    let added = |t: &Thread| SMALL_ADDED_FROM_ISO_261.contains(&(t.diameter, t.pitch));
    out.extend(sorted(
        small.iter().filter(|t| !added(t)).copied().collect(),
    ));
    out.extend(small.iter().filter(|t| added(t)).copied());
    out
}

/// The note of an MJ row (`build_limits.metric_rows`).
pub const MJ_NOTE: &str = "MJ profile: minor diameters are those of the rounded root";
/// The note of a row whose pitch diameter tolerance is a cell restored by the step between grades.
pub const RESTORED_NOTE: &str = "the pitch diameter tolerance is an evident misprint on the reference page, corrected by the step between grades (not from a primary source)";
/// The note of a row whose pitch diameter tolerance breaks the step between grades (none does).
pub const BREAKS_THE_STEP_NOTE: &str =
    "the pitch diameter tolerance breaks the step between grades on the reference page (probable misprint)";

fn off(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) if a != 0.0 && b != 0.0 => {
            let r = a.max(b) / a.min(b);
            !(1.22..=1.32).contains(&r)
        }
        _ => false,
    }
}

/// Whether a cell of a pitch diameter row breaks the factor of about 1.25 between neighbouring grades
/// (`build_limits.metric_rows`, `odd`): a broken step involves two cells; the one that sits regularly with its
/// other neighbour is not the odd one, and when that does not decide it both are doubtful.
pub fn breaks_the_step(range: (u32, u32), pitch: u16, side: Side, grade: u8) -> bool {
    let cell = |g: i32| {
        u8::try_from(g)
            .ok()
            .and_then(|g| iso965::row_pitch_tolerance(range, pitch, side, g))
    };
    let g = i32::from(grade);
    let v = cell(g);
    for near in [g - 1, g + 1] {
        let w = cell(near);
        if off(v, w) {
            let (mine, theirs) = (cell(2 * g - near), cell(2 * near - g));
            let v_fits = mine.is_some() && !off(v, mine);
            let w_fits = theirs.is_some() && !off(w, theirs);
            if !v_fits || w_fits {
                return true;
            }
        }
    }
    false
}

/// The column `note`: the MJ note, or what the row's pitch diameter tolerance stands on (`doubt`).
pub fn note(t: Thread, c: &ClassLimits) -> String {
    if t.profile() == Profile::Mj {
        return MJ_NOTE.to_string();
    }
    if c.restored_misprint.is_some() {
        return RESTORED_NOTE.to_string();
    }
    match iso965::pitch_tolerance_row(t.diameter(), t.pitch()) {
        Some((range, q)) if breaks_the_step(range, q, c.side, c.class.pitch_grade()) => {
            BREAKS_THE_STEP_NOTE.to_string()
        }
        _ => String::new(),
    }
}

/// The rows of `all/limits-metric.csv`, one per thread and class, as `build_limits.metric_rows` writes them. Key:
/// `family_id|series|designation|class`. The column `tolerances_from` is [`ClassLimits::provenance`], which every
/// row of the tables has.
pub fn limits_file_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for t in limits_file_sizes() {
        let des = designation(t);
        for c in file_classes(t) {
            let x = t.limits(c)?;
            let name = c.name();
            let mut r = Row::new(format!(
                "{}|{}|{}|{}",
                family_id(t),
                series_id(t.series),
                des,
                name
            ));
            r.push("family_id", Cell::text(family_id(t)));
            r.push("series", Cell::text(series_id(t.series)));
            r.push("designation", Cell::text(des.clone()));
            r.push("class", Cell::text(name));
            r.push("side", Cell::text(x.side.as_csv()));
            r.push("deviation_um", Cell::Number(x.deviation));
            for (column, v) in [
                ("major_max_mm", x.limits.major_max),
                ("major_min_mm", x.limits.major_min),
                ("pitch_max_mm", x.limits.pitch_max),
                ("pitch_min_mm", x.limits.pitch_min),
                ("minor_max_mm", x.limits.minor_max),
                ("minor_min_mm", x.limits.minor_min),
            ] {
                r.push(column, Cell::number(v));
            }
            let standing = x.provenance.ok_or_else(|| {
                SolidError::new(
                    OP,
                    ThreadFailure::NotFound {
                        what: "standing of a row of the tables",
                    },
                )
            })?;
            r.push("tolerances_from", Cell::Provenance(standing));
            r.push("note", Cell::Text(note(t, &x)));
            rows.push(r);
        }
    }
    Ok(rows)
}

/// The catalogue's group for the metric threads (`build_all.CHECKLIST`).
pub const CATALOGUE_GROUP: &str = "1. Metric and unified fastener threads";

/// The catalogue's items for the metric threads and the series each holds (`build_all.CHECKLIST`).
pub const CATALOGUE_ITEMS: [(&str, &[Series]); 3] = [
    ("ISO metric coarse (M)", &[Series::Coarse]),
    ("ISO metric fine (M)", &[Series::Fine]),
    ("MJ", &[Series::MjFastener, Series::MjScrew]),
];

fn r4(x: f64) -> crate::Result<f64> {
    py_round(x, 4).ok_or_else(|| {
        SolidError::new(
            OP,
            ThreadFailure::Arithmetic {
                what: "catalogue dimension",
            },
        )
    })
}

/// The ISO metric and MJ rows of `catalogue/threads.csv`, in its order (item by item, each by major diameter and
/// then from the coarsest pitch, as `build_catalogue.py` sorts them). Key: `item|designation`. The diameters are
/// `round(D - k P, 4)` (`build_core.v60`, `build_all.j_form`).
pub fn catalogue_rows() -> crate::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for (item, series) in CATALOGUE_ITEMS {
        let mut threads: Vec<Thread> = series.iter().flat_map(|s| s.threads()).collect();
        threads.sort_by_erased(|a, b| a.diameter.cmp(&b.diameter).then(b.pitch.cmp(&a.pitch)));
        for t in threads {
            let (d, p) = (t.diameter(), t.pitch());
            let mj = t.profile() == Profile::Mj;
            let (k_internal, k_root) = if mj {
                (K_MJ_MINOR_INTERNAL, K_MJ_ROOT)
            } else {
                (K_MINOR_INTERNAL, K_MINOR_EXTERNAL)
            };
            let mut r = Row::new(format!("{item}|{}", designation(t)));
            r.push("group", Cell::text(CATALOGUE_GROUP));
            r.push("item", Cell::text(item));
            r.push("designation", Cell::text(designation(t)));
            r.push("nominal", Cell::text(nominal(t)));
            r.push("major_diameter_mm", Cell::Number(d));
            r.push("pitch_mm", Cell::Number(p));
            r.push("tpi", Cell::Empty);
            r.push("pitch_diameter_mm", Cell::Number(r4(d - K_PITCH * p)?));
            r.push(
                "minor_diameter_internal_mm",
                Cell::Number(r4(d - k_internal * p)?),
            );
            r.push(
                "root_diameter_external_mm",
                Cell::Number(r4(d - k_root * p)?),
            );
            let (rmin, rmax) = if mj {
                (
                    Cell::Number(r4(MJ_ROOT_RADIUS.0 * p)?),
                    Cell::Number(r4(MJ_ROOT_RADIUS.1 * p)?),
                )
            } else {
                (Cell::Empty, Cell::Empty)
            };
            r.push("root_radius_external_min_mm", rmin);
            r.push("root_radius_external_max_mm", rmax);
            r.push("dimensions_from", Cell::text("formula"));
            r.push("class_limits_in", Cell::text("limits-metric.csv"));
            r.push("source_family", Cell::text(family_id(t)));
            r.push("series", Cell::text(series_id(t.series)));
            fill_catalogue_row(&mut r, &CATALOGUE_TAP_DRILL_COLUMNS);
            rows.push(r);
        }
    }
    Ok(rows)
}

/// The tolerance kinds of a table row as `all/tables-all.csv` writes their columns: `TD2 grade 4`, `Td grade 6`.
pub fn column(t: Tolerance, grade: u8) -> String {
    format!("{} grade {grade}", t.symbol())
}
