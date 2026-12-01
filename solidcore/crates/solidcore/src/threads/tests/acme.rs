//! The Acme family against the database: every row of `all/limits-acme.csv`, the Acme and Stub Acme rows of
//! `catalogue/threads.csv`, the kept cells and misprints by name, which classes go together, and hostile input to
//! every public function.

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::threads::acme::{
    self, oracle, Class, Quantity, Series, Thread, KEPT_AS_PRINTED, MISPRINTS_NOT_FOLLOWED,
    SANITARY_INTERNAL_ALLOWANCE,
};
use crate::threads::{Side, ThreadFailure};

/// Every record and every column of `all/limits-acme.csv` (386 rows: 138 general purpose, 190 centralizing, 46
/// Stub Acme, 12 sanitary fitting). Every column is compared: the numbers exactly, the text columns exactly, and
/// `note` exactly as well: the centralizing notes are written from [`Class::goes_with`] and the kept cells and
/// misprints; the other rows have none.
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-acme.csv");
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
            rows: 386,
            cells: 386 * 20
        }
    );
}

fn is_acme(t: &Table, r: &[String]) -> bool {
    matches!(t.cell(r, "item"), "Acme" | "Stub Acme")
}

/// The selection by item takes exactly the catalogue records of source family `acme`.
#[test]
fn catalogue_selection_is_the_acme_items() {
    let table = read_csv("catalogue/threads.csv");
    let mut n = 0;
    for r in &table.records {
        assert_eq!(
            is_acme(&table, r),
            table.cell(r, "source_family") == "acme",
            "{}",
            table.cell(r, "designation")
        );
        if is_acme(&table, r) {
            n += 1;
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
        }
    }
    assert_eq!(n, 46);
}

/// The Acme and Stub Acme rows of `catalogue/threads.csv`, in the catalogue's order.
#[test]
fn catalogue_acme_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_acme,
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
            rows: 46,
            cells: 46 * 23
        }
    );
}

/// The catalogue works in millimetres from the pitch the collection stored (six places,
/// `oracle::CATALOGUE_PITCH_PLACES`). Worked in inches from the exact pitch and converted, one catalogue cell would
/// come out different: the pitch diameter of 1/4-16 Stub ACME, the tie 5.87375 mm, which the float of each path
/// decides (6.35 - 0.3 x 1.5875 gives 5.8737; (0.25 - 0.3 / 16) x 25.4 gives 5.8738). Pinned here.
#[test]
fn stored_pitch_and_exact_pitch() {
    let mut differ = Vec::new();
    for (_, s) in oracle::CATALOGUE_ITEMS {
        for t in s.threads() {
            let c = oracle::catalogue_dimensions(t).unwrap();
            let b = t.basic().unwrap();
            let exact = |x: f64| crate::threads::num::py_round(x * 25.4, 4).unwrap();
            if c.pitch_diameter_mm != exact(b.pitch_diameter) {
                differ.push(format!("{t} pitch"));
            }
            if c.minor_diameter_mm != exact(b.minor) {
                differ.push(format!("{t} minor"));
            }
        }
    }
    assert_eq!(differ, ["1/4-16 Stub ACME pitch"]);
}

/// Every cell kept as printed, by name, with the formulas' value beside it.
#[test]
fn kept_cells_by_name() {
    // (diameter, tpi, class, printed, formulas)
    let cases = [
        (3.5, 2.0, Class::C2, 2.9314, 2.9313),
        (1.75, 4.0, Class::C3, 1.4640, 1.4639),
        (3.5, 2.0, Class::C3, 2.9574, 2.9573),
        (4.5, 2.0, Class::C3, 3.9563, 3.9562),
        (4.5, 2.0, Class::C4, 3.9631, 3.9630),
        (3.5, 2.0, Class::C5, 2.9106, 2.9105),
        (4.5, 2.0, Class::C5, 3.9033, 3.9032),
        (4.5, 2.0, Class::C6, 3.9101, 3.9100),
    ];
    assert_eq!(cases.len(), KEPT_AS_PRINTED.len());
    let mut kept = 0;
    for t in Series::GeneralPurpose.threads() {
        for c in t.classes() {
            for side in [Side::External, Side::Internal] {
                kept += t.limits(c, side).unwrap().kept_as_printed.len();
            }
        }
    }
    assert_eq!(kept, 8);
    for (d, n, class, printed, formulas) in cases {
        let l = acme::find(d, n)
            .unwrap()
            .limits(class, Side::External)
            .unwrap();
        assert_eq!(l.kept_as_printed.len(), 1);
        let k = l.kept_as_printed[0];
        assert_eq!(k.quantity, Quantity::MinorMin);
        assert_eq!(
            (k.value, k.construction),
            (printed, formulas),
            "{d}-{n} {class}"
        );
        assert_eq!(l.limits.minor_min, Some(printed));
    }
}

