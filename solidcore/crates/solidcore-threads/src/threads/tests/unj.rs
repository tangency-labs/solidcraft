//! The UNJ family against the database: every row of `all/limits-unj.csv`, the UNJ rows of `catalogue/threads.csv`,
//! the kept cells and the misprints by name, the ties, the sizes once filed under another series in the series of
//! the tables that print them, and hostile input to every public function.

use super::common::{
    self, compare, failure, read_csv, Comparison, Covered, Table, HOSTILE_F64, HOSTILE_TEXT,
    HOSTILE_U64,
};
use crate::threads::num::{Decimal, Rounding};
use crate::threads::unified::{self, Engagement, Size, Spelling, Tpi};
use crate::threads::unj::{
    self, oracle, Class, Options, Quantity, Series, KEPT_AS_PRINTED, MISPRINTS_NOT_FOLLOWED,
    TABLE_I,
};
use crate::threads::{Provenance, Side, ThreadFailure};

/// Every record and every column of `all/limits-unj.csv`. Every column is compared: the numbers exactly, the text
/// columns (family, series, designation, class, side, length of engagement basis) exactly, `limits_from` through
/// `Provenance`, and `note`, which is free text, only for being present (a row has a note exactly when a cell of
/// its class is kept as printed or a misprint in it is not followed).
#[test]
fn limits_file_every_row() {
    let table = read_csv("all/limits-unj.csv");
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
            rows: 442,
            cells: 442 * 25
        }
    );
}

fn is_unj(t: &Table, r: &[String]) -> bool {
    t.cell(r, "item") == oracle::CATALOGUE_ITEM
}

/// The selection by `item` takes exactly the `controlled_root` records whose series starts with `unj`: no UNJ
/// record is filed under another item, and the MJ records (the same family) are left to the metric family.
#[test]
fn catalogue_selection_is_the_unj_item() {
    let table = read_csv("catalogue/threads.csv");
    let mut mine = 0;
    for r in &table.records {
        let unj_family = table.cell(r, "source_family") == oracle::FAMILY_ID
            && table.cell(r, "series").starts_with("unj");
        assert_eq!(
            unj_family,
            is_unj(&table, r),
            "{} {}",
            table.cell(r, "item"),
            table.cell(r, "designation")
        );
        if is_unj(&table, r) {
            mine += 1;
            assert_eq!(table.cell(r, "group"), oracle::CATALOGUE_GROUP);
        }
    }
    assert_eq!(mine, 221);
}

/// The UNJ rows of `catalogue/threads.csv` (item `UNJ`), in the catalogue's order.
#[test]
fn catalogue_unj_rows() {
    let table = read_csv("catalogue/threads.csv");
    let rows = oracle::catalogue_rows().unwrap();
    let covered = compare(
        &table,
        &rows,
        &Comparison {
            selects: &is_unj,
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
            rows: 221,
            cells: 221 * 23
        }
    );
}

/// Every catalogue row is graded A (in the specification itself) and has no tap drill. (Not generated; pinned so
/// that a change in the collection shows here.)
#[test]
fn catalogue_unj_rows_are_all_from_the_specification() {
    let table = read_csv("catalogue/threads.csv");
    let mine: Vec<&Vec<String>> = table.records.iter().filter(|r| is_unj(&table, r)).collect();
    assert_eq!(mine.len(), 221);
    for r in mine {
        assert_eq!(table.cell(r, "grade"), "A");
        assert_eq!(table.cell(r, "tap_drill_mm"), "");
        assert_eq!(table.cell(r, "tap_drills_in"), "");
    }
}

