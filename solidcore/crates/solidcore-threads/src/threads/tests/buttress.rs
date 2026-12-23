//! The buttress family against the database: every row of `all/limits-buttress.csv`, the buttress rows of
//! `catalogue/threads.csv`, the handbook's worked example, the kept cells and the misprint by name, the metric
//! pairs held out, and hostile input to every public function.

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::math::det;
use crate::threads::buttress::{
    self, oracle, Class, Series, TableValue, Thread, Tpi, Wall, KEPT_AS_PRINTED, METRIC_HELD_OUT,
    MISPRINTS_NOT_FOLLOWED,
};
use crate::threads::trapezoidal::Pitch;
use crate::threads::{Provenance, Side, ThreadFailure};

/// Every record and every column of `all/limits-buttress.csv` (1,428 rows: 238 threads, 1 of the collected list
/// and 237 of the handbook's preferred series, in 3 classes and 2 sides). Every column is compared: the numbers
/// exactly, the text columns exactly, `tolerances_from` through [`Provenance`], and `note` exactly as text (written
/// from where each tolerance and the allowance come from).
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-buttress.csv");
    let rows = oracle::limits_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["series", "designation", "class", "side"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 1428,
            cells: 1428 * 21
        }
    );
}

fn is_buttress(t: &Table, r: &[String]) -> bool {
    matches!(
        t.cell(r, "item"),
        "Buttress, metric (DIN 513)" | "Buttress, inch (ANSI B1.9)"
    )
}

/// The selection by item takes exactly the catalogue records of source family `buttress`: 174 metric, 237 inch.
#[test]
fn catalogue_selection_is_the_buttress_items() {
    let table = read_csv("catalogue/threads.csv");
    let (mut metric, mut inch) = (0, 0);
    for r in &table.records {
        assert_eq!(
            is_buttress(&table, r),
            table.cell(r, "source_family") == "buttress",
            "{}",
            table.cell(r, "designation")
        );
        if is_buttress(&table, r) {
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
            if table.cell(r, "item") == "Buttress, metric (DIN 513)" {
                metric += 1;
            } else {
                inch += 1;
            }
        }
    }
    assert_eq!((metric, inch), (174, 237));
}

/// The buttress rows of `catalogue/threads.csv`, in the catalogue's order.
#[test]
fn catalogue_buttress_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_buttress,
            key_columns: &["item", "designation"],
            not_compared: &[
                ("tap_drill_mm", common::TAP_DRILL_COLUMNS),
                ("tap_drill_from", common::TAP_DRILL_COLUMNS),
                ("tap_drills_in", common::TAP_DRILL_COLUMNS),
                (
                    "grade",
                    "the collection's evidence for the size (which sources list it), not a property of the thread",
                ),
                ("evidence", "the collection's evidence for the size, free text"),
                ("publishers", "the collection's sources, not a property of the thread"),
            ],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 411,
            cells: 411 * 23
        }
    );
}

/// The handbook's own example (page 32): 2.080-4, class 2. Allowance 0.0074 (table XIV.5), pitch diameter
/// tolerance 0.0112 and crest tolerance 0.0050 (table XIV.3), and the limits it works out
/// (`build_limits.buttress_rows` stops when they do not come out).
#[test]
fn worked_example() {
    let t = Thread::from_designation("2.080-4 N BUTT").unwrap();
    assert!(!t.in_series());
    assert_eq!(t.designation(), "2.080-4 BUTT");
    let e = t.limits(Class::C2, Side::External).unwrap();
    let tol = e.tolerances;
    assert_eq!(
        (tol.allowance, tol.pitch_diameter, tol.crest),
        (0.0074, 0.0112, 0.005)
    );
    assert_eq!(e.provenance, Provenance::Table);
    let l = e.limits;
    assert_eq!(
        (
            l.major_max,
            l.major_min,
            l.pitch_max,
            l.pitch_min,
            l.minor_max
        ),
        (
            Some(2.0726),
            Some(2.0676),
            Some(1.9226),
            Some(1.9114),
            Some(1.7412)
        )
    );
    let i = t.limits(Class::C2, Side::Internal).unwrap().limits;
    assert_eq!(
        (
            i.major_min,
            i.pitch_min,
            i.pitch_max,
            i.minor_min,
            i.minor_max
        ),
        (
            Some(2.1114),
            Some(1.93),
            Some(1.9412),
            Some(1.78),
            Some(1.785)
        )
    );
    // the same through the free function
    assert_eq!(
        buttress::limits(2.080, 4.0, Class::C2, Side::External).unwrap(),
        e
    );
}

