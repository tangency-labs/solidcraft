//! The unified family against the database: every row of `all/limits-unified.csv`, the unified rows of
//! `catalogue/threads.csv`, the ties and the kept cells by name, and hostile input to every public function.

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::threads::num::{Decimal, Rounding};
use crate::threads::unified::{
    self, oracle, Class, Engagement, Options, Quantity, Series, Size, Tpi, KEPT_AS_PRINTED,
    MISPRINTS_NOT_FOLLOWED,
};
use crate::threads::{Provenance, Side, ThreadFailure};

/// Every record and every column of `all/limits-unified.csv`. Every column is compared: the numbers exactly, the
/// text columns (family, series, designation, class, side, length of engagement basis) exactly, `limits_from`
/// through `Provenance`, and `note`, which is free text, only for being present (a row has a note exactly when a
/// cell of it is kept as printed or a misprint in it is not followed). `limits_from` is the library's own
/// provenance; the test `the_sizes_table_2_21_leaves_out_are_the_constructions` counts the rows it concerns.
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-unified.csv");
    let rows = oracle::limits_file_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &|_, _| true,
            key_columns: &["series", "designation", "class"],
            not_compared: &[],
            in_order: true,
        },
    );
    assert_eq!(
        covered,
        Covered {
            rows: 2024,
            cells: 2024 * 23
        }
    );
}

fn is_unified(t: &Table, r: &[String]) -> bool {
    matches!(
        t.cell(r, "source_family"),
        "unified_coarse_fine" | "unified_constant_pitch"
    )
}

/// The selection by `source_family` takes exactly the records of the unified items, and no record of a unified
/// item is left out under another family's name.
#[test]
fn catalogue_selection_is_the_unified_items() {
    let table = read_csv("catalogue/threads.csv");
    let items: Vec<&str> = oracle::CATALOGUE_ITEMS.iter().map(|(i, _)| *i).collect();
    for r in &table.records {
        let item = items.contains(&table.cell(r, "item"));
        assert_eq!(
            item,
            is_unified(&table, r),
            "{} {}",
            table.cell(r, "item"),
            table.cell(r, "designation")
        );
        if item {
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
        }
    }
}

/// The unified rows of `catalogue/threads.csv` (those whose `source_family` is `unified_coarse_fine` or
/// `unified_constant_pitch`), in the catalogue's order.
#[test]
fn catalogue_unified_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_unified,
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
            rows: 487,
            cells: 487 * 23
        }
    );
}

/// Every catalogue row is graded A: the size is in the handbook itself. (Not generated; pinned so that a change
/// in the collection shows here.)
#[test]
fn catalogue_unified_rows_are_all_from_the_handbook() {
    let table = read_csv("catalogue/threads.csv");
    let grades: Vec<&str> = table
        .records
        .iter()
        .filter(|r| is_unified(&table, r))
        .map(|r| table.cell(r, "grade"))
        .collect();
    assert_eq!(grades.len(), 487);
    assert!(grades.iter().all(|g| *g == "A"));
}

fn thread(d: f64, tpi: f64) -> unified::Thread {
    unified::find(d, tpi).unwrap()
}

fn plain() -> Options {
    Options {
        as_printed: false,
        ..Options::default()
    }
}

/// The class 2A tolerance of 13/16-16 and 7/8-16 is the tie T = 0.004850 (based on 3/4 in): the construction
/// takes it to the even digit, 0.0048; the handbook prints 0.0049 and builds the smallest pitch diameter on it.
#[test]
fn the_two_ties_the_handbook_rounds_up_are_kept_as_printed() {
    for (d, pmin_printed, pmin_constructed) in [(0.8125, 0.7655, 0.7656), (0.875, 0.8280, 0.8281)] {
        let t = thread(d, 16.0);
        assert_eq!(t.series(), Series::Un16);
        let kept = t.limits(Class::A2).unwrap();
        assert_eq!(kept.pitch_tolerance, 0.0049);
        assert_eq!(kept.limits.pitch_min, Some(pmin_printed));
        assert_eq!(kept.kept_as_printed.len(), 2);
        assert!(kept
            .kept_as_printed
            .iter()
            .any(|k| k.quantity == Quantity::PitchTolerance
                && k.printed_so
                && k.construction == 0.0048));
        assert!(kept
            .kept_as_printed
            .iter()
            .any(|k| k.quantity == Quantity::PitchMin && !k.printed_so));
        let constructed = unified::limits(d, 16.0, Series::Un16, Class::A2, plain()).unwrap();
        assert_eq!(constructed.pitch_tolerance, 0.0048);
        assert_eq!(constructed.limits.pitch_min, Some(pmin_constructed));
        assert!(constructed.kept_as_printed.is_empty());
        assert_eq!(constructed.provenance, Provenance::HandbookConstruction);
    }
}

