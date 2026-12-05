//! The STI family against the database: every row of `all/limits-sti.csv`, the STI rows of
//! `catalogue/threads.csv`, the cells kept as printed by name, and hostile input to every public function.

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::threads::sti::{self, oracle, Class, Options, Quantity, Series, Unit, KEPT_AS_PRINTED};
use crate::threads::{Provenance, Side, ThreadFailure};

/// The metric coarse sizes are the ISO coarse series from M2 to M27 less M4.5, M9 and M11 (RULES.md
/// `series_sti_metric_coarse`): the 19 pairs of the tap maker's list (`add_gap_families.STI_METRIC`
/// `sti_metric_coarse`), in tenths of a millimetre and hundredths, in this order.
#[test]
fn metric_coarse_is_the_tap_makers_list() {
    const LIST: [(u16, u16); 19] = [
        (20, 40),
        (22, 45),
        (25, 45),
        (30, 50),
        (35, 60),
        (40, 70),
        (50, 80),
        (60, 100),
        (70, 100),
        (80, 125),
        (100, 150),
        (120, 175),
        (140, 200),
        (160, 200),
        (180, 250),
        (200, 250),
        (220, 250),
        (240, 300),
        (270, 300),
    ];
    assert_eq!(sti::metric_coarse_sizes(), LIST);
    let listed: Vec<String> = Series::MetricCoarse
        .threads()
        .iter()
        .map(|t| t.designation())
        .collect();
    assert_eq!(listed.len(), 19);
    assert_eq!(listed.first().map(String::as_str), Some("M2x0.4 STI"));
}

/// Every record and every column of `all/limits-sti.csv`: the numbers exactly, the text columns exactly, and the
/// two empty columns (`allowance_in`, `length_of_engagement_basis`) as empty. 104 rows of 19 columns.
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-sti.csv");
    let rows = oracle::limits_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["designation", "class"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 104,
            cells: 104 * 19
        }
    );
}

fn is_sti(t: &Table, r: &[String]) -> bool {
    t.cell(r, "source_family") == "thread_inserts"
}

/// The selection by `source_family` takes exactly the records of the two STI items.
#[test]
fn catalogue_selection_is_the_sti_items() {
    let table = read_csv("catalogue/threads.csv");
    let items: Vec<&str> = oracle::CATALOGUE_ITEMS.iter().map(|(i, _)| *i).collect();
    let mut n = 0;
    for r in &table.records {
        let item = items.contains(&table.cell(r, "item"));
        assert_eq!(
            item,
            is_sti(&table, r),
            "{} {}",
            table.cell(r, "item"),
            table.cell(r, "designation")
        );
        if item {
            n += 1;
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
        }
    }
    assert_eq!(n, 52 + 39);
}

/// The STI rows of `catalogue/threads.csv`, in the catalogue's order: 52 inch and 39 metric rows. Every column but
/// the collected tap drill is compared.
#[test]
fn catalogue_sti_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_sti,
            key_columns: &["item", "designation"],
            not_compared: &[("tap_drill_mm", common::TAP_DRILL_COLUMNS)],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 91,
            cells: 91 * 28
        }
    );
}

fn thread(d: f64, tpi: f64) -> sti::Thread {
    sti::find(d, tpi).unwrap()
}