/// The two increments of table XIV.3 as the handbook prints them, in 0.00001 in (`h28_power.BUTTRESS_DIAMETER_INCREMENT`
/// and `BUTTRESS_PITCH_INCREMENT`): the library works them out from 0.002 cbrt(D) and 0.0173 sqrt(p), and each of the
/// 23 must come out as printed. 16 threads per inch is a tie (432.5), which goes to the even unit.
#[test]
fn increments_are_table_xiv_3() {
    const DIAMETER: [u32; 9] = [168, 189, 215, 252, 296, 342, 400, 470, 543];
    const PITCH: [u32; 14] = [
        387, 432, 499, 547, 612, 706, 774, 865, 999, 1094, 1223, 1413, 1547, 1730,
    ];
    let d: Vec<Option<u32>> = (0..9).map(buttress::diameter_increment).collect();
    assert_eq!(d, DIAMETER.map(Some));
    let p: Vec<Option<u32>> = Tpi::ALL
        .into_iter()
        .map(buttress::pitch_increment)
        .collect();
    assert_eq!(p, PITCH.map(Some));
    assert_eq!(buttress::diameter_increment(9), None);
    assert_eq!(buttress::diameter_increment(usize::MAX), None);
}

/// Every cell kept as printed, by name: the limits take the printed value; the formula's value stands beside it.
/// The class 3 cells are the allowance of every class, so they change the external limits of all three classes.
#[test]
fn kept_cells_by_name() {
    // (diameter, tpi, class, printed pitch diameter tolerance, formula)
    let cases = [
        (1.0, 12.0, Class::C1, 0.0104, 103),
        (1.0, 10.0, Class::C1, 0.0111, 110),
        (4.0, 5.0, Class::C1, 0.0160, 161),
        (24.0, 5.0, Class::C1, 0.0197, 198),
        (24.0, 8.0, Class::C2, 0.0115, 116),
        (1.0, 16.0, Class::C3, 0.0042, 41),
        (16.0, 1.25, Class::C3, 0.0135, 134),
    ];
    assert_eq!(cases.len(), KEPT_AS_PRINTED.len());
    for (d, n, class, printed, formula) in cases {
        let l = buttress::limits(d, n, class, Side::Internal).unwrap();
        let k = l.kept_as_printed();
        assert!(
            k.iter()
                .any(|k| k.class == class && k.formula_units() == Some(formula)),
            "{d}-{n} {class}"
        );
        assert_eq!(l.tolerances.pitch_diameter, printed);
        assert_eq!(l.provenance, Provenance::Table);
    }
    // 1-16 class 1: its own cell is printed as the formula gives it, its allowance (class 3) is kept as printed
    let l = buttress::limits(1.0, 16.0, Class::C1, Side::External).unwrap();
    assert_eq!(l.tolerances.allowance, 0.0042);
    assert!(matches!(
        l.tolerances.allowance_from,
        TableValue::KeptAsPrinted(_)
    ));
    // count, over the series: rows whose limits use a kept cell
    let mut uses = 0;
    for t in Series::Inch.threads() {
        for c in t.classes() {
            if !t
                .limits(c, Side::External)
                .unwrap()
                .kept_as_printed()
                .is_empty()
            {
                uses += 1;
            }
        }
    }
    // class 1 cells: 3/4, 7/8, 1 in at 12 and at 10 tpi (3 + 3), 2 3/4 to 4 in at 5 tpi (4), 18 to 24 in at 5 tpi
    // (4); class 2: 18 to 24 in at 8 tpi (4); class 3 (the allowance of all three classes): 3/4, 7/8, 1 in at 16 tpi
    // (3 x 3) and 11 to 16 in at 1 1/4 tpi (4 x 3)
    assert_eq!(uses, 3 + 3 + 4 + 4 + 4 + 9 + 12);
}