/// The three misprints of the 5 in column of table XII.12 are not followed: the formulas' values stand.
#[test]
fn misprints_are_not_followed() {
    let t = acme::find(5.0, 2.0).unwrap();
    let c5 = t.limits(Class::C5, Side::Internal).unwrap();
    assert_eq!(c5.limits.major_min, Some(4.9463));
    assert_eq!(c5.limits.major_max, Some(4.9541));
    assert_eq!(
        c5.misprints_not_followed
            .iter()
            .map(|m| m.printed)
            .collect::<Vec<_>>(),
        ["4.4963", "4.5041"]
    );
    let c6 = t.limits(Class::C6, Side::Internal).unwrap();
    assert_eq!(c6.limits.major_max, Some(4.9508));
    assert_eq!(c6.misprints_not_followed.len(), 2);
    let ext = t.limits(Class::C5, Side::External).unwrap();
    assert_eq!(ext.limits.major_max, Some(4.9441));
    assert!(ext.limits.major_max.unwrap() > MISPRINTS_NOT_FOLLOWED[0].value().unwrap());
}

/// Which classes go together (handbook sec. XII, text lines 794 to 813), as a property of the class.
#[test]
fn classes_that_go_together() {
    use Class::{Sanitary, C2, C3, C4, C5, C6, G2, G3, G4};
    let g = [G2, G3, G4];
    for a in g {
        for b in g {
            assert!(a.goes_with(b));
        }
    }
    assert_eq!(C2.internal_mates(), [C2, C3, C4]);
    assert_eq!(C3.internal_mates(), [C3, C4]);
    assert_eq!(C4.internal_mates(), [C4]);
    assert_eq!(C5.internal_mates(), [C5, C6]);
    assert_eq!(C6.internal_mates(), [C5, C6]);
    assert_eq!(C4.external_mates(), [C2, C3, C4]);
    assert_eq!(C2.external_mates(), [C2]);
    for a in [C2, C3, C4] {
        assert!(!a.on_reduced_diameter());
        for b in [C5, C6] {
            assert!(!a.goes_with(b) && !b.goes_with(a));
        }
    }
    assert!(C5.on_reduced_diameter() && C6.on_reduced_diameter());
    assert!(!G2.goes_with(C2) && !C2.goes_with(G2));
    assert!(Sanitary.goes_with(Sanitary) && !Sanitary.goes_with(G2));
    // The reduced diameter: 1-5 in class 5C is made on B = 1 - 0.025.
    let l = acme::find(1.0, 5.0)
        .unwrap()
        .limits(C5, Side::External)
        .unwrap();
    assert_eq!(l.basic_major, 0.975);
    assert_eq!(l.limits.major_max, Some(0.975));
}

/// Stub Acme: one class, the tolerance on the external minor and internal major diameter is the pitch diameter
/// tolerance (handbook table XIII.3, col. 7: "= 1.0 x P.D. tol."). Checked on 1/4-16 against the limits file.
#[test]
fn stub_acme() {
    let t = Thread::from_designation("1/4-16 STUB ACME").unwrap();
    assert_eq!(t.series(), Series::Stub);
    assert_eq!(t.classes(), [Class::G2]);
    let e = t.limits(Class::G2, Side::External).unwrap();
    let i = t.limits(Class::G2, Side::Internal).unwrap();
    assert_eq!(e.pitch_tolerance, 0.0105);
    assert_eq!(
        e.limits.minor_max.unwrap() - e.limits.minor_min.unwrap(),
        0.2025 - 0.192
    );
    assert_eq!(
        (i.limits.major_min, i.limits.major_max),
        (Some(0.26), Some(0.2705))
    );
    assert!(t.limits(Class::G3, Side::External).is_err());
}