/// Ties go to the even digit everywhere else. The six-place T of 13/16-16 is a tie at four places; and every
/// three-place minor diameter whose four-place value ends in 5 is the even one, except the cells kept as printed.
#[test]
fn ties_go_to_the_even_digit() {
    let t = Decimal::parse("0.004850").unwrap();
    assert_eq!(
        t.quantize(4, Rounding::HalfEven).unwrap(),
        Decimal::parse("0.0048").unwrap()
    );

    let mut ties = 0;
    for th in oracle::limits_file_threads() {
        for class in th.classes() {
            let l = th.limits(class).unwrap();
            for (four, three, quantity) in [
                (
                    l.minor_min_four_places,
                    l.limits.minor_min,
                    Quantity::MinorMin,
                ),
                (
                    l.minor_max_four_places,
                    l.limits.minor_max,
                    Quantity::MinorMax,
                ),
            ] {
                let (Some(four), Some(three)) = (four, three) else {
                    continue;
                };
                let digits = Decimal::from_f64_repr(four)
                    .unwrap()
                    .quantize(4, Rounding::Down)
                    .unwrap()
                    .coefficient();
                if digits % 10 != 5 {
                    continue;
                }
                if l.kept_as_printed.iter().any(|k| k.quantity == quantity) {
                    continue;
                }
                ties += 1;
                let even = Decimal::from_f64_repr(four)
                    .unwrap()
                    .quantize(3, Rounding::HalfEven)
                    .unwrap()
                    .to_f64()
                    .unwrap();
                let up = Decimal::from_f64_repr(four)
                    .unwrap()
                    .quantize(3, Rounding::HalfUp)
                    .unwrap()
                    .to_f64()
                    .unwrap();
                assert_eq!(three, even, "{} {}", th.designation(), class.name());
                if even != up {
                    assert_ne!(three, up);
                }
            }
        }
    }
    assert_eq!(ties, 47, "three-place ties");
}

/// Every cell kept as printed, by name, with the construction's value beside it.
#[test]
fn kept_cells_by_name() {
    // (diameter, tpi, class, quantity, printed, construction)
    let cases = [
        (0.625, 11.0, Class::A1, Quantity::Allowance, 0.0016, 0.0017),
        (0.625, 11.0, Class::A2, Quantity::Allowance, 0.0016, 0.0017),
        (
            0.8125,
            16.0,
            Class::A2,
            Quantity::PitchTolerance,
            0.0049,
            0.0048,
        ),
        (
            0.875,
            16.0,
            Class::A2,
            Quantity::PitchTolerance,
            0.0049,
            0.0048,
        ),
        (2.1875, 16.0, Class::A3, Quantity::PitchMin, 2.1428, 2.1429),
        (0.19, 36.0, Class::B2, Quantity::MinorMax, 0.166, 0.167),
        (1.5, 18.0, Class::B2, Quantity::MinorMax, 1.452, 1.453),
        (2.375, 6.0, Class::B2, Quantity::MinorMax, 2.226, 2.225),
    ];
    assert_eq!(cases.len(), KEPT_AS_PRINTED.len());
    for (d, n, class, q, printed, construction) in cases {
        let l = thread(d, n).limits(class).unwrap();
        let k = l.kept_as_printed.iter().find(|k| k.quantity == q).unwrap();
        assert!(k.printed_so);
        assert_eq!(
            (k.value, k.construction),
            (printed, construction),
            "{d}-{n} {}",
            class.name()
        );
    }
    // 5/8-11: every limit of classes 1A and 2A is built on the printed allowance.
    let l = thread(0.625, 11.0).limits(Class::A2).unwrap();
    assert_eq!(l.limits.major_max, Some(0.6234));
    assert_eq!(l.limits.major_min, Some(0.6113));
    assert_eq!(l.limits.pitch_max, Some(0.5644));
    // #10-36: the four-place value beside the kept three-place cell is the construction's.
    let l = thread(0.19, 36.0).limits(Class::B2).unwrap();
    assert_eq!(
        (l.limits.minor_max, l.minor_max_four_places),
        (Some(0.166), Some(0.1669))
    );
}