/// The misprint of table XIV.4 is not followed: 1/2 to 11/16 in at 12 threads per inch, class 1 takes the formula's
/// 0.0100, not the printed 0.0067 (the class 2 value). Four threads stand in that cell (1/2, 9/16, 5/8, 11/16).
#[test]
fn misprint_is_not_followed() {
    let m = &MISPRINTS_NOT_FOLLOWED[0];
    assert_eq!(m.printed, "0.0067");
    for d in [0.5, 0.5625, 0.625, 0.6875] {
        let l = buttress::find(d, 12.0)
            .unwrap()
            .limits(Class::C1, Side::External)
            .unwrap();
        assert_eq!(l.tolerances.pitch_diameter, 0.01);
        assert_eq!(l.misprint_not_followed(), Some(m));
        assert_eq!(l.provenance, Provenance::Formula);
        let c2 = buttress::find(d, 12.0)
            .unwrap()
            .limits(Class::C2, Side::External)
            .unwrap();
        assert_eq!(c2.tolerances.pitch_diameter, m.printed_in());
    }
    let table = read_csv("all/limits-buttress.csv");
    let n = table
        .records
        .iter()
        .filter(|r| table.cell(r, "note") == m.why)
        .count();
    assert_eq!(n, 8);
}

/// The rows whose tolerance the formula gives (54): the class 1 cells the table leaves blank (40 rows), the
/// misprint (8), and 3/4-20 of the collected list, whose pitch the handbook does not suggest for its range (6).
#[test]
fn formula_rows() {
    let rows = oracle::limits_file_rows().unwrap();
    let formula = rows
        .iter()
        .filter(|r| {
            r.get("tolerances_from")
                == Some(&crate::threads::oracle::Cell::Provenance(
                    Provenance::Formula,
                ))
        })
        .count();
    assert_eq!(formula, 54);
    let t = Thread::from_designation("3/4-20 BUTT").unwrap();
    assert!(!t.in_series());
    for c in Class::ALL {
        let l = t.limits(c, Side::External).unwrap();
        assert_eq!(
            l.tolerances.pitch_diameter_from,
            TableValue::NotPrinted { suggested: false }
        );
        assert_eq!(
            l.tolerances.allowance_from,
            TableValue::NotPrinted { suggested: false }
        );
    }
}

/// The collected list of the database: 61 pairs, all in the preferred series but 3/4-20.
#[test]
fn collected_list() {
    let c = oracle::collected_threads();
    assert_eq!(c.len(), 61);
    let outside: Vec<String> = c
        .iter()
        .filter(|t| !t.in_series())
        .map(|t| t.designation())
        .collect();
    assert_eq!(outside, ["3/4-20 BUTT"]);
}

/// The metric series: ISO 2902's plan from 10 mm without 11 mm and 1.5 mm gives 179 pairs; the five of
/// `METRIC_HELD_OUT` (180 to 200 mm with pitch 18) are not threads of the series, so 174 remain, as the catalogue
/// has them; `catalogue/rejected.csv` holds the five.
#[test]
fn metric_series_and_held_out_pairs() {
    let mut by_rule = 0;
    for line in crate::threads::trapezoidal::plan() {
        for p in line.pitches() {
            if buttress::metric_rule_gives(line.diameter_mm, p) {
                by_rule += 1;
            }
        }
    }
    assert_eq!(by_rule, 179);
    assert_eq!(Series::Metric.threads().len(), 174);
    for (d, um) in METRIC_HELD_OUT {
        let p = Pitch::from_um(um).unwrap();
        assert!(buttress::metric_rule_gives(d, p));
        assert!(Thread::metric(d, p).is_none());
        assert!(buttress::find_metric(f64::from(d), 18.0).is_err());
        assert!(Thread::from_designation(&format!("S{d}x18")).is_err());
        // its basic dimensions by the formula, as catalogue/rejected.csv has them (S180x18: 166.5, 153.0, 148.7603)
        let b = buttress::metric_basic(f64::from(d), 18.0).unwrap();
        assert_eq!(b.pitch_diameter, f64::from(d) - 13.5);
    }
    assert!(Thread::metric(11, Pitch::from_mm(2.0).unwrap()).is_none());
    assert!(Thread::metric(10, Pitch::from_mm(1.5).unwrap()).is_none());
    let s = Thread::from_designation("S10x2").unwrap();
    assert!(s.classes().is_empty());
    assert!(matches!(
        failure(&s.limits(Class::C2, Side::External)),
        Some(ThreadFailure::NotFound { .. })
    ));
    let b = s.basic().unwrap();
    assert_eq!((b.pitch_diameter, b.minor_internal), (8.5, 7.0));
}