/// The sanitary fitting threads (FED-STD-H28/19A figure 19.3): internal pitch and minor diameters 0.015 in above
/// basic, as the figure prints it (the paragraph says 0.075; see `acme::SANITARY_INTERNAL_ALLOWANCE`).
#[test]
fn sanitary_fittings() {
    assert_eq!(SANITARY_INTERNAL_ALLOWANCE, 0.015);
    let t = Thread::from_designation("1.994-8 Acme form, sanitary fitting 1-1/2").unwrap();
    assert_eq!(t.fitting_size(), Some("1-1/2"));
    assert_eq!(t.designation(), "1.994-8 Acme form, sanitary fitting 1-1/2");
    assert_eq!(
        Thread::from_designation("1.994-8 sanitary fitting").unwrap(),
        t
    );
    let i = t.limits(Class::Sanitary, Side::Internal).unwrap();
    assert_eq!(i.limits.pitch_min, Some(1.9465));
    assert_eq!(i.allowance, None);
    assert_eq!(Series::SanitaryFitting.threads().len(), 6);
}

/// A sanitary fitting thread's designation ends in `sanitary fitting` and, where it names one, the thread's own
/// fitting size, with a hyphen or a space: the fitting size of another thread, and other words after `sanitary`,
/// are refused.
#[test]
fn a_sanitary_designation_names_the_threads_own_fitting_size() {
    let one = Thread::from_designation("1.462-8 Acme form, sanitary fitting 1").unwrap();
    assert_eq!(one.fitting_size(), Some("1"));
    assert_eq!(
        Thread::from_designation("1.462-8 sanitary fitting").unwrap(),
        one
    );
    let t = Thread::from_designation("1.994-8 sanitary fitting 1 1/2").unwrap();
    assert_eq!(t.fitting_size(), Some("1-1/2"));
    for bad in [
        "1.462-8 Acme form, sanitary fitting 4",
        "1.462-8 sanitary fitting 1-1/2",
        "1.994-8 Acme form, sanitary fitting 1",
        "1.462-8 sanitary fitting 1 2",
        "1.462-8 sanitary fitting, 1",
        "1.462-8 sanitary fittings",
        "1.462-8 sanitary",
    ] {
        assert!(
            matches!(
                failure(&Thread::from_designation(bad)),
                Some(ThreadFailure::NotFound { .. })
            ),
            "{bad}"
        );
    }
}

#[test]
fn names_round_trip() {
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
    }
    for t in acme::all_threads() {
        assert_eq!(
            Thread::from_designation(&t.designation()).unwrap(),
            t,
            "{t}"
        );
        assert_eq!(
            acme::find_in(t.series(), t.diameter_in(), t.tpi()).unwrap(),
            t
        );
        assert_eq!(
            Thread::new(t.series(), t.ten_thousandths(), t.tpi_whole()),
            Some(t)
        );
    }
    assert_eq!(acme::all_threads().len(), 52);
    assert_eq!(
        Thread::from_designation("1-1/8-5 acme")
            .unwrap()
            .designation(),
        "1 1/8-5 ACME"
    );
    assert_eq!(
        Thread::from_designation("1.125-5 ACME")
            .unwrap()
            .designation(),
        "1 1/8-5 ACME"
    );
    assert_eq!(acme::find(0.25, 16.0).unwrap().classes().len(), 3);
    assert_eq!(acme::find(0.5, 10.0).unwrap().classes().len(), 8);
}

#[test]
fn basic_dimensions() {
    let b = acme::find(1.0, 5.0).unwrap().basic().unwrap();
    assert_eq!((b.pitch, b.pitch_diameter, b.minor), (0.2, 0.9, 0.8));
    let s = acme::basic(Series::Stub, 1.0, 5.0).unwrap();
    assert_eq!(s.height, 0.3 * 0.2);
    assert!(acme::basic(Series::GeneralPurpose, 0.1, 2.0).is_err());
}