/// Every cell kept as printed, by name, with the construction's value beside it; and without `as_printed` the
/// construction gives the other value. 7 cells of the sheet, 8 of the limits file (the smallest minor diameter of
/// 1/4-20 stands in both classes).
#[test]
fn kept_cells_by_name() {
    // (diameter, tpi, class, quantity, printed, construction)
    let cases = [
        (0.164, 36.0, Class::B2, Quantity::MajorMax, 0.2069, 0.2070),
        (0.164, 36.0, Class::B3, Quantity::MajorMax, 0.2060, 0.2061),
        (0.25, 20.0, Class::B2, Quantity::MinorMin, 0.2609, 0.2608),
        (0.25, 20.0, Class::B3, Quantity::MinorMin, 0.2609, 0.2608),
        (0.25, 20.0, Class::B3, Quantity::MajorMax, 0.3249, 0.3248),
        (0.25, 28.0, Class::B3, Quantity::MajorMax, 0.3039, 0.3038),
        (0.875, 9.0, Class::B3, Quantity::MinorMax, 0.9119, 0.9123),
        (1.375, 6.0, Class::B2, Quantity::MajorMax, 1.6248, 1.6249),
    ];
    assert_eq!(KEPT_AS_PRINTED.len(), 7);
    let mut total = 0;
    for t in oracle::limits_file_threads() {
        for c in t.classes() {
            total += t.limits(c).unwrap().kept_as_printed.len();
        }
    }
    assert_eq!(total, cases.len());
    for (d, n, class, q, printed, construction) in cases {
        let l = thread(d, n).limits(class).unwrap();
        let k = l.kept_as_printed.iter().find(|k| k.quantity == q).unwrap();
        assert_eq!(
            (k.value, k.construction),
            (printed, construction),
            "{d}-{n} {class}"
        );
        let plain = sti::limits(d, n, class, Options { as_printed: false }).unwrap();
        assert!(plain.kept_as_printed.is_empty());
        assert_eq!(plain.provenance, Provenance::SpecificationConstruction);
        let got = match q {
            Quantity::MajorMax => plain.limits.major_max,
            Quantity::MinorMax => plain.limits.minor_max,
            Quantity::MinorMin => plain.limits.minor_min,
            _ => unreachable!(),
        };
        assert_eq!(got, Some(construction));
    }
    // Nothing is built on a kept cell: the largest minor diameters of 1/4-20 follow from the constructed .2608.
    let l = thread(0.25, 20.0).limits(Class::B2).unwrap();
    assert_eq!(
        (l.limits.minor_min, l.limits.minor_max),
        (Some(0.2609), Some(0.2723))
    );
}

/// The provenance and the cells kept as printed pick the sheet's column by one test: 0.25001 in, which `find` takes
/// for 1/4-20, is worked out with that diameter, keeps no printed cell and is the construction's; 1/4-20 itself
/// keeps the sheet's .2609 and is the sheet's table.
#[test]
fn a_diameter_near_a_size_is_the_constructions() {
    assert_eq!(sti::find(0.25001, 20.0).unwrap(), thread(0.25, 20.0));
    let near = sti::limits(0.25001, 20.0, Class::B3, Options::default()).unwrap();
    assert!(near.kept_as_printed.is_empty());
    assert_eq!(near.provenance, Provenance::SpecificationConstruction);
    let exact = thread(0.25, 20.0).limits(Class::B3).unwrap();
    assert_eq!(exact.provenance, Provenance::SpecificationTable);
    assert_eq!(exact.limits.minor_min, Some(0.2609));
    assert_eq!(exact.kept_as_printed.len(), 2);
}

/// The pitch diameter tolerance of the hole is the screw thread's unified class tolerance as the handbook prints
/// it, less the amount by threads per inch; checked on columns of each amount and on the nine-pitch and 1-14 ones.
#[test]
fn the_pitch_tolerance_is_the_screws_less_an_amount() {
    for (d, n, k) in [
        (0.073, 64.0, 0.0008),
        (0.164, 36.0, 0.0008),
        (0.138, 32.0, 0.0009),
        (0.25, 28.0, 0.0010),
        (1.0, 14.0, 0.0010),
    ] {
        let l = thread(d, n).limits(Class::B2).unwrap();
        assert_eq!(l.amount_off, k, "{d}-{n}");
    }
    // 13/16-16 is a 16UN size: nine pitches, based on 3/4 in; the handbook prints 2B .0063 and 3B .0047.
    let t = thread(0.8125, 16.0);
    assert_eq!(
        t.screw().unwrap().series(),
        crate::threads::unified::Series::Un16
    );
    assert_eq!(t.limits(Class::B2).unwrap().screw_pitch_tolerance, 0.0063);
    assert_eq!(t.limits(Class::B3).unwrap().screw_pitch_tolerance, 0.0047);
    // 1-14 is the special thread with one diameter of engagement; the sheet marks it inactive.
    let t = thread(1.0, 14.0);
    assert_eq!(
        t.screw().unwrap().series(),
        crate::threads::unified::Series::Uns
    );
    assert!(t.inactive_for_new_design());
    assert_eq!(t.series(), Series::InchFine);
}