/// The eight threads the collection had filed under "UNJ other sizes" before the specification was read
/// (13/16-16 and 1-1/16, 1-3/16, 1-5/16, 1-5/8, 1-7/8, 2-1/4 and 2-1/2-12) are printed in tables VI and VII, and
/// the database lists them there: series `unj_16` and `unj_12` in both files, the specification's table as their
/// provenance, and in the catalogue the pitch of a row added from the tables (five places). No series of either
/// file is one the library does not have.
#[test]
fn the_sizes_once_filed_as_other_are_in_the_series_of_tables_vi_and_vii() {
    let moved = [
        (8125, 16, Series::Unj16),
        (10625, 12, Series::Unj12),
        (11875, 12, Series::Unj12),
        (13125, 12, Series::Unj12),
        (16250, 12, Series::Unj12),
        (18750, 12, Series::Unj12),
        (22500, 12, Series::Unj12),
        (25000, 12, Series::Unj12),
    ];
    let ids: Vec<&str> = Series::ALL.iter().map(|&s| oracle::series_id(s)).collect();
    let table = read_csv("all/limits-unj.csv");
    assert!(table
        .records
        .iter()
        .all(|r| ids.contains(&table.cell(r, "series"))));
    let catalogue = read_csv("catalogue/threads.csv");
    assert!(catalogue
        .records
        .iter()
        .filter(|r| is_unj(&catalogue, r))
        .all(|r| ids.contains(&catalogue.cell(r, "series"))));
    for (size, n, series) in moved {
        let t = unj::Thread::new(series, Size::from_ten_thousandths(size), Tpi::whole(n)).unwrap();
        assert!(!oracle::collected(t), "{t}");
        assert_eq!(oracle::catalogue_pitch_places(t), 5, "{t}");
        let designation = oracle::designation(t);
        let rows: Vec<&Vec<String>> = table
            .records
            .iter()
            .filter(|r| table.cell(r, "designation") == designation)
            .collect();
        assert_eq!(rows.len(), 2, "{t}");
        for r in rows {
            assert_eq!(table.cell(r, "series"), oracle::series_id(series), "{t}");
            assert_eq!(
                table.cell(r, "limits_from"),
                "the specification's table",
                "{t}"
            );
        }
        let c: Vec<&Vec<String>> = catalogue
            .records
            .iter()
            .filter(|r| is_unj(&catalogue, r) && catalogue.cell(r, "designation") == designation)
            .collect();
        assert_eq!(c.len(), 1, "{t}");
        assert_eq!(
            catalogue.cell(c[0], "series"),
            oracle::series_id(series),
            "{t}"
        );
        assert_eq!(
            catalogue.cell(c[0], "pitch_mm").parse::<f64>().unwrap(),
            oracle::catalogue_dimensions(t).unwrap().pitch_mm,
            "{t}"
        );
    }
}

/// Every thread is printed in the specification's tables: the provenance is the table's for both classes, and the
/// free function without `as_printed`, or with another tolerance series, is the construction's.
#[test]
fn every_thread_is_the_specifications_table() {
    for t in unj::all_threads() {
        for class in Class::ALL {
            let l = t.limits(class).unwrap();
            assert_eq!(l.provenance, Provenance::SpecificationTable, "{t} {class}");
            assert_eq!(oracle::limits_from(&l), l.provenance);
        }
    }
    let plain = unj::limits(
        0.25,
        20.0,
        unified::Series::Unc,
        Class::A3,
        Options { as_printed: false },
    )
    .unwrap();
    assert_eq!(plain.provenance, Provenance::SpecificationConstruction);
    let special = unj::limits(
        0.25,
        20.0,
        unified::Series::Uns,
        Class::A3,
        Options::default(),
    )
    .unwrap();
    assert_eq!(special.provenance, Provenance::SpecificationConstruction);
}

fn thread(d: f64, tpi: f64) -> unj::Thread {
    unj::find(d, tpi).unwrap()
}

fn quantity(l: &unj::ClassLimits, q: Quantity) -> Option<f64> {
    match q {
        Quantity::MajorMax => l.limits.major_max,
        Quantity::MajorMin => l.limits.major_min,
        Quantity::PitchMax => l.limits.pitch_max,
        Quantity::PitchMin => l.limits.pitch_min,
        Quantity::MinorMax => l.limits.minor_max,
        Quantity::MinorMin => l.limits.minor_min,
        Quantity::RootRadiusMin => l.root_radius_min,
        Quantity::RootRadiusMax => l.root_radius_max,
    }
}