/// A thread in no series is worked out by the same formulas; the printed cells apply only to the tables' sizes.
#[test]
fn any_size_by_the_formulas() {
    let l = acme::limits(Series::GeneralPurpose, 1.3, 6.0, Class::C3, Side::External).unwrap();
    assert!(l.kept_as_printed.is_empty());
    assert!(l.limits.pitch_max > l.limits.pitch_min);
    assert!(acme::limits(Series::Stub, 1.0, 5.0, Class::G3, Side::External).is_err());
    assert!(acme::limits(Series::GeneralPurpose, 6.0, 2.0, Class::G2, Side::External).is_err());
    assert!(acme::limits(
        Series::SanitaryFitting,
        6.0,
        2.0,
        Class::Sanitary,
        Side::External
    )
    .is_ok());
}

/// The centralizing classes begin at 1/2 in (`acme::CENTRALIZING_FROM`) for the free function as for the threads of
/// the series: below it both refuse them, at 1/2 in both give the same limits, and the general purpose classes are
/// given below it.
#[test]
fn the_centralizing_classes_begin_at_half_an_inch() {
    let gp = Series::GeneralPurpose;
    let quarter = acme::find(0.25, 16.0).unwrap();
    let half = acme::find(0.5, 10.0).unwrap();
    for c in Class::ALL.into_iter().filter(|c| c.is_centralizing()) {
        assert!(!quarter.classes().contains(&c));
        assert!(half.classes().contains(&c));
        for side in [Side::External, Side::Internal] {
            assert!(quarter.limits(c, side).is_err());
            for d in [0.25, 0.4999] {
                assert!(
                    matches!(
                        failure(&acme::limits(gp, d, 16.0, c, side)),
                        Some(ThreadFailure::Invalid { why }) if why.contains("1/2 in")
                    ),
                    "{d} {c} {side}"
                );
            }
            assert_eq!(
                acme::limits(gp, 0.5, 10.0, c, side).unwrap(),
                half.limits(c, side).unwrap(),
                "{c} {side}"
            );
        }
    }
    assert!(acme::limits(gp, 0.25, 16.0, Class::G2, Side::External).is_ok());
}

/// Hostile numbers to every public function: an error or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    let mut answered = 0;
    for &d in &HOSTILE_F64 {
        for &n in &HOSTILE_F64 {
            let _ = acme::find(d, n);
            for s in Series::ALL {
                let _ = acme::find_in(s, d, n);
                if let Ok(b) = acme::basic(s, d, n) {
                    assert!(b.minor.is_finite() && b.minor > 0.0);
                }
                for c in Class::ALL {
                    for side in [Side::External, Side::Internal] {
                        match acme::limits(s, d, n, c, side) {
                            Ok(l) => {
                                answered += 1;
                                for (_, v) in l.limits.named() {
                                    assert!(v.is_some_and(|x| x.is_finite() && x > 0.0));
                                }
                                let _ = l.limits.to_mm_as_written();
                                let _ = oracle::centralizing_note(&l);
                            }
                            Err(e) => assert!(!e.to_string().is_empty()),
                        }
                    }
                }
            }
        }
    }
    assert!(answered > 0);
    assert!(matches!(
        failure(&acme::limits(
            Series::Stub,
            f64::NAN,
            4.0,
            Class::G2,
            Side::External
        )),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&acme::limits(
            Series::Stub,
            1.0,
            0.0,
            Class::G2,
            Side::External
        )),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&acme::limits(
            Series::GeneralPurpose,
            0.1,
            1.0,
            Class::G2,
            Side::External
        )),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&acme::find(0.3, 30.0)),
        Some(ThreadFailure::NotFound { .. })
    ));
}

/// A sweep of ordinary and odd diameters and pitches through every series, class and side.
#[test]
fn sweep_never_panics() {
    let mut d = 0.01;
    while d < 120.0 {
        for n in [
            0.5, 1.0, 2.0, 3.9, 4.0, 10.0, 10.5, 16.0, 80.0, 200.0, 999.0,
        ] {
            for s in Series::ALL {
                for c in Class::ALL {
                    for side in [Side::External, Side::Internal] {
                        if let Ok(l) = acme::limits(s, d, n, c, side) {
                            assert!(l.pitch_tolerance.is_finite());
                            assert!(l.limits.major_max >= l.limits.major_min);
                        }
                    }
                }
            }
        }
        d *= 1.29;
    }
}