/// The misprints of the handbook are not followed: the construction's value is given and the row says so.
#[test]
fn misprints_are_not_followed() {
    assert_eq!(MISPRINTS_NOT_FOLLOWED.len(), 2);
    let l = thread(6.0, 4.0).limits(Class::A2).unwrap();
    assert_eq!(l.limits.pitch_max, Some(5.8339));
    assert_eq!(l.misprint_not_followed.map(|m| m.printed), Some("5.8338"));
    let l = thread(0.4375, 36.0).limits(Class::A2).unwrap();
    assert_eq!(l.allowance, Some(0.001));
    assert_eq!(l.misprint_not_followed.map(|m| m.printed), Some("0.0011"));
}

/// A thread in no series is a special thread by the same construction.
#[test]
fn a_special_thread_in_no_series() {
    assert!(unified::find(0.3, 30.0).is_err());
    let l = unified::limits(0.3, 30.0, Series::Uns, Class::A2, Options::default()).unwrap();
    assert_eq!(l.provenance, Provenance::HandbookConstruction);
    assert_eq!(l.engagement, Engagement::NinePitches { based_on: 0.25 });
    assert_eq!(l.side, Side::External);
    let pmax = l.limits.pitch_max.unwrap();
    let pmin = l.limits.pitch_min.unwrap();
    assert!(pmax > pmin && pmin > 0.0);
    // Beyond the ranges the tolerance is based on the diameter itself.
    let big = unified::limits(20.0, 4.0, Series::Uns, Class::B3, Options::default()).unwrap();
    assert_eq!(big.engagement, Engagement::NinePitches { based_on: 20.0 });
    assert_eq!(
        oracle::engagement_basis(big.engagement).unwrap(),
        "nine pitches; tolerance based on a diameter of 20 in"
    );
    // A length of engagement of one's own changes the tolerance and keeps no printed cell.
    let long = unified::limits(
        0.8125,
        16.0,
        Series::Un16,
        Class::A2,
        Options {
            length_of_engagement: Some(2.0),
            as_printed: true,
        },
    )
    .unwrap();
    assert!(long.pitch_tolerance > 0.0049);
    assert!(long.kept_as_printed.is_empty());
    // A thread of a series in a class the database does not list is worked out by the construction.
    let l = thread(1.5, 8.0).limits(Class::A1).unwrap();
    assert_eq!(l.provenance, Provenance::HandbookConstruction);
}

/// A length of engagement of one's own is the one the result names, with the diameter the series puts in the
/// formula: 1/4-20 UNC over 0.5 in takes 0.5 in into its tolerance, a wider one than over its one diameter, and
/// 13/16-16 over 2 in keeps the 3/4 in its range bases the tolerance on. Without one, the series' own.
#[test]
fn a_length_of_engagement_of_ones_own_is_the_one_named() {
    let own = |le: f64| Options {
        length_of_engagement: Some(le),
        ..Options::default()
    };
    let given = |length, based_on| Engagement::Given { length, based_on };
    let one = unified::limits(0.25, 20.0, Series::Unc, Class::A2, Options::default()).unwrap();
    assert_eq!(one.engagement, Engagement::OneDiameter);
    let long = unified::limits(0.25, 20.0, Series::Unc, Class::A2, own(0.5)).unwrap();
    assert_eq!(long.engagement, given(0.5, 0.25));
    assert!(long.pitch_tolerance > one.pitch_tolerance);
    let l = unified::limits(0.8125, 16.0, Series::Un16, Class::A2, own(2.0)).unwrap();
    assert_eq!(l.engagement, given(2.0, 0.75));
    assert_eq!(
        unified::engagement(0.8125, 16.0, Series::Un16).unwrap(),
        Engagement::NinePitches { based_on: 0.75 }
    );
}