/// Every cell kept as printed, by name, with the construction's value beside it; without `as_printed` the
/// construction's value is given.
#[test]
fn kept_cells_by_name() {
    assert_eq!(KEPT_AS_PRINTED.len(), 7);
    for k in KEPT_AS_PRINTED {
        let t = unj::Thread::new(
            k.series,
            Size::from_ten_thousandths(k.size),
            Tpi::whole(k.tpi),
        )
        .unwrap();
        let l = t.limits(k.class).unwrap();
        let printed: f64 = k.printed.parse().unwrap();
        let construction: f64 = k.construction.parse().unwrap();
        assert_eq!(quantity(&l, k.quantity), Some(printed), "{t} {}", k.class);
        assert_eq!(
            l.kept_as_printed
                .iter()
                .find(|x| x.quantity == k.quantity)
                .map(|x| (x.value, x.construction)),
            Some((printed, construction))
        );
        let plain = unj::limits(
            t.diameter_in(),
            t.tpi(),
            t.series().unified(),
            k.class,
            Options { as_printed: false },
        )
        .unwrap();
        assert_eq!(quantity(&plain, k.quantity), Some(construction), "{t}");
        assert!(plain.kept_as_printed.is_empty());
        // one unit of the fourth place
        let diff = Decimal::parse(k.printed)
            .unwrap()
            .checked_sub(Decimal::parse(k.construction).unwrap())
            .unwrap();
        assert_eq!(diff.to_f64().unwrap().abs(), 0.0001);
    }
    // 1.7500-8 3A: the pitch tolerance follows the printed smallest pitch diameter.
    let l = thread(1.75, 8.0).limits(Class::A3).unwrap();
    assert_eq!(
        (l.limits.pitch_max, l.limits.pitch_min),
        (Some(1.6688), Some(1.6632))
    );
    assert_eq!(l.pitch_tolerance, 0.0056);
    // 0.3125-32 3B: table VIII rounds up the tie 0.28205; the page prints the even 0.2820.
    let l = thread(0.3125, 32.0).limits(Class::B3).unwrap();
    assert_eq!(
        (l.limits.minor_min, l.limits.minor_max),
        (Some(0.282), Some(0.288))
    );
}

/// The misprints are not followed: the construction's value is given and the row names the misprint.
#[test]
fn misprints_are_not_followed() {
    assert_eq!(MISPRINTS_NOT_FOLLOWED.len(), 10);
    for m in MISPRINTS_NOT_FOLLOWED {
        let t = unj::Thread::new(
            m.series,
            Size::from_ten_thousandths(m.size),
            Tpi::whole(m.tpi),
        )
        .unwrap();
        let l = t.limits(m.class).unwrap();
        assert_eq!(
            quantity(&l, m.quantity),
            Some(m.construction.parse().unwrap()),
            "{t} {}",
            m.quantity.name()
        );
        assert!(l.misprints_not_followed.contains(&m));
        assert_ne!(
            m.printed.parse::<f64>().unwrap(),
            m.construction.parse::<f64>().unwrap()
        );
    }
    let l = thread(2.5, 4.0).limits(Class::A3).unwrap();
    assert_eq!(
        (l.root_radius_min, l.root_radius_max),
        (Some(0.0375), Some(0.0451))
    );
}

/// Table I: every column is its factor times the pitch at the table's 26 pitches; the one printed cell that is not
/// (column 8 at 12 per inch, 0.01503 for the tie 0.015035) gives the same largest root radius as the rule.
#[test]
fn table_i_and_its_odd_cell() {
    let col8 = TABLE_I.iter().find(|c| c.column == 8).unwrap();
    let rule = Decimal::new(col8.factor.0, col8.factor.1)
        .unwrap()
        .quotient_half_even(Decimal::parse("12").unwrap(), 5)
        .unwrap();
    assert_eq!(rule, Decimal::parse("0.01504").unwrap());
    assert_eq!(
        rule.quantize(4, Rounding::HalfEven).unwrap(),
        Decimal::parse("0.0150").unwrap()
    );
    assert_eq!(
        thread(0.625, 12.0)
            .limits(Class::A3)
            .unwrap()
            .root_radius_max,
        Some(0.015)
    );
    // column 14 at 4.5 per inch (table I prints 0.144338) and column 16 at 13 per inch (0.07494)
    let c = |col: u8, n: &str| {
        let k = TABLE_I.iter().find(|c| c.column == col).unwrap();
        Decimal::new(k.factor.0, k.factor.1)
            .unwrap()
            .quotient_half_even(Decimal::parse(n).unwrap(), k.places)
            .unwrap()
    };
    assert_eq!(c(14, "4.5"), Decimal::parse("0.144338").unwrap());
    assert_eq!(c(16, "13"), Decimal::parse("0.07494").unwrap());
    assert_eq!(c(7, "80"), Decimal::parse("0.0019").unwrap());
}