#[test]
fn hostile_text_never_panics() {
    for s in HOSTILE_TEXT {
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
        assert!(Thread::from_designation(s).is_err(), "{s:?}");
    }
    for n in HOSTILE_U64 {
        if let (Ok(size), Ok(tpi)) = (u32::try_from(n), u16::try_from(n % 65_536)) {
            for s in Series::ALL {
                let _ = Thread::new(s, size, tpi);
                let _ = Thread::new(s, size, 4);
            }
        }
    }
    for s in [
        "1/0-4 ACME",
        "4294967295/1-2 ACME",
        "99999999999-2 ACME",
        "-ACME",
        "1.12345-5 ACME",
        " sanitary",
    ] {
        assert!(Thread::from_designation(s).is_err(), "{s:?}");
    }
}

/// The review's finding A1: at fine pitches the rounded limits crossed or touched though the doc promised an error;
/// now refused.
#[test]
fn crossing_limits_at_fine_pitches_are_refused() {
    for (series, d, n, c, side) in [
        (Series::Stub, 5.5, 40.0, Class::G2, Side::External),
        (Series::GeneralPurpose, 3.5, 80.0, Class::C2, Side::Internal),
        (
            Series::GeneralPurpose,
            0.02,
            200.0,
            Class::G4,
            Side::External,
        ),
    ] {
        assert!(
            matches!(
                failure(&acme::limits(series, d, n, c, side)),
                Some(ThreadFailure::Invalid { .. })
            ),
            "{series:?} {d} {n} {c}"
        );
    }
    // Every thread of the series stays a thread in every class and side.
    for t in acme::all_threads() {
        for c in t.classes() {
            for side in [Side::External, Side::Internal] {
                let l = t.limits(c, side).unwrap();
                assert_eq!(l.limits.checked_as_thread(), Ok(l.limits), "{t} {c} {side}");
            }
        }
    }
}