/// The metric series is the rule's pairs less the held-out ones, pair by pair: over every diameter from 0 to 400 mm
/// and every pitch of ISO 2902, `Thread::metric` and `find_metric` take a pair exactly when `metric_rule_gives` does
/// and `METRIC_HELD_OUT` does not hold it.
#[test]
fn the_metric_series_is_the_rule_less_the_held_out_pairs() {
    let mut taken = 0;
    for d in 0..=400u16 {
        for p in Pitch::ALL {
            let held_out = METRIC_HELD_OUT.contains(&(d, p.um()));
            let want = buttress::metric_rule_gives(d, p) && !held_out;
            assert_eq!(Thread::metric(d, p).is_some(), want, "S{d}x{p}");
            let found = buttress::find_metric(f64::from(d), p.mm());
            assert_eq!(found.is_ok(), want, "S{d}x{p}");
            taken += usize::from(want);
        }
    }
    assert_eq!(taken, 174);
}

/// The inch series: 35 diameters, 237 threads; the suggested pitches for each range.
#[test]
fn inch_series() {
    let t = Series::Inch.threads();
    assert_eq!(t.len(), 237);
    assert!(t.iter().all(|t| t.in_series()));
    assert_eq!(t[0].designation(), "1/2-20 BUTT");
    assert_eq!(t[236].designation(), "24-1 BUTT");
    assert_eq!(
        buttress::find(1.125, 16.0).unwrap().designation(),
        "1-1/8-16 BUTT"
    );
    assert_eq!(
        Thread::from_designation("1 1/8-16 butt")
            .unwrap()
            .designation(),
        "1-1/8-16 BUTT"
    );
    assert_eq!(
        Thread::from_designation("7-2 1/2 PUSH-BUTT")
            .unwrap()
            .designation(),
        "7-2.5 BUTT"
    );
    assert_eq!(
        Thread::from_designation("S 185 x 32")
            .unwrap()
            .designation(),
        "S185x32"
    );
    assert!(buttress::find(0.75, 20.0).is_err()); // not suggested for its range
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        assert_eq!(s.to_string(), s.name());
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
        assert_eq!(Class::from_name(&c.to_string()), Some(c));
        assert_eq!(Class::from_name(c.word()), Some(c));
    }
}

/// Thin-walled tubing: the root limits are 0.72542 p from the pitch diameter limits in place of 0.80803 p.
#[test]
fn thin_wall_root_limits() {
    let t = buttress::find(2.0, 4.0).unwrap();
    let a = t.limits(Class::C2, Side::Internal).unwrap();
    let b = t
        .limits_with(Class::C2, Side::Internal, Wall::ThinTubing)
        .unwrap();
    assert!(b.limits.major_max.unwrap() < a.limits.major_max.unwrap());
    assert_eq!(a.limits.pitch_max, b.limits.pitch_max);
    let e = t
        .limits_with(Class::C2, Side::External, Wall::ThinTubing)
        .unwrap();
    assert_eq!(
        e.limits.minor_min,
        crate::threads::num::r4(e.limits.pitch_min.unwrap() - 0.72542 / 4.0)
    );
}

fn ok_or_err<T: std::fmt::Debug>(r: &crate::Result<T>) {
    if let Err(e) = r {
        let _ = e.to_string();
    }
}

fn finite_limits(l: &buttress::ClassLimits) {
    for (_, v) in l.limits.named() {
        assert!(v.is_some_and(f64::is_finite));
    }
}