/// Ties go to the even digit (table V's 1.1875-8 largest minor diameter 1.04315 is 1.0432), and the internal
/// smallest minor diameter is rounded up unless the fifth place is zero (0.2500-32 UNJEF: 0.2500 - 0.03045 =
/// 0.21955, 0.2196).
#[test]
fn ties_and_the_rounding_up() {
    let l = thread(1.1875, 8.0).limits(Class::A3).unwrap();
    assert_eq!(l.limits.minor_max, Some(1.0432));
    let l = thread(0.25, 32.0).limits(Class::B3).unwrap();
    assert_eq!(l.limits.minor_min, Some(0.2196));
    // 1/4-20: 0.25 - 0.04871 = 0.20129, rounded up to 0.2013
    assert_eq!(
        thread(0.25, 20.0)
            .limits(Class::B3)
            .unwrap()
            .limits
            .minor_min,
        Some(0.2013)
    );
    // 1-8: 1 - 0.12178 = 0.87822, rounded up to 0.8783
    assert_eq!(
        thread(1.0, 8.0).limits(Class::B3).unwrap().limits.minor_min,
        Some(0.8783)
    );
}

/// The major diameter tolerance at 13 per inch is the formula's 0.0109, not table I's printed 0.0108 (table II
/// prints 0.4891 for 0.5000-13).
#[test]
fn major_tolerance_at_13_per_inch_is_the_formulas() {
    assert_eq!(
        thread(0.5, 13.0)
            .limits(Class::A3)
            .unwrap()
            .limits
            .major_min,
        Some(0.4891)
    );
}

/// The length of engagement of 3.4.4: one diameter for UNJC, UNJF and 8UNJ; nine pitches for UNJEF, 12UNJ and
/// 16UNJ, with the diameter of the size's range.
#[test]
fn engagement_by_series() {
    for t in unj::all_threads() {
        let e = t.limits(Class::A3).unwrap().engagement;
        let one = matches!(t.series(), Series::Unjc | Series::Unjf | Series::Unj8);
        assert_eq!(matches!(e, Engagement::OneDiameter), one, "{t}");
    }
    assert_eq!(
        thread(0.8125, 16.0).limits(Class::B3).unwrap().engagement,
        Engagement::NinePitches { based_on: 0.75 }
    );
}

#[test]
fn a_special_thread() {
    assert!(unj::find(0.3, 30.0).is_err());
    let l = unj::limits(
        0.3,
        30.0,
        unified::Series::Uns,
        Class::A3,
        Options::default(),
    )
    .unwrap();
    assert_eq!(l.provenance, Provenance::SpecificationConstruction);
    assert_eq!(l.side, Side::External);
    assert_eq!(l.allowance, Some(0.0));
    let x = l.limits;
    assert!(
        x.minor_min < x.minor_max
            && x.minor_max < x.pitch_min
            && x.pitch_min < x.pitch_max
            && x.pitch_max < x.major_min
    );
    let b = unj::limits(
        0.3,
        30.0,
        unified::Series::Uns,
        Class::B3,
        Options::default(),
    )
    .unwrap();
    assert_eq!(b.limits.major_max, None);
    assert_eq!(b.root_radius_min, None);
    assert_eq!(b.limits.pitch_min, x.pitch_max);
}