#[test]
fn names_and_designations() {
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        assert_eq!(Series::from_name(&s.to_string()), Some(s));
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
        assert_eq!(c.side(), Side::Internal);
    }
    let all = sti::all_threads();
    assert_eq!(all.len(), 91);
    for t in &all {
        assert_eq!(
            sti::Thread::from_designation(&t.designation()),
            Ok(*t),
            "{t}"
        );
    }
    assert_eq!(
        sti::Thread::from_designation("1 1/8-7 sti").map(sti::Thread::designation),
        Ok("1-1/8-7 STI".to_string())
    );
    // An insert's designation ends in STI: without it the text is the unified or the metric thread.
    assert_eq!(
        sti::Thread::from_designation("#10-24 sti").map(sti::Thread::designation),
        Ok("#10-24 STI".to_string())
    );
    for plain in [
        "#10-24",
        "1/4-20",
        "M8x1",
        "M8x1.25",
        "STI 1/4-20",
        "1/4-20 STIX",
    ] {
        assert!(
            matches!(
                failure(&sti::Thread::from_designation(plain)),
                Some(ThreadFailure::NotFound { .. })
            ),
            "{plain}"
        );
    }
    assert_eq!(
        sti::Thread::from_designation("M8 x 1.25 STI").map(sti::Thread::designation),
        Ok("M8x1.25 STI".to_string())
    );
    assert_eq!(
        sti::find_metric(2.2, 0.45).unwrap().designation(),
        "M2.2x0.45 STI"
    );
    assert!(sti::find(0.3125, 20.0).is_err());
    assert!(sti::find_metric(4.5, 0.75).is_err());
    let m = sti::find_metric(8.0, 1.0).unwrap();
    assert_eq!(m.series(), Series::MetricFine);
    assert_eq!(m.unit(), Unit::Millimetre);
    assert!(m.classes().is_empty());
    assert!(matches!(
        failure(&m.limits(Class::B2)),
        Some(ThreadFailure::NotFound { .. })
    ));
    let b = m.basic().unwrap();
    assert_eq!(b.major, 8.0 + 1.299038 * 1.0);
    let b = thread(0.25, 20.0).basic().unwrap();
    assert_eq!((b.unit, b.pitch), (Unit::Inch, 0.05));
    assert_eq!(
        thread(0.25, 20.0).limits(Class::B3).unwrap().provenance,
        Provenance::SpecificationTable
    );
}

/// Hostile numbers to every public function: an error or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    let mut answered = 0;
    for &d in &HOSTILE_F64 {
        for &n in &HOSTILE_F64 {
            let _ = sti::find(d, n);
            let _ = sti::find_metric(d, n);
            for c in Class::ALL {
                for as_printed in [true, false] {
                    if let Ok(l) = sti::limits(d, n, c, Options { as_printed }) {
                        answered += 1;
                        for (_, v) in l.limits.named() {
                            assert!(v.is_some_and(f64::is_finite));
                        }
                        let _ = l.limits.to_mm_as_written();
                    }
                }
            }
        }
    }
    assert!(answered > 0);
    assert!(matches!(
        failure(&sti::limits(f64::NAN, 20.0, Class::B2, Options::default())),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&sti::limits(1.0, 0.0, Class::B2, Options::default())),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&sti::limits(0.05, 4.0, Class::B2, Options::default())),
        Some(ThreadFailure::Invalid { .. })
    ));
    for s in HOSTILE_TEXT {
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
        // M10x1.5 is a metric STI size, but without `STI` it is the ISO metric coarse thread; no text names one.
        assert!(sti::Thread::from_designation(s).is_err(), "{s:?}");
        assert_eq!(
            sti::Thread::from_designation(&format!("{s} STI")).is_ok(),
            s == "M10x1.5",
            "{s:?}"
        );
    }
    for n in HOSTILE_U64 {
        let text = format!("{n}-{n} STI");
        let _ = sti::Thread::from_designation(&text);
        let _ = sti::Thread::from_designation(&format!("M{n}x{n}"));
        let _ = sti::find(n as f64, n as f64);
    }
}