/// The allowance of table XII.5 at both sides of every boundary of its diameter ranges: at the boundary itself
/// (the range "to and including" it) and 0.0001 in above (the next range), for classes 2G, 3G and 4G at 10 threads
/// per inch. The values are what the database's `build_limits.acme_limits` gives for these diameters; most of them
/// are no size of the handbook's tables, so the limits file does not reach them, and a range bound that moved
/// would move a size across a range here.
#[test]
fn the_allowance_ranges_at_their_bounds() {
    #[rustfmt::skip]
    let expected: [(&str, [(f64, f64); 43]); 3] = [
        ("2G", [(0.1875, 0.0024), (0.1876, 0.004), (0.3125, 0.004), (0.3126, 0.0049), (0.4375, 0.0049), (0.4376, 0.0057), (0.5625, 0.0057), (0.5626, 0.0063), (0.6875, 0.0063), (0.6876, 0.0069), (0.8125, 0.0069), (0.8126, 0.0075), (0.9375, 0.0075), (0.9376, 0.008), (1.0625, 0.008), (1.0626, 0.0085), (1.1875, 0.0085), (1.1876, 0.0089), (1.3125, 0.0089), (1.3126, 0.0094), (1.4375, 0.0094), (1.4376, 0.0098), (1.5625, 0.0098), (1.5626, 0.0105), (1.875, 0.0105), (1.8751, 0.0113), (2.125, 0.0113), (2.1251, 0.012), (2.375, 0.012), (2.3751, 0.0126), (2.625, 0.0126), (2.6251, 0.0133), (2.875, 0.0133), (2.8751, 0.014), (3.25, 0.014), (3.2501, 0.015), (3.75, 0.015), (3.7501, 0.016), (4.25, 0.016), (4.2501, 0.017), (4.75, 0.017), (4.7501, 0.0181), (5.5, 0.0181)]),
        ("3G", [(0.1875, 0.0018), (0.1876, 0.003), (0.3125, 0.003), (0.3126, 0.0037), (0.4375, 0.0037), (0.4376, 0.0042), (0.5625, 0.0042), (0.5626, 0.0047), (0.6875, 0.0047), (0.6876, 0.0052), (0.8125, 0.0052), (0.8126, 0.0056), (0.9375, 0.0056), (0.9376, 0.006), (1.0625, 0.006), (1.0626, 0.0064), (1.1875, 0.0064), (1.1876, 0.0067), (1.3125, 0.0067), (1.3126, 0.007), (1.4375, 0.007), (1.4376, 0.0073), (1.5625, 0.0073), (1.5626, 0.0079), (1.875, 0.0079), (1.8751, 0.0085), (2.125, 0.0085), (2.1251, 0.009), (2.375, 0.009), (2.3751, 0.0095), (2.625, 0.0095), (2.6251, 0.0099), (2.875, 0.0099), (2.8751, 0.0105), (3.25, 0.0105), (3.2501, 0.0112), (3.75, 0.0112), (3.7501, 0.012), (4.25, 0.012), (4.2501, 0.0127), (4.75, 0.0127), (4.7501, 0.0136), (5.5, 0.0136)]),
        ("4G", [(0.1875, 0.0012), (0.1876, 0.002), (0.3125, 0.002), (0.3126, 0.0024), (0.4375, 0.0024), (0.4376, 0.0028), (0.5625, 0.0028), (0.5626, 0.0032), (0.6875, 0.0032), (0.6876, 0.0035), (0.8125, 0.0035), (0.8126, 0.0037), (0.9375, 0.0037), (0.9376, 0.004), (1.0625, 0.004), (1.0626, 0.0042), (1.1875, 0.0042), (1.1876, 0.0045), (1.3125, 0.0045), (1.3126, 0.0047), (1.4375, 0.0047), (1.4376, 0.0049), (1.5625, 0.0049), (1.5626, 0.0052), (1.875, 0.0052), (1.8751, 0.0057), (2.125, 0.0057), (2.1251, 0.006), (2.375, 0.006), (2.3751, 0.0063), (2.625, 0.0063), (2.6251, 0.0066), (2.875, 0.0066), (2.8751, 0.007), (3.25, 0.007), (3.2501, 0.0075), (3.75, 0.0075), (3.7501, 0.008), (4.25, 0.008), (4.2501, 0.0085), (4.75, 0.0085), (4.7501, 0.0091), (5.5, 0.0091)]),
    ];
    let mut n = 0;
    for (name, cells) in expected {
        let class = Class::from_name(name).unwrap();
        for (d, allowance) in cells {
            let l = acme::limits(Series::GeneralPurpose, d, 10.0, class, Side::External).unwrap();
            assert_eq!(l.allowance, Some(allowance), "{name} {d}");
            n += 1;
        }
    }
    assert_eq!(n, 3 * 43);
    // The boundaries are the ranges' ends, the first 0 and the last 5 1/2 in.
    assert_eq!(
        (acme::ALLOWANCE_RANGES[0], acme::ALLOWANCE_RANGES[22]),
        (0.0, acme::MAX_DIAMETER_IN)
    );
}

/// The bounds of the accepted ranges: each number is accepted at its largest value and refused just beyond, with
/// `OutOfRange`; and accepted just above zero (where it may be no thread, but is not out of range).
#[test]
fn the_accepted_ranges_end_at_their_bounds() {
    let out = |r: crate::Result<acme::Basic>| {
        matches!(failure(&r), Some(ThreadFailure::OutOfRange { .. }))
    };
    let gp = Series::GeneralPurpose;
    let two_g = Class::from_name("2G").unwrap();
    assert!(acme::limits(gp, acme::MAX_DIAMETER_IN, 4.0, two_g, Side::External).is_ok());
    let beyond = acme::limits(gp, 5.5 + 1e-9, 4.0, two_g, Side::External);
    assert!(
        matches!(failure(&beyond), Some(ThreadFailure::OutOfRange { .. })),
        "{beyond:?}"
    );
    assert!(!out(acme::basic(gp, 1.0, acme::MAX_TPI)));
    assert!(out(acme::basic(gp, 1.0, 1000.0 + 1e-9)));
    assert!(!out(acme::basic(
        Series::SanitaryFitting,
        acme::MAX_SANITARY_DIAMETER_IN,
        6.0
    )));
    assert!(out(acme::basic(Series::SanitaryFitting, 100.0 + 1e-9, 6.0)));
    assert!(!matches!(
        failure(&acme::find(1e-9, 10.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(!matches!(
        failure(&acme::find(1.0, 1e-9)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&acme::find(0.0, 10.0)),
        Some(ThreadFailure::OutOfRange { .. })
    ));
}