#[test]
fn basic_dimensions() {
    let b = thread(0.25, 20.0).basic().unwrap();
    assert_eq!(b.pitch, 0.05);
    assert_eq!(b.minor_internal, 0.25 - 0.974279 * 0.05);
    let c = oracle::catalogue_dimensions(thread(0.25, 20.0)).unwrap();
    assert_eq!(
        (
            c.major_diameter_mm,
            c.pitch_mm,
            c.pitch_diameter_mm,
            c.minor_diameter_internal_mm
        ),
        (6.35, 1.27, 5.5251, 5.1127)
    );
}

#[test]
fn names_round_trip() {
    for s in Series::ALL {
        assert_eq!(Series::from_name(s.name()), Some(s));
        assert_eq!(s.to_string(), s.name());
    }
    for c in Class::ALL {
        assert_eq!(Class::from_name(c.name()), Some(c));
    }
    for t in unj::all_threads() {
        assert_eq!(
            unj::Thread::new(t.series(), t.size(), t.tpi_exact()),
            Some(t)
        );
        assert_eq!(
            t.unified().map(|u| (u.size(), u.tpi_exact())),
            Some((t.size(), t.tpi_exact()))
        );
        assert_eq!(unj::find_in(t.series(), t.diameter_in(), t.tpi()), Ok(t));
        assert_eq!(unj::Thread::from_designation(&t.to_string()), Ok(t));
        assert_eq!(
            unj::Thread::from_designation(&t.designation_fractional(Spelling::Hyphenated)),
            Ok(t)
        );
    }
    assert_eq!(
        thread(1.125, 7.0).designation_fractional(Spelling::Spaced),
        "1 1/8-7 UNJC"
    );
    assert_eq!(oracle::designation(thread(2.0, 4.5)), "2-4.5 UNJC");
}

/// Hostile numbers to every public function: an error or a finite answer, never a panic.
#[test]
fn hostile_input_never_panics() {
    let mut answered = 0;
    for &d in &HOSTILE_F64 {
        for &n in &HOSTILE_F64 {
            let _ = unj::find(d, n);
            for s in Series::ALL {
                let _ = unj::find_in(s, d, n);
            }
            match unj::basic(d, n) {
                Ok(b) => assert!(b.pitch_diameter.is_finite() && b.minor_external > 0.0),
                Err(e) => assert!(!e.to_string().is_empty()),
            }
            for s in unified::Series::ALL {
                for c in Class::ALL {
                    for as_printed in [true, false] {
                        if let Ok(l) = unj::limits(d, n, s, c, Options { as_printed }) {
                            answered += 1;
                            for (_, v) in l.limits.named() {
                                assert!(v.is_none_or(f64::is_finite));
                            }
                            assert!(l.pitch_tolerance.is_finite());
                            let _ = oracle::engagement_basis(&l);
                            let _ = l.limits.to_mm_as_written();
                        }
                    }
                }
            }
        }
    }
    assert!(answered > 0);
    assert!(matches!(
        failure(&unj::limits(
            f64::NAN,
            20.0,
            unified::Series::Uns,
            Class::A3,
            Options::default()
        )),
        Some(ThreadFailure::NotFinite { .. })
    ));
    assert!(matches!(
        failure(&unj::limits(
            1.0,
            0.0,
            unified::Series::Uns,
            Class::A3,
            Options::default()
        )),
        Some(ThreadFailure::OutOfRange { .. })
    ));
    assert!(matches!(
        failure(&unj::limits(
            0.05,
            4.0,
            unified::Series::Uns,
            Class::B3,
            Options::default()
        )),
        Some(ThreadFailure::Invalid { .. })
    ));
    assert!(matches!(
        failure(&unj::find(0.3, 30.0)),
        Some(ThreadFailure::NotFound { .. })
    ));
}

/// A sweep of ordinary and odd diameters and pitches through every class and tolerance series.
#[test]
fn sweep_never_panics() {
    let mut d = 0.03;
    let mut answered = 0;
    while d < 40.0 {
        for n in [
            0.5, 1.0, 3.9, 4.0, 4.5, 12.0, 12.9, 13.0, 27.0, 80.0, 200.0, 999.0,
        ] {
            for s in unified::Series::ALL {
                for c in Class::ALL {
                    if let Ok(l) = unj::limits(d, n, s, c, Options::default()) {
                        answered += 1;
                        assert!(l.pitch_tolerance > 0.0);
                        assert!(l.limits.minor_min.unwrap() > 0.0);
                    }
                }
            }
        }
        d *= 1.37;
    }
    assert!(answered > 1000);
}