/// Hostile input to every public function: every pair of hostile floats, every hostile integer, every hostile
/// text. Each call gives an error or a finite answer.
#[test]
fn hostile_input_never_panics() {
    for &a in &HOSTILE_F64 {
        for &b in &HOSTILE_F64 {
            for c in Class::ALL {
                for side in [Side::External, Side::Internal] {
                    for wall in [Wall::Adequate, Wall::ThinTubing] {
                        if let Ok(l) = buttress::limits_with(a, b, c, side, wall) {
                            finite_limits(&l);
                        }
                    }
                }
                ok_or_err(&buttress::tolerances(a, b, c));
            }
            for x in [buttress::inch_basic(a, b), buttress::metric_basic(a, b)]
                .into_iter()
                .flatten()
            {
                assert!(x.pitch_diameter.is_finite() && x.minor_external > 0.0);
            }
            ok_or_err(&buttress::find(a, b));
            ok_or_err(&buttress::find_metric(a, b));
        }
        let _ = buttress::range_of(a);
        let _ = Tpi::from_f64(a);
    }
    for &n in &HOSTILE_U64 {
        let n32 = u32::try_from(n).ok();
        let n16 = u16::try_from(n).ok();
        for tpi in Tpi::ALL {
            if let Some(t) = n32.and_then(|n32| Thread::inch(n32, tpi)) {
                for c in t.classes() {
                    finite_limits(&t.limits(c, Side::External).unwrap());
                }
                let _ = t.designation();
            }
        }
        if let Some(n16) = n16 {
            let _ = Tpi::from_quarters(n16);
            for p in Pitch::ALL {
                let _ = Thread::metric(n16, p);
            }
        }
    }
    for text in HOSTILE_TEXT {
        let _ = Thread::from_designation(text);
        let _ = Thread::from_designation(&format!("{text} BUTT"));
        let _ = Thread::from_designation(&format!("{text}-4 BUTT"));
        let _ = Thread::from_designation(&format!("S{text}"));
        let _ = Thread::from_designation(&format!("S10x{text}"));
        let _ = Series::from_name(text);
        let _ = Class::from_name(text);
    }
}

/// A sweep of ordinary and odd sizes through every class and side: limits are ordered (smallest below largest),
/// the external thread lies below the internal one.
#[test]
fn sweep_of_sizes() {
    let mut n = 0;
    for k in 0..=2350 {
        let d = 0.5 + f64::from(k) * 0.01;
        for tpi in Tpi::ALL {
            for c in Class::ALL {
                let Ok(e) = buttress::limits(d, tpi.value(), c, Side::External) else {
                    continue;
                };
                let i = buttress::limits(d, tpi.value(), c, Side::Internal).unwrap();
                let (e, i) = (e.limits, i.limits);
                assert!(
                    e.major_min < e.major_max
                        && e.pitch_min < e.pitch_max
                        && e.minor_min < e.minor_max
                );
                assert!(
                    i.major_min < i.major_max
                        && i.pitch_min < i.pitch_max
                        && i.minor_min < i.minor_max
                );
                assert!(e.pitch_max <= i.pitch_min && e.major_max <= i.major_min.map(|x| x + 1.0));
                n += 1;
            }
        }
    }
    assert!(n > 90_000);
    for t in buttress::all_threads() {
        let b = t.basic().unwrap();
        assert!(b.minor_external < b.minor_internal && b.minor_internal < b.pitch_diameter);
        assert_eq!(Thread::from_designation(&t.designation()).unwrap(), t);
        assert_eq!(t.to_string(), t.designation());
    }
}

/// The review's findings H1 and B1: a pitch too coarse for the diameter gave limits with negative minor diameters
/// while `inch_basic` refused the same thread. Now the limits refuse what the basic dimensions refuse, and a result
/// is a thread.
#[test]
fn a_pitch_too_coarse_for_the_diameter_is_refused_by_limits_as_by_basic() {
    let t = Thread::inch(5000, Tpi::from_f64(2.0).unwrap()).unwrap();
    assert!(matches!(
        failure(&t.basic()),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&t.limits(Class::C1, Side::External)),
        Some(ThreadFailure::Invalid { .. })
    ));
    for (d, n, c) in [
        (0.5, 1.0, Class::C1),
        (1.0, 1.0, Class::C1),
        (0.5, 2.5, Class::C2),
    ] {
        assert!(
            matches!(
                failure(&buttress::inch_basic(d, n)),
                Some(ThreadFailure::Invalid { .. })
            ),
            "{d} {n}"
        );
        for side in [Side::External, Side::Internal] {
            assert!(
                matches!(
                    failure(&buttress::limits(d, n, c, side)),
                    Some(ThreadFailure::Invalid { .. })
                ),
                "{d} {n} {c} {side}"
            );
        }
    }
    // Every preferred pitch on a grid of diameters: the limits are Ok only where the basic dimensions are, and then
    // a thread.
    for tpi in Tpi::ALL {
        for k in (5000..=240_000).step_by(1250) {
            let d = f64::from(k) / 10000.0;
            for c in Class::ALL {
                for side in [Side::External, Side::Internal] {
                    if let Ok(l) = buttress::limits(d, tpi.value(), c, side) {
                        assert!(
                            buttress::inch_basic(d, tpi.value()).is_ok(),
                            "{d} {}",
                            tpi.value()
                        );
                        assert_eq!(l.limits.checked_as_thread(), Ok(l.limits));
                    }
                }
            }
        }
    }
}