/// A sweep of ordinary and odd diameters and pitches through both classes.
#[test]
fn sweep_never_panics() {
    let mut d = 0.03;
    while d < 40.0 {
        for n in [
            0.5, 1.0, 3.9, 4.0, 6.0, 7.0, 12.0, 12.9, 13.0, 32.0, 36.0, 80.0, 200.0, 999.0,
        ] {
            for c in Class::ALL {
                if let Ok(l) = sti::limits(d, n, c, Options::default()) {
                    assert!(l.limits.pitch_max > l.limits.pitch_min, "{d}-{n} {c}");
                }
            }
        }
        d *= 1.37;
    }
}

/// The review's findings M1 and S1: class 2B's minor tolerance 0.25 p - 0.4 p^2 goes below zero from about 1.6
/// threads per inch, which crossed the minor diameter's limits. Now refused; class 3B at the same size is sound.
#[test]
fn a_negative_minor_tolerance_is_refused() {
    for (d, n) in [
        (1.0, 1.5),
        (0.82, 1.5),
        (4.0, 0.5),
        (6.0, 0.25),
        (10.0, 1.0),
        (10.0, 1.5),
    ] {
        assert!(
            matches!(
                failure(&sti::limits(d, n, Class::B2, Options::default())),
                Some(ThreadFailure::Invalid { .. })
            ),
            "{d} {n}"
        );
    }
    let l = sti::limits(10.0, 1.0, Class::B3, Options::default()).unwrap();
    assert_eq!(
        (l.limits.minor_max, l.minor_tolerance),
        (Some(10.3365), 0.12)
    );
    assert_eq!(l.limits.checked_as_thread(), Ok(l.limits));
}

/// The accepted ranges end at `MAX_DIAMETER_IN` and `MAX_TPI` (those of the unified family) and, for the metric
/// sizes, `MAX_DIAMETER_MM`: at the bound a number is not out of range, just beyond it is.
#[test]
fn the_accepted_ranges_end_at_their_bounds() {
    let out = |r: crate::Result<sti::Thread>| {
        matches!(failure(&r), Some(ThreadFailure::OutOfRange { .. }))
    };
    let (d, n, mm) = (1000.0, 1000.0, 25_400.0); // the documented bounds, as numbers
    assert_eq!(
        (sti::MAX_DIAMETER_IN, sti::MAX_TPI, sti::MAX_DIAMETER_MM),
        (d, n, mm)
    );
    assert_eq!(
        (d, n),
        (
            crate::threads::unified::MAX_DIAMETER_IN,
            crate::threads::unified::MAX_TPI
        )
    );
    assert!(!out(sti::find(d, 4.0)) && out(sti::find(d + 1e-9, 4.0)));
    assert!(!out(sti::find(1.0, n)) && out(sti::find(1.0, n + 1e-9)));
    assert!(!out(sti::find_metric(mm, 6.0)) && out(sti::find_metric(mm + 1e-9, 6.0)));
    assert!(!out(sti::find_metric(8.0, mm)) && out(sti::find_metric(8.0, mm + 1e-9)));
}