#[test]
fn hostile_text_never_panics() {
    for s in HOSTILE_TEXT {
        let _ = Series::from_name(s);
        let _ = Class::from_name(s);
        assert!(unj::Thread::from_designation(s).is_err(), "{s:?}");
        let _ = unj::Thread::from_designation(&format!("{s}-20 UNJC"));
        let _ = unj::Thread::from_designation(&format!("1/4-{s} UNJC"));
    }
    for n in HOSTILE_U64 {
        if let Ok(n) = u32::try_from(n) {
            for s in Series::ALL {
                let _ = unj::Thread::new(s, Size::from_ten_thousandths(n), Tpi::from_halves(n));
                let _ = unj::Thread::new(s, Size::from_ten_thousandths(n), Tpi::whole(20));
            }
        }
        if let Ok(n) = u16::try_from(n) {
            let _ = unj::Thread::new(
                Series::Unj8,
                Size::from_ten_thousandths(40000),
                Tpi::whole(n),
            );
        }
    }
    assert!(unj::Thread::new(
        Series::Unj8,
        Size::from_ten_thousandths(41250),
        Tpi::whole(8)
    )
    .is_none());
    assert!(unj::Thread::from_designation("99999999999-20 UNJC").is_err());
    assert!(unj::Thread::from_designation("1/4-99999999999 UNJC").is_err());
    assert!(unj::Thread::from_designation("1/4-4294967295.5 UNJC").is_err());
}

/// Threads in no table, worked out by the free function, against `mil_unj.limits` of the database's script
/// (values printed by `python -I -B -c "import mil_unj; mil_unj.limits(d, n, series)"`, which writes nothing):
/// a special thread, a 12UN size beyond table VI, a half pitch outside table I, a size beyond the handbook's ranges
/// and the one-diameter special 1-14.
#[test]
fn threads_outside_the_tables_match_the_scripts_construction() {
    // (d, n, tolerance series, 3A: major min, pitch min, pitch max, minor min, minor max, root min, root max;
    //  3B: minor min, minor max, pitch max)
    type Case = (f64, f64, unified::Series, [f64; 7], [f64; 3]);
    let cases: [Case; 5] = [
        (
            0.3,
            30.0,
            unified::Series::Uns,
            [0.2938, 0.2758, 0.2783, 0.2569, 0.2615, 0.005, 0.006],
            [0.2676, 0.2741, 0.2815],
        ),
        (
            6.5,
            12.0,
            unified::Series::Un12,
            [6.4886, 6.4407, 6.4459, 6.3936, 6.4038, 0.0125, 0.015],
            [6.4189, 6.4289, 6.4526],
        ),
        (
            0.4375,
            13.5,
            unified::Series::Uns,
            [0.4269, 0.3857, 0.3894, 0.3438, 0.352, 0.0111, 0.0134],
            [0.3654, 0.3773, 0.3942],
        ),
        (
            9.0,
            4.0,
            unified::Series::Uns,
            [8.9762, 8.8292, 8.8376, 8.6878, 8.7113, 0.0375, 0.0451],
            [8.7565, 8.7865, 8.8485],
        ),
        (
            1.0,
            14.0,
            unified::Series::Uns,
            [0.9897, 0.9494, 0.9536, 0.909, 0.9175, 0.0107, 0.0129],
            [0.9305, 0.9402, 0.959],
        ),
    ];
    for (d, n, s, a, b) in cases {
        let x = unj::limits(d, n, s, Class::A3, Options::default()).unwrap();
        let got = [
            x.limits.major_min,
            x.limits.pitch_min,
            x.limits.pitch_max,
            x.limits.minor_min,
            x.limits.minor_max,
            x.root_radius_min,
            x.root_radius_max,
        ];
        assert_eq!(got, a.map(Some), "{d}-{n} 3A");
        assert_eq!(x.limits.major_max, Some(d));
        assert_eq!(x.provenance, Provenance::SpecificationConstruction);
        let y = unj::limits(d, n, s, Class::B3, Options::default()).unwrap();
        assert_eq!(
            [y.limits.minor_min, y.limits.minor_max, y.limits.pitch_max],
            b.map(Some),
            "{d}-{n} 3B"
        );
        assert_eq!(
            (y.limits.pitch_min, y.limits.major_min),
            (Some(a[2]), Some(d))
        );
    }
}