/// The checker's finding on the basic dimensions: `metric_basic(1.0, 1e-17)` and `metric_basic(1e-30, 1e-100)`
/// gave `Ok` with the minor, pitch and major diameters equal, a thread with no depth. Now `Invalid`, as in
/// `inch_basic`; every Ok on a grid of powers of ten is strictly in order and above zero.
#[test]
fn a_pitch_too_fine_for_the_diameter_gives_no_basic_dimensions() {
    for (d, p) in [(1.0, 1e-17), (1e-30, 1e-100), (10000.0, 1e-13)] {
        assert!(
            matches!(
                failure(&buttress::metric_basic(d, p)),
                Some(ThreadFailure::Invalid { .. })
            ),
            "{d} {p}"
        );
    }
    let b = buttress::metric_basic(1.0, 1e-12).unwrap();
    assert!(
        b.minor_external < b.minor_internal
            && b.minor_internal < b.pitch_diameter
            && b.pitch_diameter < b.major
    );
    for i in -300..=4 {
        for j in -320..=4 {
            let (d, p) = (det::powi(10f64, i), det::powi(10f64, j));
            if let Ok(b) = buttress::metric_basic(d, p) {
                assert!(b.minor_external > 0.0 && b.minor_internal > 0.0, "{d} {p}");
                assert!(
                    b.minor_external.max(b.minor_internal) < b.pitch_diameter,
                    "{d} {p}"
                );
                assert!(b.pitch_diameter < b.major, "{d} {p}");
            }
        }
    }
}

/// The checker's finding that `inch_basic` accepts pairs whose external limits are refused. That is the documented
/// relation, not a defect: the basic dimensions have no class and subtract no allowance, so they are wider than the
/// external limits (`0.5302 in, 2.5 tpi`: basic and internal limits Ok, external limits refused because the
/// allowance takes the external minor diameter to zero or below). The other way holds on the grid of
/// `a_pitch_too_coarse_for_the_diameter_is_refused_by_limits_as_by_basic`.
#[test]
fn inch_basic_is_wider_than_the_external_limits_as_documented() {
    let (d, n) = (0.5302, 2.5);
    assert!(buttress::inch_basic(d, n).is_ok());
    assert!(buttress::limits(d, n, Class::C2, Side::Internal).is_ok());
    assert!(matches!(
        failure(&buttress::limits(d, n, Class::C2, Side::External)),
        Some(ThreadFailure::Invalid { .. })
    ));
}

/// The inch pairs the collection took from a publisher's calculator (`oracle::COLLECTED_INCH`) are the 61 rows of
/// the series `ansi_b1_9_inch` of `all/threads-all.csv`, in order. Only one of them reaches the limits file (the
/// others are in the handbook's preferred series), so this cross-check is what pins the list.
#[test]
fn the_collected_pairs_are_the_collections_rows() {
    let table = read_csv("all/threads-all.csv");
    let rows: Vec<(u16, u16)> = table
        .records
        .iter()
        .filter(|r| table.cell(r, "series") == oracle::COLLECTED_SERIES_ID)
        .map(|r| {
            let sixteenths =
                table.cell(r, "major_diameter_mm").parse::<f64>().unwrap() / 25.4 * 16.0;
            assert_eq!(
                sixteenths.round(),
                (sixteenths * 1e6).round() / 1e6,
                "{}",
                table.cell(r, "designation")
            );
            (
                sixteenths.round() as u16,
                table.cell(r, "tpi").parse::<f64>().unwrap() as u16,
            )
        })
        .collect();
    let ours: Vec<(u16, u16)> = oracle::COLLECTED_INCH
        .iter()
        .flat_map(|&(s, tpis)| tpis.iter().map(move |&n| (s, n)))
        .collect();
    assert_eq!(ours, rows);
    assert_eq!(rows.len(), 61);
}