/// The provenance and the cells kept as printed pick the handbook's row by one test: 0.62501 in, which `find` takes
/// for 5/8 in, is worked out with that diameter, keeps no printed cell and is the construction's; 5/8-11 UNC itself
/// keeps the printed allowance and is the handbook's table.
#[test]
fn a_diameter_near_a_size_is_the_constructions() {
    assert_eq!(unified::find(0.62501, 11.0).unwrap(), thread(0.625, 11.0));
    let near = unified::limits(0.62501, 11.0, Series::Unc, Class::A2, Options::default()).unwrap();
    assert_eq!(near.provenance, Provenance::HandbookConstruction);
    assert!(near.kept_as_printed.is_empty());
    assert_eq!(near.allowance, Some(0.0017));
    let exact = thread(0.625, 11.0).limits(Class::A2).unwrap();
    assert_eq!(exact.provenance, Provenance::HandbookTable);
    assert_eq!(exact.allowance, Some(0.0016));
}

/// The handbook's own series tables list the standard-series pairs too (`primary/h28_unified.json`, `series`).
#[test]
fn handbook_series_tables() {
    let counts: Vec<usize> = [
        Series::Un4,
        Series::Un6,
        Series::Un8,
        Series::Un12,
        Series::Un16,
        Series::Un20,
        Series::Un28,
        Series::Un32,
    ]
    .iter()
    .map(|s| s.table_pairs().len())
    .collect();
    assert_eq!(counts, vec![29, 43, 49, 56, 59, 37, 22, 17]);
    assert_eq!(Series::Unc.table_pairs().len(), 33);
    assert!(Series::Uns.table_pairs().is_empty());
    let t = unified::pitch_tolerance_2a(0.8125, 16.0, Series::Un16).unwrap();
    assert_eq!(t, Decimal::parse("0.004850").unwrap());
    assert_eq!(
        unified::engagement(1.0, 14.0, Series::Uns).unwrap(),
        Engagement::OneDiameter
    );
    assert!(unified::pitch_tolerance_2a(f64::NAN, 16.0, Series::Un16).is_err());
    assert!(unified::engagement(1.0, f64::INFINITY, Series::Uns).is_err());
}

#[test]
fn basic_dimensions() {
    let b = thread(0.25, 20.0).basic().unwrap();
    assert_eq!(b.pitch, 0.05);
    assert_eq!(b.pitch_diameter, 0.25 - 0.649519 * 0.05);
    let c = oracle::catalogue_dimensions(thread(0.25, 20.0)).unwrap();
    assert_eq!(
        (c.major_diameter_mm, c.pitch_mm, c.pitch_diameter_mm),
        (6.35, 1.27, 5.5251)
    );
}

#[test]
fn names_round_trip() {
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
    }
    for t in unified::all_threads() {
        assert_eq!(
            Size::parse(&t.nominal()),
            Some(t.size()),
            "{}",
            t.designation()
        );
        assert_eq!(
            Size::parse(&oracle::nominal(t)),
            Some(t.size()),
            "{}",
            t.designation()
        );
        assert_eq!(
            unified::Thread::new(t.series(), t.size(), t.tpi_exact()),
            Some(t)
        );
    }
    assert_eq!(unified::all_threads().len(), 487);
}