/// The rows whose basic size column prints another size (`BASIC_SIZE_MISPRINTS`, `mil_unj.BASIC_SIZE_MISPRINTS`:
/// "0.0990-48": "0.0900", "1.2500-7": "1.1250", "3.5000-4": "2.5000", "3.7500-4": "2.7500"): each names a thread of
/// the specification's tables by its size and threads per inch, and the printed text is not that size.
#[test]
fn basic_size_misprints_by_name() {
    let named: Vec<(String, String)> = unj::BASIC_SIZE_MISPRINTS
        .iter()
        .map(|&(size, tpi, printed)| {
            let t = unj::find(f64::from(size) / 10000.0, f64::from(tpi)).unwrap();
            let l = t.limits(Class::A3).unwrap();
            assert_eq!(l.limits.major_max, Some(f64::from(size) / 10000.0), "{t}");
            assert_ne!(
                printed.parse::<f64>().unwrap(),
                f64::from(size) / 10000.0,
                "{t}"
            );
            (
                format!("{:.4}-{tpi}", f64::from(size) / 10000.0),
                printed.to_string(),
            )
        })
        .collect();
    let want = [
        ("0.0990-48", "0.0900"),
        ("1.2500-7", "1.1250"),
        ("3.5000-4", "2.5000"),
        ("3.7500-4", "2.7500"),
    ];
    assert_eq!(named, want.map(|(a, b)| (a.to_string(), b.to_string())));
}

/// The basic major diameter is read as the decimal of its float to twelve places (`mil_unj.exact`:
/// `Decimal(repr(round(float(x), 12)))`), so 0.3000500000004 in is 0.30005 and its limits are those the database's
/// `mil_unj.limits(0.3000500000004, 20, "UNEF")` gives; read to thirteen places the largest major diameter would
/// keep the 4.
#[test]
fn the_diameter_is_read_to_twelve_places() {
    let d = 0.3000500000004;
    let get = |c: Class| {
        unj::limits(d, 20.0, unified::Series::Unef, c, Options::default())
            .unwrap()
            .limits
    };
    let a = get(Class::A3);
    assert_eq!(
        [
            a.major_min,
            a.major_max,
            a.pitch_min,
            a.pitch_max,
            a.minor_min,
            a.minor_max
        ],
        [
            Some(0.29195),
            Some(0.30005),
            Some(0.2646),
            Some(0.2676),
            Some(0.2363),
            Some(0.2423)
        ]
    );
    let b = get(Class::B3);
    assert_eq!(
        [
            b.major_min,
            b.pitch_min,
            b.pitch_max,
            b.minor_min,
            b.minor_max
        ],
        [
            Some(0.30005),
            Some(0.2676),
            Some(0.2715),
            Some(0.2514),
            Some(0.2612)
        ]
    );
}

/// The accepted ranges end at `MAX_DIAMETER_IN` and `MAX_TPI` (those of the unified family): at the bound a
/// number is no thread but not out of range; just beyond it is `OutOfRange`.
#[test]
fn the_accepted_ranges_end_at_their_bounds() {
    let out = |r: crate::Result<unj::Thread>| {
        matches!(failure(&r), Some(ThreadFailure::OutOfRange { .. }))
    };
    assert_eq!(
        (unj::MAX_DIAMETER_IN, unj::MAX_TPI),
        (unified::MAX_DIAMETER_IN, unified::MAX_TPI)
    );
    assert!(!out(unj::find(1000.0, 4.0)) && out(unj::find(1000.0 + 1e-9, 4.0)));
    assert!(!out(unj::find(1.0, 1000.0)) && out(unj::find(1.0, 1000.0 + 1e-9)));
}