/// Hostile numbers to every public function: an error or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    let mut answered = 0;
    for &d in &HOSTILE_F64 {
        for &n in &HOSTILE_F64 {
            let _ = unified::find(d, n);
            let _ = unified::pitch_tolerance_2a(d, n, Series::Un16);
            let _ = unified::engagement(d, n, Series::Uns);
            for s in Series::ALL {
                let _ = unified::find_in(s, d, n);
            }
            match unified::basic(d, n) {
                Ok(b) => assert!(b.pitch_diameter.is_finite() && b.minor_external > 0.0),
                Err(e) => assert!(!e.to_string().is_empty()),
            }
            for s in [Series::Unc, Series::Unef, Series::Uns] {
                for c in Class::ALL {
                    for le in [
                        None,
                        Some(f64::NAN),
                        Some(f64::INFINITY),
                        Some(0.0),
                        Some(-1.0),
                        Some(0.5),
                        Some(1e300),
                    ] {
                        for as_printed in [true, false] {
                            if let Ok(l) = unified::limits(
                                d,
                                n,
                                s,
                                c,
                                Options {
                                    length_of_engagement: le,
                                    as_printed,
                                },
                            ) {
                                answered += 1;
                                for (_, v) in l.limits.named() {
                                    assert!(v.is_none_or(f64::is_finite));
                                }
                                let _ = oracle::engagement_basis(l.engagement);
                                let _ = l.limits.to_mm_as_written();
                                assert!(l.pitch_tolerance.is_finite());
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(answered > 0);
    assert!(matches!(
        failure(&unified::limits(
            f64::NAN,
            20.0,
            Series::Uns,
            Class::A2,
            Options::default()
        )),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&unified::limits(
            1.0,
            0.0,
            Series::Uns,
            Class::A2,
            Options::default()
        )),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&unified::limits(
            0.05,
            4.0,
            Series::Uns,
            Class::A2,
            Options::default()
        )),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&unified::find(0.3, 30.0)),
        Some(ThreadFailure::NotFound { .. })
    ));
}

/// A sweep of ordinary and odd diameters and pitches through every class.
#[test]
fn sweep_never_panics() {
    let mut d = 0.03;
    while d < 40.0 {
        for n in [
            0.5, 1.0, 3.9, 4.0, 4.5, 12.9, 13.0, 27.0, 80.0, 200.0, 999.0,
        ] {
            for s in Series::ALL {
                for c in Class::ALL {
                    if let Ok(l) = unified::limits(d, n, s, c, Options::default()) {
                        assert!(l.pitch_tolerance.is_finite());
                    }
                }
            }
        }
        d *= 1.37;
    }
}

#[test]
fn hostile_text_never_panics() {
    for s in HOSTILE_TEXT {
        let _ = Size::parse(s);
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
        let _ = Decimal::parse(s);
        assert!(unified::Thread::from_designation(s).is_err(), "{s:?}");
    }
    assert_eq!(Size::sixteenths(u32::MAX), None);
    assert_eq!(Size::number(13), None);
    assert_eq!(Tpi::whole(40000).value(), 40000.0);
    for n in HOSTILE_U64 {
        if let Ok(n) = u8::try_from(n) {
            let _ = Size::number(n).map(|s| s.label(unified::Spelling::Spaced));
        }
        if let Ok(n) = u16::try_from(n) {
            assert_eq!(Tpi::whole(n).value(), f64::from(n));
        }
        if let Ok(n) = u32::try_from(n) {
            let odd = Size::from_ten_thousandths(n);
            let _ = odd.label(unified::Spelling::Spaced);
            let _ = odd.label(unified::Spelling::Hyphenated);
            let _ = Size::sixteenths(n);
            let tpi = Tpi::from_halves(n);
            let _ = tpi.label(unified::Spelling::Spaced);
            for s in Series::ALL {
                let _ = unified::Thread::new(s, odd, tpi);
                let _ = unified::Thread::new(s, odd, Tpi::whole(20));
            }
        }
    }
}

/// The 38 threads that table 2.21 leaves out (handbook sec. 2 par. 11, text lines 3450-3456;
/// `unified::OMITTED_FROM_TABLE_2_21`) are worked out by the handbook's construction, not printed in its table:
/// 152 rows of the limits file, each class of those threads. The database's file says the same since its label
/// was corrected (`limits_file_every_row` compares the column), and its label is the library's provenance.
#[test]
fn the_sizes_table_2_21_leaves_out_are_the_constructions() {
    let mut left_out = 0;
    for t in oracle::limits_file_threads() {
        for class in t.classes() {
            let l = t.limits(class).unwrap();
            assert_eq!(
                oracle::limits_from(t, class, &l),
                l.provenance,
                "{t} {class}"
            );
            if t.omitted_from_table_2_21() {
                left_out += 1;
                assert_eq!(
                    l.provenance,
                    Provenance::HandbookConstruction,
                    "{t} {class}"
                );
            } else if t.series() != Series::Uns {
                assert_eq!(l.provenance, Provenance::HandbookTable, "{t} {class}");
            }
        }
    }
    assert_eq!(left_out, 152);
}

/// The review's findings M2, U1 and U2: a coarse pitch just above the smallest diameter it takes gave a largest
/// minor diameter of zero or below once the allowance was taken off, and a pitch finer than about 370 threads per
/// inch gave crossing limits and an external thread that did not fit the internal one. Now refused.
#[test]
fn limits_that_are_no_thread_are_refused() {
    let invalid = |d: f64, n: f64, s: Series, c: Class| {
        let got = unified::limits(d, n, s, c, Options::default());
        assert!(
            matches!(failure(&got), Some(ThreadFailure::Invalid { .. })),
            "{d} {n} {s:?} {c}: {got:?}"
        );
    };
    invalid(1.23, 1.0, Series::Uns, Class::A2);
    invalid(0.41, 3.0, Series::Uns, Class::A2);
    invalid(0.06, 20.5, Series::Uns, Class::A2);
    invalid(0.002, 640.0, Series::Uns, Class::A2);
    invalid(0.01, 128.0, Series::Uns, Class::A2);
    invalid(0.154, 675.0, Series::Uns, Class::B3);
    invalid(0.275, 4.5, Series::Uns, Class::A2);
    invalid(0.0013, 1000.0, Series::Unc, Class::A1);
    invalid(0.27384196342643613, 4.5, Series::Unc, Class::A1);
    invalid(0.27384196342643613, 4.5, Series::Unc, Class::A2);
    invalid(0.1778279410038923, 1000.0, Series::Unc, Class::B3);
    invalid(0.2985382618917959, 1000.0, Series::Unc, Class::B2);
    // The fit of 3A with 3B at 370 threads per inch: refused for every class, external and internal.
    for c in Class::ALL {
        invalid(0.13837, 370.0, Series::Uns, c);
    }
    // basic() still gives the basic dimensions of 1.23 in at 1 thread per inch.
    assert!(unified::basic(1.23, 1.0).is_ok_and(|b| b.minor_external > 0.0));
    // Up to 80 threads per inch, the handbook's range, the external classes fit the internal ones from 0.06 in.
    for k in (600..=60000).step_by(37) {
        let d = f64::from(k) / 10000.0;
        for n in [80.0, 64.0, 32.0, 20.0, 8.0] {
            if 1.5 / n > d {
                continue;
            }
            let a = unified::limits(d, n, Series::Uns, Class::A3, Options::default()).unwrap();
            let b = unified::limits(d, n, Series::Uns, Class::B3, Options::default()).unwrap();
            assert!(a.limits.minor_max <= b.limits.minor_min, "{d} {n}");
        }
    }
}

/// The accepted ranges end at `MAX_DIAMETER_IN` and `MAX_TPI`: at the bound a number is not out of range, just
/// beyond it is.
#[test]
fn the_accepted_ranges_end_at_their_bounds() {
    let out = |r: crate::Result<unified::Thread>| {
        matches!(failure(&r), Some(ThreadFailure::OutOfRange { .. }))
    };
    let (d, n) = (1000.0, 1000.0); // the documented bounds, as numbers
    assert_eq!((unified::MAX_DIAMETER_IN, unified::MAX_TPI), (d, n));
    assert!(!out(unified::find(d, 4.0)) && out(unified::find(d + 1e-9, 4.0)));
    assert!(!out(unified::find(1.0, n)) && out(unified::find(1.0, n + 1e-9)));
    assert!(
        !out(unified::find_in(Series::Uns, d, 4.0))
            && out(unified::find_in(Series::Uns, d + 1e-9, 4.0))
    );
    assert!(unified::basic(d, 4.0).is_ok());
    assert!(matches!(
        failure(&unified::basic(d + 1e-9, 4.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&unified::basic(1.0, n + 1e-9)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
}
